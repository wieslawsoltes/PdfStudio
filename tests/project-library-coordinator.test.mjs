import test from 'node:test';
import assert from 'node:assert/strict';
import { IDBFactory } from 'fake-indexeddb';
import { History, newDocument, newPage, clone } from '../web/lib/model.js';
import { ProjectLibrary, dispatchProject } from '../web/lib/project-library.js';

const deferred = () => {
  let resolve, reject;
  const promise = new Promise((a, b) => {
    resolve = a;
    reject = b;
  });
  return { promise, resolve, reject };
};
async function fixture(t) {
  const { AssetStore } = await import('../web/lib/storage.js');
  const assets = await new AssetStore({ indexedDBImpl: new IDBFactory(), memoryLimit: 0 }).open();
  assert.equal(assets.error, null);
  t.after(() => assets.db?.close());
  await assets.put(new Blob(['shared original'], { type: 'image/png' }), 'original');
  const studio = {
    assets,
    history: new History(newDocument()),
    saveTimer: 0,
    publishCount: 0,
    activations: [],
    get document() {
      return this.history.document;
    },
    publish() {
      this.publishCount++;
    },
    change(label, mutator) {
      return this.history.change(label, mutator);
    },
    async activateDocument(document) {
      clearTimeout(this.saveTimer);
      this.history.replace(document);
      this.activations.push(document.id);
    },
    async run(_, action) {
      return action();
    },
  };
  const library = new ProjectLibrary(studio);
  studio.projectLibrary = library;
  await library.initialize();
  return { studio, assets, library };
}
function document(title) {
  return { ...newDocument(), title, pages: [newPage('original', `${title} page`, 100, 120)] };
}

// Exercises application behavior against the real IndexedDB catalog, not a second implementation.
test('the untouched start screen does not create or replace a project recovery record', async (t) => {
  const { studio, assets, library } = await fixture(t);
  const initial = studio.document.id;
  await library.flush();
  await library.flush();
  assert.deepEqual(await assets.listProjects(), []);
  assert.equal(await assets.restore(), null);
  assert.equal(studio.document.id, initial);
  assert.equal(library.snapshot().currentId, '');
});

test('creating an intentional empty project saves it and editing another project preserves both', async (t) => {
  const { studio, assets, library } = await fixture(t);
  const first = await library.create('Invoices');
  assert.equal(studio.document.id, first.id);
  assert.equal((await assets.listProjects()).length, 1);
  assert.equal((await assets.restore()).title, 'Invoices');
  studio.change('Add a page', (value) =>
    value.pages.push(newPage('original', 'Invoice', 100, 120)),
  );
  const second = await library.create('Plans');
  assert.notEqual(second.id, first.id);
  assert.equal(studio.document.id, second.id);
  assert.equal((await assets.listProjects()).length, 2);
  await library.open(first.id);
  assert.equal(studio.document.pages.length, 1);
  assert.equal(studio.document.pages[0].sourceId, 'original');
  assert.equal(studio.history.undoStack.length, 0);
  assert.equal((await assets.restore()).id, first.id);
});

test('autosave captures immutable snapshots and serializes writes through a slow durable commit', async (t) => {
  const { studio, assets, library } = await fixture(t);
  await studio.activateDocument(document('Version one'));
  const originalSave = assets.save.bind(assets),
    gate = deferred(),
    started = deferred();
  const writes = [];
  let active = 0,
    maxActive = 0;
  assets.save = async (value) => {
    active++;
    maxActive = Math.max(maxActive, active);
    writes.push(clone(value));
    try {
      if (writes.length === 1) {
        started.resolve();
        await gate.promise;
      }
      return await originalSave(value);
    } finally {
      active--;
    }
  };
  const one = library.save(studio.document);
  await started.promise;
  studio.change('Edit title', (value) => {
    value.title = 'Version two';
  });
  const two = library.save(studio.document);
  await Promise.resolve();
  assert.equal(writes.length, 1);
  gate.resolve();
  await Promise.all([one, two]);
  assert.equal(maxActive, 1);
  assert.deepEqual(
    writes.map((value) => value.title),
    ['Version one', 'Version two'],
  );
  assert.equal((await assets.restore()).title, 'Version two');
  assert.equal((await assets.listProjects()).length, 1);
});

test('opening another project waits for pending edits and cannot save them under the destination identity', async (t) => {
  const { studio, assets, library } = await fixture(t);
  const one = document('First'),
    two = document('Second');
  await assets.save(two);
  await studio.activateDocument(one);
  const originalSave = assets.save.bind(assets),
    gate = deferred(),
    started = deferred();
  let paused = false;
  assets.save = async (value) => {
    if (!paused) {
      paused = true;
      started.resolve();
      await gate.promise;
    }
    return originalSave(value);
  };
  const saving = library.save(studio.document);
  await started.promise;
  studio.change('Rename before switch', (value) => {
    value.title = 'First final';
  });
  const opening = library.open(two.id);
  assert.equal(studio.document.id, one.id);
  gate.resolve();
  await saving;
  await opening;
  assert.equal(studio.document.id, two.id);
  assert.equal(studio.document.title, 'Second');
  assert.equal((await assets.restore()).id, two.id);
  assert.equal((await assets.openProject(one.id)).title, 'First final');
});

test('failed flushing or opening keeps the current editable document and releases operation state', async (t) => {
  const { studio, assets, library } = await fixture(t);
  const one = document('Current'),
    two = document('Destination');
  await assets.save(two);
  await studio.activateDocument(one);
  const originalSave = assets.save.bind(assets);
  assets.save = async () => {
    throw new Error('Quota exhausted');
  };
  await assert.rejects(library.open(two.id), /Quota exhausted/);
  assert.equal(studio.document.id, one.id);
  assert.equal(studio.document.title, 'Current');
  assert.equal(library.busy, false);
  assert.equal(studio.activations.length, 1);
  assets.save = originalSave;
  await assert.rejects(library.open('missing-project'), /exist|found|identity/i);
  assert.equal(studio.document.id, one.id);
  assert.equal(library.busy, false);
  assert.equal((await assets.restore()).id, one.id);
});

test('rename, duplicate and favorites manage independent projects without replacing the active document', async (t) => {
  const { studio, assets, library } = await fixture(t);
  const current = await library.create('Current');
  studio.change('Add page', (value) => value.pages.push(newPage('original', 'Page', 100, 120)));
  await library.flush();
  const copy = await library.duplicate(current.id);
  assert.equal(studio.document.id, current.id);
  assert.notEqual(copy.id, current.id);
  assert.equal(copy.pages[0].sourceId, 'original');
  await library.rename(copy.id, 'Saved copy');
  assert.equal(studio.document.title, 'Current');
  await library.favorite(copy.id, true);
  await library.filter('favorites');
  assert.equal(library.items.length, 1);
  assert.equal(library.items[0].id, copy.id);
  assert.equal(library.items[0].title, 'Saved copy');
  assert.equal(library.items[0].favorite, true);
  await library.rename(current.id, 'Current revised');
  assert.equal(studio.document.title, 'Current revised');
  assert.equal(studio.history.undoStack.at(-1).label, 'Rename project');
  assert.equal((await assets.restore()).id, current.id);
  assert.equal((await assets.listProjects()).length, 2);
});

test('trashing the current project clears the active document; restore preserves identity and shared originals', async (t) => {
  const { studio, assets, library } = await fixture(t);
  const current = await library.create('Review');
  studio.change('Add page', (value) => value.pages.push(newPage('original', 'Page', 100, 120)));
  await library.flush();
  const copy = await library.duplicate(current.id);
  await library.trash(current.id);
  assert.notEqual(studio.document.id, current.id);
  assert.equal(studio.document.pages.length, 0);
  assert.equal(library.snapshot().currentId, '');
  assert.equal(await assets.restore(), null);
  await library.flush();
  assert.equal(await assets.restore(), null);
  await library.filter('trash');
  assert.equal(library.items[0].id, current.id);
  await library.restore(current.id);
  await library.open(current.id);
  assert.equal(studio.document.id, current.id);
  assert.equal(studio.document.pages.length, 1);
  await library.trash(copy.id);
  await library.delete(copy.id);
  assert.equal(studio.document.id, current.id);
  assert.equal(await (await assets.get('original')).text(), 'shared original');
});

test('Home recent projects remain independent of the Files search, favorites and Trash filters', async (t) => {
  const { library } = await fixture(t);
  const first = await library.create('Alpha'),
    second = await library.create('Beta');
  await library.favorite(first.id, true);
  await library.filter('favorites');
  await library.search('Alpha');
  assert.deepEqual(
    library.items.map((value) => value.id),
    [first.id],
  );
  assert.deepEqual(
    new Set(library.recentItems.map((value) => value.id)),
    new Set([first.id, second.id]),
  );
  await library.search('No matching project');
  assert.deepEqual(library.items, []);
  assert.equal(library.recentItems.length, 2);
  await library.trash(first.id);
  await library.filter('trash');
  await library.search('');
  assert.deepEqual(
    library.items.map((value) => value.id),
    [first.id],
  );
  assert.deepEqual(
    library.recentItems.map((value) => value.id),
    [second.id],
  );
});

test('unchanged active projects are not rewritten after creating or opening them', async (t) => {
  const { assets, library } = await fixture(t);
  const created = await library.create('Stable');
  let writes = 0;
  const originalSave = assets.save.bind(assets);
  assets.save = (value) => {
    writes++;
    return originalSave(value);
  };
  await library.flush();
  assert.equal(writes, 0, 'History.replace clones must not invalidate the confirmed-save marker');
  await library.open(created.id);
  writes = 0;
  await library.flush();
  assert.equal(writes, 0);
});

test('a confirmed save remains successful when catalog refresh temporarily fails', async (t) => {
  const { studio, assets, library } = await fixture(t);
  await studio.activateDocument(document('Saved despite listing failure'));
  assets.listProjects = async () => {
    throw new Error('Catalog temporarily unavailable');
  };
  await library.save(studio.document);
  assert.equal((await assets.restore()).id, studio.document.id);
  assert.equal(library.snapshot().currentId, studio.document.id);
});

test('persistence requests preserve click activation but unavailable or busy libraries never prompt', async (t) => {
  const { assets, library } = await fixture(t);
  let prompts = 0;
  assets.requestPersistence = () => {
    prompts++;
    return Promise.resolve({ persisted: true });
  };
  library.busy = true;
  await assert.rejects(async () => library.requestPersistence(), /operation|finish|busy/);
  assert.equal(prompts, 0);
  library.busy = false;
  library.available = false;
  await assert.rejects(async () => library.requestPersistence(), /unavailable/);
  assert.equal(prompts, 0);
  library.available = true;
  const request = library.requestPersistence();
  assert.equal(prompts, 1, 'The permission request must start in the originating click');
  await request;
});

test('project dispatcher invokes managed operations and rejects unsupported commands', async (t) => {
  const { studio, library } = await fixture(t);
  await dispatchProject(studio, { type: 'project-new', title: 'From command' });
  assert.equal(studio.document.title, 'From command');
  await dispatchProject(studio, { type: 'project-filter', value: 'all' });
  dispatchProject(studio, { type: 'project-select', id: studio.document.id });
  assert.equal(library.selectedId, studio.document.id);
  assert.throws(() => dispatchProject(studio, { type: 'project-unknown' }), /Unsupported/);
});

test('Home project creation uses the shared controller policy when it is available', async (t) => {
  const { studio, library } = await fixture(t);
  const titles = [];
  studio.createProject = (title) => {
    titles.push(title);
    return library.create(title);
  };
  await dispatchProject(studio, { type: 'project-new', title: 'Through shared creation' });
  assert.deepEqual(titles, ['Through shared creation']);
  assert.equal(studio.document.title, 'Through shared creation');
});

test('a visibility flush during project creation cannot move recovery back to the previous document', async (t) => {
  const { studio, assets, library } = await fixture(t);
  const previous = await library.create('Previous');
  studio.change('Edit previous', (value) => {
    value.title = 'Previous edited';
  });
  const activate = studio.activateDocument.bind(studio),
    blocked = deferred(),
    release = deferred();
  studio.activateDocument = async (value) => {
    blocked.resolve(value);
    await release.promise;
    return activate(value);
  };
  const creating = library.create('New active project');
  const created = await blocked.promise;
  assert.equal(library.busy, true);
  assert.equal(studio.document.id, previous.id);
  assert.equal((await assets.restore()).id, created.id);
  await library.flush(); // visibilitychange can run outside the command dispatcher.
  assert.equal((await assets.restore()).id, created.id);
  release.resolve();
  await creating;
  assert.equal(studio.document.id, created.id);
  assert.equal((await assets.restore()).id, created.id);
  assert.equal((await assets.openProject(previous.id)).title, 'Previous edited');
});

test('a failed copy does not poison later opening or creation when the current project is saved', async (t) => {
  const { studio, assets, library } = await fixture(t);
  const first = await library.create('First saved project');
  const second = await library.create('Second saved project');
  const save = assets.save.bind(assets);
  assets.save = async () => {
    throw new DOMException('Storage was temporarily unavailable', 'QuotaExceededError');
  };
  await assert.rejects(library.saveCopy(), { name: 'QuotaExceededError' });
  assert.equal(studio.document.id, second.id);
  assert.equal((await assets.restore()).id, second.id);
  assets.save = save;
  await library.open(first.id);
  assert.equal(studio.document.id, first.id);
  assert.equal(library.error, null);
  const third = await library.create('New work after recovery');
  assert.equal(studio.document.id, third.id);
  assert.equal((await assets.listProjects()).length, 3);
});

test('opening another project persists an undo made while an older autosave is pending', async (t) => {
  const { studio, assets, library } = await fixture(t);
  const first = await library.create('Before undo');
  const second = await library.create('Destination');
  await library.open(first.id);
  const original = studio.document;
  const save = assets.save.bind(assets),
    started = deferred(),
    release = deferred();
  let firstWrite = true;
  assets.save = async (value) => {
    if (firstWrite) {
      firstWrite = false;
      started.resolve();
      await release.promise;
    }
    return save(value);
  };
  studio.change('Edit that is undone', (value) => (value.title = 'Undone edit'));
  const saving = library.save(studio.document);
  await started.promise;
  assert.equal(studio.history.undo(), true);
  assert.equal(studio.document, original);
  const opening = library.open(second.id);
  release.resolve();
  await Promise.all([saving, opening]);
  assert.equal(studio.document.id, second.id);
  assert.equal((await assets.readProject(first.id)).title, 'Before undo');
  assert.equal((await assets.restore()).id, second.id);
});

test('a database version change withdraws project capabilities and preserves the reload instruction', async (t) => {
  const { studio, assets, library } = await fixture(t);
  const saved = await library.create('Saved before upgrade');
  const upgraded = await new Promise((resolve, reject) => {
    const request = assets.factory.open(assets.name, 4);
    request.onerror = () => reject(request.error);
    request.onsuccess = () => resolve(request.result);
  });
  t.after(() => upgraded.close());
  assert.equal(assets.db, null);
  assert.equal(assets.requiresReload, true);
  assert.equal(library.available, false);
  assert.equal(library.snapshot().available, false);
  assert.match(library.snapshot().error, /Reload before continuing/);
  await assert.rejects(library.create('New project'), /Reload before continuing/);
  await assert.rejects(library.open(saved.id), /Reload before continuing/);
  await assert.rejects(library.requestPersistence(), /Reload before continuing/);
  assert.equal(studio.document.id, saved.id);
  const snapshot = await new Promise((resolve, reject) => {
    const request = upgraded
      .transaction('documents')
      .objectStore('documents')
      .get(`project:${saved.id}`);
    request.onerror = () => reject(request.error);
    request.onsuccess = () => resolve(request.result);
  });
  assert.equal(snapshot.title, saved.title);
});
