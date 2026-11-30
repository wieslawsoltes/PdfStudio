/** Actual Tesseract7 OCR, language reuse and immutable-source caching.
 * node scripts/benchmark-ocr.mjs --languages=/path/to/eng-and-pol-traineddata-gz
 * Optional --baseline-ref=56cad0a --output=tmp/ocr-performance.json
 * Language files use the normal quality-oriented best_int models. No accuracy
 * parameter or model is changed. The Node adapter encodes the exact canvas PNG
 * accepted by the browser adapter; browser-specific encoding and transfer costs
 * are excluded from this Node measurement.
 */
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { readFile, writeFile, mkdir, mkdtemp, rm } from 'node:fs/promises';
import { dirname, resolve, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { createCanvas, ImageData, loadImage } from '@napi-rs/canvas';
import { createWorker } from 'tesseract.js';
import { OcrEngine } from '../web/lib/ocr.js';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const options = Object.fromEntries(
  process.argv.slice(2).map((value) => value.replace(/^--/, '').split('=')),
);
const languagePath = resolve(options.languages || '/tmp/pdfstudio-ocr-language-data');
const hash = (value) => createHash('sha256').update(value).digest('hex');
Object.assign(globalThis, {
  ImageData,
  document: { baseURI: 'https://example.com/', createElement: () => createCanvas(1, 1) },
});
const models = {};
for (const language of ['eng', 'pol'])
  models[language] = hash(await readFile(join(languagePath, `${language}.traineddata.gz`)));

function fixture(width = 1600, height = 600) {
  const canvas = createCanvas(width, height),
    context = canvas.getContext('2d');
  context.fillStyle = '#fff';
  context.fillRect(0, 0, width, height);
  context.fillStyle = '#000';
  context.font = '52px DejaVu Sans';
  context.fillText('PDF STUDIO', 60, 110);
  context.font = '40px DejaVu Sans';
  context.fillText('Immutable source cache 12345', 60, 190);
  context.fillText('Quality preserved', 60, 270);
  return canvas;
}
function bitmap(canvas) {
  return {
    width: canvas.width,
    height: canvas.height,
    pixels: canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data,
  };
}
function opaqueBmp(image) {
  const { width, height, pixels } = image;
  const stride = (width * 3 + 3) & ~3,
    size = 54 + stride * height;
  const data = new Uint8Array(size),
    view = new DataView(data.buffer);
  data[0] = 66;
  data[1] = 77;
  view.setUint32(2, size, true);
  view.setUint32(10, 54, true);
  view.setUint32(14, 40, true);
  view.setInt32(18, width, true);
  view.setInt32(22, height, true);
  view.setUint16(26, 1, true);
  view.setUint16(28, 24, true);
  view.setUint32(34, stride * height, true);
  for (let y = 0; y < height; y++) {
    let target = 54 + (height - y - 1) * stride;
    for (let source = y * width * 4, end = source + width * 4; source < end; source += 4) {
      if (pixels[source + 3] !== 255) throw new Error('The BMP experiment requires opaque input.');
      data[target++] = pixels[source + 2];
      data[target++] = pixels[source + 1];
      data[target++] = pixels[source];
    }
  }
  return data;
}
function cleanOutput(result) {
  return { text: result.text, words: result.words };
}
async function worker(language, logger = () => {}) {
  return createWorker(language, 1, {
    langPath: languagePath,
    cachePath: languagePath,
    cacheMethod: 'readOnly',
    logger,
  });
}
async function measureEngine(Engine, mode, image) {
  let workerStarts = 0,
    languageChanges = 0,
    sourceLoads = 0;
  const engine = new Engine(null, async (language, oem, options) => {
    assert.equal(oem, 1);
    workerStarts++;
    const native = await worker(language, options.logger);
    return {
      recognize: (canvas, options, output) =>
        native.recognize(canvas.toBuffer('image/png'), options, output),
      reinitialize: async (...args) => {
        languageChanges++;
        return native.reinitialize(...args);
      },
      terminate: () => native.terminate(),
    };
  });
  const results = [];
  try {
    for (const [key, language] of [
      ['page-a', 'eng'],
      ['page-a', 'eng'],
      ['page-a', 'pol'],
      ['page-b', 'eng'],
    ]) {
      const start = performance.now();
      let result;
      if (mode === 'cached')
        result = await engine.recognizeSource(
          key,
          async () => {
            sourceLoads++;
            return image;
          },
          language,
        );
      else {
        sourceLoads++;
        result = await engine.recognize(image, language);
      }
      const elapsed = performance.now() - start;
      assert.match(result.text, /PDF STUDIO/);
      assert.match(result.text, /12345/);
      assert.ok(result.words.length > 5);
      assert.ok(
        result.words.every(
          (word) =>
            word.x >= 0 && word.y >= 0 && word.x + word.width <= 1 && word.y + word.height <= 1,
        ),
      );
      results.push({
        key,
        language,
        milliseconds: Number(elapsed.toFixed(2)),
        result: cleanOutput(result),
      });
    }
    return {
      mode,
      workerStarts,
      languageChanges,
      sourceLoads,
      ...(engine.snapshot ? { cache: engine.snapshot() } : {}),
      results,
    };
  } finally {
    await engine.close();
  }
}

await mkdir(join(root, 'tmp'), { recursive: true });
const temporary = await mkdtemp(join(root, 'tmp/ocr-benchmark-'));
try {
  const baselineCommit = execFileSync(
    'git',
    ['rev-parse', '--verify', `${options['baseline-ref'] || '56cad0a'}^{commit}`],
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
    const destination = join(temporary, file);
    await mkdir(dirname(destination), { recursive: true });
    await writeFile(
      destination,
      execFileSync('git', ['show', `${baselineCommit}:${file}`], {
        cwd: root,
        maxBuffer: 20 * 1024 * 1024,
      }),
    );
  }
  const { OcrEngine: BaselineEngine } = await import(
    pathToFileURL(join(temporary, 'web/lib/ocr.js')).href
  );
  const canvas = fixture(),
    image = bitmap(canvas);
  const baseline = await measureEngine(BaselineEngine, 'baseline', image);
  const cached = await measureEngine(OcrEngine, 'cached', image);
  assert.deepEqual(
    cached.results.map((entry) => entry.result),
    baseline.results.map((entry) => entry.result),
  );
  assert.equal(cached.workerStarts, 1);
  assert.equal(cached.languageChanges, 2);
  assert.equal(cached.sourceLoads, 3);
  assert.equal(baseline.workerStarts, 3);
  assert.equal(baseline.sourceLoads, 4);
  console.error(
    `Repeated identical page: ${baseline.results[1].milliseconds}ms -> ${cached.results[1].milliseconds}ms; language workers ${baseline.workerStarts} -> ${cached.workerStarts}`,
  );

  const scan = fixture(2600, 1800),
    input = bitmap(scan),
    encoding = [];
  const native = await worker('eng');
  try {
    let reference;
    for (let iteration = 0; iteration < 3; iteration++) {
      for (const format of iteration % 2 ? ['bmp', 'png'] : ['png', 'bmp']) {
        const start = performance.now();
        const bytes = format === 'png' ? scan.toBuffer('image/png') : opaqueBmp(input);
        const encoded = performance.now();
        const { data } = await native.recognize(bytes, {}, { text: true, blocks: true });
        const completed = performance.now();
        const comparable = {
          text: data.text,
          words: data.blocks.flatMap((block) =>
            block.paragraphs.flatMap((paragraph) =>
              paragraph.lines.flatMap((line) =>
                line.words.map((word) => ({
                  text: word.text,
                  confidence: word.confidence,
                  bbox: word.bbox,
                })),
              ),
            ),
          ),
        };
        reference ||= comparable;
        assert.deepEqual(comparable, reference);
        if (!iteration) {
          try {
            const decoded = await loadImage(bytes),
              check = createCanvas(input.width, input.height);
            check.getContext('2d').drawImage(decoded, 0, 0);
            assert.deepEqual(
              check.getContext('2d').getImageData(0, 0, input.width, input.height).data,
              input.pixels,
            );
          } catch (error) {
            if (
              format !== 'bmp' ||
              !/unsupported|Unsupported|Invalid|decode|Decode/.test(error.message)
            )
              throw error;
          }
        }
        encoding.push({
          iteration: iteration + 1,
          format,
          bytes: bytes.length,
          encodeMs: Number((encoded - start).toFixed(2)),
          totalMs: Number((completed - start).toFixed(2)),
          output: comparable,
        });
        console.error(
          `OCR input ${format}: ${encoding.at(-1).encodeMs}ms encoding, ${encoding.at(-1).totalMs}ms total`,
        );
      }
    }
  } finally {
    await native.terminate();
  }
  const report = {
    benchmark:
      'Actual Tesseract OCR worker reuse, source-result cache, and lossless input experiment',
    baselineCommit,
    createdAt: new Date().toISOString(),
    node: process.version,
    tesseract: JSON.parse(
      await readFile(join(root, 'node_modules/tesseract.js/package.json'), 'utf8'),
    ).version,
    languageModels: models,
    method:
      'Quality-oriented default best_int English and Polish models loaded from local downloaded gzip files. OEM1 remains unchanged. Deterministic rendered text fixtures use exact canvas pixels. Node worker adapter encodes PNG as the browser adapter does; browser-specific PNG encoding and transfer costs are not included. All cached/reinitialized OCR text, word confidence and normalized boxes are exactly compared with historical engine output. BMP is an experimental alternative only: opaque RGB pixels, same text/confidence/boxes required, and timing includes Node input encoding plus recognition. These observations are not absolute latency promises.',
    currentSources: Object.fromEntries(
      await Promise.all(
        ['ocr.js', 'ocr-result-cache.js', 'images.js'].map(async (name) => [
          `web/lib/${name}`,
          hash(await readFile(join(root, 'web/lib', name))),
        ]),
      ),
    ),
    baseline,
    cached,
    encoding,
  };
  const output = resolve(root, options.output || 'tmp/ocr-performance.json');
  await mkdir(dirname(output), { recursive: true });
  await writeFile(output, `${JSON.stringify(report, null, 2)}\n`);
  console.log(`Saved ${output}`);
} finally {
  await rm(temporary, { recursive: true, force: true });
}
