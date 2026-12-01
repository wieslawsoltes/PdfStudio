import test from 'node:test';
import assert from 'node:assert/strict';
import { createCanvas, loadImage, ImageData } from '@napi-rs/canvas';
import { IDBFactory } from 'fake-indexeddb';
import { StudioController } from '../web/lib/controller.js';
import { AssetStore } from '../web/lib/storage.js';
import { ProjectLibrary } from '../web/lib/project-library.js';
import { History, newDocument, newPage } from '../web/lib/model.js';
import { installCommands } from '../web/lib/commands.js';

Object.assign(globalThis, {
  ImageData,
  document: {
    baseURI: 'https://example.test/PdfStudio/',
    createElement: () => createCanvas(1, 1),
  },
  createImageBitmap: async (blob) => loadImage(Buffer.from(await blob.arrayBuffer())),
});

const settle = () => new Promise((resolve) => setImmediate(resolve));
function deferred() {
  let resolve, reject;
  const promise = new Promise((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}
function imageFile(name = 'Incoming.png') {
  const canvas = createCanvas(30, 40);
  canvas.getContext('2d').fillRect(0, 0, 30, 40);
  return new File([canvas.toBuffer('image/png')], name, { type: 'image/png' });
}

async function fixture(t, { persistent = true } = {}) {
  const assets = await new AssetStore({
    indexedDBImpl: persistent ? new IDBFactory() : null,
  }).open();
  t.after(() => assets.db?.close());
  const events = { errors: [], previews: 0, workflowStarts: 0, processorRequests: [] };
  const studio = Object.assign(Object.create(StudioController.prototype), {
    assets,
    history: new History(newDocument()),
    selectedId: null,
    selectedAnnotationId: null,
    selection: new Set(),
    selectionRevision: 0,
    busy: false,
    readyState: false,
    error: null,
    status: '',
    progress: 0,
    previewEpoch: 0,
    interactionEpoch: 0,
    saveTimer: 0,
    renderTimer: 0,
    camera: { stop() {} },
    ocrEngine: { async close() {} },
    processor: {
      async ready() {},
      async request(operation) {
        events.processorRequests.push(operation);
      },
    },
    storage: { async initialize() {}, snapshot: () => ({ busy: false }) },
    workflows: {
      async initialize() {
        events.workflowStarts++;
      },
      snapshot: () => null,
    },
    publish() {},
    scheduleSave() {},
    scheduleRender() {},
    progressUpdate(message, value) {
      studio.status = message;
      studio.progress = value;
    },
    async renderPreview() {
      events.previews++;
    },
    async refreshThumbnails() {},
    fail(error) {
      events.errors.push(error);
      this.error = error.message;
      this.status = error.message;
    },
  });
  studio.projectLibrary = new ProjectLibrary(studio);
  await studio.projectLibrary.initialize();
  return { studio, assets, events };
}

test('concurrent ready callers wait for the same complete initialization', async (t) => {
  const { studio, assets, events } = await fixture(t);
  const gate = deferred();
  let opens = 0;
  assets.open = async () => {
    opens++;
    await gate.promise;
  };
  const first = studio.ready();
  let secondSettled = false;
  const second = studio.ready().then(() => (secondSettled = true));
  await settle();
  assert.equal(secondSettled, false, 'Native state publication is not completed startup');
  gate.resolve();
  await Promise.all([first, second]);
  await studio.ready();
  assert.equal(opens, 1);
  assert.equal(events.workflowStarts, 1);
});

test('a failed initialization can be retried without a permanently latched ready flag', async (t) => {
  const { studio, assets, events } = await fixture(t);
  let attempts = 0;
  assets.open = async () => {
    if (++attempts === 1) throw new Error('Temporary startup failure');
  };
  await assert.rejects(studio.ready(), /Temporary startup failure/);
  await studio.ready();
  assert.equal(attempts, 2);
  assert.equal(events.workflowStarts, 1);
});

test('processing-worker failure does not prevent project restore or workflow initialization', async (t) => {
  const { studio, assets, events } = await fixture(t);
  const saved = { ...newDocument(), title: 'Saved before worker failure' };
  await assets.save(saved);
  studio.processor.ready = async () => {
    throw new Error('Processing engine unavailable');
  };
  await studio.ready();
  assert.equal(studio.document.id, saved.id);
  assert.equal(studio.projectLibrary.snapshot().currentId, saved.id);
  assert.equal(events.workflowStarts, 1);
  assert.equal(studio.error, 'Processing engine unavailable');
  await studio.createProject('Usable project library');
  assert.equal(studio.document.title, 'Usable project library');
});

test('late startup restoration cannot replace a project chosen while the engine loads', async (t) => {
  const { studio, assets } = await fixture(t);
  const saved = { ...newDocument(), title: 'Older current project' };
  await assets.save(saved);
  const gate = deferred();
  studio.processor.ready = () => gate.promise;
  const ready = studio.ready();
  await settle();
  const chosen = await studio.createProject('Chosen during startup');
  gate.resolve();
  await ready;
  assert.equal(studio.document.id, chosen.id);
});

test('project activation retires old resources without awaiting slow disposal', async (t) => {
  const { studio } = await fixture(t);
  const gate = deferred();
  const invalidated = [];
  studio.ocrEngine.close = () => gate.promise;
  studio.processor.request = () => gate.promise;
  for (const key of ['activePreviews', 'pagePreviews', 'thumbnailPreviews'])
    studio[key] = { invalidate: () => invalidated.push(key) };
  const next = { ...newDocument(), title: 'Opened immediately' };
  const activation = studio.activateDocument(next);
  await settle();
  assert.equal(studio.document.id, next.id);
  assert.deepEqual(invalidated, ['activePreviews', 'pagePreviews', 'thumbnailPreviews']);
  gate.resolve();
  await activation;
});

test('failed resource cleanup cannot reject an otherwise valid project switch', async (t) => {
  const { studio } = await fixture(t);
  const warnings = [];
  t.mock.method(console, 'warn', (...args) => warnings.push(args));
  studio.ocrEngine.close = async () => {
    throw new Error('Old OCR worker failed');
  };
  studio.processor.request = async () => {
    throw new Error('Old processing worker failed');
  };
  const next = newDocument();
  await studio.activateDocument(next);
  await settle();
  assert.equal(studio.document.id, next.id);
  assert.equal(warnings.length, 2);
});

test('a failed new-project import preserves the active project and creates no empty output', async (t) => {
  const { studio, assets } = await fixture(t);
  await studio.createProject('Keep this project');
  const before = studio.document;
  await assert.rejects(
    studio.importFiles([new File(['broken image'], 'Invalid.png', { type: 'image/png' })], {
      newProject: true,
    }),
    /Invalid.png/,
  );
  assert.equal(studio.document, before);
  assert.deepEqual(
    (await assets.listProjects()).map((item) => item.title),
    ['Keep this project'],
  );
});

test('new-project import commits isolated pages and preserves the previous saved project', async (t) => {
  const { studio, assets } = await fixture(t);
  await studio.createProject('Previous');
  await studio.importFiles([imageFile('Existing.png')]);
  const previous = studio.document;
  await studio.importFiles([imageFile()], { newProject: true, title: 'Separate document' });
  assert.notEqual(studio.document.id, previous.id);
  assert.equal(studio.document.title, 'Separate document');
  assert.deepEqual(
    studio.document.pages.map((page) => page.name),
    ['Incoming.png'],
  );
  const retained = await assets.readProject(previous.id);
  assert.deepEqual(
    retained.pages.map((page) => page.name),
    ['Existing.png'],
  );
  assert.equal((await assets.restore()).id, studio.document.id);
});

test('unavailable browser storage still opens an isolated document and retains Undo', async (t) => {
  const { studio } = await fixture(t, { persistent: false });
  await studio.importFiles([imageFile('Existing.png')]);
  const previous = studio.document;
  await studio.importFiles([imageFile()], { newProject: true });
  assert.notEqual(studio.document.id, previous.id);
  assert.deepEqual(
    studio.document.pages.map((page) => page.name),
    ['Incoming.png'],
  );
  assert.match(studio.status, /save a project file/i);
  studio.history.undo();
  assert.equal(studio.document, previous);
});

test('unavailable browser storage permits explicit project creation with recoverable prior work', async (t) => {
  const { studio } = await fixture(t, { persistent: false });
  await studio.importFiles([imageFile('Existing.png')]);
  const previous = studio.document;
  await studio.createProject('Temporary project');
  assert.equal(studio.document.pages.length, 0);
  assert.equal(studio.document.title, 'Temporary project');
  assert.match(studio.status, /Browser storage is unavailable/);
  studio.history.undo();
  assert.equal(studio.document, previous);
});

test('database version changes block volatile fallbacks and preserve current work', async (t) => {
  const { studio, assets } = await fixture(t);
  const previous = studio.document;
  assets.requiresReload = true;
  assets.error = new Error('Reload before continuing');
  await assert.rejects(studio.createProject(), /Reload before continuing/);
  await assert.rejects(
    studio.importFiles([imageFile()], { newProject: true }),
    /Reload before continuing/,
  );
  await assert.rejects(studio.openProject({}), /Reload before continuing/);
  assert.equal(studio.document, previous);
});

test('archive opening validates originals without requiring the processing worker', async (t) => {
  const { studio, assets } = await fixture(t);
  const file = imageFile('Archived.png');
  const id = await assets.put(file);
  const incoming = {
    ...newDocument(),
    title: 'Healthy archive',
    pages: [newPage(id, file.name, 30, 40)],
  };
  incoming.pages[0].adjustments.brightness = 20;
  assets.unpack = async () => incoming;
  studio.processed = async () => assert.fail('Optional processing is not archive validation');
  await studio.openProject({});
  assert.equal(studio.document.id, incoming.id);
  assert.equal((await assets.restore()).id, incoming.id);
});

test('archive opening in file-backed mode preserves previous in-memory work', async (t) => {
  const { studio, assets } = await fixture(t, { persistent: false });
  await studio.importFiles([imageFile('Previous.png')]);
  const previous = studio.document;
  const archive = { ...newDocument(), title: 'Archive without IndexedDB' };
  assets.unpack = async () => archive;
  await studio.openProject({});
  assert.equal(studio.document.id, archive.id);
  studio.history.undo();
  assert.equal(studio.document, previous);
});

test('a persistence failure before activation leaves the current document intact', async (t) => {
  const { studio, assets } = await fixture(t);
  await studio.createProject('Still active');
  const previous = studio.document;
  assets.save = async () => {
    throw new Error('Disk quota exhausted');
  };
  await assert.rejects(
    studio.importFiles([imageFile()], { newProject: true }),
    /Disk quota exhausted/,
  );
  assert.equal(studio.document, previous);
});

test('ordinary commands and run actions cannot edit during a direct library operation', async (t) => {
  const { studio } = await fixture(t);
  studio.projectLibrary.busy = true;
  let picked = 0;
  const dispatch = installCommands(studio, { files: { click: () => picked++ } });
  dispatch({ type: 'import' });
  dispatch({ type: 'rename-document', value: 'Racing edit' });
  assert.equal(picked, 0);
  assert.equal(studio.document.title, 'Untitled document');
  await assert.rejects(
    studio.run('Concurrent edit', () => assert.fail(), { rethrow: true }),
    /Wait for/,
  );
  assert.equal(studio.snapshot().busy, true);
});
