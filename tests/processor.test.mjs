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

test('immutable font configurations avoid retransferring default and registered fonts', async () => {
  const processor = respondingProcessor(() => ({ result: true })),
    font = new Uint8Array([7, 8]),
    face = new Uint8Array([9, 10, 11]);
  await processor.requestSource(
    'pdf-inspect',
    { font, fonts: [{ name: 'Custom', bytes: face }], fontConfigurationKey: 'fonts-v1' },
    'source-a',
    () => {
      throw new Error('A resident session must not load the source.');
    },
  );
  const message = processor.worker.messages[0];
  assert.equal(message.font, undefined);
  assert.equal(message.fonts, undefined);
  assert.equal(message.fontConfigurationOnly, true);
  assert.equal(processor.stats().fontBytesSent, 0);
  assert.equal(processor.stats().sourceBytesSent, 0);
  assert.deepEqual([...font], [7, 8]);
  assert.deepEqual([...face], [9, 10, 11]);
});

test('font misses retry inside the same queue item without reading the unchanged PDF', async () => {
  const processor = respondingProcessor((message) =>
    message.fontConfigurationOnly
      ? { error: 'font configuration missing', code: 'PDF_FONT_CACHE_MISS' }
      : { result: true },
  );
  const operation = processor.requestSource(
    'pdf-edit',
    { font: new Uint8Array([1, 2]), fontConfigurationKey: 'fonts-v2' },
    'source-a',
    () => {
      throw new Error('The source is still resident.');
    },
  );
  const queued = processor.request('pdf-cache-stats');
  await Promise.all([operation, queued]);
  assert.deepEqual(
    processor.worker.messages.map((message) => message.operation),
    ['pdf-edit', 'pdf-edit', 'pdf-cache-stats'],
  );
  assert.deepEqual([...new Uint8Array(processor.worker.messages[1].font)], [1, 2]);
  assert.equal(processor.stats().fontBytesSent, 2);
  assert.equal(processor.stats().fontConfigurationReloads, 1);
  assert.equal(processor.stats().sourceReloads, 0);
});

test('a missing source sends its font configuration exactly once with the owned source retry', async () => {
  const processor = respondingProcessor((message) =>
    !message.bytes ? { error: 'source missing', code: 'PDF_SOURCE_CACHE_MISS' } : { result: true },
  );
  const source = new Uint8Array([1, 2, 3]),
    font = new Uint8Array([4, 5]);
  await processor.requestSource(
    'pdf-inspect',
    { font, fontConfigurationKey: 'fonts-v1' },
    'source-a',
    async () => source,
  );
  assert.equal(source.byteLength, 0);
  assert.equal(processor.worker.messages.length, 2);
  assert.equal(processor.stats().sourceBytesSent, 3);
  assert.equal(processor.stats().fontBytesSent, 2);
  assert.equal(processor.stats().sourceReloads, 1);
  assert.deepEqual([...font], [4, 5]);
});

test('binary preparation failures remove the pending request before rejecting', async () => {
  const processor = respondingProcessor(() => ({ result: true }));
  await assert.rejects(
    processor.request('pdf-inspect', { bytes: Symbol('invalid bytes') }),
    TypeError,
  );
  assert.equal(processor.pending.size, 0);
  assert.equal(processor.worker.messages.length, 0);
});

test('cancelled preprocessing leaves queued pixel buffers untouched and never enters the worker', async () => {
  const processor = new Processor();
  const first = processor.call('ready');
  const controller = new AbortController();
  const pixels = new Uint8ClampedArray([10, 20, 30, 255]);
  const cancelled = processor.call(
    'process',
    { pixels, width: 1, height: 1 },
    {},
    { signal: controller.signal },
  );
  const rejection = assert.rejects(cancelled, { name: 'AbortError' });
  await Promise.resolve();
  assert.equal(processor.worker.messages.length, 1);
  controller.abort();
  const [{ id }] = processor.worker.messages;
  processor.worker.onmessage({ data: { id, result: true } });
  await first;
  await rejection;
  assert.equal(processor.worker.messages.length, 1);
  assert.deepEqual([...pixels], [10, 20, 30, 255]);
  assert.equal(processor.pending.size, 0);
  processor.close();
});
