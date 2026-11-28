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
import { assemblePdf, importPdf, pageGeometry, exportRasterSize } from '../web/lib/pdf.js';
import { newDocument, newPage, rotatePage } from '../web/lib/model.js';
import { AssetStore } from '../web/lib/storage.js';
import { paintAnnotations, burnRedactions } from '../web/lib/annotations.js';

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

test('quarter-rotated vector overlays preserve text baselines, local axes and stroke dimensions', async () => {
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
  const output = await assemblePdf(documentFor(source, { dpi: 72 }), assets, noRaster),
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
