#!/usr/bin/env node
import { build } from 'esbuild';
import { mkdir, cp, copyFile, readFile, writeFile, readdir } from 'node:fs/promises';
import { resolve, dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { spawnSync } from 'node:child_process';
import { storageConfigurationFromEnvironment } from '../web/lib/storage-config.js';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const args = process.argv.slice(2),
  outArg = args.indexOf('--out');
const out = resolve(root, outArg >= 0 ? args[outArg + 1] : 'dist');
await mkdir(out, { recursive: true });
await writeFile(
  join(out, 'storage-config.json'),
  JSON.stringify(
    { version: 1, providers: storageConfigurationFromEnvironment(process.env) },
    null,
    2,
  ),
);
await mkdir(join(out, 'engine'), { recursive: true });
await copyFile(
  join(root, 'web/lib/storage-providers/oauth-callback.html'),
  join(out, 'oauth-callback.html'),
);
function run(command, args) {
  const child = spawnSync(command, args, {
    cwd: root,
    stdio: 'inherit',
    env: { ...process.env, CARGO_BUILD_JOBS: process.env.CARGO_BUILD_JOBS || '1' },
  });
  if (child.status !== 0) throw new Error(`${command} exited with ${child.status ?? child.error}`);
}
if (!args.includes('--skip-engine')) {
  run('cargo', [
    'build',
    '--locked',
    '-p',
    'pdf-studio-wasm',
    '--target',
    'wasm32-unknown-unknown',
    '--release',
  ]);
  run('wasm-bindgen', [
    '--target',
    'web',
    '--out-dir',
    join(out, 'engine'),
    join(
      process.env.CARGO_TARGET_DIR || join(root, 'target'),
      'wasm32-unknown-unknown/release/pdf_studio_wasm.wasm',
    ),
  ]);
}
await build({
  entryPoints: [join(root, 'web/host.js')],
  outfile: join(out, 'host.js'),
  bundle: true,
  format: 'esm',
  platform: 'browser',
  target: ['es2022'],
  minify: true,
  sourcemap: true,
  legalComments: 'linked',
});
await build({
  entryPoints: [join(root, 'web/processing-worker.js')],
  outfile: join(out, 'processing-worker.js'),
  bundle: true,
  format: 'esm',
  platform: 'browser',
  target: ['es2022'],
  minify: true,
  sourcemap: true,
  external: ['./engine/*'],
});
const vendor = join(out, 'vendor');
await mkdir(vendor, { recursive: true });
for (const file of ['pdf.mjs', 'pdf.worker.mjs'])
  await copyFile(join(root, 'node_modules/pdfjs-dist/build', file), join(vendor, file));
for (const [source, dest] of [
  ['cmaps', 'cmaps'],
  ['standard_fonts', 'standard_fonts'],
  ['wasm', 'pdfjs-wasm'],
])
  await cp(join(root, 'node_modules/pdfjs-dist', source), join(vendor, dest), { recursive: true });
await copyFile(
  join(root, 'node_modules/tesseract.js/dist/worker.min.js'),
  join(vendor, 'tesseract-worker.min.js'),
);
const core = join(vendor, 'tesseract-core');
await mkdir(core, { recursive: true });
for (const name of await readdir(join(root, 'node_modules/tesseract.js-core')))
  if (/\.wasm(\.js)?$/.test(name))
    await copyFile(join(root, 'node_modules/tesseract.js-core', name), join(core, name));
await copyFile(
  join(root, 'crates/pdf-studio-document/assets/DejaVuSans.ttf'),
  join(vendor, 'DejaVuSans.ttf'),
);
const licenses = join(vendor, 'licenses');
await mkdir(licenses, { recursive: true });
await copyFile(join(root, 'vendor/lopdf/LICENSE'), join(licenses, 'lopdf-LICENSE'));
await copyFile(
  join(root, 'vendor/lopdf/PDF-STUDIO-PATCHES.md'),
  join(licenses, 'lopdf-PDF-STUDIO-PATCHES.md'),
);
await copyFile(
  join(root, 'crates/pdf-studio-docusign/api/LICENSE-DOCUSIGN'),
  join(licenses, 'DocuSign-OpenAPI-LICENSE'),
);
await copyFile(
  join(root, 'crates/pdf-studio-document/assets/FONT-LICENSE.txt'),
  join(licenses, 'DejaVuSans.txt'),
);
await copyFile(
  join(root, 'crates/pdf-studio-pdf/assets/standard-fonts-LICENSE.md'),
  join(licenses, 'pdf-standard-font-metrics.txt'),
);
for (const packageName of [
  'pdf-lib',
  '@pdf-lib/fontkit',
  'pdfjs-dist',
  'fflate',
  'tesseract.js',
  'tesseract.js-core',
]) {
  const folder = join(root, 'node_modules', packageName);
  for (const name of await readdir(folder))
    if (/^(LICENSE|NOTICE)(\.|$)/i.test(name))
      await copyFile(
        join(folder, name),
        join(licenses, `${packageName.replace('/', '-')}-${name}`),
      );
}
for (const name of ['LICENSE', 'NOTICE.md']) {
  try {
    await copyFile(join(root, 'FerroUI', name), join(licenses, `FerroUI-${name}`));
  } catch {}
}
await mkdir(join(out, 'samples'), { recursive: true });
await copyFile(join(root, 'tests/fixtures/scan-photo.png'), join(out, 'samples/scan-photo.png'));
await writeFile(join(out, '.nojekyll'), '');
await copyFile(join(root, 'LICENSE'), join(out, 'LICENSE.txt'));
function revision(directory) {
  const result = spawnSync('git', ['-C', directory, 'rev-parse', 'HEAD'], { encoding: 'utf8' });
  return result.status === 0 ? result.stdout.trim() : null;
}
const packageInfo = JSON.parse(await readFile(join(root, 'package.json'), 'utf8'));
await writeFile(
  join(out, 'build-info.json'),
  JSON.stringify(
    {
      application: 'Pdf Studio',
      version: packageInfo.version,
      source: 'https://github.com/wieslawsoltes/PdfStudio',
      commit: process.env.GITHUB_SHA || revision(root),
      ferroUI: revision(join(root, 'FerroUI')),
      builtAt: new Date().toISOString(),
    },
    null,
    2,
  ),
);
console.log(`Pdf Studio browser adapters and imaging engine assembled in ${out}`);
