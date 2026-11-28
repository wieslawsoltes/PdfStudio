import test from 'node:test';
import assert from 'node:assert/strict';
import { DOMParser } from '@xmldom/xmldom';
import { newDocument, newPage, rotatePage, validateDocument } from '../web/lib/model.js';
import { createAnnotation, addReply, updateAnnotation } from '../web/lib/annotations.js';
import { exportXfdf, importXfdf, mergeXfdf, xfdfPageGeometries } from '../web/lib/xfdf.js';
import { annotationPdfRect } from '../web/lib/pdf-annotations.js';

const now = '2026-11-28T12:00:00.000Z';
const parse = (xml, document, options = {}) => importXfdf(xml, document, { DOMParser, ...options });
const wrap = (records) =>
  `<xfdf xmlns="http://ns.adobe.com/xfdf/"><annots>${records}</annots></xfdf>`;
const close = (actual, expected, tolerance = 1e-7) => {
  if (Array.isArray(expected)) {
    assert.equal(actual.length, expected.length);
    expected.forEach((value, i) => close(actual[i], value, tolerance));
  } else assert.ok(Math.abs(actual - expected) < tolerance, `${actual} != ${expected}`);
};
function fixture() {
  const doc = newDocument();
  doc.title = 'Review <plan> & “notes”';
  doc.pages = [newPage('source', 'Portrait', 600, 800)];
  doc.export.margins = 18;
  const shapes = [
    'note',
    'text',
    'text-box',
    'callout',
    'ink',
    'line',
    'arrow',
    'rectangle',
    'ellipse',
    'polygon',
    'polyline',
    'highlight',
    'underline',
    'strikeout',
    'squiggly',
    'stamp',
    'redact',
  ];
  doc.pages[0].annotations = shapes.map((kind) => {
    const geometry = ['note', 'text', 'stamp'].includes(kind)
      ? { point: [0.2, 0.25] }
      : {
          points:
            kind === 'polygon'
              ? [
                  [0.2, 0.25],
                  [0.6, 0.35],
                  [0.4, 0.55],
                ]
              : [
                  [0.2, 0.25],
                  [0.6, 0.55],
                ],
        };
    if (kind === 'ink')
      geometry.paths = [
        geometry.points,
        [
          [0.7, 0.6],
          [0.8, 0.7],
          [0.75, 0.8],
        ],
      ];
    if (kind === 'callout')
      geometry.callout = [
        [0.1, 0.1],
        [0.15, 0.25],
        [0.2, 0.3],
      ];
    if (['highlight', 'underline', 'strikeout', 'squiggly'].includes(kind))
      geometry.quads = [
        [
          [0.2, 0.25],
          [0.6, 0.3],
          [0.6, 0.35],
          [0.2, 0.3],
        ],
      ];
    return createAnnotation(
      kind,
      {
        ...geometry,
        id: `annotation:${kind}`,
        text: 'Zażółć <gęślą> & café',
        contents: 'A comment with <markup> & Unicode ✓',
        author: 'Wiesław',
        fill: '#fafafa',
        size: 0.025,
        width: 0.004,
        opacity: 0.65,
      },
      { now },
    );
  });
  const original = doc.pages[0].annotations[0];
  let note = addReply(original, 'First & reply', { author: 'One', now });
  note = addReply(note, 'Nested reply', { author: 'Two', inReplyTo: note.replies[0].id, now });
  doc.pages[0].annotations[0] = updateAnnotation(
    note,
    { status: 'completed', resolved: true },
    { now },
  );
  return doc;
}

test('XFDF roundtrips all review tools, multi-stroke ink, Unicode and nested comments using export layout', () => {
  const doc = fixture();
  rotatePage(doc.pages[0], 90);
  const geometries = xfdfPageGeometries(doc),
    xml = exportXfdf(doc),
    result = parse(xml, doc);
  assert.equal(result.warnings.length, 0);
  assert.equal(result.pages.length, 1);
  assert.equal(result.pages[0].annotations.length, doc.pages[0].annotations.length);
  assert.match(xml, /&lt;gęślą&gt; &amp;/);
  const dom = new DOMParser().parseFromString(xml, 'application/xml');
  const square = dom.getElementsByTagName('square')[0];
  close(
    square.getAttribute('rect').split(',').map(Number),
    annotationPdfRect(
      doc.pages[0].annotations.find((a) => a.kind === 'rectangle'),
      geometries[0],
    ),
  );
  assert.ok(geometries[0].left >= (18 * 72) / 25.4 - 1e-6);
  for (const actual of result.pages[0].annotations) {
    const original = doc.pages[0].annotations.find((a) => a.id === actual.id);
    assert.equal(actual.kind, original.kind);
    assert.equal(actual.author, original.author);
    assert.equal(actual.contents, original.contents);
    assert.equal(actual.color, original.color);
    close(actual.width, original.width);
    if (original.point) close(actual.point, original.point);
    if (original.points) close(actual.points, original.points);
    if (original.paths) close(actual.paths, original.paths);
    if (original.quads) close(actual.quads, original.quads);
    if (original.callout) close(actual.callout, original.callout);
    if (['text', 'text-box', 'callout', 'stamp', 'note'].includes(actual.kind)) {
      close(actual.size, original.size);
      assert.equal(actual.rotation, original.rotation);
    }
  }
  const note = result.pages[0].annotations[0];
  assert.equal(note.replies.length, 2);
  assert.equal(note.replies[1].inReplyTo, note.replies[0].id);
  assert.equal(note.status, 'completed');
  assert.equal(note.resolved, true);
  assert.equal(mergeXfdf(doc, result).pages[0].annotations.length, doc.pages[0].annotations.length);
});

test('standard XFDF respects explicit export margins and native rotated CropBox coordinates', () => {
  const doc = newDocument();
  doc.pages = [newPage('s', 'Page', 600, 800)];
  const xml = wrap(
    '<square page="0" name="box" rect="100,200,200,300" color="#ff0000" width="2"><contents>External comment</contents></square>',
  );
  const g = { left: 20, bottom: 30, width: 400, height: 600, pageWidth: 500, pageHeight: 700 };
  const result = parse(xml, doc, { pageGeometries: [g] });
  close(result.pages[0].annotations[0].points, [
    [0.2, 0.55],
    [0.45, 1 - 170 / 600],
  ]);
  close(result.pages[0].annotations[0].width, 2 / 400);
  Object.assign(doc.pages[0], {
    pdfSourceId: 'original',
    pdfWidth: 300,
    pdfHeight: 200,
    pdfViewport: { width: 300, height: 200, rotation: 90, transform: [0, 1, 1, 0, -20, -10] },
  });
  const source = wrap(
    '<square page="0" name="source-box" rect="100,200,150,250"/><freetext page="0" name="text" rect="100,200,150,250" rotation="0"><contents>Source text</contents><defaultappearance>/Helv 12 Tf</defaultappearance></freetext>',
  );
  const imported = parse(source, doc).pages[0].annotations;
  close(imported[0].points, [
    [0.6, 0.45],
    [230 / 300, 0.7],
  ]);
  assert.equal(imported[1].rotation, 90);
  close(imported[1].size, 12 / 300);
  assert.doesNotThrow(() => validateDocument(doc));
  doc.pages[0].pdfViewport.transform = [0, 0, 0, 0, 0, 0];
  assert.throws(() => validateDocument(doc), /coordinate transform/);
});

test('standard style and path changes override optional exact-geometry metadata', () => {
  const doc = fixture(),
    xml = exportXfdf(doc);
  const dom = new DOMParser().parseFromString(xml, 'application/xml');
  const text = dom.getElementsByTagName('freetext')[0];
  text.setAttribute('color', '#ff0000');
  text.setAttribute('width', '3');
  text.getElementsByTagName('contents')[0].textContent = 'Edited by an external reviewer';
  text.getElementsByTagName('defaultappearance')[0].textContent = '/Helv 20 Tf';
  const ink = dom.getElementsByTagName('ink')[0],
    gesture = ink.getElementsByTagName('gesture')[0];
  const coordinates = gesture.textContent.split(',').map(Number);
  coordinates[0] += 3;
  gesture.textContent = coordinates.join(',');
  const imported = parse(dom.toString(), doc).pages[0].annotations;
  const edited = imported.find((a) => a.id === text.getAttribute('name'));
  assert.equal(edited.text, 'Edited by an external reviewer');
  assert.equal(edited.color, '#ff0000');
  close(edited.size, 20 / xfdfPageGeometries(doc)[0].width);
  close(edited.width, 3 / xfdfPageGeometries(doc)[0].width);
  assert.notEqual(
    imported.find((a) => a.kind === 'ink').points[0][0],
    doc.pages[0].annotations.find((a) => a.kind === 'ink').points[0][0],
  );
});

test('incremental replies merge atomically by stable identities including replies to review states', () => {
  const doc = newDocument();
  doc.pages = [newPage('s', 'Page', 600, 800)];
  doc.pages[0].annotations = [
    createAnnotation(
      'note',
      { id: 'root', point: [0.2, 0.3], contents: 'Locked geometry', locked: true },
      { now },
    ),
  ];
  const before = structuredClone(doc);
  const xml = wrap(
    '<text page="0" name="state" inreplyto="root" statemodel="Review" state="Accepted"/><text page="0" name="reply" inreplyto="state"><contents>Looks good</contents></text><text page="0" name="nested" inreplyto="reply"><contents>Agreed</contents></text>',
  );
  const result = parse(xml, doc),
    merged = mergeXfdf(doc, result);
  assert.deepEqual(doc, before);
  assert.equal(merged.pages[0].annotations.length, 1);
  assert.equal(merged.pages[0].annotations[0].status, 'accepted');
  assert.equal(merged.pages[0].annotations[0].replies[0].inReplyTo, 'root');
  assert.equal(merged.pages[0].annotations[0].replies[1].inReplyTo, 'reply');
  const update = parse(
    wrap('<text page="0" name="reply" inreplyto="root"><contents>Updated reply</contents></text>'),
    merged,
  );
  const updated = mergeXfdf(merged, update);
  assert.equal(updated.pages[0].annotations[0].replies.length, 2);
  assert.equal(updated.pages[0].annotations[0].replies[0].contents, 'Updated reply');
  const changed = structuredClone(result);
  changed.pages[0].annotations[0].point = [0.4, 0.5];
  assert.throws(() => mergeXfdf(doc, changed), /Unlock/);
  assert.deepEqual(doc, before);
});

test('XFDF rejects malformed XML, entity declarations, invalid pages, identities and thread cycles', () => {
  const doc = fixture(),
    before = structuredClone(doc);
  for (const source of [
    '<xfdf xmlns="http://ns.adobe.com/xfdf/"><annots><text></annots></xfdf>',
    '<!DOCTYPE xfdf [<!ENTITY x SYSTEM "file:///private">]>' +
      wrap('<text page="0" rect="0,0,10,10"><contents>&x;</contents></text>'),
    wrap('<text page="999" rect="0,0,10,10"/>'),
    wrap(
      '<text page="0" name="same" rect="0,0,10,10"/><text page="0" name="same" rect="0,0,10,10"/>',
    ),
    wrap('<text page="0" name="a" inreplyto="b"/><text page="0" name="b" inreplyto="a"/>'),
    wrap('<text page="0" name="a" inreplyto="missing"/>'),
    wrap('<square page="0" rect="0,NaN,10,10"/>'),
  ])
    assert.throws(() => parse(source, doc), /XFDF|XML|coordinates/);
  assert.deepEqual(doc, before);
  doc.pages[0].annotations[0].contents = 'Unsupported\u0001control';
  assert.throws(() => exportXfdf(doc), /XML/);
  assert.throws(() => exportXfdf(before, { pageGeometries: [] }), /geometry/);
});
