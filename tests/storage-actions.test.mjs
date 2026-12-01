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
  studio.importFiles = async (files, options) => {
    assert.equal(files[0].name, item.name);
    assert.equal(options, undefined, 'project archives keep their own opening path');
    studio.document = { ...studio.document, id: crypto.randomUUID(), title: 'Archive title' };
  };
  await dispatchStorage(studio, { type: 'storage-open', id: item.id });
  const saved = await saveToStorage(studio, 'project');
  assert.equal(saved.id, item.id);
  assert.equal(saved.name, item.name);
});

test('opening PDF and image files requests an independent document without requiring browser project storage', async (t) => {
  for (const [name, type, binding] of [
    ['Incoming.pdf', 'application/pdf', 'pdf'],
    ['Incoming.png', 'image/png', null],
  ])
    await t.test(name, async () => {
      const { studio, storage, provider } = await setup();
      const previous = studio.document,
        before = structuredClone(previous),
        item = await provider.write(new Blob(['source'], { type }), { name, mimeType: type });
      await storage.refresh();
      studio.projectLibrary = {
        available: false,
        create() {
          assert.fail('Opening files must not create an empty project before decoding.');
        },
        flush() {
          assert.fail('An unavailable project store must not be required for file opening.');
        },
      };
      studio.importFiles = async (files, options) => {
        assert.deepEqual(options, { newProject: true, title: 'Incoming' });
        assert.equal(files[0].name, name);
        studio.document = newDocument();
        studio.document.title = options.title;
        studio.document.pages.push(newPage('incoming', name, 400, 500));
      };
      await dispatchStorage(studio, { type: 'storage-open', id: item.id });
      assert.deepEqual(previous, before);
      assert.notEqual(studio.document.id, previous.id);
      assert.deepEqual(
        studio.document.pages.map((page) => page.sourceId),
        ['incoming'],
      );
      assert.equal(studio.documentLocations.has(previous.id), false);
      if (binding)
        assert.equal(studio.documentLocations.get(studio.document.id)[binding].id, item.id);
      else assert.equal(studio.documentLocations.has(studio.document.id), false);
    });
});

test('a failed file import does not create an empty project or attach an overwrite destination', async () => {
  const { studio, storage, provider } = await setup();
  const previous = studio.document,
    item = await provider.write(new Blob(['invalid']), { name: 'Broken.pdf' });
  await storage.refresh();
  studio.projectLibrary = {
    available: true,
    create() {
      assert.fail('The importer owns staging and activation after decoding.');
    },
    flush() {
      assert.fail('Failed imports must not flush a replacement document.');
    },
  };
  studio.importFiles = async (_files, options) => {
    assert.equal(options.newProject, true);
    throw new Error('Invalid PDF');
  };
  await assert.rejects(
    dispatchStorage(studio, { type: 'storage-open', id: item.id }),
    /Invalid PDF/,
  );
  assert.equal(studio.document, previous);
  assert.equal(studio.documentLocations.size, 0);
});

test('password-pending or cancelled file opening cannot bind the current document to the selected source', async (t) => {
  for (const name of ['Locked.pdf', 'Cancelled.pdfstudio'])
    await t.test(name, async () => {
      const { studio, storage, provider } = await setup();
      const previous = studio.document,
        item = await provider.write(new Blob(['source']), { name });
      await storage.refresh();
      studio.importFiles = async () => {};
      await dispatchStorage(studio, { type: 'storage-open', id: item.id });
      assert.equal(studio.document, previous);
      assert.equal(studio.documentLocations.size, 0);
    });
});

test('opening a protected storage file forwards its deferred receipt without binding an overwrite destination', async () => {
  const { studio, storage, provider } = await setup();
  const previous = studio.document;
  const item = await provider.write(new Blob(['encrypted']), { name: 'Protected.pdf' });
  await storage.refresh();
  let finish;
  const receipt = {
    kind: 'deferred-document-import',
    completion: new Promise((resolve) => (finish = resolve)),
    cancel() {},
  };
  studio.importFiles = async (_files, options) => {
    assert.deepEqual(options, { newProject: true, title: 'Protected' });
    return receipt;
  };
  assert.equal(await dispatchStorage(studio, { type: 'storage-open', id: item.id }), receipt);
  assert.equal(studio.document, previous);
  assert.equal(studio.documentLocations.size, 0);
  studio.document = newDocument();
  finish({ documentId: studio.document.id, importedFiles: 1 });
  await receipt.completion;
  // Unlock deliberately produces an editable, unencrypted copy. It must not
  // overwrite the original protected source through a deferred remote binding.
  assert.equal(studio.documentLocations.size, 0);
});

test('opening review comments retains the current document and uses the comments import path', async () => {
  const { studio, storage, provider } = await setup();
  const previous = studio.document,
    item = await provider.write(new Blob(['comments']), { name: 'Review.xfdf' });
  await storage.refresh();
  studio.importFiles = async (files, options) => {
    assert.equal(files[0].name, 'Review.xfdf');
    assert.equal(options, undefined);
  };
  await dispatchStorage(studio, { type: 'storage-open', id: item.id });
  assert.equal(studio.document, previous);
  assert.equal(studio.documentLocations.size, 0);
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
