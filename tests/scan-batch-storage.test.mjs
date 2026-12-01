import test from 'node:test';
import assert from 'node:assert/strict';
import { IDBFactory } from 'fake-indexeddb';
import { AssetStore } from '../web/lib/storage.js';
import { newDocument, newPage } from '../web/lib/model.js';
import { deriveBatchDocuments, planScanBatch } from '../web/lib/scan-batch.js';
import { ScanBatchWorkspace } from '../web/lib/scan-batch-workspace.js';

async function fixture(t) {
  const factory = new IDBFactory();
  const store = await new AssetStore({ indexedDBImpl: factory, memoryLimit: 0 }).open();
  t.after(() => store.db?.close());
  assert.equal(store.error, null);
  await store.put(new Blob(['immutable-original'], { type: 'image/png' }), 'original');
  const source = newDocument();
  source.title = 'Scanned stack';
  source.pages = Array.from({ length: 5 }, (_value, n) =>
    newPage('original', `Page ${n + 1}`, 30, 40),
  );
  await store.save(source);
  const plan = planScanBatch(source, { split: 'fixed', pagesPerDocument: 2 });
  return { factory, store, source, plan, outputs: deriveBatchDocuments(source, plan) };
}

test('all batch projects commit atomically while source recovery and original asset storage stay unchanged', async (t) => {
  const { store, source, plan, outputs } = await fixture(t);
  const result = await store.createProjectBatch(outputs, { idempotencyKey: plan.id });
  assert.equal(result.created, true);
  assert.equal(result.outputs.length, 3);
  assert.equal((await store.restore()).id, source.id);
  assert.equal((await store.listProjects()).length, 4);
  assert.equal((await store.openProject(outputs[1].id)).pages[0].sourceId, 'original');
  assert.equal(await store.transaction('assets', 'readonly', (s) => s.count()), 1);
  assert.equal(await (await store.get('original')).text(), 'immutable-original');
  assert.equal(store.memory.size, 0);
});

test('durable receipts reconcile a repeated create after reload without duplicating outputs', async (t) => {
  const { factory, store, source, plan, outputs } = await fixture(t);
  await store.createProjectBatch(outputs, { idempotencyKey: plan.id });
  store.db.close();
  const restored = await new AssetStore({ indexedDBImpl: factory, memoryLimit: 0 }).open();
  t.after(() => restored.db?.close());
  const replay = outputs.map((output) => ({ ...output, modified: output.modified + 100 }));
  const result = await restored.createProjectBatch(replay, { idempotencyKey: plan.id });
  assert.equal(result.created, false);
  assert.deepEqual(
    result.outputs.map((output) => output.id),
    outputs.map((output) => output.id),
  );
  assert.equal((await restored.listProjects()).length, 4);
  assert.equal((await restored.restore()).id, source.id);
  await assert.rejects(
    restored.createProjectBatch(
      outputs.map((output, n) => (n === 0 ? { ...output, title: 'Changed content' } : output)),
      { idempotencyKey: plan.id },
    ),
    /different output content/,
  );
  assert.equal((await restored.listProjects()).length, 4);
});

test('an output conflict aborts the complete batch without overwriting existing projects', async (t) => {
  const { store, source, outputs } = await fixture(t);
  const conflicted = outputs.map((output, n) => (n === 1 ? { ...output, id: source.id } : output));
  await assert.rejects(
    store.createProjectBatch(conflicted, { idempotencyKey: 'conflict' }),
    /already exists/,
  );
  assert.equal((await store.listProjects()).length, 1);
  assert.equal((await store.restore()).title, source.title);
  assert.equal(
    await store.transaction('documents', 'readonly', (s) => s.get('batch-output:conflict')),
    undefined,
  );
});

test('missing originals abort every output and leave no successful receipt', async (t) => {
  const { store, outputs } = await fixture(t);
  outputs[2] = {
    ...outputs[2],
    pages: outputs[2].pages.map((page) => ({ ...page, sourceId: 'missing' })),
  };
  await assert.rejects(
    store.createProjectBatch(outputs, { idempotencyKey: 'missing-source' }),
    /missing/i,
  );
  assert.equal((await store.listProjects()).length, 1);
  assert.equal(
    await store.transaction('documents', 'readonly', (s) => s.get('batch-output:missing-source')),
    undefined,
  );
});

test('cancellation before and during the transaction leaves no partial output projects', async (t) => {
  const { store, outputs } = await fixture(t);
  const before = new AbortController();
  before.abort();
  await assert.rejects(
    store.createProjectBatch(outputs, { idempotencyKey: 'before', signal: before.signal }),
    { name: 'AbortError' },
  );
  const abort = new AbortController(),
    transaction = store.db.transaction.bind(store.db);
  store.db.transaction = (...args) => {
    const tx = transaction(...args);
    if (args[1] === 'readwrite' && args[0].includes('assets')) {
      const objectStore = tx.objectStore.bind(tx);
      tx.objectStore = (name) => {
        const value = objectStore(name);
        if (name === 'assets') {
          const get = value.get.bind(value);
          value.get = (...keys) => {
            const request = get(...keys);
            request.addEventListener('success', () => abort.abort(), { once: true });
            return request;
          };
        }
        return value;
      };
    }
    return tx;
  };
  await assert.rejects(
    store.createProjectBatch(outputs, { idempotencyKey: 'during', signal: abort.signal }),
    { name: 'AbortError' },
  );
  store.db.transaction = transaction;
  assert.equal((await store.listProjects()).length, 1);
  assert.equal(
    await store.transaction('documents', 'readonly', (s) => s.get('batch-output:during')),
    undefined,
  );
});

test('the workspace saves real projects and an explicit retry uses the same durable receipt', async (t) => {
  const { store, source } = await fixture(t);
  const studio = {
    document: source,
    assets: store,
    selection: new Set(),
    scanReports: new Map(),
    publish() {},
    projectLibrary: { available: true, managed: new Set(), async flush() {}, async refresh() {} },
  };
  const batch = new ScanBatchWorkspace(studio);
  batch.preview({ split: 'fixed', pagesPerDocument: 2 });
  const first = await batch.createProjects();
  assert.equal(first.created, true);
  assert.equal(batch.snapshot().result.outputCount, 3);
  assert.equal(studio.document, source);
  const replay = await batch.createProjects();
  assert.equal(replay.created, false);
  assert.equal((await store.listProjects()).length, 4);
});

test('the workspace detects a document change while flushing before any output is written', async (t) => {
  const { store, source } = await fixture(t);
  const studio = {
    document: source,
    assets: store,
    selection: new Set(),
    scanReports: new Map(),
    publish() {},
    projectLibrary: {
      available: true,
      async flush() {
        studio.document = { ...source };
      },
      async refresh() {},
    },
  };
  const batch = new ScanBatchWorkspace(studio);
  batch.preview({ split: 'fixed', pagesPerDocument: 2 });
  await assert.rejects(batch.createProjects(), /document changed/);
  assert.equal((await store.listProjects()).length, 1);
});

test('readonly output access preserves current recovery, opening timestamps and revision leases', async (t) => {
  const { store, source, plan, outputs } = await fixture(t);
  await store.createProjectBatch(outputs, { idempotencyKey: plan.id });
  const before = await store.listProjects(),
    revisions = new Map(store.library.revisions);
  const output = await store.readProject(outputs[1].id);
  assert.equal(output.id, outputs[1].id);
  assert.equal((await store.restore()).id, source.id);
  assert.deepEqual(await store.listProjects(), before);
  assert.deepEqual(store.library.revisions, revisions);
  await store.trashProject(outputs[1].id);
  await assert.rejects(store.readProject(outputs[1].id), /Trash/);
});

test('restored workflow retries use the stable effect identity and original output IDs', async (t) => {
  const { store, source } = await fixture(t);
  const studio = {
    document: source,
    assets: store,
    selection: new Set(),
    scanReports: new Map(),
    publish() {},
    projectLibrary: { available: true, managed: new Set(), async flush() {}, async refresh() {} },
  };
  const batch = new ScanBatchWorkspace(studio);
  batch.preview({ split: 'fixed', pagesPerDocument: 2 }, { id: 'durable-workflow-plan' });
  const beforeEffect = await batch.checkpoint();
  const operationId = JSON.stringify(['workflow-run-1', 'document:source', 'scan-batch', 'save']);
  const first = await batch.createProjects({ operationId });
  const recovered = new ScanBatchWorkspace(studio);
  await recovered.restore(beforeEffect);
  const replay = await recovered.createProjects({ operationId });
  assert.equal(replay.created, false);
  assert.deepEqual(
    replay.outputs.map((output) => output.id),
    first.outputs.map((output) => output.id),
  );
  assert.equal((await store.listProjects()).length, 4);
  const afterEffect = await recovered.checkpoint();
  assert.equal(afterEffect.operationId, operationId);
  const reopened = new ScanBatchWorkspace(studio);
  await reopened.restore(afterEffect);
  assert.equal((await reopened.createProjects()).created, false);
});
