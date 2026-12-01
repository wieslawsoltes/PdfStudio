import test from 'node:test';
import assert from 'node:assert/strict';
import { createCanvas, ImageData } from '@napi-rs/canvas';
import { StudioController } from '../web/lib/controller.js';
import { installCommands } from '../web/lib/commands.js';
import {
  History,
  newDocument,
  newPage,
  pipelineFor,
  rotatePage,
  validateDocument,
} from '../web/lib/model.js';
import { Camera } from '../web/lib/camera.js';
import { PagePreviewScheduler } from '../web/lib/page-previews.js';
import { OcrEngine } from '../web/lib/ocr.js';

Object.assign(globalThis, {
  ImageData,
  document: {
    baseURI: 'https://example.com/PdfStudio/',
    createElement: (name) => {
      assert.equal(name, 'canvas');
      return createCanvas(1, 1);
    },
  },
});
const deferred = () => {
  let resolve, reject;
  const promise = new Promise((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
};
const pixels = (width = 10, height = 20) => ({
  width,
  height,
  pixels: new Uint8ClampedArray(width * height * 4).fill(255),
});
function editor(count = 1) {
  const doc = newDocument();
  doc.pages = Array.from({ length: count }, (_, i) =>
    newPage(`source-${i}`, `Page ${i + 1}`, 600, 800),
  );
  const studio = Object.create(StudioController.prototype),
    events = { save: 0, publish: 0, render: 0, preview: 0, thumbnail: 0, errors: [] };
  Object.assign(studio, {
    history: new History(doc),
    assets: {},
    processor: { request: async () => true },
    selectedId: doc.pages[0]?.id || null,
    selection: new Set(doc.pages.slice(0, 1).map((p) => p.id)),
    tool: 'select',
    zoom: 1,
    draftCrop: null,
    compare: false,
    busy: false,
    progress: 0,
    status: '',
    error: null,
    cameraOpen: false,
    previewEpoch: 0,
    interactionEpoch: 0,
    lastEdit: null,
    annotationText: 'Text',
    annotationSize: 16,
    annotationColor: '#112233',
    ocrLanguage: 'eng',
    progressUpdate(message, progress) {
      this.status = message;
      this.progress = progress;
    },
    runtime: {
      studioClearPreview() {},
      studioSetPreview() {
        events.preview++;
      },
      studioSetThumbnail() {
        events.thumbnail++;
      },
    },
    camera: {
      epoch: 0,
      stop() {
        this.epoch++;
      },
    },
    scheduleSave() {
      events.save++;
    },
    publish() {
      events.publish++;
    },
    scheduleRender() {
      this.previewEpoch++;
      events.render++;
    },
    async refreshThumbnails() {},
    fail(error) {
      events.errors.push(error);
      this.error = error.message;
    },
  });
  return {
    studio,
    events,
    dispatch: installCommands(studio, { files: { click() {} }, project: { click() {} } }),
  };
}

test('state echoes preserve OCR and do not create history or schedule another render', () => {
  const { studio, events, dispatch } = editor();
  studio.page.ocr = [{ text: 'recognized' }];
  studio.page.ocrText = 'recognized';
  for (const command of [
    { type: 'preset', value: 'original' },
    { type: 'adjust', key: 'brightness', value: 0 },
    { type: 'adjust', key: 'lens', value: 0 },
    { type: 'crop-aspect', value: 'auto' },
    { type: 'rename-document', value: studio.document.title },
    { type: 'export-option', key: 'dpi', value: 200 },
  ])
    dispatch(command);
  assert.equal(studio.history.undoStack.length, 0);
  assert.equal(events.render, 0);
  assert.equal(events.save, 0);
  assert.equal(studio.page.ocrText, 'recognized');
  dispatch({ type: 'rename-document', value: 'Zażółć — invoices' });
  dispatch({ type: 'preset', value: 'bw' });
  assert.equal(studio.document.title, 'Zażółć — invoices');
  assert.equal(pipelineFor(studio.page, 600, 800).filter, 'black_white');
  assert.equal(studio.page.ocrText, '');
});

test('coalescing ends at undo and page selection boundaries', () => {
  const { studio, dispatch } = editor(2);
  dispatch({ type: 'rename-document', value: 'A' });
  dispatch({ type: 'rename-document', value: 'AB' });
  assert.equal(studio.history.undoStack.length, 1);
  dispatch({ type: 'undo' });
  dispatch({ type: 'rename-document', value: 'C' });
  dispatch({ type: 'undo' });
  assert.equal(studio.document.title, 'Untitled document');
  const [first, second] = studio.document.pages;
  dispatch({ type: 'adjust', key: 'brightness', value: 10 });
  dispatch({ type: 'select-page', id: second.id });
  dispatch({ type: 'adjust', key: 'brightness', value: 20 });
  dispatch({ type: 'undo' });
  assert.equal(studio.document.pages.find((p) => p.id === first.id).adjustments.brightness, 10);
  assert.equal(studio.page.adjustments.brightness, 0);
});

test('a successful rotation retry replaces its stale failure status in the same publication', (t) => {
  t.mock.method(console, 'error', () => {});
  const { studio, dispatch } = editor();
  studio.fail = StudioController.prototype.fail;
  const publications = [];
  studio.publish = () => publications.push({ error: studio.error, status: studio.status });
  dispatch({ type: 'rotate', degrees: 45 });
  const failure = studio.error;
  assert.match(failure, /multiple of 90/);
  assert.equal(studio.status, failure);
  assert.equal(studio.page.rotation, 0);
  assert.equal(studio.history.undoStack.length, 0);
  dispatch({ type: 'rotate', degrees: 360 });
  assert.equal(studio.error, failure, 'a no-op is not evidence that the failed edit succeeded');
  assert.equal(studio.status, failure);
  assert.equal(publications.length, 1);
  dispatch({ type: 'rotate', degrees: 90 });
  assert.equal(studio.page.rotation, 90);
  assert.equal(studio.error, null);
  assert.equal(studio.status, 'Rotate pages');
  assert.deepEqual(publications.at(-1), { error: null, status: 'Rotate pages' });
  assert.equal(publications.length, 2, 'successful retry publishes once');
  assert.equal(studio.history.undoStack.length, 1);
});

test('successful edits preserve progress and notices that are not the previous error', () => {
  for (const error of [null, 'An earlier error']) {
    const { studio, dispatch } = editor();
    studio.error = error;
    studio.status = 'Preparing the remaining pages…';
    dispatch({ type: 'rotate', degrees: 90 });
    assert.equal(studio.error, null);
    assert.equal(studio.status, 'Preparing the remaining pages…');
  }
});

test('completed work replaces an unchanged progress label without overwriting action messages', async (t) => {
  t.mock.method(console, 'error', () => {});
  const { studio } = editor();
  studio.fail = StudioController.prototype.fail;
  const publications = [];
  studio.publish = () => publications.push({ busy: studio.busy, status: studio.status });
  assert.equal(await studio.run('Adding page…', () => 'result'), 'result');
  assert.deepEqual(publications, [
    { busy: true, status: 'Adding page…' },
    { busy: false, status: 'Ready' },
  ]);
  await studio.run('Adding page…', () => {
    studio.status = 'Page added to the document';
  });
  assert.equal(studio.status, 'Page added to the document');
  await studio.run('Adding page…', () => {
    throw new Error('Could not add page');
  });
  assert.equal(studio.status, 'Could not add page');
  await studio.run('Adding page…', () => {
    throw new DOMException('Cancelled', 'AbortError');
  });
  assert.equal(studio.status, 'Operation cancelled');
});

test('new document is undoable with original title, identities and source references intact', async () => {
  const { studio, dispatch } = editor(2);
  dispatch({ type: 'rename-document', value: 'Original project' });
  const original = structuredClone(studio.document);
  await dispatch({ type: 'new-document' });
  assert.equal(studio.document.pages.length, 0);
  assert.notEqual(studio.document.id, original.id);
  assert.equal(studio.selectedId, null);
  dispatch({ type: 'undo' });
  assert.deepEqual(studio.document, original);
  assert.equal(studio.selection.size, 1);
  assert.equal(studio.page.sourceId, 'source-0');
});

test('overlay geometry guards are atomic and reset preserves covered pixels', () => {
  const { studio, events, dispatch } = editor(2);
  studio.selection = new Set(studio.document.pages.map((p) => p.id));
  const annotated = studio.document.pages[1];
  annotated.crop = [
    [0.1, 0.1],
    [0.9, 0.1],
    [0.9, 0.9],
    [0.1, 0.9],
  ];
  annotated.adjustments.deskew = 2;
  annotated.adjustments.lens = 3;
  annotated.annotations = [
    {
      kind: 'redact',
      points: [
        [0.2, 0.3],
        [0.4, 0.5],
      ],
      color: '#000000',
    },
  ];
  rotatePage(annotated, 90);
  annotated.ocrText = 'STALE';
  const before = structuredClone(studio.document);
  dispatch({ type: 'adjust', key: 'lens', value: 4 });
  assert.deepEqual(studio.document, before);
  assert.match(events.errors.at(-1).message, /Remove annotations/);
  dispatch({ type: 'reset' });
  const after = studio.document.pages[1];
  assert.equal(after.rotation, 0);
  assert.equal(after.adjustments.deskew, 2);
  assert.equal(after.adjustments.lens, 3);
  assert.deepEqual(after.crop, annotated.crop);
  assert.equal(after.ocrText, '');
  assert.ok(Math.abs(after.annotations[0].points[0][0] - 0.2) < 1e-12);
  assert.ok(Math.abs(after.annotations[0].points[0][1] - 0.3) < 1e-12);
  assert.match(studio.status, /retained/);
});

test('lens changes discard old-coordinate crops while crop preview uses lens-only processing', async () => {
  const { studio, dispatch } = editor();
  studio.page.crop = [
    [0.1, 0.1],
    [0.9, 0.1],
    [0.9, 0.9],
    [0.1, 0.9],
  ];
  dispatch({ type: 'adjust', key: 'lens', value: 2 });
  assert.equal(studio.page.crop, null);
  studio.tool = 'crop';
  let cropCalls = 0;
  studio.cropSource = async () => {
    cropCalls++;
    return pixels();
  };
  studio.processed = () => {
    throw new Error('Full recipe must not hide the crop boundary');
  };
  await studio.renderPreview();
  assert.equal(cropCalls, 1);
});

test('comparison view cannot record redaction coordinates in the wrong image geometry', () => {
  const { studio, dispatch } = editor();
  studio.tool = 'redact';
  dispatch({ type: 'compare', value: true });
  assert.equal(studio.tool, 'select');
  dispatch({
    type: 'annotate',
    kind: 'redact',
    points: [
      [0.1, 0.1],
      [0.3, 0.3],
    ],
  });
  assert.equal(studio.page.annotations.length, 0);
  dispatch({ type: 'tool', tool: 'redact' });
  assert.equal(studio.compare, false);
  dispatch({
    type: 'annotate',
    kind: 'redact',
    points: [
      [0.1, 0.1],
      [0.3, 0.3],
    ],
  });
  assert.equal(studio.page.annotations.length, 1);
});

test('annotation inspector edits publish accepted values once without echo loops', () => {
  const { studio, dispatch, events } = editor();
  for (const [key, value] of [
    ['text', 'Published text'],
    ['size', 24],
    ['color', '#123456'],
  ]) {
    dispatch({ type: 'text-option', key, value });
    dispatch({ type: 'text-option', key, value });
  }
  assert.equal(events.publish, 3);
  const state = studio.snapshot();
  assert.equal(state.annotationText, 'Published text');
  assert.equal(state.annotationSize, 24);
  assert.equal(state.annotationColor, '#123456');
  dispatch({ type: 'text-option', key: 'color', value: 'bad' });
  assert.equal(events.publish, 3);
});

test('batch auto deskew measures every selected page and commits all results together', async () => {
  const { studio, dispatch } = editor(2);
  studio.selection = new Set(studio.document.pages.map((p) => p.id));
  const ids = studio.document.pages.map((p) => p.id),
    visited = [];
  studio.processed = async (page) => {
    assert.equal(page.adjustments.deskew, 0);
    visited.push(page.id);
    return { id: page.id };
  };
  studio.processor = {
    call: async (_, image) => ({ degrees: image.id === ids[0] ? 1.25 : -2.5, confidence: 0.8 }),
  };
  await dispatch({ type: 'auto-deskew' });
  assert.deepEqual(visited, ids);
  assert.deepEqual(
    studio.document.pages.map((p) => p.adjustments.deskew),
    [1.25, -2.5],
  );
  assert.equal(studio.history.undoStack.length, 1);
});

test('uncertain skew never replaces an existing user alignment', async () => {
  const { studio, dispatch } = editor();
  studio.page.adjustments.deskew = 2.25;
  studio.processed = async () => pixels();
  studio.processor = { call: async () => ({ degrees: -9, confidence: 0.05 }) };
  await dispatch({ type: 'auto-deskew' });
  assert.equal(studio.page.adjustments.deskew, 2.25);
  assert.equal(studio.history.undoStack.length, 0);
  assert.match(studio.status, /uncertain/);
});

test('cross-page review selection, edits, replies, resolution and deletion share undo history', () => {
  const { studio, dispatch, events } = editor(2);
  dispatch({ type: 'tool', tool: 'note' });
  dispatch({ type: 'text-option', key: 'contents', value: 'Please review this figure.' });
  dispatch({ type: 'annotate', kind: 'note', point: [0.2, 0.3] });
  const id = studio.selectedAnnotationId,
    first = studio.page.id;
  assert.equal(studio.page.annotations[0].contents, 'Please review this figure.');
  dispatch({
    type: 'annotation-reply',
    id,
    contents: 'Checked against the original.',
    author: 'Reviewer',
  });
  dispatch({ type: 'annotation-resolve', id, value: true });
  dispatch({ type: 'select-page', id: studio.document.pages[1].id });
  dispatch({ type: 'annotation-select', id });
  assert.equal(studio.selectedId, first);
  assert.equal(studio.selectedAnnotationId, id);
  assert.equal(studio.snapshot().comments[0].replies[0].author, 'Reviewer');
  assert.equal(studio.snapshot().comments[0].resolved, true);
  dispatch({ type: 'annotation-update', id, patch: { locked: true } });
  dispatch({ type: 'remove-annotations' });
  assert.match(events.errors.at(-1).message, /Unlock/);
  assert.equal(studio.page.annotations.length, 1);
  dispatch({ type: 'annotation-delete', id });
  assert.match(events.errors.at(-1).message, /Unlock/);
  assert.equal(studio.page.annotations.length, 1);
  dispatch({ type: 'annotation-update', id, patch: { locked: false } });
  dispatch({ type: 'annotation-delete', id });
  assert.equal(studio.page.annotations.length, 0);
  assert.equal(studio.selectedAnnotationId, null);
  dispatch({ type: 'undo' });
  assert.equal(studio.page.annotations[0].replies.length, 1);
});

test('duplicating annotated pages rekeys every comment and reply without cross-page aliases', () => {
  const { studio, dispatch } = editor();
  dispatch({
    type: 'annotate',
    kind: 'rectangle',
    points: [
      [0.1, 0.1],
      [0.4, 0.5],
    ],
  });
  const original = studio.page.annotations[0];
  dispatch({ type: 'annotation-reply', id: original.id, contents: 'Keep this.' });
  dispatch({ type: 'duplicate' });
  const [a, b] = studio.document.pages.map((p) => p.annotations[0]);
  assert.notEqual(a.id, b.id);
  assert.notEqual(a.replies[0].id, b.replies[0].id);
  assert.equal(b.replies[0].inReplyTo, b.id);
  dispatch({ type: 'annotation-update', id: b.id, patch: { color: '#ff0000' } });
  assert.notEqual(studio.document.pages[0].annotations[0].color, '#ff0000');
  assert.equal(studio.document.pages[1].annotations[0].color, '#ff0000');
});

test('measured scan correction commits the whole batch and preserves overlay geometry', async () => {
  const { studio, dispatch } = editor(2);
  studio.selection = new Set(studio.document.pages.map((p) => p.id));
  studio.page.adjustments.deskew = 1.25;
  studio.page.adjustments.lens = 2;
  studio.processed = async (page) => {
    assert.equal(page.adjustments.preset, 'original');
    return pixels();
  };
  studio.processor = {
    call: async (operation, _, options) => {
      assert.equal(operation, 'analyze');
      assert.equal(options.detect_page, false);
      return {
        summary: 'Measured paper',
        warnings: [],
        detection: { confidence: 0 },
        skew: { degrees: 4, confidence: 0.9 },
        paper_like: true,
        quality: { shadow_range: 0.3, paper_brightness: 210 },
        recommended: {
          illumination: 0.72,
          white_balance: 0.8,
          local_contrast: 0.16,
          sharpness: 0.3,
          auto_levels: true,
        },
      };
    },
  };
  await dispatch({ type: 'auto-enhance' });
  assert.equal(studio.history.undoStack.length, 1);
  assert.equal(studio.page.adjustments.deskew, 1.25);
  assert.equal(studio.page.adjustments.lens, 2);
  assert.equal(studio.page.adjustments.shadow, 72);
  assert.equal(studio.document.pages[1].adjustments.whiteBalance, 80);
  assert.equal(studio.snapshot().scanReport.paperBrightness, 210);
  dispatch({ type: 'undo' });
  assert.equal(studio.page.adjustments.shadow, 0);
});

test('invalid project batches and damaged first images leave the open document intact', async () => {
  const { studio } = editor();
  const before = structuredClone(studio.document);
  let opened = 0;
  studio.openProject = async () => {
    opened++;
  };
  await assert.rejects(
    studio.importFiles([
      { name: 'one.pdfstudio', size: 1 },
      { name: 'two.png', size: 1 },
    ]),
    /on its own/,
  );
  assert.equal(opened, 0);
  assert.deepEqual(studio.document, before);
  const project = newDocument();
  project.pages = [newPage('bad', 'Bad image', 100, 100)];
  studio.assets = { unpack: async () => project };
  studio.sourceImage = async () => {
    throw new Error('Damaged image');
  };
  await assert.rejects(StudioController.prototype.openProject.call(studio, {}), /Damaged image/);
  assert.deepEqual(studio.document, before);
  assert.equal(studio.history.undoStack.length, 0);
});

test('obsolete previews and thumbnails cannot overwrite newer page state', async () => {
  const { studio, events } = editor();
  let pending = deferred();
  studio.processed = () => pending.promise;
  const preview = studio.renderPreview();
  studio.previewEpoch++;
  pending.resolve(pixels());
  await preview;
  assert.equal(events.preview, 0);
  pending = deferred();
  const thumbs = StudioController.prototype.refreshThumbnails.call(studio);
  studio.history.change('Edit', (doc) => {
    doc.pages[0].adjustments.brightness = 20;
  });
  pending.resolve(pixels());
  await thumbs;
  assert.equal(events.thumbnail, 0);
});

test('native active demands sharpen PDF previews while retaining metadata-only pixels', async () => {
  const { studio, events, dispatch } = editor();
  studio.page.pdfLazyRaster = true;
  studio.page.pdfSourceId = studio.page.sourceId;
  studio.pagePreviewDocument = studio.document;
  studio.pagePreviewRevision = 1;
  studio.runtime.studioImageBounds = () => JSON.stringify({ width: 525, height: 679 });
  const resolutions = [];
  studio.processed = async (_page, maxSide) => {
    resolutions.push(maxSide);
    return pixels();
  };
  await studio.renderPreview();
  const command = {
    type: 'view-pages',
    revision: 1,
    active: { id: studio.page.id, cssMaxSide: 500 },
  };
  await dispatch(command);
  assert.deepEqual(resolutions, [896]);
  await dispatch({ ...command, active: { ...command.active, cssMaxSide: 800 } });
  assert.deepEqual(resolutions, [896, 1024]);
  await dispatch({ ...command, active: { id: 'another-page', cssMaxSide: 1200 } });
  await dispatch({ ...command, revision: 0 });
  assert.equal(events.preview, 2);
  studio.change(
    'PDF metadata',
    (document) => {
      document.pdfMetadata = { title: 'New' };
    },
    { structural: true, render: false, invalidatedPageIds: [] },
  );
  studio.snapshot();
  await dispatch({ ...command, revision: studio.pagePreviewRevision });
  assert.equal(events.preview, 2, 'metadata publication must not regenerate the active bitmap');
});

test('DPR changes sharpen an unchanged CSS viewport through explicit demand without polling', async () => {
  const { studio } = editor();
  studio.page.pdfLazyRaster = true;
  studio.page.pdfSourceId = studio.page.sourceId;
  studio.pagePreviewDocument = studio.document;
  studio.pagePreviewRevision = 1;
  const originalRatio = globalThis.devicePixelRatio,
    originalMatch = globalThis.matchMedia;
  const callbacks = [],
    resolutions = [];
  globalThis.devicePixelRatio = 1;
  globalThis.matchMedia = () => ({
    addEventListener: (_name, callback) => callbacks.push(callback),
  });
  studio.processed = async (_page, maxSide) => {
    resolutions.push(maxSide);
    return pixels();
  };
  try {
    studio.observePixelRatio();
    await studio.requestPagePreviews({
      revision: 1,
      active: { id: studio.page.id, cssMaxSide: 679 },
    });
    globalThis.devicePixelRatio = 2;
    callbacks[0]();
    await studio.activePreviews.pending.promise;
    assert.deepEqual(resolutions, [896, 1500]);
    assert.equal(callbacks.length, 2, 'the next physical-scale transition remains observed');
  } finally {
    globalThis.devicePixelRatio = originalRatio;
    globalThis.matchMedia = originalMatch;
  }
});

test('raw crop, comparison, scan recipes and hosts without geometry keep their existing preview bound', async () => {
  for (const mode of ['crop', 'compare', 'scan', 'unknown']) {
    const { studio } = editor();
    studio.page.pdfLazyRaster = true;
    studio.page.pdfSourceId = studio.page.sourceId;
    if (mode !== 'unknown')
      studio.runtime.studioImageBounds = () => JSON.stringify({ width: 200, height: 300 });
    if (mode === 'crop') studio.tool = 'crop';
    if (mode === 'compare') studio.compare = true;
    if (mode === 'scan') studio.page.adjustments.brightness = 10;
    const resolutions = [];
    studio.processed =
      studio.cropSource =
      studio.sourceImage =
        async (_page, maxSide) => {
          resolutions.push(maxSide);
          return pixels();
        };
    await studio.renderPreview();
    assert.deepEqual(resolutions, [1500], mode);
  }
});

function thumbnailScheduler(studio) {
  studio.pagePreviewRevision = 1;
  studio.pagePreviewDocument = studio.document;
  studio.thumbnailPreviews = new PagePreviewScheduler({
    state: () => ({ document: studio.document, revision: studio.pagePreviewRevision }),
    render: (page, maxSide, options) => studio.processed(page, maxSide, options),
    deliver: (id, _revision, image) =>
      studio.runtime.studioSetThumbnail(id, image.pixels, image.width, image.height),
    limit: 32,
    residentLimit: 128,
    sentLimit: 128,
    minSide: 160,
    maxSide: 300,
  });
}

test('a 10000-page document renders only requested thumbnail rows with one page index', async () => {
  const { studio, events } = editor(10000);
  thumbnailScheduler(studio);
  let idReads = 0;
  for (const page of studio.document.pages) {
    const id = page.id;
    Object.defineProperty(page, 'id', {
      enumerable: true,
      get() {
        idReads++;
        return id;
      },
    });
  }
  studio.processed = async () => pixels(1, 1);
  await StudioController.prototype.refreshThumbnails.call(studio);
  assert.equal(events.thumbnail, 0, 'No eager document-wide sweep');
  const visible = studio.document.pages.slice(8000, 8007).map((page) => ({ id: page.id }));
  await studio.requestThumbnails({ revision: 1, pages: visible, cached: [] });
  assert.equal(events.thumbnail, 7);
  await studio.requestThumbnails({
    revision: 1,
    pages: visible,
    cached: visible.map((page) => page.id),
  });
  assert.equal(events.thumbnail, 7, 'Native resident thumbnails are reused');
  assert(idReads <= 10050, `Thumbnail requests repeatedly indexed page IDs: ${idReads}`);
});

test('thumbnail revision changes discard in-flight work and render only the latest visible rows', async () => {
  const { studio } = editor(500);
  thumbnailScheduler(studio);
  const pending = deferred();
  let calls = 0;
  const delivered = [];
  studio.processed = () => (++calls === 1 ? pending.promise : Promise.resolve(pixels()));
  studio.runtime.studioSetThumbnail = (id) => delivered.push(id);
  const thumbnails = studio.requestThumbnails({
    revision: 1,
    pages: [{ id: studio.document.pages[0].id }],
  });
  studio.history.change('Edit another page', (doc) => {
    doc.pages[1].adjustments.brightness = 20;
  });
  studio.snapshot();
  studio.requestThumbnails({ revision: 2, pages: [{ id: studio.document.pages[400].id }] });
  pending.resolve(pixels());
  await thumbnails;
  assert.deepEqual(delivered, [studio.document.pages[400].id]);
  assert.equal(calls, 2);
});

test('unpublished native revisions cannot pair old thumbnail demand with a new document', async () => {
  const { studio, events, dispatch } = editor(2);
  thumbnailScheduler(studio);
  studio.processed = async () => pixels(1, 1);
  const id = studio.page.id;
  const demand = { revision: 1, pages: [{ id }], cached: [] };
  await studio.requestThumbnails(demand);
  assert.equal(events.thumbnail, 1);
  let viewportRequests = 0;
  studio.pagePreviews = {
    request() {
      viewportRequests++;
    },
    advance() {},
  };
  studio.change(
    'PDF metadata',
    (document) => {
      document.pdfMetadata = { title: 'Updated' };
    },
    { structural: true, render: false, invalidatedPageIds: [] },
  );
  await StudioController.prototype.refreshThumbnails.call(studio);
  await studio.requestThumbnails(demand);
  await dispatch({ type: 'view-pages', ...demand });
  assert.equal(events.thumbnail, 1);
  assert.equal(viewportRequests, 0);
  const snapshot = studio.snapshot();
  assert.equal(snapshot.previewBaseRevision, 1);
  await studio.requestThumbnails({ ...demand, revision: snapshot.previewRevision, cached: [id] });
  assert.equal(events.thumbnail, 1, 'metadata retains the previously delivered thumbnail');
  await dispatch({ type: 'view-pages', ...demand, revision: snapshot.previewRevision });
  assert.equal(viewportRequests, 1);
});

test('export commands and restored projects share strict enum and numeric bounds', () => {
  const { studio, dispatch, events } = editor();
  dispatch({ type: 'export-option', key: 'dpi', value: 2000 });
  assert.equal(studio.document.export.dpi, 600);
  dispatch({ type: 'export-option', key: 'paper', value: 'unsupported' });
  assert.equal(studio.document.export.paper, 'A4');
  assert.match(events.errors.at(-1).message, /Unsupported/);
  for (const setting of [
    { dpi: 0 },
    { margins: 81 },
    { quality: NaN },
    { orientation: 'sideways' },
    { format: 'raw' },
    { pageNumbers: 'true' },
  ]) {
    const doc = newDocument();
    Object.assign(doc.export, setting);
    assert.throws(() => validateDocument(doc), /export setting/);
  }
});

test('closing during camera permission and playback failure both release acquired tracks', async () => {
  const savedDocument = globalThis.document,
    savedNavigator = Object.getOwnPropertyDescriptor(globalThis, 'navigator');
  let stops = 0;
  const stream = {
    getTracks: () => [
      {
        stop() {
          stops++;
        },
      },
    ],
  };
  const pending = deferred();
  try {
    Object.defineProperty(globalThis, 'navigator', {
      configurable: true,
      value: { mediaDevices: { getUserMedia: () => pending.promise } },
    });
    const camera = new Camera();
    const start = camera.start();
    camera.stop();
    pending.resolve(stream);
    await assert.rejects(start, { name: 'AbortError' });
    assert.equal(stops, 1);
    assert.equal(camera.stream, null);
    let removed = 0;
    const video = {
      style: {},
      setAttribute() {},
      async play() {
        throw new Error('Playback blocked');
      },
      pause() {},
      remove() {
        removed++;
      },
    };
    globalThis.document = { createElement: () => video, body: { append() {} } };
    navigator.mediaDevices.getUserMedia = async () => stream;
    await assert.rejects(camera.start(), /Playback blocked/);
    assert.equal(stops, 2);
    assert.equal(removed, 1);
    assert.equal(video.srcObject, null);
  } finally {
    globalThis.document = savedDocument;
    if (savedNavigator) Object.defineProperty(globalThis, 'navigator', savedNavigator);
    else delete globalThis.navigator;
  }
});

const recognition = (text = 'OK', bbox = { x0: 2, y0: 4, x1: 8, y1: 12 }) => ({
  data: {
    text,
    blocks: [{ paragraphs: [{ lines: [{ words: [{ text, confidence: 95, bbox }] }] }] }],
  },
});
test('OCR enlarges small captures, normalizes enlarged boxes and recreates failed language workers', async () => {
  const languages = [],
    terminations = [];
  let dimensions;
  const engine = new OcrEngine(null, async (language) => {
    languages.push(language);
    if (language === 'pol') throw new Error('Language download failed');
    return {
      recognize: async (canvas) => {
        dimensions = [canvas.width, canvas.height];
        return recognition();
      },
      terminate: async () => {
        terminations.push(language);
      },
    };
  });
  const source = pixels(10, 20),
    result = await engine.recognize(source);
  assert.deepEqual(dimensions, [20, 40]);
  assert.equal(result.words[0].x, 0.1);
  assert.equal(result.words[0].y, 0.1);
  assert.equal(source.width, 10);
  await assert.rejects(engine.recognize(source, 'pol'), /download failed/);
  await engine.recognize(source, 'eng');
  assert.deepEqual(languages, ['eng', 'pol', 'eng']);
  assert.deepEqual(terminations, ['eng']);
  await engine.close();
});

test('OCR close settles hanging recognition and permits a fresh queued job', async () => {
  const started = deferred();
  let workers = 0,
    stops = 0;
  const engine = new OcrEngine(null, async () => {
    const id = ++workers;
    return {
      recognize: async () => {
        if (id === 1) {
          started.resolve();
          return new Promise(() => {});
        }
        return recognition('NEW');
      },
      terminate: async () => {
        stops++;
      },
    };
  });
  const pending = engine.recognize(pixels());
  const rejected = assert.rejects(pending, { name: 'AbortError' });
  await started.promise;
  await engine.close();
  await rejected;
  const result = await engine.recognize(pixels());
  assert.equal(result.text, 'NEW');
  assert.equal(workers, 2);
  assert.equal(stops, 1);
  await engine.close();
});

test('annotation clipboard preserves discussion identity and cross-page paste shares undo history', () => {
  const { studio, dispatch, events } = editor(2);
  dispatch({ type: 'annotate', kind: 'note', point: [0.2, 0.3] });
  const original = studio.page.annotations[0];
  dispatch({ type: 'annotation-reply', id: original.id, contents: 'Discuss this' });
  dispatch({ type: 'annotation-copy', id: original.id });
  assert.ok(studio.snapshot().canPasteAnnotation);
  dispatch({ type: 'select-page', id: studio.document.pages[1].id });
  dispatch({ type: 'annotation-paste' });
  const pasted = studio.page.annotations[0];
  assert.notEqual(pasted.id, original.id);
  assert.equal(pasted.replies[0].contents, 'Discuss this');
  assert.equal(pasted.replies[0].inReplyTo, pasted.id);
  assert.notEqual(pasted.replies[0].id, studio.document.pages[0].annotations[0].replies[0].id);
  dispatch({ type: 'undo' });
  assert.equal(studio.page.annotations.length, 0);
  assert.equal(studio.document.pages[0].annotations.length, 1);
  assert.equal(events.errors.length, 0);
});

test('annotation layer changes are reversible and locked cut never changes the clipboard', () => {
  const { studio, dispatch, events } = editor();
  for (const x of [0.1, 0.2, 0.3]) dispatch({ type: 'annotate', kind: 'note', point: [x, 0.2] });
  const ids = studio.page.annotations.map((a) => a.id);
  dispatch({ type: 'annotation-layer', id: ids[0], direction: 'front' });
  assert.deepEqual(
    studio.page.annotations.map((a) => a.id),
    [ids[1], ids[2], ids[0]],
  );
  dispatch({ type: 'undo' });
  assert.deepEqual(
    studio.page.annotations.map((a) => a.id),
    ids,
  );
  dispatch({ type: 'annotation-copy', id: ids[1] });
  dispatch({ type: 'annotation-update', id: ids[0], patch: { locked: true } });
  dispatch({ type: 'annotation-cut', id: ids[0] });
  assert.match(events.errors.at(-1).message, /Unlock/);
  assert.equal(studio.annotationClipboard.id, ids[1]);
  assert.equal(studio.page.annotations.length, 3);
});

test('page display settings and navigation preserve content, zoom and undo history', () => {
  const { studio, events, dispatch } = editor(2);
  const original = structuredClone(studio.document);
  studio.zoom = 2;
  for (const value of ['continuous', 'facing', 'grid', 'single']) {
    dispatch({ type: 'page-layout', value });
    assert.equal(studio.pageLayout, value);
  }
  dispatch({ type: 'page-layout', value: 'invalid' });
  assert.equal(studio.pageLayout, 'single');
  dispatch({ type: 'view-cover', value: true });
  assert.equal(studio.showCover, true);
  dispatch({ type: 'select-page', id: studio.document.pages[1].id });
  assert.equal(studio.zoom, 2);
  assert.deepEqual(studio.document, original);
  assert.equal(studio.history.undoStack.length, 0);
  assert.equal(events.save, 0);
  assert.deepEqual(events.errors, []);
});

test('multipage snapshots use processed aspect and invalidate cached previews only on document revision', () => {
  const { studio, dispatch } = editor(2);
  let invalidations = 0;
  studio.pagePreviews = {
    advance(_state, invalidated) {
      assert.equal(invalidated, null);
      invalidations++;
    },
  };
  let first = studio.snapshot();
  assert.equal(first.previewRevision, 1);
  assert.deepEqual([first.pages[0].width, first.pages[0].height], [600, 800]);
  assert.equal(studio.snapshot().previewRevision, 1);
  studio.zoom = 3;
  assert.equal(studio.snapshot().previewRevision, 1);
  dispatch({ type: 'rotate' });
  const rotated = studio.snapshot();
  assert.equal(rotated.previewRevision, 2);
  assert.deepEqual([rotated.pages[0].width, rotated.pages[0].height], [800, 600]);
  assert.equal(invalidations, 2);
});

test('native preview transitions preserve only explicitly unaffected pixels and fall back after undo', () => {
  const { studio, dispatch } = editor(3);
  const transitions = [];
  studio.pagePreviews = {
    advance(state, invalidated) {
      transitions.push({ state, invalidated });
    },
  };
  const first = studio.snapshot();
  const [a, b] = studio.document.pages.map((page) => page.id);
  const revision = (id) => {
    studio.change(
      'Edit PDF',
      (document) => {
        document.pages = document.pages.map((page) => ({ ...page, sourceId: crypto.randomUUID() }));
      },
      { render: false, structural: true, invalidatedPageIds: id ? [id] : [] },
    );
  };
  revision(a);
  revision(b);
  const edited = studio.snapshot();
  assert.equal(edited.previewBaseRevision, first.previewRevision);
  assert.deepEqual(edited.previewInvalidatedPages, [a, b]);
  assert.deepEqual(transitions.at(-1).invalidated, [a, b]);
  assert.equal(transitions.at(-1).state.document, studio.document);

  revision(null);
  const metadata = studio.snapshot();
  assert.equal(metadata.previewBaseRevision, edited.previewRevision);
  assert.deepEqual(metadata.previewInvalidatedPages, []);
  assert.deepEqual(transitions.at(-1).invalidated, []);

  dispatch({ type: 'undo' });
  revision(a);
  const undone = studio.snapshot();
  assert.equal(
    undone.previewBaseRevision,
    null,
    'unpublished undo breaks the retained-pixel chain',
  );
  assert.equal(transitions.at(-1).invalidated, null);

  revision(a);
  dispatch({ type: 'rotate' });
  const rotated = studio.snapshot();
  assert.equal(rotated.previewBaseRevision, null, 'ordinary edits invalidate every preview');
  assert.equal(transitions.at(-1).invalidated, null);
});
