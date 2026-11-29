import test from 'node:test';
import assert from 'node:assert/strict';
import { IDBFactory } from 'fake-indexeddb';
import { AssetStore } from '../web/lib/storage.js';
import { History, newDocument, newPage, clone } from '../web/lib/model.js';
import { ProjectLibrary, dispatchProject } from '../web/lib/project-library.js';

async function tab(t, factory) {
  const assets = await new AssetStore({ indexedDBImpl: factory, memoryLimit: 0 }).open();
  assert.equal(assets.error, null);
  t.after(() => assets.db?.close());
  const studio = {
    assets,
    history: new History(newDocument()),
    saveTimer: 0,
    get document() {
      return this.history.document;
    },
    publish() {},
    change(label, mutate) {
      return this.history.change(label, mutate);
    },
    async activateDocument(document) {
      clearTimeout(this.saveTimer);
      this.history.replace(document);
    },
    async run(_, action) {
      return action();
    },
  };
  const library = (studio.projectLibrary = new ProjectLibrary(studio));
  await library.initialize();
  return { studio, assets, library };
}
async function conflictingTabs(t) {
  const factory = new IDBFactory(),
    first = await tab(t, factory);
  await first.assets.put(
    new Blob(['shared original image bytes'], { type: 'image/png' }),
    'original',
  );
  const shared = await first.library.create('Shared project');
  first.studio.change('Add page', (document) =>
    document.pages.push(newPage('original', 'Original page', 100, 120)),
  );
  await first.library.flush();
  const second = await tab(t, factory);
  await second.library.open(shared.id);
  first.studio.change('First tab edits', (document) => {
    document.title = 'First tab saved';
    document.pages[0].name = 'First tab page';
  });
  await first.library.flush();
  second.studio.change('Second tab edits', (document) => {
    document.title = 'Second tab unsaved';
    document.pages[0].name = 'Second tab page';
    document.pages.push(newPage('original', 'Second tab extra page', 100, 120));
  });
  await assert.rejects(second.library.flush(), { kind: 'conflict' });
  return { first, second, shared };
}

test('save current as copy resolves a real cross-tab conflict while preserving both versions and shared originals', async (t) => {
  const { first, second, shared } = await conflictingTabs(t);
  const unsaved = clone(second.studio.document);
  assert.equal(second.studio.document.id, shared.id);
  assert.match(second.library.error, /another tab/);
  const copy = await dispatchProject(second.studio, { type: 'project-save-copy' });
  assert.notEqual(copy.id, shared.id);
  assert.equal(second.studio.document.id, copy.id);
  assert.equal(copy.title, `${unsaved.title} copy`);
  assert.deepEqual(copy.pages, unsaved.pages);
  assert.equal(second.library.error, null);
  assert.equal(second.library.busy, false);
  assert.equal((await second.assets.restore()).id, copy.id);
  assert.equal(second.library.snapshot().currentId, copy.id);
  assert.equal((await second.assets.listProjects()).length, 2);

  const original = await first.assets.openProject(shared.id);
  assert.equal(original.title, 'First tab saved');
  assert.equal(original.pages.length, 1);
  assert.equal(original.pages[0].name, 'First tab page');
  const savedCopy = await first.assets.openProject(copy.id);
  assert.deepEqual(savedCopy.pages, unsaved.pages);
  assert.ok(savedCopy.pages.every((page) => page.sourceId === original.pages[0].sourceId));
  assert.equal(await (await first.assets.get('original')).text(), 'shared original image bytes');
});

test('a failed conflict-copy save retains the unsaved current document and a later retry succeeds', async (t) => {
  const { first, second, shared } = await conflictingTabs(t);
  const unsaved = clone(second.studio.document),
    save = second.assets.save.bind(second.assets);
  second.assets.save = async () => {
    throw new DOMException('No storage available', 'QuotaExceededError');
  };
  await assert.rejects(second.library.saveCopy(), { name: 'QuotaExceededError' });
  assert.deepEqual(second.studio.document, unsaved);
  assert.equal(second.library.busy, false);
  assert.equal((await first.assets.listProjects()).length, 1);
  second.assets.save = save;
  const copy = await second.library.saveCopy();
  assert.notEqual(copy.id, shared.id);
  assert.deepEqual(copy.pages, unsaved.pages);
  assert.equal((await second.assets.restore()).id, copy.id);
  assert.equal((await first.assets.openProject(shared.id)).title, 'First tab saved');
});

test('restoring the original after conflict recovery cannot authorize the losing tab stale document', async (t) => {
  const { first, second, shared } = await conflictingTabs(t);
  const stale = clone(second.studio.document),
    copy = await second.library.saveCopy();
  await first.library.trash(shared.id);
  await assert.rejects(second.assets.save(stale), /in Trash/);
  await first.library.restore(shared.id);
  await assert.rejects(second.assets.save(stale), { kind: 'conflict' });
  assert.equal(second.studio.document.id, copy.id);
  assert.equal((await second.assets.listProjects()).length, 2);
  await second.library.open(shared.id);
  assert.equal(second.studio.document.title, 'First tab saved');
  second.studio.change(
    'Reviewed latest version',
    (document) => (document.title = 'Reviewed latest'),
  );
  await second.library.flush();
  assert.equal((await second.assets.restore()).title, 'Reviewed latest');
  assert.equal((await second.assets.openProject(copy.id)).pages.length, 2);
});

test('coordinator Show more traverses more than 100 projects and clears its cursor when filtering', async (t) => {
  const { assets, library } = await tab(t, new IDBFactory());
  for (let index = 0; index < 205; index++)
    await assets.save({ ...newDocument(), title: `Project ${String(index).padStart(3, '0')}` });
  await library.filter('all');
  assert.equal(library.items.length, 100);
  assert.equal(library.snapshot().canLoadMore, true);
  await dispatchProject(library.studio, { type: 'project-more' });
  assert.equal(library.items.length, 200);
  assert.equal(library.snapshot().canLoadMore, true);
  await library.loadMore();
  assert.equal(library.items.length, 205);
  assert.equal(new Set(library.items.map((item) => item.id)).size, 205);
  assert.equal(library.items.at(-1).title, 'Project 204');
  assert.equal(library.snapshot().canLoadMore, false);
  const selected = library.items.at(-1).id;
  library.select(selected);
  assert.equal(library.snapshot().selectedId, selected);
  await library.favorite(selected, true);
  assert.equal(library.items.length, 205);
  assert.equal(library.snapshot().selectedId, selected);
  assert.equal(library.items.at(-1).favorite, true);
  await library.favorite(selected, false);
  assert.equal(library.items.length, 205);
  await library.search('Project 20');
  assert.equal(library.items.length, 5);
  assert.equal(library.snapshot().canLoadMore, false);
  await library.filter('favorites');
  assert.equal(library.items.length, 0);
  assert.equal(library.cursor, null);
  await library.loadMore();
  assert.equal(library.items.length, 0);
});
