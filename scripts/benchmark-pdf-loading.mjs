/** Reproduce real PDF.js import work against an exact historical repository tree.
 * Run: node scripts/benchmark-pdf-loading.mjs --baseline-ref=cf0d1ad
 * Optional: --pages=100,500 --large-pages=2000 --output=tmp/pdf-loading-performance.json
 * Each workload runs in a fresh Node process with @napi-rs/canvas, after one warmup.
 * Timings describe this generated vector fixture and machine, not browser/UI latency.
 */
import { readFile, writeFile, mkdir, mkdtemp, copyFile, rm } from 'node:fs/promises';
import { spawn, execFileSync } from 'node:child_process';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { cpus } from 'node:os';
import { PDFDocument, rgb } from 'pdf-lib';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const options = Object.fromEntries(
  process.argv.slice(2).map((arg) => arg.replace(/^--/, '').split('=')),
);
const resultPrefix = 'PDF_LOADING_RESULT=';
async function fixture(count) {
  const pdf = await PDFDocument.create();
  pdf.setCreationDate(new Date('2020-01-01T00:00:00Z'));
  pdf.setModificationDate(new Date('2020-01-01T00:00:00Z'));
  for (let index = 0; index < count; index++) {
    const page = pdf.addPage([612, 792]);
    for (let shape = 0; shape < 5; shape++)
      page.drawRectangle({
        x: 30 + shape * 100,
        y: 100 + ((index + shape) % 6) * 80,
        width: 70,
        height: 65,
        color: rgb(shape / 5, (index % 7) / 7, 0.6),
      });
  }
  return await pdf.save();
}

async function child() {
  const { createCanvas, loadImage, ImageData, DOMMatrix, Path2D } = await import('@napi-rs/canvas');
  let readbacks = 0,
    readbackPixels = 0;
  const wrappedContexts = new WeakSet();
  Object.assign(globalThis, {
    ImageData,
    DOMMatrix,
    Path2D,
    createImageBitmap: async (blob) => loadImage(new Uint8Array(await blob.arrayBuffer())),
    document: {
      baseURI: pathToFileURL(`${options.temporary}/`).href,
      createElement(name) {
        if (name !== 'canvas') throw new Error(`Unexpected element: ${name}`);
        const canvas = createCanvas(1, 1),
          getContext = canvas.getContext.bind(canvas);
        canvas.getContext = (...args) => {
          const context = getContext(...args);
          if (context && !wrappedContexts.has(context)) {
            wrappedContexts.add(context);
            const getImageData = context.getImageData.bind(context);
            context.getImageData = (...region) => {
              readbacks++;
              readbackPixels += region[2] * region[3];
              return getImageData(...region);
            };
          }
          return context;
        };
        return canvas;
      },
    },
  });
  await import('pdfjs-dist/legacy/build/pdf.mjs');
  const library =
    options.child === 'baseline'
      ? join(options.temporary, 'baseline/web/lib')
      : join(root, 'web/lib');
  const api = await import(pathToFileURL(join(library, 'pdf.js')).href);
  const { AssetStore } = await import(pathToFileURL(join(library, 'storage.js')).href);
  const { decodeImage } = await import(pathToFileURL(join(library, 'images.js')).href);
  const lazy = options.child !== 'baseline';
  async function warm() {
    const assets = new AssetStore();
    const pages = await api.importPdf(
      new File([await fixture(1)], 'Warm.pdf'),
      assets,
      () => {},
      1,
      { lazy },
    );
    if (lazy) await api.renderPdfPagePreview(pages[0], assets, 1500);
    else await decodeImage(await assets.get(pages[0].sourceId), 1500);
    await api.clearPdfRenderCache?.(assets);
  }
  await warm();
  globalThis.gc?.();
  readbacks = readbackPixels = 0;
  const file = new File([await readFile(options.fixture)], 'Fixture.pdf', {
    type: 'application/pdf',
  });
  const assets = new AssetStore(),
    start = performance.now();
  const pages = await api.importPdf(file, assets, () => {}, Number(options.count), { lazy });
  const importMs = performance.now() - start,
    importReadbacks = readbacks,
    importReadbackPixels = readbackPixels;
  const preview = lazy
    ? await api.renderPdfPagePreview(pages[0], assets, 1500)
    : await decodeImage(await assets.get(pages[0].sourceId), 1500);
  const importAndFirstPreviewMs = performance.now() - start;
  const pngAssets = [...assets.memory.values()].filter((blob) => blob.type === 'image/png');
  const result = {
    mode: options.child,
    pages: pages.length,
    sourceBytes: file.size,
    importMs: Number(importMs.toFixed(2)),
    importAndFirstPreviewMs: Number(importAndFirstPreviewMs.toFixed(2)),
    firstPreview: { width: preview.width, height: preview.height },
    importRasterReadbacks: importReadbacks,
    importRasterReadbackPixels: importReadbackPixels,
    totalRasterReadbacks: readbacks,
    totalRasterReadbackPixels: readbackPixels,
    persistedAssets: assets.memory.size,
    persistedBytes: assets.memoryBytes,
    persistedPngAssets: pngAssets.length,
    persistedPngBytes: pngAssets.reduce((sum, blob) => sum + blob.size, 0),
    ...(api.pdfRenderStatistics ? { cache: api.pdfRenderStatistics(assets) } : {}),
  };
  await api.clearPdfRenderCache?.(assets);
  console.log(`${resultPrefix}${JSON.stringify(result)}`);
}

async function runWorkload(mode, count, fixturePath, temporary) {
  console.error(`Measuring ${mode}: ${count} letter-size vector pages…`);
  return new Promise((resolveRun, reject) => {
    const process = spawn(
      globalThis.process.execPath,
      [
        '--expose-gc',
        fileURLToPath(import.meta.url),
        `--child=${mode}`,
        `--count=${count}`,
        `--fixture=${fixturePath}`,
        `--temporary=${temporary}`,
      ],
      { cwd: root, stdio: ['ignore', 'pipe', 'inherit'] },
    );
    let output = '';
    process.stdout.on('data', (chunk) => {
      output += chunk;
    });
    process.on('error', reject);
    process.on('close', (code) => {
      if (code !== 0) return reject(new Error(`PDF benchmark exited with code ${code}: ${output}`));
      const line = output.split('\n').find((line) => line.startsWith(resultPrefix));
      if (!line) return reject(new Error(`Missing PDF benchmark result: ${output}`));
      const result = JSON.parse(line.slice(resultPrefix.length));
      console.error(
        `${mode} ${count}: ${result.importMs} ms import, ${result.importAndFirstPreviewMs} ms through first preview, ${result.persistedPngAssets} PNG assets`,
      );
      resolveRun(result);
    });
  });
}

async function main() {
  const baselineRef = options['baseline-ref'] || 'cf0d1ad';
  const counts = (options.pages || '100,500').split(',').map(Number);
  const largeCount = Number(options['large-pages'] || 2000);
  if (
    [...counts, largeCount].some(
      (count) => !Number.isSafeInteger(count) || count < 1 || count > 10000,
    )
  )
    throw new Error('Benchmark page counts must be between 1 and 10,000.');
  const outputPath = resolve(root, options.output || 'tmp/pdf-loading-performance.json');
  await mkdir(join(root, 'tmp'), { recursive: true });
  const temporary = await mkdtemp(join(root, 'tmp/pdf-loading-benchmark-'));
  try {
    await mkdir(join(temporary, 'vendor'));
    for (const name of ['pdf.mjs', 'pdf.worker.mjs'])
      await copyFile(
        join(root, 'node_modules/pdfjs-dist/build', name),
        join(temporary, 'vendor', name),
      );
    const baselineCommit = execFileSync(
      'git',
      ['rev-parse', '--verify', `${baselineRef}^{commit}`],
      { cwd: root, encoding: 'utf8' },
    ).trim();
    const files = execFileSync(
      'git',
      ['ls-tree', '-r', '--name-only', baselineCommit, '--', 'web/lib'],
      { cwd: root, encoding: 'utf8' },
    )
      .trim()
      .split('\n');
    for (const file of files) {
      const target = join(temporary, 'baseline', file);
      await mkdir(dirname(target), { recursive: true });
      await writeFile(
        target,
        execFileSync('git', ['show', `${baselineCommit}:${file}`], {
          cwd: root,
          maxBuffer: 20 * 1024 * 1024,
        }),
      );
    }
    const results = [];
    for (const count of counts) {
      const fixturePath = join(temporary, `fixture-${count}.pdf`);
      await writeFile(fixturePath, await fixture(count));
      for (const mode of ['baseline', 'lazy'])
        results.push(await runWorkload(mode, count, fixturePath, temporary));
    }
    const largeFixture = join(temporary, `fixture-${largeCount}.pdf`);
    await writeFile(largeFixture, await fixture(largeCount));
    results.push(await runWorkload('lazy', largeCount, largeFixture, temporary));
    const report = {
      benchmark: 'PDF.js native open and first 1500px preview',
      baselineCommit,
      createdAt: new Date().toISOString(),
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
        'One measured iteration per fresh process after a one-page warmup. Identical bytes for each paired workload. US Letter vector pages containing five colored rectangles; no annotations, fonts, scans, or OCR. Baseline imports every page at 200 dpi and encodes PNG; lazy imports metadata then renders only page one at maxSide=1500. No absolute timing assertions or claim of end-to-end browser latency. Raster readbacks are counted on real canvas getImageData calls. Persisted asset counts/bytes are actual AssetStore writes using the in-memory backend; IndexedDB time is excluded.',
      results,
    };
    await mkdir(dirname(outputPath), { recursive: true });
    await writeFile(outputPath, `${JSON.stringify(report, null, 2)}\n`);
    console.log(`Saved ${outputPath}`);
  } finally {
    await rm(temporary, { recursive: true, force: true });
  }
}

if (options.child) await child();
else await main();
