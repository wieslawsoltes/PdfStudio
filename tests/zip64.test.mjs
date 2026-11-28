import test from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { zipSync, strToU8 } from 'fflate';

// GHSA-px8p-9vwx-vf98: a ZIP64 size sentinel without its required extra field.
// Exercise the application import path in a killable subprocess: a regression
// in the parser must fail this test without freezing the test runner or CI.
test('project import rejects malformed ZIP64 before parsing metadata or saving assets', () => {
  const ordinary = zipSync({ 'document.json': strToU8('{}') });
  const originalView = new DataView(ordinary.buffer, ordinary.byteOffset, ordinary.byteLength);
  const end = ordinary.length - 22;
  const directory = originalView.getUint32(end + 16, true);
  const malformed = new Uint8Array(ordinary.length + 76);
  malformed.set(ordinary.subarray(0, end));
  malformed.set(ordinary.subarray(end), end + 76);
  const view = new DataView(malformed.buffer);

  // ZIP64 end record (56 bytes), locator (20 bytes), then the ordinary end record.
  view.setUint32(end, 0x06064b50, true);
  view.setUint32(end + 4, 44, true);
  view.setUint16(end + 12, 45, true);
  view.setUint16(end + 14, 45, true);
  view.setUint32(end + 24, 1, true);
  view.setUint32(end + 32, 1, true);
  view.setUint32(end + 40, end - directory, true);
  view.setUint32(end + 48, directory, true);
  view.setUint32(end + 56, 0x07064b50, true);
  view.setUint32(end + 64, end, true);
  view.setUint32(end + 72, 1, true);
  view.setUint16(end + 76 + 8, 0xffff, true);
  view.setUint16(end + 76 + 10, 0xffff, true);
  view.setUint32(end + 76 + 16, 0xffffffff, true);
  // No ZIP64 extra field is provided for this sentinel.
  view.setUint32(directory + 20, 0xffffffff, true);
  assert.equal(view.getUint16(directory + 30, true), 0);

  const moduleUrl = new URL('../web/lib/storage.js', import.meta.url).href;
  const script = `
    import assert from 'node:assert/strict';
    import { AssetStore } from ${JSON.stringify(moduleUrl)};
    const store = new AssetStore();
    const bytes = Buffer.from(process.argv[1], 'base64');
    await assert.rejects(store.unpack(new Blob([bytes])), error => error.code === 13);
    assert.equal(store.memory.size, 0);
    process.stdout.write('rejected malformed ZIP64');
  `;
  const result = spawnSync(
    process.execPath,
    ['--input-type=module', '--eval', script, Buffer.from(malformed).toString('base64')],
    { encoding: 'utf8', timeout: 3000, killSignal: 'SIGKILL', maxBuffer: 64 * 1024 },
  );
  assert.ifError(result.error);
  assert.equal(result.signal, null, 'Malformed project parser exceeded its bounded timeout.');
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout, 'rejected malformed ZIP64');
});
