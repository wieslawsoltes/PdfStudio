import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { resolve, join } from 'node:path';
import { pathToFileURL, fileURLToPath } from 'node:url';
import { PDFDocument, PDFName, PDFDict, PDFRawStream, decodePDFRawStream } from 'pdf-lib';
import { DOMMatrix, ImageData, Path2D } from '@napi-rs/canvas';
import { pdfObjectFixture, replacementImageFixture } from './fixtures/pdf-object-fixture.mjs';

const root = fileURLToPath(new URL('..', import.meta.url));
const directory = resolve(root, process.env.PDF_STUDIO_ENGINE_DIR || 'dist/engine');
let binary;
try {
  binary = await readFile(join(directory, 'pdf_studio_wasm_bg.wasm'));
} catch (error) {
  const reason = 'Build the actual Wasm engine before original PDF object integration tests.';
  if (process.env.PDF_STUDIO_REQUIRE_WASM === '1') throw new Error(reason, { cause: error });
  test('compiled original PDF object integration', { skip: reason }, () => {});
}

if (binary) {
  const engine = await import(pathToFileURL(join(directory, 'pdf_studio_wasm.js')));
  engine.initSync({ module: binary });
  Object.assign(globalThis, { DOMMatrix, ImageData, Path2D });
  const pdfjs = await import('pdfjs-dist/legacy/build/pdf.mjs');
  const fixture = await pdfObjectFixture();
  const list = (session, page = 0) => JSON.parse(session.objects(page));
  const target = ({ id, fingerprint }) => ({ id, fingerprint });
  function command(session, objects, edit, page = 0) {
    return JSON.parse(
      session.apply(
        JSON.stringify([{ type: 'edit_objects', page, targets: objects.map(target), edit }]),
      ),
    );
  }
  function editor(bytes = fixture.bytes) {
    const session = new engine.PdfEditorSession(bytes, '{}');
    session.setFont(fixture.fontBytes);
    return session;
  }
  function near(actual, expected, tolerance = 0.05) {
    assert.equal(actual.length, expected.length);
    actual.forEach((value, index) =>
      assert.ok(
        Math.abs(value - expected[index]) <= tolerance,
        `${JSON.stringify(actual)} differs from ${JSON.stringify(expected)} at ${index}`,
      ),
    );
  }
  function multiply(a, b) {
    return [
      a[0] * b[0] + a[2] * b[1],
      a[1] * b[0] + a[3] * b[1],
      a[0] * b[2] + a[2] * b[3],
      a[1] * b[2] + a[3] * b[3],
      a[0] * b[4] + a[2] * b[5] + a[4],
      a[1] * b[4] + a[3] * b[5] + a[5],
    ];
  }
  async function independentlyRead(bytes) {
    // Readers can differ in the final IEEE-754 bit after resource reserialization.
    // Preserve microunit geometry while comparing semantic text and placement.
    const precise = (value) => Math.round(value * 1e6) / 1e6;
    const task = pdfjs.getDocument({
      data: bytes.slice(),
      isEvalSupported: false,
      standardFontDataUrl: join(root, 'node_modules/pdfjs-dist/standard_fonts/'),
    });
    try {
      const pdf = await task.promise,
        pages = [];
      for (let index = 1; index <= pdf.numPages; index++) {
        const page = await pdf.getPage(index),
          operators = await page.getOperatorList();
        let matrix = [1, 0, 0, 1, 0, 0];
        const stack = [],
          images = [],
          forms = [];
        for (let i = 0; i < operators.fnArray.length; i++) {
          const op = operators.fnArray[i],
            args = operators.argsArray[i];
          if (op === pdfjs.OPS.save || op === pdfjs.OPS.paintFormXObjectBegin) {
            stack.push([...matrix]);
            if (op === pdfjs.OPS.paintFormXObjectBegin) {
              if (args[0]) matrix = multiply(matrix, args[0]);
              forms.push([...matrix]);
            }
          } else if (op === pdfjs.OPS.restore || op === pdfjs.OPS.paintFormXObjectEnd) {
            assert.ok(stack.length, 'Independent parser found unbalanced graphics state');
            matrix = stack.pop();
          } else if (op === pdfjs.OPS.transform) matrix = multiply(matrix, args);
          else if (op === pdfjs.OPS.paintImageXObject) images.push([...matrix]);
        }
        assert.equal(stack.length, 0, 'Independent parser found unterminated graphics state');
        pages.push({
          images,
          forms,
          text: (await page.getTextContent()).items
            .filter((item) => item.str)
            .map(({ str, transform, width, height, dir, hasEOL }) => ({
              str,
              transform: transform.map(precise),
              width: precise(width),
              height: precise(height),
              dir,
              hasEOL,
            })),
          view: page.view,
          rotate: page.rotate,
          userUnit: page.userUnit,
        });
      }
      return pages;
    } finally {
      await task.destroy();
    }
  }
  function pageImages(session, page = 0) {
    return list(session, page)
      .filter((object) => object.kind === 'image' && object.depth === 0)
      .sort((a, b) => a.bounds[0] - b.bounds[0]);
  }

  test('actual object inspection exposes independent occurrences, embedded text and nested vector content', () => {
    const session = editor();
    try {
      const objects = list(session);
      for (const kind of ['text', 'image', 'path', 'form'])
        assert.ok(
          objects.some((object) => object.kind === kind),
          `No ${kind} content was inspected`,
        );
      assert.ok(
        objects.some(
          (object) => object.kind === 'text' && object.text?.includes(fixture.embeddedText),
        ),
      );
      const images = pageImages(session);
      assert.equal(images.length, 2);
      assert.notEqual(images[0].id, images[1].id);
      near(images[0].bounds, fixture.imageBounds[0]);
      near(images[1].bounds, fixture.imageBounds[1]);
      assert.ok(
        objects.some((object) => object.depth > 0 && object.parent_id),
        'Nested Form children must remain inspectable',
      );
      for (const object of objects) {
        assert.ok(object.id && object.fingerprint);
        assert.ok(object.bounds.every(Number.isFinite));
        assert.equal(typeof object.capabilities.transform, 'boolean');
      }
      assert.deepEqual(
        session.save(),
        fixture.bytes,
        'Inspection alone must leave original bytes unchanged',
      );
    } finally {
      session.free();
    }
  });

  test('moving one image occurrence preserves its other uses, text and rotated page in the saved PDF', async () => {
    const session = editor(),
      before = await independentlyRead(fixture.bytes);
    try {
      command(session, [pageImages(session)[0]], {
        type: 'transform',
        matrix: [1, 0, 0, 1, 30, 20],
      });
      const saved = session.save(),
        after = await independentlyRead(saved);
      near(after[0].images[0], [120, 0, 0, 90, 90, 520]);
      near(after[0].images[1], before[0].images[1]);
      assert.deepEqual(after[0].text, before[0].text);
      assert.deepEqual(after[1], before[1]);
      const parsed = await PDFDocument.load(saved);
      assert.equal(
        parsed.catalog.get(PDFName.of('PdfStudioObjectFixture')).decodeText(),
        'preserve unknown catalog data',
      );
      assert.ok(parsed.catalog.get(PDFName.of('Names')), 'Attachment name tree was lost');
      const reopened = editor(saved);
      try {
        near(pageImages(reopened)[0].bounds, [90, 520, 210, 610]);
      } finally {
        reopened.free();
      }
    } finally {
      session.free();
    }
  });

  test('per-object transforms align multiple shared-image occurrences in one atomic edit', async () => {
    const session = editor();
    try {
      const images = pageImages(session);
      command(session, images, {
        type: 'transform_each',
        transforms: images.map((object, index) => ({
          id: object.id,
          matrix: [1, 0, 0, 1, 0, index ? -30 : 30],
        })),
      });
      const [page] = await independentlyRead(session.save());
      near(page.images[0], [120, 0, 0, 90, 60, 530]);
      near(page.images[1], [120, 0, 0, 90, 260, 470]);
    } finally {
      session.free();
    }
  });

  test('text replacement uses embedded Unicode and retains unrelated text and image content', async () => {
    const session = editor(),
      before = await independentlyRead(fixture.bytes);
    try {
      const object = list(session).find(
        (item) => item.kind === 'text' && item.text?.includes(fixture.text),
      );
      assert.ok(object?.capabilities.replace_text);
      command(session, [object], {
        type: 'replace_text',
        text: 'Zażółć gęślą — edited\nSecond line',
        size: 18,
        color: [0.1, 0.2, 0.7],
      });
      const after = await independentlyRead(session.save());
      const text = after[0].text.map((item) => item.str).join(' ');
      assert.match(text, /Zażółć gęślą — edited/);
      assert.match(text, /Second line/);
      assert.doesNotMatch(text, /Editable paragraph/);
      assert.match(text, /Embedded Zażółć gęślą/);
      assert.deepEqual(after[0].images, before[0].images);
      assert.deepEqual(after[1], before[1]);
    } finally {
      session.free();
    }
  });

  test('duplicate, reorder and delete retain independently parseable vector content', async () => {
    const session = editor();
    try {
      const outcome = command(session, [pageImages(session)[0]], {
        type: 'duplicate',
        matrix: [1, 0, 0, 1, 0, -170],
      });
      assert.ok(outcome[0].object_ids?.length, 'Duplicate must identify its new occurrence');
      assert.equal((await independentlyRead(session.save()))[0].images.length, 3);
      let added = list(session).find((object) => outcome[0].object_ids.includes(object.id));
      assert.ok(added);
      const ordered = command(session, [added], { type: 'arrange', position: 'front' });
      added = list(session).find((object) => ordered[0].object_ids.includes(object.id));
      assert.ok(added);
      command(session, [added], { type: 'delete' });
      assert.equal((await independentlyRead(session.save()))[0].images.length, 2);
    } finally {
      session.free();
    }
  });

  test('stale targets and rejected multi-object transactions leave the previous saved bytes untouched', () => {
    const session = editor();
    try {
      const objects = pageImages(session),
        before = session.save();
      assert.throws(() =>
        session.apply(
          JSON.stringify([
            {
              type: 'edit_objects',
              page: 0,
              targets: objects.map(target),
              edit: {
                type: 'transform_each',
                transforms: [{ id: objects[0].id, matrix: [1, 0, 0, 1, 10, 0] }],
              },
            },
          ]),
        ),
      );
      assert.deepEqual(session.save(), before);
      assert.throws(() =>
        session.apply(
          JSON.stringify([
            {
              type: 'edit_objects',
              page: 0,
              targets: [{ id: objects[0].id, fingerprint: 'stale' }],
              edit: { type: 'delete' },
            },
          ]),
        ),
      );
      assert.deepEqual(session.save(), before);
    } finally {
      session.free();
    }
  });

  test('copying content to a rotated cropped page preserves source content and native page geometry', async () => {
    const session = editor(),
      before = await independentlyRead(fixture.bytes);
    try {
      const outcome = command(session, [pageImages(session)[0]], {
        type: 'copy_to_page',
        page: 1,
        matrix: [1, 0, 0, 1, 100, -250],
        remove_original: false,
      });
      const pasted = list(session, 1).find((object) => outcome[0].object_ids.includes(object.id));
      assert.equal(pasted?.kind, 'form');
      near(pasted.bounds, [160, 250, 280, 340]);
      const after = await independentlyRead(session.save());
      assert.deepEqual(after[0].images, before[0].images);
      assert.deepEqual(after[0].text, before[0].text);
      assert.equal(after[1].images.length, 2);
      assert.deepEqual(after[1].view, before[1].view);
      assert.equal(after[1].rotate, 90);
      assert.equal(after[1].userUnit, 1.25);
      assert.deepEqual(after[1].text, before[1].text);
    } finally {
      session.free();
    }
  });

  test('RGBA replacement isolates one occurrence and preserves every alpha sample in its soft mask', async () => {
    const session = editor(),
      replacement = replacementImageFixture();
    try {
      const images = pageImages(session);
      const outcome = JSON.parse(
        session.replaceObjectRgba(
          0,
          JSON.stringify(target(images[0])),
          replacement.width,
          replacement.height,
          replacement.rgba,
        ),
      );
      const objects = pageImages(session),
        changed = objects.find((object) => outcome.object_ids.includes(object.id));
      assert.ok(changed);
      near(changed.bounds, images[0].bounds);
      assert.notEqual(changed.resource_name, images[1].resource_name);
      const saved = session.save(),
        parsed = await PDFDocument.load(saved);
      const resources = parsed.getPage(0).node.Resources().lookup(PDFName.of('XObject'), PDFDict);
      const image = resources.lookup(PDFName.of(changed.resource_name), PDFRawStream);
      const old = resources.lookup(PDFName.of(images[1].resource_name), PDFRawStream);
      assert.notEqual(image, old);
      const mask = image.dict.lookup(PDFName.of('SMask'), PDFRawStream);
      assert.deepEqual(
        new Uint8Array(decodePDFRawStream(mask).decode()),
        replacement.rgba.filter((_, index) => index % 4 === 3),
      );
      const pixels = new Uint8Array(decodePDFRawStream(image).decode());
      assert.deepEqual(
        pixels,
        replacement.rgba.filter((_, index) => index % 4 !== 3),
      );
      const independently = await independentlyRead(saved);
      assert.equal(independently[0].images.length, 2);
      near(independently[0].images[1], [120, 0, 0, 90, 260, 500]);
      assert.equal(independently[1].images.length, 1);
    } finally {
      session.free();
    }
  });

  test('cropping and then moving an occurrence carries its crop and preserves the other shared image', async () => {
    const session = editor();
    try {
      const cropped = command(session, [pageImages(session)[0]], {
        type: 'clip',
        rect: [80, 510, 160, 580],
      });
      const image = list(session).find((object) => cropped[0].object_ids.includes(object.id));
      assert.ok(image);
      near(image.bounds, [80, 510, 160, 580]);
      const moved = command(session, [image], { type: 'transform', matrix: [1, 0, 0, 1, 40, -25] });
      const changed = list(session).find((object) => moved[0].object_ids.includes(object.id));
      assert.ok(changed);
      near(changed.bounds, [120, 485, 200, 555]);
      const [page] = await independentlyRead(session.save());
      near(page.images[0], [120, 0, 0, 90, 100, 475]);
      near(page.images[1], [120, 0, 0, 90, 260, 500]);
    } finally {
      session.free();
    }
  });

  test('editing a nested Form child preserves the other invocation of its shared ancestors', async () => {
    const session = editor(),
      before = list(session);
    try {
      const leaves = before
        .filter((object) => object.kind === 'path' && object.depth === 2)
        .sort((a, b) => a.bounds[1] - b.bounds[1]);
      assert.equal(leaves.length, 2);
      const untouched = leaves[1].bounds;
      const outcome = command(session, [leaves[0]], {
        type: 'transform',
        matrix: [0.5, 0, 0, 0.5, leaves[0].bounds[0] / 2 + 6, leaves[0].bounds[1] / 2 + 4],
      });
      const objects = list(session),
        changed = objects.find((object) => outcome[0].object_ids.includes(object.id));
      assert.ok(changed);
      near(changed.bounds, [
        leaves[0].bounds[0] + 6,
        leaves[0].bounds[1] + 4,
        (leaves[0].bounds[0] + leaves[0].bounds[2]) / 2 + 6,
        (leaves[0].bounds[1] + leaves[0].bounds[3]) / 2 + 4,
      ]);
      assert.ok(
        objects.some(
          (object) =>
            object.kind === 'path' &&
            object.depth === 2 &&
            object.bounds.every((value, index) => Math.abs(value - untouched[index]) < 0.05),
        ),
        'The other use of the shared nested Form was changed',
      );
      const parsed = await independentlyRead(session.save());
      assert.equal(parsed[0].images.length, 2);
      assert.ok(parsed[0].text.some((item) => item.str.includes('Editable paragraph')));
    } finally {
      session.free();
    }
  });
}
