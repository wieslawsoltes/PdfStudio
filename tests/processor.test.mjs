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

function respondingProcessor(respond) {
  const processor = new Processor();
  processor.worker.postMessage = (message, transfer) => {
    const received = structuredClone(message, { transfer });
    processor.worker.messages.push(received);
    queueMicrotask(() =>
      processor.worker.onmessage({ data: { id: received.id, ...respond(received) } }),
    );
  };
  return processor;
}

test('a resident immutable PDF source avoids loading or copying its bytes', async () => {
  const processor = respondingProcessor(() => ({ result: 'cached' }));
  let reads = 0;
  const result = await processor.requestSource('pdf-inspect', { page: 4 }, 'source-a', () => {
    reads++;
  });
  assert.equal(result, 'cached');
  assert.equal(reads, 0);
  assert.equal(processor.worker.messages[0].sourceKey, 'source-a');
  assert.equal(processor.worker.messages[0].bytes, undefined);
});

test('source cache misses retry atomically with ownership of one freshly loaded buffer', async () => {
  const processor = respondingProcessor((message) =>
    message.operation === 'pdf-inspect' && !message.bytes
      ? { error: 'evicted', code: 'PDF_SOURCE_CACHE_MISS' }
      : { result: true },
  );
  const bytes = new Uint8Array([1, 2, 3]);
  const font = new Uint8Array([7, 8]);
  let reads = 0;
  const inspection = processor.requestSource('pdf-inspect', { font }, 'source-a', async () => {
    reads++;
    return bytes;
  });
  const after = processor.request('pdf-cache-stats');
  await Promise.all([inspection, after]);
  assert.equal(reads, 1);
  assert.equal(
    bytes.byteLength,
    0,
    'Fresh source transferred without an additional document-sized copy',
  );
  assert.deepEqual([...font], [7, 8], 'Shared font bytes remain owned by the host');
  assert.deepEqual(
    processor.worker.messages.map((message) => message.operation),
    ['pdf-inspect', 'pdf-inspect', 'pdf-cache-stats'],
  );
  assert.deepEqual([...new Uint8Array(processor.worker.messages[1].bytes)], [1, 2, 3]);
  assert.equal(processor.pending.size, 0);
});

test('key mismatches and editing failures never trigger a cache-miss mutation retry', async () => {
  for (const code of ['PDF_SOURCE_KEY_MISMATCH', 'EDIT_FAILED']) {
    const processor = respondingProcessor(() => ({ error: 'rejected', code }));
    let reads = 0;
    await assert.rejects(
      processor.requestSource('pdf-edit', {}, 'source-a', () => {
        reads++;
      }),
      (error) => error.code === code,
    );
    assert.equal(reads, 0);
    assert.equal(processor.worker.messages.length, 1);
  }
});

test('binary requests copy only the view range and preserve caller-owned input', async () => {
  const processor = respondingProcessor(() => ({ result: true }));
  const source = new Uint8Array([99, 1, 2, 3, 88]);
  await processor.request('pdf-edit', {
    bytes: source.subarray(1, 4),
    formDataBytes: source.subarray(2, 3),
  });
  const message = processor.worker.messages[0];
  assert.deepEqual([...new Uint8Array(message.bytes)], [1, 2, 3]);
  assert.deepEqual([...new Uint8Array(message.formDataBytes)], [2]);
  assert.deepEqual([...source], [99, 1, 2, 3, 88]);
});
