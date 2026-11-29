import test from 'node:test';
import assert from 'node:assert/strict';
import { PDFDocument, PDFName, PDFDict, PDFString, PDFHexString } from 'pdf-lib';
import { saveOriginalPdf } from '../web/lib/pdf-native-save.js';
import { newDocument, newPage } from '../web/lib/model.js';

function modelFor(bytes, order) {
  const document = newDocument();
  document.pages = order.map((index) =>
    newPage(`preview-${index}`, `Page ${index}`, 300, 400, {
      pdfSourceId: 'source',
      pdfPage: index,
      pdfAnnotationBaseline: '[]',
    }),
  );
  return { document, assets: { get: async () => new Blob([bytes], { type: 'application/pdf' }) } };
}

test('original PDF page reordering preserves inherited geometry, rotation and complete resources', async () => {
  const pdf = await PDFDocument.create();
  const leaves = [pdf.addPage([300, 400]), pdf.addPage([500, 600])];
  for (const [index, page] of leaves.entries()) page.drawText(`Page ${index}`, { x: 10, y: 20 });
  const root = pdf.catalog.Pages();
  const rootRef = pdf.catalog.get(PDFName.of('Pages'));
  const resourceRefs = [];
  const branches = leaves.map((page, index) => {
    const resources = page.node.Resources();
    resources.set(PDFName.of('PrivateResourceKey'), PDFString.of(`retained-${index}`));
    const resourcesRef = pdf.context.register(resources);
    resourceRefs.push(resourcesRef.toString());
    const branch = pdf.context.register(
      pdf.context.obj({
        Type: 'Pages',
        Parent: rootRef,
        Kids: [page.ref],
        Count: 1,
        MediaBox: [20, 30, 320 + index * 200, 430 + index * 200],
        CropBox: [30, 40, 300 + index * 200, 410 + index * 200],
        Resources: resourcesRef,
        Rotate: index * 90,
      }),
    );
    page.node.set(PDFName.of('Parent'), branch);
    for (const key of ['MediaBox', 'CropBox', 'Resources', 'Rotate'])
      page.node.delete(PDFName.of(key));
    return branch;
  });
  root.set(PDFName.of('Kids'), pdf.context.obj(branches));
  const bytes = await pdf.save({ updateFieldAppearances: false });
  const before = await PDFDocument.load(bytes);
  const expected = before.getPages().map((page) => ({
    media: page.getMediaBox(),
    crop: page.getCropBox(),
    rotation: page.getRotation(),
    contents: page.node.Contents().toString(),
  }));
  const { document, assets } = modelFor(bytes, [1, 0]);
  const output = await saveOriginalPdf(document, assets);
  const actual = await PDFDocument.load(await output.arrayBuffer());
  for (const [index, originalIndex] of [1, 0].entries()) {
    const page = actual.getPage(index);
    assert.deepEqual(page.getMediaBox(), expected[originalIndex].media);
    assert.deepEqual(page.getCropBox(), expected[originalIndex].crop);
    assert.deepEqual(page.getRotation(), expected[originalIndex].rotation);
    assert.equal(page.node.Contents().toString(), expected[originalIndex].contents);
    assert.equal(page.node.get(PDFName.of('Resources')).toString(), resourceRefs[originalIndex]);
    assert.equal(
      page.node.Resources().get(PDFName.of('PrivateResourceKey')).decodeText(),
      `retained-${originalIndex}`,
    );
    assert.ok(page.node.Resources().lookup(PDFName.of('Font'), PDFDict).keys().length > 0);
  }
});

async function metadataFixture({ signed = false } = {}) {
  const pdf = await PDFDocument.create();
  pdf.addPage([300, 400]);
  pdf.setTitle('Original title');
  pdf.setAuthor('Original author');
  pdf.setSubject('Original subject');
  pdf.setKeywords(['original', 'keywords']);
  pdf.setCreator('Original creator');
  if (signed)
    pdf.catalog.set(
      PDFName.of('SignatureFixture'),
      pdf.context.register(
        pdf.context.obj({
          Type: 'Sig',
          ByteRange: [0, 1, 2, 3],
          Contents: PDFHexString.of('00'),
        }),
      ),
    );
  const bytes = await pdf.save({ updateFieldAppearances: false });
  return { bytes, ...modelFor(bytes, [0]) };
}

test('original saves preserve source metadata and exact bytes unless a real override was requested', async () => {
  const { bytes, document, assets } = await metadataFixture();
  // Project title starts as a file name; it must not implicitly replace an
  // existing embedded PDF title just because the document was imported.
  document.title = 'Imported file name';
  let output = await saveOriginalPdf(document, assets);
  assert.deepEqual(new Uint8Array(await output.arrayBuffer()), bytes);
  document.pdfMetadata = {
    title: 'Original title',
    author: 'Original author',
    keywords: 'original keywords',
  };
  document.export.subject = 'Original subject';
  output = await saveOriginalPdf(document, assets);
  assert.deepEqual(new Uint8Array(await output.arrayBuffer()), bytes);
});

test('explicit metadata and export overrides save without loading annotation fonts', async () => {
  const { document, assets } = await metadataFixture();
  document.pdfMetadata = { title: 'Renamed PDF', author: 'Property author', keywords: '' };
  document.export.author = 'Export author';
  document.export.subject = 'Export subject';
  const output = await saveOriginalPdf(document, assets, {
    loadFont: () => {
      throw new Error('Metadata-only changes must not require a font');
    },
  });
  const actual = await PDFDocument.load(await output.arrayBuffer());
  assert.equal(actual.getTitle(), 'Renamed PDF');
  assert.equal(actual.getAuthor(), 'Export author');
  assert.equal(actual.getSubject(), 'Export subject');
  assert.equal(actual.getKeywords(), '');
  assert.equal(actual.getCreator(), 'Original creator');
});

test('explicit empty metadata clears source values and signed metadata changes are gated', async () => {
  const { document, assets } = await metadataFixture();
  document.pdfMetadata = { title: '', author: '', subject: '', keywords: '' };
  const actual = await PDFDocument.load(
    await (await saveOriginalPdf(document, assets)).arrayBuffer(),
  );
  for (const value of [
    actual.getTitle(),
    actual.getAuthor(),
    actual.getSubject(),
    actual.getKeywords(),
  ])
    assert.equal(value, '');
  const signed = await metadataFixture({ signed: true });
  signed.document.pdfMetadata = { title: 'Original title' };
  assert.deepEqual(
    new Uint8Array(await (await saveOriginalPdf(signed.document, signed.assets)).arrayBuffer()),
    signed.bytes,
  );
  signed.document.export.author = 'Changed author';
  await assert.rejects(saveOriginalPdf(signed.document, signed.assets), /digital signature/);
});

test('invalid native metadata patches are rejected before serialization', async () => {
  const { document, assets } = await metadataFixture();
  for (const patch of [
    [],
    { title: 42 },
    { unrecognized: 'value' },
    { title: 'x'.repeat(100001) },
  ]) {
    document.pdfMetadata = patch;
    await assert.rejects(saveOriginalPdf(document, assets), /metadata patch/);
  }
});
