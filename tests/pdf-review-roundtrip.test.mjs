import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { PDFDocument, PDFName, PDFString, PDFHexString, StandardFonts } from 'pdf-lib';
import { readNativeAnnotations } from '../web/lib/pdf-annotations.js';
import { reconcileNativeAnnotations } from '../web/lib/pdf-review-save.js';
import { saveOriginalPdf } from '../web/lib/pdf-native-save.js';
import { newDocument, newPage, rotatePage } from '../web/lib/model.js';
import { updateReply } from '../web/lib/annotations.js';

const key = PDFName.of;
const geometry = { left: 0, bottom: 0, width: 300, height: 400, pageWidth: 300, pageHeight: 400 };
const viewport = {
  transform: [1, 0, 0, -1, 0, 400],
  width: 300,
  height: 400,
  rotation: 0,
  convertToViewportPoint: (x, y) => [x, 400 - y],
};

async function fixture() {
  const pdf = await PDFDocument.create();
  const page = pdf.addPage([300, 400]);
  const appearance = (paint) =>
    pdf.context.register(
      pdf.context.flateStream(paint, {
        Type: 'XObject',
        Subtype: 'Form',
        BBox: [0, 0, 24, 24],
        Resources: {},
      }),
    );
  const rootAppearance = appearance('0.1 0.6 0.8 rg 1 1 22 22 re f');
  const replyAppearance = appearance('0.8 0.3 0.1 rg 2 2 20 20 re f');
  const root = pdf.context.register(
    pdf.context.obj({
      Type: 'Annot',
      Subtype: 'Text',
      Rect: [30, 300, 54, 324],
      NM: PDFHexString.fromText('root-review'),
      Contents: PDFHexString.fromText('Source root'),
      T: PDFHexString.fromText('Source reviewer'),
      Name: 'Help',
      F: 4,
      AP: { N: rootAppearance },
      P: page.ref,
    }),
  );
  const reply = pdf.context.register(
    pdf.context.obj({
      Type: 'Annot',
      Subtype: 'Text',
      Rect: [65, 280, 89, 304],
      NM: PDFHexString.fromText('reply-review'),
      Contents: PDFHexString.fromText('Source reply'),
      T: PDFHexString.fromText('Second reviewer'),
      Name: 'Key',
      F: 4,
      AP: { N: replyAppearance },
      IRT: root,
      RT: 'R',
      P: page.ref,
      VendorData: PDFString.of('retain reply extension'),
    }),
  );
  const popup = pdf.context.register(
    pdf.context.obj({
      Type: 'Annot',
      Subtype: 'Popup',
      Rect: [100, 200, 250, 350],
      Parent: reply,
      P: page.ref,
    }),
  );
  pdf.context.lookup(reply).set(key('Popup'), popup);
  page.node.set(key('Annots'), pdf.context.obj([root, reply, popup]));
  const imported = readNativeAnnotations(page, viewport);
  assert.equal(imported.annotations.length, 1);
  assert.equal(imported.annotations[0].replies.length, 1);
  return { pdf, page, root, reply, popup, rootAppearance, replyAppearance, imported };
}

test('review metadata changes retain the original geometry and appearance of untouched replies', async () => {
  const { pdf, page, reply, popup, replyAppearance, imported } = await fixture();
  const current = structuredClone(imported.annotations);
  current[0].author = 'Updated root author';
  const originalReply = pdf.context.lookup(reply).toString();
  await reconcileNativeAnnotations(
    page,
    current,
    geometry,
    () => pdf.embedFont(StandardFonts.Helvetica),
    {
      baseline: imported.annotations,
      importedIds: imported.importedIds,
    },
  );
  const savedReply = pdf.context.lookup(reply);
  assert.equal(savedReply.lookup(key('AP'))?.get(key('N'))?.toString(), replyAppearance.toString());
  assert.equal(savedReply.toString(), originalReply);
  assert.equal(pdf.context.lookup(popup).get(key('Parent')).toString(), reply.toString());
});

test('changing only a reply comment keeps its source icon, rectangle and popup', async () => {
  const { pdf, page, reply, popup, replyAppearance, imported } = await fixture();
  const current = structuredClone(imported.annotations);
  current[0].replies[0].contents = 'Edited reply text';
  const oldRect = pdf.context.lookup(reply).get(key('Rect')).toString();
  await reconcileNativeAnnotations(
    page,
    current,
    geometry,
    () => pdf.embedFont(StandardFonts.Helvetica),
    {
      baseline: imported.annotations,
      importedIds: imported.importedIds,
    },
  );
  const savedReply = pdf.context.lookup(reply);
  assert.equal(savedReply.get(key('Contents')).decodeText(), 'Edited reply text');
  assert.equal(savedReply.lookup(key('AP'))?.get(key('N'))?.toString(), replyAppearance.toString());
  assert.equal(savedReply.get(key('Rect')).toString(), oldRect);
  assert.equal(savedReply.get(key('Popup')).toString(), popup.toString());
});

test('the reusable reply editor saves Unicode content through stable native reply references', async () => {
  const { pdf, page, reply, popup, replyAppearance, imported } = await fixture();
  const existing = imported.annotations[0].replies[0];
  const updated = updateReply(
    imported.annotations[0],
    existing.id,
    { author: 'Wiesław', contents: 'Poprawiona odpowiedź — Ελληνικά' },
    {
      now: '2026-11-29T10:00:00.000Z',
      expected: { contents: existing.contents, modifiedAt: existing.modifiedAt },
    },
  );
  await reconcileNativeAnnotations(
    page,
    [updated],
    geometry,
    () => {
      throw new Error('Reply metadata does not need a font');
    },
    { baseline: imported.annotations, importedIds: imported.importedIds },
  );
  const saved = await PDFDocument.load(await pdf.save({ updateFieldAppearances: false }));
  const result = readNativeAnnotations(saved.getPage(0), viewport).annotations[0].replies[0];
  assert.equal(result.id, existing.id);
  assert.equal(result.sourceAnnotationId, reply.toString());
  assert.equal(result.contents, 'Poprawiona odpowiedź — Ελληνικά');
  assert.equal(result.author, 'Wiesław');
  const node = saved.context.lookup(reply);
  assert.equal(node.lookup(key('AP')).get(key('N')).toString(), replyAppearance.toString());
  assert.equal(node.get(key('Popup')).toString(), popup.toString());
  assert.equal(node.get(key('VendorData')).decodeText(), 'retain reply extension');
});

test('rotating a PDF page preserves native source annotation appearances', async () => {
  const { pdf, root, reply, rootAppearance, replyAppearance, imported } = await fixture();
  const bytes = await pdf.save({ updateFieldAppearances: false });
  const document = newDocument();
  document.pages = [
    newPage('preview', 'Source page', 300, 400, {
      pdfSourceId: 'source',
      pdfPage: 0,
      annotations: imported.annotations,
      pdfImportedAnnotationIds: imported.importedIds,
      pdfAnnotationBaseline: JSON.stringify(imported.annotations),
    }),
  ];
  rotatePage(document.pages[0], 90);
  const output = await saveOriginalPdf(
    document,
    { get: async () => new Blob([bytes]) },
    {
      loadFont: () =>
        readFile(new URL('../crates/pdf-studio-document/assets/DejaVuSans.ttf', import.meta.url)),
    },
  );
  const saved = await PDFDocument.load(await output.arrayBuffer());
  assert.equal(saved.getPage(0).getRotation().angle, 90);
  assert.equal(
    saved.context.lookup(root).lookup(key('AP')).get(key('N')).toString(),
    rootAppearance.toString(),
  );
  assert.equal(
    saved.context.lookup(reply).lookup(key('AP')).get(key('N')).toString(),
    replyAppearance.toString(),
  );
});

test('a source root state does not duplicate its annotation reference during a metadata edit', async () => {
  const { pdf, page, root } = await fixture();
  const node = pdf.context.lookup(root);
  node.set(key('State'), PDFString.of('Marked'));
  node.set(key('StateModel'), PDFString.of('Marked'));
  const imported = readNativeAnnotations(page, viewport);
  const current = structuredClone(imported.annotations);
  current[0].author = 'Updated author';
  await reconcileNativeAnnotations(
    page,
    current,
    geometry,
    () => pdf.embedFont(StandardFonts.Helvetica),
    {
      baseline: imported.annotations,
      importedIds: imported.importedIds,
    },
  );
  const refs = page.node
    .Annots()
    .asArray()
    .map((value) => value.toString());
  assert.equal(new Set(refs).size, refs.length);
  assert.equal(pdf.context.lookup(root).get(key('State'))?.decodeText(), 'Marked');
});

test('changing the Review state retains a separate source Marked state', async () => {
  const { pdf, page, root } = await fixture();
  const marked = pdf.context.register(
    pdf.context.obj({
      Type: 'Annot',
      Subtype: 'Text',
      Rect: [30, 300, 30, 300],
      NM: PDFHexString.fromText('marked-state'),
      IRT: root,
      RT: 'R',
      P: page.ref,
      State: PDFString.of('Marked'),
      StateModel: PDFString.of('Marked'),
    }),
  );
  page.node.Annots().push(marked);
  const originalMarked = pdf.context.lookup(marked).toString();
  const imported = readNativeAnnotations(page, viewport);
  const current = structuredClone(imported.annotations);
  current[0].status = 'accepted';
  await reconcileNativeAnnotations(
    page,
    current,
    geometry,
    () => pdf.embedFont(StandardFonts.Helvetica),
    {
      baseline: imported.annotations,
      importedIds: imported.importedIds,
    },
  );
  assert.equal(pdf.context.lookup(marked).toString(), originalMarked);
  const dicts = page.node
    .Annots()
    .asArray()
    .map((ref) => pdf.context.lookup(ref));
  assert.ok(
    dicts.some(
      (dict) =>
        dict.get(key('StateModel'))?.decodeText() === 'Review' &&
        dict.get(key('State'))?.decodeText() === 'Accepted',
    ),
  );
});
