import test from 'node:test';
import assert from 'node:assert/strict';
import { IDBFactory } from 'fake-indexeddb';
import { zipSync, unzipSync, strToU8, strFromU8 } from 'fflate';
import { AssetStore } from '../web/lib/storage.js';
import { newDocument, newPage } from '../web/lib/model.js';
import { ASSET_FRAGMENT_STORE } from '../web/lib/asset-revisions.js';

async function revisions(store) {
  await store.put(
    new Blob(['%PDF /Prev /ByteRange signed-original'], { type: 'application/pdf' }),
    'imported',
  );
  const size = (await store.get('imported')).size;
  await store.putRevision('imported', new Blob([]), { id: 'import-alias', baseSize: size });
  await store.putRevision('imported', new Blob(['tail']), { id: 'working', baseSize: size });
  await store.putRevision('working', new Blob([]), { id: 'working-alias', baseSize: size + 4 });
  await store.putRevision('working', new Blob(['replacement']), {
    id: 'replacement',
    baseSize: size + 4,
    prefixLength: 0,
  });
  await store.putRevision('working', new Blob([]), {
    id: 'prefix',
    baseSize: size + 4,
    prefixLength: size + 2,
  });
}
async function check(store) {
  for (const [id, appended] of [
    ['imported', false],
    ['import-alias', false],
    ['working', true],
    ['working-alias', true],
    ['replacement', false],
    ['prefix', true],
  ])
    assert.deepEqual(await store.revisionInfo(id), { appended }, id);
}

test('append provenance survives durable eviction and reopen while raw signed imports stay original', async (t) => {
  const factory = new IDBFactory(),
    store = await new AssetStore({ indexedDBImpl: factory, memoryLimit: 0 }).open();
  t.after(() => store.db.close());
  await revisions(store);
  assert.equal(store.memory.size, 0);
  await check(store);
  const reopened = await new AssetStore({ indexedDBImpl: factory, memoryLimit: 0 }).open();
  t.after(() => reopened.db.close());
  await check(reopened);
  assert.equal(
    await (await reopened.get('imported')).text(),
    '%PDF /Prev /ByteRange signed-original',
  );
});

test('volatile revisions retain append provenance without annotating or modifying original Blobs', async () => {
  const store = new AssetStore({ indexedDBImpl: null, memoryLimit: 0 });
  await revisions(store);
  await check(store);
  assert.ok(store.unsaved.has('working'));
  assert.deepEqual(Object.keys(await store.get('working')), []);
  const info = await store.revisionInfo('working');
  assert.equal(Object.isFrozen(info), true);
});

test('legacy piece records infer only proven app appends and invalid provenance metadata is rejected', async (t) => {
  const store = await new AssetStore({ indexedDBImpl: new IDBFactory(), memoryLimit: 0 }).open();
  t.after(() => store.db.close());
  await revisions(store);
  for (const id of ['working', 'import-alias']) {
    const record = await store.transaction('assets', 'readonly', (entries) => entries.get(id));
    delete record.appended;
    await store.transaction('assets', 'readwrite', (entries) => entries.put(record, id));
  }
  assert.deepEqual(await store.revisionInfo('working'), { appended: true });
  assert.deepEqual(await store.revisionInfo('import-alias'), { appended: false });
  const corrupt = await store.transaction('assets', 'readonly', (entries) =>
    entries.get('working'),
  );
  corrupt.appended = 'true';
  await store.transaction('assets', 'readwrite', (entries) => entries.add(corrupt, 'corrupt'));
  await assert.rejects(store.revisionInfo('corrupt'), /invalid revision metadata/);
});

function project(ids) {
  const document = newDocument();
  document.pages = ids.map((sourceId) =>
    newPage(sourceId, 'PDF page', 100, 100, {
      pdfSourceId: sourceId,
      pdfPage: 0,
      pdfAnnotationBaseline: '[]',
    }),
  );
  return document;
}

test('raw puts of an existing working Blob never inherit another asset identity provenance', async (t) => {
  for (const mode of ['volatile', 'cached', 'evicted']) {
    const factory = mode === 'volatile' ? null : new IDBFactory(),
      store = new AssetStore({
        indexedDBImpl: factory,
        memoryLimit: mode === 'evicted' ? 0 : 10000,
      });
    if (factory) {
      await store.open();
      t.after(() => store.db.close());
    }
    await revisions(store);
    const sameBlob = await store.get('working');
    await store.put(sameBlob, 'raw-copy');
    assert.deepEqual(await store.revisionInfo('raw-copy'), { appended: false }, mode);
    assert.deepEqual(await store.revisionInfo('working'), { appended: true }, mode);
    await store.putRevision('raw-copy', new Blob([]), { id: 'raw-alias', baseSize: sameBlob.size });
    assert.deepEqual(await store.revisionInfo('raw-alias'), { appended: false }, mode);
    if (factory) {
      const reopened = await new AssetStore({ indexedDBImpl: factory, memoryLimit: 0 }).open();
      t.after(() => reopened.db.close());
      assert.deepEqual(await reopened.revisionInfo('raw-copy'), { appended: false });
      assert.deepEqual(await reopened.revisionInfo('working'), { appended: true });
    }
  }
});

test('portable revisions retain exact bytes and bounded provenance after durable reopen', async (t) => {
  const source = new AssetStore({ indexedDBImpl: null });
  await revisions(source);
  const ids = ['imported', 'working', 'working-alias', 'replacement'],
    document = project(ids),
    portable = await source.pack(document),
    files = unzipSync(new Uint8Array(await portable.arrayBuffer()));
  assert.deepEqual(JSON.parse(strFromU8(files['asset-revisions.json'])), {
    version: 1,
    appended: ['working', 'working-alias'],
  });
  const factory = new IDBFactory(),
    target = await new AssetStore({ indexedDBImpl: factory, memoryLimit: 0 }).open();
  t.after(() => target.db.close());
  const restored = await target.unpack(portable);
  await target.save(restored);
  const reopened = await new AssetStore({ indexedDBImpl: factory, memoryLimit: 0 }).open();
  t.after(() => reopened.db.close());
  assert.equal((await reopened.openProject(restored.id)).pages.length, 4);
  for (const [index, id] of ids.entries()) {
    const fresh = restored.pages[index].pdfSourceId;
    assert.notEqual(fresh, id);
    assert.deepEqual(await reopened.revisionInfo(fresh), await source.revisionInfo(id));
    assert.deepEqual(
      new Uint8Array(await (await reopened.get(fresh)).arrayBuffer()),
      files[`assets/${id}`],
    );
    const record = await reopened.transaction('assets', 'readonly', (entries) =>
      entries.get(fresh),
    );
    if ((await reopened.revisionInfo(fresh)).appended) {
      assert.equal(record.parts.length, 1);
      assert.equal(record.parts[0].store, ASSET_FRAGMENT_STORE);
    } else assert.ok(record instanceof Blob);
  }
  const rawId = restored.pages[0].pdfSourceId;
  assert.equal(await (await reopened.get(rawId)).text(), '%PDF /Prev /ByteRange signed-original');
  assert.equal(target.memory.size, 0);
});

test('portable revision sidecars are strict hints and reject every malformed claim before writing assets', async () => {
  const document = project(['source']),
    store = new AssetStore({ indexedDBImpl: null }),
    base = {
      'document.json': strToU8(JSON.stringify(document)),
      'assets/source': strToU8('original'),
    };
  for (const value of [
    null,
    [],
    {},
    { version: 2, appended: [] },
    { version: 1, appended: true },
    { version: 1, appended: [1] },
    { version: 1, appended: ['missing'] },
    { version: 1, appended: ['source', 'source'] },
    { version: 1, appended: ['source'], permission: 'rewrite-signatures' },
  ]) {
    const archive = new Blob([
      zipSync({ ...base, 'asset-revisions.json': strToU8(JSON.stringify(value)) }),
    ]);
    await assert.rejects(store.unpack(archive), /Invalid asset revision metadata/);
    assert.equal(store.memory.size, 0);
    assert.equal(store.performance().logicalBytesWritten, 0);
  }
  await assert.rejects(
    store.unpack(new Blob([zipSync({ ...base, 'asset-revisions.json': strToU8('{') })])),
    /Invalid asset revision metadata/,
  );
  const legacy = await store.unpack(new Blob([zipSync(base)]));
  assert.deepEqual(await store.revisionInfo(legacy.pages[0].pdfSourceId), { appended: false });
});

test('a forged appended hint never changes source bytes and remains separate from native rewrite authorization', async () => {
  const bytes = strToU8('%PDF /ByteRange /Prev protected source bytes'),
    document = project(['source']),
    archive = new Blob([
      zipSync({
        'document.json': strToU8(JSON.stringify(document)),
        'asset-revisions.json': strToU8(JSON.stringify({ version: 1, appended: ['source'] })),
        'assets/source': bytes,
      }),
    ]),
    store = new AssetStore({ indexedDBImpl: null });
  const imported = await store.unpack(archive),
    id = imported.pages[0].pdfSourceId;
  assert.deepEqual(await store.revisionInfo(id), { appended: true });
  assert.deepEqual(new Uint8Array(await (await store.get(id)).arrayBuffer()), bytes);
  // This flag requests the native compaction operation, whose signed/encrypted
  // source inspection independently chooses an unchanged original passthrough.
  assert.deepEqual(Object.keys(await store.revisionInfo(id)), ['appended']);
});

test('quota failure while restoring a revision keeps provenance without publishing an incomplete descriptor', async (t) => {
  const source = new AssetStore({ indexedDBImpl: null });
  await revisions(source);
  const portable = await source.pack(project(['working'])),
    factory = new IDBFactory(),
    target = await new AssetStore({ indexedDBImpl: factory, memoryLimit: 0 }).open();
  t.after(() => target.db.close());
  const transaction = target.db.transaction.bind(target.db);
  target.db.transaction = (names, mode, ...options) => {
    const tx = transaction(names, mode, ...options);
    if (mode === 'readwrite' && names.includes(ASSET_FRAGMENT_STORE)) {
      const objectStore = tx.objectStore.bind(tx);
      tx.objectStore = (name) => {
        const store = objectStore(name);
        if (name === ASSET_FRAGMENT_STORE)
          store.add = () => {
            throw new DOMException('full', 'QuotaExceededError');
          };
        return store;
      };
    }
    return tx;
  };
  const restored = await target.unpack(portable),
    id = restored.pages[0].pdfSourceId;
  target.db.transaction = transaction;
  assert.equal(target.unsaved.has(id), true);
  assert.deepEqual(await target.revisionInfo(id), { appended: true });
  assert.equal(await (await target.get(id)).text(), await (await source.get('working')).text());
  assert.equal(await target.transaction('assets', 'readonly', (entries) => entries.count()), 0);
  assert.equal(
    await target.transaction(ASSET_FRAGMENT_STORE, 'readonly', (entries) => entries.count()),
    0,
  );
  const size = (await target.get(id)).size;
  await target.putRevision(id, new Blob([]), { id: 'volatile-alias', baseSize: size });
  assert.deepEqual(await target.revisionInfo('volatile-alias'), { appended: true });
});
