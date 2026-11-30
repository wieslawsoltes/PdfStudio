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

test('500-page documents are indexed once across viewport requests and drain lookups', async () => {
  let idReads = 0;
  const pages = Array.from({ length: 500 }, (_, index) => ({
    index,
    get id() {
      idReads++;
      return String(index);
    },
  }));
  const f = fixture(async (page) => ({ index: page.index }));
  f.state = { document: { pages }, revision: 1 };
  await f.scheduler.request({ revision: 2, pages: [{ id: '0' }] });
  assert.equal(idReads, 0, 'An obsolete viewport must not build an index');
  for (let start = 0; start < 200; start += 4) {
    await f.scheduler.request({
      revision: 1,
      pages: Array.from({ length: 4 }, (_, index) => ({ id: String(start + index) })),
    });
  }
  assert.equal(f.delivered.length, 200);
  assert.equal(idReads, 500, 'Scrolling or draining rescanned the document');

  f.state = { document: { pages }, revision: 2 };
  await f.scheduler.request({ revision: 2, pages: [{ id: '400' }] });
  assert.equal(idReads, 1000, 'A new immutable document must rebuild its page index once');
  await f.scheduler.request({ revision: 2, pages: [{ id: '401' }] });
  assert.equal(idReads, 1000);
});

test('native cache inventory reuses offscreen previews and their requested resolution', async () => {
  const f = fixture();
  await f.scheduler.request({ revision: 1, pages: [{ id: '0', maxSide: 1200 }], cached: [] });
  await f.scheduler.request({ revision: 1, pages: [{ id: '8' }], cached: ['0'] });
  await f.scheduler.request({
    revision: 1,
    pages: [{ id: '0', maxSide: 1200 }],
    cached: ['0', '8'],
  });
  assert.deepEqual(
    f.delivered.map((entry) => entry[0]),
    ['0', '8'],
  );
  assert.equal(f.scheduler.sent.get('0').maxSide, 1200);

  // The native cache has evicted 0. Its old sent marker must not suppress this
  // request merely because the page is visible again.
  await f.scheduler.request({ revision: 1, pages: [{ id: '0' }], cached: ['8'] });
  assert.deepEqual(
    f.delivered.map((entry) => entry[0]),
    ['0', '8', '0'],
  );
});

test('native cache inventory retains bounded metadata without retaining RGBA images', async () => {
  const f = fixture();
  const first = Array.from({ length: 12 }, (_, index) => ({ id: String(index) }));
  const second = Array.from({ length: 12 }, (_, index) => ({ id: String(index + 12) }));
  await f.scheduler.request({ revision: 1, pages: first, cached: [] });
  await f.scheduler.request({ revision: 1, pages: second, cached: first.map((page) => page.id) });
  assert.equal(f.scheduler.sent.size, 24);
  for (const entry of f.scheduler.sent.values())
    assert.deepEqual(Object.keys(entry).sort(), ['maxSide', 'revision']);
  await f.scheduler.request({
    revision: 1,
    pages: [{ id: '24' }, { id: '25' }],
    cached: second.map((page) => page.id),
  });
  assert.equal(f.scheduler.sent.size, 14);
  assert(!f.scheduler.sent.has('0'));
  f.scheduler.invalidate();
  assert.equal(f.scheduler.sent.size, 0);
  assert.equal(f.scheduler.pageIndex.size, 0);
});

test('a higher-resolution viewport upgrades an in-flight page sequentially', async () => {
  const jobs = [];
  const f = fixture((page, maxSide) => new Promise((resolve) => jobs.push({ maxSide, resolve })));
  const pending = f.scheduler.request({
    revision: 1,
    pages: [{ id: '0', maxSide: 256 }],
    cached: [],
  });
  f.scheduler.request({ revision: 1, pages: [{ id: '0', maxSide: 1200 }], cached: [] });
  assert.equal(jobs.length, 1, 'A viewport update started overlapping renders');
  jobs[0].resolve({ maxSide: 256 });
  await tick();
  assert.deepEqual(
    jobs.map((job) => job.maxSide),
    [256, 1200],
  );
  jobs[1].resolve({ maxSide: 1200 });
  await pending;
  assert.equal(f.scheduler.sent.get('0').maxSide, 1200);
  assert.deepEqual(
    f.delivered.map((entry) => entry[2].maxSide),
    [256, 1200],
  );
});

test('rapid scroll requests keep only the latest queued viewport', async () => {
  const jobs = [];
  const f = fixture((page) => new Promise((resolve) => jobs.push({ id: page.id, resolve })));
  const pending = f.scheduler.request({ revision: 1, pages: [{ id: '0' }], cached: [] });
  for (let index = 1; index < 25; index++)
    f.scheduler.request({ revision: 1, pages: [{ id: String(index) }], cached: [] });
  assert.equal(jobs.length, 1);
  jobs[0].resolve({});
  await tick();
  assert.deepEqual(
    jobs.map((job) => job.id),
    ['0', '24'],
  );
  jobs[1].resolve({});
  await pending;
  assert.deepEqual(
    f.delivered.map((entry) => entry[0]),
    ['24'],
  );
});

test('invalidation discards an old render even when document and revision are reused', async () => {
  const jobs = [];
  const f = fixture(() => new Promise((resolve) => jobs.push(resolve)));
  const pending = f.scheduler.request({ revision: 1, pages: [{ id: '0' }] });
  f.scheduler.invalidate();
  f.scheduler.request({ revision: 1, pages: [{ id: '0' }] });
  jobs[0]({ version: 'old' });
  await tick();
  assert.equal(f.delivered.length, 0);
  assert.equal(jobs.length, 2);
  jobs[1]({ version: 'current' });
  await pending;
  assert.equal(f.delivered[0][2].version, 'current');
});

test('late asynchronous delivery acknowledgement cannot repopulate an invalidated cache', async () => {
  let acknowledge;
  const f = fixture();
  f.scheduler.deliver = (...args) => {
    f.delivered.push(args);
    return new Promise((resolve) => {
      acknowledge = resolve;
    });
  };
  const pending = f.scheduler.request({ revision: 1, pages: [{ id: '0' }] });
  await tick();
  assert.equal(f.delivered.length, 1);
  f.scheduler.invalidate();
  acknowledge();
  await pending;
  assert.equal(f.scheduler.sent.size, 0);
  assert.equal(f.scheduler.running, null);
});

test('an adjacent targeted revision retains unaffected pixels and resolution metadata', async () => {
  const f = fixture();
  const pages = [{ id: '0', maxSide: 1200 }, { id: '1' }, { id: '2' }];
  await f.scheduler.request({ revision: 1, pages, cached: [] });
  f.state = {
    document: { pages: f.state.document.pages.map((page) => ({ ...page })) },
    revision: 2,
  };
  f.scheduler.advance(f.state, ['1']);
  assert.equal(f.scheduler.sent.get('0').revision, 2);
  assert.equal(f.scheduler.sent.get('0').maxSide, 1200);
  assert.equal(f.scheduler.sent.has('1'), false);
  assert.equal(
    f.scheduler.wanted.length,
    0,
    'Wait for the native view to publish its new inventory',
  );
  await f.scheduler.request({ revision: 2, pages, cached: ['0', '2'] });
  assert.deepEqual(
    f.delivered.map(([id, revision]) => [id, revision]),
    [
      ['0', 1],
      ['1', 1],
      ['2', 1],
      ['1', 2],
    ],
  );
  assert.equal(f.scheduler.indexDocument, f.state.document);
});

test('metadata-only transitions retain every delivered page but honor later native eviction', async () => {
  const f = fixture();
  await f.scheduler.request({ revision: 1, pages: [{ id: '0' }, { id: '1' }], cached: [] });
  f.state = { document: { ...f.state.document, title: 'New title' }, revision: 2 };
  f.scheduler.advance(f.state, []);
  await f.scheduler.request({ revision: 2, pages: [{ id: '0' }, { id: '1' }], cached: ['0', '1'] });
  assert.equal(f.delivered.length, 2);
  await f.scheduler.request({ revision: 2, pages: [{ id: '0' }], cached: ['1'] });
  assert.equal(f.delivered.length, 3);
  assert.deepEqual(f.delivered.at(-1).slice(0, 2), ['0', 2]);
});

test('revision hints do not carry across skipped or unannounced document changes', async () => {
  const f = fixture();
  await f.scheduler.request({ revision: 1, pages: [{ id: '0' }] });
  f.state = { document: { ...f.state.document }, revision: 3 };
  f.scheduler.advance(f.state, []);
  assert.equal(
    f.scheduler.sent.size,
    0,
    'An unseen intermediate revision cannot be assumed unchanged',
  );
  await f.scheduler.request({ revision: 3, pages: [{ id: '0' }], cached: ['0'] });
  f.state = { document: { ...f.state.document }, revision: 4 };
  // No advance: ordinary undo, edits, and external state replacement must clear.
  await f.scheduler.request({ revision: 4, pages: [{ id: '0' }], cached: ['0'] });
  assert.deepEqual(
    f.delivered.map((entry) => entry[1]),
    [1, 3, 4],
  );
});

test('targeted advance removes deleted page metadata and never delivers a cancelled old revision', async () => {
  const jobs = [];
  const f = fixture(
    (page, maxSide, { signal }) =>
      new Promise((resolve) => jobs.push({ id: page.id, signal, resolve })),
  );
  const pending = f.scheduler.request({ revision: 1, pages: [{ id: '0' }, { id: '1' }] });
  jobs[0].resolve({});
  await tick();
  assert.equal(f.scheduler.sent.has('0'), true);
  f.state = { document: { pages: [{ id: '1' }] }, revision: 2 };
  f.scheduler.advance(f.state, ['1']);
  assert.equal(jobs[1].signal.aborted, true);
  assert.equal(f.scheduler.sent.has('0'), false, 'Removed pages cannot retain pixels');
  f.scheduler.request({ revision: 2, pages: [{ id: '1' }], cached: [] });
  jobs[1].resolve({ version: 'stale' });
  await tick();
  assert.equal(jobs.length, 3);
  assert.equal(f.delivered.length, 1);
  jobs[2].resolve({ version: 'new' });
  await pending;
  assert.deepEqual(
    f.delivered.map(([id, revision]) => [id, revision]),
    [
      ['0', 1],
      ['1', 2],
    ],
  );
  assert.equal(f.delivered[1][2].version, 'new');
});

test('a late asynchronous acknowledgement cannot be promoted through a targeted advance', async () => {
  let acknowledge;
  const f = fixture();
  f.scheduler.deliver = () =>
    new Promise((resolve) => {
      acknowledge = resolve;
    });
  const pending = f.scheduler.request({ revision: 1, pages: [{ id: '0' }] });
  await tick();
  f.state = { document: { ...f.state.document }, revision: 2 };
  f.scheduler.advance(f.state, []);
  acknowledge();
  await pending;
  assert.equal(f.scheduler.sent.size, 0);
  assert.equal(f.scheduler.running, null);
});
