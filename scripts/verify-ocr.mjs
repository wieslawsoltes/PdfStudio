#!/usr/bin/env node
/** Optional real OCR integration check. The first run downloads a language
 * model from Tesseract's default CDN; subsequent runs reuse the local cache.
 * It is deliberately separate from the ordinary offline unit-test command. */
import assert from 'node:assert/strict';
import { readFile, writeFile, mkdir } from 'node:fs/promises';
import { resolve, dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { performance } from 'node:perf_hooks';
import { createHash } from 'node:crypto';
import { createWorker } from 'tesseract.js';
import { createCanvas, loadImage, ImageData } from '@napi-rs/canvas';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const args = process.argv.slice(2);
const usage = `Usage: node scripts/verify-ocr.mjs [options]

  --reference-only        Recognize the authored reference without requiring the image engine.
  --language eng          Tesseract language (eng by default; fixture text is English).
  --scale <number>        OCR-only image scale, 1 to 3 (default: 2 for small fixtures).
  --psm <number>          Optional segmentation mode: 3, 4, 6, or 11.
  --cache-dir <path>      Model cache (default: tmp/ocr-cache).
  --lang-path <path/url>  Optional language-model mirror or local model directory.
  --engine-dir <path>     Generated web Wasm engine (default: dist/engine).
  --output <path>         JSON report (default: tmp/ocr-validation.json).
  --timeout-ms <number>   Overall deadline (default: 120000).

The full check recognizes the reference and the actual Wasm-rectified camera
fixture. First-run model loading requires network access unless cached or a
local --lang-path is supplied. No input image is uploaded to a service.`;
if (args.includes('--help')) {
  console.log(usage);
  process.exit(0);
}
const flags = new Set(['--reference-only']);
const valued = new Set([
  '--language',
  '--scale',
  '--psm',
  '--cache-dir',
  '--lang-path',
  '--engine-dir',
  '--output',
  '--timeout-ms',
]);
const options = {};
for (let i = 0; i < args.length; i++) {
  const arg = args[i];
  if (flags.has(arg)) {
    options[arg] = true;
    continue;
  }
  if (!valued.has(arg) || !args[i + 1] || args[i + 1].startsWith('--'))
    throw new Error(`Invalid argument ${arg}.\n${usage}`);
  options[arg] = args[++i];
}
const language = options['--language'] || 'eng';
if (!/^(eng|pol|deu|fra|spa|ita|por|nld)$/.test(language))
  throw new Error('Choose one of the application-supported OCR languages.');
const cacheDir = resolve(root, options['--cache-dir'] || 'tmp/ocr-cache');
const outputPath = resolve(root, options['--output'] || 'tmp/ocr-validation.json');
const engineDir = resolve(root, options['--engine-dir'] || 'dist/engine');
const timeoutMs = Number(options['--timeout-ms'] || 120000);
if (!Number.isFinite(timeoutMs) || timeoutMs < 1000 || timeoutMs > 600000)
  throw new Error('OCR deadline must be between 1000 and 600000 ms.');
const ocrScale = Number(options['--scale'] || 2);
if (!Number.isFinite(ocrScale) || ocrScale < 1 || ocrScale > 3)
  throw new Error('OCR scale must be between 1 and 3.');
const segmentationMode = options['--psm'] === undefined ? null : Number(options['--psm']);
if (segmentationMode !== null && ![3, 4, 6, 11].includes(segmentationMode))
  throw new Error('OCR segmentation mode must be 3, 4, 6, or 11.');
await mkdir(cacheDir, { recursive: true });
await mkdir(dirname(outputPath), { recursive: true });

const fixtureDir = join(root, 'tests/fixtures');
const expected = JSON.parse(await readFile(join(fixtureDir, 'scan-photo.expected.json'), 'utf8'));
const referencePath = join(fixtureDir, 'scan-reference.png');
const reference = await loadImage(referencePath);
const jobs = [
  {
    name: 'authored-reference',
    bytes: await readFile(referencePath),
    width: reference.width,
    height: reference.height,
  },
];
let detection = null;

if (!options['--reference-only']) {
  let engine;
  try {
    engine = await import(pathToFileURL(join(engineDir, 'pdf_studio_wasm.js')));
    engine.initSync({ module: await readFile(join(engineDir, 'pdf_studio_wasm_bg.wasm')) });
  } catch (error) {
    throw new Error(
      'Build the actual image engine first with npm run build:host, or pass --reference-only.',
      { cause: error },
    );
  }
  const photo = await loadImage(join(fixtureDir, 'scan-photo.png'));
  const input = createCanvas(photo.width, photo.height);
  input.getContext('2d').drawImage(photo, 0, 0);
  const rgba = new Uint8Array(
    input.getContext('2d').getImageData(0, 0, photo.width, photo.height).data,
  );
  detection = JSON.parse(engine.detect(rgba, photo.width, photo.height, '{}'));
  assert.ok(detection.quad, 'The camera fixture must have a detected page before OCR.');
  const processed = engine.process_image(
    rgba,
    photo.width,
    photo.height,
    JSON.stringify({
      quad: detection.quad,
      output_size: [reference.width, reference.height],
      adjustments: { illumination: 0.9, sharpness: 0.35, contrast: 1.04 },
    }),
  );
  try {
    const width = processed.width,
      height = processed.height;
    const output = createCanvas(width, height);
    output
      .getContext('2d')
      .putImageData(
        new ImageData(new Uint8ClampedArray(processed.take_pixels()), width, height),
        0,
        0,
      );
    jobs.push({
      name: 'rectified-camera-scan',
      bytes: output.toBuffer('image/png'),
      width,
      height,
    });
  } finally {
    processed.free();
  }
}

for (const job of jobs) {
  job.sourceWidth = job.width;
  job.sourceHeight = job.height;
  if (ocrScale === 1) continue;
  const width = Math.round(job.width * ocrScale),
    height = Math.round(job.height * ocrScale);
  if (width * height > 8_000_000)
    throw new Error('OCR validation preprocessing exceeds its 8 megapixel budget.');
  const canvas = createCanvas(width, height);
  const context = canvas.getContext('2d');
  context.imageSmoothingEnabled = true;
  context.imageSmoothingQuality = 'high';
  context.drawImage(await loadImage(job.bytes), 0, 0, width, height);
  job.bytes = canvas.toBuffer('image/png');
  job.width = width;
  job.height = height;
}

const normalize = (text) =>
  String(text)
    .normalize('NFKC')
    .toLocaleLowerCase('en')
    .replace(/[\u2010-\u2015]/g, '-')
    .replace(/\s+/g, ' ')
    .trim();
const report = {
  createdAt: new Date().toISOString(),
  tesseractVersion: JSON.parse(
    await readFile(join(root, 'node_modules/tesseract.js/package.json'), 'utf8'),
  ).version,
  nodeVersion: process.version,
  language,
  ocrScale,
  segmentationMode,
  modelSource:
    options['--lang-path'] ||
    `https://cdn.jsdelivr.net/npm/@tesseract.js-data/${language}/4.0.0_best_int/${language}.traineddata.gz`,
  cacheDirectory: cacheDir,
  detection,
  results: [],
  failures: [],
};
let worker;
let timer;
let timedOut = false;
const started = performance.now();
let lastStatus = '';
const deadline = new Promise((_, reject) => {
  timer = setTimeout(() => {
    timedOut = true;
    reject(new Error(`OCR verification exceeded ${timeoutMs} ms`));
  }, timeoutMs);
});

async function verify() {
  const setupStarted = performance.now();
  worker = await createWorker(language, 1, {
    cachePath: cacheDir,
    ...(options['--lang-path'] ? { langPath: options['--lang-path'] } : {}),
    logger: (status) => {
      if (status.status !== lastStatus) {
        lastStatus = status.status;
        console.log(`OCR: ${status.status}`);
      }
    },
    errorHandler: (error) => console.error(`OCR worker: ${String(error?.message || error)}`),
  });
  if (segmentationMode !== null)
    await worker.setParameters({ tessedit_pageseg_mode: String(segmentationMode) });
  report.setupMs = Math.round(performance.now() - setupStarted);
  for (const job of jobs) {
    const jobStarted = performance.now();
    // Match the browser adapter's explicit v7 output configuration and traverse
    // exactly the documented blocks → paragraphs → lines → words hierarchy.
    const { data } = await worker.recognize(job.bytes, {}, { text: true, blocks: true });
    const blocks = data.blocks || [];
    const paragraphs = blocks.flatMap((block) => block.paragraphs || []);
    const lines = paragraphs.flatMap((paragraph) => paragraph.lines || []);
    const words = lines.flatMap((line) => line.words || []);
    const normalizedWords = words.map((word) => ({
      text: word.text,
      confidence: word.confidence,
      x: word.bbox?.x0 / job.width,
      y: word.bbox?.y0 / job.height,
      width: (word.bbox?.x1 - word.bbox?.x0) / job.width,
      height: (word.bbox?.y1 - word.bbox?.y0) / job.height,
    }));
    const invalidWords = normalizedWords.filter(
      (word) =>
        !word.text?.trim() ||
        ![word.confidence, word.x, word.y, word.width, word.height].every(Number.isFinite) ||
        word.confidence < 0 ||
        word.confidence > 100 ||
        word.width <= 0 ||
        word.height <= 0 ||
        word.x < 0 ||
        word.y < 0 ||
        word.x + word.width > 1 + 1e-6 ||
        word.y + word.height > 1 + 1e-6,
    );
    const actualText = normalize(data.text);
    const phrases = expected.expected_text.map((text) => ({
      text,
      found: actualText.includes(normalize(text)),
    }));
    const result = {
      name: job.name,
      width: job.width,
      height: job.height,
      sourceWidth: job.sourceWidth,
      sourceHeight: job.sourceHeight,
      recognizeMs: Math.round(performance.now() - jobStarted),
      confidence: data.confidence,
      blockCount: blocks.length,
      paragraphCount: paragraphs.length,
      lineCount: lines.length,
      wordCount: words.length,
      invalidWordBoxes: invalidWords.length,
      expectedPhrases: phrases,
      text: data.text,
      words: normalizedWords,
    };
    report.results.push(result);
    console.log(
      `${job.name}: ${words.length} words, confidence ${data.confidence}, ${phrases.filter((p) => p.found).length}/${phrases.length} known phrases, ${result.recognizeMs} ms`,
    );
    if (words.length < 80)
      report.failures.push(
        `${job.name}: expected at least 80 word objects, received ${words.length}`,
      );
    if (invalidWords.length)
      report.failures.push(`${job.name}: ${invalidWords.length} invalid normalized word boxes`);
    if (language === 'eng' && phrases.filter((p) => p.found).length < 3)
      report.failures.push(`${job.name}: fewer than three of four known phrases were recognized`);
  }
}

try {
  await Promise.race([verify(), deadline]);
} catch (error) {
  report.failures.push(String(error?.message || error));
} finally {
  clearTimeout(timer);
  await worker?.terminate();
  report.totalMs = Math.round(performance.now() - started);
  report.passed = report.failures.length === 0 && report.results.length === jobs.length;
  try {
    report.cachedModelSha256 = createHash('sha256')
      .update(await readFile(join(cacheDir, `${language}.traineddata`)))
      .digest('hex');
  } catch {
    /* A failed download may legitimately leave no model in the cache. */
  }
  await writeFile(outputPath, JSON.stringify(report, null, 2) + '\n');
}
console.log(`OCR verification ${report.passed ? 'passed' : 'FAILED'}. Report: ${outputPath}`);
if (!report.passed) {
  for (const failure of report.failures) console.error(failure);
  process.exitCode = 1;
  // createWorker does not expose its thread until initialization completes. If
  // a model download stalls, the CLI deadline must also stop that pending thread.
  if (timedOut || !worker) process.exit(1);
}
