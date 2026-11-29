import test from 'node:test';
import assert from 'node:assert/strict';
import { DOMMatrix, ImageData, Path2D } from '@napi-rs/canvas';
import {
  PDFArray,
  PDFDict,
  PDFDocument,
  PDFHexString,
  PDFName,
  PDFNumber,
  PDFString,
} from 'pdf-lib';
import { reorderPageLabels } from '../web/lib/pdf-page-labels.js';

Object.assign(globalThis, { DOMMatrix, ImageData, Path2D });
const pdfjs = await import('pdfjs-dist/legacy/build/pdf.mjs');
pdfjs.GlobalWorkerOptions.workerSrc = new URL(
  '../node_modules/pdfjs-dist/legacy/build/pdf.worker.mjs',
  import.meta.url,
).href;
const key = PDFName.of;

async function fixture(count = 4) {
  const pdf = await PDFDocument.create();
  for (let index = 0; index < count; index++) {
    const page = pdf.addPage([300, 400]);
    page.node.set(key('OriginalPage'), PDFNumber.of(index));
  }
  return pdf;
}

async function pageLabels(bytes) {
  const task = pdfjs.getDocument({
    data: bytes.slice(),
    isEvalSupported: false,
    useSystemFonts: false,
  });
  try {
    return await (await task.promise).getPageLabels();
  } finally {
    await task.destroy();
  }
}

function install(pdf, value) {
  pdf.catalog.set(key('PageLabels'), pdf.context.register(value));
  return value;
}

function permute(pdf, order) {
  const pages = pdf.getPages();
  const rewritten = reorderPageLabels(pdf, order);
  pdf.catalog.Pages().set(key('Kids'), pdf.context.obj(order.map((index) => pages[index].ref)));
  return rewritten;
}

test('arbitrary physical-page reordering preserves decimal, Roman, alphabetic and prefix-only labels', async () => {
  const pdf = await fixture(14);
  const extension = pdf.context.register(
    pdf.context.obj({ ReviewId: PDFString.of('preserved extension object') }),
  );
  const unicode = PDFHexString.fromText('Πρόλογος • ');
  const ranges = [
    [0, { Type: 'PageLabel', S: 'r', P: PDFString.of('Front-'), St: 8 }],
    [2, { S: 'D', P: PDFString.of('Sec-'), St: 7 }],
    [4, { S: 'R', St: 18 }],
    [6, { S: 'A', St: 26, UnknownLabelKey: extension }],
    [9, { S: 'a', St: 52 }],
    [11, { P: unicode, St: 12 }],
    [13, {}],
  ].map(([index, label]) => [index, pdf.context.register(pdf.context.obj(label))]);
  const leaf = (pairs) =>
    pdf.context.register(
      pdf.context.obj({
        Nums: pairs.flat(),
        Limits: [pairs[0][0], pairs.at(-1)[0]],
      }),
    );
  const branch = pdf.context.register(
    pdf.context.obj({
      Kids: [leaf(ranges.slice(0, 2)), leaf(ranges.slice(2, 4))],
      Limits: [0, 6],
    }),
  );
  const root = install(
    pdf,
    pdf.context.obj({
      Kids: [branch, leaf(ranges.slice(4))],
      UnknownRootKey: PDFString.of('retained root extension'),
    }),
  );
  const originalRoot = root.toString();
  const sourceDictionaries = ranges.map(([, ref]) => pdf.context.lookup(ref).toString());
  const before = await pageLabels(await pdf.save());
  assert.deepEqual(before, [
    'Front-viii',
    'Front-ix',
    'Sec-7',
    'Sec-8',
    'XVIII',
    'XIX',
    'Z',
    'AA',
    'BB',
    'zz',
    'aaa',
    'Πρόλογος • ',
    'Πρόλογος • ',
    '',
  ]);
  const order = [13, 0, 12, 6, 4, 10, 3, 8, 1, 11, 7, 5, 2, 9];
  const objectsBefore = pdf.context.enumerateIndirectObjects().length;
  assert.equal(permute(pdf, order), true);
  assert.equal(
    pdf.context.enumerateIndirectObjects().length,
    objectsBefore,
    'planning must not register or replace original objects',
  );
  assert.equal(root.toString(), originalRoot, 'the original tree remains unchanged');
  assert.deepEqual(
    ranges.map(([, ref]) => pdf.context.lookup(ref).toString()),
    sourceDictionaries,
  );
  const bytes = await pdf.save();
  assert.deepEqual(
    await pageLabels(bytes),
    order.map((index) => before[index]),
  );
  const reloaded = await PDFDocument.load(bytes);
  assert.deepEqual(
    reloaded.getPages().map((page) => page.node.get(key('OriginalPage')).asNumber()),
    order,
  );
  const output = reloaded.catalog.lookup(key('PageLabels'), PDFDict);
  assert.equal(
    output.lookup(key('UnknownRootKey'), PDFString).decodeText(),
    'retained root extension',
  );
  assert.equal(output.has(key('Kids')), false);
  const nums = output.lookup(key('Nums'), PDFArray);
  for (const destination of [3, 7, 10]) {
    const label = nums.lookup(destination * 2 + 1, PDFDict);
    assert.equal(label.get(key('UnknownLabelKey')).toString(), extension.toString());
  }
  assert.equal(
    nums
      .lookup(2 * 2 + 1, PDFDict)
      .get(key('P'))
      .toString(),
    unicode.toString(),
  );
});

test('implicit St increments each original page even when the range did not explicitly store St', async () => {
  const pdf = await fixture(4);
  install(pdf, pdf.context.obj({ Nums: [0, { S: 'D', P: PDFString.of('Chapter-') }] }));
  const before = await pageLabels(await pdf.save());
  assert.deepEqual(before, ['Chapter-1', 'Chapter-2', 'Chapter-3', 'Chapter-4']);
  permute(pdf, [3, 1, 0, 2]);
  assert.deepEqual(await pageLabels(await pdf.save()), [
    'Chapter-4',
    'Chapter-2',
    'Chapter-1',
    'Chapter-3',
  ]);
});

test('a sparse tree retains PDF.js blank leading labels instead of inventing decimal numbering', async () => {
  const pdf = await fixture(4);
  install(pdf, pdf.context.obj({ Nums: [2, { S: 'D', St: 8 }] }));
  assert.deepEqual(await pageLabels(await pdf.save()), ['', '', '8', '9']);
  permute(pdf, [2, 0, 3, 1]);
  assert.deepEqual(await pageLabels(await pdf.save()), ['8', '', '9', '']);
});

test('absent labels stay absent and identity order retains the exact original PageLabels object', async () => {
  const pdf = await fixture();
  assert.equal(reorderPageLabels(pdf, [3, 2, 1, 0]), false);
  assert.equal(pdf.catalog.has(key('PageLabels')), false);
  assert.equal(await pageLabels(await pdf.save()), null);
  install(pdf, pdf.context.obj({ Nums: [0, { S: 'r' }] }));
  const original = pdf.catalog.get(key('PageLabels'));
  assert.equal(reorderPageLabels(pdf, [0, 1, 2, 3]), false);
  assert.equal(pdf.catalog.get(key('PageLabels')), original);
});

test('indirect arrays, label properties and shared label dictionaries are resolved without changing originals', async () => {
  const pdf = await fixture();
  const prefix = pdf.context.register(PDFHexString.fromText('Łódź-'));
  const style = pdf.context.register(key('a'));
  const start = pdf.context.register(PDFNumber.of(27));
  const label = pdf.context.register(pdf.context.obj({ S: style, P: prefix, St: start }));
  const nums = pdf.context.register(pdf.context.obj([0, label, 2, label]));
  install(pdf, pdf.context.obj({ Nums: nums }));
  assert.deepEqual(await pageLabels(await pdf.save()), [
    'Łódź-aa',
    'Łódź-bb',
    'Łódź-aa',
    'Łódź-bb',
  ]);
  permute(pdf, [3, 2, 1, 0]);
  assert.deepEqual(await pageLabels(await pdf.save()), [
    'Łódź-bb',
    'Łódź-aa',
    'Łódź-bb',
    'Łódź-aa',
  ]);
  assert.equal(pdf.context.lookup(label).get(key('St')), start);
});

test('malformed range values and number trees fail atomically', async () => {
  const variants = [
    (pdf) => pdf.context.obj({ Nums: [0] }),
    (pdf) => pdf.context.obj({ Nums: [0, { S: 'D' }, 0, { S: 'r' }] }),
    (pdf) => pdf.context.obj({ Nums: [2, { S: 'D' }, 1, { S: 'r' }] }),
    (pdf) => pdf.context.obj({ Nums: [4, { S: 'D' }] }),
    (pdf) => pdf.context.obj({ Nums: [-1, { S: 'D' }] }),
    (pdf) => pdf.context.obj({ Nums: [0.5, { S: 'D' }] }),
    (pdf) => pdf.context.obj({ Nums: [0, { S: 'Unknown' }] }),
    (pdf) => pdf.context.obj({ Nums: [0, { S: PDFString.of('D') }] }),
    (pdf) => pdf.context.obj({ Nums: [0, { P: key('not-text') }] }),
    (pdf) => pdf.context.obj({ Nums: [0, { St: 0 }] }),
    (pdf) => pdf.context.obj({ Nums: [0, { St: 1.5 }] }),
    (pdf) => pdf.context.obj({ Nums: [0, { Type: 'WrongType' }] }),
    (pdf) => pdf.context.obj({ Nums: [0, 2] }),
    (pdf) => pdf.context.obj({ Nums: [0, {}], Kids: [] }),
    (pdf) => pdf.context.obj({}),
    (pdf) => pdf.context.obj({ Kids: [] }),
    (pdf) => pdf.context.obj({ Kids: [{ Nums: [0, {}], Limits: [0, 0] }] }),
    (pdf) => pdf.context.obj({ Kids: [pdf.context.register(pdf.context.obj({ Nums: [0, {}] }))] }),
    (pdf) =>
      pdf.context.obj({
        Kids: [pdf.context.register(pdf.context.obj({ Nums: [0, {}], Limits: [0, 3] }))],
      }),
    (pdf) => pdf.context.obj({ Nums: [0, { S: 'D', St: Number.MAX_SAFE_INTEGER }] }),
  ];
  for (const make of variants) {
    const pdf = await fixture();
    const tree = install(pdf, make(pdf));
    const catalog = pdf.catalog.toString(),
      original = tree.toString();
    const objectCount = pdf.context.enumerateIndirectObjects().length;
    assert.throws(() => reorderPageLabels(pdf, [3, 2, 1, 0]), /Cannot preserve PDF page labels/);
    assert.equal(pdf.catalog.toString(), catalog);
    assert.equal(tree.toString(), original);
    assert.equal(pdf.context.enumerateIndirectObjects().length, objectCount);
  }
});

test('cycles, duplicate children, invalid permutations, and resource limits fail before catalog mutation', async () => {
  const pdf = await fixture();
  const root = install(pdf, pdf.context.obj({}));
  const rootRef = pdf.catalog.get(key('PageLabels'));
  root.set(key('Kids'), pdf.context.obj([rootRef]));
  assert.throws(() => reorderPageLabels(pdf, [3, 2, 1, 0]), /cycle|shared/);
  assert.equal(pdf.catalog.get(key('PageLabels')), rootRef);
  const leaf = pdf.context.register(pdf.context.obj({ Nums: [0, { S: 'D' }], Limits: [0, 0] }));
  root.set(key('Kids'), pdf.context.obj([leaf, leaf]));
  assert.throws(() => reorderPageLabels(pdf, [3, 2, 1, 0]), /cycle|shared/);
  root.delete(key('Kids'));
  root.set(key('Nums'), pdf.context.obj([0, { S: 'D', P: PDFString.of('prefix') }]));
  for (const order of [
    [0, 1],
    [0, 1, 2, 2],
    [0, 1, 2, 4],
    [0, 1, 2, 0.5],
  ])
    assert.throws(() => reorderPageLabels(pdf, order), /complete permutation/);
  assert.throws(() => reorderPageLabels(pdf, [3, 2, 1, 0], { maxPages: 3 }), /1–3 pages/);
  assert.throws(
    () => reorderPageLabels(pdf, [3, 2, 1, 0], { maxOutputBytes: 64 }),
    /output-size limit/,
  );
  root.delete(key('Nums'));
  root.set(key('Kids'), pdf.context.obj([leaf]));
  assert.throws(() => reorderPageLabels(pdf, [3, 2, 1, 0], { maxNodes: 1 }), /traversal limits/);
  assert.equal(pdf.catalog.get(key('PageLabels')), rootRef);
});

test('deep trees, dangling references, reference chains and direct extension cycles are bounded', async () => {
  const pdf = await fixture();
  let child = pdf.context.register(pdf.context.obj({ Nums: [0, { S: 'D' }], Limits: [0, 0] }));
  for (let depth = 0; depth < 5; depth++)
    child = pdf.context.register(pdf.context.obj({ Kids: [child], Limits: [0, 0] }));
  install(pdf, pdf.context.obj({ Kids: [child] }));
  const original = pdf.catalog.get(key('PageLabels'));
  assert.throws(() => reorderPageLabels(pdf, [3, 2, 1, 0], { maxDepth: 3 }), /traversal limits/);
  const root = pdf.context.lookup(original);
  const missing = pdf.context.nextRef();
  root.set(key('Kids'), pdf.context.obj([missing]));
  assert.throws(() => reorderPageLabels(pdf, [3, 2, 1, 0]), /dangling reference/);
  pdf.context.assign(missing, missing);
  assert.throws(() => reorderPageLabels(pdf, [3, 2, 1, 0]), /reference cycle/);
  root.delete(key('Kids'));
  const label = pdf.context.obj({ S: 'D' });
  label.set(key('UnknownDirectExtension'), label);
  root.set(key('Nums'), pdf.context.obj([0, label]));
  assert.throws(() => reorderPageLabels(pdf, [3, 2, 1, 0]), /direct label data contains a cycle/);
  assert.equal(pdf.catalog.get(key('PageLabels')), original);
});
