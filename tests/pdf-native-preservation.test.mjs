import test from 'node:test';
import assert from 'node:assert/strict';
import { PDFDocument, PDFName, PDFDict, PDFString } from 'pdf-lib';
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
