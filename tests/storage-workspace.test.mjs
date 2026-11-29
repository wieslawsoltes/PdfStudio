import test from 'node:test';
import assert from 'node:assert/strict';
import { IDBFactory } from 'fake-indexeddb';
import { WorkspaceProvider } from '../web/lib/storage-providers/workspace.js';

async function workspace(t, factory = new IDBFactory()) {
  const provider = new WorkspaceProvider({ indexedDBImpl: factory });
  await provider.connect();
  t.after(() => provider.disconnect());
  return provider;
}
const pdf = (text = 'PDF bytes') => new Blob([text], { type: 'application/pdf' });

test('workspace v1 migration indexes existing metadata without changing revisions or original bytes', async (t) => {
  const factory = new IDBFactory(),
    old = {
      id: 'old',
      providerId: 'workspace',
      name: 'Old.pdf',
      kind: 'file',
      parentId: 'root',
      mimeType: 'application/pdf',
      size: 8,
      modifiedTime: '2026-01-01T00:00:00.000Z',
      revision: 'original-revision',
    };
  await new Promise((resolve, reject) => {
    const request = factory.open('pdf-studio-file-workspace-v1', 1);
    request.onupgradeneeded = () => {
      request.result.createObjectStore('entries', { keyPath: 'id' });
      request.result.createObjectStore('blobs');
    };
    request.onerror = () => reject(request.error);
    request.onsuccess = () => {
      const db = request.result,
        tx = db.transaction(['entries', 'blobs'], 'readwrite');
      tx.objectStore('entries').put(old);
      tx.objectStore('blobs').put(pdf('original'), old.id);
      tx.oncomplete = () => {
        db.close();
        resolve();
      };
      tx.onerror = () => reject(tx.error);
    };
  });
  const provider = await workspace(t, factory),
    listed = (await provider.list()).items;
  assert.equal(listed[0].revision, old.revision);
  assert.equal(listed[0].createdTime, old.modifiedTime);
  assert.equal(listed[0].favorite, false);
  assert.equal(listed[0].documentKind, 'pdf');
  assert.equal(await (await provider.read(old.id)).text(), 'original');
});

test('folder keyset paging stays scoped, bounded and stable when preceding rows are removed', async (t) => {
  const provider = await workspace(t),
    folder = await provider.createFolder('One'),
    other = await provider.createFolder('Two');
  const files = [];
  for (let index = 0; index < 15; index++)
    files.push(
      await provider.write(pdf(), {
        parentId: folder.id,
        name: `${String(index).padStart(2, '0')}.pdf`,
      }),
    );
  await provider.write(pdf(), { parentId: other.id, name: 'Other.pdf' });
  const transactions = [],
    original = provider.db.transaction.bind(provider.db);
  provider.db.transaction = (names, ...args) => {
    transactions.push(names);
    return original(names, ...args);
  };
  const first = await provider.list({ parentId: folder.id, pageSize: 4 });
  assert.equal(first.items.length, 4);
  assert.ok(first.cursor);
  assert.deepEqual(transactions, [['entries']]);
  await provider.delete(files[0].id);
  const second = await provider.list({ parentId: folder.id, pageSize: 4, cursor: first.cursor });
  assert.deepEqual(
    second.items.map((item) => item.name),
    ['04.pdf', '05.pdf', '06.pdf', '07.pdf'],
  );
  const result = [...first.items.slice(1), ...second.items];
  let cursor = second.cursor;
  while (cursor) {
    const page = await provider.list({ parentId: folder.id, pageSize: 4, cursor });
    result.push(...page.items);
    cursor = page.cursor;
  }
  assert.equal(new Set(result.map((item) => item.id)).size, 14);
  assert.ok(result.every((item) => item.parentId === folder.id));
  await assert.rejects(provider.list({ parentId: other.id, cursor: first.cursor }), {
    kind: 'invalid',
  });
  assert.deepEqual(
    (await provider.list({ parentId: folder.id, query: '14' })).items.map((item) => item.name),
    ['14.pdf'],
  );
});

test('global catalog indexes projects, PDFs, favorites and recent opens across folders', async (t) => {
  const provider = await workspace(t),
    folder = await provider.createFolder('Projects');
  const project = await provider.write(new Blob(['project']), {
    parentId: folder.id,
    name: 'One.pdfstudio',
  });
  const document = await provider.write(pdf(), { name: 'One.pdf' });
  const image = await provider.write(new Blob(['image'], { type: 'image/png' }), {
    name: 'One.png',
  });
  assert.deepEqual(
    (await provider.catalog({ view: 'projects' })).items.map((item) => item.id),
    [project.id],
  );
  assert.deepEqual(
    (await provider.catalog({ view: 'documents' })).items.map((item) => item.id),
    [document.id],
  );
  await provider.setFavorite(project.id, true);
  assert.deepEqual(
    (await provider.catalog({ view: 'favorites' })).items.map((item) => item.id),
    [project.id],
  );
  const opened = await provider.markOpened(image.id);
  assert.ok(opened.openedTime);
  assert.equal(opened.revision, image.revision);
  assert.ok((await provider.catalog()).items.some((item) => item.id === project.id));
  await provider.trash(project.id);
  assert.equal((await provider.catalog({ view: 'favorites' })).items.length, 0);
  assert.equal((await provider.catalog({ view: 'projects' })).items.length, 0);
});

test('folder trash and restore are recursive and reject stale saves without discarding bytes', async (t) => {
  const provider = await workspace(t),
    parent = await provider.createFolder('Parent'),
    child = await provider.createFolder('Child', { parentId: parent.id });
  const file = await provider.write(pdf('keep me'), { name: 'One.pdf', parentId: child.id });
  await provider.setFavorite(file.id, true);
  const trashed = await provider.trash(parent.id, { expectedRevision: parent.revision });
  assert.ok(trashed.trashedAt);
  assert.equal((await provider.list()).items.length, 0);
  assert.deepEqual(
    (await provider.catalog({ view: 'trash' })).items.map((item) => item.id),
    [parent.id],
  );
  await assert.rejects(provider.read(file.id), { kind: 'not_found' });
  await assert.rejects(
    provider.write(pdf('stale'), {
      name: file.name,
      existingId: file.id,
      expectedRevision: file.revision,
    }),
    { kind: 'not_found' },
  );
  await provider.restore(parent.id);
  assert.equal(await (await provider.read(file.id)).text(), 'keep me');
  assert.equal((await provider.catalog({ view: 'favorites' })).items[0].id, file.id);
  assert.notEqual((await provider.metadata(file.id)).revision, file.revision);
  await assert.rejects(provider.purge(parent.id), { kind: 'invalid' });
  await provider.trash(parent.id);
  await provider.purge(parent.id);
  assert.equal((await provider.catalog({ view: 'trash' })).items.length, 0);
  await assert.rejects(provider.metadata(file.id, { allowTrash: true }), { kind: 'not_found' });
});

test('restoring a reused name fails atomically and a missing parent restores to workspace root', async (t) => {
  const provider = await workspace(t),
    original = await provider.write(pdf('original'), { name: 'Same.pdf' });
  await provider.trash(original.id);
  const replacement = await provider.write(pdf('new'), { name: 'Same.pdf' });
  await assert.rejects(provider.restore(original.id), { kind: 'conflict' });
  assert.equal(await (await provider.read(replacement.id)).text(), 'new');
  assert.equal((await provider.catalog({ view: 'trash' })).items[0].id, original.id);
  await provider.rename(replacement.id, 'Other.pdf');
  await provider.restore(original.id);
  assert.equal(await (await provider.read(original.id)).text(), 'original');
  const parent = await provider.createFolder('Gone'),
    child = await provider.write(pdf(), { parentId: parent.id, name: 'Child.pdf' });
  await provider.trash(child.id);
  await provider.trash(parent.id);
  const restored = await provider.restore(child.id);
  assert.equal(restored.parentId, 'root');
  await provider.restore(parent.id);
  assert.equal((await provider.list({ parentId: parent.id })).items.length, 0);
});

test('workspace transactions roll back metadata and blobs on failures and accept cancellation', async (t) => {
  const provider = await workspace(t),
    abort = new AbortController();
  abort.abort();
  await assert.rejects(provider.write(pdf(), { name: 'Cancelled.pdf', signal: abort.signal }), {
    kind: 'cancelled',
  });
  await assert.rejects(
    provider.transaction(
      'readwrite',
      (entries, blobs) => {
        entries.put({ id: 'failed', name: 'Failed.pdf', kind: 'file', parentId: 'root' });
        blobs.put(pdf('failed'), 'failed');
        throw new DOMException('quota', 'QuotaExceededError');
      },
      { blobs: true },
    ),
    { kind: 'quota' },
  );
  await assert.rejects(provider.metadata('failed'), { kind: 'not_found' });
  assert.equal((await provider.list()).items.length, 0);
});
