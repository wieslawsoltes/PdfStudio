import test from 'node:test';
import assert from 'node:assert/strict';
import { IDBFactory } from 'fake-indexeddb';
import { AssetStore } from '../web/lib/storage.js';
import { newDocument, newPage } from '../web/lib/model.js';
import { ProjectLibrary } from '../web/lib/project-library.js';

async function fixture(t, options = {}) {
  const factory = options.indexedDBImpl || new IDBFactory();
  const store = await new AssetStore({ ...options, indexedDBImpl: factory }).open();
  assert.equal(store.error, null);
  t.after(() => store.db?.close());
  return { factory, store };
}
const project = (title, sourceId) => ({
  ...newDocument(),
  title,
  pages: sourceId ? [newPage(sourceId, title, 20, 30)] : [],
});
function seedLegacy(factory, document, asset) {
  return new Promise((resolve, reject) => {
    const request = factory.open('pdf-studio-v1', 1);
    request.onupgradeneeded = () => {
      request.result.createObjectStore('assets');
      request.result.createObjectStore('documents');
    };
    request.onerror = () => reject(request.error);
    request.onsuccess = () => {
      const db = request.result,
        tx = db.transaction(['assets', 'documents'], 'readwrite');
      if (asset) tx.objectStore('assets').put(asset, 'original');
      tx.objectStore('documents').put(document, 'current');
      tx.oncomplete = () => {
        db.close();
        resolve();
      };
      tx.onerror = () => reject(tx.error);
    };
  });
}

test('independent projects survive reload and opening updates recovery without unpacking originals', async (t) => {
  const { factory, store } = await fixture(t, { memoryLimit: 0 });
  await store.put(new Blob(['immutable original'], { type: 'image/png' }), 'original');
  const one = project('Invoices', 'original'),
    two = project('Plans', 'original');
  await store.save(one);
  await store.save(two);
  store.db.close();
  const reloaded = await new AssetStore({ indexedDBImpl: factory, memoryLimit: 0 }).open();
  t.after(() => reloaded.db?.close());
  assert.deepEqual(
    (await reloaded.listProjects({ view: 'all' })).map((item) => item.title),
    ['Invoices', 'Plans'],
  );
  assert.equal((await reloaded.restore()).id, two.id);
  assert.equal((await reloaded.openProject(one.id)).pages[0].sourceId, 'original');
  assert.equal((await reloaded.restore()).id, one.id);
  assert.equal(reloaded.memory.size, 0);
  assert.equal(await (await reloaded.get('original')).text(), 'immutable original');
});

test('legacy recovery migrates atomically into the catalog and keeps the original recovery record', async (t) => {
  const factory = new IDBFactory(),
    document = project('Legacy scan', 'original');
  await seedLegacy(factory, document, new Blob(['legacy image']));
  const { store } = await fixture(t, { indexedDBImpl: factory });
  assert.equal((await store.listProjects())[0].id, document.id);
  assert.equal((await store.restore()).id, document.id);
  assert.equal(
    (await store.transaction('documents', 'readonly', (s) => s.get('legacy-current-v1'))).id,
    document.id,
  );
  assert.equal(await (await store.get('original')).text(), 'legacy image');
  await store.trashProject(document.id);
  await store.deleteProject(document.id);
  assert.equal(
    await store.transaction('documents', 'readonly', (s) => s.get('legacy-current-v1')),
    undefined,
  );
});

test('a blocked legacy upgrade explains the old tab and preserves projects when the connection is released', async (t) => {
  const factory = new IDBFactory(),
    document = project('Existing profile', 'original');
  await seedLegacy(factory, document, new Blob(['existing profile image']));
  const oldTab = await new Promise((resolve, reject) => {
    const request = factory.open('pdf-studio-v1', 1);
    request.onerror = () => reject(request.error);
    request.onsuccess = () => resolve(request.result);
  });
  t.after(() => oldTab.close());
  const blocked = await new AssetStore({ indexedDBImpl: factory }).open();
  assert.equal(blocked.db, null);
  assert.equal(blocked.requiresReload, true);
  assert.match(blocked.error.message, /Close other Pdf Studio tabs, then reload/);
  const library = new ProjectLibrary({ assets: blocked, publish() {} });
  await library.initialize();
  assert.equal(library.available, false);
  assert.match(library.error, /Close other Pdf Studio tabs, then reload/);
  oldTab.close();
  const reopened = await blocked.open();
  t.after(() => reopened.db?.close());
  assert.equal(reopened.error, null);
  assert.equal(reopened.requiresReload, false);
  assert.equal((await reopened.restore()).id, document.id);
  assert.equal(await (await reopened.get('original')).text(), 'existing profile image');
  await reopened.save(project('New project after upgrade'));
  assert.equal((await reopened.listProjects()).length, 2);
  assert.equal((await reopened.openProject(document.id)).title, 'Existing profile');
});

test('a newer stored schema requires an updated application instead of a volatile fallback', async (t) => {
  const factory = new IDBFactory();
  const newer = await new Promise((resolve, reject) => {
    const request = factory.open('pdf-studio-v1', 4);
    request.onerror = () => reject(request.error);
    request.onsuccess = () => resolve(request.result);
  });
  t.after(() => newer.close());
  const store = await new AssetStore({ indexedDBImpl: factory }).open();
  assert.equal(store.db, null);
  assert.equal(store.requiresReload, true);
  assert.match(store.error.message, /newer version.*Reload the updated application/);
  assert.equal(store.error.cause.name, 'VersionError');
});

test('invalid legacy recovery remains intact and is reported without destroying the database', async (t) => {
  const factory = new IDBFactory(),
    invalid = { version: 1234, title: 'Recover manually' };
  await seedLegacy(factory, invalid);
  const { store } = await fixture(t, { indexedDBImpl: factory });
  assert.deepEqual(await store.listProjects(), []);
  assert.deepEqual(
    await store.transaction('documents', 'readonly', (s) => s.get('current')),
    invalid,
  );
  await assert.rejects(store.restore(), /Unsupported or invalid/);
  const fresh = project('New work after damaged recovery');
  await store.save(fresh);
  assert.equal((await store.restore()).id, fresh.id);
  assert.deepEqual(
    await store.transaction('documents', 'readonly', (s) => s.get('legacy-current-v1')),
    invalid,
  );
});

test('catalog browsing is bounded, indexed and never reads document snapshots or assets', async (t) => {
  const { store } = await fixture(t);
  for (let i = 0; i < 40; i++) await store.save(project(`Project ${String(i).padStart(2, '0')}`));
  const transactions = [],
    original = store.db.transaction.bind(store.db);
  store.db.transaction = (names, ...args) => {
    transactions.push(names);
    return original(names, ...args);
  };
  const items = await store.listProjects({ view: 'all', limit: 3 });
  assert.deepEqual(
    items.map((item) => item.title),
    ['Project 00', 'Project 01', 'Project 02'],
  );
  assert.deepEqual(transactions, [['projectMetadata']]);
  assert.equal((await store.listProjects({ query: '39' }))[0].title, 'Project 39');
  assert.ok(items.every((item) => !Object.keys(item).some((key) => key.startsWith('_'))));
  await assert.rejects(async () => store.listProjects({ limit: 0 }), /listing limit/);
});

test('project names, favorites and duplicated snapshots are independent while originals remain shared', async (t) => {
  const { store } = await fixture(t);
  await store.put(new Blob(['original']), 'original');
  const one = project('Original', 'original');
  await store.save(one);
  await store.favoriteProject(one.id, true);
  await store.renameProject(one.id, 'Renamed');
  const copy = await store.duplicateProject(one.id, 'Working copy');
  assert.notEqual(copy.id, one.id);
  assert.equal(copy.pages[0].sourceId, one.pages[0].sourceId);
  assert.equal((await store.restore()).id, one.id);
  assert.equal((await store.listProjects({ view: 'favorites' }))[0].title, 'Renamed');
  assert.equal((await store.listProjects({ view: 'favorites' })).length, 1);
  await store.trashProject(one.id);
  await store.deleteProject(one.id);
  assert.equal((await store.openProject(copy.id)).title, 'Working copy');
  assert.equal(await (await store.get('original')).text(), 'original');
});

test('trash clears current recovery, prevents stale autosave and restores the same project identity', async (t) => {
  const { store } = await fixture(t),
    one = project('One'),
    two = project('Two');
  await store.save(one);
  await store.save(two);
  await store.trashProject(one.id);
  assert.equal((await store.restore()).id, two.id);
  await store.trashProject(two.id);
  assert.equal(await store.restore(), null);
  assert.deepEqual(await store.listProjects(), []);
  assert.equal((await store.listProjects({ view: 'trash' })).length, 2);
  await assert.rejects(store.save(one), /in Trash/);
  await assert.rejects(store.openProject(one.id), /in Trash/);
  await store.restoreProject(one.id);
  assert.equal((await store.openProject(one.id)).id, one.id);
  assert.equal((await store.restore()).id, one.id);
  await assert.rejects(store.deleteProject(one.id), /Move this project to Trash/);
});

test('missing originals cannot switch recovery to a damaged project or create a broken duplicate', async (t) => {
  const { store } = await fixture(t);
  await store.put(new Blob(['image']), 'original');
  const bad = project('Missing original', 'original'),
    good = project('Working');
  await store.save(bad);
  await store.save(good);
  await store.transaction('assets', 'readwrite', (s) => s.delete('original'));
  await assert.rejects(store.openProject(bad.id), /missing an original/);
  await assert.rejects(store.duplicateProject(bad.id), /missing an original/);
  assert.equal((await store.restore()).id, good.id);
  assert.equal((await store.listProjects()).length, 2);
});

test('browser quota and persistence state are explicit and project counts do not load originals', async (t) => {
  let durable = false,
    requests = 0;
  const { store } = await fixture(t, {
    navigatorImpl: {
      storage: {
        estimate: async () => ({ usage: 12345, quota: 99999 }),
        persisted: async () => durable,
        persist: async () => {
          requests++;
          return (durable = true);
        },
      },
    },
  });
  await store.save(project('Local'));
  assert.deepEqual(await store.storageInfo(), {
    usage: 12345,
    quota: 99999,
    persisted: false,
    canPersist: true,
    projects: 1,
    trash: 0,
  });
  assert.equal((await store.requestPersistence()).persisted, true);
  assert.equal(requests, 1);
  const unsupported = new AssetStore({ navigatorImpl: {} });
  assert.deepEqual(await unsupported.storageInfo(), {
    usage: null,
    quota: null,
    persisted: false,
    canPersist: false,
    projects: 0,
    trash: 0,
  });
});

test('concurrent tabs atomically reject stale autosaves and a catalog refresh cannot bypass revisions', async (t) => {
  const { factory, store: first } = await fixture(t);
  const document = project('Shared');
  await first.save(document);
  const { store: second } = await fixture(t, { indexedDBImpl: factory });
  const stale = await second.openProject(document.id);
  document.title = 'Saved by first tab';
  await first.save(document);
  assert.equal((await second.listProjects())[0].title, document.title);
  stale.title = 'Unsaved second tab edits';
  await assert.rejects(second.save(stale), { kind: 'conflict' });
  assert.equal(stale.title, 'Unsaved second tab edits');
  assert.equal((await first.restore()).title, document.title);
  const latest = await second.openProject(document.id);
  latest.title = 'Reviewed and saved';
  await second.save(latest);
  assert.equal((await second.restore()).title, latest.title);
});

test('exactly one writer wins a same-revision race across independent database connections', async (t) => {
  const { factory, store: first } = await fixture(t),
    document = project('Shared');
  await first.save(document);
  const { store: second } = await fixture(t, { indexedDBImpl: factory });
  const other = await second.openProject(document.id);
  document.title = 'First tab';
  other.title = 'Second tab';
  const outcomes = await Promise.allSettled([first.save(document), second.save(other)]);
  assert.equal(outcomes.filter((result) => result.status === 'fulfilled').length, 1);
  assert.equal(outcomes.find((result) => result.status === 'rejected').reason.kind, 'conflict');
  assert.ok(['First tab', 'Second tab'].includes((await first.restore()).title));
});

test('favorites and opening timestamps preserve content revisions while copied imports use fresh identities', async (t) => {
  const { factory, store: first } = await fixture(t),
    document = project('Shared');
  const saved = await first.save(document);
  const { store: second } = await fixture(t, { indexedDBImpl: factory });
  await second.openProject(document.id);
  await second.favoriteProject(document.id, true);
  assert.equal((await second.listProjects())[0].revision, saved.revision);
  document.title = 'Still safe to save';
  await first.save(document);
  assert.equal((await first.listProjects({ view: 'favorites' }))[0].title, document.title);
  const imported = await second.unpack(await first.pack(document));
  assert.notEqual(imported.id, document.id);
  await second.save(imported);
  assert.equal((await first.listProjects()).length, 2);
});

test('a deleted or restored project cannot be resurrected by another tab with stale edits', async (t) => {
  const { factory, store: first } = await fixture(t),
    document = project('Shared');
  await first.save(document);
  const { store: second } = await fixture(t, { indexedDBImpl: factory });
  const stale = await second.openProject(document.id);
  await first.trashProject(document.id);
  await first.restoreProject(document.id);
  await assert.rejects(second.save(stale), { kind: 'conflict' });
  const reopened = await second.openProject(document.id);
  await first.trashProject(document.id);
  await first.deleteProject(document.id);
  await assert.rejects(second.save(reopened), { kind: 'conflict' });
  assert.deepEqual(await second.listProjects({ view: 'all' }), []);
  assert.deepEqual(await second.listProjects({ view: 'trash' }), []);
});

test('project pages use scoped keyset cursors and remain complete after an earlier item is deleted', async (t) => {
  const { store } = await fixture(t);
  for (let index = 0; index < 27; index++)
    await store.save(project(`Item ${String(index).padStart(2, '0')}`));
  const first = await store.listProjectPage({ view: 'all', pageSize: 5 });
  assert.equal(first.items.length, 5);
  assert.ok(first.cursor);
  await store.trashProject(first.items[0].id);
  await store.deleteProject(first.items[0].id);
  const items = first.items.slice(1);
  let cursor = first.cursor;
  while (cursor) {
    const page = await store.listProjectPage({ view: 'all', pageSize: 5, cursor });
    items.push(...page.items);
    cursor = page.cursor;
  }
  assert.equal(items.length, 26);
  assert.equal(new Set(items.map((item) => item.id)).size, 26);
  assert.equal(items.at(-1).title, 'Item 26');
  await assert.rejects(
    async () => store.listProjectPage({ view: 'favorites', cursor: first.cursor }),
    /listing cursor/,
  );
  await assert.rejects(
    async () => store.listProjectPage({ view: 'all', query: 'Item 2', cursor: first.cursor }),
    /listing cursor/,
  );
  assert.equal((await store.listProjectPage({ view: 'all', query: 'Item 2' })).items.length, 7);
});
