import test, { after } from 'node:test';
import assert from 'node:assert/strict';
import { readFile, writeFile, mkdtemp, rm } from 'node:fs/promises';
import { resolve, join } from 'node:path';
import { tmpdir } from 'node:os';
import { pathToFileURL, fileURLToPath } from 'node:url';
import { createHash } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import { createCanvas } from '@napi-rs/canvas';
import { PDFDocument, PDFName, PDFDict, PDFString, PDFRawStream, StandardFonts } from 'pdf-lib';

// Core CI can run before Wasm exists. Browser CI requires these tests against
// the exact generated bindings and binary that it will publish.
const root = fileURLToPath(new URL('..', import.meta.url));
const engineDirectory = resolve(root, process.env.PDF_STUDIO_ENGINE_DIR || 'dist/engine');
const engineScript = join(engineDirectory, 'pdf_studio_wasm.js');
let binary;
try {
  binary = await readFile(join(engineDirectory, 'pdf_studio_wasm_bg.wasm'));
} catch (error) {
  const reason =
    'Build the actual Wasm engine before running original PDF and signing integration tests.';
  if (process.env.PDF_STUDIO_REQUIRE_WASM === '1') throw new Error(reason, { cause: error });
  test('compiled original PDF and signing integration', { skip: reason }, () => {});
}

if (binary) {
  const engine = await import(pathToFileURL(engineScript));
  engine.initSync({ module: binary });
  const font = new Uint8Array(
    await readFile(new URL('../crates/pdf-studio-document/assets/DejaVuSans.ttf', import.meta.url)),
  );
  const temporary = await mkdtemp(join(tmpdir(), 'pdf-studio-editor-wasm-'));
  after(() => rm(temporary, { recursive: true, force: true }));

  async function fixture() {
    const pdf = await PDFDocument.create();
    const page = pdf.addPage([420, 600]);
    const face = await pdf.embedFont(StandardFonts.Helvetica);
    page.drawText('Original invoice text', { x: 40, y: 540, size: 18, font: face });
    const customer = pdf.getForm().createTextField('customer');
    customer.setText('Original customer');
    customer.addToPage(page, { x: 40, y: 430, width: 260, height: 30 });
    const accepted = pdf.getForm().createCheckBox('accepted');
    accepted.addToPage(page, { x: 40, y: 380, width: 18, height: 18 });
    pdf.catalog.set(
      PDFName.of('PdfStudioPreservationFixture'),
      PDFString.of('keep this unknown catalog entry'),
    );
    await pdf.attach(new TextEncoder().encode('attachment survives native edits'), 'evidence.txt');
    return new Uint8Array(await pdf.save());
  }
  const inspect = (session) => JSON.parse(session.inspect());
  const commands = (session, values) => JSON.parse(session.apply(JSON.stringify(values)));
  async function extractedText(bytes) {
    const pdfjs = await import('pdfjs-dist/legacy/build/pdf.mjs');
    const loading = pdfjs.getDocument({
      data: bytes.slice(),
      isEvalSupported: false,
      useSystemFonts: false,
    });
    try {
      const document = await loading.promise;
      return (await (await document.getPage(1)).getTextContent()).items
        .map((item) => item.str || '')
        .join(' ');
    } finally {
      await loading.destroy();
    }
  }

  test('actual PDF Wasm edits text, Unicode form values and native comments without losing the catalog', async () => {
    const original = await fixture();
    const session = new engine.PdfEditorSession(original, '{}');
    try {
      session.setFont(font);
      assert.deepEqual(
        session.save(),
        original,
        'registering a font alone must not rewrite the file',
      );
      assert.equal(inspect(session).fields.length, 2);
      const run = JSON.parse(session.textRuns(0)).find(
        (run) => run.text === 'Original invoice text',
      );
      assert.ok(run?.editable, run?.unsupported_reason || 'the fixture text should be editable');
      commands(session, [
        {
          type: 'replace_text_run',
          page: 0,
          run: run.index,
          expected_text: run.text,
          text: 'Reviewed invoice text',
        },
        {
          type: 'set_field_value',
          name: 'customer',
          value: { kind: 'text', value: 'Zażółć gęślą jaźń' },
        },
        { type: 'set_field_value', name: 'accepted', value: { kind: 'checked', value: true } },
        {
          type: 'add_annotation',
          page: 0,
          annotation: {
            kind: 'note',
            rect: [300, 500, 324, 524],
            contents: 'Native review survives',
            author: 'Reviewer',
            name: 'roundtrip-note',
          },
        },
        { type: 'set_metadata', metadata: { title: 'Reviewed invoice' } },
      ]);
      const saved = session.save();
      const parsed = await PDFDocument.load(saved);
      assert.equal(parsed.getTitle(), 'Reviewed invoice');
      assert.equal(parsed.getForm().getTextField('customer').getText(), 'Zażółć gęślą jaźń');
      assert.equal(parsed.getForm().getCheckBox('accepted').isChecked(), true);
      assert.equal(
        parsed.catalog.get(PDFName.of('PdfStudioPreservationFixture')).decodeText(),
        'keep this unknown catalog entry',
      );
      assert.ok(parsed.catalog.get(PDFName.of('Names')), 'attachment name tree was lost');
      const annotation = parsed
        .getPage(0)
        .node.Annots()
        .asArray()
        .map((ref) => parsed.context.lookup(ref, PDFDict))
        .find((record) => record.get(PDFName.of('NM'))?.decodeText?.() === 'roundtrip-note');
      assert.equal(annotation.get(PDFName.of('Contents')).decodeText(), 'Native review survives');
      assert.ok(annotation.get(PDFName.of('AP')), 'native comments require an appearance');
      assert.match(await extractedText(saved), /Reviewed invoice text/);
      assert.doesNotMatch(await extractedText(saved), /Original invoice text/);
      const reopened = new engine.PdfEditorSession(saved, '{}');
      try {
        assert.equal(
          inspect(reopened).fields.find((field) => field.name === 'customer').value.value,
          'Zażółć gęślą jaźń',
        );
        assert.deepEqual(
          reopened.save(),
          saved,
          'reopening without edits must preserve exact output bytes',
        );
      } finally {
        reopened.free();
      }
    } finally {
      session.free();
    }
  });

  test('actual PDF Wasm rejects stale text and rolls back an entire failed command batch', async () => {
    const original = await fixture();
    const session = new engine.PdfEditorSession(original, '{}');
    try {
      assert.throws(
        () =>
          commands(session, [
            { type: 'set_metadata', metadata: { title: 'Must not commit' } },
            {
              type: 'set_field_value',
              name: 'missing-field',
              value: { kind: 'text', value: 'no' },
            },
          ]),
        /missing-field|not found|does not exist/i,
      );
      assert.deepEqual(session.save(), original);
      assert.equal(inspect(session).dirty, false);
      const run = JSON.parse(session.textRuns(0)).find((run) => run.editable);
      assert.throws(
        () =>
          commands(session, [
            {
              type: 'replace_text_run',
              page: 0,
              run: run.index,
              expected_text: 'stale value',
              text: 'new',
            },
          ]),
        /expected_text|matches|conflict/i,
      );
      assert.deepEqual(session.save(), original);
      assert.throws(
        () => session.apply('[{"type":"set_metadata","metadata":{"unknown":true}}]'),
        /unknown field/,
      );
      assert.throws(() => session.apply('['), /Invalid PDF edit commands JSON/);
    } finally {
      session.free();
    }
  });

  test('actual PDF image replacement uses a page-local resource copy and preserves the other page', async () => {
    const canvas = createCanvas(4, 3),
      context = canvas.getContext('2d');
    context.fillStyle = '#e12b20';
    context.fillRect(0, 0, 4, 3);
    const first = new Uint8Array(canvas.toBuffer('image/jpeg', 95));
    context.fillStyle = '#146bd1';
    context.fillRect(0, 0, 4, 3);
    const replacement = new Uint8Array(canvas.toBuffer('image/jpeg', 95));
    const pdf = await PDFDocument.create(),
      image = await pdf.embedJpg(first);
    for (let i = 0; i < 2; i++)
      pdf.addPage([300, 400]).drawImage(image, { x: 20, y: 180, width: 160, height: 120 });
    const session = new engine.PdfEditorSession(new Uint8Array(await pdf.save()), '{}');
    try {
      const resource = JSON.parse(session.images(0))[0].resource_name;
      session.replaceJpeg(0, resource, replacement);
      session.addJpeg(0, '[20,20,80,60]', first);
      const parsed = await PDFDocument.load(session.save());
      const images = (page) => {
        const objects = page.node.Resources().lookup(PDFName.of('XObject'), PDFDict);
        return objects.keys().map((key) => objects.lookup(key, PDFRawStream));
      };
      assert.ok(
        images(parsed.getPage(0)).some((image) =>
          Buffer.from(image.contents).equals(Buffer.from(replacement)),
        ),
      );
      assert.deepEqual(images(parsed.getPage(1))[0].contents, first);
      assert.equal(JSON.parse(session.images(0)).length, 2);
    } finally {
      session.free();
    }
  });

  function openssl(args) {
    const result = spawnSync('openssl', args, {
      cwd: temporary,
      encoding: 'utf8',
      maxBuffer: 1024 * 1024,
    });
    assert.equal(
      result.status,
      0,
      `OpenSSL verification step failed: ${result.error?.message || result.stderr}`,
    );
    return result;
  }
  test('actual signing Wasm emits a cryptographically verifiable detached CMS revision with unchanged original prefix', async () => {
    const original = await fixture();
    const session = new engine.PdfSigningSession(
      original,
      JSON.stringify({
        fieldName: 'IntegrationSignature',
        signerName: 'Ephemeral test certificate',
        cmsCapacity: 8192,
      }),
    );
    try {
      const prepared = session.preparedBytes(),
        range = JSON.parse(session.byteRange());
      assert.deepEqual(prepared.subarray(0, original.length), original);
      assert.equal(range[0], 0);
      assert.equal(range[2] + range[3], prepared.length);
      assert.equal(range[2] - range[1], 2 + session.reservedBytes() * 2);
      const signedContent = Buffer.concat([
        prepared.subarray(0, range[1]),
        prepared.subarray(range[2], range[2] + range[3]),
      ]);
      assert.deepEqual(
        session.digest(),
        new Uint8Array(createHash('sha256').update(signedContent).digest()),
      );
      await writeFile(join(temporary, 'signed-content.bin'), signedContent);
      // Keys are created and deleted only inside this isolated test directory.
      // This checks cryptographic validity, not trust in a real person's identity.
      openssl([
        'req',
        '-x509',
        '-newkey',
        'rsa:2048',
        '-sha256',
        '-nodes',
        '-keyout',
        'key.pem',
        '-out',
        'certificate.pem',
        '-days',
        '1',
        '-subj',
        '/CN=Pdf Studio ephemeral integration test',
      ]);
      openssl([
        'cms',
        '-sign',
        '-binary',
        '-in',
        'signed-content.bin',
        '-signer',
        'certificate.pem',
        '-inkey',
        'key.pem',
        '-outform',
        'DER',
        '-out',
        'signature.der',
        '-md',
        'sha256',
        '-nosmimecap',
      ]);
      const cms = new Uint8Array(await readFile(join(temporary, 'signature.der')));
      const signed = session.complete(cms);
      assert.deepEqual(signed.subarray(0, original.length), original);
      assert.equal(signed.length, prepared.length);
      const reconstructed = Buffer.concat([
        signed.subarray(0, range[1]),
        signed.subarray(range[2], range[2] + range[3]),
      ]);
      assert.deepEqual(reconstructed, signedContent);
      const cmsHex = Buffer.from(signed.subarray(range[1] + 1, range[2] - 1)).toString('ascii');
      assert.ok(Buffer.from(cmsHex, 'hex').subarray(0, cms.length).equals(Buffer.from(cms)));
      await writeFile(join(temporary, 'completed-content.bin'), reconstructed);
      openssl([
        'cms',
        '-verify',
        '-binary',
        '-inform',
        'DER',
        '-in',
        'signature.der',
        '-content',
        'completed-content.bin',
        '-noverify',
        '-out',
        'verified-content.bin',
      ]);
      assert.deepEqual(await readFile(join(temporary, 'verified-content.bin')), signedContent);
      const parsed = await PDFDocument.load(signed);
      assert.equal(parsed.getForm().getTextField('customer').getText(), 'Original customer');
      assert.throws(() => session.complete(cms), /completed or cancelled/);
      const signedEditor = new engine.PdfEditorSession(signed, '{}');
      try {
        assert.equal(inspect(signedEditor).has_signatures, true);
        assert.throws(
          () =>
            commands(signedEditor, [
              { type: 'set_metadata', metadata: { title: 'Must not silently invalidate' } },
            ]),
          /signature/i,
        );
        assert.deepEqual(signedEditor.save(), signed);
      } finally {
        signedEditor.free();
      }
    } finally {
      session.free();
    }
  });

  test('actual signing Wasm consumes failed completion and cancelled reservations', async () => {
    const bytes = await fixture();
    const session = new engine.PdfSigningSession(bytes, '{}');
    try {
      assert.throws(() => session.complete(new Uint8Array([1, 2, 3])), /DER CMS/);
      assert.throws(() => session.digest(), /completed or cancelled/);
      assert.throws(() => session.complete(new Uint8Array()), /completed or cancelled/);
    } finally {
      session.free();
    }
    const cancelled = new engine.PdfSigningSession(bytes, '{}');
    try {
      cancelled.cancel();
      assert.throws(() => cancelled.preparedBytes(), /completed or cancelled/);
    } finally {
      cancelled.free();
    }
  });

  test('actual Wasm checkpoint artifacts append, transfer once, compact, and rewrite explicit clears', async () => {
    for (const useObjectStreams of [false, true]) {
      const pdf = await PDFDocument.load(await fixture());
      let current = new Uint8Array(await pdf.save({ useObjectStreams }));
      const session = new engine.PdfEditorSession(current, '{}');
      try {
        for (const title of ['Checkpoint first', 'Checkpoint second']) {
          commands(session, [{ type: 'set_metadata', metadata: { title } }]);
          const checkpoint = session.saveCheckpointDelta();
          try {
            assert.equal(checkpoint.kind(), 'append');
            assert.equal(checkpoint.baseLength(), current.length);
            assert.ok(checkpoint.changedObjects() > 0);
            const suffix = checkpoint.takeBytes();
            assert.equal(checkpoint.takeBytes().length, 0, 'artifact transfers its bytes once');
            assert.equal(checkpoint.length(), current.length + suffix.length);
            const next = new Uint8Array(checkpoint.length());
            next.set(current);
            next.set(suffix, current.length);
            current = next;
          } finally {
            checkpoint.free();
          }
          assert.equal((await PDFDocument.load(current)).getTitle(), title);
          assert.equal(inspect(session).original_bytes, current.length);
          assert.deepEqual(session.save(), current);
        }
        const run = JSON.parse(session.textRuns(0)).find(
          (run) => run.text === 'Original invoice text',
        );
        commands(session, [
          {
            type: 'replace_text_run',
            page: 0,
            run: run.index,
            expected_text: run.text,
            text: 'Appended invoice text',
          },
        ]);
        const textCheckpoint = session.saveCheckpointDelta();
        try {
          assert.equal(textCheckpoint.kind(), 'append');
          assert.equal(textCheckpoint.baseLength(), current.length);
          const next = new Uint8Array(textCheckpoint.length());
          next.set(current);
          next.set(textCheckpoint.takeBytes(), current.length);
          current = next;
          assert.match(await extractedText(current), /Appended invoice text/);
          assert.doesNotMatch(await extractedText(current), /Original invoice text/);
        } finally {
          textCheckpoint.free();
        }
        const compact = session.saveCompacted();
        assert.equal((await PDFDocument.load(compact)).getTitle(), 'Checkpoint second');
        assert.equal(
          Buffer.from(compact)
            .toString('latin1')
            .match(/startxref/g)?.length,
          1,
        );
        assert.deepEqual(session.save(), current, 'export must not replace the working source');
        const unchanged = session.saveCheckpointDelta();
        try {
          assert.equal(unchanged.kind(), 'unchanged');
          assert.equal(unchanged.baseLength(), current.length);
          assert.equal(unchanged.length(), current.length);
          assert.equal(unchanged.takeBytes().length, 0);
        } finally {
          unchanged.free();
        }
        commands(session, [{ type: 'set_metadata', metadata: { title: '' } }]);
        const cleared = session.saveCheckpointDelta();
        try {
          assert.equal(cleared.kind(), 'replace');
          assert.equal(cleared.baseLength(), current.length);
          const bytes = cleared.takeBytes();
          assert.equal(bytes.length, cleared.length());
          assert.equal((await PDFDocument.load(bytes)).getTitle() || '', '');
          assert.equal(
            Buffer.from(bytes)
              .toString('latin1')
              .match(/startxref/g)?.length,
            1,
          );
          assert.deepEqual(session.save(), bytes);
        } finally {
          cleared.free();
        }
      } finally {
        session.free();
      }
    }
  });

  test('actual worker exposes native editing and assembly and releases bounded sessions', async (t) => {
    const source = (await readFile(new URL('../web/processing-worker.js', import.meta.url), 'utf8'))
      .replaceAll("'./engine/pdf_studio_wasm.js'", JSON.stringify(pathToFileURL(engineScript).href))
      .replace(
        "'./lib/pdf-native-assembly.js'",
        JSON.stringify(new URL('../web/lib/pdf-native-assembly.js', import.meta.url).href),
      )
      .replace(
        "'./lib/certificate-worker.js'",
        JSON.stringify(new URL('../web/lib/certificate-worker.js', import.meta.url).href),
      )
      .replace(
        "'./lib/font-worker.js'",
        JSON.stringify(new URL('../web/lib/font-worker.js', import.meta.url).href),
      )
      .replace(
        "'./lib/pdf-session-cache.js'",
        JSON.stringify(new URL('../web/lib/pdf-session-cache.js', import.meta.url).href),
      )
      .replace(
        "'./lib/pdf-cmap-checkpoint.js'",
        JSON.stringify(new URL('../web/lib/pdf-cmap-checkpoint.js', import.meta.url).href),
      );
    const worker = join(temporary, 'editing-worker.mjs');
    await writeFile(worker, source);
    let transferReplies = false;
    const previousSelf = globalThis.self,
      messages = [];
    globalThis.self = {
      postMessage(message, transfer = []) {
        messages.push({
          message: transferReplies ? structuredClone(message, { transfer }) : message,
          transfer,
        });
      },
    };
    try {
      await import(pathToFileURL(worker));
      const call = async (request) => {
        const id = messages.length + 1;
        await globalThis.self.onmessage({ data: { id, ...request } });
        const response = messages.at(-1);
        assert.equal(response.message.id, id);
        return response;
      };
      const collection = new Uint8Array(
        await readFile(
          new URL('../crates/pdf-studio-pdf/tests/fixtures/fonts/fixture-cff.ttc', import.meta.url),
        ),
      );
      const faces = await call({ operation: 'font-container-inspect', bytes: collection });
      assert.equal(faces.message.result.faces.length, 2);
      const extracted = await call({
        operation: 'font-container-extract',
        bytes: collection,
        index: 1,
      });
      assert.equal(extracted.transfer[0], extracted.message.result.bytes.buffer);
      const selectedFace = await call({
        operation: 'font-container-inspect',
        bytes: extracted.message.result.bytes,
      });
      assert.equal(selectedFace.message.result.faces.length, 1);
      assert.equal(selectedFace.message.result.faces[0].name, faces.message.result.faces[1].name);
      const bytes = await fixture();
      await t.test(
        'immutable worker revisions reuse parsing and inspection without changing undo or rollback',
        async () => {
          await call({ operation: 'pdf-cache-clear' });
          const before = (await call({ operation: 'pdf-cache-stats' })).message.result;
          const first = (
            await call({
              operation: 'pdf-inspect',
              sourceKey: 'cached-original',
              bytes,
              font,
              page: 0,
            })
          ).message.result;
          const repeated = (
            await call({
              operation: 'pdf-inspect',
              sourceKey: 'cached-original',
              font,
              page: 0,
            })
          ).message.result;
          assert.deepEqual(repeated, first);
          const inspectedStats = (await call({ operation: 'pdf-cache-stats' })).message.result;
          assert.equal(inspectedStats.opens - before.opens, 1);
          assert.equal(inspectedStats.inspections - before.inspections, 5);
          assert.equal(inspectedStats.inspectionHits - before.inspectionHits, 5);
          assert.equal(inspectedStats.fontRegistrations - before.fontRegistrations, 1);
          const run = first.runs.find((run) => run.text === 'Original invoice text');
          assert.ok(run?.editable);
          const edit = await call({
            operation: 'pdf-edit',
            sourceKey: 'cached-original',
            resultSourceKey: 'cached-edit-one',
            font,
            page: 0,
            commands: [
              {
                type: 'replace_text_run',
                page: 0,
                run: run.index,
                expected_text: run.text,
                text: 'First cached edit',
              },
            ],
          });
          assert.equal(edit.message.error, undefined, edit.message.error);
          const result = edit.message.result;
          assert.equal(result.info.dirty, false);
          assert.equal(result.info.original_bytes, result.bytes.length);
          const reopened = new engine.PdfEditorSession(result.bytes, '{}');
          try {
            reopened.setFont(font);
            assert.deepEqual(result.info, JSON.parse(reopened.inspect()));
            assert.deepEqual(result.runs, JSON.parse(reopened.textRuns(0)));
            const scene = JSON.parse(reopened.objectScene(0));
            assert.deepEqual(result.objects, scene.objects);
            assert.deepEqual(result.objectClips, scene.clips);
            // Legacy whole-document callers keep the lightweight inventory;
            // precise hit metadata is explicit and only inspected per page.
            assert.deepEqual(
              result.objects.map(({ hit, ...object }) => object),
              JSON.parse(reopened.objects(0)),
            );
            assert.deepEqual(result.fonts, JSON.parse(reopened.fonts()));
          } finally {
            reopened.free();
          }
          const afterEdit = (await call({ operation: 'pdf-cache-stats' })).message.result;
          const loaded = (
            await call({
              operation: 'pdf-inspect',
              sourceKey: 'cached-edit-one',
              font,
              page: 0,
            })
          ).message.result;
          assert.deepEqual(loaded.objects, result.objects);
          assert.deepEqual(loaded.runs, result.runs);
          const afterRead = (await call({ operation: 'pdf-cache-stats' })).message.result;
          assert.equal(afterRead.opens, afterEdit.opens);
          assert.equal(afterRead.inspections, afterEdit.inspections);
          assert.equal(afterRead.inspectionHits - afterEdit.inspectionHits, 5);

          // Enqueue a mutation and a dependent read without awaiting the first.
          // The worker's own queue must serialize the lease even when callers do not.
          const secondRun = result.runs.find((run) => run.text === 'First cached edit');
          const queuedAt = messages.length;
          await Promise.all([
            globalThis.self.onmessage({
              data: {
                id: 'queued-edit',
                operation: 'pdf-edit',
                sourceKey: 'cached-edit-one',
                resultSourceKey: 'cached-edit-two',
                font,
                page: 0,
                commands: [
                  {
                    type: 'replace_text_run',
                    page: 0,
                    run: secondRun.index,
                    expected_text: secondRun.text,
                    text: 'Second cached edit',
                  },
                ],
              },
            }),
            globalThis.self.onmessage({
              data: {
                id: 'queued-read',
                operation: 'pdf-inspect',
                sourceKey: 'cached-edit-two',
                font,
                page: 0,
              },
            }),
          ]);
          const queued = messages.slice(queuedAt);
          assert.deepEqual(
            queued.map(({ message }) => message.id),
            ['queued-edit', 'queued-read'],
          );
          assert.ok(
            queued.every(({ message }) => !message.error),
            JSON.stringify(queued),
          );
          const second = queued[0].message.result;
          assert.deepEqual(queued[1].message.result.objects, second.objects);
          assert.match(await extractedText(second.bytes), /Second cached edit/);
          assert.equal(
            (await PDFDocument.load(second.bytes)).catalog
              .get(PDFName.of('PdfStudioPreservationFixture'))
              .decodeText(),
            'keep this unknown catalog entry',
          );
          const sequentialStats = (await call({ operation: 'pdf-cache-stats' })).message.result;
          assert.equal(sequentialStats.opens - before.opens, 1);
          assert.equal(sequentialStats.checkpoints - before.checkpoints, 2);
          assert.equal(sequentialStats.fontRegistrations - before.fontRegistrations, 1);

          const consumed = await call({
            operation: 'pdf-inspect',
            sourceKey: 'cached-original',
            font,
            page: 0,
          });
          assert.equal(consumed.message.code, 'PDF_SOURCE_CACHE_MISS');
          const undone = (
            await call({
              operation: 'pdf-inspect',
              sourceKey: 'cached-original',
              bytes,
              font,
              page: 0,
            })
          ).message.result;
          assert.ok(undone.runs.some((run) => run.text === 'Original invoice text'));
          const mismatch = await call({
            operation: 'pdf-inspect',
            sourceKey: 'cached-original',
            bytes: second.bytes,
            font,
            page: 0,
          });
          assert.equal(mismatch.message.code, 'PDF_SOURCE_KEY_MISMATCH');

          const failed = await call({
            operation: 'pdf-edit',
            sourceKey: 'cached-edit-two',
            resultSourceKey: 'failed-edit',
            font,
            page: 0,
            commands: [{ type: 'set_metadata', metadata: { title: 'Must be rolled back' } }],
            imageBytes: new Uint8Array([1]),
            imageFormat: 'rgba',
            imageWidth: 2,
            imageHeight: 2,
            imageRect: [40, 40, 60, 60],
          });
          assert.match(failed.message.error, /RGBA|pixel|image|bytes/i);
          assert.equal(failed.message.result, undefined);
          assert.equal(
            (await call({ operation: 'pdf-inspect', sourceKey: 'failed-edit', font, page: 0 }))
              .message.code,
            'PDF_SOURCE_CACHE_MISS',
          );
          const restored = (
            await call({
              operation: 'pdf-inspect',
              sourceKey: 'cached-edit-two',
              bytes: second.bytes,
              font,
              page: 0,
            })
          ).message.result;
          assert.deepEqual(restored.info.metadata, second.info.metadata);
          assert.deepEqual(restored.objects, second.objects);
          await call({ operation: 'pdf-cache-clear' });
          assert.equal((await call({ operation: 'pdf-cache-stats' })).message.result.entries, 0);
        },
      );
      await t.test(
        'delta worker replies survive real transfer and retain compact export sessions',
        async () => {
          await call({ operation: 'pdf-cache-clear' });
          const before = (await call({ operation: 'pdf-cache-stats' })).message.result;
          const fontConfigurationKey = 'delta-fonts';
          let current = bytes,
            sourceKey = 'delta-original';
          const first = await call({
            operation: 'pdf-inspect',
            sourceKey,
            bytes,
            font,
            fontConfigurationKey,
            page: 0,
          });
          assert.equal(first.message.error, undefined, first.message.error);
          transferReplies = true;
          try {
            for (let index = 1; index <= 3; index++) {
              const resultSourceKey = `delta-${index}`;
              const edited = await call({
                operation: 'pdf-edit',
                sourceKey,
                resultSourceKey,
                fontConfigurationKey,
                fontConfigurationOnly: true,
                checkpointFormat: 'delta-v1',
                page: 0,
                commands: [{ type: 'set_metadata', metadata: { title: `Delta ${index}` } }],
              });
              assert.equal(edited.message.error, undefined, edited.message.error);
              assert.ok(edited.transfer.every((buffer) => buffer.byteLength === 0));
              const { checkpoint, bytes: suffix, info } = edited.message.result;
              assert.equal(checkpoint.kind, 'append');
              assert.equal(checkpoint.baseLength, current.length);
              assert.equal(checkpoint.length, current.length + suffix.length);
              assert.equal(info.original_bytes, checkpoint.length);
              const next = new Uint8Array(checkpoint.length);
              next.set(current);
              next.set(suffix, current.length);
              current = next;
              sourceKey = resultSourceKey;
              assert.equal((await PDFDocument.load(current)).getTitle(), `Delta ${index}`);
            }
            const compacted = await call({
              operation: 'pdf-save-compacted',
              sourceKey,
            });
            assert.equal(compacted.message.error, undefined, compacted.message.error);
            assert.equal(
              (await PDFDocument.load(compacted.message.result.bytes)).getTitle(),
              'Delta 3',
            );
            assert.equal(
              Buffer.from(compacted.message.result.bytes)
                .toString('latin1')
                .match(/startxref/g)?.length,
              1,
            );
            const reread = await call({
              operation: 'pdf-inspect',
              sourceKey,
              bytes: current,
              fontConfigurationKey,
              fontConfigurationOnly: true,
              page: 0,
            });
            assert.equal(reread.message.error, undefined, reread.message.error);
            assert.equal(reread.message.result.info.original_bytes, current.length);
            const after = (await call({ operation: 'pdf-cache-stats' })).message.result;
            assert.equal(after.opens - before.opens, 1);
            assert.equal(after.fontRegistrations - before.fontRegistrations, 1);
            assert.equal(after.incrementalCheckpoints - before.incrementalCheckpoints, 3);
            assert.equal(after.cmapPasses - before.cmapPasses, 1);
            assert.equal(after.sourceMaterializations - before.sourceMaterializations, 0);
          } finally {
            transferReplies = false;
            await call({ operation: 'pdf-cache-clear' });
          }
        },
      );
      await t.test('all named preflight profiles use their distinct native checks', async () => {
        const expected = {
          general: [],
          print: ['document.no_output_intent', 'document.no_xmp', 'page.no_trim'],
          archive: [
            'document.no_output_intent',
            'document.no_xmp',
            'accessibility.no_tags',
            'accessibility.no_language',
          ],
          accessibility: ['accessibility.no_tags', 'accessibility.no_language'],
        };
        const profileCodes = new Set(Object.values(expected).flat());
        for (const [profile, expectedCodes] of Object.entries(expected)) {
          const response = await call({ operation: 'pdf-preflight', bytes, profile });
          assert.equal(response.message.error, undefined, response.message.error);
          const report = response.message.result;
          assert.equal(report.profile, profile);
          assert.equal(report.pages_checked, 1);
          assert.ok(report.objects_checked > 0);
          assert.equal(report.certification, false);
          assert.ok(report.findings.some((finding) => finding.code === 'font.not_embedded'));
          assert.deepEqual(
            report.findings
              .map((finding) => finding.code)
              .filter((code) => profileCodes.has(code))
              .sort(),
            [...expectedCodes].sort(),
            `${profile} must run its own checks`,
          );
        }
        const defaultProfile = await call({ operation: 'pdf-preflight', bytes });
        assert.equal(defaultProfile.message.error, undefined, defaultProfile.message.error);
        assert.equal(defaultProfile.message.result.profile, 'general');
        for (const profile of ['', 'unknown', '"general"']) {
          const rejected = await call({ operation: 'pdf-preflight', bytes, profile });
          assert.match(rejected.message.error, /preflight profile.*unknown variant/i);
          assert.equal(rejected.message.result, undefined);
        }
      });
      await t.test(
        'a project compaction hint cannot rewrite an incremental signed source',
        async () => {
          const signing = new engine.PdfSigningSession(
            bytes,
            JSON.stringify({
              fieldName: 'CompactionSignature',
              cmsCapacity: 8192,
            }),
          );
          let signed;
          try {
            // A prepared signature revision has the same /Sig and /ByteRange
            // structure used by compaction policy; no signing authority is needed.
            signed = signing.preparedBytes();
          } finally {
            signing.free();
          }
          assert.ok(Buffer.from(signed).toString('latin1').includes('/Prev'));
          const original = signed.slice();
          const response = await call({
            operation: 'pdf-save-compacted',
            sourceKey: 'signed-compaction-hint',
            bytes: signed,
          });
          assert.equal(response.message.error, undefined, response.message.error);
          assert.deepEqual(response.message.result, { unchanged: true });
          assert.deepEqual(signed, original);
          assert.equal(response.transfer.length, 0);
          await call({ operation: 'pdf-cache-clear' });
        },
      );
      await t.test(
        'FDF and XFDF names roundtrip values through the native worker bridge',
        async () => {
          const revised = await call({
            operation: 'pdf-edit',
            bytes,
            page: 0,
            font,
            commands: [
              {
                type: 'set_field_value',
                name: 'customer',
                value: { kind: 'text', value: 'Worker data résumé' },
              },
              {
                type: 'set_field_value',
                name: 'accepted',
                value: { kind: 'checked', value: true },
              },
            ],
          });
          assert.equal(revised.message.error, undefined, revised.message.error);
          for (const format of ['fdf', 'xfdf']) {
            const exported = await call({
              operation: 'pdf-form-data',
              bytes: revised.message.result.bytes,
              format,
              fields: [],
            });
            assert.equal(exported.message.error, undefined, exported.message.error);
            assert.equal(exported.transfer[0], exported.message.result.bytes.buffer);
            const imported = await call({
              operation: 'pdf-edit',
              bytes,
              page: 0,
              font,
              commands: [],
              formDataFormat: format,
              formDataBytes: exported.message.result.bytes,
            });
            assert.equal(imported.message.error, undefined, imported.message.error);
            assert.equal(imported.transfer[0], imported.message.result.bytes.buffer);
            const pdf = await PDFDocument.load(imported.message.result.bytes);
            assert.equal(pdf.getForm().getTextField('customer').getText(), 'Worker data résumé');
            assert.equal(pdf.getForm().getCheckBox('accepted').isChecked(), true);
          }
          const rejected = await call({ operation: 'pdf-form-data', bytes, format: 'csv' });
          assert.match(rejected.message.error, /form data format.*unknown variant/i);
          assert.equal(rejected.message.result, undefined);
        },
      );
      const inspected = await call({ operation: 'pdf-inspect', bytes, page: 0 });
      assert.equal(inspected.message.result.info.fields.length, 2);
      const edited = await call({
        operation: 'pdf-edit',
        bytes,
        page: 0,
        font,
        commands: [
          {
            type: 'set_field_value',
            name: 'customer',
            value: { kind: 'text', value: 'Worker roundtrip' },
          },
        ],
      });
      assert.equal(edited.transfer[0], edited.message.result.bytes.buffer);
      assert.equal(
        (await PDFDocument.load(edited.message.result.bytes))
          .getForm()
          .getTextField('customer')
          .getText(),
        'Worker roundtrip',
      );
      const first = (await call({ operation: 'pdf-native-begin', bytes, pages: [0] })).message
        .result;
      const second = (await call({ operation: 'pdf-native-begin', bytes, pages: [0] })).message
        .result;
      assert.equal(first.pageCount, 1);
      assert.match(
        (await call({ operation: 'pdf-native-begin', bytes, pages: [0] })).message.error,
        /Finish or cancel/,
      );
      const merged = await call({
        operation: 'pdf-native-merge',
        assemblyId: first.assemblyId,
        bytes,
        pages: [0],
      });
      assert.equal(merged.message.result.pageCount, 2);
      const assembled = await call({
        operation: 'pdf-native-finish',
        assemblyId: first.assemblyId,
        pages: [1, 0, 1],
      });
      assert.equal(assembled.transfer[0], assembled.message.result.bytes.buffer);
      assert.equal((await PDFDocument.load(assembled.message.result.bytes)).getPageCount(), 3);
      assert.match(
        (await call({ operation: 'pdf-native-abort', assemblyId: first.assemblyId })).message.error,
        /session has ended/,
      );
      assert.equal(
        (await call({ operation: 'pdf-native-abort', assemblyId: second.assemblyId })).message
          .result,
        true,
      );
      assert.ok(
        (await call({ operation: 'pdf-native-begin', bytes, pages: [9999] })).message.error,
      );
      const invalidFinish = (await call({ operation: 'pdf-native-begin', bytes, pages: [0] }))
        .message.result;
      assert.ok(
        (
          await call({
            operation: 'pdf-native-finish',
            assemblyId: invalidFinish.assemblyId,
            pages: [9999],
          })
        ).message.error,
      );
      assert.match(
        (await call({ operation: 'pdf-native-abort', assemblyId: invalidFinish.assemblyId }))
          .message.error,
        /session has ended/,
      );
      const restarted = (await call({ operation: 'pdf-native-begin', bytes, pages: [0] })).message
        .result;
      assert.equal(
        (await call({ operation: 'pdf-native-abort', assemblyId: restarted.assemblyId })).message
          .result,
        true,
      );
      const a = (await call({ operation: 'signature-prepare', bytes })).message.result;
      const b = (await call({ operation: 'signature-prepare', bytes })).message.result;
      assert.ok(a.digest instanceof Uint8Array && a.preparedBytes instanceof Uint8Array);
      assert.match(
        (await call({ operation: 'signature-prepare', bytes })).message.error,
        /Finish or cancel/,
      );
      assert.equal(
        (await call({ operation: 'signature-cancel', signatureId: a.signatureId })).message.result,
        true,
      );
      assert.match(
        (
          await call({
            operation: 'signature-complete',
            signatureId: b.signatureId,
            cms: new Uint8Array([1]),
          })
        ).message.error,
        /DER CMS/,
      );
      assert.match(
        (await call({ operation: 'signature-cancel', signatureId: b.signatureId })).message.error,
        /finished or was cancelled/,
      );
      const resumed = (await call({ operation: 'signature-prepare', bytes })).message.result;
      await call({ operation: 'signature-cancel', signatureId: resumed.signatureId });
    } finally {
      if (previousSelf === undefined) delete globalThis.self;
      else globalThis.self = previousSelf;
    }
  });
}
