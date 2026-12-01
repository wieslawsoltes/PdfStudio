import test from 'node:test';
import assert from 'node:assert/strict';
import { IDBFactory } from 'fake-indexeddb';
import { WorkflowStore } from '../web/lib/workflow-storage.js';

const record = (id = 'run-1', title = 'Scan a stack') => ({
  version: 1,
  id,
  title,
  templateId: 'scan-batch',
  documentId: 'document-1',
  status: 'paused',
  resultCount: 0,
  checkpoint: { schema_version: 1, steps: [{ id: 'capture', status: 'succeeded' }] },
  config: { scope: 'all', order: 'original' },
});
const recipe = (name = 'My scan workflow') => ({
  schema: 'pdf-studio-workflow',
  version: 1,
  name,
  templateId: 'scan-batch',
  config: {},
});
async function fixture(t) {
  const indexedDB = new IDBFactory();
  const stores = [];
  const make = async () => {
    const store = new WorkflowStore({ indexedDB });
    stores.push(store);
    await store.open();
    return store;
  };
  t.after(() => stores.forEach((store) => store.close()));
  return { indexedDB, make, store: await make() };
}

test('workflow checkpoints survive reopen without aliasing caller-owned data', async (t) => {
  const { store, make } = await fixture(t);
  const value = record(),
    saved = await store.save(value);
  value.checkpoint.steps[0].status = 'failed';
  assert.equal((await store.load(value.id)).checkpoint.steps[0].status, 'succeeded');
  store.close();
  const reopened = await make(),
    loaded = await reopened.load(value.id);
  assert.equal(loaded.revision, saved.revision);
  assert.equal(loaded.config.scope, 'all');
  const next = await reopened.save({ ...loaded, status: 'completed' });
  assert.notEqual(next.revision, loaded.revision);
  assert.equal((await reopened.load(value.id)).status, 'completed');
});

test('a writer must load the current lease before overwriting an existing run', async (t) => {
  const { store, make } = await fixture(t);
  await store.save(record());
  const other = await make();
  await assert.rejects(other.save({ ...record(), status: 'completed' }), /another tab|changed/i);
  assert.equal((await store.load('run-1')).status, 'paused');
});

test('simultaneous initial creators cannot overwrite each other', async (t) => {
  const { store, make } = await fixture(t),
    other = await make();
  const results = await Promise.allSettled([
    store.save(record('same-id', 'First tab')),
    other.save(record('same-id', 'Second tab')),
  ]);
  assert.equal(results.filter((item) => item.status === 'fulfilled').length, 1);
  assert.equal(results.filter((item) => item.status === 'rejected').length, 1);
  const winner = results.find((item) => item.status === 'fulfilled').value;
  assert.equal((await store.load('same-id')).title, winner.title);
});

test('concurrent loaded leases allow exactly one revision and require the loser to reload', async (t) => {
  const { store, make } = await fixture(t),
    other = await make();
  await store.save(record());
  const [a, b] = await Promise.all([store.load('run-1'), other.load('run-1')]);
  const results = await Promise.allSettled([
    store.save({ ...a, title: 'Version A' }),
    other.save({ ...b, title: 'Version B' }),
  ]);
  assert.equal(results.filter((item) => item.status === 'fulfilled').length, 1);
  const loser = results[0].status === 'rejected' ? store : other;
  await assert.rejects(loser.save({ ...record(), title: 'Stale replay' }), /another tab|changed/i);
  const current = await loser.load('run-1');
  await loser.save({ ...current, title: 'Merged after reload' });
  assert.equal((await store.load('run-1')).title, 'Merged after reload');
});

test('overlapping saves on one store cannot silently lose a checkpoint revision', async (t) => {
  const { store } = await fixture(t);
  const before = await store.save(record());
  const results = await Promise.allSettled([
    store.save({ ...before, title: 'One' }),
    store.save({ ...before, title: 'Two' }),
  ]);
  assert.equal(results.filter((item) => item.status === 'fulfilled').length, 1);
  assert.equal(results.filter((item) => item.status === 'rejected').length, 1);
  const winner = results.find((item) => item.status === 'fulfilled').value;
  assert.equal((await store.load('run-1')).revision, winner.revision);
});

test('failed metadata writes preserve the durable checkpoint and the writer lease', async (t) => {
  const { store } = await fixture(t);
  const before = await store.save(record());
  const database = store.database,
    transaction = database.transaction.bind(database);
  database.transaction = (...args) => {
    const tx = transaction(...args);
    if (args[1] === 'readwrite') {
      const objectStore = tx.objectStore.bind(tx);
      tx.objectStore = (name) => {
        const value = objectStore(name);
        if (name === 'runs')
          value.put = () => {
            throw new DOMException('Quota exhausted', 'QuotaExceededError');
          };
        return value;
      };
    }
    return tx;
  };
  await assert.rejects(store.save({ ...before, status: 'completed' }), {
    name: 'QuotaExceededError',
  });
  database.transaction = transaction;
  assert.equal(store.leases.get('run-1'), before.revision);
  assert.equal((await store.load('run-1')).status, 'paused');
  const retried = await store.save({ ...before, status: 'completed' });
  assert.notEqual(retried.revision, before.revision);
});

test('uncloneable metadata never creates a phantom saved revision', async (t) => {
  const { store } = await fixture(t);
  const before = await store.save(record());
  await assert.rejects(store.save({ ...before, callback: () => 'not serializable' }));
  assert.equal(store.leases.get('run-1'), before.revision);
  assert.equal((await store.load('run-1')).revision, before.revision);
});

test('invalid identities and oversized records fail without creating data', async (t) => {
  const { store } = await fixture(t);
  for (const id of ['', 'bad\nidentity', 'x'.repeat(257), null]) {
    await assert.rejects(store.save(record(id)));
    await assert.rejects(store.load(id));
  }
  await assert.rejects(
    store.save({ ...record(), data: 'x'.repeat(8 * 1024 * 1024) }),
    /limit|invalid|exceeds/i,
  );
  assert.deepEqual(await store.list(), []);
});

test('history uses a bounded metadata projection and omits checkpoint/config payloads', async (t) => {
  const { store } = await fixture(t);
  for (let i = 0; i < 12; i++) await store.save(record(`run-${i}`, `Document ${i}`));
  const transactions = [],
    database = store.database,
    transaction = database.transaction.bind(database);
  database.transaction = (...args) => {
    transactions.push(args);
    return transaction(...args);
  };
  const history = await store.list(3);
  assert.equal(history.length, 3);
  assert.ok(
    history.every(
      (item) => !('checkpoint' in item) && !('config' in item) && !('revision' in item),
    ),
  );
  assert.ok(
    history.every((item) => typeof item.id === 'string' && typeof item.modified === 'number'),
  );
  assert.deepEqual(
    transactions.map(([names, mode]) => [names, mode]),
    [[['runs'], 'readonly']],
  );
  database.transaction = transaction;
  for (const limit of [0, -1, 101, 2.5, '3']) await assert.rejects(store.list(limit), /limit/i);
});

test('recipe quota is transactional across tabs and existing recipes remain replaceable', async (t) => {
  const { store, make } = await fixture(t),
    other = await make();
  for (let i = 0; i < 99; i++) await store.saveRecipe(`recipe-${i}`, recipe(`Recipe ${i}`));
  const writes = await Promise.allSettled([
    store.saveRecipe('recipe-a', recipe('A')),
    other.saveRecipe('recipe-b', recipe('B')),
  ]);
  assert.equal(writes.filter((item) => item.status === 'fulfilled').length, 1);
  assert.equal(writes.filter((item) => item.status === 'rejected').length, 1);
  assert.equal((await store.recipes()).length, 100);
  await store.saveRecipe('recipe-0', recipe('Revised'));
  assert.equal(
    (await store.recipes()).find((item) => item.id === 'recipe-0').recipe.name,
    'Revised',
  );
  await assert.rejects(store.saveRecipe('too-big', { data: 'x'.repeat(64 * 1024) }), /large/i);
});

test('missing IndexedDB is an explicit recovery failure', async () => {
  const store = new WorkflowStore({ indexedDB: null });
  await assert.rejects(store.open(), /unavailable/i);
  await assert.rejects(store.save(record()), /unavailable/i);
});
