import test from 'node:test';
import assert from 'node:assert/strict';
import { IDBFactory } from 'fake-indexeddb';
import { StudioController } from '../web/lib/controller.js';
import { AssetStore } from '../web/lib/storage.js';
import { ProjectLibrary } from '../web/lib/project-library.js';
import { History, newDocument } from '../web/lib/model.js';

function deferred() {
  let resolve;
  const promise = new Promise((done) => (resolve = done));
  return { promise, resolve };
}

async function fixture(t) {
  const assets = await new AssetStore({ indexedDBImpl: new IDBFactory() }).open();
  assert.equal(assets.error, null);
  t.after(() => assets.db?.close());
  const studio = Object.assign(Object.create(StudioController.prototype), {
    assets,
    history: new History(newDocument()),
    selection: new Set(),
    selectedId: null,
    selectedAnnotationId: null,
    interactionEpoch: 0,
    previewEpoch: 0,
    saveTimer: 0,
    renderTimer: 0,
    camera: { stop() {} },
    processor: { async request() {} },
    publish() {},
    async renderPreview() {},
    async refreshThumbnails() {},
  });
  studio.projectLibrary = new ProjectLibrary(studio);
  await studio.projectLibrary.initialize();
  return { studio, assets };
}

test('a visibility flush during staged project activation cannot restore the previous recovery pointer', async (t) => {
  const { studio, assets } = await fixture(t);
  const previous = await studio.createProject('Previous project');
  studio.history.change('Unsaved final edit', (document) => {
    document.title = 'Previous project final';
  });
  const incoming = { ...newDocument(), title: 'Imported project' };
  const activate = studio.activateDocument.bind(studio),
    entered = deferred(),
    release = deferred();
  studio.activateDocument = async (document, options) => {
    entered.resolve();
    await release.promise;
    return activate(document, options);
  };
  const opening = studio.replaceProject(incoming);
  let activeDuringSwitch, beforeVisibility, afterVisibility;
  try {
    await entered.promise;
    activeDuringSwitch = studio.document.id;
    beforeVisibility = (await assets.restore()).id;
    // visibilitychange is independent of the command bus and can flush while
    // the newly saved document is waiting for its activation continuation.
    await studio.projectLibrary.flush();
    afterVisibility = (await assets.restore()).id;
  } finally {
    release.resolve();
    await opening;
  }
  assert.equal(activeDuringSwitch, previous.id);
  assert.equal(beforeVisibility, incoming.id);
  assert.equal(afterVisibility, incoming.id);
  assert.equal(studio.document.id, incoming.id);
  assert.equal(studio.projectLibrary.busy, false);
  await studio.projectLibrary.flush();
  assert.equal((await assets.restore()).id, incoming.id);
  assert.equal((await assets.readProject(previous.id)).title, 'Previous project final');
});
