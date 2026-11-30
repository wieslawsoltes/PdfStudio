#!/usr/bin/env node
// Actual Chromium IndexedDB, lazy composed Blobs, reload, range reads and ZIP
// roundtrip. The byte fixture isolates storage; it does not decode a PDF page.
import { build } from 'esbuild';
import { mkdir, mkdtemp, writeFile, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createHash } from 'node:crypto';
import { open, assert } from '../FerroUI/scripts/browser/harness.mjs';

const site = await mkdtemp(join(tmpdir(), 'pdf-studio-asset-revisions-')),
  report = {
    passed: false,
    fixture:
      'Opaque deterministic binary asset; real browser IndexedDB; one 16 MiB original and eight 4 KiB edits',
    timingScope:
      'AssetStore persistence after checkpoint bytes are available; excludes full-checkpoint construction and independent byte validation',
    storageScope:
      'Actual stored Blob payload sizes and encoded revision metadata; filesystem allocation, browser metadata and compression are not measured',
  };
let page;
try {
  await build({
    entryPoints: [resolve('tests/fixtures/asset-revisions-browser.js')],
    bundle: true,
    format: 'esm',
    platform: 'browser',
    outfile: join(site, 'fixture.js'),
    logLevel: 'silent',
  });
  await writeFile(
    join(site, 'index.html'),
    '<!doctype html><title>Asset revision verification</title><script type="module" src="fixture.js"></script>',
  );
  page = await open(site);
  await page.waitFor('globalThis.assetRevisionFixture');
  report.browser = (await page.browser()).product;
  report.sourceHashes = Object.fromEntries(
    await Promise.all(
      [
        'web/lib/storage.js',
        'web/lib/asset-revisions.js',
        'web/lib/project-archive.js',
        'web/lib/project-database.js',
      ].map(async (path) => [
        path,
        createHash('sha256')
          .update(await readFile(path))
          .digest('hex'),
      ]),
    ),
  );
  report.measurement = await page.evaluate('assetRevisionFixture.benchmark()');
  const instance = await page.evaluate('assetRevisionFixture.instance');
  await page.send('Page.reload');
  await page.waitFor(
    `globalThis.assetRevisionFixture && assetRevisionFixture.instance !== ${JSON.stringify(instance)}`,
  );
  report.readback = await page.evaluate(
    `assetRevisionFixture.reopen(${JSON.stringify(report.measurement)})`,
  );
  assert(page.errors.length === 0, `Browser errors: ${page.errors.join('\n')}`);
  assert(report.readback.passed, 'Reload/archive verification did not pass');
  report.passed = true;
  console.log(JSON.stringify(report, null, 2));
  console.log('Real browser asset-revision verification passed.');
} finally {
  await mkdir('tmp', { recursive: true });
  await writeFile('tmp/asset-storage-performance.json', `${JSON.stringify(report, null, 2)}\n`);
  if (page) await page.close();
  await rm(site, { recursive: true, force: true });
}
