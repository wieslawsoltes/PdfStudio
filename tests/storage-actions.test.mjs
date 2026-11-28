import test from 'node:test';
import assert from 'node:assert/strict';
import { IDBFactory } from 'fake-indexeddb';
import { StorageManager, WorkspaceProvider } from '../web/lib/storage-providers/index.js';
import { saveToStorage, dispatchStorage } from '../web/lib/storage-actions.js';
import { newDocument, newPage } from '../web/lib/model.js';

async function setup() {
  const provider = new WorkspaceProvider({ indexedDBImpl: new IDBFactory() });
  const storage = new StorageManager({ providers: [provider] });
  await storage.initialize();
  const document = newDocument();
  document.title = 'Review project';
  document.pages.push(newPage('original', 'Scan', 300, 400));
  const studio = {
    document,
    storage,
    documentLocations: new Map(),
    publish() {},
    progressUpdate() {},
    assets: { pack: async () => new Blob(['project']) },
    run: async (_, fn) => fn(),
    importFiles: async () => {},
  };
  return { studio, storage, provider };
}

test('editor saves bind to exact revisions and never silently overwrite a competing writer', async () => {
  const { studio, storage, provider } = await setup();
  const first = await saveToStorage(studio, 'project');
  assert.equal(first.name, 'Review project.pdfstudio');
  const second = await saveToStorage(studio, 'project');
  assert.equal(second.id, first.id);
  assert.notEqual(second.revision, first.revision);
  const remote = await provider.write(new Blob(['another writer']), {
    existingId: second.id,
    name: second.name,
    expectedRevision: second.revision,
  });
  await assert.rejects(saveToStorage(studio, 'project'), (error) => error.kind === 'conflict');
  assert.equal(await (await provider.read(second.id)).text(), 'another writer');
  assert.equal(studio.storageSaveOperation, null);
  const copy = await saveToStorage(studio, 'project', { copy: true });
  assert.notEqual(copy.id, second.id);
  assert.equal(copy.name, 'Review project copy.pdfstudio');
  await storage.refresh();
  const replaced = await saveToStorage(studio, 'project', {
    existingId: second.id,
    name: second.name,
    replace: true,
  });
  assert.notEqual(replaced.revision, remote.revision);
  assert.equal(await (await provider.read(second.id)).text(), 'project');
});

test('opening a remote project binds its original filename even when the document title differs', async () => {
  const { studio, storage, provider } = await setup();
  const item = await provider.write(new Blob(['project']), { name: 'Original filename.pdfstudio' });
  await storage.refresh();
  studio.importFiles = async (files) => assert.equal(files[0].name, item.name);
  await dispatchStorage(studio, { type: 'storage-open', id: item.id });
  const saved = await saveToStorage(studio, 'project');
  assert.equal(saved.id, item.id);
  assert.equal(saved.name, item.name);
});

test('save picker starts synchronously and cancellation while packing never starts an upload', async () => {
  const { studio } = await setup();
  let resolvePack,
    pickerStarted = false,
    wrote = false;
  studio.storage.prepareWrite = () => {
    pickerStarted = true;
    return Promise.resolve(null);
  };
  studio.assets.pack = () =>
    new Promise((resolve) => {
      resolvePack = resolve;
    });
  studio.storage.write = () => {
    wrote = true;
    throw new Error('Must not upload');
  };
  const saving = saveToStorage(studio, 'project');
  const rejected = assert.rejects(saving, { name: 'AbortError' });
  assert.equal(pickerStarted, true);
  await Promise.resolve();
  dispatchStorage(studio, { type: 'storage-cancel' });
  resolvePack(new Blob(['project']));
  await rejected;
  assert.equal(wrote, false);
  assert.equal(studio.storageSaveOperation, null);
});

test('rename and move retain the editable project binding while delete releases it', async () => {
  const { studio, storage, provider } = await setup();
  const first = await saveToStorage(studio, 'project');
  await dispatchStorage(studio, {
    type: 'storage-rename',
    id: first.id,
    name: 'Renamed.pdfstudio',
  });
  const renamed = await saveToStorage(studio, 'project');
  assert.equal(renamed.id, first.id);
  assert.equal(renamed.name, 'Renamed.pdfstudio');
  const folder = await storage.createFolder('Reviews');
  await dispatchStorage(studio, { type: 'storage-move', id: first.id, parentId: folder.id });
  await storage.openFolder(folder.id);
  const moved = await saveToStorage(studio, 'project');
  assert.equal(moved.id, first.id);
  assert.equal(moved.parentId, folder.id);
  await dispatchStorage(studio, { type: 'storage-delete', id: first.id });
  assert.equal(studio.documentLocations.get(studio.document.id).project, undefined);
  await assert.rejects(provider.metadata(first.id), (error) => error.kind === 'not_found');
});
