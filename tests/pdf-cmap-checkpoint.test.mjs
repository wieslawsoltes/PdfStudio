import test from 'node:test';
import assert from 'node:assert/strict';
import { preservesPreparedCMaps } from '../web/lib/pdf-cmap-checkpoint.js';
import { PdfSessionCache } from '../web/lib/pdf-session-cache.js';

test('ordinary edits retain prepared maps but foreign, promoted, and unknown resource paths invalidate them', () => {
  assert.equal(
    preservesPreparedCMaps({
      commands: [
        { type: 'replace_text_run' },
        { type: 'edit_objects', edit: { type: 'transform' } },
        { type: 'form_workflow', command: { type: 'import_values' } },
      ],
      imageBytes: new Uint8Array([1]),
      formDataBytes: new Uint8Array([2]),
    }),
    true,
  );
  for (const request of [
    { clipboardBytes: new Uint8Array() },
    { foreignResourceBytes: new Uint8Array([1]) },
    { commands: [{ type: 'edit_objects', edit: { type: 'promote_inline_image' } }] },
    { commands: [{ type: 'future_command' }] },
    { commands: [{ type: 'production', command: { type: 'future_resource_import' } }] },
    { commands: [{ type: 'edit_objects', edit: { type: 'future_object_import' } }] },
    { commands: [{ type: 'toString' }] },
    { commands: [null] },
    { commands: '[]' },
  ])
    assert.equal(preservesPreparedCMaps(request), false);
});

test('checkpoint retention never changes a failed CMap preparation into success', () => {
  const cache = new PdfSessionCache({
    create: () => ({
      saveCheckpoint: () => new Uint8Array([1, 2, 3]),
      free() {},
    }),
  });
  for (const [prepared, preserve, expected] of [
    [true, true, true],
    [false, true, false],
    [true, false, false],
  ]) {
    const lease = cache.acquire({ bytes: new Uint8Array([1, 2, 3]) }, { mutable: true });
    lease.entry.cmapsPrepared = prepared;
    cache.checkpoint(lease, { preservePreparedCMaps: preserve });
    assert.equal(lease.entry.cmapsPrepared, expected);
    cache.release(lease, true);
  }
});
