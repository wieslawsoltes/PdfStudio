/** Compare the retained-session baseline and range-backed rendering on identical
 * PDFs. Run node scripts/benchmark-pdf-ranges.mjs --baseline-ref=56cad0a
 * Optional --iterations=3 --payload-mib=128 --pages=3000 --output=tmp/pdf-ranges.json
 * Every measured process warms PDF.js once. Timed work includes metadata import
 * and the first900px preview; File creation, IndexedDB, and native UI are excluded.
 */
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { execFileSync, spawn } from 'node:child_process';
import { readFile, writeFile, mkdir, mkdtemp, copyFile, rm } from 'node:fs/promises';
import { dirname, join, resolve } from 'node:path';
import { cpus } from 'node:os';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { PDFDocument, PDFName, PDFString, rgb } from 'pdf-lib';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const options = Object.fromEntries(
  process.argv.slice(2).map((value) => value.replace(/^--/, '').split('=')),
);
const prefix = 'PDF_RANGE_RESULT=';
const sourceFiles = [
  'pdf.js',
  'images.js',
  'pdf-range-source.js',
  'pdf-annotation-render.js',
  'pdf-annotations.js',
  'pdf-render-cache.js',
];
const numberOption = (name, fallback, minimum, maximum) => {
  const value = Number(options[name] || fallback);
  if (!Number.isSafeInteger(value) || value < minimum || value > maximum)
    throw new Error(`Invalid --${name}.`);
  return value;
};
const hash = (bytes) => createHash('sha256').update(bytes).digest('hex');

async function fixture({ pages, payloadMiB = 0, annotation = null }) {
  const pdf = await PDFDocument.create();
  pdf.setCreationDate(new Date('2020-01-01T00:00:00Z'));
  pdf.setModificationDate(new Date('2020-01-01T00:00:00Z'));
  for (let index = 0; index < pages; index++) {
    const page = pdf.addPage([612, 792]);
    page.drawRectangle({ x: 42, y: 100, width: 250, height: 90, color: rgb(1, 0, 0) });
    if (annotation) {
      const value =
        annotation === 'link'
          ? {
              Type: 'Annot',
              Subtype: 'Link',
              Rect: [350, 100, 400, 150],
              A: { S: 'URI', URI: PDFString.of('https://example.com/native-link') },
            }
          : {
              Type: 'Annot',
              Subtype: 'Square',
              Rect: [350, 100, 400, 150],
              C: [0, 0, 1],
              IC: [0, 0, 1],
              NM: PDFString.of(`review-${index}`),
            };
      page.node.set(
        PDFName.of('Annots'),
        pdf.context.obj([pdf.context.register(pdf.context.obj(value))]),
      );
    }
  }
  if (payloadMiB) {
    const payload = pdf.context.register(
      pdf.context.stream(new Uint8Array(payloadMiB * 1024 * 1024).fill(0xa5)),
    );
    pdf.catalog.set(PDFName.of('PreservedBinaryPayload'), payload);
  }
  return pdf.save();
}

async function child() {
  const { createCanvas, ImageData, DOMMatrix, Path2D } = await import('@napi-rs/canvas');
  Object.assign(globalThis, {
    ImageData,
    DOMMatrix,
    Path2D,
    document: {
      baseURI: pathToFileURL(`${options.temporary}/`).href,
      createElement(name) {
        assert.equal(name, 'canvas');
        return createCanvas(1, 1);
      },
    },
  });
  await import('pdfjs-dist/legacy/build/pdf.mjs');
  const directory =
    options.child === 'baseline'
      ? join(options.temporary, 'baseline/web/lib')
      : join(root, 'web/lib');
  const api = await import(pathToFileURL(join(directory, 'pdf.js')).href);
  const { AssetStore } = await import(pathToFileURL(join(directory, 'storage.js')).href);
  const warmAssets = new AssetStore();
  const warm = await api.importPdf(
    new File([await fixture({ pages: 1 })], 'Warm.pdf'),
    warmAssets,
    () => {},
    1,
    { lazy: true },
  );
  await api.renderPdfPagePreview(warm[0], warmAssets, 900);
  await api.clearPdfRenderCache(warmAssets);
  globalThis.gc?.();
  const file = new File([await readFile(options.fixture)], 'Measured.pdf', {
    type: 'application/pdf',
  });
  const assets = new AssetStore();
  const read = Blob.prototype.arrayBuffer;
  let blobReads = 0,
    blobReadBytes = 0;
  Blob.prototype.arrayBuffer = function () {
    blobReads++;
    blobReadBytes += this.size;
    return read.call(this);
  };
  const start = performance.now();
  const pages = await api.importPdf(file, assets, () => {}, Number(options.pages), { lazy: true });
  const importMs = performance.now() - start;
  const importBlobReads = blobReads,
    importBlobReadBytes = blobReadBytes;
  const preview = await api.renderPdfPagePreview(pages[0], assets, 900);
  const importAndPreviewMs = performance.now() - start;
  const pixel = (x, y) => {
    const offset =
      (Math.floor((1 - y / 792) * preview.height) * preview.width +
        Math.floor((x / 612) * preview.width)) *
      4;
    return [...preview.pixels.slice(offset, offset + 4)];
  };
  assert.deepEqual(pixel(100, 140), [255, 0, 0, 255]);
  assert.deepEqual(pixel(375, 125), [255, 255, 255, 255]);
  assert.equal(pages.length, Number(options.pages));
  const result = {
    mode: options.child,
    case: options.case,
    pages: pages.length,
    sourceBytes: file.size,
    importMs: Number(importMs.toFixed(2)),
    importAndPreviewMs: Number(importAndPreviewMs.toFixed(2)),
    importBlobReads,
    importBlobReadBytes,
    blobReads,
    blobReadBytes,
    preview: {
      width: preview.width,
      height: preview.height,
      contentPixel: pixel(100, 140),
      reviewPixel: pixel(375, 125),
    },
    importedReviews: pages.reduce((total, page) => total + page.annotations.length, 0),
    render: api.pdfRenderStatistics(assets),
  };
  Blob.prototype.arrayBuffer = read;
  await api.clearPdfRenderCache(assets);
  console.log(`${prefix}${JSON.stringify(result)}`);
}

async function run(mode, spec, path, temporary) {
  return new Promise((resolveRun, reject) => {
    const child = spawn(
      process.execPath,
      [
        '--expose-gc',
        fileURLToPath(import.meta.url),
        `--child=${mode}`,
        `--case=${spec.name}`,
        `--pages=${spec.pages}`,
        `--fixture=${path}`,
        `--temporary=${temporary}`,
      ],
      { cwd: root, stdio: ['ignore', 'pipe', 'inherit'] },
    );
    let output = '';
    child.stdout.on('data', (chunk) => {
      output += chunk;
    });
    child.on('error', reject);
    child.on('close', (code) => {
      if (code !== 0) return reject(new Error(`Benchmark child failed: ${code}\n${output}`));
      const line = output.split('\n').find((value) => value.startsWith(prefix));
      if (!line) return reject(new Error(`Benchmark result missing: ${output}`));
      resolveRun(JSON.parse(line.slice(prefix.length)));
    });
  });
}

async function main() {
  const iterations = numberOption('iterations', 3, 1, 10),
    payloadMiB = numberOption('payload-mib', 128, 1, 192),
    pages = numberOption('pages', 3000, 1, 10000),
    baselineCommit = execFileSync(
      'git',
      ['rev-parse', '--verify', `${options['baseline-ref'] || '56cad0a'}^{commit}`],
      { cwd: root, encoding: 'utf8' },
    ).trim();
  const specs = [
    { name: 'large-payload', pages: 1, payloadMiB },
    { name: 'large-payload-with-link', pages: 1, payloadMiB, annotation: 'link' },
    {
      name: 'reviewed-payload',
      pages: 1,
      payloadMiB: Math.min(payloadMiB, 32),
      annotation: 'review',
    },
    { name: 'page-metadata', pages, payloadMiB: 0 },
  ];
  await mkdir(join(root, 'tmp'), { recursive: true });
  const temporary = await mkdtemp(join(root, 'tmp/pdf-range-benchmark-'));
  try {
    await mkdir(join(temporary, 'vendor'));
    for (const name of ['pdf.mjs', 'pdf.worker.mjs'])
      await copyFile(
        join(root, 'node_modules/pdfjs-dist/build', name),
        join(temporary, 'vendor', name),
      );
    const files = execFileSync(
      'git',
      ['ls-tree', '-r', '--name-only', baselineCommit, '--', 'web/lib'],
      { cwd: root, encoding: 'utf8' },
    )
      .trim()
      .split('\n');
    for (const file of files) {
      const destination = join(temporary, 'baseline', file);
      await mkdir(dirname(destination), { recursive: true });
      await writeFile(
        destination,
        execFileSync('git', ['show', `${baselineCommit}:${file}`], {
          cwd: root,
          maxBuffer: 20 * 1024 * 1024,
        }),
      );
    }
    const fixtures = [],
      results = [];
    for (const spec of specs) {
      const bytes = await fixture(spec),
        path = join(temporary, `${spec.name}.pdf`);
      await writeFile(path, bytes);
      fixtures.push({ ...spec, sourceBytes: bytes.length, sha256: hash(bytes) });
      for (let iteration = 0; iteration < iterations; iteration++) {
        for (const mode of iteration % 2 ? ['range', 'baseline'] : ['baseline', 'range']) {
          const result = await run(mode, spec, path, temporary);
          results.push({ iteration: iteration + 1, ...result });
          console.error(
            `${spec.name} ${mode} ${iteration + 1}: ${result.importAndPreviewMs} ms, ${result.blobReadBytes} Blob bytes`,
          );
        }
      }
    }
    const currentSources = {};
    for (const name of sourceFiles)
      currentSources[`web/lib/${name}`] = hash(await readFile(join(root, 'web/lib', name)));
    const report = {
      benchmark: 'Range-backed PDF.js loading and managed review rendering',
      baselineCommit,
      createdAt: new Date().toISOString(),
      iterations,
      environment: {
        node: process.version,
        platform: process.platform,
        architecture: process.arch,
        cpu: cpus()[0]?.model,
        pdfjs: JSON.parse(
          await readFile(join(root, 'node_modules/pdfjs-dist/package.json'), 'utf8'),
        ).version,
      },
      method:
        'Each sample is a fresh process after one900px preview warmup. Paired samples receive identical immutable PDF bytes and alternate execution order. All imports use lazy:true. Timings include complete metadata/review import and first900px preview; source File creation, independent pixel assertions, IndexedDB and native UI are excluded. Blob.arrayBuffer is instrumented for actual requested bytes, including PDF-lib review parsing and renderer derivative reads. Payload is a reachable uncompressed binary stream, not scanned-image data. All first previews assert exact red page-content and white managed-review pixels. Small-vector page-metadata case isolates bounded metadata batching. Source hashes identify the measured current renderer modules.',
      currentSources,
      fixtures,
      results,
    };
    const output = resolve(root, options.output || 'tmp/pdf-range-performance.json');
    await mkdir(dirname(output), { recursive: true });
    await writeFile(output, `${JSON.stringify(report, null, 2)}\n`);
    console.log(`Saved ${output}`);
  } finally {
    await rm(temporary, { recursive: true, force: true });
  }
}

if (options.child) await child();
else await main();
