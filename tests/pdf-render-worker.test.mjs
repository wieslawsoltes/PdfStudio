import test from 'node:test';
import assert from 'node:assert/strict';
import { PDFDocument } from 'pdf-lib';
import { SharedPdfWorker } from '../web/lib/pdf-render-worker.js';

function deferred() {
  let resolve, reject;
  const promise = new Promise((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

function fakeWorker(promise = Promise.resolve()) {
  return {
    promise,
    destroyed: false,
    destroys: 0,
    destroy() {
      this.destroyed = true;
      this.destroys++;
    },
  };
}

test('renderer worker startup is shared by concurrent and later documents', async () => {
  const ready = deferred(),
    worker = fakeWorker(ready.promise);
  let creates = 0;
  const shared = new SharedPdfWorker(() => {
    creates++;
    return worker;
  });
  const first = shared.get(),
    second = shared.get();
  assert.equal(first, second);
  await Promise.resolve();
  assert.equal(creates, 1);
  assert.equal(shared.snapshot().workerReady, false);
  ready.resolve();
  assert.equal(await first, worker);
  assert.equal(await second, worker);
  assert.equal(await shared.get(), worker);
  assert.deepEqual(shared.snapshot(), { workerStarts: 1, workerFailures: 0, workerReady: true });
  assert.equal(worker.destroys, 0);
});

test('failed renderer initialization is cleaned up and retryable', async () => {
  const ready = deferred(),
    failed = fakeWorker(ready.promise),
    recovered = fakeWorker();
  let creates = 0;
  const shared = new SharedPdfWorker(() => (++creates === 1 ? failed : recovered));
  const first = shared.get(),
    second = shared.get();
  const rejected = Promise.all([
    assert.rejects(first, /initialization failed/),
    assert.rejects(second, /initialization failed/),
  ]);
  ready.reject(new Error('initialization failed'));
  await rejected;
  assert.equal(failed.destroys, 1);
  assert.equal(await shared.get(), recovered);
  assert.deepEqual(shared.snapshot(), { workerStarts: 2, workerFailures: 1, workerReady: true });
});

test('synchronous renderer construction failures do not poison later initialization', async () => {
  const worker = fakeWorker();
  let creates = 0;
  const shared = new SharedPdfWorker(() => {
    if (++creates === 1) throw new Error('worker construction failed');
    return worker;
  });
  await assert.rejects(shared.get(), /construction failed/);
  assert.equal(await shared.get(), worker);
  assert.equal(shared.snapshot().workerStarts, 2);
});

test('destroyed instances are recreated and stale initialization cannot discard the replacement', async () => {
  const ready = deferred(),
    old = fakeWorker(ready.promise),
    replacement = fakeWorker(),
    finalWorker = fakeWorker();
  let creates = 0;
  const workers = [old, replacement, finalWorker];
  const shared = new SharedPdfWorker(() => workers[creates++]);
  const first = shared.get();
  // Let creation finish while the first worker is still waiting for its ready message.
  await Promise.resolve();
  await Promise.resolve();
  old.destroy();
  const next = shared.get();
  assert.equal(await next, replacement);
  ready.resolve();
  await assert.rejects(first, /worker was destroyed/);
  assert.equal(await shared.get(), replacement);
  assert.equal(shared.snapshot().workerStarts, 2);
  replacement.destroy();
  assert.equal(await shared.get(), finalWorker);
  assert.equal(shared.snapshot().workerStarts, 3);
});

test('real PDF.js destroys each document and cancelled load without terminating an explicit worker', async () => {
  const pdfjs = await import('pdfjs-dist/legacy/build/pdf.mjs');
  const source = await PDFDocument.create();
  source.addPage([120, 180]);
  source.addPage([240, 360]);
  const bytes = await source.save();
  const shared = new SharedPdfWorker(() => new pdfjs.PDFWorker());
  const worker = await shared.get(),
    tasks = [];
  const open = () => {
    const task = pdfjs.getDocument({ data: bytes.slice(), worker, isEvalSupported: false });
    tasks.push(task);
    return task;
  };
  try {
    const first = open(),
      second = open(),
      cancelled = open();
    const cancelledPromise = assert.rejects(cancelled.promise, /Loading aborted/);
    await cancelled.destroy();
    await cancelledPromise;
    const [one, two] = await Promise.all([first.promise, second.promise]);
    assert.equal(one.numPages, 2);
    await first.destroy();
    assert.equal(worker.destroyed, false);
    assert.deepEqual((await two.getPage(2)).view, [0, 0, 240, 360]);
    await second.destroy();
    assert.equal(worker.destroyed, false);
    const reopened = open();
    assert.equal((await reopened.promise).numPages, 2);
    await reopened.destroy();
    assert.equal(await shared.get(), worker);
    assert.equal(shared.snapshot().workerStarts, 1);
  } finally {
    await Promise.all(tasks.map((task) => task.destroy()));
    worker.destroy();
  }
});
