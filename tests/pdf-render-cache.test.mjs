import test from 'node:test';
import assert from 'node:assert/strict';
import { PdfRenderCache } from '../web/lib/pdf-render-cache.js';

const deferred = () => {
  let resolve, reject;
  const promise = new Promise((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
};

test('PDF cache deduplicates document opens and serializes active page work', async () => {
  const cache = new PdfRenderCache(),
    started = deferred(),
    proceed = deferred(),
    events = [];
  const open = async () => {
    events.push('open');
    return { bytes: 40, destroy: () => events.push('destroy') };
  };
  const first = cache.with('source', open, async () => {
    events.push('first');
    started.resolve();
    await proceed.promise;
    events.push('first done');
  });
  await started.promise;
  const second = cache.with('source', open, () => events.push('second'));
  assert.deepEqual(events, ['open', 'first']);
  proceed.resolve();
  await Promise.all([first, second]);
  assert.deepEqual(events, ['open', 'first', 'first done', 'second']);
  assert.deepEqual(cache.snapshot(), {
    documents: 1,
    sourceBytes: 40,
    opens: 1,
    hits: 1,
    evictions: 0,
  });
  await cache.clear();
  assert.equal(events.at(-1), 'destroy');
});

test('PDF cache evicts least recently used idle documents by count and byte budget', async () => {
  const cache = new PdfRenderCache({ maxDocuments: 2, maxSourceBytes: 100 }),
    closed = [];
  const use = (key, bytes) =>
    cache.with(
      key,
      async () => ({ bytes, destroy: () => closed.push(key) }),
      () => key,
    );
  await use('a', 40);
  await use('b', 40);
  await use('a', 40);
  await use('c', 40);
  assert.deepEqual(closed, ['b']);
  await use('large', 150);
  assert.deepEqual(closed, ['b', 'a', 'c']);
  assert.equal(cache.snapshot().documents, 1);
  assert.equal(cache.snapshot().sourceBytes, 150);
  await use('large', 150);
  assert.equal(cache.snapshot().opens, 4, 'a sole large document remains reusable');
  await cache.clear();
  assert.equal(closed.at(-1), 'large');
});

test('PDF cache clear retires active leases without closing a running render', async () => {
  const cache = new PdfRenderCache(),
    started = deferred(),
    proceed = deferred();
  let destroyed = 0;
  const task = cache.with(
    'active',
    async () => ({ bytes: 64, destroy: () => destroyed++ }),
    async () => {
      started.resolve();
      await proceed.promise;
      assert.equal(destroyed, 0);
    },
  );
  await started.promise;
  await cache.clear();
  assert.equal(destroyed, 0);
  assert.equal(cache.snapshot().documents, 0);
  assert.equal(cache.snapshot().sourceBytes, 0);
  proceed.resolve();
  await task;
  assert.equal(destroyed, 1);
});

test('PDF cache failed opens are retryable and never consume retained bytes', async () => {
  const cache = new PdfRenderCache();
  await assert.rejects(
    cache.with(
      'retry',
      async () => {
        throw new Error('bad PDF');
      },
      () => {},
    ),
    /bad PDF/,
  );
  assert.equal(cache.snapshot().documents, 0);
  assert.equal(cache.snapshot().sourceBytes, 0);
  assert.equal(
    await cache.with(
      'retry',
      async () => ({ bytes: 8 }),
      () => 'ok',
    ),
    'ok',
  );
  assert.equal(cache.snapshot().opens, 2);
  await cache.clear();
});

test('fatal source transport failures retire an opened document but page errors do not', async () => {
  const cache = new PdfRenderCache();
  let alive = true,
    closed = 0;
  const open = async () => ({ bytes: 32, isUsable: () => alive, destroy: () => closed++ });
  await assert.rejects(
    cache.with('source', open, () => {
      throw new Error('bad page');
    }),
    /bad page/,
  );
  assert.equal(cache.snapshot().documents, 1);
  assert.equal(closed, 0);
  await assert.rejects(
    cache.with('source', open, () => {
      alive = false;
      throw new Error('source read failed');
    }),
    /source read failed/,
  );
  assert.equal(cache.snapshot().documents, 0);
  assert.equal(cache.snapshot().sourceBytes, 0);
  assert.equal(closed, 1);
  alive = true;
  assert.equal(await cache.with('source', open, () => 'retry succeeded'), 'retry succeeded');
  assert.equal(cache.snapshot().opens, 2);
  await cache.clear();
});

test('PDF cache never evicts a leased document when another source exceeds the budget', async () => {
  const cache = new PdfRenderCache({ maxDocuments: 1, maxSourceBytes: 80 });
  const started = deferred(),
    proceed = deferred(),
    closed = [];
  const first = cache.with(
    'active',
    async () => ({ bytes: 60, destroy: () => closed.push('active') }),
    async () => {
      started.resolve();
      await proceed.promise;
    },
  );
  await started.promise;
  await cache.with(
    'other',
    async () => ({ bytes: 60, destroy: () => closed.push('other') }),
    () => {},
  );
  assert.deepEqual(closed, ['other']);
  proceed.resolve();
  await first;
  await cache.clear();
  assert.deepEqual(closed, ['other', 'active']);
});
