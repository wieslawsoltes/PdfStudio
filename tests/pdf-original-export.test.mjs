import test, { after } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, mkdir, copyFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { createCanvas, ImageData, DOMMatrix, Path2D } from '@napi-rs/canvas';
import { PDFDocument, PDFName, PDFHexString } from 'pdf-lib';
import { newDocument, newPage } from '../web/lib/model.js';
import { createAnnotation } from '../web/lib/annotations.js';
import { saveOriginalPdf } from '../web/lib/pdf-native-save.js';
import { pdfSourcePageCount, clearPdfRenderCache, pdfRenderStatistics } from '../web/lib/pdf.js';
import { AssetStore } from '../web/lib/storage.js';

const temporary = await mkdtemp(join(tmpdir(), 'pdf-studio-original-export-'));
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
    createElement: () => createCanvas(1, 1),
  },
});
await import('pdfjs-dist/legacy/build/pdf.mjs');
const stores = new Set();
after(async () => {
  await Promise.all([...stores].map(clearPdfRenderCache));
  await rm(temporary, { recursive: true, force: true });
});

async function fixture({ pages = 2, payload = 0, signed = false, incremental = false } = {}) {
  const pdf = await PDFDocument.create();
  for (let index = 0; index < pages; index++) pdf.addPage([300 + index * 20, 400]);
  pdf.setTitle('Original title');
  if (payload)
    pdf.catalog.set(
      PDFName.of('RetainedPayload'),
      pdf.context.register(pdf.context.stream(new Uint8Array(payload).fill(65))),
    );
  if (signed)
    pdf.catalog.set(
      PDFName.of('SignatureFixture'),
      pdf.context.register(
        pdf.context.obj({ Type: 'Sig', ByteRange: [0, 1, 2, 3], Contents: PDFHexString.of('00') }),
      ),
    );
  const bytes = await pdf.save({ useObjectStreams: false, updateFieldAppearances: false });
  if (!incremental) return new Blob([bytes], { type: 'application/pdf' });
  const previous = /startxref\s+(\d+)\s+%%EOF/.exec(
      new TextDecoder().decode(bytes.slice(-1000)),
    )[1],
    object = pdf.context.largestObjectNumber + 1,
    append = new TextEncoder().encode(`\n${object} 0 obj\n<< /ImportedRevision true >>\nendobj\n`),
    offset = bytes.length + append.length,
    trailer = new TextEncoder().encode(
      `xref\n${object} 1\n${String(bytes.length + 1).padStart(10, '0')} 00000 n \ntrailer\n<< /Size ${object + 1} /Root ${pdf.context.trailerInfo.Root} /Prev ${previous} >>\nstartxref\n${offset}\n%%EOF\n`,
    );
  return new Blob([bytes, append, trailer], { type: 'application/pdf' });
}
function model(count, sourceId = 'source') {
  const document = newDocument();
  document.pages = Array.from({ length: count }, (_, pdfPage) =>
    newPage(sourceId, 'Page', 300, 400, {
      pdfSourceId: sourceId,
      pdfPage,
      pdfAnnotationBaseline: '[]',
    }),
  );
  return document;
}
function memory(source) {
  const assets = {
    get: async (id) => {
      assert.equal(id, 'source');
      return source;
    },
  };
  stores.add(assets);
  return assets;
}
function guardFullRead(source) {
  Object.defineProperty(source, 'arrayBuffer', {
    value: () => {
      throw new Error('Unexpected full-source read');
    },
  });
  return source;
}

test('unchanged native export returns the exact Blob using source range facts without page enumeration', async (t) => {
  const original = guardFullRead(
      await fixture({ payload: 2 * 1024 * 1024, signed: true, incremental: true }),
    ),
    assets = memory(original),
    document = model(2);
  const output = await saveOriginalPdf(document, assets, {
    sourcePageCount: (id) => pdfSourcePageCount(id, assets),
  });
  assert.equal(output, original);
  const first = pdfRenderStatistics(assets);
  assert.equal(first.opens, 1);
  assert.equal(first.fullSourceReads, 0);
  assert.equal(first.metadataPages, 0);
  assert.equal(first.renders, 0);
  assert.equal(first.reviewParses, 0);
  assert.ok(first.rangeReads > 0);
  assert.ok(first.sourceReadBytes < 200 * 1024, `${first.sourceReadBytes} range bytes`);
  assert.equal(
    await saveOriginalPdf(document, assets, {
      sourcePageCount: (id) => pdfSourcePageCount(id, assets),
    }),
    original,
  );
  assert.equal(pdfRenderStatistics(assets).sourceReadBytes, first.sourceReadBytes);
  assert.equal(pdfRenderStatistics(assets).opens, 1);
  t.diagnostic(
    JSON.stringify({
      sourceBytes: original.size,
      coldReadBytes: first.sourceReadBytes,
      warmAdditionalReadBytes: pdfRenderStatistics(assets).sourceReadBytes - first.sourceReadBytes,
      fullSourceReads: first.fullSourceReads,
    }),
  );
});

test('selected prefixes cannot use manifest page counts to export omitted source pages', async () => {
  const original = await fixture(),
    assets = memory(original),
    document = model(1);
  document.pdfPageCount = 1;
  document.pages[0].pdfPageCount = 1;
  assert.equal(
    await saveOriginalPdf(document, assets, {
      sourcePageCount: (id) => pdfSourcePageCount(id, assets),
    }),
    null,
  );
});

test('native export rejects invalid source facts and metadata before reading whole source bytes', async () => {
  const original = guardFullRead(await fixture()),
    assets = memory(original),
    document = model(2);
  for (const count of [0, -1, 1.5, NaN, '2'])
    await assert.rejects(
      saveOriginalPdf(document, assets, { sourcePageCount: () => count }),
      /invalid page count/,
    );
  for (const patch of [[], { title: 7 }, { unexpected: 'field' }]) {
    document.pdfMetadata = patch;
    await assert.rejects(
      saveOriginalPdf(document, assets, {
        sourcePageCount: () => {
          throw new Error('Must validate metadata first');
        },
      }),
      /metadata patch/,
    );
  }
});

test('metadata, rotation, reviews and order retain the mutation path even with trusted source facts available', async () => {
  for (const change of ['metadata', 'rotation', 'review', 'order']) {
    const original = await fixture(),
      assets = memory(original),
      document = model(2);
    if (change === 'metadata') document.pdfMetadata = { title: 'Export title' };
    else if (change === 'rotation') document.pages[0].rotation = 90;
    else if (change === 'review')
      document.pages[0].annotations.push(
        createAnnotation('rectangle', {
          points: [
            [0.1, 0.1],
            [0.3, 0.2],
          ],
        }),
      );
    else document.pages.reverse();
    const output = await saveOriginalPdf(document, assets, {
        sourcePageCount: () => {
          throw new Error('Changed source views must not take the fast path');
        },
      }),
      pdf = await PDFDocument.load(await output.arrayBuffer());
    assert.notEqual(output, original);
    if (change === 'metadata') assert.equal(pdf.getTitle(), 'Export title');
    else if (change === 'rotation') assert.equal(pdf.getPage(0).getRotation().angle, 90);
    else if (change === 'review') assert.equal(pdf.getPage(0).node.Annots().size(), 1);
    else assert.equal(pdf.getPage(0).getWidth(), 320);
  }
});

test('compaction applies only to proven app revisions and runs once before unchanged or mutated export', async () => {
  const assets = new AssetStore({ indexedDBImpl: null });
  stores.add(assets);
  const original = await fixture({ pages: 1, signed: true });
  await assets.put(original, 'signed-import');
  const compact = await fixture({ pages: 1 });
  await assets.put(compact, 'native-base');
  await assets.putRevision('native-base', new Blob(['\n% App working revision\n']), {
    id: 'working',
    baseSize: compact.size,
  });
  const working = guardFullRead(await assets.get('working'));
  let compactions = 0;
  const options = {
    sourcePageCount: (id) => pdfSourcePageCount(id, assets),
    compactSource: async (id, blob) => {
      if (!(await assets.revisionInfo(id)).appended) return blob;
      assert.equal(blob, working);
      compactions++;
      return compact;
    },
  };
  assert.equal(await saveOriginalPdf(model(1, 'signed-import'), assets, options), original);
  assert.equal(compactions, 0);
  const document = model(1, 'working');
  // The count callback can use the source reader's warm fact; the source
  // compaction callback is the sole owner of historical native bytes.
  assert.equal(
    await saveOriginalPdf(document, assets, { ...options, sourcePageCount: () => 1 }),
    compact,
  );
  assert.equal(compactions, 1);
  document.pdfMetadata = { title: 'Updated after checkpoint' };
  const output = await saveOriginalPdf(document, assets, options);
  assert.equal(compactions, 2);
  assert.equal(
    (await PDFDocument.load(await output.arrayBuffer())).getTitle(),
    'Updated after checkpoint',
  );
  assert.equal(await assets.get('working'), working);
  assert.equal(await assets.get('signed-import'), original);
});

test('no-op metadata comparison reuses one compact source and legacy callers retain exact original identity', async () => {
  const original = await fixture(),
    assets = memory(original),
    document = model(2);
  assert.equal(await saveOriginalPdf(document, assets), original);
  document.pdfMetadata = { title: 'Original title' };
  let calls = 0;
  assert.equal(
    await saveOriginalPdf(document, assets, {
      compactSource: () => {
        calls++;
        return original;
      },
    }),
    original,
  );
  assert.equal(calls, 1);
});

test('source fact cancellation does not poison a concurrent lease, and project clear discards stale facts', async () => {
  const original = await fixture(),
    loaded = Promise.withResolvers(),
    controller = new AbortController();
  const assets = { get: () => loaded.promise };
  stores.add(assets);
  const first = pdfSourcePageCount('source', assets, { signal: controller.signal }),
    rejected = assert.rejects(first, { name: 'AbortError' }),
    second = pdfSourcePageCount('source', assets);
  controller.abort();
  await rejected;
  loaded.resolve(original);
  assert.equal(await second, 2);
  assert.equal(pdfRenderStatistics(assets).opens, 1);

  const pending = Promise.withResolvers(),
    staleAssets = { get: () => pending.promise };
  stores.add(staleAssets);
  const stale = pdfSourcePageCount('source', staleAssets),
    staleRejected = assert.rejects(stale, { name: 'AbortError' });
  await Promise.resolve();
  await clearPdfRenderCache(staleAssets);
  pending.resolve(original);
  await staleRejected;
  assert.equal(pdfRenderStatistics(staleAssets).documents, 0);
});
