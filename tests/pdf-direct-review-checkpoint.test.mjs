import test, { after } from 'node:test';
import assert from 'node:assert/strict';
import { readFile, mkdtemp, mkdir, copyFile, rm } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { tmpdir } from 'node:os';
import { pathToFileURL } from 'node:url';
import { createCanvas, ImageData, DOMMatrix, Path2D } from '@napi-rs/canvas';
import { PDFDocument, PDFName, PDFString } from 'pdf-lib';
import { PdfEditingWorkspace } from '../web/lib/pdf-editing.js';
import { AssetStore } from '../web/lib/storage.js';
import {
  importPdf,
  renderPdfPagePreview,
  clearPdfRenderCache,
  registerPdfRenderSources,
} from '../web/lib/pdf.js';
import { saveOriginalPdf } from '../web/lib/pdf-native-save.js';
import { newDocument, History } from '../web/lib/model.js';
import { addReply, updateAnnotation } from '../web/lib/annotations.js';
import { annotationSourceIdentity } from '../web/lib/pdf-annotation-identities.js';
import { stripManagedAnnotations } from '../web/lib/pdf-annotations.js';

const engineDirectory = resolve(process.env.PDF_STUDIO_ENGINE_DIR || 'dist/engine');
let binary;
try {
  binary = await readFile(join(engineDirectory, 'pdf_studio_wasm_bg.wasm'));
} catch (error) {
  if (process.env.PDF_STUDIO_REQUIRE_WASM === '1') throw error;
}

if (!binary) {
  test(
    'direct review identities through native checkpoints',
    {
      skip: 'Build the actual Wasm PDF engine to validate checkpoint identities.',
    },
    () => {},
  );
} else {
  const engine = await import(pathToFileURL(join(engineDirectory, 'pdf_studio_wasm.js')).href);
  engine.initSync({ module: binary });
  const temporary = await mkdtemp(join(tmpdir(), 'pdf-studio-direct-reviews-'));
  await mkdir(join(temporary, 'vendor'));
  for (const name of ['pdf.mjs', 'pdf.worker.mjs'])
    await copyFile(
      new URL(`../node_modules/pdfjs-dist/build/${name}`, import.meta.url),
      join(temporary, 'vendor', name),
    );
  Object.assign(globalThis, {
    ImageData,
    DOMMatrix,
    Path2D,
    document: {
      baseURI: pathToFileURL(`${temporary}/`).href,
      createElement: () => createCanvas(1, 1),
    },
  });
  await import('pdfjs-dist/legacy/build/pdf.mjs');
  const font = new Uint8Array(
      await readFile(
        new URL('../crates/pdf-studio-document/assets/DejaVuSans.ttf', import.meta.url),
      ),
    ),
    stores = new Set(),
    editors = new Set(),
    key = PDFName.of;
  after(async () => {
    for (const editor of editors) editor.free();
    await Promise.all([...stores].map(clearPdfRenderCache));
    await rm(temporary, { recursive: true, force: true });
  });

  async function fixture({
    ambiguous = false,
    long = true,
    legacy = false,
    attachment = false,
  } = {}) {
    const pdf = await PDFDocument.create(),
      first = pdf.addPage([200, 300]);
    const square = (x, name) =>
      pdf.context.obj({
        Type: 'Annot',
        Subtype: 'Square',
        Rect: [x, 20, 80, 70],
        C: [0, 0, 1],
        IC: [0, 0, 1],
        ...(long ? { PrivateReviewData: PDFString.of('source-only extension '.repeat(250)) } : {}),
        ...(name ? { NM: PDFString.of(name) } : {}),
      });
    if (ambiguous) {
      first.node.set(
        key('Annots'),
        pdf.context.obj([square(12.123456781, 'duplicate'), square(12.123456789, 'duplicate')]),
      );
    } else {
      const root = pdf.context.register(
        pdf.context.obj({
          Type: 'Annot',
          Subtype: 'Text',
          Rect: [100, 220, 120, 240],
          NM: PDFString.of('thread'),
          Contents: PDFString.of('Original root'),
        }),
      );
      const reply = pdf.context.obj({
        Type: 'Annot',
        Subtype: 'Text',
        Rect: [0.123456789, 0, 0.123456789, 0],
        NM: PDFString.of('direct-reply'),
        IRT: root,
        RT: 'R',
        Contents: PDFString.of('Original reply'),
        ...(long
          ? { PrivateReplyData: PDFString.of('retained reply extension '.repeat(250)) }
          : {}),
      });
      first.node.set(
        key('Annots'),
        pdf.context.obj([square(12.123456789, 'direct-square'), root, reply]),
      );
      pdf.addPage([200, 300]).node.set(key('Annots'), pdf.context.obj([square(11.987654321)]));
    }
    if (attachment) {
      await pdf.attach(new TextEncoder().encode('removable attachment'), 'evidence.txt');
      await pdf.flush();
      const spec = pdf.catalog
        .lookup(key('Names'))
        .lookup(key('EmbeddedFiles'))
        .lookup(key('Names'))
        .get(1);
      first.node.Annots().insert(
        0,
        pdf.context.obj({
          Type: 'Annot',
          Subtype: 'FileAttachment',
          Rect: [150, 250, 170, 270],
          FS: spec,
        }),
      );
    }
    const bytes = await pdf.save(),
      assets = new AssetStore();
    stores.add(assets);
    const pages = await importPdf(new File([bytes], 'Direct reviews.pdf'), assets, () => {}, 100, {
      lazy: true,
    });
    assert.ok(
      pages.every((page) => page.pdfImportedAnnotationIds.some((id) => id.startsWith('direct:'))),
    );
    assert.ok(pages.every((page) => page.pdfImportedAnnotationIds.every((id) => id.length < 32)));
    if (legacy) {
      const source = await PDFDocument.load(bytes);
      for (const page of pages) {
        const ids = new Map(
          source
            .getPage(page.pdfPage)
            .node.Annots()
            .asArray()
            .map((raw, index) => [annotationSourceIdentity(raw, index), raw.toString()]),
        );
        const records = (values) =>
          values.map((record) => ({
            ...record,
            ...(record.sourceAnnotationId
              ? { sourceAnnotationId: ids.get(record.sourceAnnotationId) }
              : {}),
            ...(record.replies ? { replies: records(record.replies) } : {}),
          }));
        page.annotations = records(page.annotations);
        page.pdfAnnotationBaseline = JSON.stringify(
          records(JSON.parse(page.pdfAnnotationBaseline)),
        );
        page.pdfImportedAnnotationIds = page.pdfImportedAnnotationIds.map((id) => ids.get(id));
      }
    }
    const document = newDocument();
    document.pages = pages;
    document.export.paper = 'original';
    document.export.margins = 0;
    const history = new History(document),
      editor = new engine.PdfEditorSession(bytes, '{}');
    editor.setFont(font);
    editors.add(editor);
    const changes = [];
    const studio = {
      assets,
      history,
      selectedId: pages[0].id,
      get document() {
        return history.document;
      },
      get page() {
        return this.document.pages.find((page) => page.id === this.selectedId);
      },
      processor: {
        async request(operation, payload) {
          assert.equal(operation, 'pdf-edit');
          const outcomes = JSON.parse(editor.apply(JSON.stringify(payload.commands)));
          const bytes = editor.saveCheckpoint();
          return {
            bytes,
            outcomes,
            info: JSON.parse(editor.inspect()),
            runs: JSON.parse(editor.textRuns(payload.page)),
            images: JSON.parse(editor.images(payload.page)),
            objects: JSON.parse(editor.objects(payload.page)),
            fonts: JSON.parse(editor.fonts()),
          };
        },
      },
      change(label, mutate, options) {
        const next = { ...this.document, export: { ...this.document.export } };
        mutate(next);
        history.commit(label, next);
        changes.push(options);
      },
      publish() {},
      progressUpdate() {},
      refreshThumbnails() {},
      renderPreview() {
        assert.fail('Metadata editing must keep the current preview');
      },
    };
    const editing = new PdfEditingWorkspace(studio);
    editing.font = font;
    return { studio, editing, changes, editor };
  }

  async function assembleNative(document, assets) {
    const bytes = new Uint8Array(
        await (await assets.get(document.pages[0].pdfSourceId)).arrayBuffer(),
      ),
      editor = new engine.PdfEditorSession(bytes, '{}');
    try {
      const outcomes = JSON.parse(
        editor.apply(
          JSON.stringify([
            { type: 'select_pages', pages: document.pages.map((page) => page.pdfPage) },
          ]),
        ),
      );
      return { bytes: editor.save(), info: JSON.parse(editor.inspect()), outcomes };
    } finally {
      editor.free();
    }
  }

  test('actual Wasm checkpoints rebase named, anonymous and reply identities without losing pending reviews', async () => {
    const { studio, editing, changes } = await fixture();
    const first = studio.document.pages[0],
      second = studio.document.pages[1];
    first.annotations = first.annotations.map((annotation) =>
      annotation.id === 'direct-square'
        ? updateAnnotation(annotation, { contents: 'Pending square comment' })
        : addReply(
            {
              ...annotation,
              replies: annotation.replies.map((reply) => ({
                ...reply,
                contents: 'Pending reply edit',
              })),
            },
            'Pending new reply',
          ),
    );
    second.annotations = second.annotations.map((annotation) =>
      updateAnnotation(annotation, { contents: 'Pending anonymous comment' }),
    );
    const before = structuredClone(studio.document),
      identities = (page) =>
        page.annotations.flatMap((annotation) => [
          annotation.id,
          ...annotation.replies.map((reply) => reply.id),
        ]);
    const eraseRefs = (value) =>
      JSON.parse(JSON.stringify(value), (key, value) =>
        key === 'sourceAnnotationId' ? undefined : value,
      );

    await editing.apply([{ type: 'set_metadata', metadata: { title: 'Checkpoint one' } }]);
    assert.deepEqual(changes[0].invalidatedPageIds, []);
    assert.deepEqual(
      studio.history.undoStack[0].document,
      before,
      'rebasing never mutates the undo revision',
    );
    for (const [index, page] of studio.document.pages.entries()) {
      assert.deepEqual(identities(page), identities(before.pages[index]));
      assert.deepEqual(eraseRefs(page.annotations), eraseRefs(before.pages[index].annotations));
      assert.deepEqual(
        eraseRefs(JSON.parse(page.pdfAnnotationBaseline)),
        eraseRefs(JSON.parse(before.pages[index].pdfAnnotationBaseline)),
      );
      assert.deepEqual(
        page.pdfImportedAnnotationIds,
        before.pages[index].pdfImportedAnnotationIds,
        'unchanged direct slots remain compact even though native numeric spelling changes',
      );
      const image = await renderPdfPagePreview(page, studio.assets, 300);
      const offset = (250 * image.width + 40) * 4;
      assert.deepEqual(
        [...image.pixels.slice(offset, offset + 4)],
        [255, 255, 255, 255],
        'the rebased native square appearance is removed exactly once',
      );
    }
    // The same retained native editor can checkpoint again; already-normalized
    // dictionaries do not lose their stable logical IDs or pending edits.
    await editing.apply([{ type: 'set_metadata', metadata: { title: 'Checkpoint two' } }]);
    const saved = await saveOriginalPdf(studio.document, studio.assets, {
      loadFont: async () => font,
    });
    const pdf = await PDFDocument.load(await saved.arrayBuffer());
    const annotations = pdf.getPages().map((page) =>
      page.node
        .Annots()
        .asArray()
        .map((raw) => pdf.context.lookup(raw)),
    );
    const text = (dict, name) => dict.lookup(key(name))?.decodeText?.() || '';
    assert.equal(
      annotations[0].length,
      4,
      'one square, one root, the existing reply and one new reply',
    );
    assert.equal(
      annotations[1].length,
      1,
      'the anonymous direct square is updated, never duplicated',
    );
    assert.equal(
      text(
        annotations[0].find((dict) => text(dict, 'NM') === 'direct-square'),
        'Contents',
      ),
      'Pending square comment',
    );
    assert.equal(
      text(
        annotations[0].find((dict) => text(dict, 'NM') === 'direct-reply'),
        'Contents',
      ),
      'Pending reply edit',
    );
    assert.equal(text(annotations[1][0], 'Contents'), 'Pending anonymous comment');
    assert.equal(
      annotations[0].filter((dict) => text(dict, 'Contents') === 'Pending new reply').length,
      1,
    );
    assert.equal(
      text(
        annotations[0].find((dict) => text(dict, 'NM') === 'direct-square'),
        'PrivateReviewData',
      ),
      'source-only extension '.repeat(250),
      'native review extensions survive without being copied into project identities',
    );
    assert.equal(
      text(
        annotations[0].find((dict) => text(dict, 'NM') === 'direct-reply'),
        'PrivateReplyData',
      ),
      'retained reply extension '.repeat(250),
    );
    assert.equal(JSON.stringify(studio.document).includes('source-only extension'), false);
    assert.equal(JSON.stringify(studio.document).includes('retained reply extension'), false);
  });

  test('removing an attachment shifts direct source slots without losing pending reviews or their baseline', async () => {
    const { studio, editing, changes, editor } = await fixture({ attachment: true });
    const page = studio.document.pages[0];
    page.annotations[0] = updateAnnotation(page.annotations[0], {
      contents: 'Pending review survives the slot shift',
    });
    const before = structuredClone(page),
      attachment = JSON.parse(editor.documentTools()).production.attachments[0];
    assert.equal(before.annotations[0].sourceAnnotationId, 'direct:1');
    assert.equal(before.annotations[1].replies[0].sourceAnnotationId, 'direct:3');
    let renders = 0;
    studio.renderPreview = () => renders++;
    await editing.apply([
      { type: 'production', command: { type: 'remove_attachment', id: attachment.id } },
    ]);
    const revised = studio.document.pages[0],
      baseline = JSON.parse(revised.pdfAnnotationBaseline);
    assert.equal(revised.annotations[0].id, before.annotations[0].id);
    assert.equal(revised.annotations[0].contents, 'Pending review survives the slot shift');
    assert.equal(revised.annotations[0].sourceAnnotationId, 'direct:0');
    assert.equal(revised.annotations[1].replies[0].sourceAnnotationId, 'direct:2');
    assert.equal(baseline[0].sourceAnnotationId, 'direct:0');
    assert.equal(baseline[0].contents, JSON.parse(before.pdfAnnotationBaseline)[0].contents);
    assert.deepEqual(
      changes[0].invalidatedPageIds,
      studio.document.pages.map((page) => page.id),
    );
    assert.equal(renders, 1);
    const image = await renderPdfPagePreview(revised, studio.assets, 300),
      offset = (250 * image.width + 40) * 4;
    assert.deepEqual([...image.pixels.slice(offset, offset + 4)], [255, 255, 255, 255]);
    const saved = await saveOriginalPdf(studio.document, studio.assets, {
        loadFont: async () => font,
      }),
      pdf = await PDFDocument.load(await saved.arrayBuffer()),
      annotations = pdf
        .getPage(0)
        .node.Annots()
        .asArray()
        .map((raw) => pdf.context.lookup(raw));
    assert.equal(annotations.length, 3);
    assert.equal(
      annotations.some((dict) => dict.get(key('Subtype'))?.toString() === '/FileAttachment'),
      false,
    );
    assert.equal(
      annotations
        .find((dict) => dict.get(key('NM'))?.decodeText?.() === 'direct-square')
        .get(key('Contents'))
        .decodeText(),
      'Pending review survives the slot shift',
    );
  });

  test('ambiguous direct review mappings reject the revision without storing bytes or changing history', async () => {
    const { studio, editing } = await fixture({ ambiguous: true }),
      before = studio.document,
      assetCount = studio.assets.memory.size;
    await assert.rejects(
      editing.apply([{ type: 'set_metadata', metadata: { title: 'Unmatched' } }]),
      /could not be matched unambiguously/,
    );
    assert.equal(studio.document, before);
    assert.equal(studio.history.undoStack.length, 0);
    assert.equal(studio.assets.memory.size, assetCount);
  });

  test('duplicate project views rebase their shared native identities while retaining independent pending comments', async () => {
    const { studio, editing } = await fixture({ legacy: true, long: false });
    const original = studio.document.pages[0],
      duplicate = structuredClone(original);
    duplicate.id = crypto.randomUUID();
    original.annotations[0] = updateAnnotation(original.annotations[0], {
      contents: 'First project instance',
    });
    duplicate.annotations[0] = updateAnnotation(duplicate.annotations[0], {
      contents: 'Second project instance',
    });
    studio.document.pages.push(duplicate);
    const originalRef = original.annotations[0].sourceAnnotationId;
    await editing.apply([{ type: 'set_metadata', metadata: { title: 'Shared source' } }]);
    const [first, , last] = studio.document.pages;
    assert.equal(first.annotations[0].contents, 'First project instance');
    assert.equal(last.annotations[0].contents, 'Second project instance');
    assert.equal(first.annotations[0].sourceAnnotationId, last.annotations[0].sourceAnnotationId);
    assert.notEqual(first.annotations[0].sourceAnnotationId, originalRef);
    assert.deepEqual(first.pdfImportedAnnotationIds, last.pdfImportedAnnotationIds);
    assert.equal(first.id, original.id);
    assert.equal(last.id, duplicate.id);
    assert.ok(
      first.pdfImportedAnnotationIds.every((id) => id.length < 32),
      'legacy raw IDs migrate to compact identities',
    );
    const saved = await saveOriginalPdf(studio.document, studio.assets, {
      loadFont: async () => font,
      assembleNative,
    });
    const pdf = await PDFDocument.load(await saved.arrayBuffer());
    for (const [index, contents] of [
      [0, 'First project instance'],
      [2, 'Second project instance'],
    ]) {
      const annotations = pdf
        .getPage(index)
        .node.Annots()
        .asArray()
        .map((raw) => pdf.context.lookup(raw));
      assert.equal(annotations.length, 3);
      assert.equal(
        annotations
          .find((dict) => dict.get(key('NM'))?.decodeText?.() === 'direct-square')
          .get(key('Contents'))
          .decodeText(),
        contents,
      );
    }
  });

  test('legacy raw direct identities support preview and both original and assembled saves before migration', async () => {
    const { studio } = await fixture({ legacy: true, long: false }),
      first = studio.document.pages[0];
    await clearPdfRenderCache(studio.assets);
    registerPdfRenderSources(studio.assets, studio.document.pages);
    first.annotations[0] = updateAnnotation(first.annotations[0], {
      contents: 'Legacy pending comment',
    });
    const image = await renderPdfPagePreview(first, studio.assets, 300),
      offset = (250 * image.width + 40) * 4;
    assert.deepEqual([...image.pixels.slice(offset, offset + 4)], [255, 255, 255, 255]);
    for (const duplicate of [false, true]) {
      if (duplicate) {
        const copy = structuredClone(first);
        copy.id = crypto.randomUUID();
        studio.document.pages.push(copy);
      }
      const saved = await saveOriginalPdf(studio.document, studio.assets, {
          loadFont: async () => font,
          assembleNative,
        }),
        pdf = await PDFDocument.load(await saved.arrayBuffer());
      for (const index of duplicate ? [0, 2] : [0]) {
        const annotations = pdf
          .getPage(index)
          .node.Annots()
          .asArray()
          .map((raw) => pdf.context.lookup(raw));
        assert.equal(annotations.length, 3);
        assert.equal(
          annotations
            .find((dict) => dict.get(key('NM'))?.decodeText?.() === 'direct-square')
            .get(key('Contents'))
            .decodeText(),
          'Legacy pending comment',
        );
      }
    }
  });

  test('ambiguous legacy direct identities cannot silently strip either native occurrence', async () => {
    const pdf = await PDFDocument.create(),
      page = pdf.addPage(),
      annotation = pdf.context.obj({ Type: 'Annot', Subtype: 'Square', Rect: [0, 0, 20, 20] });
    page.node.set(key('Annots'), pdf.context.obj([annotation, annotation.clone()]));
    assert.throws(
      () => stripManagedAnnotations(page, [annotation.toString()]),
      /identity is ambiguous/,
    );
    assert.equal(page.node.Annots().size(), 2);
    stripManagedAnnotations(page, ['direct:0']);
    assert.equal(
      page.node.Annots().size(),
      1,
      'compact identities distinguish identical dictionaries in one immutable source',
    );
  });
}
