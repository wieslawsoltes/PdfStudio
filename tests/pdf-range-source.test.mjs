import test from 'node:test';
import assert from 'node:assert/strict';
import { pdfBlobSource } from '../web/lib/pdf-range-source.js';

class PDFDataRangeTransport {
  constructor(length, initialData, progressiveDone, name) {
    Object.assign(this, { length, initialData, progressiveDone, name });
    this.received = [];
  }
  onDataRange(begin, chunk) {
    this.received.push({ begin, chunk });
    this.onRange?.({ begin, chunk });
  }
}
const pdfjs = { PDFDataRangeTransport };
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

test('large immutable Blob sources read only requested ranges with owned buffers', async () => {
  const original = new Uint8Array(4096).map((_, index) => index % 251),
    blob = new Blob([original]),
    reads = [];
  blob.arrayBuffer = () => {
    throw new Error('Whole source materialization is forbidden.');
  };
  const source = await pdfBlobSource(pdfjs, blob, {
    rangeThreshold: 1024,
    chunkSize: 128,
    onRead: (read) => reads.push(read),
  });
  assert.equal(source.parameters.disableAutoFetch, true);
  assert.equal(source.parameters.disableStream, true);
  const range = source.parameters.range;
  assert.equal(range.length, blob.size);
  assert.deepEqual(range.initialData, original.slice(0, 128));
  assert.equal(reads.length, 1);
  const arrived = Promise.withResolvers();
  range.onRange = arrived.resolve;
  range.requestDataRange(3000, 3200);
  const { begin, chunk } = await arrived.promise;
  assert.equal(begin, 3000);
  assert.deepEqual(chunk, original.slice(3000, 3200));
  const transferred = structuredClone(chunk, { transfer: [chunk.buffer] });
  assert.equal(chunk.byteLength, 0);
  assert.deepEqual(transferred, original.slice(3000, 3200));
  assert.deepEqual(new Uint8Array(await blob.slice(3000, 3200).arrayBuffer()), transferred);
  assert.equal(
    reads.reduce((sum, read) => sum + read.bytes, 0),
    328,
  );
  source.abort();
});

test('small PDF sources use one owned buffer without a range transport', async () => {
  const reads = [],
    source = await pdfBlobSource(pdfjs, new Blob(['small PDF']), {
      onRead: (read) => reads.push(read),
    });
  assert.equal(new TextDecoder().decode(source.parameters.data), 'small PDF');
  assert.equal(source.parameters.range, undefined);
  assert.deepEqual(reads, [{ begin: 0, end: 9, bytes: 9, kind: 'full' }]);
  source.abort();
});

test('range reads have bounded concurrency and cancellation releases queued work', async () => {
  const blob = new Blob([new Uint8Array(4096)]),
    physical = [];
  const slice = blob.slice.bind(blob);
  blob.slice = (begin, end) => {
    const part = slice(begin, end);
    if (!begin) return part;
    const pending = Promise.withResolvers();
    physical.push({ begin, end, pending, part });
    part.arrayBuffer = () => pending.promise;
    return part;
  };
  const source = await pdfBlobSource(pdfjs, blob, {
    rangeThreshold: 1024,
    chunkSize: 128,
    concurrency: 2,
  });
  const range = source.parameters.range;
  for (const begin of [256, 512, 768, 1024]) range.requestDataRange(begin, begin + 128);
  await tick();
  assert.equal(physical.length, 2);
  source.abort();
  await assert.rejects(source.failure, { name: 'AbortError' });
  for (const read of physical) read.pending.resolve(new ArrayBuffer(read.end - read.begin));
  await tick();
  assert.equal(physical.length, 2, 'queued slices were never read');
  assert.equal(range.received.length, 0, 'cancelled reads cannot reach a retired PDF transport');
});

test('range I/O failure rejects the source and reports one failure without hanging readers', async () => {
  const blob = new Blob([new Uint8Array(4096)]),
    slice = blob.slice.bind(blob),
    failure = new Error('Device read failed'),
    failures = [];
  blob.slice = (begin, end) => {
    const part = slice(begin, end);
    if (begin) part.arrayBuffer = async () => Promise.reject(failure);
    return part;
  };
  const source = await pdfBlobSource(pdfjs, blob, {
    rangeThreshold: 1024,
    chunkSize: 128,
    onFailure: (error) => failures.push(error),
  });
  source.parameters.range.requestDataRange(2048, 2304);
  await assert.rejects(source.failure, (error) => error === failure);
  source.parameters.range.requestDataRange(3000, 3200);
  await tick();
  assert.deepEqual(failures, [failure]);
  assert.equal(source.parameters.range.received.length, 0);
});

test('pre-cancelled sources perform no reads and malformed ranges fail explicitly', async () => {
  const blob = new Blob([new Uint8Array(4096)]),
    reads = [];
  await assert.rejects(
    pdfBlobSource(pdfjs, blob, { signal: AbortSignal.abort(), onRead: (read) => reads.push(read) }),
    { name: 'AbortError' },
  );
  assert.equal(reads.length, 0);
  const source = await pdfBlobSource(pdfjs, blob, { rangeThreshold: 1024, chunkSize: 128 });
  source.parameters.range.requestDataRange(4000, 5000);
  await assert.rejects(source.failure, /invalid source byte range/);
  assert.equal(source.parameters.range.received.length, 0);
});
