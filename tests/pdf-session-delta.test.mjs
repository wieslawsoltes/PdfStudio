import test from 'node:test';
import assert from 'node:assert/strict';
import { PdfSessionCache } from '../web/lib/pdf-session-cache.js';

function fixture() {
  const created = [],
    artifacts = [];
  const cache = new PdfSessionCache({
    create(bytes) {
      const editor = {
        original: bytes.slice(),
        font: null,
        revision: null,
        freed: false,
        setFont(font) {
          this.font = font.slice();
        },
        registerFontFace() {},
        saveCheckpointDelta() {
          const revision = this.revision,
            artifact = {
              freed: false,
              kind: () => revision.kind,
              baseLength: () => revision.baseLength,
              length: () => revision.length,
              takeBytes: () => revision.bytes,
              free() {
                assert.equal(this.freed, false);
                this.freed = true;
              },
            };
          artifacts.push(artifact);
          return artifact;
        },
        free() {
          assert.equal(this.freed, false);
          this.freed = true;
        },
      };
      created.push(editor);
      return editor;
    },
  });
  const initial = cache.acquire({
    sourceKey: 'base',
    bytes: new Uint8Array([1, 2, 3]),
    font: new Uint8Array([7, 8]),
    fontConfigurationKey: 'fonts-v1',
  });
  cache.release(initial, true);
  return { cache, created, artifacts };
}

function append(cache, sourceKey, resultSourceKey, bytes, baseLength) {
  const lease = cache.acquire(
    { sourceKey, resultSourceKey, fontConfigurationKey: 'fonts-v1', fontConfigurationOnly: true },
    { mutable: true },
  );
  lease.entry.editor.revision = {
    kind: bytes.length ? 'append' : 'unchanged',
    baseLength,
    length: baseLength + bytes.length,
    bytes,
  };
  const revision = cache.checkpointDelta(lease),
    response = structuredClone(revision, { transfer: [revision.bytes.buffer] });
  cache.release(lease, true);
  return response;
}

test('successive worker deltas transfer only suffixes and preserve exact immutable source checks', () => {
  const { cache, created, artifacts } = fixture();
  assert.deepEqual(
    append(cache, 'base', 'first', new Uint8Array([4, 5]), 3).bytes,
    new Uint8Array([4, 5]),
  );
  append(cache, 'first', 'second', new Uint8Array([6]), 5);
  append(cache, 'second', 'alias', new Uint8Array(), 6);
  const current = cache.acquire({
    sourceKey: 'alias',
    bytes: new Uint8Array([1, 2, 3, 4, 5, 6]),
    fontConfigurationKey: 'fonts-v1',
    fontConfigurationOnly: true,
  });
  assert.equal(current.entry.editor, created[0]);
  assert.equal(current.entry.snapshot.segments, 3);
  cache.release(current, true);
  assert.throws(
    () => cache.acquire({ sourceKey: 'alias', bytes: new Uint8Array([1, 2, 3, 99, 5, 6]) }),
    { code: 'PDF_SOURCE_KEY_MISMATCH' },
  );
  assert.throws(() => cache.acquire({ sourceKey: 'base' }), { code: 'PDF_SOURCE_CACHE_MISS' });
  const stats = cache.stats();
  assert.equal(stats.opens, 1);
  assert.equal(stats.fontRegistrations, 1);
  assert.equal(stats.sourceMaterializations, 0);
  assert.equal(stats.incrementalCheckpoints, 2);
  assert.equal(stats.unchangedCheckpoints, 1);
  assert.equal(stats.checkpointPayloadBytes, 3);
  assert.equal(stats.checkpointDocumentBytes, 17);
  assert.ok(artifacts.every((artifact) => artifact.freed));
  cache.clear();
});

test('font configuration changes materialize a segmented source only when a reopen is necessary', () => {
  const { cache, created } = fixture();
  append(cache, 'base', 'edited', new Uint8Array([4, 5]), 3);
  assert.throws(
    () =>
      cache.acquire({
        sourceKey: 'edited',
        fontConfigurationKey: 'fonts-v2',
        fontConfigurationOnly: true,
      }),
    { code: 'PDF_FONT_CACHE_MISS' },
  );
  assert.equal(created[0].freed, false, 'a font probe cannot consume the cached document');
  const changed = cache.acquire({
    sourceKey: 'edited',
    fontConfigurationKey: 'fonts-v2',
    font: new Uint8Array([9]),
  });
  assert.equal(created[0].freed, true);
  assert.deepEqual(changed.entry.editor.original, new Uint8Array([1, 2, 3, 4, 5]));
  assert.deepEqual(changed.entry.editor.font, new Uint8Array([9]));
  cache.release(changed, true);
  const probe = cache.acquire({
    sourceKey: 'edited',
    fontConfigurationKey: 'fonts-v2',
    fontConfigurationOnly: true,
  });
  cache.release(probe, true);
  assert.equal(cache.stats().sourceMaterializations, 1);
  assert.equal(cache.stats().sourceMaterializedBytes, 5);
  cache.clear();
});

test('serialization-only leases preserve resident fonts without materializing the segmented source', () => {
  const { cache, created } = fixture();
  append(cache, 'base', 'edited', new Uint8Array([4, 5]), 3);
  const compact = cache.acquire({ sourceKey: 'edited' }, { preserveFonts: true });
  assert.equal(compact.entry.editor, created[0]);
  assert.equal(compact.entry.fontConfigurationKey, 'fonts-v1');
  cache.release(compact, true);
  const next = cache.acquire({
    sourceKey: 'edited',
    fontConfigurationKey: 'fonts-v1',
    fontConfigurationOnly: true,
  });
  assert.equal(next.entry.editor, created[0]);
  cache.release(next, true);
  assert.equal(cache.stats().sourceMaterializations, 0);
  assert.equal(cache.stats().opens, 1);
  assert.equal(cache.stats().fontRegistrations, 1);
  cache.clear();
});

test('font identities reject changed supplied bytes without consuming a reusable session', () => {
  const { cache, created } = fixture();
  assert.throws(
    () =>
      cache.acquire({
        sourceKey: 'base',
        fontConfigurationKey: 'fonts-v1',
        font: new Uint8Array([99]),
      }),
    { code: 'PDF_FONT_KEY_MISMATCH' },
  );
  const original = cache.acquire({
    sourceKey: 'base',
    fontConfigurationKey: 'fonts-v1',
    fontConfigurationOnly: true,
  });
  assert.equal(original.entry.editor, created[0]);
  cache.release(original, true);
  cache.clear();
});

test('an invalid delta frees its binary artifact and never publishes the partially advanced editor', () => {
  const { cache, created, artifacts } = fixture(),
    lease = cache.acquire(
      {
        sourceKey: 'base',
        resultSourceKey: 'failed',
        fontConfigurationKey: 'fonts-v1',
        fontConfigurationOnly: true,
      },
      { mutable: true },
    );
  lease.entry.editor.revision = {
    kind: 'append',
    baseLength: 2,
    length: 3,
    bytes: new Uint8Array([8]),
  };
  assert.throws(() => cache.checkpointDelta(lease), { code: 'PDF_CHECKPOINT_INVALID' });
  cache.release(lease, false);
  assert.equal(artifacts[0].freed, true);
  assert.equal(created[0].freed, true);
  assert.equal(cache.stats().entries, 0);
  assert.throws(() => cache.acquire({ sourceKey: 'failed' }), { code: 'PDF_SOURCE_CACHE_MISS' });
});
