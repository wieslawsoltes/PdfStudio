import test from 'node:test';
import assert from 'node:assert/strict';
import { IDBFactory } from 'fake-indexeddb';
import { StorageManager, WorkspaceProvider } from '../web/lib/storage-providers/index.js';

const auth = () => ({
  disconnect() {},
  connected: () => false,
  prepareGoogle: async () => {},
  status: () => ({ state: 'ready' }),
});
const deferred = () => {
  let resolve;
  const promise = new Promise((r) => {
    resolve = r;
  });
  return { promise, resolve };
};
async function fixture(t) {
  const workspace = new WorkspaceProvider({ indexedDBImpl: new IDBFactory() });
  const manager = new StorageManager({ providers: [workspace], auth: auth() });
  await manager.initialize();
  t.after(() => workspace.disconnect());
  return { manager, workspace };
}
const pdf = () => new Blob(['%PDF-managed'], { type: 'application/pdf' });

test('workspace catalogs preserve each file parent and type across folder-independent browsing', async (t) => {
  const { manager } = await fixture(t);
  const folder = await manager.createFolder('Invoices');
  await manager.openFolder(folder.id);
  const file = await manager.write(pdf(), { name: 'Invoice.pdf' });
  const project = await manager.write(new Blob(['project']), { name: 'Working.pdfstudio' });
  await manager.up();
  await manager.setView('documents');
  assert.deepEqual(
    manager.items.map((item) => item.id),
    [file.id],
  );
  assert.equal(manager.items[0].parentId, folder.id);
  assert.equal(manager.items[0].documentKind, 'pdf');
  assert.equal(await (await manager.read(file.id)).blob.text(), '%PDF-managed');
  await manager.setView('projects');
  assert.deepEqual(
    manager.items.map((item) => item.id),
    [project.id],
  );
  assert.equal(manager.items[0].parentId, folder.id);
  assert.equal(manager.snapshot().view, 'projects');
});

test('new nonfavorite writes do not leak into Favorites and moving a favorite keeps it visible globally', async (t) => {
  const { manager } = await fixture(t);
  const folder = await manager.createFolder('Archive');
  const favorite = await manager.write(pdf(), { name: 'Favorite.pdf' });
  await manager.favorite(favorite.id, true);
  await manager.setView('favorites');
  await manager.write(pdf(), { name: 'Not favorite.pdf' });
  assert.deepEqual(
    manager.items.map((item) => item.id),
    [favorite.id],
  );
  await manager.move(favorite.id, folder.id);
  assert.deepEqual(
    manager.items.map((item) => item.id),
    [favorite.id],
  );
  assert.equal(manager.items[0].parentId, folder.id);
});

test('renaming and creating files keep Projects and Documents membership accurate', async (t) => {
  const { manager } = await fixture(t);
  const file = await manager.write(new Blob(['project']), { name: 'Draft.pdfstudio' });
  await manager.setView('projects');
  await manager.rename(file.id, 'Notes.txt');
  assert.deepEqual(manager.items, []);
  await manager.write(pdf(), { name: 'A document.pdf' });
  assert.deepEqual(manager.items, []);
  await manager.setView('documents');
  assert.equal(manager.items.length, 1);
  assert.throws(() => manager.createFolder('Not a document'), { kind: 'invalid' });
  assert.equal(manager.items.length, 1);
  assert.equal(manager.items[0].kind, 'file');
});

test('Files Trash restores folder trees and retains the chosen view after operations', async (t) => {
  const { manager } = await fixture(t);
  const folder = await manager.createFolder('Reports');
  await manager.openFolder(folder.id);
  const file = await manager.write(pdf(), { name: 'Report.pdf' });
  await manager.up();
  await manager.trash(folder.id);
  assert.deepEqual(manager.items, []);
  await manager.setView('trash');
  assert.deepEqual(
    manager.items.map((item) => item.id),
    [folder.id],
  );
  await manager.restore(folder.id);
  assert.equal(manager.view, 'trash');
  assert.deepEqual(manager.items, []);
  await manager.setView('documents');
  assert.deepEqual(
    manager.items.map((item) => item.id),
    [file.id],
  );
  assert.equal(manager.items[0].parentId, folder.id);
});

test('confirmed workspace preference changes do not fail because a later listing fails', async (t) => {
  const { manager, workspace } = await fixture(t);
  const file = await manager.write(pdf(), { name: 'Retained.pdf' });
  await manager.setView('favorites');
  workspace.catalog = async () => {
    throw new Error('Listing unavailable');
  };
  await manager.favorite(file.id, true);
  assert.equal((await workspace.metadata(file.id)).favorite, true);
  assert.equal(manager.busy, false);
});

test('opening a globally favorited nested folder builds navigation from its actual parent', async (t) => {
  const { manager } = await fixture(t);
  const parent = await manager.createFolder('Parent');
  const unrelated = await manager.createFolder('Unrelated');
  await manager.openFolder(parent.id);
  const nested = await manager.createFolder('Nested');
  await manager.favorite(nested.id, true);
  await manager.up();
  await manager.openFolder(unrelated.id);
  await manager.setView('favorites');
  await manager.openFolder(nested.id);
  assert.equal(manager.folder.id, nested.id);
  assert.ok(!manager.breadcrumbs.some((crumb) => crumb.id === unrelated.id));
  await manager.up();
  assert.equal(manager.folder.id, parent.id);
});

test('public deployment configuration allows a persistent tenant override using the same client ID', () => {
  const data = new Map();
  const localStorageImpl = {
    getItem: (key) => data.get(key),
    setItem: (key, value) => data.set(key, value),
  };
  const config = { onedrive: { clientId: 'deployment-client', tenant: 'common' } };
  const options = {
    config,
    localStorageImpl,
    auth: auth(),
    providers: [
      { id: 'onedrive', label: 'OneDrive', mode: 'cloud', connected: false, capabilities: {} },
    ],
  };
  const manager = new StorageManager(options);
  assert.equal(manager.snapshot().providers[0].configuredByDeployment, true);
  manager.configure('onedrive', {
    clientId: 'deployment-client',
    tenant: 'consumers',
    redirectUri: 'https://app.example/callback.html',
  });
  const reloaded = new StorageManager(options);
  assert.equal(reloaded.config.onedrive.tenant, 'consumers');
  assert.equal(reloaded.snapshot().providers[0].configuredByDeployment, false);
  assert.equal(reloaded.config.onedrive.redirectUri, 'https://app.example/callback.html');
  reloaded.configure('onedrive', { clientId: '' });
  const reset = new StorageManager(options);
  assert.equal(reset.config.onedrive.tenant, 'common');
  assert.equal(reset.snapshot().providers[0].configuredByDeployment, true);
  assert.equal(reset.config.onedrive.redirectUri, undefined);
});

test('late restored OS folder access populates an already selected location', async (t) => {
  const workspace = new WorkspaceProvider({ indexedDBImpl: new IDBFactory() });
  t.after(() => workspace.disconnect());
  const ready = deferred();
  let connected = false,
    loads = 0;
  const local = {
    id: 'local',
    label: 'Device folder',
    mode: 'directory',
    capabilities: { list: true },
    get connected() {
      return connected;
    },
    root: () => ({ id: 'root', name: connected ? 'Remembered folder' : 'Device folder' }),
    async initialize() {
      await ready.promise;
      connected = true;
    },
    async list() {
      loads++;
      return {
        items: [
          {
            id: 'saved.pdf',
            providerId: 'local',
            name: 'Saved.pdf',
            kind: 'file',
            parentId: 'root',
          },
        ],
        cursor: null,
      };
    },
  };
  const workspaceReady = deferred();
  const manager = new StorageManager({
    providers: [workspace, local],
    auth: auth(),
    onChange(state) {
      if (workspace.connected && !state.busy) workspaceReady.resolve();
    },
  });
  const initialized = manager.initialize();
  await workspaceReady.promise;
  await manager.selectProvider('local');
  assert.equal(manager.items.length, 0);
  ready.resolve();
  await initialized;
  assert.equal(loads, 1);
  assert.equal(manager.folder.name, 'Remembered folder');
  assert.equal(manager.items[0].name, 'Saved.pdf');
});
