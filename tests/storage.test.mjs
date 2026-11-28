import test from 'node:test';
import assert from 'node:assert/strict';
import { IDBFactory } from 'fake-indexeddb';
import { zipSync, strToU8 } from 'fflate';
import { AssetStore, safeFilename } from '../web/lib/storage.js';
import { newDocument, newPage } from '../web/lib/model.js';

function documentFor(id) {
  const document = newDocument();
  document.pages = [newPage(id, 'Photo', 20, 30)];
  return document;
}

test('immutable originals cannot be replaced through the cache or persisted database', async (t) => {
  globalThis.indexedDB = new IDBFactory();
  const first = await new AssetStore().open(),
    second = await new AssetStore().open();
  t.after(() => {
    first.db.close();
    second.db.close();
  });
  await first.put(new Blob(['first'], { type: 'image/png' }), 'source');
  await assert.rejects(first.put(new Blob(['replacement']), 'source'), /cannot be overwritten/);
  await assert.rejects(second.put(new Blob(['replacement']), 'source'), /cannot be overwritten/);
  assert.equal(await (await second.get('source')).text(), 'first');
});

test('durable blob cache is bounded while quota-failed originals remain available', async (t) => {
  globalThis.indexedDB = new IDBFactory();
  const durable = await new AssetStore({ memoryLimit: 4 }).open();
  t.after(() => durable.db.close());
  await durable.put(new Blob(['abc']), 'one');
  await durable.put(new Blob(['def']), 'two');
  assert.equal(durable.memoryBytes, 3);
  assert.equal(durable.memory.has('one'), false);
  assert.equal(await (await durable.get('one')).text(), 'abc');
  assert.ok(durable.memoryBytes <= 4);
  const volatile = new AssetStore({ memoryLimit: 1 });
  volatile.db = {};
  volatile.transaction = async () => {
    throw new DOMException('full', 'QuotaExceededError');
  };
  await volatile.put(new Blob(['only original']), 'unsaved');
  assert.equal(await (await volatile.get('unsaved')).text(), 'only original');
  assert.ok(volatile.memoryBytes > volatile.memoryLimit);
  await assert.rejects(volatile.save(documentFor('unsaved')), /only in memory/);
});

test('project roundtrip preserves bytes, MIME types, shared references and fresh identities', async () => {
  const first = new AssetStore(),
    id = await first.put(new Blob(['original PNG bytes'], { type: 'image/png' }));
  const document = documentFor(id);
  document.pages.push({ ...structuredClone(document.pages[0]), id: crypto.randomUUID() });
  const packed = await first.pack(document),
    second = new AssetStore(),
    restored = await second.unpack(packed);
  assert.notEqual(restored.id, document.id);
  assert.notEqual(restored.pages[0].sourceId, id);
  assert.equal(restored.pages[0].sourceId, restored.pages[1].sourceId);
  assert.equal(second.memory.size, 1);
  const blob = await second.get(restored.pages[0].sourceId);
  assert.equal(blob.type, 'image/png');
  assert.equal(await blob.text(), 'original PNG bytes');
  assert.equal(document.pages[0].sourceId, id);
});

test('recovery validates persisted assets without loading every original into memory', async (t) => {
  globalThis.indexedDB = new IDBFactory();
  const store = await new AssetStore({ memoryLimit: 0 }).open();
  t.after(() => store.db.close());
  await store.put(new Blob(['image']), 'source');
  await store.save(documentFor('source'));
  const restored = await store.restore();
  assert.equal(restored.pages[0].sourceId, 'source');
  assert.equal(store.memory.size, 0);
  await store.transaction('assets', 'readwrite', (assets) => assets.delete('source'));
  await assert.rejects(store.restore(), /missing an original/);
});

test('invalid project manifests and missing assets fail before storing any originals', async () => {
  const store = new AssetStore(),
    document = documentFor('missing');
  const missing = new Blob([zipSync({ 'document.json': strToU8(JSON.stringify(document)) })]);
  await assert.rejects(store.unpack(missing), /missing an original/);
  assert.equal(store.memory.size, 0);
  document.pages[0].annotations = [
    {
      kind: 'redact',
      points: [
        [0, 0],
        [3, 1],
      ],
    },
  ];
  const malformed = new Blob([
    zipSync({
      'document.json': strToU8(JSON.stringify(document)),
      'assets/missing': strToU8('original'),
    }),
  ]);
  await assert.rejects(store.unpack(malformed), /coordinates/);
  assert.equal(store.memory.size, 0);
});

test('oversized declared ZIP entries are rejected before decompression', async () => {
  const data = zipSync({ 'document.json': strToU8('{}') });
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  for (let offset = 0; offset + 46 < data.length; offset++)
    if (view.getUint32(offset, true) === 0x02014b50) {
      view.setUint32(offset + 24, 513 * 1024 * 1024, true);
      break;
    }
  await assert.rejects(new AssetStore().unpack(new Blob([data])), /size or file-count|metadata/);
});

test('portable filenames preserve Unicode while removing control and path characters', () => {
  assert.equal(safeFilename('Łódź/scan:1?.pdf'), 'Łódź-scan-1-.pdf');
  assert.equal(safeFilename('...'), 'document');
});
