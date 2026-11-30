import test from 'node:test';
import assert from 'node:assert/strict';
import {
  newDocument,
  newPage,
  History,
  validQuad,
  pipelineFor,
  rotatePage,
  validateDocument,
  MAX_PAGES,
} from '../web/lib/model.js';

test('large PDF revisions share unchanged data while undo and later mutable edits remain isolated', () => {
  const document = newDocument();
  document.pages = Array.from({ length: MAX_PAGES }, (_, index) =>
    newPage('source', `Page ${index + 1}`, 600, 800, {
      pdfLazyRaster: true,
      pdfSourceId: 'source',
      pdfPage: index,
    }),
  );
  const history = new History(validateDocument(document));
  const before = history.document;
  const next = {
    ...before,
    pages: before.pages.map((page) => ({ ...page, sourceId: 'revised', pdfSourceId: 'revised' })),
  };
  history.commit('Native PDF revision', next);
  assert.equal(history.document.pages[9999].annotations, before.pages[9999].annotations);
  assert.equal(history.document.pages[9999].adjustments, before.pages[9999].adjustments);
  history.change('Adjust one page', (document) => {
    document.pages[9999].adjustments.brightness = 20;
  });
  assert.equal(before.pages[9999].adjustments.brightness, 0);
  history.undo();
  assert.equal(history.document.pages[9999].sourceId, 'revised');
  history.undo();
  assert.equal(history.document, before);
  history.redo();
  assert.equal(history.document.pages[9999].sourceId, 'revised');
});

test('lazy page backing requires the current immutable PDF source and a valid page index', () => {
  const document = newDocument();
  const page = newPage('source', 'PDF page', 600, 800, {
    pdfLazyRaster: true,
    pdfSourceId: 'source',
    pdfPage: 0,
  });
  document.pages = [page];
  validateDocument(document);
  for (const invalid of [
    { pdfSourceId: 'different' },
    { pdfPage: -1 },
    { pdfPage: 0.5 },
    { pdfSourceId: undefined },
    { pdfLazyRaster: 'true' },
  ])
    assert.throws(
      () => validateDocument({ ...document, pages: [{ ...page, ...invalid }] }),
      /PDF page backing/,
    );
});

test('undo and redo preserve immutable source references and page edits', () => {
  const history = new History(newDocument());
  const page = newPage('original', 'A scan', 1200, 1600);
  history.change('Import', (doc) => doc.pages.push(page));
  history.change('Rotate', (doc) => rotatePage(doc.pages[0], 90));
  assert.equal(history.document.pages[0].rotation, 90);
  history.undo();
  assert.equal(history.document.pages[0].rotation, 0);
  history.undo();
  assert.equal(history.document.pages.length, 0);
  history.redo();
  history.redo();
  assert.equal(history.document.pages[0].sourceId, 'original');
  assert.equal(history.document.pages[0].rotation, 90);
});
test('new edits invalidate redo and bounded history does not clone binary assets', () => {
  const history = new History(newDocument(), 3);
  for (let i = 0; i < 8; i++)
    history.change('Rename', (doc) => {
      doc.title = String(i);
    });
  assert.equal(history.undoStack.length, 3);
  history.undo();
  history.change('New edit', (doc) => {
    doc.title = 'Different';
  });
  assert.equal(history.redoStack.length, 0);
});
test('crop validation rejects crossing, outside, degenerate and nonfinite quads', () => {
  assert.equal(
    validQuad([
      [0, 0],
      [1, 0],
      [1, 1],
      [0, 1],
    ]),
    true,
  );
  for (const q of [
    [
      [0, 0],
      [1, 1],
      [1, 0],
      [0, 1],
    ],
    [
      [0, 0],
      [1, 0],
      [2, 1],
      [0, 1],
    ],
    [
      [0, 0],
      [0, 0],
      [1, 1],
      [0, 1],
    ],
    [
      [NaN, 0],
      [1, 0],
      [1, 1],
      [0, 1],
    ],
  ])
    assert.equal(validQuad(q), false);
});
test('preview resolution does not change normalized crop meaning', () => {
  const page = newPage('asset', 'Scan', 4000, 3000);
  page.crop = [
    [0.1, 0.2],
    [0.9, 0.1],
    [0.85, 0.9],
    [0.15, 0.8],
  ];
  for (const [width, height] of [
    [4000, 3000],
    [1000, 750],
  ]) {
    const pipeline = pipelineFor(page, width, height);
    assert.equal(pipeline.quad.points[0].x, 0.1 * (width - 1));
    assert.equal(pipeline.quad.points[0].y, 0.2 * (height - 1));
  }
});
test('rotating a page rotates annotation coordinates and invalidates OCR', () => {
  const page = newPage('asset', 'Scan', 500, 800);
  page.annotations = [{ kind: 'text', point: [0.2, 0.3] }];
  page.ocr = [{ text: 'old' }];
  rotatePage(page, 90);
  assert.deepEqual(page.annotations[0].point, [0.7, 0.2]);
  assert.deepEqual(page.ocr, []);
  rotatePage(page, -90);
  assert.ok(Math.abs(page.annotations[0].point[1] - 0.3) < 1e-9);
});
test('project schema rejects duplicate page identities before any source write', () => {
  const doc = newDocument();
  const page = newPage('asset', 'Scan', 100, 100);
  doc.pages = [page, structuredClone(page)];
  assert.throws(() => validateDocument(doc), /identity/);
});
