import test, { after } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, mkdir, copyFile, readFile, rm } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { pathToFileURL } from 'node:url';
import { createCanvas, ImageData, DOMMatrix, Path2D, loadImage } from '@napi-rs/canvas';
import { PDFDocument, PDFName, PDFHexString } from 'pdf-lib';
import { PdfEditingWorkspace } from '../web/lib/pdf-editing.js';
import { AssetStore } from '../web/lib/storage.js';
import { importPdf } from '../web/lib/pdf.js';
import { newDocument, clone } from '../web/lib/model.js';
import { createAnnotation, addReply } from '../web/lib/annotations.js';
import { decodeImage } from '../web/lib/images.js';

const temporary = await mkdtemp(join(tmpdir(), 'pdf-studio-workspace-editing-'));
await mkdir(join(temporary, 'vendor'));
for (const name of ['pdf.mjs', 'pdf.worker.mjs'])
  await copyFile(
    new URL(`../node_modules/pdfjs-dist/build/${name}`, import.meta.url),
    join(temporary, 'vendor', name),
  );
const font = new Uint8Array(
  await readFile(new URL('../crates/pdf-studio-document/assets/DejaVuSans.ttf', import.meta.url)),
);
Object.assign(globalThis, {
  ImageData,
  DOMMatrix,
  Path2D,
  document: {
    baseURI: pathToFileURL(`${temporary}/`).href,
    createElement: (name) => {
      assert.equal(name, 'canvas');
      return createCanvas(1, 1);
    },
  },
});
// Install the same Node compatibility shims used by the PDF rendering suite;
// the browser module itself intentionally targets modern browser built-ins.
await import('pdfjs-dist/legacy/build/pdf.mjs');
after(() => rm(temporary, { recursive: true, force: true }));

async function workspace(changeKind = 'annotation') {
  const pdf = await PDFDocument.create();
  pdf.addPage([100, 150]);
  pdf.addPage([100, 150]);
  const original = new Uint8Array(await pdf.save());
  const assets = new AssetStore();
  const pages = await importPdf(
    new File([original], 'Shared source.pdf', { type: 'application/pdf' }),
    assets,
  );
  const document = newDocument();
  document.pages = pages;
  const revised = await PDFDocument.load(original);
  if (changeKind === 'annotation') {
    const page = revised.getPage(0);
    const annotation = revised.context.register(
      revised.context.obj({
        Type: 'Annot',
        Subtype: 'Text',
        Rect: [10, 100, 34, 124],
        NM: PDFHexString.fromText('native-target-note'),
        Contents: PDFHexString.fromText('Native target change'),
        P: page.ref,
      }),
    );
    page.node.set(PDFName.of('Annots'), revised.context.obj([annotation]));
  } else if (changeKind === 'crop') revised.getPage(0).setCropBox(10, 10, 80, 120);
  else revised.setTitle('Updated metadata');
  const revisedBytes = new Uint8Array(await revised.save());
  const info = {
    metadata: {},
    pages: [{ index: 0 }, { index: 1 }],
    fields: [],
    bookmarks: [],
    has_signatures: false,
    warnings: [],
  };
  const requests = [],
    history = [],
    effects = { changes: [], renders: 0 };
  const studio = {
    document,
    assets,
    selectedId: pages[0].id,
    get page() {
      return this.document.pages.find((page) => page.id === this.selectedId);
    },
    processor: {
      request: async (operation, payload) => {
        requests.push({ operation, payload });
        return {
          bytes: revisedBytes.slice(),
          info: {
            ...clone(info),
            warnings: operation === 'pdf-edit' ? ['Source revision advisory'] : [],
          },
          runs: [],
          images: [],
          outcomes:
            operation === 'pdf-edit' ? [{ warnings: ['Review the edited appearance'] }] : [],
        };
      },
    },
    change(_label, mutation, options) {
      effects.changes.push(options);
      const candidate = clone(this.document);
      mutation(candidate);
      history.push(this.document);
      this.document = candidate;
    },
    progressUpdate() {},
    publish() {},
    async renderPreview() {
      effects.renders++;
    },
    async refreshThumbnails() {},
  };
  const editing = new PdfEditingWorkspace(studio);
  editing.font = font;
  return { studio, editing, requests, history, original, effects };
}
const nativeCommand = {
  type: 'add_annotation',
  page: 0,
  annotation: {
    kind: 'note',
    rect: [10, 100, 34, 124],
    contents: 'Native target change',
    name: 'native-target-note',
  },
};

test('failed PDF inspections publish a new epoch even when their error repeats', async () => {
  const { studio, editing, history } = await workspace();
  const { inspectionEpoch: initialEpoch, ...before } = editing.snapshot();
  assert.equal(initialEpoch, 0);
  let attempts = 0;
  studio.processor.request = async (operation) => {
    assert.equal(operation, 'pdf-inspect');
    attempts++;
    throw new Error('Malformed PDF content');
  };
  for (let expected = 1; expected <= 2; expected++) {
    await assert.rejects(editing.refresh(), /Malformed PDF content/);
    const { inspectionEpoch, ...after } = editing.snapshot();
    assert.equal(inspectionEpoch, expected);
    assert.deepEqual(after, before);
  }
  assert.equal(attempts, 2);
  assert.equal(history.length, 0);
});

test('password form fields never retain an editable secret draft or submit persisted values', async () => {
  const { editing, requests } = await workspace();
  await editing.refresh();
  editing.info.fields = [
    {
      name: 'credentials.password',
      field_type: 'Tx',
      flags: 1 << 13,
      editable: true,
      value: { kind: 'text', value: '' },
    },
  ];
  editing.draft.fieldName = 'credentials.password';
  const requestCount = requests.length;
  assert.throws(() => editing.option('fieldValue', 'do-not-retain'), /transient/);
  assert.equal(editing.draft.fieldValue, '');
  editing.draft.fieldValue = 'stale-secret';
  assert.equal(editing.snapshot().draft.fieldValue, '');
  await assert.rejects(editing.action('pdf-set-field'), /transient/);
  assert.equal(editing.draft.fieldValue, '');
  assert.equal(requests.length, requestCount);
});

function recognized(page, text) {
  page.ocr = [{ text, box: [0.1, 0.2, 0.5, 0.05], confidence: 98 }];
  page.ocrText = text;
}

test('native annotation editing refuses to overwrite pending review edits on its target page', async () => {
  const { studio, editing, requests, history } = await workspace();
  const pending = createAnnotation('note', { point: [0.4, 0.5], contents: 'Unsaved review' });
  studio.page.annotations.push(pending);
  const before = studio.document,
    assetsBefore = studio.assets.memory.size;
  await assert.rejects(editing.apply([nativeCommand]), /pending review edits/);
  assert.equal(studio.document, before);
  assert.deepEqual(studio.page.annotations, [pending]);
  assert.equal(requests.length, 0, 'rejection must precede worker/source processing');
  assert.equal(history.length, 0);
  assert.equal(studio.assets.memory.size, assetsBefore);
});

test('native annotation edits preserve unsaved threads on another page of the same PDF source', async () => {
  const { studio, editing, requests, history } = await workspace();
  const thread = addReply(
    createAnnotation('note', { point: [0.4, 0.5], contents: 'Unsaved review on page 2' }),
    'Keep this reply',
    { author: 'Reviewer' },
  );
  studio.document.pages[1].annotations.push(thread);
  recognized(studio.document.pages[0], 'Recognized page one');
  recognized(studio.document.pages[1], 'Recognized page two');
  const before = clone(studio.document),
    sourceId = studio.page.pdfSourceId;
  await editing.apply([nativeCommand]);
  assert.equal(history.length, 1);
  assert.deepEqual(
    studio.document.pages.map((page) => page.id),
    before.pages.map((page) => page.id),
  );
  assert.equal(studio.document.pages[0].annotations[0].contents, 'Native target change');
  assert.deepEqual(studio.document.pages[1].annotations, [thread]);
  for (let index = 0; index < 2; index++) {
    assert.deepEqual(studio.document.pages[index].ocr, before.pages[index].ocr);
    assert.equal(studio.document.pages[index].ocrText, before.pages[index].ocrText);
  }
  assert.equal(
    studio.document.pages[1].pdfAnnotationBaseline,
    '[]',
    'pending review must not become an already-saved source baseline',
  );
  assert.notEqual(studio.page.pdfSourceId, sourceId);
  assert.equal(studio.document.pages[0].pdfSourceId, studio.document.pages[1].pdfSourceId);
  assert.equal(requests.filter((request) => request.operation === 'pdf-edit').length, 1);
  studio.document = history.pop();
  assert.deepEqual(
    studio.document,
    before,
    'undo must restore the prior source and complete review thread',
  );
});

test('page-box edits preserve review on other pages and guard only the affected page', async () => {
  const { studio, editing, requests } = await workspace('crop');
  const pending = createAnnotation('note', {
    point: [0.4, 0.5],
    contents: 'Page 2 remains unchanged',
  });
  studio.document.pages[1].annotations.push(pending);
  recognized(studio.document.pages[0], 'Crop invalidates these old coordinates');
  recognized(studio.document.pages[1], 'Unchanged searchable page two');
  const unaffectedOcr = clone(studio.document.pages[1].ocr);
  await editing.apply([{ type: 'set_crop_box', page: 0, rect: [10, 10, 90, 130] }]);
  assert.deepEqual(studio.document.pages[1].annotations, [pending]);
  assert.deepEqual(
    studio.document.pages[0].ocr,
    [],
    'changed page geometry invalidates its OCR coordinates',
  );
  assert.equal(studio.document.pages[0].ocrText || '', '');
  assert.deepEqual(studio.document.pages[1].ocr, unaffectedOcr);
  assert.equal(studio.document.pages[1].ocrText, 'Unchanged searchable page two');
  assert.equal(studio.document.pages[0].pdfWidth, 80);
  const before = studio.document,
    count = requests.length;
  await assert.rejects(
    editing.apply([{ type: 'set_crop_box', page: 1, rect: [10, 10, 90, 130] }]),
    /Remove review annotations/,
  );
  assert.equal(studio.document, before);
  assert.equal(requests.length, count);
});

test('metadata-only native revisions retain every searchable OCR layer and transcript', async () => {
  const { studio, editing, effects } = await workspace('metadata');
  recognized(studio.document.pages[0], 'First searchable page');
  recognized(studio.document.pages[1], 'Second searchable page');
  const before = clone(studio.document);
  assert.equal(editing.lastEditTimings, null);
  await editing.apply([{ type: 'set_metadata', metadata: { title: 'Updated metadata' } }]);
  const timings = editing.lastEditTimings;
  assert.ok(Object.isFrozen(timings));
  assert.ok(Object.values(timings).every((value) => Number.isFinite(value) && value >= 0));
  assert.equal(timings.previewMs, 0, 'skipped preview work records no render duration');
  assert.ok(
    Math.abs(
      timings.totalMs -
        Object.entries(timings).reduce(
          (sum, [key, duration]) => sum + (key === 'totalMs' ? 0 : duration),
          0,
        ),
    ) < 1e-6,
    'recorded stages account for the complete successful edit',
  );
  assert.throws(() => {
    editing.lastEditTimings = {};
  }, TypeError);
  assert.deepEqual(effects.changes[0].invalidatedPageIds, []);
  assert.equal(effects.renders, 0, 'metadata does not rasterize the selected page');
  for (let index = 0; index < 2; index++) {
    assert.deepEqual(studio.document.pages[index].ocr, before.pages[index].ocr);
    assert.equal(studio.document.pages[index].ocrText, before.pages[index].ocrText);
  }
  assert.ok(studio.page.pdfEditWarnings.includes('Source revision advisory'));
  assert.ok(studio.page.pdfEditWarnings.includes('Review the edited appearance'));
  await editing.refresh();
  assert.ok(editing.snapshot().info.warnings.includes('Source revision advisory'));
  assert.ok(editing.snapshot().info.warnings.includes('Review the edited appearance'));
  assert.deepEqual(
    studio.document.pages.map((page) => page.sourceId),
    before.pages.map((page) => page.sourceId),
    'metadata changes reuse every existing raster preview',
  );
  studio.processor.request = async () => {
    throw new Error('Engine rejected the next edit');
  };
  await assert.rejects(
    editing.apply([{ type: 'set_metadata', metadata: { title: 'Rejected metadata' } }]),
    /Engine rejected/,
  );
  assert.equal(
    editing.lastEditTimings,
    timings,
    'failed edits never replace successful diagnostics',
  );
});

test('native object edits rerender only affected source pages and preserve duplicate project page identities', async () => {
  const { studio, editing, history, effects } = await workspace('metadata');
  const duplicate = clone(studio.document.pages[0]);
  duplicate.id = crypto.randomUUID();
  studio.document.pages.push(duplicate);
  for (const [index, page] of studio.document.pages.entries()) recognized(page, `OCR ${index}`);
  const review = createAnnotation('note', {
    point: [0.2, 0.3],
    contents: 'Review remains editable',
  });
  studio.document.pages[0].annotations.push(review);
  const before = clone(studio.document),
    assetsBefore = studio.assets.memory.size;
  await editing.apply([
    {
      type: 'edit_objects',
      page: 0,
      targets: [{ id: 'fixture', fingerprint: 'fixture-hash' }],
      edit: { type: 'transform', matrix: [1, 0, 0, 1, 5, 0] },
    },
  ]);
  assert.deepEqual(effects.changes[0].invalidatedPageIds, [before.pages[0].id, duplicate.id]);
  assert.equal(effects.renders, 1);
  assert.deepEqual(
    studio.document.pages.map((page) => page.id),
    before.pages.map((page) => page.id),
  );
  assert.notEqual(studio.document.pages[0].sourceId, before.pages[0].sourceId);
  assert.equal(
    studio.document.pages[2].sourceId,
    studio.document.pages[0].sourceId,
    'duplicate views share the single refreshed page preview',
  );
  assert.equal(
    studio.document.pages[1].sourceId,
    before.pages[1].sourceId,
    'unaffected page preview bytes are reused',
  );
  assert.equal(
    studio.assets.memory.size - assetsBefore,
    1,
    'one revised PDF with no persisted page raster, regardless of source page count',
  );
  assert.ok(
    studio.document.pages.every(
      (page) => page.pdfSourceId === studio.document.pages[0].pdfSourceId,
    ),
  );
  assert.deepEqual(studio.document.pages[0].annotations, [review]);
  assert.deepEqual(studio.document.pages[0].ocr, []);
  assert.deepEqual(studio.document.pages[2].ocr, []);
  assert.deepEqual(studio.document.pages[1].ocr, before.pages[1].ocr);
  assert.equal(history.length, 1);
  studio.document = history.pop();
  assert.deepEqual(studio.document, before);
});

test('cross-page object copy invalidates only its destination OCR while cut invalidates both pages', async () => {
  for (const removeOriginal of [false, true]) {
    const { studio, editing, effects } = await workspace('metadata');
    recognized(studio.document.pages[0], 'Source OCR');
    recognized(studio.document.pages[1], 'Destination OCR');
    const before = clone(studio.document);
    await editing.apply([
      {
        type: 'edit_objects',
        page: 0,
        targets: [{ id: 'fixture', fingerprint: 'fixture-hash' }],
        edit: {
          type: 'copy_to_page',
          page: 1,
          matrix: [1, 0, 0, 1, 12, 12],
          remove_original: removeOriginal,
        },
      },
    ]);
    assert.deepEqual(studio.document.pages[1].ocr, []);
    assert.deepEqual(studio.document.pages[0].ocr, removeOriginal ? [] : before.pages[0].ocr);
    assert.equal(studio.document.pages[0].sourceId === before.pages[0].sourceId, !removeOriginal);
    assert.equal(effects.renders, Number(removeOriginal));
    assert.deepEqual(
      effects.changes[0].invalidatedPageIds,
      before.pages.filter((_, index) => removeOriginal || index === 1).map((page) => page.id),
    );
  }
});

test('a late native PDF edit cannot commit after the active page or document changes', async () => {
  for (const change of ['page', 'document']) {
    const { studio, editing, history } = await workspace('metadata');
    const request = studio.processor.request,
      before = studio.document,
      assetsBefore = studio.assets.memory.size;
    studio.processor.request = async (...args) => {
      const result = await request(...args);
      if (change === 'page') studio.selectedId = studio.document.pages[1].id;
      else studio.document = clone(studio.document);
      return result;
    };
    await assert.rejects(
      editing.apply([{ type: 'set_metadata', metadata: { title: 'Late edit' } }]),
      /selected document changed/,
    );
    assert.equal(editing.lastEditTimings, null);
    assert.equal(history.length, 0);
    assert.equal(
      studio.assets.memory.size,
      assetsBefore,
      'stale response is rejected before importing new source assets',
    );
    if (change === 'page') assert.equal(studio.document, before);
  }
});

test('attachment removal and sanitization invalidate native attachment appearances', async () => {
  for (const command of [
    { type: 'remove_attachment', id: 'attachment-1' },
    { type: 'sanitize', options: { attachments: true, comments: false } },
  ]) {
    const { studio, editing, effects } = await workspace('metadata');
    const pending = createAnnotation('note', {
      point: [0.4, 0.5],
      contents: 'Keep pending review',
    });
    studio.document.pages[1].annotations.push(pending);
    await editing.apply([{ type: 'production', command }]);
    assert.deepEqual(
      effects.changes[0].invalidatedPageIds,
      studio.document.pages.map((page) => page.id),
    );
    assert.equal(effects.renders, 1, 'removed FileAttachment appearances require fresh pixels');
    assert.deepEqual(studio.document.pages[1].annotations, [pending]);
  }
});

test('native image replacement preserves PNG alpha while scan decoding retains its white background', async () => {
  const originalBitmapDecoder = globalThis.createImageBitmap;
  globalThis.createImageBitmap = async (blob) => loadImage(Buffer.from(await blob.arrayBuffer()));
  try {
    const canvas = createCanvas(2, 1);
    canvas
      .getContext('2d')
      .putImageData(new ImageData(new Uint8ClampedArray([255, 0, 0, 128, 0, 0, 0, 0]), 2, 1), 0, 0);
    const file = new File([canvas.toBuffer('image/png')], 'Transparent.png', { type: 'image/png' });
    const scan = await decodeImage(file);
    assert.deepEqual([scan.pixels[3], scan.pixels[7]], [255, 255]);
    const { studio, editing } = await workspace();
    await editing.refresh();
    studio.tool = 'pdf-object';
    editing.objectEditing.inspect(
      [
        {
          id: 'image',
          fingerprint: 'image-fingerprint',
          kind: 'image',
          bounds: [10, 20, 30, 40],
          editable: true,
          capabilities: { replace_image: true },
        },
      ],
      ++editing.epoch,
    );
    editing.objectEditing.select(['image']);
    // Object replacement does not depend on unused legacy placement fields.
    editing.draft.x = '';
    editing.draft.imageWidth = '';
    let captured;
    editing.apply = async (_commands, _label, payload) => {
      captured = payload;
      return { outcomes: [{ object_ids: ['image'] }] };
    };
    await editing.image(file, true, editing.imageRequest(true));
    assert.equal(captured.imageFormat, 'rgba');
    assert.deepEqual(captured.imageTarget, { id: 'image', fingerprint: 'image-fingerprint' });
    assert.deepEqual([captured.imageWidth, captured.imageHeight], [2, 1]);
    assert.deepEqual([captured.imageBytes[3], captured.imageBytes[7]], [128, 0]);
    assert.equal(captured.imageRect, undefined);
  } finally {
    if (originalBitmapDecoder) globalThis.createImageBitmap = originalBitmapDecoder;
    else delete globalThis.createImageBitmap;
  }
});
