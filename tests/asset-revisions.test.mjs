import test from 'node:test';
import assert from 'node:assert/strict';
import { IDBFactory } from 'fake-indexeddb';
import { AssetStore } from '../web/lib/storage.js';
import { newDocument, newPage } from '../web/lib/model.js';
import { ASSET_FRAGMENT_STORE, MAX_REVISION_PARTS } from '../web/lib/asset-revisions.js';
import { packProjectArchive } from '../web/lib/project-archive.js';
import { unzipSync, strFromU8 } from 'fflate';

async function fixture(t, options = {}) {
  const factory = options.indexedDBImpl || new IDBFactory(),
    store = await new AssetStore({ indexedDBImpl: factory, memoryLimit: 0, ...options }).open();
  assert.equal(store.error, null);
  t.after(() => store.db?.close());
  return { factory, store };
}

function project(source, title = 'Revision project') {
  const document = newDocument();
  document.title = title;
  document.pages.push(newPage(source, 'Page', 200, 300));
  return document;
}

async function values(store, name) {
  return store.transaction(name, 'readonly', (entries) => entries.getAll());
}

class RangedBlob extends Blob {
  reads = [];
  arrayBuffer() {
    throw new Error('Whole-source materialization is forbidden');
  }
  slice(start, end, type) {
    this.reads.push([start, end]);
    return super.slice(start, end, type);
  }
}

function assertReadOnce(blob) {
  let offset = 0;
  for (const [start, end] of [...blob.reads].sort(([a], [b]) => a - b)) {
    assert.equal(start, offset, 'Source ranges must not overlap or leave unread bytes');
    assert.ok(end > start && end - start <= 256 * 1024, 'Each read must remain bounded');
    offset = end;
  }
  assert.equal(offset, blob.size);
}

test('append, prefix replacement and aliases keep flat immutable pieces after reopening', async (t) => {
  const { factory, store } = await fixture(t);
  await store.put(new Blob(['ABCDEFGHIJ'], { type: 'application/pdf' }), 'original');
  await store.putRevision('original', new Blob(['KLMN']), { id: 'first', baseSize: 10 });
  await store.putRevision('first', new Blob(['xy']), {
    id: 'truncated',
    baseSize: 14,
    prefixLength: 8,
  });
  await store.putRevision('first', new Blob([]), { id: 'alias', baseSize: 14 });
  const { store: reopened } = await fixture(t, { indexedDBImpl: factory });
  assert.equal(await (await reopened.get('original')).text(), 'ABCDEFGHIJ');
  assert.equal(await (await reopened.get('first')).text(), 'ABCDEFGHIJKLMN');
  assert.equal(await (await reopened.get('truncated')).text(), 'ABCDEFGHxy');
  assert.equal(await (await reopened.get('alias')).text(), 'ABCDEFGHIJKLMN');
  assert.equal((await reopened.get('first')).type, 'application/pdf');
  assert.equal(await (await reopened.get('first')).slice(8, 12).text(), 'IJKL');
  const records = await values(reopened, 'assets'),
    revisions = records.filter((record) => !(record instanceof Blob)),
    fragments = await values(reopened, ASSET_FRAGMENT_STORE);
  assert.equal(records.length, 4);
  assert.equal(fragments.length, 2, 'aliases persist metadata without another data fragment');
  assert.ok(revisions.every((record) => record.parts.every((part) => part.id !== 'first')));
  assert.equal(
    fragments.reduce((size, blob) => size + blob.size, 0),
    6,
  );
  assert.equal(store.performance().persistedBlobBytes, 16);
  assert.equal(store.performance().reusedBytes, 32);
  assert.equal(store.memory.size, 0);
});

test('stale sizes, invalid pieces and duplicate identities fail without publishing data', async (t) => {
  const { factory, store } = await fixture(t);
  await store.put(new Blob(['original']), 'source');
  await assert.rejects(
    store.putRevision('source', new Blob(['x']), { id: 'stale', baseSize: 7 }),
    /changed before/,
  );
  for (const options of [
    { id: 'negative', baseSize: 8, prefixLength: -1 },
    { id: 'fractional', baseSize: 8, prefixLength: 1.5 },
    { id: 'too-long', baseSize: 8, prefixLength: 9 },
    { id: 'infinite', baseSize: Infinity },
    { id: 123, baseSize: 8 },
  ])
    await assert.rejects(store.putRevision('source', new Blob(['x']), options), /valid identities/);
  await assert.rejects(
    store.putRevision('source', new Blob(['x']), { baseSize: 8, id: 'source' }),
    /overwritten/,
  );
  await store.putRevision('source', new Blob(['x']), { baseSize: 8, id: 'revised' });
  const { store: other } = await fixture(t, { indexedDBImpl: factory });
  await assert.rejects(
    other.putRevision('source', new Blob(['replacement']), { baseSize: 8, id: 'revised' }),
    /overwritten/,
  );
  await assert.rejects(other.put(new Blob(['replacement']), 'revised'), /overwritten/);
  assert.equal((await values(store, 'assets')).length, 2);
  assert.equal((await values(store, ASSET_FRAGMENT_STORE)).length, 1);
  assert.equal(await (await other.get('revised')).text(), 'originalx');
});

test('two connections racing to publish one revision commit exactly one immutable value', async (t) => {
  const { factory, store: first } = await fixture(t);
  await first.put(new Blob(['base']), 'source');
  const { store: second } = await fixture(t, { indexedDBImpl: factory });
  const results = await Promise.allSettled([
    first.putRevision('source', new Blob(['-one']), { id: 'raced', baseSize: 4 }),
    second.putRevision('source', new Blob(['-two']), { id: 'raced', baseSize: 4 }),
  ]);
  assert.equal(results.filter((result) => result.status === 'fulfilled').length, 1);
  assert.match(
    results.find((result) => result.status === 'rejected').reason.message,
    /overwritten/,
  );
  assert.ok(['base-one', 'base-two'].includes(await (await first.get('raced')).text()));
  assert.equal((await values(first, ASSET_FRAGMENT_STORE)).length, 1);
});

test('an aborted fragment write rolls back its descriptor and pins volatile descendants', async (t) => {
  const { factory, store } = await fixture(t);
  await store.put(new Blob(['base']), 'source');
  const transaction = store.db.transaction.bind(store.db);
  store.db.transaction = (names, mode, ...args) => {
    const tx = transaction(names, mode, ...args);
    if (mode === 'readwrite' && names.includes(ASSET_FRAGMENT_STORE)) {
      const objectStore = tx.objectStore.bind(tx);
      tx.objectStore = (name) => {
        const target = objectStore(name);
        if (name === ASSET_FRAGMENT_STORE) {
          const add = target.add.bind(target);
          target.add = (...values) => {
            const request = add(...values);
            request.addEventListener('success', () => tx.abort());
            return request;
          };
        }
        return target;
      };
    }
    return tx;
  };
  await store.putRevision('source', new Blob(['-unsaved']), { id: 'volatile', baseSize: 4 });
  store.db.transaction = transaction;
  await store.putRevision('volatile', new Blob(['-child']), { id: 'child', baseSize: 12 });
  assert.equal(await (await store.get('volatile')).text(), 'base-unsaved');
  assert.equal(await (await store.get('child')).text(), 'base-unsaved-child');
  assert.ok(store.unsaved.has('volatile') && store.unsaved.has('child'));
  await assert.rejects(store.save(project('child')), /only in memory/);
  assert.equal((await values(store, 'assets')).length, 1);
  assert.equal((await values(store, ASSET_FRAGMENT_STORE)).length, 0);
  assert.equal(store.performance().persistedBlobBytes, 4);
  const { store: reader } = await fixture(t, { indexedDBImpl: factory });
  await assert.rejects(reader.get('volatile'), /missing/);
  const portable = await store.pack(project('child')),
    restored = await reader.unpack(portable);
  assert.equal(await (await reader.get(restored.pages[0].sourceId)).text(), 'base-unsaved-child');
});

test('project copies, trash and deletion preserve shared revision dependencies and old history', async (t) => {
  const { store } = await fixture(t);
  await store.put(new Blob(['base']), 'source');
  await store.putRevision('source', new Blob(['-first']), { id: 'first', baseSize: 4 });
  await store.putRevision('first', new Blob(['-second']), { id: 'second', baseSize: 10 });
  const document = project('second');
  await store.save(document);
  const copied = await store.duplicateProject(document.id, 'Independent copy');
  await store.trashProject(document.id);
  await store.deleteProject(document.id);
  assert.equal((await store.openProject(copied.id)).pages[0].sourceId, 'second');
  assert.equal(await (await store.get('second')).text(), 'base-first-second');
  assert.equal(await (await store.get('first')).text(), 'base-first');
  assert.equal(await (await store.get('source')).text(), 'base');
  const revision = await store.transaction('assets', 'readonly', (assets) => assets.get('second')),
    dependency = revision.parts.find((part) => part.store === ASSET_FRAGMENT_STORE);
  await store.transaction(ASSET_FRAGMENT_STORE, 'readwrite', (parts) =>
    parts.delete(dependency.id),
  );
  await assert.rejects(store.openProject(copied.id), /missing an original.*revision piece/);
  await assert.rejects(store.get('second'), /missing/);
  assert.equal(store.memory.size, 0);
});

test('corrupt, recursive or truncated persisted piece tables fail without recursive reads', async (t) => {
  const { store } = await fixture(t);
  await store.put(new Blob(['base']), 'source');
  await store.putRevision('source', new Blob(['tail']), { id: 'valid', baseSize: 4 });
  const original = await store.transaction('assets', 'readonly', (assets) => assets.get('valid'));
  for (const [id, change, pattern] of [
    ['bad-size', (record) => record.size++, /inconsistent revision size/],
    [
      'bad-id',
      (record) => {
        record.parts[0].id = 123;
      },
      /invalid revision pieces/,
    ],
    [
      'recursive',
      (record) => {
        record.parts[0].id = 'valid';
      },
      /missing/,
    ],
    [
      'truncated',
      (record) => {
        record.parts[0].end++;
        record.size++;
      },
      /truncated piece/,
    ],
  ]) {
    const record = structuredClone(original);
    change(record);
    await store.transaction('assets', 'readwrite', (assets) => assets.add(record, id));
    await assert.rejects(store.get(id), pattern);
  }
});

test('revision compaction bounds metadata and rewrites small tails while retaining a large original', async (t) => {
  const { factory, store } = await fixture(t),
    base = new Blob([new Uint8Array(2 * 1024 * 1024).fill(65)], { type: 'application/pdf' });
  await store.put(base, 'source');
  let id = 'source',
    size = base.size,
    expected = '';
  for (let index = 0; index < 300; index++) {
    const text = `${String(index).padStart(4, '0')}:${'x'.repeat(195)}`,
      next = `revision-${index}`;
    await store.putRevision(id, new Blob([text]), { id: next, baseSize: size });
    id = next;
    size += text.length;
    expected += text;
  }
  const metrics = store.performance();
  assert.ok(metrics.compactions > 0);
  assert.ok(metrics.maxRevisionParts <= MAX_REVISION_PARTS);
  assert.ok(metrics.persistedBlobBytes < base.size + expected.length * 4);
  assert.ok(metrics.logicalBytesWritten > metrics.persistedBlobBytes * 200);
  const assets = await values(store, 'assets'),
    fragments = await values(store, ASSET_FRAGMENT_STORE);
  assert.equal(assets.filter((asset) => asset instanceof Blob).length, 1);
  assert.equal(assets[0].size > 0, true);
  assert.equal(
    metrics.persistedBlobBytes,
    base.size + fragments.reduce((bytes, blob) => bytes + blob.size, 0),
  );
  const { store: reopened } = await fixture(t, { indexedDBImpl: factory }),
    output = await reopened.get(id);
  assert.equal(output.size, size);
  assert.equal(await output.slice(base.size).text(), expected);
  assert.deepEqual(
    new Uint8Array(await output.slice(0, 100).arrayBuffer()),
    new Uint8Array(100).fill(65),
  );
  assert.equal(
    await (await reopened.get('revision-0')).slice(base.size).text(),
    expected.slice(0, 200),
  );
});

test('version two libraries migrate without rewriting original blobs or project metadata', async (t) => {
  const factory = new IDBFactory(),
    document = project('source');
  const database = await new Promise((resolve, reject) => {
    const request = factory.open('pdf-studio-v1', 2);
    request.onerror = () => reject(request.error);
    request.onupgradeneeded = () => {
      const db = request.result,
        assets = db.createObjectStore('assets'),
        documents = db.createObjectStore('documents'),
        catalog = db.createObjectStore('projectMetadata', { keyPath: 'id' });
      for (const name of ['recent', 'title', 'favorite', 'trash'])
        catalog.createIndex(name, `_${name}`);
      assets.add(new Blob(['version-two-original'], { type: 'application/pdf' }), 'source');
      documents.put(document, `project:${document.id}`);
      documents.put({ projectId: document.id }, 'current');
      catalog.put({
        id: document.id,
        title: document.title,
        pageCount: 1,
        createdAt: '2026-01-01T00:00:00.000Z',
        modifiedAt: '2026-01-01T00:00:00.000Z',
        openedAt: '2026-01-01T00:00:00.000Z',
        favorite: false,
        trashedAt: null,
        revision: 'retained-revision',
        _recent: ['2026-01-01T00:00:00.000Z', document.id],
        _title: [document.title.toLowerCase(), document.id],
      });
    };
    request.onsuccess = () => resolve(request.result);
  });
  database.close();
  const { store } = await fixture(t, { indexedDBImpl: factory });
  assert.equal(store.db.version, 3);
  assert.ok(store.db.objectStoreNames.contains(ASSET_FRAGMENT_STORE));
  assert.equal((await store.restore()).id, document.id);
  assert.equal((await store.listProjects())[0].revision, 'retained-revision');
  assert.equal(await (await store.get('source')).text(), 'version-two-original');
  assert.equal(store.performance().persistedBlobBytes, 0);
  assert.equal((await values(store, ASSET_FRAGMENT_STORE)).length, 0);
});

test('project archives use bounded slices and preserve PDF and compressed metadata entries', async () => {
  const store = new AssetStore(),
    source = new RangedBlob([new Uint8Array(900000).fill(71)], { type: 'application/pdf' });
  await store.put(source, 'source');
  const document = project('source'),
    packed = await store.pack(document),
    files = unzipSync(new Uint8Array(await packed.arrayBuffer()));
  assertReadOnce(source);
  assert.equal(files['assets/source'].length, source.size);
  assert.ok(files['assets/source'].every((value) => value === 71));
  assert.equal(JSON.parse(strFromU8(files['document.json'])).id, document.id);
  assert.equal(JSON.parse(strFromU8(files['asset-types.json'])).source, 'application/pdf');
  const restoredStore = new AssetStore(),
    restored = await restoredStore.unpack(packed);
  assert.equal((await restoredStore.get(restored.pages[0].sourceId)).size, source.size);
});

test('adaptive PDF probes compress plain vector payloads and reuse every sampled byte', async (t) => {
  const content = 'q 0.25 0.5 0.75 rg 10 20 300 400 re f Q\n'.repeat(32768),
    expected = new TextEncoder().encode(
      `%PDF-1.7\n4 0 obj\n<< /Length ${content.length} >>\nstream\n${content}endstream\nendobj\n%%EOF`,
    ),
    source = new RangedBlob([expected], { type: 'application/pdf' }),
    progress = [],
    packed = await packProjectArchive([{ name: 'vectors.pdf', blob: source }], {
      onProgress: (consumed, total) => progress.push([consumed, total]),
    }),
    bytes = new Uint8Array(await packed.arrayBuffer());
  assert.equal(new DataView(bytes.buffer).getUint16(8, true), 8, 'PDF must use DEFLATE');
  assert.ok(
    packed.size / source.size < 0.1,
    'Uncompressed PDF streams should shrink substantially',
  );
  assert.equal(
    source.reads.slice(0, 4).reduce((sum, [start, end]) => sum + end - start, 0),
    65536,
  );
  assert.ok(source.reads.slice(0, 4).every(([start, end]) => end - start === 16384));
  assert.equal(source.reads[0][0], 0);
  assert.equal(source.reads[3][1], source.size);
  assertReadOnce(source);
  assert.deepEqual(progress.at(-1), [source.size, source.size]);
  assert.ok(
    progress.every(
      ([consumed, total], index) =>
        total === source.size && (!index || consumed > progress[index - 1][0]),
    ),
  );
  assert.deepEqual(unzipSync(bytes)['vectors.pdf'], expected);
  t.diagnostic(
    JSON.stringify({
      sourceBytes: source.size,
      archiveBytes: packed.size,
      archiveRatio: packed.size / source.size,
      probeBytes: 65536,
      totalReadBytes: source.reads.reduce((sum, [start, end]) => sum + end - start, 0),
    }),
  );
});

test('adaptive PDF probes pass opaque payloads through with bounded sampling and archive overhead', async (t) => {
  const expected = new Uint8Array(1024 * 1024 + 11);
  let state = 0x9e3779b9;
  for (let index = 0; index < expected.length; index++) {
    state ^= state << 13;
    state ^= state >>> 17;
    state ^= state << 5;
    expected[index] = state & 255;
  }
  expected.set(new TextEncoder().encode('%PDF-1.7\n'));
  const source = new RangedBlob([expected], { type: 'application/pdf' }),
    packed = await packProjectArchive([{ name: 'scanned.pdf', blob: source }]),
    bytes = new Uint8Array(await packed.arrayBuffer());
  assert.equal(
    new DataView(bytes.buffer).getUint16(8, true),
    0,
    'Opaque PDF must use pass-through',
  );
  assert.ok(packed.size >= source.size && packed.size / source.size < 1.001);
  assert.equal(
    source.reads.slice(0, 4).reduce((sum, [start, end]) => sum + end - start, 0),
    65536,
  );
  assert.ok(source.reads.slice(0, 4).every(([start, end]) => end - start === 16384));
  assertReadOnce(source);
  assert.deepEqual(unzipSync(bytes)['scanned.pdf'], expected);
  t.diagnostic(
    JSON.stringify({
      sourceBytes: source.size,
      archiveBytes: packed.size,
      archiveRatio: packed.size / source.size,
      probeBytes: 65536,
      totalReadBytes: source.reads.reduce((sum, [start, end]) => sum + end - start, 0),
    }),
  );
});

test('small PDFs reuse bounded probes and known compressed formats skip probes entirely', async () => {
  for (const size of [0, 1, 16384, 16385, 65535, 65537]) {
    const expected = new Uint8Array(size).fill(97),
      source = new RangedBlob([expected], { type: 'application/pdf' }),
      packed = await packProjectArchive([{ name: 'small.pdf', blob: source }]);
    assertReadOnce(source);
    assert.deepEqual(unzipSync(new Uint8Array(await packed.arrayBuffer()))['small.pdf'], expected);
  }
  for (const type of ['image/png', 'image/jpeg', 'image/webp', 'application/zip']) {
    const source = new RangedBlob([new Uint8Array(512 * 1024)], { type }),
      packed = await packProjectArchive([{ name: 'compressed', blob: source }]),
      bytes = new Uint8Array(await packed.arrayBuffer());
    assert.equal(new DataView(bytes.buffer).getUint16(8, true), 0);
    assert.equal(source.reads.length, 2);
    assertReadOnce(source);
  }
});

test('PDF sampling and final progress callbacks honor export cancellation', async () => {
  const controller = new AbortController();
  class CancelledProbe extends RangedBlob {
    slice(...args) {
      const result = super.slice(...args);
      controller.abort();
      return result;
    }
  }
  const source = new CancelledProbe([new Uint8Array(1024 * 1024)], { type: 'application/pdf' });
  await assert.rejects(
    packProjectArchive([{ name: 'source.pdf', blob: source }], { signal: controller.signal }),
    { name: 'AbortError' },
  );
  assert.equal(source.reads.length, 1);
  const lastProgress = new AbortController();
  await assert.rejects(
    packProjectArchive(
      [{ name: 'tiny.pdf', blob: new Blob(['tiny'], { type: 'application/pdf' }) }],
      {
        signal: lastProgress.signal,
        onProgress: () => lastProgress.abort(),
      },
    ),
    { name: 'AbortError' },
  );
});

test('streamed project export supports cancellation and enforces the final output budget', async () => {
  const controller = new AbortController(),
    files = [
      { name: 'source.pdf', blob: new Blob([new Uint8Array(800000)], { type: 'application/pdf' }) },
    ];
  await assert.rejects(
    packProjectArchive(files, {
      signal: controller.signal,
      onProgress: () => controller.abort(),
    }),
    { name: 'AbortError' },
  );
  await assert.rejects(packProjectArchive(files, { limit: 100 }), /save limit/);
});
