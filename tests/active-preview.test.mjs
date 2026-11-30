import test from 'node:test';
import assert from 'node:assert/strict';
import { ActivePreviewScheduler, activePreviewResolution } from '../web/lib/active-preview.js';

function deferred() {
  let resolve, reject;
  const promise = new Promise((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}
function fixture(render = async (_scope, maxSide) => ({ maxSide })) {
  let scope = { document: {}, page: { id: 'a' }, mode: 'processed', epoch: 0 };
  const delivered = [],
    calls = [];
  const scheduler = new ActivePreviewScheduler({
    state: () => scope,
    render: (...args) => {
      calls.push(args);
      return render(...args);
    },
    deliver: (current, image) => delivered.push({ scope: current, image }),
  });
  return {
    scheduler,
    delivered,
    calls,
    state: () => scope,
    set: (value) => {
      scope = value;
    },
  };
}

test('active preview buckets apply physical display scale before the fixed pixel cap', () => {
  assert.equal(activePreviewResolution(679, 1), 896);
  assert.equal(activePreviewResolution(679, 2), 1500);
  assert.equal(activePreviewResolution(400, 1.25), 640);
  for (const css of [1, 128, 317, 679, 1000, 1600, 10000])
    for (const dpr of [0.5, 1, 1.25, 2, 3]) {
      const result = activePreviewResolution(css, dpr);
      assert(result >= Math.min(1500, css * dpr * 1.25), `${css} CSS pixels at DPR ${dpr}`);
      assert(result <= 1500);
      assert(result === 1500 || result % 128 === 0);
    }
  for (const unknown of [undefined, 0, -1, NaN, Infinity])
    assert.equal(activePreviewResolution(unknown, 1), 1500);
  assert.equal(activePreviewResolution(400, NaN), 512);
});

test('same or smaller viewport demand reuses delivered and pending active previews', async () => {
  const ready = deferred();
  const f = fixture(async () => ready.promise);
  const first = f.scheduler.request(896),
    duplicate = f.scheduler.request(768);
  assert.equal(first, duplicate);
  ready.resolve({ maxSide: 896 });
  await first;
  await f.scheduler.request(896);
  await f.scheduler.request(512);
  assert.equal(f.calls.length, 1);
  assert.equal(f.delivered.length, 1);
});

test('a sharper resize cancels obsolete work and late low-resolution pixels cannot overwrite it', async () => {
  const low = deferred(),
    high = deferred();
  const f = fixture((_scope, maxSide) => (maxSide === 768 ? low.promise : high.promise));
  const first = f.scheduler.request(768);
  await Promise.resolve();
  const second = f.scheduler.request(1280);
  assert(f.calls[0][2].signal.aborted);
  high.resolve({ maxSide: 1280 });
  await second;
  low.resolve({ maxSide: 768 });
  await first;
  assert.deepEqual(
    f.delivered.map(({ image }) => image.maxSide),
    [1280],
  );
  await f.scheduler.request(896);
  assert.equal(f.calls.length, 2);
});

test('an edit waiting on cancelled work waits for its sharper replacement', async () => {
  const low = deferred(),
    high = deferred();
  const f = fixture((_scope, maxSide) => (maxSide === 768 ? low.promise : high.promise));
  const first = f.scheduler.request(768);
  let done = false;
  first.then(() => {
    done = true;
  });
  await Promise.resolve();
  const second = f.scheduler.request(1280);
  low.reject(new DOMException('cancelled', 'AbortError'));
  await Promise.resolve();
  await Promise.resolve();
  assert.equal(done, false);
  high.resolve({ maxSide: 1280 });
  await Promise.all([first, second]);
  assert.equal(done, true);
});

test('an abort-insensitive renderer still keeps the original caller waiting for sharper delivery', async () => {
  const low = deferred(),
    high = deferred();
  const f = fixture((_scope, maxSide) => (maxSide === 768 ? low.promise : high.promise));
  const first = f.scheduler.request(768);
  let done = false;
  first.then(() => {
    done = true;
  });
  await Promise.resolve();
  const second = f.scheduler.request(1280);
  low.resolve({ maxSide: 768 });
  await Promise.resolve();
  await Promise.resolve();
  assert.equal(done, false);
  assert.equal(f.delivered.length, 0);
  high.resolve({ maxSide: 1280 });
  await Promise.all([first, second]);
  assert.equal(done, true);
  assert.deepEqual(
    f.delivered.map(({ image }) => image.maxSide),
    [1280],
  );
});

test('document, selection, mode and explicit epoch changes reject stale active pixels', async () => {
  for (const change of [
    (s) => ({ ...s, document: {} }),
    (s) => ({ ...s, page: { id: 'b' } }),
    (s) => ({ ...s, mode: 'crop' }),
    (s) => ({ ...s, epoch: 1 }),
  ]) {
    const ready = deferred(),
      f = fixture(() => ready.promise);
    const pending = f.scheduler.request(768);
    f.set(change(f.state()));
    ready.resolve({ maxSide: 768 });
    await pending;
    assert.equal(f.delivered.length, 0);
  }
});

test('only explicitly unaffected published revisions promote delivered resolution metadata', async () => {
  const f = fixture();
  await f.scheduler.request(896);
  const before = f.state().document,
    after = {};
  f.set({ ...f.state(), document: after });
  f.scheduler.advance(before, after, []);
  await f.scheduler.request(768);
  assert.equal(f.calls.length, 1);
  const edited = {};
  f.set({ ...f.state(), document: edited });
  f.scheduler.advance(after, edited, ['a']);
  await f.scheduler.request(768);
  assert.equal(f.calls.length, 2);
  const unknown = {};
  f.set({ ...f.state(), document: unknown });
  f.scheduler.advance(edited, unknown, null);
  await f.scheduler.request(768);
  assert.equal(f.calls.length, 3);
});

test('failed active renders are retryable and retired pending work never repopulates ownership', async () => {
  let fail = true;
  const f = fixture(async () => {
    if (fail) throw new Error('bad image');
    return {};
  });
  await assert.rejects(f.scheduler.request(768), /bad image/);
  fail = false;
  await f.scheduler.request(768);
  assert.equal(f.delivered.length, 1);
  const ready = deferred(),
    stale = fixture(() => ready.promise);
  const pending = stale.scheduler.request(768);
  stale.scheduler.invalidate();
  ready.resolve({});
  await pending;
  assert.equal(stale.delivered.length, 0);
  assert.equal(stale.scheduler.delivered, null);
});
