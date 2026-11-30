import test from 'node:test';
import assert from 'node:assert/strict';
import { PdfByteSnapshot } from '../web/lib/pdf-byte-snapshot.js';
import { checkpointResult, preparePdfCheckpoint } from '../web/lib/pdf-checkpoint.js';

test('segmented PDF snapshots survive response transfer and preserve independent predecessors', () => {
  const input = new Uint8Array([1, 2, 3]),
    first = new PdfByteSnapshot(input),
    suffix = new Uint8Array([4, 5]),
    second = first.append(suffix, { baseLength: 3, length: 5 });
  input.fill(99);
  structuredClone(suffix, { transfer: [suffix.buffer] });
  assert.deepEqual(first.materialize(), new Uint8Array([1, 2, 3]));
  assert.deepEqual(second.materialize(), new Uint8Array([1, 2, 3, 4, 5]));
  assert.equal(second.segments, 2);
  assert.equal(second.equals(new Uint8Array([1, 2, 3, 4, 5])), true);
  assert.equal(second.equals(new Uint8Array([1, 2, 9, 4, 5])), false);
  assert.equal(second.equals(new Uint8Array([1, 2, 3])), false);
  const copy = second.materialize();
  copy.fill(0);
  assert.equal(second.equals(new Uint8Array([1, 2, 3, 4, 5])), true);
});

test('snapshot appends validate the complete predecessor and preserve unchanged aliases', () => {
  const original = new PdfByteSnapshot(new Uint8Array([7, 8]));
  assert.equal(original.append(new Uint8Array(), { baseLength: 2, length: 2 }), original);
  for (const metadata of [
    { baseLength: 1, length: 2 },
    { baseLength: 2, length: 4 },
    { baseLength: 2, length: Number.NaN },
  ])
    assert.throws(() => original.append(new Uint8Array([9]), metadata), /immutable source/);
  assert.deepEqual(original.materialize(), new Uint8Array([7, 8]));
});

function fixture(bytes = new Uint8Array([1, 2, 3])) {
  class LazySource extends Blob {
    arrayBuffer() {
      throw new Error('The unchanged source must not be materialized.');
    }
  }
  const original = new LazySource([bytes], { type: 'application/pdf' }),
    writes = [];
  return {
    original,
    writes,
    assets: {
      async get(id) {
        assert.equal(id, 'base');
        return original;
      },
      async putRevision(base, tail, options) {
        writes.push({ base, tail, options });
        return options.id;
      },
      async put(file, id) {
        writes.push({ file, id });
        return id;
      },
    },
  };
}

test('checkpoint preparation composes a lazy complete PDF and defers suffix persistence', async () => {
  const { assets, writes } = fixture(),
    result = {
      info: { original_bytes: 5 },
      bytes: new Uint8Array([4, 5]),
      checkpoint: { kind: 'append', baseLength: 3, length: 5 },
    },
    prepared = await preparePdfCheckpoint(result, 'base', assets);
  assert.equal(writes.length, 0);
  assert.equal(prepared.file.type, 'application/pdf');
  assert.deepEqual(
    new Uint8Array(await prepared.file.arrayBuffer()),
    new Uint8Array([1, 2, 3, 4, 5]),
  );
  assert.equal(await prepared.persistSource(prepared.file, 'next'), 'next');
  assert.equal(writes.length, 1);
  assert.equal(writes[0].base, 'base');
  assert.deepEqual(writes[0].options, { id: 'next', baseSize: 3 });
  assert.deepEqual(new Uint8Array(await writes[0].tail.arrayBuffer()), new Uint8Array([4, 5]));
  const view = checkpointResult(result, prepared.file, 'next');
  assert.equal(view.bytes, undefined, 'an incremental suffix must never masquerade as a full PDF');
  assert.equal(view.sourceBlob, prepared.file);
  assert.equal(view.sourceId, 'next');
  await assert.rejects(prepared.persistSource(new Blob([prepared.file]), 'wrong'), /replaced/);
  assert.equal(writes.length, 1);
});

test('unchanged checkpoints persist aliases and full replacements persist only the new source', async () => {
  for (const kind of ['unchanged', 'replace']) {
    const { assets, writes } = fixture(),
      result = {
        bytes: kind === 'replace' ? new Uint8Array([8, 9]) : new Uint8Array(),
        checkpoint: { kind, baseLength: 3, length: kind === 'replace' ? 2 : 3 },
      },
      prepared = await preparePdfCheckpoint(result, 'base', assets);
    await prepared.persistSource(prepared.file, 'next');
    assert.deepEqual(
      new Uint8Array(await prepared.file.arrayBuffer()),
      kind === 'replace' ? new Uint8Array([8, 9]) : new Uint8Array([1, 2, 3]),
    );
    assert.equal(writes[0].tail?.size, kind === 'unchanged' ? 0 : undefined);
    assert.equal(
      checkpointResult(result, prepared.file, 'next').bytes,
      kind === 'replace' ? result.bytes : undefined,
    );
  }
});

test('legacy checkpoint responses preserve the complete-byte contract without loading the source', async () => {
  const result = { bytes: new Uint8Array([2, 3, 4]), info: { version: '1.7' } },
    prepared = await preparePdfCheckpoint(result, 'unused', {
      get() {
        throw new Error('Legacy response already contains the complete PDF.');
      },
    });
  assert.equal(prepared.persistSource, undefined);
  assert.equal(checkpointResult(result, prepared.file, 'next').bytes, result.bytes);
  assert.deepEqual(new Uint8Array(await prepared.file.arrayBuffer()), result.bytes);
});

test('malformed or stale checkpoints fail before persistence', async () => {
  for (const checkpoint of [
    { kind: 'append', baseLength: 2, length: 3 },
    { kind: 'append', baseLength: 3, length: 9 },
    { kind: 'unchanged', baseLength: 3, length: 4 },
    { kind: 'replace', baseLength: 3, length: 2 },
    { kind: 'unknown', baseLength: 3, length: 4 },
    { kind: 'append', baseLength: Number.NaN, length: 4 },
  ]) {
    const { assets, writes } = fixture();
    await assert.rejects(
      preparePdfCheckpoint({ checkpoint, bytes: new Uint8Array([4]) }, 'base', assets),
      /checkpoint/,
    );
    assert.equal(writes.length, 0);
  }
  const { assets, writes } = fixture();
  await assert.rejects(
    preparePdfCheckpoint(
      {
        bytes: new Uint8Array([4]),
        checkpoint: { kind: 'append', baseLength: 3, length: 4 },
        info: { original_bytes: 9 },
      },
      'base',
      assets,
    ),
    /inconsistent/,
  );
  assert.equal(writes.length, 0);
});
