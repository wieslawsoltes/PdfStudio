#!/usr/bin/env node
import { spawnSync } from 'node:child_process';

// Each suite owns an isolated browser/profile. Run all of them so a failure in
// an existing workflow does not hide diagnostics for a newly integrated tool.
const suites = [
  'tests/browser-project-lifecycle.mjs',
  'tests/browser-workflows.mjs',
  'tests/browser-guidance.mjs',
  'tests/browser-asset-revisions.mjs',
  'tests/browser-pdf-performance.mjs',
  'tests/browser-document-tools.mjs',
  'tests/browser-smoke.mjs',
  'tests/browser-scroll.mjs',
  'tests/browser-storage.mjs',
  'tests/browser-objects.mjs',
  'tests/browser-object-selection.mjs',
];
const failures = [];
for (const suite of suites) {
  console.log(`\nBrowser suite: ${suite}`);
  const result = spawnSync(process.execPath, [suite, ...process.argv.slice(2)], {
    cwd: new URL('..', import.meta.url),
    stdio: 'inherit',
  });
  if (result.error || result.status !== 0) {
    failures.push(suite);
    if (result.error) console.error(result.error.message);
    if (result.signal) console.error(`${suite} terminated by ${result.signal}`);
  }
}
if (failures.length) {
  console.error(
    `Browser verification failed in ${failures.length} suite(s):\n${failures.join('\n')}`,
  );
  process.exitCode = 1;
} else {
  console.log(`All ${suites.length} native browser suites passed.`);
}
