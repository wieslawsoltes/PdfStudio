import test, { after } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, mkdir, copyFile, rm } from 'node:fs/promises';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { createCanvas, ImageData, DOMMatrix, Path2D } from '@napi-rs/canvas';
import { PDFDocument, PDFName, PDFNumber, PDFString, rgb, degrees } from 'pdf-lib';
import {
  importPdf,
  revisePdf,
  nativeViewport,
  pdfRenderer,
  renderPdfPagePreview,
  rasterizePdfPage,
  clearPdfRenderCache,
  registerPdfRenderSources,
  pdfRenderStatistics,
} from '../web/lib/pdf.js';
import { AssetStore } from '../web/lib/storage.js';

// PDF.js resolves its NodeCanvasFactory dependency relative to the copied module.
// Keep this isolated site below the repository so scanned images use the pinned
// @napi-rs/canvas package without relying on ambient global module paths.
const temporaryRoot = fileURLToPath(new URL('../tmp/', import.meta.url));
await mkdir(temporaryRoot, { recursive: true });
const temporary = await mkdtemp(join(temporaryRoot, 'pdf-studio-loading-tests-'));
await mkdir(join(temporary, 'vendor'));
for (const name of ['pdf.mjs', 'pdf.worker.mjs'])
  await copyFile(
    new URL(`../node_modules/pdfjs-dist/build/${name}`, import.meta.url),
    join(temporary, 'vendor', name),
  );
Object.assign(globalThis, {
  ImageData,
  DOMMatrix,
  Path2D,
  document: {
    baseURI: pathToFileURL(`${temporary}/`).href,
    createElement: (name) => {
      assert.equal(name, 'canvas');
      return createCanvas(1, 1);
    },
  },
});
// Match the existing PDF tests: the Node harness needs the legacy build's
// platform polyfills before exercising the browser build used by the app.
await import('pdfjs-dist/legacy/build/pdf.mjs');
const stores = new Set();
function store() {
  const assets = new AssetStore();
  stores.add(assets);
  return assets;
}
after(async () => {
  await Promise.all([...stores].map(clearPdfRenderCache));
  await rm(temporary, { recursive: true, force: true });
});
async function fixture(count, { dimensions = [120, 180], annotations = false } = {}) {
  const pdf = await PDFDocument.create();
  for (let i = 0; i < count; i++) {
    const page = pdf.addPage(dimensions);
    page.drawRectangle({ x: 12, y: 18, width: 30, height: 40, color: rgb(1, 0, 0) });
    if (annotations)
      page.node.set(
        PDFName.of('Annots'),
        pdf.context.obj([
          pdf.context.register(
            pdf.context.obj({
              Type: 'Annot',
              Subtype: 'Square',
              Rect: [50, 50, 90, 100],
              C: [0, 0, 1],
              IC: [0, 0, 1],
              NM: PDFString.of(`square-${i}`),
              Contents: PDFString.of('Editable review'),
            }),
          ),
        ]),
      );
  }
  return new File([await pdf.save()], 'Source.pdf', { type: 'application/pdf' });
}
function inspection(count, extra = {}) {
  return {
    pages: Array.from({ length: count }, (_, index) => ({
      index,
      media_box: [0, 0, 120, 180],
      crop_box: [0, 0, 120, 180],
      rotation: 0,
      user_unit: 1,
      ...extra,
    })),
  };
}
function pixel(image, x, y) {
  const offset = (Math.floor(y) * image.width + Math.floor(x)) * 4;
  return [...image.pixels.slice(offset, offset + 4)];
}

test('lazy import stores one exact native source and never generates page rasters', async () => {
  const file = await fixture(12),
    assets = store();
  const pages = await importPdf(file, assets, () => {}, 100, { lazy: true });
  assert.equal(pages.length, 12);
  assert.equal(assets.memory.size, 1);
  assert.equal(assets.memoryBytes, file.size);
  assert.equal(pdfRenderStatistics(assets).renders, 0);
  assert.equal(pdfRenderStatistics(assets).pngAssets, 0);
  assert.equal(pdfRenderStatistics(assets).reviewParses, 0);
  assert.ok(
    pages.every(
      (p, index) => p.pdfLazyRaster && p.sourceId === p.pdfSourceId && p.pdfPage === index,
    ),
  );
  assert.deepEqual(
    new Uint8Array(await (await assets.get(pages[0].sourceId)).arrayBuffer()),
    new Uint8Array(await file.arrayBuffer()),
  );
  const image = await renderPdfPagePreview(pages[0], assets, 180);
  assert.deepEqual(
    [image.width, image.height, image.originalWidth, image.originalHeight],
    [120, 180, 333, 500],
  );
  assert.deepEqual(pixel(image, 20, 140), [255, 0, 0, 255]);
  assert.equal(
    pdfRenderStatistics(assets).opens,
    1,
    'the importer and preview share one parsed PDF',
  );
  assert.equal(pdfRenderStatistics(assets).renders, 1);
});

test('preview requests deduplicate rendering and return independently transferable buffers', async () => {
  const assets = store(),
    [page] = await importPdf(await fixture(1), assets, () => {}, 100, { lazy: true });
  const [first, second] = await Promise.all([
    renderPdfPagePreview(page, assets, 180),
    renderPdfPagePreview(page, assets, 180),
  ]);
  assert.equal(pdfRenderStatistics(assets).renders, 1);
  assert.notEqual(first.pixels.buffer, second.pixels.buffer);
  structuredClone(first.pixels, { transfer: [first.pixels.buffer] });
  assert.equal(first.pixels.byteLength, 0);
  const again = await renderPdfPagePreview(page, assets, 90);
  assert.deepEqual([again.width, again.height], [60, 90]);
  assert.deepEqual(pixel(again, 10, 70), [255, 0, 0, 255]);
  assert.equal(pdfRenderStatistics(assets).renders, 1);
  await rasterizePdfPage(page, assets, 72);
  await rasterizePdfPage(page, assets, 96);
  assert.equal(pdfRenderStatistics(assets).opens, 1, 'exports share the source document too');
});

test('small physical PDF pages can meet bounded high-zoom preview demand without changing export DPI', async () => {
  const assets = store();
  const [page] = await importPdf(await fixture(1), assets, () => {}, 100, { lazy: true });
  const preview = await renderPdfPagePreview(page, assets, 900);
  assert.deepEqual([preview.width, preview.height], [600, 900]);
  assert.deepEqual(pixel(preview, 100, 700), [255, 0, 0, 255]);
  const exported = await rasterizePdfPage(page, assets, 72);
  assert.deepEqual([exported.width, exported.height], [120, 180]);
});

test('preview pixel retention stays bounded while navigating many pages', async () => {
  const assets = store(),
    pages = await importPdf(await fixture(14), assets, () => {}, 100, { lazy: true });
  for (const page of pages) await renderPdfPagePreview(page, assets, 100);
  assert.equal(pdfRenderStatistics(assets).previewPages, 8);
  assert.ok(pdfRenderStatistics(assets).previewBytes <= 32 * 1024 * 1024);
  assert.equal(pdfRenderStatistics(assets).opens, 1);
  await clearPdfRenderCache(assets);
  assert.equal(pdfRenderStatistics(assets).previewPages, 0);
  assert.equal(pdfRenderStatistics(assets).previewBytes, 0);
  assert.equal(pdfRenderStatistics(assets).documents, 0);
  await renderPdfPagePreview(pages[0], assets, 100);
  assert.equal(pdfRenderStatistics(assets).opens, 2);
});

test('concurrent oversized previews share their transient raster without retaining its pixels', async () => {
  const assets = store();
  const [page] = await importPdf(
    await fixture(1, { dimensions: [1200, 1200] }),
    assets,
    () => {},
    100,
    { lazy: true },
  );
  const [first, second] = await Promise.all([
    renderPdfPagePreview(page, assets, 3000),
    renderPdfPagePreview(page, assets, 3000),
  ]);
  assert.equal(first.pixels.byteLength, 36_000_000);
  assert.equal(second.pixels.byteLength, 36_000_000);
  assert.notEqual(first.pixels.buffer, second.pixels.buffer);
  assert.equal(pdfRenderStatistics(assets).renders, 1);
  assert.equal(pdfRenderStatistics(assets).previewPages, 0);
  assert.equal(pdfRenderStatistics(assets).previewBytes, 0);
});

test('cancelling a deduplicated waiter leaves the original visible render running', async () => {
  const assets = store();
  const [page] = await importPdf(await fixture(1), assets, () => {}, 100, { lazy: true });
  const visible = renderPdfPagePreview(page, assets, 180),
    controller = new AbortController(),
    offscreen = renderPdfPagePreview(page, assets, 180, { signal: controller.signal });
  controller.abort();
  await assert.rejects(offscreen, { name: 'AbortError' });
  const image = await visible;
  assert.deepEqual(pixel(image, 20, 140), [255, 0, 0, 255]);
  assert.equal(pdfRenderStatistics(assets).renders, 1);
});

test('cancelling an offscreen render does not cancel a new visible request for the same page', async () => {
  const assets = store();
  const [page] = await importPdf(await fixture(1), assets, () => {}, 100, { lazy: true });
  const controller = new AbortController();
  const offscreen = renderPdfPagePreview(page, assets, 180, { signal: controller.signal });
  const visible = renderPdfPagePreview(page, assets, 180);
  controller.abort();
  await assert.rejects(offscreen, { name: 'AbortError' });
  const image = await visible;
  assert.deepEqual(pixel(image, 20, 140), [255, 0, 0, 255]);
  assert.equal(pdfRenderStatistics(assets).renders, 1);
  assert.equal(pdfRenderStatistics(assets).opens, 1);
});

test('clearing an active preview retires its document and prevents stale pixel cache repopulation', async () => {
  const assets = store();
  const [page] = await importPdf(await fixture(1), assets, () => {}, 100, { lazy: true });
  const active = renderPdfPagePreview(page, assets, 180);
  await clearPdfRenderCache(assets);
  await active;
  assert.equal(pdfRenderStatistics(assets).documents, 0);
  assert.equal(pdfRenderStatistics(assets).previewPages, 0);
  assert.equal(pdfRenderStatistics(assets).previewBytes, 0);
  await renderPdfPagePreview(page, assets, 180);
  assert.equal(pdfRenderStatistics(assets).opens, 2);
});

test('clearing deduplicated previews cannot reopen or repopulate a retired source', async () => {
  const assets = store();
  const [page] = await importPdf(await fixture(1), assets, () => {}, 100, { lazy: true });
  const active = renderPdfPagePreview(page, assets, 180),
    duplicate = renderPdfPagePreview(page, assets, 180),
    larger = renderPdfPagePreview(page, assets, 240);
  const retired = assert.rejects(larger, { name: 'AbortError' });
  await clearPdfRenderCache(assets);
  const [first, second] = await Promise.all([active, duplicate]);
  await retired;
  assert.deepEqual(first.pixels, second.pixels);
  assert.notEqual(first.pixels.buffer, second.pixels.buffer);
  assert.equal(pdfRenderStatistics(assets).opens, 1);
  assert.equal(pdfRenderStatistics(assets).documents, 0);
  assert.equal(pdfRenderStatistics(assets).previewPages, 0);
  assert.equal(pdfRenderStatistics(assets).previewBytes, 0);
});

test('lazy annotation import preserves hidden reviews and masks appearances without rewriting its source', async () => {
  const pdf = await PDFDocument.load(await (await fixture(3, { annotations: true })).arrayBuffer());
  pdf.getPage(1).node.Annots().lookup(0).set(PDFName.of('F'), PDFNumber.of(2));
  const assets = store(),
    pages = await importPdf(new File([await pdf.save()], 'Reviews.pdf'), assets, () => {}, 100, {
      lazy: true,
    });
  assert.ok(
    pages.every(
      (page) => page.annotations.length === 1 && page.pdfImportedAnnotationIds.length === 1,
    ),
  );
  assert.equal(pages[1].annotations[0].hidden, true);
  const first = await renderPdfPagePreview(pages[0], assets, 180);
  assert.deepEqual(
    pixel(first, 60, 100),
    [255, 255, 255, 255],
    'editable appearance is not baked into its preview',
  );
  for (const page of pages.slice(1)) await renderPdfPagePreview(page, assets, 180);
  const stats = pdfRenderStatistics(assets);
  assert.equal(stats.strippedSources, 0);
  assert.equal(stats.annotationMasks, 3);
  assert.equal(stats.reviewParses, 1, 'only the original review import parses through PDF-lib');
  assert.equal(stats.opens, 1, 'all review views reuse the original rendering document');
});

test('restored annotated pages share their original source using only imported review identities', async () => {
  const assets = store();
  const pages = await importPdf(await fixture(3, { annotations: true }), assets, () => {}, 100, {
    lazy: true,
  });
  await clearPdfRenderCache(assets);
  // The project stores editable overlays separately from immutable PDF review
  // identities. Unsaved overlay annotations must not hide extra native content.
  const restored = structuredClone(pages);
  restored[0].annotations.push({ id: 'new-overlay', kind: 'rectangle' });
  registerPdfRenderSources(assets, restored);
  for (const page of restored) {
    const image = await renderPdfPagePreview(page, assets, 180);
    assert.deepEqual(pixel(image, 60, 100), [255, 255, 255, 255]);
  }
  const stats = pdfRenderStatistics(assets);
  assert.equal(stats.strippedSources, 0);
  assert.equal(stats.annotationMasks, 3);
  assert.equal(stats.reviewParses, 1, 'restoration does not need another PDF-lib parse');
  assert.equal(stats.opens, 2, 'one original import and one restored original document');
  const native = await renderPdfPagePreview(
    { ...restored[0], pdfImportedAnnotationIds: [] },
    assets,
    180,
  );
  assert.deepEqual(pixel(native, 60, 100), [0, 0, 255, 255]);
});

test('scoped review masks preserve foreign artwork and widget appearances without a derivative PDF', async () => {
  const pdf = await PDFDocument.load(await (await fixture(1, { annotations: true })).arrayBuffer()),
    page = pdf.getPage(0),
    field = pdf.getForm().createTextField('native-field');
  field.setText('Value');
  field.addToPage(page, {
    x: 5,
    y: 120,
    width: 40,
    height: 30,
    backgroundColor: rgb(1, 1, 0),
    borderWidth: 0,
  });
  const appearance = pdf.context.register(
    pdf.context.flateStream('0 1 0 rg 0 0 30 30 re f', {
      Type: 'XObject',
      Subtype: 'Form',
      BBox: [0, 0, 30, 30],
      Resources: {},
    }),
  );
  page.node.Annots().push(
    pdf.context.register(
      pdf.context.obj({
        Type: 'Annot',
        Subtype: 'Stamp',
        Rect: [60, 120, 90, 150],
        F: 4,
        NM: PDFString.of('foreign-artwork'),
        AP: { N: appearance },
      }),
    ),
  );
  const file = new File([await pdf.save()], 'Widget-and-artwork.pdf', { type: 'application/pdf' }),
    assets = store(),
    [imported] = await importPdf(file, assets, () => {}, 100, { lazy: true });
  assert.equal(imported.annotations.length, 1);
  file.arrayBuffer = () => {
    throw new Error('Review rendering must not parse a full derivative.');
  };
  const image = await renderPdfPagePreview(imported, assets, 180);
  assert.deepEqual(pixel(image, 60, 100), [255, 255, 255, 255], 'the managed square is hidden');
  assert.deepEqual(pixel(image, 8, 57), [255, 255, 0, 255], 'native widget appearance is retained');
  assert.deepEqual(pixel(image, 70, 45), [0, 255, 0, 255], 'foreign appearance is retained');
  const native = await renderPdfPagePreview(
    { ...imported, pdfImportedAnnotationIds: [] },
    assets,
    180,
  );
  assert.deepEqual(
    pixel(native, 60, 100),
    [0, 0, 255, 255],
    'the next native view has no leaked mask',
  );
  assert.deepEqual(pixel(native, 70, 45), [0, 255, 0, 255]);
  assert.equal(pdfRenderStatistics(assets).opens, 1);
  assert.equal(pdfRenderStatistics(assets).strippedSources, 0);
});

test('native inspection geometry agrees with PDF.js for CropBox origins, rotation and UserUnit', async () => {
  const pdf = await PDFDocument.create();
  for (const rotation of [0, 90, 180, 270]) {
    const page = pdf.addPage([300, 400]);
    page.setMediaBox(-30, 20, 300, 400);
    page.setCropBox(-10, 40, 220, 300);
    page.setRotation(degrees(rotation));
    page.node.set(PDFName.of('UserUnit'), PDFNumber.of(2));
  }
  const renderer = await pdfRenderer(),
    rendered = await renderer.getDocument({ data: await pdf.save() }).promise;
  try {
    for (let index = 0; index < 4; index++) {
      const actual = (await rendered.getPage(index + 1)).getViewport({ scale: 1 });
      const expected = nativeViewport({
        media_box: [-30, 20, 270, 420],
        crop_box: [-10, 40, 210, 340],
        rotation: index * 90,
        user_unit: 2,
      });
      assert.deepEqual(expected, {
        width: actual.width,
        height: actual.height,
        rotation: actual.rotation,
        transform: actual.transform,
      });
    }
  } finally {
    await rendered.loadingTask.destroy();
  }
});

test('native revision geometry follows PDF.js fallback for disjoint and empty CropBoxes', async () => {
  const pdf = await PDFDocument.create();
  const boxes = [
    [500, 500, 600, 600],
    [0, 0, 0, 0],
    [300, 400, 50, 25],
    [-20, -30, 150, 225],
  ];
  for (const crop of boxes) {
    const page = pdf.addPage([200, 300]);
    page.node.set(PDFName.of('CropBox'), pdf.context.obj(crop));
    page.setRotation(degrees(90));
  }
  const renderer = await pdfRenderer(),
    rendered = await renderer.getDocument({ data: await pdf.save() }).promise;
  try {
    for (const [index, crop_box] of boxes.entries()) {
      const actual = (await rendered.getPage(index + 1)).getViewport({ scale: 1 });
      assert.deepEqual(
        nativeViewport({ media_box: [0, 0, 200, 300], crop_box, rotation: 90, user_unit: 1 }),
        {
          width: actual.width,
          height: actual.height,
          rotation: actual.rotation,
          transform: actual.transform,
        },
      );
    }
  } finally {
    await rendered.loadingTask.destroy();
  }
});

test('native revision inspection avoids another parser, raster, or PNG asset', async () => {
  const assets = store(),
    file = await fixture(3, { annotations: true });
  const pages = await importPdf(file, assets, () => {}, 100, { lazy: true });
  const before = pdfRenderStatistics(assets),
    sourceId = crypto.randomUUID();
  const revision = await revisePdf(file, assets, [1], () => {}, {
    lazy: true,
    sourceId,
    info: inspection(3),
    previousPages: pages,
  });
  assert.equal(revision.pdfSourceId, sourceId);
  assert.equal(revision.pages[0].sourceId, sourceId);
  assert.equal(revision.pages[0].pdfLazyRaster, true);
  assert.deepEqual(revision.pages[0].annotations, pages[1].annotations);
  assert.deepEqual(pdfRenderStatistics(assets), before);
  const updated = pages.map((page, index) => ({
    ...(index === 1 ? revision.pages[0] : page),
    sourceId,
    pdfSourceId: sourceId,
  }));
  await Promise.all(updated.map((page) => renderPdfPagePreview(page, assets, 100)));
  assert.equal(
    pdfRenderStatistics(assets).annotationMasks,
    3,
    'all revised siblings use scoped masks on their original rendering document',
  );
});

test('native annotation mutations explicitly refresh review import and preserve shared sibling rendering', async () => {
  const assets = store(),
    file = await fixture(3, { annotations: true });
  const pages = await importPdf(file, assets, () => {}, 100, { lazy: true });
  const pdf = await PDFDocument.load(await file.arrayBuffer());
  pdf
    .getPage(1)
    .node.Annots()
    .lookup(0)
    .set(PDFName.of('Contents'), PDFString.of('Changed comment'));
  const revision = await revisePdf(
    new File([await pdf.save()], 'Changed.pdf'),
    assets,
    [1],
    () => {},
    {
      lazy: true,
      info: inspection(3),
      previousPages: pages,
      refreshAnnotations: [1],
    },
  );
  assert.equal(revision.pages[0].annotations[0].contents, 'Changed comment');
  assert.equal(pdfRenderStatistics(assets).metadataPages, 4);
  const updated = pages.map((page, index) => ({
    ...(index === 1 ? revision.pages[0] : page),
    sourceId: revision.pdfSourceId,
    pdfSourceId: revision.pdfSourceId,
  }));
  for (const page of updated) await renderPdfPagePreview(page, assets, 100);
  assert.equal(pdfRenderStatistics(assets).strippedSources, 0);
  assert.equal(pdfRenderStatistics(assets).annotationMasks, 3);
});

test('pre-cancelled PDF import performs no parser work or asset writes', async () => {
  const assets = store(),
    signal = AbortSignal.abort();
  await assert.rejects(
    importPdf(await fixture(1), assets, () => {}, 100, { lazy: true, signal }),
    { name: 'AbortError' },
  );
  assert.equal(pdfRenderStatistics(assets).opens, 0);
  assert.equal(assets.memory.size, 0);
});

test('pre-cancelled export performs no source reparse after the render cache is cleared', async () => {
  const assets = store();
  const [page] = await importPdf(await fixture(1), assets, () => {}, 100, { lazy: true });
  await clearPdfRenderCache(assets);
  const before = pdfRenderStatistics(assets);
  await assert.rejects(rasterizePdfPage(page, assets, 200, { signal: AbortSignal.abort() }), {
    name: 'AbortError',
  });
  assert.deepEqual(pdfRenderStatistics(assets), before);
});

test('1,000-page lazy import has zero raster work and one native source asset', async (t) => {
  const assets = store(),
    file = await fixture(1000),
    start = performance.now();
  const pages = await importPdf(file, assets, () => {}, 1000, { lazy: true });
  const elapsed = performance.now() - start,
    stats = pdfRenderStatistics(assets);
  assert.equal(pages.length, 1000);
  assert.equal(stats.metadataPages, 1000);
  assert.equal(stats.renders, 0);
  assert.equal(stats.renderedPixels, 0);
  assert.equal(stats.pngAssets, 0);
  assert.equal(stats.reviewParses, 0);
  assert.equal(assets.memory.size, 1);
  t.diagnostic(
    JSON.stringify({
      workload: '1000-page lazy open',
      milliseconds: Math.round(elapsed),
      sourceBytes: file.size,
      ...stats,
    }),
  );
});

test('large PDF opening and first preview read only demanded Blob ranges', async (t) => {
  const pdf = await PDFDocument.load(await (await fixture(2)).arrayBuffer()),
    payload = pdf.context.register(pdf.context.stream(new Uint8Array(8 * 1024 * 1024).fill(0xa5)));
  pdf.catalog.set(PDFName.of('PreservedBinaryPayload'), payload);
  pdf.getPage(0).node.set(
    PDFName.of('Annots'),
    pdf.context.obj([
      pdf.context.register(
        pdf.context.obj({
          Type: 'Annot',
          Subtype: 'Link',
          Rect: [50, 20, 90, 40],
          A: { S: 'URI', URI: PDFString.of('https://example.com/preserved-link') },
        }),
      ),
    ]),
  );
  const checkbox = pdf.getForm().createCheckBox('native-checkbox');
  checkbox.addToPage(pdf.getPage(0), { x: 80, y: 120, width: 20, height: 20 });
  checkbox.check();
  const file = new File([await pdf.save()], 'Large-bytes.pdf', { type: 'application/pdf' }),
    assets = store(),
    ranges = [],
    slice = file.slice.bind(file);
  file.arrayBuffer = () => {
    throw new Error('The renderer must not materialize the entire source.');
  };
  file.slice = (begin, end, type) => {
    ranges.push([begin, end]);
    return slice(begin, end, type);
  };
  const pages = await importPdf(file, assets, () => {}, 100, { lazy: true }),
    image = await renderPdfPagePreview(pages[0], assets, 180),
    stats = pdfRenderStatistics(assets);
  assert.equal(pages.length, 2);
  assert.deepEqual(pixel(image, 20, 140), [255, 0, 0, 255]);
  assert.equal(stats.fullSourceReads, 0);
  assert.equal(stats.reviewParses, 0, 'links and widgets do not require an editable-review parser');
  assert.deepEqual(pages[0].annotations, []);
  assert.deepEqual(pages[0].pdfImportWarnings, []);
  assert.ok(stats.rangeReads >= 2);
  assert.ok(stats.sourceReadBytes < file.size / 8);
  assert.equal(stats.sourceReadBytes, stats.rangeReadBytes);
  assert.ok(ranges.every(([begin, end]) => end - begin < file.size));
  assert.equal((await assets.get(pages[0].pdfSourceId)).size, file.size);
  t.diagnostic(
    JSON.stringify({
      workload: '8 MiB retained payload first preview',
      sourceBytes: file.size,
      ...stats,
    }),
  );
});

test('range loading a scanned document decodes only the requested page image', async (t) => {
  const pdf = await PDFDocument.create(),
    pixels = new Uint8Array(512 * 768 * 3);
  for (let offset = 0; offset < pixels.length; offset += 3) {
    pixels[offset] = 12;
    pixels[offset + 1] = 34;
    pixels[offset + 2] = 200;
  }
  for (let index = 0; index < 4; index++) {
    const page = pdf.addPage([120, 180]),
      image = pdf.context.register(
        pdf.context.stream(pixels.slice(), {
          Type: 'XObject',
          Subtype: 'Image',
          Width: 512,
          Height: 768,
          ColorSpace: 'DeviceRGB',
          BitsPerComponent: 8,
        }),
      );
    page.node.set(PDFName.of('Resources'), pdf.context.obj({ XObject: { Scan: image } }));
    page.node.addContentStream(
      pdf.context.register(pdf.context.flateStream('q 120 0 0 180 0 0 cm /Scan Do Q')),
    );
  }
  const file = new File([await pdf.save()], 'Scanned-pages.pdf', { type: 'application/pdf' }),
    assets = store(),
    pages = await importPdf(file, assets, () => {}, 100, { lazy: true }),
    before = pdfRenderStatistics(assets),
    image = await renderPdfPagePreview(pages[0], assets, 180),
    after = pdfRenderStatistics(assets);
  assert.equal(pages.length, 4);
  assert.equal(before.renders, 0);
  assert.ok(before.sourceReadBytes < file.size / 4);
  assert.deepEqual(pixel(image, 60, 90), [12, 34, 200, 255]);
  assert.equal(after.renders, 1);
  assert.equal(after.fullSourceReads, 0);
  assert.ok(after.sourceReadBytes < file.size / 2);
  t.diagnostic(
    JSON.stringify({
      workload: 'four raw scanned pages first preview',
      sourceBytes: file.size,
      metadataReadBytes: before.sourceReadBytes,
      previewReadBytes: after.sourceReadBytes,
    }),
  );
  await clearPdfRenderCache(assets);
  const slice = file.slice.bind(file);
  file.slice = (begin, end, type) => {
    const part = slice(begin, end, type);
    if (begin >= 65536 && end < file.size - 65536)
      part.arrayBuffer = async () => {
        throw new Error('Simulated source I/O failure');
      };
    return part;
  };
  await assert.rejects(renderPdfPagePreview(pages[1], assets, 180));
  assert.equal(
    pdfRenderStatistics(assets).documents,
    0,
    'a failed opened range transport is evicted',
  );
  file.slice = slice;
  const retried = await renderPdfPagePreview(pages[1], assets, 180);
  assert.deepEqual(pixel(retried, 60, 90), [12, 34, 200, 255]);
});

test('native revision persistence is deferred until metadata and review validation succeed', async () => {
  const assets = store(),
    file = await fixture(1),
    pages = await importPdf(file, assets, () => {}, 100, { lazy: true }),
    writes = [],
    persistSource = async (source, id) => {
      writes.push({ source, id });
      return assets.put(source, id);
    },
    sourceId = crypto.randomUUID();
  await assert.rejects(
    revisePdf(file, assets, [0], () => {}, {
      lazy: true,
      sourceId,
      info: inspection(1, { user_unit: -1 }),
      previousPages: pages,
      persistSource,
    }),
    /Unsupported PDF page transform/,
  );
  assert.equal(writes.length, 0);
  const revised = await revisePdf(file, assets, [0], () => {}, {
    lazy: true,
    sourceId,
    info: inspection(1),
    previousPages: pages,
    persistSource,
  });
  assert.equal(revised.pdfSourceId, sourceId);
  assert.deepEqual(writes, [{ source: file, id: sourceId }]);
  await assert.rejects(
    revisePdf(file, assets, [0], () => {}, {
      lazy: true,
      info: inspection(1),
      previousPages: pages,
      persistSource: async () => 'wrong-identity',
    }),
    /changed an immutable source identity/,
  );
});

test('eager and lazy import preserve the same page model while lazy defers display work', async (t) => {
  const file = await fixture(8, { dimensions: [612, 792] }),
    eagerAssets = store(),
    lazyAssets = store();
  let start = performance.now();
  const eager = await importPdf(file, eagerAssets);
  const eagerMilliseconds = performance.now() - start;
  start = performance.now();
  const lazy = await importPdf(file, lazyAssets, () => {}, 100, { lazy: true });
  const lazyMilliseconds = performance.now() - start;
  assert.deepEqual(
    lazy.map((p) => [p.width, p.height, p.pdfViewport]),
    eager.map((p) => [p.width, p.height, p.pdfViewport]),
  );
  assert.equal(pdfRenderStatistics(eagerAssets).pngAssets, 8);
  assert.equal(pdfRenderStatistics(lazyAssets).pngAssets, 0);
  assert.equal(eagerAssets.memory.size, 9);
  assert.equal(lazyAssets.memory.size, 1);
  t.diagnostic(
    JSON.stringify({
      workload: '8 letter pages open',
      eager: { milliseconds: Math.round(eagerMilliseconds), ...pdfRenderStatistics(eagerAssets) },
      lazy: { milliseconds: Math.round(lazyMilliseconds), ...pdfRenderStatistics(lazyAssets) },
    }),
  );
});
