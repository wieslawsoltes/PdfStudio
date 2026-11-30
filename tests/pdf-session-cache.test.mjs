import test from 'node:test';
import assert from 'node:assert/strict';
import { PdfSessionCache } from '../web/lib/pdf-session-cache.js';

function fixture(limits = {}) {
  const created = [];
  let live = 0,
    peak = 0,
    tick = 0;
  const cache = new PdfSessionCache({
    limits,
    now: () => ++tick,
    create(bytes, options) {
      const editor = {
        value: bytes[0],
        length: bytes.length,
        options: JSON.parse(options),
        fonts: [],
        freed: false,
        setFont(bytes) {
          this.fonts.push({ bytes: bytes.slice() });
        },
        registerFontFace(name, bytes, index) {
          if (!bytes?.length) throw new Error('Invalid font');
          this.fonts.push({ name, bytes: bytes.slice(), index });
        },
        saveCheckpoint() {
          return new Uint8Array(this.length).fill(this.value);
        },
        free() {
          assert.equal(this.freed, false, 'a Wasm session must be freed exactly once');
          this.freed = true;
          live--;
        },
      };
      created.push(editor);
      peak = Math.max(peak, ++live);
      return editor;
    },
  });
  return {
    cache,
    created,
    get live() {
      return live;
    },
    get peak() {
      return peak;
    },
  };
}

function retain(cache, sourceKey, bytes = new Uint8Array([1]), extra = {}) {
  const lease = cache.acquire({ sourceKey, bytes, ...extra });
  cache.release(lease, true);
  return lease.entry.editor;
}

test('immutable revisions reuse one parsed session and fresh inspection values', () => {
  const { cache, created } = fixture();
  const font = new Uint8Array([4, 5, 6]);
  const first = cache.acquire({ sourceKey: 'original', bytes: new Uint8Array([7]), font });
  let scans = 0;
  const scan = () => {
    scans++;
    return JSON.stringify({ objects: [{ id: 'original-target' }] });
  };
  const firstResult = cache.json(first.entry, 'objects:0', scan);
  firstResult.objects[0].id = 'caller mutation';
  cache.release(first, true);
  const second = cache.acquire({ sourceKey: 'original', font: font.slice() });
  assert.equal(second.entry.editor, created[0]);
  assert.deepEqual(cache.json(second.entry, 'objects:0', scan), {
    objects: [{ id: 'original-target' }],
  });
  cache.release(second, true);
  assert.equal(scans, 1);
  assert.equal(cache.stats().opens, 1);
  assert.equal(cache.stats().hits, 1);
  assert.equal(cache.stats().fontRegistrations, 1);
  assert.equal(cache.stats().inspectionHits, 1);
  cache.clear();
});

test('source identity checks compare immutable copies and reject supplied mismatches', () => {
  const { cache } = fixture();
  const input = new Uint8Array([3, 4, 5]);
  const original = retain(cache, 'same-key', input);
  input[0] = 99;
  assert.throws(() => cache.acquire({ sourceKey: 'same-key', bytes: input }), {
    code: 'PDF_SOURCE_KEY_MISMATCH',
  });
  assert.throws(
    () => cache.acquire({ sourceKey: 'same-key', bytes: input, options: { password: 'secret' } }),
    { code: 'PDF_SOURCE_KEY_MISMATCH' },
  );
  const read = cache.acquire({ sourceKey: 'same-key', bytes: new Uint8Array([3, 4, 5]) });
  assert.equal(read.entry.editor, original);
  assert.equal(read.entry.snapshot.materialize()[0], 3);
  cache.release(read, true);
  assert.equal(cache.stats().opens, 1);
  cache.clear();
});

test('editing moves a session to a distinct checkpoint, preserving host buffers and undo bytes', () => {
  const { cache, created } = fixture();
  const original = new Uint8Array([1, 1]);
  retain(cache, 'before', original);
  const lease = cache.acquire({ sourceKey: 'before', resultSourceKey: 'after' }, { mutable: true });
  lease.entry.editor.value = 2;
  const output = cache.checkpoint(lease);
  const received = structuredClone(output, { transfer: [output.buffer] });
  assert.equal(output.byteLength, 0, 'the real worker transfers its output buffer');
  cache.release(lease, true);
  assert.throws(() => cache.acquire({ sourceKey: 'before' }), { code: 'PDF_SOURCE_CACHE_MISS' });
  const current = cache.acquire({ sourceKey: 'after', bytes: received });
  assert.equal(current.entry.editor, created[0]);
  assert.deepEqual(current.entry.snapshot.materialize(), new Uint8Array([2, 2]));
  cache.release(current, true);
  const undo = cache.acquire({ sourceKey: 'before', bytes: original });
  assert.equal(undo.entry.editor.value, 1);
  assert.notEqual(undo.entry.editor, created[0]);
  cache.release(undo, true);
  assert.equal(cache.stats().opens, 2);
  assert.equal(cache.stats().checkpoints, 1);
  cache.clear();
});

test('a failed staged edit frees its dirty session and never publishes a result identity', () => {
  const { cache, created } = fixture();
  const bytes = new Uint8Array([8]);
  retain(cache, 'before', bytes);
  const failed = cache.acquire(
    { sourceKey: 'before', resultSourceKey: 'failed' },
    { mutable: true },
  );
  failed.entry.editor.value = 42;
  cache.release(failed, false);
  assert.equal(created[0].freed, true);
  assert.throws(() => cache.acquire({ sourceKey: 'failed' }), { code: 'PDF_SOURCE_CACHE_MISS' });
  assert.throws(() => cache.acquire({ sourceKey: 'before' }), { code: 'PDF_SOURCE_CACHE_MISS' });
  const retry = cache.acquire({ sourceKey: 'before', bytes });
  assert.equal(retry.entry.editor.value, 8);
  cache.release(retry, true);
  cache.clear();
});

test('checkpoint success followed by response failure also discards the unpublished revision', () => {
  const { cache, created } = fixture();
  retain(cache, 'before');
  const failed = cache.acquire(
    { sourceKey: 'before', resultSourceKey: 'after' },
    { mutable: true },
  );
  failed.entry.editor.value = 19;
  cache.checkpoint(failed);
  cache.release(failed, false);
  assert.equal(created[0].freed, true);
  assert.equal(cache.stats().entries, 0);
  assert.throws(() => cache.acquire({ sourceKey: 'after' }), { code: 'PDF_SOURCE_CACHE_MISS' });
});

test('same-source and retained result identities are rejected before any mutation', () => {
  const { cache, created } = fixture();
  retain(cache, 'a');
  retain(cache, 'b');
  for (const resultSourceKey of ['a', 'b'])
    assert.throws(() => cache.acquire({ sourceKey: 'a', resultSourceKey }, { mutable: true }), {
      code: 'PDF_SOURCE_KEY_INVALID',
    });
  assert.throws(() => cache.acquire({ sourceKey: 'a', resultSourceKey: 'c' }), {
    code: 'PDF_SOURCE_KEY_INVALID',
  });
  assert.equal(cache.stats().entries, 2);
  assert.ok(created.every((editor) => !editor.freed));
  cache.clear();
});

test('changed and omitted font configurations reopen the same source without stale registrations', () => {
  const { cache, created } = fixture();
  const originalFont = new Uint8Array([3, 4]);
  retain(cache, 'a', new Uint8Array([7]), { font: originalFont });
  originalFont[0] = 99;
  const changed = cache.acquire({ sourceKey: 'a', font: originalFont });
  assert.equal(created[0].freed, true);
  assert.equal(changed.entry.editor.value, 7);
  assert.equal(changed.entry.editor.fonts[0].bytes[0], 99);
  cache.release(changed, true);
  const omitted = cache.acquire({ sourceKey: 'a' });
  assert.equal(created[1].freed, true);
  assert.deepEqual(omitted.entry.editor.fonts, []);
  cache.release(omitted, true);
  assert.equal(cache.stats().configurationChanges, 2);
  assert.equal(cache.stats().opens, 3);
  cache.clear();
});

test('font names, collection face indices, ordering and bytes belong to the session identity', () => {
  const { cache } = fixture();
  const faces = [
    { name: 'A', faceIndex: 0, bytes: new Uint8Array([1, 2]) },
    { name: 'B', faceIndex: 1, bytes: new Uint8Array([3, 4]) },
  ];
  retain(cache, 'a', new Uint8Array([9]), { fonts: faces });
  const identical = cache.acquire({ sourceKey: 'a', fonts: structuredClone(faces) });
  cache.release(identical, true);
  for (const fonts of [
    [...faces].reverse(),
    faces.map((face) => ({ ...face, name: `${face.name} changed` })),
    faces.map((face) => ({ ...face, faceIndex: 4 })),
    faces,
  ]) {
    const lease = cache.acquire({ sourceKey: 'a', fonts });
    cache.release(lease, true);
  }
  assert.equal(cache.stats().hits, 1);
  assert.equal(cache.stats().configurationChanges, 4);
  assert.equal(cache.stats().fontRegistrations, 10);
  cache.clear();
});

test('password and permission options use isolated sessions and never leak into diagnostics', () => {
  const { cache, created } = fixture();
  for (const options of [
    { password: 'top-secret' },
    { password: null },
    { allow_signed_edit: true },
  ]) {
    const lease = cache.acquire({ sourceKey: 'locked', bytes: new Uint8Array([5]), options });
    cache.release(lease, true);
    assert.equal(cache.stats().entries, 0);
    assert.equal(created.at(-1).freed, true);
    assert.throws(() => cache.acquire({ sourceKey: 'locked', options }), {
      code: 'PDF_SOURCE_CACHE_MISS',
    });
  }
  assert.equal(cache.stats().bypasses, 3);
  assert.doesNotMatch(JSON.stringify(cache.stats()), /top-secret|password|locked/);
});

test('invalid options cannot bypass native validation through an existing cache hit', () => {
  const { cache } = fixture();
  retain(cache, 'a');
  for (const options of ['[]', 'null', '""', []])
    assert.throws(() => cache.acquire({ sourceKey: 'a', options }), /options must be an object/);
  const lease = cache.acquire({ sourceKey: 'a' });
  cache.release(lease, true);
  assert.equal(cache.stats().opens, 1);
  cache.clear();
});

test('count and byte limits evict the least recently used graph before parsing another', () => {
  const state = fixture({ entries: 2, sourceBytes: 8, maxEntryBytes: 16 });
  const { cache, created } = state;
  retain(cache, 'a', new Uint8Array(4));
  retain(cache, 'b', new Uint8Array(4));
  const touched = cache.acquire({ sourceKey: 'a' });
  cache.release(touched, true);
  retain(cache, 'c', new Uint8Array(4));
  assert.equal(created[0].freed, false);
  assert.equal(created[1].freed, true);
  assert.equal(state.peak, 2, 'eviction precedes construction of the third Wasm graph');
  assert.equal(cache.stats().sourceBytes, 8);
  retain(cache, 'larger', new Uint8Array(6));
  assert.equal(created[0].freed, true);
  assert.equal(created[2].freed, true);
  assert.equal(cache.stats().entries, 1);
  assert.equal(cache.stats().sourceBytes, 6);
  cache.clear();
  assert.equal(state.live, 0);
});

test('one large current revision can reuse its graph but the hard cap forces uncached execution', () => {
  const state = fixture({ sourceBytes: 8, maxEntryBytes: 16 });
  const { cache, created } = state;
  retain(cache, 'small', new Uint8Array(4));
  const large = retain(cache, 'large', new Uint8Array(12));
  assert.equal(created[0].freed, true);
  assert.equal(cache.stats().entries, 1);
  const reused = cache.acquire({ sourceKey: 'large' });
  assert.equal(reused.entry.editor, large);
  cache.release(reused, true);
  assert.equal(cache.stats().opens, 2);
  retain(cache, 'too-large', new Uint8Array(17));
  assert.equal(large.freed, true);
  assert.equal(created.at(-1).freed, true);
  assert.equal(cache.stats().entries, 0);
  assert.equal(cache.stats().bypasses, 1);
  assert.throws(() => cache.acquire({ sourceKey: 'too-large' }), { code: 'PDF_SOURCE_CACHE_MISS' });
  assert.equal(state.peak, 1);
});

test('checkpoint growth updates the retained byte budget and drops revisions beyond the hard cap', () => {
  const { cache, created } = fixture({ sourceBytes: 8, maxEntryBytes: 16 });
  retain(cache, 'a', new Uint8Array(3));
  retain(cache, 'b', new Uint8Array(3));
  const large = cache.acquire({ sourceKey: 'b', resultSourceKey: 'c' }, { mutable: true });
  large.entry.editor.length = 12;
  cache.checkpoint(large);
  cache.release(large, true);
  assert.equal(created[0].freed, true);
  assert.equal(cache.stats().sourceBytes, 12);
  const huge = cache.acquire({ sourceKey: 'c', resultSourceKey: 'd' }, { mutable: true });
  huge.entry.editor.length = 17;
  cache.checkpoint(huge);
  cache.release(huge, true);
  assert.equal(created[1].freed, true);
  assert.equal(cache.stats().sourceBytes, 0);
});

test('inspection JSON has its own byte and entry budgets and is invalidated by mutation', () => {
  const { cache } = fixture({ inspectionBytes: 32, inspectionEntries: 2 });
  const first = cache.acquire({ sourceKey: 'a', bytes: new Uint8Array([1]) });
  let scans = 0;
  const scan = (value) => () => {
    scans++;
    return JSON.stringify(value);
  };
  cache.json(first.entry, 'one', scan({ a: 1 }));
  cache.json(first.entry, 'two', scan({ b: 2 }));
  cache.json(first.entry, 'one', scan({ a: 2 }));
  cache.json(first.entry, 'three', scan({ c: 3 }));
  assert.equal(first.entry.inspections.has('two'), false);
  cache.json(first.entry, 'oversize', scan({ text: 'cannot fit this JSON response' }));
  assert.equal(first.entry.inspections.has('oversize'), false);
  assert.ok(first.entry.inspectionBytes <= 32);
  cache.release(first, true);
  const edit = cache.acquire({ sourceKey: 'a', resultSourceKey: 'b' }, { mutable: true });
  cache.json(edit.entry, 'one', scan({ a: 3 }));
  assert.equal(scans, 5);
  cache.checkpoint(edit);
  assert.equal(edit.entry.inspectionBytes, 0);
  cache.release(edit, true);
  cache.clear();
});

test('clear, failed initialization and unkeyed compatibility requests dispose every native graph', () => {
  const state = fixture();
  const { cache, created } = state;
  retain(cache, 'a');
  retain(cache, 'b');
  cache.clear('a');
  assert.equal(created[0].freed, true);
  assert.equal(created[1].freed, false);
  cache.clear();
  assert.equal(created[1].freed, true);
  assert.throws(
    () =>
      cache.acquire({
        sourceKey: 'invalid-font',
        bytes: new Uint8Array([1]),
        fonts: [{ name: 'broken', bytes: new Uint8Array() }],
      }),
    /Invalid font/,
  );
  assert.equal(created[2].freed, true);
  const legacy = cache.acquire({ bytes: new Uint8Array([1]) });
  cache.release(legacy, true);
  assert.equal(created[3].freed, true);
  assert.equal(state.live, 0);
});
