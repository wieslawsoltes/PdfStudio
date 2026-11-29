import test, { after } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, mkdir, copyFile, readFile, rm } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { pathToFileURL } from 'node:url';
import { createCanvas, ImageData, DOMMatrix, Path2D } from '@napi-rs/canvas';
import { PDFDocument, PDFName, PDFHexString } from 'pdf-lib';
import { PdfEditingWorkspace } from '../web/lib/pdf-editing.js';
import { AssetStore } from '../web/lib/storage.js';
import { importPdf } from '../web/lib/pdf.js';
import { newDocument, clone } from '../web/lib/model.js';
import { createAnnotation, addReply } from '../web/lib/annotations.js';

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
  } else revised.getPage(0).setCropBox(10, 10, 80, 120);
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
    history = [];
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
        return { bytes: revisedBytes.slice(), info: clone(info), runs: [], images: [] };
      },
    },
    change(_label, mutation) {
      const candidate = clone(this.document);
      mutation(candidate);
      history.push(this.document);
      this.document = candidate;
    },
    progressUpdate() {},
    publish() {},
    async renderPreview() {},
    async refreshThumbnails() {},
  };
  const editing = new PdfEditingWorkspace(studio);
  editing.font = font;
  return { studio, editing, requests, history, original };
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
  await editing.apply([{ type: 'set_crop_box', page: 0, rect: [10, 10, 90, 130] }]);
  assert.deepEqual(studio.document.pages[1].annotations, [pending]);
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
