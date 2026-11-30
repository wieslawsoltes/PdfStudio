import test, { after } from 'node:test';
import assert from 'node:assert/strict';
import { readFile, writeFile, mkdtemp, rm } from 'node:fs/promises';
import { resolve, join } from 'node:path';
import { tmpdir } from 'node:os';
import { pathToFileURL, fileURLToPath } from 'node:url';
import { createCanvas, loadImage } from '@napi-rs/canvas';
import { PDFDocument, PDFName, PDFDict, PDFRawStream } from 'pdf-lib';
import { newPage, pipelineFor } from '../web/lib/model.js';
import { pipelineDimensions } from '../web/lib/processing-geometry.js';

// These tests exercise the generated web bindings and real Wasm binary. Core
// CI can report a clear skip before building; browser CI sets
// PDF_STUDIO_REQUIRE_WASM=1 so missing artifacts are a failing gate.
const root = fileURLToPath(new URL('..', import.meta.url));
const engineDir = resolve(root, process.env.PDF_STUDIO_ENGINE_DIR || 'dist/engine');
const engineJs = join(engineDir, 'pdf_studio_wasm.js');
let wasmBytes;
try {
  wasmBytes = await readFile(join(engineDir, 'pdf_studio_wasm_bg.wasm'));
} catch (error) {
  const reason =
    'Build the actual Wasm engine with npm run build:host before running wasm.test.mjs.';
  if (process.env.PDF_STUDIO_REQUIRE_WASM === '1') throw new Error(reason, { cause: error });
  test('compiled Wasm engine integration', { skip: reason }, () => {});
}
if (wasmBytes) {
  const engine = await import(pathToFileURL(engineJs));
  engine.initSync({ module: wasmBytes });

  const fixturePath = new URL('./fixtures/scan-photo.png', import.meta.url);
  const expected = JSON.parse(
    await readFile(new URL('./fixtures/scan-photo.expected.json', import.meta.url), 'utf8'),
  );
  const fixture = await loadImage(fileURLToPath(fixturePath));
  const fixtureCanvas = createCanvas(fixture.width, fixture.height);
  fixtureCanvas.getContext('2d').drawImage(fixture, 0, 0);
  const fixturePixels = new Uint8Array(
    fixtureCanvas.getContext('2d').getImageData(0, 0, fixture.width, fixture.height).data,
  );
  let detection;
  let corrected;

  function runImage(
    settings,
    rgba = fixturePixels,
    width = fixture.width,
    height = fixture.height,
  ) {
    const result = engine.process_image(rgba, width, height, JSON.stringify(settings));
    try {
      return { width: result.width, height: result.height, pixels: result.take_pixels() };
    } finally {
      result.free();
    }
  }

  function backgroundDifference(image) {
    const mean = (x0) => {
      let sum = 0,
        count = 0;
      for (let y = 160; y < 650; y += 3)
        for (let x = x0; x < x0 + 8; x++) {
          const i = (y * image.width + x) * 4;
          sum += (image.pixels[i] + image.pixels[i + 1] + image.pixels[i + 2]) / 3;
          count++;
        }
      return sum / count;
    };
    return Math.abs(mean(12) - mean(580));
  }

  function source(name, width = 600, height = 780) {
    return { key: name, name, width, height, mime_type: 'image/png' };
  }
  function documentWithPages(count = 1) {
    return {
      version: 1,
      metadata: { title: 'Wasm scan verification', author: 'Pdf Studio', language: 'pl' },
      pages: Array.from({ length: count }, (_, i) => ({
        id: i + 1,
        source: source(`scan-${i + 1}`),
        label: `Page ${i + 1}`,
      })),
      next_id: count + 1,
    };
  }
  function firstImage(page) {
    const resources = page.node.Resources();
    const objects = resources.lookup(PDFName.of('XObject'), PDFDict);
    return objects.lookup(objects.keys()[0], PDFRawStream);
  }

  test('actual Wasm engine detects the authored photographic fixture in source coordinates', () => {
    assert.match(engine.engine_version(), /^\d+\.\d+\.\d+$/);
    detection = JSON.parse(engine.detect(fixturePixels, fixture.width, fixture.height, '{}'));
    assert.ok(detection.quad, detection.reason);
    assert.ok(detection.confidence > 0.8, `confidence ${detection.confidence}`);
    for (let i = 0; i < 4; i++) {
      const p = detection.quad.points[i],
        q = expected.corners[i];
      assert.ok(
        Math.hypot(p.x - q.x, p.y - q.y) <= expected.automated_corner_tolerance_pixels,
        `corner ${i}: ${JSON.stringify(p)}`,
      );
    }
    assert.equal(detection.analysis_width, 960);
  });

  test('actual Wasm rectification preserves known aspect and normalizes the lighting field', () => {
    const settings = { quad: detection.quad, output_size: [600, 780] };
    const geometric = runImage(settings);
    corrected = runImage({
      ...settings,
      adjustments: { illumination: 0.9, sharpness: 0.35, contrast: 1.04 },
    });
    assert.equal(corrected.width, 600);
    assert.equal(corrected.height, 780);
    assert.equal(corrected.pixels.length, 600 * 780 * 4);
    assert.ok(
      backgroundDifference(corrected) < backgroundDifference(geometric) * 0.35,
      `lighting variation ${backgroundDifference(geometric)} → ${backgroundDifference(corrected)}`,
    );
    assert.ok(
      corrected.pixels.some((value, i) => i % 4 !== 3 && value < 50),
      'ink remains dark',
    );
  });

  test('actual Wasm scan analysis returns bounded diagnostics and an executable measured recipe', () => {
    const original = fixturePixels.slice();
    const analysis = JSON.parse(engine.analyze(fixturePixels, fixture.width, fixture.height, '{}'));
    assert.ok(analysis.detection.quad);
    assert.ok(analysis.detection.confidence > 0.8);
    assert.ok(analysis.quality.paper_brightness >= 0 && analysis.quality.paper_brightness <= 255);
    assert.ok(analysis.quality.shadow_range >= 0 && analysis.quality.shadow_range <= 1);
    assert.ok(Array.isArray(analysis.warnings));
    assert.ok(Number.isFinite(analysis.skew.degrees));
    const result = runImage({
      quad: analysis.detection.quad,
      output_size: [600, 780],
      adjustments: analysis.recommended,
    });
    assert.equal(result.pixels.length, 600 * 780 * 4);
    assert.deepEqual(fixturePixels, original);
    const flat = new Uint8Array([230, 230, 230, 255]);
    const blank = JSON.parse(engine.analyze(flat, 1, 1, '{"detect_page":false}'));
    assert.equal(blank.recommended.local_contrast, 0);
    assert.equal(blank.recommended.white_balance, 0);
  });

  test('actual Wasm binarization produces opaque black/white pixels without color leakage', () => {
    const result = runImage({
      quad: detection.quad,
      output_size: [600, 780],
      filter: 'black_white',
      adjustments: { illumination: 0.8 },
    });
    let dark = 0;
    for (let i = 0; i < result.pixels.length; i += 4) {
      const value = result.pixels[i];
      assert.ok(value === 0 || value === 255);
      assert.equal(result.pixels[i + 1], value);
      assert.equal(result.pixels[i + 2], value);
      assert.equal(result.pixels[i + 3], 255);
      dark += value === 0;
    }
    assert.ok(dark > 10000 && dark < result.width * result.height * 0.4, `dark pixels ${dark}`);
  });

  test('Wasm result ownership preserves neutral pixels and moves the buffer once', () => {
    const input = Uint8Array.from([255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 0, 31, 61, 91, 255]);
    const output = engine.process_image(input, 2, 2, '{}');
    try {
      assert.deepEqual(output.take_pixels(), input);
      assert.equal(output.take_pixels().length, 0);
    } finally {
      output.free();
    }
    const rotated = runImage({ rotation_quarters: 1 }, input, 2, 2);
    assert.deepEqual(rotated.pixels.slice(4, 8), input.slice(0, 4));
  });

  test('malformed image data and recipes cross the boundary as useful JavaScript Errors', () => {
    const pixels = new Uint8Array(16);
    for (const [operation, message] of [
      [() => engine.detect(new Uint8Array(3), 2, 2, '{}'), /RGBA buffer.*expected 16/],
      [() => engine.detect(pixels, 2, 2, '{broken'), /Invalid detection options JSON/],
      [() => engine.process_image(pixels, 2, 2, '{broken'), /Invalid processing settings JSON/],
      [() => engine.process_image(pixels, 2, 2, '{"adjustments":{"gamma":0}}'), /gamma/],
      [() => engine.process_image(pixels, 40000, 1, '{}'), /Image dimensions/],
      [() => engine.skew(pixels, 2, 2, Number.NaN), /deskew search angle/],
      [() => engine.analyze(pixels, 2, 2, '{broken'), /scan analysis options JSON/],
      [
        () => engine.process_image(pixels, 2, 2, '{"adjustments":{"local_contrast":2}}'),
        /local_contrast/,
      ],
    ]) {
      assert.throws(operation, (error) => error instanceof Error && message.test(error.message));
    }
  });

  test('browser budgets match actual Wasm rotation extents and preserve all four crop corners', () => {
    const width = 200,
      height = 80,
      pixels = new Uint8Array(width * height * 4);
    for (let y = 0; y < height; y++)
      for (let x = 0; x < width; x++) {
        const i = (y * width + x) * 4;
        pixels[i] = x;
        pixels[i + 1] = y;
        pixels[i + 2] = 91;
        pixels[i + 3] = 255;
      }
    const page = newPage('budget-fixture', 'Budget fixture', width, height);
    const corners = [
      [20, 10],
      [180, 5],
      [170, 75],
      [10, 70],
    ];
    page.crop = corners.map(([x, y]) => [x / (width - 1), y / (height - 1)]);
    const recipe = pipelineFor(page, width, height, 2000),
      corrected = runImage(recipe, pixels, width, height);
    assert.ok(corrected.width * corrected.height <= 2000);
    const positions = [
      [0, 0],
      [corrected.width - 1, 0],
      [corrected.width - 1, corrected.height - 1],
      [0, corrected.height - 1],
    ];
    for (let i = 0; i < 4; i++) {
      const [x, y] = positions[i],
        offset = (y * corrected.width + x) * 4;
      assert.ok(Math.abs(corrected.pixels[offset] - corners[i][0]) <= 1, `corner ${i} x`);
      assert.ok(Math.abs(corrected.pixels[offset + 1] - corners[i][1]) <= 1, `corner ${i} y`);
    }
    page.crop = null;
    page.adjustments.deskew = -15;
    page.rotation = 90;
    const rotatedRecipe = pipelineFor(page, width, height, 2000),
      rotated = runImage(rotatedRecipe, pixels, width, height);
    assert.equal(rotatedRecipe.quad, null);
    assert.deepEqual(
      [rotated.width, rotated.height],
      pipelineDimensions(rotatedRecipe, width, height).output,
    );
    assert.ok(rotated.width * rotated.height <= 2000);
  });

  test('PdfComposer emits a readable two-page PDF with lossless JPEG pass-through and metadata', async () => {
    const document = documentWithPages(2);
    document.pages[0].annotations = [
      {
        kind: 'text',
        at: { x: 0.08, y: 0.08 },
        text: 'Zażółć gęślą jaźń',
        size: 12,
        color: [0.1, 0.2, 0.3],
      },
    ];
    document.pages[0].ocr = [
      {
        text: 'Searchable scan',
        bounds: { x: 0.1, y: 0.2, width: 0.4, height: 0.05 },
        confidence: 98,
      },
    ];
    document.pages[1].layout = { paper: { kind: 'letter' }, orientation: 'landscape' };
    const jpeg = new Uint8Array(fixtureCanvas.toBuffer('image/jpeg', 90));
    const composer = engine.PdfComposer.begin(
      JSON.stringify(document),
      JSON.stringify({ page_numbers: true }),
    );
    let pdf;
    try {
      assert.equal(composer.totalPages, 2);
      assert.equal(composer.suppliedPages, 0);
      // Association is by page id, not the order in which processing completes.
      composer.pushJpeg(2n, jpeg, fixture.width, fixture.height);
      composer.pushRgba(1n, corrected.pixels, corrected.width, corrected.height);
      assert.equal(composer.suppliedPages, 2);
      pdf = composer.finish();
      assert.equal(composer.retainedBytes, 0);
      assert.equal(composer.suppliedPages, 0);
      assert.throws(() => composer.finish(), /has finished/);
    } finally {
      composer.free();
    }
    assert.equal(new TextDecoder().decode(pdf.slice(0, 8)), '%PDF-1.7');
    const parsed = await PDFDocument.load(pdf);
    assert.equal(parsed.getPageCount(), 2);
    assert.equal(parsed.getTitle(), document.metadata.title);
    assert.equal(parsed.getAuthor(), 'Pdf Studio');
    const [a4, letter] = parsed.getPages();
    assert.ok(Math.abs(a4.getWidth() - 595.2756) < 0.01);
    assert.ok(Math.abs(a4.getHeight() - 841.8898) < 0.01);
    assert.equal(letter.getWidth(), 792);
    assert.equal(letter.getHeight(), 612);
    assert.equal(firstImage(a4).dict.get(PDFName.of('Filter')).toString(), '/FlateDecode');
    const embeddedJpeg = firstImage(letter);
    assert.equal(embeddedJpeg.dict.get(PDFName.of('Filter')).toString(), '/DCTDecode');
    assert.deepEqual(embeddedJpeg.contents, jpeg);
    const pdfjs = await import('pdfjs-dist/legacy/build/pdf.mjs');
    const loading = pdfjs.getDocument({
      data: pdf.slice(),
      useSystemFonts: false,
      isEvalSupported: false,
    });
    try {
      const reader = await loading.promise;
      assert.equal(reader.numPages, 2);
      const content = await (await reader.getPage(1)).getTextContent();
      const text = content.items.map((item) => item.str || '').join(' ');
      assert.match(text, /Zażółć gęślą jaźń/);
      assert.match(text, /Searchable scan/);
    } finally {
      await loading.destroy();
    }
  });

  test('PdfComposer preserves alpha and validates missing, duplicate and malformed page data', async () => {
    const document = documentWithPages();
    const composer = engine.PdfComposer.begin(JSON.stringify(document), '{}');
    const rgba = Uint8Array.from([
      255, 0, 0, 128, 0, 0, 255, 255, 0, 255, 0, 0, 255, 255, 255, 255,
    ]);
    try {
      assert.throws(() => composer.finish(), /image.*page 1.*missing|image for page 1 is missing/i);
      assert.throws(() => composer.pushRgba(99n, rgba, 2, 2), /Page 99 does not exist/);
      assert.throws(() => composer.pushRgba(1n, new Uint8Array(4), 2, 2), /RGBA buffer/);
      assert.throws(() => composer.pushJpeg(1n, new Uint8Array([1, 2, 3]), 2, 2), /malformed JPEG/);
      assert.equal(composer.suppliedPages, 0);
      composer.pushRgba(1n, rgba, 2, 2);
      assert.throws(() => composer.pushRgba(1n, rgba, 2, 2), /already has/);
      const pdf = await PDFDocument.load(composer.finish());
      assert.ok(firstImage(pdf.getPages()[0]).dict.has(PDFName.of('SMask')));
    } finally {
      composer.free();
    }
    assert.throws(() => engine.PdfComposer.begin('{broken', '{}'), /Invalid document JSON/);
    assert.throws(
      () => engine.PdfComposer.begin(JSON.stringify(document), '{"compression_level":10}'),
      /compression level/,
    );
  });

  test('PdfComposer keeps u64 page identities exact across the JavaScript boundary', async () => {
    const json = JSON.stringify(documentWithPages())
      .replace('"id":1,', '"id":9007199254740993,')
      .replace('"next_id":2', '"next_id":9007199254740994');
    const composer = engine.PdfComposer.begin(json, '{}');
    try {
      composer.pushRgba(9007199254740993n, new Uint8Array([255, 255, 255, 255]), 1, 1);
      const pdf = await PDFDocument.load(composer.finish());
      assert.equal(pdf.getPageCount(), 1);
    } finally {
      composer.free();
    }
  });

  let temporaryWorker;
  after(async () => {
    if (temporaryWorker) await rm(temporaryWorker, { recursive: true, force: true });
  });

  test('worker protocol reports errors, transfers binary results and releases PDF sessions', async () => {
    temporaryWorker = await mkdtemp(join(tmpdir(), 'pdf-studio-worker-test-'));
    // Relocate the engine and shared module imports to execute the real worker source
    // with the same already-initialized Wasm module. The host message sink is the
    // sole test double; processing and PDF composition stay real.
    const source = (await readFile(new URL('../web/processing-worker.js', import.meta.url), 'utf8'))
      .replaceAll("'./engine/pdf_studio_wasm.js'", JSON.stringify(pathToFileURL(engineJs).href))
      .replace(
        "'./lib/pdf-native-assembly.js'",
        JSON.stringify(new URL('../web/lib/pdf-native-assembly.js', import.meta.url).href),
      )
      .replace(
        "'./lib/certificate-worker.js'",
        JSON.stringify(new URL('../web/lib/certificate-worker.js', import.meta.url).href),
      )
      .replace(
        "'./lib/font-worker.js'",
        JSON.stringify(new URL('../web/lib/font-worker.js', import.meta.url).href),
      )
      .replace(
        "'./lib/pdf-session-cache.js'",
        JSON.stringify(new URL('../web/lib/pdf-session-cache.js', import.meta.url).href),
      )
      .replace(
        "'./lib/pdf-cmap-checkpoint.js'",
        JSON.stringify(new URL('../web/lib/pdf-cmap-checkpoint.js', import.meta.url).href),
      );
    const workerPath = join(temporaryWorker, 'worker.mjs');
    await writeFile(workerPath, source);
    const messages = [];
    const previousSelf = globalThis.self;
    globalThis.self = {
      postMessage(message, transfer = []) {
        messages.push({ message, transfer });
      },
    };
    try {
      await import(pathToFileURL(workerPath));
      const call = async (data) => {
        const id = messages.length + 1;
        await globalThis.self.onmessage({ data: { id, ...data } });
        const reply = messages.at(-1);
        assert.equal(reply.message.id, id);
        return reply;
      };
      assert.equal((await call({ operation: 'ready' })).message.result, true);
      const analyzed = await call({
        operation: 'analyze',
        pixels: new Uint8Array([240, 240, 240, 255]).buffer,
        width: 1,
        height: 1,
        settings: { detect_page: false },
      });
      assert.equal(analyzed.message.result.quality.paper_brightness, 240);
      assert.match((await call({ operation: 'unknown' })).message.error, /Unknown image operation/);
      const result = await call({
        operation: 'process',
        pixels: new Uint8Array([255, 0, 0, 255]).buffer,
        width: 1,
        height: 1,
      });
      assert.deepEqual(result.message.result.pixels, new Uint8Array([255, 0, 0, 255]));
      assert.equal(result.transfer[0], result.message.result.pixels.buffer);
      const opened = await call({ operation: 'pdf-begin', document: documentWithPages() });
      const composerId = opened.message.result.composerId;
      assert.match(
        (
          await call({
            operation: 'pdf-push-rgba',
            composerId,
            pageId: -1,
            pixels: new Uint8Array(4).buffer,
            width: 1,
            height: 1,
          })
        ).message.error,
        /page id/,
      );
      await call({
        operation: 'pdf-push-rgba',
        composerId,
        pageId: '1',
        pixels: new Uint8Array([255, 255, 255, 255]).buffer,
        width: 1,
        height: 1,
      });
      const finished = await call({ operation: 'pdf-finish', composerId });
      assert.equal(finished.transfer[0], finished.message.result.bytes.buffer);
      assert.equal((await PDFDocument.load(finished.message.result.bytes)).getPageCount(), 1);
      assert.match(
        (await call({ operation: 'pdf-finish', composerId })).message.error,
        /does not exist/,
      );
      const abortable = (await call({ operation: 'pdf-begin', document: documentWithPages() }))
        .message.result.composerId;
      assert.equal(
        (await call({ operation: 'pdf-abort', composerId: abortable })).message.result,
        true,
      );
      assert.match(
        (await call({ operation: 'pdf-finish', composerId: abortable })).message.error,
        /does not exist/,
      );
    } finally {
      if (previousSelf === undefined) delete globalThis.self;
      else globalThis.self = previousSelf;
    }
  });
}
