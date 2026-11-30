import { AssetStore } from '../../web/lib/storage.js';
import { newDocument, newPage } from '../../web/lib/model.js';

function assert(value, message) {
  if (!value) throw new Error(message);
}

async function digest(blob) {
  return [...new Uint8Array(await crypto.subtle.digest('SHA-256', await blob.arrayBuffer()))]
    .map((value) => value.toString(16).padStart(2, '0'))
    .join('');
}

function tail(index, length) {
  const bytes = new Uint8Array(length);
  bytes.fill(index + 1);
  return bytes;
}

async function inventory(store) {
  const values = await Promise.all(
    ['assets', 'assetFragments'].map((name) =>
      store.transaction(name, 'readonly', (entries) => entries.getAll()),
    ),
  );
  const assets = values[0],
    fragments = values[1];
  return {
    logicalAssets: assets.length,
    rawOriginals: assets.filter((value) => value instanceof Blob).length,
    fragments: fragments.length,
    blobPayloadBytes: [...assets, ...fragments]
      .filter((value) => value instanceof Blob)
      .reduce((sum, blob) => sum + blob.size, 0),
    revisionMetadataBytes: assets
      .filter((value) => !(value instanceof Blob))
      .reduce(
        (sum, record) => sum + new TextEncoder().encode(JSON.stringify(record)).byteLength,
        0,
      ),
  };
}

async function runMode(mode, sourceBytes, edits, tailBytes) {
  const name = `pdf-studio-asset-performance-${mode}`,
    store = await new AssetStore({ name, memoryLimit: 0 }).open();
  assert(!store.error, store.error?.message);
  try {
    await store.put(new Blob([sourceBytes], { type: 'application/octet-stream' }), 'original');
    let id = 'original',
      size = sourceBytes.length,
      complete = sourceBytes;
    const samples = [];
    for (let index = 0; index < edits; index++) {
      const bytes = tail(index, tailBytes),
        nextId = `revision-${index}`;
      let full;
      if (mode === 'snapshot') {
        // The old worker returned an already-materialized full checkpoint.
        // Prepare those bytes outside the storage timing interval.
        full = new Uint8Array(size + bytes.length);
        full.set(complete);
        full.set(bytes, size);
      }
      const started = performance.now();
      if (mode === 'snapshot')
        await store.put(new Blob([full], { type: 'application/octet-stream' }), nextId);
      else await store.putRevision(id, new Blob([bytes]), { id: nextId, baseSize: size });
      samples.push(performance.now() - started);
      if (full) complete = full;
      id = nextId;
      size += bytes.length;
    }
    const blob = await store.get(id),
      checksum = await digest(blob),
      boundary = new Uint8Array(
        await blob.slice(sourceBytes.length - 8, sourceBytes.length + 8).arrayBuffer(),
      ),
      original = await store.get('original');
    assert(blob.size === sourceBytes.length + edits * tailBytes, 'Revision size changed');
    assert(
      boundary.slice(8).every((value) => value === 1),
      'A slice crossing revision pieces changed',
    );
    assert(
      boundary
        .slice(0, 8)
        .every((value, index) => value === sourceBytes[sourceBytes.length - 8 + index]),
      'Original prefix bytes changed',
    );
    assert(original.size === sourceBytes.length, 'An old immutable source changed');
    const document = newDocument();
    document.title = 'Persistent byte revision';
    document.pages.push(newPage(id, 'Opaque byte fixture', 200, 300));
    await store.save(document);
    return {
      mode,
      name,
      id,
      projectId: document.id,
      size,
      checksum,
      samplesMs: samples,
      metrics: store.performance(),
      inventory: await inventory(store),
      rangeBoundaryPreserved: true,
      oldSourcePreserved: true,
    };
  } finally {
    store.db?.close();
  }
}

async function benchmark({ sourceBytes = 16 * 1024 * 1024, edits = 8, tailBytes = 4096 } = {}) {
  assert(
    Number.isSafeInteger(sourceBytes) && sourceBytes > 0 && sourceBytes <= 128 * 1024 * 1024,
    'Invalid source size',
  );
  assert(Number.isSafeInteger(edits) && edits >= 2 && edits <= 32, 'Invalid edit count');
  assert(
    Number.isSafeInteger(tailBytes) && tailBytes > 0 && tailBytes <= 1024 * 1024,
    'Invalid tail size',
  );
  const source = new Uint8Array(sourceBytes);
  let random = 0x3210abcd;
  for (let index = 0; index < source.length; index++) {
    random ^= random << 13;
    random ^= random >>> 17;
    random ^= random << 5;
    source[index] = random;
  }
  const snapshot = await runMode('snapshot', source, edits, tailBytes),
    revision = await runMode('revision', source, edits, tailBytes);
  assert(
    snapshot.checksum === revision.checksum,
    'Full and appended persistence produced different bytes',
  );
  assert(revision.inventory.rawOriginals === 1, 'An appended edit duplicated the original Blob');
  assert(revision.inventory.fragments === edits, 'Unexpected appended fragment count');
  assert(
    revision.inventory.blobPayloadBytes === sourceBytes + edits * tailBytes,
    'Stored payload includes rewritten source bytes',
  );
  assert(
    revision.metrics.persistedBlobBytes === revision.inventory.blobPayloadBytes,
    'Persisted-byte metrics disagree with actual stored Blob sizes',
  );
  return { sourceBytes, edits, tailBytes, snapshot, revision };
}

async function reopen(result) {
  const store = await new AssetStore({ name: result.revision.name, memoryLimit: 0 }).open(),
    portable = await new AssetStore({
      name: 'pdf-studio-asset-performance-portable',
      memoryLimit: 0,
    }).open();
  try {
    assert(!store.error && !portable.error, 'Browser storage did not reopen');
    const document = await store.restore();
    assert(document.id === result.revision.projectId, 'Project identity changed on reload');
    assert(document.pages[0].sourceId === result.revision.id, 'Project lost its revision');
    const blob = await store.get(result.revision.id);
    assert((await digest(blob)) === result.revision.checksum, 'Cold revision read changed bytes');
    const archived = await store.pack(document),
      restored = await portable.unpack(archived),
      imported = await portable.get(restored.pages[0].sourceId);
    assert(
      (await digest(imported)) === result.revision.checksum,
      'Portable project roundtrip changed bytes',
    );
    assert(
      store.memory.size === 0 && portable.memory.size === 0,
      'Zero-budget stores retained large originals',
    );
    return {
      coldReopenPreserved: true,
      portableArchivePreserved: true,
      archiveBytes: archived.size,
      sourceBytes: imported.size,
      retainedBlobCacheEntries: store.memory.size + portable.memory.size,
      passed: true,
    };
  } finally {
    store.db?.close();
    portable.db?.close();
  }
}

globalThis.assetRevisionFixture = { instance: crypto.randomUUID(), benchmark, reopen };
