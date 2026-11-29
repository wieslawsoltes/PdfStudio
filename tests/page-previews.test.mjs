import { test } from 'node:test';
import assert from 'node:assert/strict';
import { PagePreviewScheduler } from '../web/lib/page-previews.js';

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
function fixture(render = async (page, maxSide) => ({ page: page.id, maxSide })) {
  let state = {
    document: { pages: Array.from({ length: 30 }, (_, i) => ({ id: String(i) })) },
    revision: 1,
  };
  const delivered = [];
  const scheduler = new PagePreviewScheduler({
    state: () => state,
    render,
    deliver: (...args) => delivered.push(args),
    onError: () => {},
  });
  return {
    scheduler,
    delivered,
    get state() {
      return state;
    },
    set state(value) {
      state = value;
    },
  };
}

test('bounds requested page count and resolution and deduplicates page IDs', async () => {
  const f = fixture();
  await f.scheduler.request({
    revision: 1,
    pages: Array.from({ length: 30 }, (_, i) => ({ id: String(i), maxSide: 10000 })),
  });
  assert.equal(f.delivered.length, 12);
  assert.ok(f.delivered.every((entry) => entry[2].maxSide === 1200));
  await f.scheduler.request({
    revision: 1,
    pages: [{ id: '0', maxSide: 500 }, { id: '0' }, { id: 'not-a-page' }],
  });
  assert.equal(f.delivered.length, 12);
  assert.equal(f.scheduler.sent.size, 1);
});

test('late preview from an edited or replaced document is discarded', async () => {
  let release;
  const f = fixture(
    () =>
      new Promise((resolve) => {
        release = resolve;
      }),
  );
  const pending = f.scheduler.request({ revision: 1, pages: [{ id: '0' }] });
  f.state = { document: { pages: [{ id: '0' }] }, revision: 2 };
  f.scheduler.invalidate();
  release({ pixels: new Uint8Array(4), width: 1, height: 1 });
  await pending;
  assert.equal(f.delivered.length, 0);
});

test('scrolling skips offscreen queued pages and completes latest viewport sequentially', async () => {
  const jobs = [];
  const f = fixture((page) => new Promise((resolve) => jobs.push({ id: page.id, resolve })));
  const pending = f.scheduler.request({ revision: 1, pages: [{ id: '0' }, { id: '1' }] });
  assert.deepEqual(
    jobs.map((job) => job.id),
    ['0'],
  );
  f.scheduler.request({ revision: 1, pages: [{ id: '8' }, { id: '9' }] });
  jobs[0].resolve({});
  await tick();
  assert.deepEqual(
    jobs.map((job) => job.id),
    ['0', '8'],
  );
  jobs[1].resolve({});
  await tick();
  jobs[2].resolve({});
  await pending;
  assert.deepEqual(
    f.delivered.map((entry) => entry[0]),
    ['8', '9'],
  );
});

test('failed rendering does not spin or block remaining visible pages', async () => {
  let calls = 0;
  const f = fixture(async (page) => {
    calls++;
    if (page.id === '0') throw new Error('bad image');
    return {};
  });
  await f.scheduler.request({ revision: 1, pages: [{ id: '0' }, { id: '1' }] });
  assert.equal(calls, 2);
  assert.deepEqual(
    f.delivered.map((entry) => entry[0]),
    ['1'],
  );
});

test('an empty viewport finishing in the same turn cannot strand a new request', async () => {
  const f = fixture();
  const empty = f.scheduler.request({ revision: 1, pages: [] });
  const latest = f.scheduler.request({ revision: 1, pages: [{ id: '4' }] });
  await Promise.all([empty, latest]);
  assert.deepEqual(
    f.delivered.map((entry) => entry[0]),
    ['4'],
  );
  assert.equal(f.scheduler.running, null);
});

test('an already-cached viewport finishing in the same turn pumps the new viewport', async () => {
  const f = fixture();
  await f.scheduler.request({ revision: 1, pages: [{ id: '0' }] });
  const cached = f.scheduler.request({ revision: 1, pages: [{ id: '0' }] });
  const latest = f.scheduler.request({ revision: 1, pages: [{ id: '1' }] });
  await Promise.all([cached, latest]);
  assert.deepEqual(
    f.delivered.map((entry) => entry[0]),
    ['0', '1'],
  );
  assert.equal(f.scheduler.running, null);
});
