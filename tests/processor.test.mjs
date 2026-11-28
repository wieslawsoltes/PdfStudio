import test from 'node:test';
import assert from 'node:assert/strict';
import { Processor } from '../web/lib/processor.js';

class TestWorker {
  messages = [];
  terminated = false;
  postMessage(message) {
    this.messages.push(message);
  }
  terminate() {
    this.terminated = true;
  }
}
globalThis.document = { baseURI: 'https://example.test/PdfStudio/' };
globalThis.Worker = TestWorker;

test('worker startup failure rejects work submitted after the error', async () => {
  const processor = new Processor();
  processor.worker.onerror({ message: 'Engine failed to load' });
  await assert.rejects(processor.ready(), /Engine failed to load/);
  assert.equal(processor.worker.messages.length, 0);
});
test('closing the processor rejects active, queued, and future work without hanging', async () => {
  const processor = new Processor();
  const active = processor.call('detect'),
    queued = processor.call('process');
  const activeRejected = assert.rejects(active, /cancelled/),
    queuedRejected = assert.rejects(queued, /cancelled/);
  await Promise.resolve();
  processor.close();
  await Promise.all([activeRejected, queuedRejected]);
  await assert.rejects(processor.ready(), /cancelled/);
  assert.equal(processor.worker.terminated, true);
  assert.equal(processor.pending.size, 0);
  assert.equal(processor.worker.messages.length, 1);
});
