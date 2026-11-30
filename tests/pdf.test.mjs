import test, { after } from 'node:test';
import assert from 'node:assert/strict';
import { readFile, mkdtemp, mkdir, copyFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { createCanvas, ImageData, DOMMatrix, Path2D, GlobalFonts } from '@napi-rs/canvas';
import {
  PDFDocument,
  PDFName,
  PDFDict,
  PDFRawStream,
  PDFNumber,
  PDFString,
  PDFHexString,
  decodePDFRawStream,
  rgb,
  degrees,
  StandardFonts,
} from 'pdf-lib';
import {
  assemblePdf,
  importPdf,
  rasterizePdfPage,
  pageGeometry,
  exportRasterSize,
} from '../web/lib/pdf.js';
import { newDocument, newPage, rotatePage } from '../web/lib/model.js';
import { AssetStore } from '../web/lib/storage.js';
import { paintAnnotations, burnRedactions } from '../web/lib/annotations.js';
import { createAnnotation } from '../web/lib/annotations.js';
import { saveOriginalPdf, originalSaveCandidate } from '../web/lib/pdf-native-save.js';
import { StudioController } from '../web/lib/controller.js';

const temporary = await mkdtemp(join(tmpdir(), 'pdf-studio-pdf-tests-'));
await mkdir(join(temporary, 'vendor'));
for (const name of ['pdf.mjs', 'pdf.worker.mjs'])
  await copyFile(
    new URL(`../node_modules/pdfjs-dist/build/${name}`, import.meta.url),
    join(temporary, 'vendor', name),
  );
const fontPath = new URL('../crates/pdf-studio-document/assets/DejaVuSans.ttf', import.meta.url),
  fontBytes = await readFile(fontPath);
GlobalFonts.register(fontBytes, 'DejaVu Sans');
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
const originalFetch = globalThis.fetch;
globalThis.fetch = async (url) =>
  String(url).endsWith('/DejaVuSans.ttf')
    ? new Response(fontBytes, { status: 200 })
    : originalFetch(url);
const pdfjs = await import('pdfjs-dist/legacy/build/pdf.mjs');
pdfjs.GlobalWorkerOptions.workerSrc = new URL(
  '../node_modules/pdfjs-dist/legacy/build/pdf.worker.mjs',
  import.meta.url,
).href;
after(async () => {
  globalThis.fetch = originalFetch;
  await rm(temporary, { recursive: true, force: true });
});

function documentFor(page, options = {}) {
  const document = newDocument();
  document.pages = [page];
  document.export = { ...document.export, margins: 0, paper: 'original', dpi: 200, ...options };
  return document;
}
async function inspect(blob) {
  return pdfjs.getDocument({
    data: new Uint8Array(await blob.arrayBuffer()),
    isEvalSupported: false,
    standardFontDataUrl: new URL('../node_modules/pdfjs-dist/standard_fonts/', import.meta.url)
      .pathname,
  }).promise;
}
async function textOf(blob) {
  const pdf = await inspect(blob);
  try {
    let text = '';
    for (let i = 1; i <= pdf.numPages; i++)
      text += (await (await pdf.getPage(i)).getTextContent()).items.map((i) => i.str).join(' ');
    return text;
  } finally {
    await pdf.loadingTask.destroy();
  }
}
async function render(blob, pageNumber = 1) {
  const pdf = await inspect(blob);
  try {
    const page = await pdf.getPage(pageNumber),
      viewport = page.getViewport({ scale: 1 }),
      canvas = createCanvas(Math.ceil(viewport.width), Math.ceil(viewport.height));
    await page.render({ canvas, canvasContext: canvas.getContext('2d'), viewport }).promise;
    return {
      canvas,
      pixels: canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data,
    };
  } finally {
    await pdf.loadingTask.destroy();
  }
}
function pixel(image, x, y) {
  const offset = (y * image.canvas.width + x) * 4;
  return [...image.pixels.slice(offset, offset + 4)];
}
async function vectorSource({
  rotation = 0,
  crop = false,
  form = false,
  link = false,
  empty = false,
  staleForm = false,
} = {}) {
  const pdf = await PDFDocument.create(),
    page = pdf.addPage([300, 400]);
  if (!empty) {
    const font = await pdf.embedFont(StandardFonts.Helvetica);
    page.drawText('VECTOR SOURCE', { x: 50, y: 160, font, size: 12 });
    page.drawRectangle({ x: 20, y: 40, width: 24, height: 24, color: rgb(1, 0, 0) });
    page.drawRectangle({ x: 156, y: 256, width: 24, height: 24, color: rgb(0, 0, 1) });
  }
  if (crop) page.setCropBox(20, 40, 160, 240);
  if (rotation) page.setRotation(degrees(rotation));
  if (form) {
    const field = pdf.getForm().createTextField('name');
    field.setText('FILLED FIELD');
    field.addToPage(page, { x: 40, y: 90, width: 170, height: 30 });
  }
  if (link) {
    const annotations = [
      [50, 150, 150, 170],
      [210, 300, 250, 320],
    ].map((Rect) =>
      pdf.context.register(
        pdf.context.obj({
          Type: 'Annot',
          Subtype: 'Link',
          Rect,
          Border: [0, 0, 0],
          A: { Type: 'Action', S: 'URI', URI: PDFString.of('https://example.com/path') },
        }),
      ),
    );
    page.node.set(PDFName.of('Annots'), pdf.context.obj(annotations));
  }
  if (staleForm) {
    const form = pdf.getForm();
    form.getTextField('name').acroField.setValue(PDFHexString.fromText('UPDATED FIELD'));
    form.acroForm.dict.set(PDFName.of('NeedAppearances'), pdf.context.obj(true));
  }
  const assets = new AssetStore(),
    pdfSourceId = await assets.put(
      new Blob([await pdf.save({ updateFieldAppearances: !staleForm })], {
        type: 'application/pdf',
      }),
    );
  const natural = crop ? [160, 240] : [300, 400];
  if (rotation % 180) natural.reverse();
  const source = newPage(
    'unused-preview',
    'Source document',
    Math.floor((natural[0] * 200) / 72),
    Math.floor((natural[1] * 200) / 72),
    { pdfSourceId, pdfPage: 0, pdfWidth: natural[0], pdfHeight: natural[1], pdfRotation: rotation },
  );
  return { source, assets };
}
const noRaster = () => {
  throw new Error('A vector source unexpectedly requested rasterization.');
};

test('native vector pages preserve crop boxes, built-in rotation, URI links and Unicode document metadata', async () => {
  const { source, assets } = await vectorSource({ crop: true, rotation: 90, link: true }),
    document = documentFor(source, { dpi: 600 });
  document.title = 'Zażółć gęślą jaźń — Łódź';
  document.export.author = 'Wiesław Šoltés';
  const output = await assemblePdf(document, assets, noRaster),
    loaded = await PDFDocument.load(await output.arrayBuffer());
  assert.deepEqual(loaded.getPage(0).getSize(), { width: 240, height: 160 });
  assert.equal(loaded.getTitle(), document.title);
  assert.equal(loaded.getAuthor(), document.export.author);
  assert.match(await textOf(output), /VECTOR SOURCE/);
  const image = await render(output);
  assert.deepEqual(pixel(image, 10, 10), [255, 0, 0, 255]);
  assert.deepEqual(pixel(image, 230, 150), [0, 0, 255, 255]);
  const annotations = loaded.getPage(0).node.Annots();
  assert.equal(annotations.size(), 1);
  assert.equal(
    annotations
      .lookup(0, PDFDict)
      .lookup(PDFName.of('A'), PDFDict)
      .get(PDFName.of('URI'))
      .decodeText(),
    'https://example.com/path',
  );
  const forms = [...loaded.context.enumerateIndirectObjects()].filter(
    ([, o]) =>
      o instanceof PDFRawStream && o.dict.get(PDFName.of('Subtype'))?.toString() === '/Form',
  );
  assert.equal(forms.length, 1);
});

test('user rotation composes with existing PDF rotation without rasterization', async () => {
  const { source, assets } = await vectorSource({ crop: true, rotation: 90 });
  source.rotation = 90;
  const output = await assemblePdf(documentFor(source), assets, noRaster),
    image = await render(output);
  assert.equal(image.canvas.width, 160);
  assert.equal(image.canvas.height, 240);
  assert.deepEqual(pixel(image, 150, 10), [255, 0, 0, 255]);
  assert.deepEqual(pixel(image, 10, 230), [0, 0, 255, 255]);
});

test('AcroForm values are flattened into the exported page appearance', async () => {
  const { source, assets } = await vectorSource({ form: true }),
    output = await assemblePdf(documentFor(source), assets, noRaster);
  assert.match(await textOf(output), /FILLED FIELD/);
  const parsed = await PDFDocument.load(await output.arrayBuffer());
  assert.equal(parsed.getForm().getFields().length, 0);
});

test('NeedAppearances refreshes stale widget appearances from canonical field values', async () => {
  const { source, assets } = await vectorSource({ form: true, staleForm: true }),
    output = await assemblePdf(documentFor(source), assets, noRaster);
  assert.match(await textOf(output), /UPDATED FIELD/);
});

async function directRelayoutSource({
  form = false,
  secondSquare = false,
  foreignAppearance = false,
} = {}) {
  const pdf = await PDFDocument.create(),
    page = pdf.addPage([200, 300]),
    key = PDFName.of;
  if (form) {
    const field = pdf.getForm().createTextField('reviewer');
    field.setText('FORM VALUE SURVIVES');
    field.addToPage(page, { x: 20, y: 240, width: 160, height: 25 });
  }
  const annotations = page.node.Annots() || pdf.context.obj([]),
    square = (x, name) =>
      pdf.context.obj({
        Type: 'Annot',
        Subtype: 'Square',
        Rect: [x, 40, x + 50, 80],
        C: [0, 0, 1],
        IC: [0, 0, 1],
        F: 4,
        NM: PDFString.of(name),
      });
  annotations.push(square(20, 'first-square'));
  if (secondSquare) annotations.push(square(110, 'second-square'));
  if (foreignAppearance) {
    const appearance = pdf.context.register(
      pdf.context.flateStream('0 1 0 rg 0 0 50 50 re f', {
        Type: 'XObject',
        Subtype: 'Form',
        BBox: [0, 0, 50, 50],
        Resources: {},
      }),
    );
    annotations.push(
      pdf.context.obj({
        Type: 'Annot',
        Subtype: 'Stamp',
        Rect: [100, 130, 150, 180],
        F: 4,
        NM: PDFString.of('foreign-artwork'),
        AP: { N: appearance },
      }),
    );
  }
  annotations.push(
    pdf.context.obj({
      Type: 'Annot',
      Subtype: 'Link',
      Rect: [100, 200, 180, 220],
      Border: [0, 0, 0],
      A: { S: 'URI', URI: PDFString.of('https://example.com/preserved-direct-link') },
    }),
  );
  page.node.set(key('Annots'), annotations);
  const bytes = await pdf.save(),
    assets = new AssetStore(),
    [source] = await importPdf(new File([bytes], 'direct-relayout.pdf'), assets, () => {}, 100, {
      lazy: true,
    });
  assert.equal(source.annotations.length, secondSquare ? 2 : 1);
  return { source, assets, bytes };
}

function nativePixel(image, options, x, y) {
  const geometry = pageGeometry(200, 300, options, [200, 300]);
  return pixel(
    image,
    Math.round(geometry.left + (x / 200) * geometry.width),
    Math.round(geometry.pageHeight - geometry.bottom - (y / 300) * geometry.height),
  );
}

function directLinks(page) {
  return (page.node.Annots()?.asArray() || [])
    .map((raw) => page.doc.context.lookup(raw))
    .filter((annotation) => annotation.get(PDFName.of('Subtype'))?.toString() === '/Link')
    .map((annotation) =>
      annotation.lookup(PDFName.of('A'), PDFDict).get(PDFName.of('URI')).decodeText(),
    );
}

function nativeRasterPixel(page, x, y) {
  const images = page.node
    .Resources()
    .lookup(PDFName.of('XObject'), PDFDict)
    .values()
    .map((raw) => page.doc.context.lookup(raw))
    .filter(
      (object) =>
        object instanceof PDFRawStream &&
        object.dict.get(PDFName.of('Subtype'))?.toString() === '/Image',
    );
  assert.equal(images.length, 1);
  const image = images[0],
    width = image.dict.get(PDFName.of('Width')).asNumber(),
    height = image.dict.get(PDFName.of('Height')).asNumber(),
    pixels = decodePDFRawStream(image).decode(),
    offset = (Math.floor(((300 - y) / 300) * height) * width + Math.floor((x / 200) * width)) * 3;
  assert.equal(image.dict.get(PDFName.of('ColorSpace')).toString(), '/DeviceRGB');
  assert.equal(pixels.length, width * height * 3);
  return [...pixels.slice(offset, offset + 3)];
}

for (const form of [false, true]) {
  test(`relayout preserves direct review overlays and links in duplicate views${form ? ' after flattening a leading widget' : ''}`, async () => {
    const { source, assets, bytes } = await directRelayoutSource({ form }),
      document = documentFor(source, { paper: 'A4', dpi: 72 });
    assert.deepEqual(source.pdfImportedAnnotationIds, [form ? 'direct:1' : 'direct:0']);
    const duplicate = structuredClone(source);
    duplicate.id = crypto.randomUUID();
    document.pages.push(duplicate);
    for (const [index, page] of document.pages.entries())
      page.annotations[0] = {
        ...page.annotations[0],
        fill: '#ff0000',
        color: '#ff0000',
        contents: `View ${index + 1}`,
      };
    const before = structuredClone(document),
      output = await assemblePdf(document, assets, noRaster),
      parsed = await PDFDocument.load(await output.arrayBuffer());
    assert.equal(parsed.getForm().getFields().length, 0);
    for (let index = 0; index < 2; index++) {
      const page = parsed.getPage(index),
        annots = page.node
          .Annots()
          .asArray()
          .map((raw) => parsed.context.lookup(raw));
      assert.deepEqual(directLinks(page), ['https://example.com/preserved-direct-link']);
      assert.equal(annots.length, 2, 'one regenerated review and one preserved direct link');
      assert.equal(
        annots
          .find((dict) => dict.get(PDFName.of('Subtype'))?.toString() === '/Square')
          .get(PDFName.of('Contents'))
          .decodeText(),
        `View ${index + 1}`,
      );
      assert.deepEqual(
        nativePixel(await render(output, index + 1), document.export, 40, 60),
        [255, 0, 0, 255],
      );
    }
    if (form) assert.equal((await textOf(output)).match(/FORM VALUE SURVIVES/g)?.length, 2);
    assert.deepEqual(document, before);
    assert.deepEqual(
      new Uint8Array(await (await assets.get(source.pdfSourceId)).arrayBuffer()),
      bytes,
    );
  });
}

test('relayout retains unsupported direct artwork and URI links in every duplicate view', async () => {
  const { source, assets } = await directRelayoutSource({ foreignAppearance: true }),
    document = documentFor(source, { paper: 'A4', dpi: 72, format: 'png' }),
    duplicate = structuredClone(source);
  duplicate.id = crypto.randomUUID();
  document.pages.push(duplicate);
  let rasterized = 0;
  const output = await assemblePdf(document, assets, async (page, { dpi }) => {
      rasterized++;
      return rasterizePdfPage(page, assets, dpi);
    }),
    parsed = await PDFDocument.load(await output.arrayBuffer());
  assert.equal(
    rasterized,
    2,
    'both views retain the custom appearance and require raster fallback',
  );
  for (let index = 0; index < 2; index++) {
    assert.deepEqual(directLinks(parsed.getPage(index)), [
      'https://example.com/preserved-direct-link',
    ]);
    assert.deepEqual(nativeRasterPixel(parsed.getPage(index), 125, 155), [0, 255, 0]);
  }
});

test('relayout keeps different managed direct-annotation subsets independent of duplicate view order', async () => {
  const { source, assets } = await directRelayoutSource({ form: true, secondSquare: true }),
    document = documentFor(source, { paper: 'A4', dpi: 72, format: 'png' }),
    originals = source.annotations;
  document.pages = [0, 1, 0].map((managed) => ({
    ...structuredClone(source),
    id: crypto.randomUUID(),
    pdfImportedAnnotationIds: [originals[managed].sourceAnnotationId],
    annotations: [{ ...structuredClone(originals[managed]), fill: '#ff0000', color: '#ff0000' }],
  }));
  let rasterized = 0;
  const output = await assemblePdf(document, assets, async (page, { dpi }) => {
      rasterized++;
      return rasterizePdfPage(page, assets, dpi);
    }),
    parsed = await PDFDocument.load(await output.arrayBuffer());
  assert.equal(rasterized, 3, 'each view retains its own unmanaged native square');
  for (const [index, managed] of [0, 1, 0].entries()) {
    const page = parsed.getPage(index);
    assert.deepEqual(directLinks(parsed.getPage(index)), [
      'https://example.com/preserved-direct-link',
    ]);
    assert.deepEqual(
      nativeRasterPixel(page, 40, 60),
      managed === 0 ? [255, 255, 255] : [0, 0, 255],
    );
    assert.deepEqual(
      nativeRasterPixel(page, 135, 60),
      managed === 1 ? [255, 255, 255] : [0, 0, 255],
    );
    const overlay = page.node
      .Annots()
      .asArray()
      .map((raw) => parsed.context.lookup(raw))
      .find((annotation) => annotation.get(PDFName.of('Subtype'))?.toString() === '/Square');
    assert.equal(overlay.get(PDFName.of('NM')).decodeText(), originals[managed].id);
    assert.deepEqual(
      overlay
        .get(PDFName.of('IC'))
        .asArray()
        .map((value) => value.asNumber()),
      [1, 0, 0],
    );
  }
});

test('empty source pages export without a missing Contents error', async () => {
  const { source, assets } = await vectorSource({ empty: true }),
    output = await assemblePdf(documentFor(source), assets, noRaster);
  assert.equal((await PDFDocument.load(await output.arrayBuffer())).getPageCount(), 1);
});

test('paper dimensions, margins, original-image DPI and raster downsampling agree', () => {
  const options = { paper: 'A4', orientation: 'portrait', dpi: 150, margins: 10 },
    g = pageGeometry(4000, 6000, options);
  assert.ok(Math.abs(g.pageWidth - (210 * 72) / 25.4) < 1e-8);
  assert.ok(Math.abs(g.pageHeight - (297 * 72) / 25.4) < 1e-8);
  assert.ok(g.left >= (10 * 72) / 25.4 - 1e-8);
  assert.ok(g.bottom >= (10 * 72) / 25.4 - 1e-8);
  const output = exportRasterSize(4000, 6000, g, 150);
  assert.ok(output.width < 1200);
  assert.ok(output.height < 1700);
  const original = pageGeometry(3000, 1500, {
    ...options,
    paper: 'original',
    dpi: 300,
    margins: 25.4,
  });
  assert.equal(original.pageWidth, 864);
  assert.equal(original.pageHeight, 504);
  assert.equal(original.width, 720);
  assert.equal(original.height, 360);
  assert.throws(() => pageGeometry(1, 1, { ...options, dpi: NaN }), /resolution/);
});

test('raster export encodes the selected DPI and OCR remains invisible and searchable', async () => {
  const page = newPage('raster', 'Image', 2400, 3200);
  page.ocr = [{ text: 'żółw OCR', x: 0.1, y: 0.1, width: 0.3, height: 0.06 }];
  const document = documentFor(page, { paper: 'A4', dpi: 72, format: 'png' });
  const pixels = new Uint8ClampedArray(2400 * 3200 * 4).fill(255);
  const output = await assemblePdf(document, new AssetStore(), async () => ({
    width: 2400,
    height: 3200,
    pixels,
  }));
  assert.match(await textOf(output), /żółw OCR/);
  const parsed = await PDFDocument.load(await output.arrayBuffer()),
    images = [...parsed.context.enumerateIndirectObjects()].filter(
      ([, o]) =>
        o instanceof PDFRawStream && o.dict.get(PDFName.of('Subtype'))?.toString() === '/Image',
    );
  assert.equal(images.length, 1);
  assert.ok(images[0][1].dict.lookup(PDFName.of('Width'), PDFNumber).asNumber() <= 596);
  const decoded = decodePDFRawStream(images[0][1]).decode();
  assert.ok(decoded.every((value) => value === 255));
  const inspected = await inspect(output);
  try {
    const ops = await (await inspected.getPage(1)).getOperatorList();
    assert.ok(
      ops.fnArray.some(
        (op, index) => op === pdfjs.OPS.setTextRenderingMode && ops.argsArray[index][0] === 3,
      ),
    );
  } finally {
    await inspected.loadingTask.destroy();
  }
});

test('redaction removes original streams, OCR, covered text overlays and source labels', async () => {
  const { source, assets } = await vectorSource();
  source.name = 'SECRET_FILENAME';
  source.ocr = [{ text: 'SECRET_OCR', x: 0.1, y: 0.1, width: 0.8, height: 0.2 }];
  source.annotations = [
    {
      kind: 'redact',
      points: [
        [0.09, 0.09],
        [0.91, 0.51],
      ],
    },
    { kind: 'text', point: [0.1, 0.1], text: 'SECRET_OVERLAY', size: 0.06 },
  ];
  const pixels = new Uint8ClampedArray(300 * 400 * 4).fill(255);
  let calls = 0;
  const output = await assemblePdf(documentFor(source, { dpi: 72 }), assets, async () => {
    calls++;
    return { width: 300, height: 400, pixels };
  });
  assert.equal(calls, 1);
  assert.equal(await textOf(output), '');
  const parsed = await PDFDocument.load(await output.arrayBuffer());
  assert.ok(!parsed.getPage(0).node.has(PDFName.of('PdfStudioLabel')));
  assert.ok(
    ![...parsed.context.enumerateIndirectObjects()].some(
      ([, o]) =>
        o instanceof PDFRawStream && o.dict.get(PDFName.of('Subtype'))?.toString() === '/Form',
    ),
  );
  const image = [...parsed.context.enumerateIndirectObjects()]
    .map(([, o]) => o)
    .find(
      (o) =>
        o instanceof PDFRawStream && o.dict.get(PDFName.of('Subtype'))?.toString() === '/Image',
    );
  const decoded = decodePDFRawStream(image).decode(),
    width = image.dict.lookup(PDFName.of('Width'), PDFNumber).asNumber();
  assert.deepEqual([...decoded.slice((60 * width + 60) * 3, (60 * width + 60) * 3 + 3)], [0, 0, 0]);
  assert.deepEqual(
    [...decoded.slice((300 * width + 260) * 3, (300 * width + 260) * 3 + 3)],
    [255, 255, 255],
  );
});

test('redaction edges round outward to opaque pixels and do not mutate the source', () => {
  const image = { width: 10, height: 10, pixels: new Uint8ClampedArray(400).fill(255) },
    redact = {
      kind: 'redact',
      points: [
        [0.11, 0.11],
        [0.29, 0.29],
      ],
    };
  const result = burnRedactions(image, [redact]);
  for (const [x, y] of [
    [1, 1],
    [2, 1],
    [1, 2],
    [2, 2],
  ])
    assert.deepEqual(
      [...result.pixels.slice((y * 10 + x) * 4, (y * 10 + x) * 4 + 4)],
      [0, 0, 0, 255],
    );
  assert.deepEqual([...image.pixels.slice(44, 48)], [255, 255, 255, 255]);
  assert.throws(
    () =>
      paintAnnotations(image, [
        {
          kind: 'redact',
          points: [
            [0, 0],
            [NaN, 1],
          ],
        },
      ]),
    /coordinates/,
  );
});

test('actual PDF.js import preserves native page dimensions independently of preview DPI', async () => {
  const source = await vectorSource({ crop: true, rotation: 90 }),
    blob = await source.assets.get(source.source.pdfSourceId),
    assets = new AssetStore();
  const file = new File([blob], 'scan.pdf', { type: 'application/pdf' }),
    pages = await importPdf(file, assets);
  assert.equal(pages.length, 1);
  assert.equal(pages[0].pdfWidth, 240);
  assert.equal(pages[0].pdfHeight, 160);
  assert.equal(pages[0].pdfRotation, 90);
  const output = await assemblePdf(documentFor(pages[0], { dpi: 72 }), assets, noRaster);
  assert.deepEqual((await PDFDocument.load(await output.arrayBuffer())).getPage(0).getSize(), {
    width: 240,
    height: 160,
  });
});

test('a redacted source cannot leak shared PDF resources through another exported page', async () => {
  const { source, assets } = await vectorSource();
  const other = { ...structuredClone(source), id: crypto.randomUUID() };
  source.annotations = [
    {
      kind: 'redact',
      points: [
        [0.1, 0.1],
        [0.9, 0.4],
      ],
    },
  ];
  const document = documentFor(source);
  document.pages.push(other);
  let calls = 0;
  const output = await assemblePdf(document, assets, async () => {
    calls++;
    return { width: 300, height: 400, pixels: new Uint8ClampedArray(300 * 400 * 4).fill(255) };
  });
  assert.equal(calls, 2);
  const parsed = await PDFDocument.load(await output.arrayBuffer());
  assert.ok(
    ![...parsed.context.enumerateIndirectObjects()].some(
      ([, object]) =>
        object instanceof PDFRawStream &&
        object.dict.get(PDFName.of('Subtype'))?.toString() === '/Form',
    ),
  );
});

for (const flattenAnnotations of [false, true]) {
  test(`selected-only ${flattenAnnotations ? 'composed' : 'original-size'} export isolates omitted redactions while preserving unrelated vectors`, async () => {
    const pdf = await PDFDocument.create(),
      font = await pdf.embedFont(StandardFonts.Helvetica),
      pages = [pdf.addPage([300, 400]), pdf.addPage([300, 400])],
      secret = 'SECRET_IN_UNSELECTED_SHARED_FORM';
    const sharedForm = pdf.context.register(
      pdf.context.flateStream(`BT /F1 12 Tf 1 0 0 1 20 100 Tm (${secret}) Tj ET`, {
        Type: 'XObject',
        Subtype: 'Form',
        BBox: [0, 0, 300, 400],
        Resources: { Font: { F1: font.ref } },
      }),
    );
    const resources = pdf.context.register(
      pdf.context.obj({ Font: { F1: font.ref }, XObject: { SharedSecret: sharedForm } }),
    );
    for (const page of pages) page.node.set(PDFName.of('Resources'), resources);
    pages[0].node.set(
      PDFName.of('Contents'),
      pdf.context.register(pdf.context.flateStream('/SharedSecret Do')),
    );
    // The selected sibling never paints the secret, but its shared resource
    // dictionary still makes that Form reachable to a native/vector exporter.
    pages[1].node.set(
      PDFName.of('Contents'),
      pdf.context.register(pdf.context.flateStream('0 0 1 rg 20 20 40 40 re f')),
    );
    const assets = new AssetStore(),
      sourceId = await assets.put(new Blob([await pdf.save()], { type: 'application/pdf' }));
    const sources = pages.map((_, index) =>
      newPage(`preview-${index}`, `Source ${index}`, 300, 400, {
        pdfSourceId: sourceId,
        pdfPage: index,
        pdfWidth: 300,
        pdfHeight: 400,
        pdfAnnotationBaseline: '[]',
        pdfImportedAnnotationIds: [],
      }),
    );
    sources[0].annotations = [
      {
        kind: 'redact',
        points: [
          [0, 0],
          [1, 1],
        ],
      },
    ];
    const unrelated = await vectorSource();
    unrelated.source.pdfSourceId = await assets.put(
      await unrelated.assets.get(unrelated.source.pdfSourceId),
    );
    unrelated.source.pdfAnnotationBaseline = '[]';
    const document = documentFor(sources[0], { dpi: 72, format: 'png', flattenAnnotations });
    document.pages.push(sources[1], unrelated.source);
    const before = structuredClone(document),
      selectedIds = [sources[1].id, unrelated.source.id];
    let rasterCalls = 0;
    const studio = {
      document,
      assets,
      selection: new Set(selectedIds),
      progressUpdate() {},
      processor: {
        async request() {
          assert.fail('A source with an omitted redaction reached native page assembly');
        },
        async call(operation, image) {
          assert.equal(operation, 'process');
          rasterCalls++;
          return image;
        },
      },
    };
    const result = await StudioController.prototype.createPdf.call(studio, true);
    assert.deepEqual(
      document,
      before,
      'Selected export must not change project or redaction history',
    );
    assert.deepEqual([...studio.selection], selectedIds);
    assert.deepEqual(
      result.document.pages.map((page) => page.id),
      selectedIds,
    );
    const saved = await PDFDocument.load(await result.blob.arrayBuffer());
    assert.equal(saved.getPageCount(), 2);
    for (const [, object] of saved.context.enumerateIndirectObjects()) {
      if (!(object instanceof PDFRawStream)) continue;
      const decoded = Buffer.from(decodePDFRawStream(object).decode()).toString('latin1');
      assert.ok(
        !decoded.includes(secret),
        'No reachable output stream may retain the shared secret',
      );
    }
    assert.equal(rasterCalls, 1, 'Only the sibling of the redacted source needs raster isolation');
    assert.match(
      await textOf(result.blob),
      /VECTOR SOURCE/,
      'Unrelated source content stays native',
    );
    const raster = [...saved.context.enumerateIndirectObjects()]
      .map(([, object]) => object)
      .find(
        (object) =>
          object instanceof PDFRawStream &&
          object.dict.get(PDFName.of('Subtype'))?.toString() === '/Image',
      );
    assert.ok(raster, 'The selected sibling is saved as a new raster');
    const width = raster.dict.lookup(PDFName.of('Width'), PDFNumber).asNumber(),
      pixels = decodePDFRawStream(raster).decode();
    assert.deepEqual(
      [...pixels.slice((370 * width + 30) * 3, (370 * width + 30) * 3 + 3)],
      [0, 0, 255],
    );
  });
}

test('quarter-rotated flattened overlays preserve text baselines, local axes and stroke dimensions', async () => {
  const { source, assets } = await vectorSource({ empty: true });
  source.annotations = [
    { kind: 'text', point: [0.2, 0.3], text: 'FIRST\nSECOND', size: 0.06 },
    {
      kind: 'ink',
      points: [
        [0.1, 0.1],
        [0.4, 0.15],
        [0.6, 0.1],
      ],
      width: 0.004,
    },
  ];
  rotatePage(source, 90);
  const output = await assemblePdf(
      documentFor(source, { dpi: 72, flattenAnnotations: true }),
      assets,
      noRaster,
    ),
    pdf = await inspect(output);
  try {
    const page = await pdf.getPage(1),
      text = await page.getTextContent(),
      lines = text.items.filter((item) => ['FIRST', 'SECOND'].includes(item.str));
    assert.equal(lines.length, 2);
    const expected = [
      [0, -18, 18, 0, 262, 240],
      [0, -18, 18, 0, 240.4, 240],
    ];
    for (let i = 0; i < 2; i++)
      for (let j = 0; j < 6; j++)
        assert.ok(
          Math.abs(lines[i].transform[j] - expected[i][j]) < 1e-7,
          `${lines[i].str} transform[${j}] = ${lines[i].transform[j]}`,
        );
    const operators = await page.getOperatorList(),
      widths = operators.fnArray.flatMap((op, index) =>
        op === pdfjs.OPS.setLineWidth ? [operators.argsArray[index][0]] : [],
      );
    assert.ok(widths.some((width) => Math.abs(width - 1.2) < 1e-8));
  } finally {
    await pdf.loadingTask.destroy();
  }
});

test('redacted raster export paints the same rotated text frame and stroke sizing as preview', async () => {
  const { source, assets } = await vectorSource({ empty: true });
  source.annotations = [
    { kind: 'text', point: [0.2, 0.3], text: 'VISIBLE\nROTATED', size: 0.06 },
    {
      kind: 'ink',
      points: [
        [0.1, 0.1],
        [0.4, 0.15],
      ],
      width: 0.004,
    },
    {
      kind: 'redact',
      points: [
        [0.7, 0.7],
        [0.9, 0.9],
      ],
    },
  ];
  rotatePage(source, 90);
  const prepared = {
      width: 400,
      height: 300,
      pixels: new Uint8ClampedArray(400 * 300 * 4).fill(255),
    },
    expected = paintAnnotations(prepared, source.annotations);
  const output = await assemblePdf(documentFor(source, { dpi: 72 }), assets, async () => prepared),
    pdf = await PDFDocument.load(await output.arrayBuffer());
  const image = [...pdf.context.enumerateIndirectObjects()]
    .map(([, object]) => object)
    .find(
      (object) =>
        object instanceof PDFRawStream &&
        object.dict.get(PDFName.of('Subtype'))?.toString() === '/Image',
    );
  assert.equal(image.dict.lookup(PDFName.of('Width'), PDFNumber).asNumber(), 400);
  assert.equal(image.dict.lookup(PDFName.of('Height'), PDFNumber).asNumber(), 300);
  const rgb = decodePDFRawStream(image).decode();
  assert.equal(rgb.length, 400 * 300 * 3);
  for (let i = 0, j = 0; i < expected.pixels.length; i += 4, j += 3)
    assert.deepEqual([...rgb.subarray(j, j + 3)], [...expected.pixels.subarray(i, i + 3)]);
  assert.equal(await textOf(output), '');
});

test('native review annotations expose appearances, Unicode comments and threaded replies to PDF.js', async () => {
  const { createAnnotation, addReply, setAnnotationResolved } = await import(
    '../web/lib/annotations.js'
  );
  const { readNativeAnnotations } = await import('../web/lib/pdf-annotations.js');
  const { source, assets } = await vectorSource({ empty: true });
  let note = createAnnotation('note', {
    point: [0.05, 0.05],
    author: 'Wiesław',
    subject: 'Review',
    contents: 'Zażółć — review this table',
  });
  note = addReply(note, 'First response', { author: 'Reviewer' });
  note = addReply(note, 'Nested response', { author: 'Owner', inReplyTo: note.replies[0].id });
  note = setAnnotationResolved(note, true);
  source.annotations = [
    note,
    createAnnotation('text', { point: [0.12, 0.12], text: 'Editable text', size: 0.035 }),
    createAnnotation('text-box', {
      points: [
        [0.1, 0.25],
        [0.45, 0.35],
      ],
      text: 'Text box',
    }),
    createAnnotation('callout', {
      points: [
        [0.55, 0.25],
        [0.9, 0.35],
      ],
      text: 'Callout',
    }),
    createAnnotation('arrow', {
      points: [
        [0.1, 0.45],
        [0.4, 0.5],
      ],
    }),
    createAnnotation('ellipse', {
      points: [
        [0.6, 0.45],
        [0.85, 0.55],
      ],
      fill: '#ffeecc',
    }),
    createAnnotation('polygon', {
      points: [
        [0.1, 0.6],
        [0.3, 0.55],
        [0.4, 0.7],
      ],
      fill: '#ccffdd',
    }),
    createAnnotation('polyline', {
      points: [
        [0.5, 0.6],
        [0.65, 0.55],
        [0.8, 0.7],
      ],
    }),
    createAnnotation('highlight', {
      points: [
        [0.1, 0.75],
        [0.45, 0.79],
      ],
    }),
    createAnnotation('underline', {
      points: [
        [0.5, 0.75],
        [0.9, 0.79],
      ],
    }),
    createAnnotation('strikeout', {
      points: [
        [0.1, 0.81],
        [0.45, 0.85],
      ],
    }),
    createAnnotation('squiggly', {
      points: [
        [0.5, 0.81],
        [0.9, 0.85],
      ],
    }),
    createAnnotation('stamp', { point: [0.1, 0.9], text: 'APPROVED', size: 0.025 }),
  ];
  const output = await assemblePdf(documentFor(source, { dpi: 72 }), assets, noRaster),
    parsed = await PDFDocument.load(await output.arrayBuffer()),
    page = parsed.getPage(0),
    native = page.node.Annots();
  assert.equal(parsed.getPageCount(), 1);
  assert.equal(native.size(), source.annotations.length + 3);
  for (let i = 0; i < source.annotations.length; i++) {
    const a = source.annotations[i],
      dict = native
        .asArray()
        .map((ref) => parsed.context.lookup(ref))
        .find((dict) => dict.get(PDFName.of('NM'))?.decodeText?.() === a.id);
    assert.ok(dict);
    assert.equal(
      dict
        .lookup(PDFName.of('AP'), PDFDict)
        .lookup(PDFName.of('N'))
        .dict.get(PDFName.of('Subtype'))
        .toString(),
      '/Form',
    );
  }
  const pdf = await inspect(output);
  try {
    const view = await pdf.getPage(1),
      items = await view.getAnnotations({ intent: 'display' });
    assert.ok(items.some((a) => a.subtype === 'Text' && a.contentsObj?.str.includes('Zażółć')));
    assert.ok(items.some((a) => a.subtype === 'FreeText'));
    assert.ok(items.some((a) => a.subtype === 'Circle'));
    assert.ok(items.some((a) => a.subtype === 'Squiggly'));
    const restored = readNativeAnnotations(page, view.getViewport({ scale: 1 }));
    assert.equal(restored.annotations.length, source.annotations.length);
    assert.deepEqual(restored.warnings, []);
    const restoredNote = restored.annotations.find((a) => a.id === note.id);
    assert.equal(restoredNote.author, 'Wiesław');
    assert.equal(restoredNote.contents, note.contents);
    assert.equal(restoredNote.replies.length, 2);
    assert.equal(restoredNote.replies[1].inReplyTo, restoredNote.replies[0].id);
    assert.equal(restoredNote.resolved, true);
    assert.equal(restoredNote.status, 'completed');
  } finally {
    await pdf.loadingTask.destroy();
  }
});

test('native import retains originals and removes deleted imported appearances without rasterizing vectors', async () => {
  const { createAnnotation } = await import('../web/lib/annotations.js');
  const original = await vectorSource();
  const removed = createAnnotation('text', {
      point: [0.15, 0.2],
      text: 'DELETE_THIS_REVIEW',
      contents: 'DELETE_THIS_COMMENT',
    }),
    kept = createAnnotation('note', { point: [0.6, 0.2], contents: 'KEEP_THIS_COMMENT' });
  original.source.annotations = [removed, kept];
  const input = await assemblePdf(
      documentFor(original.source, { dpi: 72 }),
      original.assets,
      noRaster,
    ),
    assets = new AssetStore(),
    pages = await importPdf(new File([input], 'review.pdf', { type: 'application/pdf' }), assets);
  assert.equal(pages[0].annotations.length, 2);
  assert.equal(pages[0].pdfImportedAnnotationIds.length, 2);
  assert.deepEqual(
    new Uint8Array(await (await assets.get(pages[0].pdfSourceId)).arrayBuffer()),
    new Uint8Array(await input.arrayBuffer()),
  );
  pages[0].annotations = pages[0].annotations.filter((a) => a.id !== removed.id);
  const output = await assemblePdf(documentFor(pages[0], { dpi: 72 }), assets, noRaster),
    parsed = await PDFDocument.load(await output.arrayBuffer()),
    annots = parsed.getPage(0).node.Annots();
  assert.equal(annots.size(), 1);
  assert.equal(annots.lookup(0, PDFDict).get(PDFName.of('NM')).decodeText(), kept.id);
  assert.match(await textOf(output), /VECTOR SOURCE/);
  for (const [, object] of parsed.context.enumerateIndirectObjects())
    if (object instanceof PDFDict)
      assert.notEqual(object.get(PDFName.of('Contents'))?.decodeText?.(), 'DELETE_THIS_REVIEW');
  const flat = await assemblePdf(
      documentFor({ ...pages[0], annotations: [removed] }, { dpi: 72, flattenAnnotations: true }),
      assets,
      noRaster,
    ),
    flatParsed = await PDFDocument.load(await flat.arrayBuffer());
  assert.equal(flatParsed.getPage(0).node.Annots()?.size() || 0, 0);
  assert.match(await textOf(flat), /DELETE_THIS_REVIEW/);
});

test('duplicate native PDF names are normalized before review validation while reply references stay attached', async () => {
  const { readNativeAnnotations } = await import('../web/lib/pdf-annotations.js');
  const pdf = await PDFDocument.create(),
    page = pdf.addPage([200, 300]);
  const record = (x, contents, extra = {}) =>
    pdf.context.register(
      pdf.context.obj({
        Type: 'Annot',
        Subtype: 'Text',
        Rect: [x, 200, x + 20, 220],
        NM: PDFHexString.fromText('duplicate-name'),
        Contents: PDFHexString.fromText(contents),
        ...extra,
      }),
    );
  const a = record(20, 'First'),
    b = record(70, 'Second'),
    reply = record(20, 'Reply', { IRT: a, RT: 'R' });
  page.node.set(PDFName.of('Annots'), pdf.context.obj([a, b, reply]));
  const result = readNativeAnnotations(page, {
    width: 200,
    height: 300,
    transform: [1, 0, 0, -1, 0, 300],
    convertToViewportPoint: (x, y) => [x, 300 - y],
  });
  assert.equal(result.annotations.length, 2);
  const [first, second] = result.annotations;
  assert.notEqual(first.id, second.id);
  assert.equal(first.replies.length, 1);
  assert.notEqual(first.replies[0].id, first.id);
  assert.notEqual(first.replies[0].id, second.id);
  assert.equal(first.replies[0].inReplyTo, first.id);
  assert.equal(result.importedIds.length, 3);
});

test('native standard style edits override private metadata and custom stamp artwork stays in source', async () => {
  const { createAnnotation } = await import('../web/lib/annotations.js');
  const { readNativeAnnotations } = await import('../web/lib/pdf-annotations.js');
  const { source, assets } = await vectorSource();
  const text = createAnnotation('text-box', {
    points: [
      [0.2, 0.2],
      [0.6, 0.4],
    ],
    text: 'Editable style',
    borderStyle: 'none',
  });
  const polyline = createAnnotation('polyline', {
    points: [
      [0.2, 0.6],
      [0.4, 0.7],
      [0.7, 0.6],
    ],
    startEnding: 'circle',
    endEnding: 'closed-arrow',
  });
  const stamp = createAnnotation('stamp', { point: [0.2, 0.8], text: 'Custom artwork' });
  source.annotations = [text, polyline, stamp];
  const output = await assemblePdf(documentFor(source, { dpi: 72 }), assets, noRaster);
  const parsed = await PDFDocument.load(await output.arrayBuffer()),
    page = parsed.getPage(0);
  const dictionaries = page.node
    .Annots()
    .asArray()
    .map((ref) => [ref, parsed.context.lookup(ref)]);
  const byId = (id) =>
    dictionaries.find(([, dict]) => dict.get(PDFName.of('NM'))?.decodeText?.() === id);
  const textDict = byId(text.id)[1],
    border = textDict.lookup(PDFName.of('BS'), PDFDict);
  assert.equal(border.get(PDFName.of('W')).asNumber(), 0);
  border.set(PDFName.of('W'), PDFNumber.of(5));
  border.set(PDFName.of('S'), PDFName.of('D'));
  textDict.set(PDFName.of('DA'), PDFString.of('/DejaVu 20 Tf 1 0 0 rg'));
  textDict.set(PDFName.of('Rotate'), PDFNumber.of(270));
  const [stampRef, stampDict] = byId(stamp.id);
  stampDict.delete(PDFName.of('PdfStudioGeometry'));
  const pdf = await inspect(output);
  try {
    const viewport = (await pdf.getPage(1)).getViewport({ scale: 1 });
    const imported = readNativeAnnotations(page, viewport),
      edited = imported.annotations.find((a) => a.id === text.id);
    assert.equal(edited.width, 5 / viewport.width);
    assert.equal(edited.size, 20 / viewport.width);
    assert.equal(edited.rotation, 90);
    assert.equal(edited.color, '#ff0000');
    assert.equal(edited.borderStyle, 'dashed');
    const restoredLine = imported.annotations.find((a) => a.id === polyline.id);
    assert.equal(restoredLine.startEnding, 'circle');
    assert.equal(restoredLine.endEnding, 'closed-arrow');
    assert.equal(
      imported.annotations.some((a) => a.id === stamp.id),
      false,
    );
    assert.equal(imported.importedIds.includes(stampRef.toString()), false);
    assert.ok(imported.warnings.some((message) => /custom stamp artwork/.test(message)));
  } finally {
    await pdf.loadingTask.destroy();
  }
});

test('original-document save preserves exact untouched bytes, interactive forms and unknown catalog data', async () => {
  const pdf = await PDFDocument.create();
  const page = pdf.addPage([420, 600]);
  page.drawText('Native editable source text', { x: 40, y: 540 });
  const field = pdf.getForm().createTextField('customer.name');
  field.setText('Ada Lovelace');
  field.addToPage(page, { x: 40, y: 450, width: 240, height: 30 });
  pdf.catalog.set(PDFName.of('PrivateExtension'), PDFString.of('preserve-me'));
  await pdf.attach(new Uint8Array([1, 2, 3]), 'evidence.bin');
  const bytes = await pdf.save();
  const assets = new AssetStore();
  const imported = await importPdf(
    new File([bytes], 'Form.pdf', { type: 'application/pdf' }),
    assets,
  );
  const doc = documentFor(imported[0]);
  assert.ok(originalSaveCandidate(doc));
  const untouched = await saveOriginalPdf(doc, assets);
  assert.deepEqual(new Uint8Array(await untouched.arrayBuffer()), bytes);
  doc.pages[0].annotations.push(
    createAnnotation('note', { point: [0.3, 0.3], contents: 'Review this field' }),
  );
  const saved = await saveOriginalPdf(doc, assets, { loadFont: async () => fontBytes });
  const parsed = await PDFDocument.load(await saved.arrayBuffer());
  assert.equal(parsed.getForm().getTextField('customer.name').getText(), 'Ada Lovelace');
  assert.equal(parsed.catalog.get(PDFName.of('PrivateExtension')).decodeText(), 'preserve-me');
  assert.ok(parsed.catalog.get(PDFName.of('Names')));
  assert.match(await textOf(saved), /Native editable source text/);
  const roundtrip = await importPdf(
    new File([saved], 'Reviewed.pdf', { type: 'application/pdf' }),
    assets,
  );
  assert.equal(
    roundtrip[0].annotations.find((a) => a.kind === 'note').contents,
    'Review this field',
  );
});

test('original-document annotation coordinates survive rotated pages and nonzero page origins', async () => {
  const pdf = await PDFDocument.create();
  const page = pdf.addPage([600, 800]);
  page.setMediaBox(30, 50, 600, 800);
  page.setCropBox(50, 80, 500, 700);
  page.setRotation(degrees(90));
  page.drawText('Rotated original', { x: 80, y: 700 });
  const assets = new AssetStore();
  const imported = await importPdf(
    new File([await pdf.save()], 'Rotated.pdf', { type: 'application/pdf' }),
    assets,
  );
  const doc = documentFor(imported[0]);
  const marker = createAnnotation('rectangle', {
    points: [
      [0.15, 0.2],
      [0.45, 0.5],
    ],
    color: '#ff0000',
    width: 0.002,
  });
  doc.pages[0].annotations.push(marker);
  const output = await saveOriginalPdf(doc, assets, { loadFont: async () => fontBytes });
  const roundtrip = await importPdf(
    new File([output], 'Rotated-review.pdf', { type: 'application/pdf' }),
    assets,
  );
  const actual = roundtrip[0].annotations.find((a) => a.id === marker.id);
  assert.ok(actual);
  const sorted = actual.points.slice().sort((a, b) => a[0] - b[0]);
  assert.ok(Math.abs(sorted[0][0] - 0.15) < 0.002);
  assert.ok(Math.abs(sorted[0][1] - 0.2) < 0.002);
  const parsed = await PDFDocument.load(await output.arrayBuffer());
  assert.equal(parsed.getPage(0).getRotation().angle, 90);
  assert.deepEqual(parsed.getPage(0).getCropBox(), page.getCropBox());
});

test('original-document saving refuses signed-content changes and raster redactions use export', async () => {
  const pdf = await PDFDocument.create();
  pdf.addPage([300, 400]);
  pdf.catalog.set(
    PDFName.of('TestSignature'),
    pdf.context.register(
      pdf.context.obj({ Type: 'Sig', ByteRange: [0, 1, 2, 3], Contents: PDFHexString.of('00') }),
    ),
  );
  const assets = new AssetStore();
  const imported = await importPdf(
    new File([await pdf.save()], 'Signed.pdf', { type: 'application/pdf' }),
    assets,
  );
  const doc = documentFor(imported[0]);
  assert.ok(await saveOriginalPdf(doc, assets));
  doc.pages[0].annotations.push(
    createAnnotation('note', { point: [0.2, 0.2], contents: 'Change' }),
  );
  await assert.rejects(
    saveOriginalPdf(doc, assets, { loadFont: async () => fontBytes }),
    /digital signature/,
  );
  doc.pages[0].annotations = [
    createAnnotation('redact', {
      points: [
        [0.1, 0.1],
        [0.3, 0.3],
      ],
    }),
  ];
  assert.equal(originalSaveCandidate(doc), false);
});

test('OCR on an original PDF takes the searchable composed-export path', async () => {
  const page = newPage('preview', 'OCR page', 300, 400, {
    pdfSourceId: 'original',
    pdfPage: 0,
    pdfAnnotationBaseline: '[]',
  });
  const doc = documentFor(page);
  assert.equal(originalSaveCandidate(doc), true);
  page.ocr = [{ text: 'Recovered scan text', bounds: [0.1, 0.1, 0.4, 0.1] }];
  assert.equal(originalSaveCandidate(doc), false);
  assert.equal(
    await saveOriginalPdf(doc, {
      get() {
        throw new Error('Native save must not read a source for OCR export');
      },
    }),
    null,
  );
});
