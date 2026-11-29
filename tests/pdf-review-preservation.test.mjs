import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { PDFDocument, PDFName, PDFString, PDFHexString, PDFDict } from 'pdf-lib';
import { saveOriginalPdf } from '../web/lib/pdf-native-save.js';
import { readNativeAnnotations } from '../web/lib/pdf-annotations.js';
import { newDocument, newPage } from '../web/lib/model.js';
import { addReply, createAnnotation, updateAnnotation } from '../web/lib/annotations.js';

const font = new Uint8Array(
  await readFile(new URL('../crates/pdf-studio-document/assets/DejaVuSans.ttf', import.meta.url)),
);
const viewport = {
  width: 300,
  height: 400,
  rotation: 0,
  transform: [1, 0, 0, -1, 0, 400],
  convertToViewportPoint: (x, y) => [x, 400 - y],
};
const key = PDFName.of;
const name = (dict) => dict.get(key('NM'))?.decodeText?.();
const stamp = PDFString.of("D:20261101083000+01'00'");

async function fixture() {
  const pdf = await PDFDocument.create();
  const page = pdf.addPage([300, 400]);
  page.drawText('Original vector content', { x: 20, y: 370, size: 12 });
  const ap = pdf.context.register(
    pdf.context.flateStream('0 0 1 rg 0 0 28 32 re f', {
      Type: 'XObject',
      Subtype: 'Form',
      BBox: [0, 0, 28, 32],
      Resources: {},
    }),
  );
  const make = (id, rect) =>
    pdf.context.register(
      pdf.context.obj({
        Type: 'Annot',
        Subtype: 'Text',
        Rect: rect,
        NM: PDFHexString.fromText(id),
        Contents: PDFHexString.fromText(`${id} original comment`),
        T: PDFHexString.fromText('Reviewer'),
        CreationDate: stamp,
        M: stamp,
        F: 4 | 8 | 16 | 64 | 256,
        AP: { N: ap },
        Name: 'Key',
        PrivateReviewData: { Keep: PDFString.of(id) },
        P: page.ref,
      }),
    );
  const a = make('first', [20, 270, 48, 302]);
  const b = make('second', [140, 200, 168, 232]);
  const popup = pdf.context.register(
    pdf.context.obj({
      Type: 'Annot',
      Subtype: 'Popup',
      Rect: [50, 200, 180, 300],
      Parent: a,
      Open: true,
      PrivatePopup: PDFString.of('preserve'),
      P: page.ref,
    }),
  );
  pdf.context.lookup(a).set(key('Popup'), popup);
  const reply = pdf.context.register(
    pdf.context.obj({
      Type: 'Annot',
      Subtype: 'Text',
      Rect: [20, 302, 20, 302],
      NM: PDFString.of('reply'),
      IRT: a,
      RT: 'R',
      Contents: PDFString.of('First reply'),
      T: PDFString.of('Reviewer'),
      CreationDate: stamp,
      M: stamp,
      PrivateReply: PDFString.of('retained'),
      F: 16,
      P: page.ref,
    }),
  );
  const nested = pdf.context.register(
    pdf.context.obj({
      Type: 'Annot',
      Subtype: 'Text',
      Rect: [20, 302, 20, 302],
      NM: PDFString.of('nested'),
      IRT: reply,
      RT: 'R',
      Contents: PDFString.of('Nested reply'),
      CreationDate: stamp,
      M: stamp,
      P: page.ref,
    }),
  );
  const foreign = pdf.context.register(
    pdf.context.obj({
      Type: 'Annot',
      Subtype: 'Sound',
      Rect: [20, 302, 20, 302],
      IRT: reply,
      PrivateSound: PDFString.of('retained unknown child'),
      P: page.ref,
    }),
  );
  const link = pdf.context.register(
    pdf.context.obj({
      Type: 'Annot',
      Subtype: 'Link',
      Rect: [10, 10, 60, 20],
      A: { S: 'URI', URI: PDFString.of('https://example.com/') },
      P: page.ref,
    }),
  );
  page.node.set(key('Annots'), pdf.context.obj([a, popup, reply, nested, foreign, link, b]));
  const bytes = await pdf.save({ updateFieldAppearances: false });
  const source = await PDFDocument.load(bytes, { updateMetadata: false });
  const review = readNativeAnnotations(source.getPage(0), viewport);
  assert.equal(review.annotations.length, 2);
  assert.equal(review.annotations[0].replies.length, 2);
  const document = newDocument();
  document.pages = [
    newPage('preview', 'Original PDF', 300, 400, {
      pdfSourceId: 'original',
      pdfPage: 0,
      annotations: review.annotations,
      pdfAnnotationBaseline: JSON.stringify(review.annotations),
      pdfImportedAnnotationIds: review.importedIds,
    }),
  ];
  const entries = new Map(
    source
      .getPage(0)
      .node.Annots()
      .asArray()
      .map((ref) => [ref.toString(), source.context.lookup(ref).toString()]),
  );
  return {
    document,
    bytes,
    source,
    entries,
    refs: { a, b, popup, reply, nested, foreign, link, ap },
    save: async (loadFont = async () => font) => {
      const blob = await saveOriginalPdf(
        document,
        { get: async () => new Blob([bytes]) },
        { loadFont },
      );
      return PDFDocument.load(await blob.arrayBuffer(), { updateMetadata: false });
    },
  };
}

test('adding a review record preserves all existing dictionaries and custom appearances exactly', async () => {
  const f = await fixture();
  f.document.pages[0].annotations.push(
    createAnnotation('note', {
      point: [0.5, 0.2],
      contents: 'A new note',
    }),
  );
  const saved = await f.save();
  const refs = new Set(saved.getPage(0).node.Annots().asArray().map(String));
  for (const [ref, dict] of f.entries) {
    assert.ok(refs.has(ref), `${ref} disappeared`);
    const raw = saved
      .getPage(0)
      .node.Annots()
      .asArray()
      .find((item) => String(item) === ref);
    assert.equal(saved.context.lookup(raw).toString(), dict, `${ref} changed`);
  }
  assert.equal(
    saved.getPage(0).node.Contents().toString(),
    f.source.getPage(0).node.Contents().toString(),
  );
});

test('editing comment text preserves original bounds, appearance, flags, popup and reply identities', async () => {
  const f = await fixture();
  const page = f.document.pages[0];
  page.annotations[0] = addReply(
    updateAnnotation(page.annotations[0], {
      contents: 'Updated comment text',
      author: 'Edited reviewer',
    }),
    'Additional reply',
    { inReplyTo: 'nested' },
  );
  const saved = await f.save();
  const a = saved.context.lookup(f.refs.a, PDFDict);
  const previous = f.source.context.lookup(f.refs.a, PDFDict);
  for (const property of ['AP', 'Rect', 'F', 'Popup', 'Name', 'PrivateReviewData'])
    assert.equal(a.get(key(property)).toString(), previous.get(key(property)).toString(), property);
  assert.equal(a.get(key('Contents')).decodeText(), 'Updated comment text');
  assert.equal(
    saved.context.lookup(f.refs.popup).get(key('Parent')).toString(),
    f.refs.a.toString(),
  );
  assert.equal(saved.context.lookup(f.refs.reply).get(key('IRT')).toString(), f.refs.a.toString());
  assert.equal(
    saved.context.lookup(f.refs.nested).get(key('IRT')).toString(),
    f.refs.reply.toString(),
  );
  assert.equal(
    saved.context.lookup(f.refs.reply).get(key('PrivateReply')).decodeText(),
    'retained',
  );
  const records = saved
    .getPage(0)
    .node.Annots()
    .asArray()
    .map((ref) => saved.context.lookup(ref));
  const extra = records.find(
    (dict) => dict.get(key('Contents'))?.decodeText?.() === 'Additional reply',
  );
  assert.equal(extra.get(key('IRT')).toString(), f.refs.nested.toString());
  assert.equal(
    new Set(records.map(name).filter(Boolean)).size,
    records.map(name).filter(Boolean).length,
  );
  assert.equal(saved.context.lookup(f.refs.b).toString(), f.entries.get(f.refs.b.toString()));
});

test('visual edits replace only their appearance while preserving source flags and private dictionaries', async () => {
  const f = await fixture();
  f.document.pages[0].annotations[0] = updateAnnotation(f.document.pages[0].annotations[0], {
    point: [0.3, 0.3],
    color: '#ff0000',
    locked: true,
  });
  const saved = await f.save();
  const a = saved.context.lookup(f.refs.a);
  assert.notEqual(
    a.get(key('AP')).toString(),
    f.source.context.lookup(f.refs.a).get(key('AP')).toString(),
  );
  assert.equal(a.get(key('F')).asNumber(), 4 | 8 | 16 | 64 | 256 | 128);
  assert.equal(
    a.get(key('PrivateReviewData')).toString(),
    f.source.context.lookup(f.refs.a).get(key('PrivateReviewData')).toString(),
  );
  assert.equal(a.get(key('Popup')).toString(), f.refs.popup.toString());
});

test('deleting a review thread removes associated popups and unsupported descendants without loading fonts', async () => {
  const f = await fixture();
  f.document.pages[0].annotations.splice(0, 1);
  const saved = await f.save(() => assert.fail('Deletion must not load an annotation font'));
  assert.deepEqual(saved.getPage(0).node.Annots().asArray().map(String), [
    f.refs.link.toString(),
    f.refs.b.toString(),
  ]);
  assert.equal(saved.context.lookup(f.refs.b).toString(), f.entries.get(f.refs.b.toString()));
});

test('removing a nested reply drops its unsupported descendants and retains the root popup', async () => {
  const f = await fixture();
  f.document.pages[0].annotations[0].replies = [];
  const saved = await f.save();
  const refs = new Set(saved.getPage(0).node.Annots().asArray().map(String));
  assert.ok(refs.has(f.refs.a.toString()));
  assert.ok(refs.has(f.refs.popup.toString()));
  for (const property of ['reply', 'nested', 'foreign'])
    assert.ok(!refs.has(f.refs[property].toString()));
});

test('arranging existing reviews keeps source objects and foreign annotation slots without font loading', async () => {
  const f = await fixture();
  f.document.pages[0].annotations.reverse();
  const saved = await f.save(() => assert.fail('Arrangement must not load an annotation font'));
  const refs = saved.getPage(0).node.Annots().asArray().map(String);
  assert.equal(refs[0], f.refs.b.toString());
  assert.equal(refs[1], f.refs.link.toString());
  assert.equal(refs[2], f.refs.a.toString());
  for (const [ref, dict] of f.entries) {
    const raw = saved
      .getPage(0)
      .node.Annots()
      .asArray()
      .find((item) => String(item) === ref);
    assert.equal(saved.context.lookup(raw).toString(), dict);
  }
});
