import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createCanvas, ImageData, GlobalFonts } from '@napi-rs/canvas';
import { newPage, newDocument, rotatePage, validateDocument } from '../web/lib/model.js';
import { paintAnnotations, annotationScale } from '../web/lib/annotations.js';

GlobalFonts.register(
  await readFile(new URL('../crates/pdf-studio-document/assets/DejaVuSans.ttf', import.meta.url)),
  'DejaVu Sans',
);
Object.assign(globalThis, { ImageData, document: { createElement: () => createCanvas(1, 1) } });
const blank = (width, height) => ({
  width,
  height,
  pixels: new Uint8ClampedArray(width * height * 4).fill(255),
});
function annotatedPage() {
  const page = newPage('source', 'Portrait', 600, 780);
  page.annotations = [
    { kind: 'text', point: [0.2, 0.3], text: 'Rotate\nBaseline', size: 0.03, color: '#000000' },
    {
      kind: 'ink',
      points: [
        [0.1, 0.1],
        [0.3, 0.15],
        [0.4, 0.1],
      ],
      width: 0.004,
      color: '#ff0000',
    },
    {
      kind: 'rectangle',
      points: [
        [0.55, 0.65],
        [0.85, 0.8],
      ],
      width: 0.004,
      color: '#0000ff',
    },
    {
      kind: 'redact',
      points: [
        [0.6, 0.1],
        [0.8, 0.2],
      ],
    },
  ];
  return page;
}
function rotatePixels(image) {
  const out = blank(image.height, image.width);
  for (let y = 0; y < image.height; y++)
    for (let x = 0; x < image.width; x++) {
      const source = (y * image.width + x) * 4,
        target = (x * out.width + image.height - 1 - y) * 4;
      out.pixels.set(image.pixels.subarray(source, source + 4), target);
    }
  return out;
}
function assertSameAppearance(expected, actual) {
  assert.equal(actual.width, expected.width);
  assert.equal(actual.height, expected.height);
  let ink = 0,
    error = 0;
  for (let i = 0; i < expected.pixels.length; i += 4) {
    const a = expected.pixels.subarray(i, i + 3),
      b = actual.pixels.subarray(i, i + 3);
    if (a.some((v) => v < 245) || b.some((v) => v < 245)) {
      ink++;
      error += Math.abs(a[0] - b[0]) + Math.abs(a[1] - b[1]) + Math.abs(a[2] - b[2]);
    }
  }
  assert.ok(ink > 1000);
  assert.ok(
    error / (ink * 3 * 255) < 0.035,
    `Rotated ink disagreement: ${error / (ink * 3 * 255)}`,
  );
}

test('quarter turns preserve text local axes and absolute font/stroke dimensions on a portrait page', () => {
  const page = annotatedPage(),
    before = paintAnnotations(blank(600, 780), page.annotations);
  rotatePage(page, 90);
  const [text, ink] = page.annotations;
  assert.deepEqual(text.point, [0.7, 0.2]);
  assert.equal(text.rotation, 90);
  assert.equal(text.sizeAxis, 'height');
  assert.equal(text.size * annotationScale(text, 780, 600), 18);
  assert.equal(ink.width * annotationScale(ink, 780, 600), 2.4);
  const after = paintAnnotations(blank(780, 600), page.annotations);
  assertSameAppearance(rotatePixels(before), after);
});

test('four quarter turns recover the original model and rendering; negative turns use the same frame', () => {
  const page = annotatedPage(),
    original = structuredClone(page),
    before = paintAnnotations(blank(600, 780), page.annotations);
  for (let i = 0; i < 4; i++) rotatePage(page, 90);
  assert.equal(page.rotation, 0);
  for (let i = 0; i < page.annotations.length; i++) {
    const actual = page.annotations[i],
      expected = original.annotations[i];
    assert.equal(actual.size, expected.size);
    assert.equal(actual.width, expected.width);
    assert.equal(actual.sizeAxis, undefined);
    assert.equal(actual.rotation, undefined);
    for (const [point, reference] of (actual.points || [actual.point]).map((p, j) => [
      p,
      (expected.points || [expected.point])[j],
    ]))
      for (let k = 0; k < 2; k++) assert.ok(Math.abs(point[k] - reference[k]) < 1e-12);
  }
  assertSameAppearance(before, paintAnnotations(blank(600, 780), page.annotations));
  const negative = structuredClone(original),
    positive = structuredClone(original);
  rotatePage(negative, -90);
  rotatePage(positive, 270);
  assert.deepEqual(negative, positive);
});

test('portable projects accept legacy overlays and reject invalid text transforms before rendering', () => {
  const document = newDocument();
  document.pages = [annotatedPage()];
  assert.doesNotThrow(() => validateDocument(structuredClone(document)));
  rotatePage(document.pages[0], 90);
  const restored = validateDocument(JSON.parse(JSON.stringify(document)));
  assert.equal(restored.pages[0].annotations[0].rotation, 90);
  assert.equal(restored.pages[0].annotations[0].sizeAxis, 'height');
  for (const extra of [
    { rotation: 45 },
    { rotation: NaN },
    { rotation: '90' },
    { sizeAxis: 'diagonal' },
  ]) {
    const invalid = structuredClone(document);
    Object.assign(invalid.pages[0].annotations[0], extra);
    assert.throws(() => validateDocument(invalid), /annotation/);
  }
  const legacy = newPage('source', 'Legacy', 600, 780);
  legacy.annotations = [{ kind: 'text', text: 'Default anchor' }];
  rotatePage(legacy, 90);
  assert.deepEqual(legacy.annotations[0].point, [0.9, 0.1]);
  assert.equal(legacy.annotations[0].rotation, 90);
});

test('review records retain stable threads, resolution and locking across edits and duplicates', async () => {
  const {
    createAnnotation,
    updateAnnotation,
    addReply,
    setAnnotationResolved,
    duplicateAnnotation,
    deleteAnnotation,
  } = await import('../web/lib/annotations.js');
  const now = '2026-11-28T12:00:00.000Z';
  let note = createAnnotation(
    'note',
    { point: [0.2, 0.3], author: 'Wiesław', contents: 'Review this table' },
    { now },
  );
  note = addReply(note, 'First reply', { author: 'Reviewer', now });
  note = addReply(note, 'Nested reply', { inReplyTo: note.replies[0].id, now });
  note = setAnnotationResolved(note, true, { now });
  assert.equal(note.createdAt, now);
  assert.equal(note.status, 'completed');
  assert.equal(note.replies[1].inReplyTo, note.replies[0].id);
  const copy = duplicateAnnotation(note, { now });
  assert.notEqual(copy.id, note.id);
  assert.notEqual(copy.replies[0].id, note.replies[0].id);
  assert.equal(copy.replies[1].inReplyTo, copy.replies[0].id);
  const locked = updateAnnotation(note, { locked: true }, { now });
  assert.throws(() => updateAnnotation(locked, { contents: 'Changed' }), /Unlock/);
  assert.throws(() => deleteAnnotation([locked], locked.id), /Unlock/);
  const unlocked = updateAnnotation(locked, { locked: false });
  assert.equal(updateAnnotation(unlocked, { contents: 'Edited' }).id, note.id);
  assert.deepEqual(deleteAnnotation([unlocked], unlocked.id), []);
});

test('selection uses shape geometry and affine edits preserve markup quads', async () => {
  const {
    createAnnotation,
    annotationBounds,
    hitTestAnnotations,
    moveAnnotation,
    resizeAnnotation,
    rotateAnnotation,
  } = await import('../web/lib/annotations.js');
  const arrow = createAnnotation('arrow', {
    points: [
      [0.1, 0.1],
      [0.8, 0.7],
    ],
  });
  assert.equal(hitTestAnnotations([arrow], [0.45, 0.4])?.id, arrow.id);
  assert.equal(hitTestAnnotations([arrow], [0.2, 0.7]), null);
  const highlight = createAnnotation('highlight', {
    points: [
      [0.1, 0.2],
      [0.6, 0.3],
    ],
    quads: [
      [
        [0.1, 0.2],
        [0.6, 0.2],
        [0.6, 0.3],
        [0.1, 0.3],
      ],
    ],
  });
  const moved = moveAnnotation(highlight, 0.1, 0.2);
  assert.ok(Math.abs(moved.quads[0][0][0] - 0.2) < 1e-12);
  assert.ok(Math.abs(moved.quads[0][0][1] - 0.4) < 1e-12);
  const resized = resizeAnnotation(highlight, [0.2, 0.3, 0.4, 0.2]);
  const b = annotationBounds(resized);
  for (let i = 0; i < 4; i++) assert.ok(Math.abs(b[i] - [0.2, 0.3, 0.4, 0.2][i]) < 1e-10);
  const rotated = rotateAnnotation(highlight, 1);
  assert.deepEqual(rotated.quads[0][0], [0.8, 0.1]);
  assert.equal(highlight.quads[0][0][0], 0.1);
});

test('rotated note bounds enclose the painted icon and multi-stroke ink transforms every stroke', async () => {
  const { createAnnotation, rotateAnnotation, annotationBounds, moveAnnotation, resizeAnnotation } =
    await import('../web/lib/annotations.js');
  const note = createAnnotation('note', { point: [0.2, 0.3], size: 0.08, width: 0.003 });
  const rotated = rotateAnnotation(note, 1),
    bounds = annotationBounds(rotated, 780, 600);
  assert.ok(bounds[0] < rotated.point[0]);
  assert.ok(bounds[0] + bounds[2] > rotated.point[0]);
  assert.ok(bounds[1] < rotated.point[1]);
  assertSameAppearance(
    rotatePixels(paintAnnotations(blank(600, 780), [note])),
    paintAnnotations(blank(780, 600), [rotated]),
  );
  const ink = createAnnotation('ink', {
    points: [
      [0.1, 0.2],
      [0.2, 0.3],
    ],
    paths: [
      [
        [0.1, 0.2],
        [0.2, 0.3],
      ],
      [
        [0.5, 0.6],
        [0.7, 0.8],
      ],
    ],
  });
  const moved = moveAnnotation(ink, 0.1, 0.1);
  assert.ok(Math.abs(moved.paths[1][1][0] - 0.8) < 1e-12);
  assert.ok(Math.abs(moved.paths[1][1][1] - 0.9) < 1e-12);
  assert.deepEqual(moved.points, moved.paths[0]);
  const resized = resizeAnnotation(ink, [0.1, 0.2, 0.3, 0.3]);
  assert.deepEqual(resized.points, resized.paths[0]);
  assert.ok(resized.paths[1][1][0] < ink.paths[1][1][0]);
  const rotatedInk = rotateAnnotation(ink, 1);
  assert.ok(Math.abs(rotatedInk.paths[1][1][0] - 0.2) < 1e-12);
  assert.equal(rotatedInk.paths[1][1][1], 0.7);
});

test('legacy page copies and repeated PDF imports rekey review identities without changing provenance or locks', async () => {
  const { createAnnotation, addReply, normalizeReviewIdentities } = await import(
    '../web/lib/annotations.js'
  );
  const annotation = addReply(
    createAnnotation('note', { point: [0.2, 0.3], locked: true, sourceAnnotationId: '18 0 R' }),
    'Existing reply',
  );
  const doc = newDocument();
  const first = newPage('source-one', 'First', 600, 800, { annotations: [annotation] });
  const second = newPage('source-two', 'Legacy copy', 600, 800, {
    annotations: [structuredClone(annotation)],
  });
  doc.pages = [first, second];
  validateDocument(doc);
  const [a, b] = doc.pages.map((p) => p.annotations[0]);
  assert.equal(a.id, annotation.id);
  assert.notEqual(b.id, a.id);
  assert.notEqual(b.replies[0].id, a.replies[0].id);
  assert.equal(b.replies[0].inReplyTo, b.id);
  assert.equal(b.locked, true);
  assert.equal(b.createdAt, a.createdAt);
  assert.equal(b.sourceAnnotationId, '18 0 R');
  const saved = structuredClone(doc);
  validateDocument(doc);
  assert.deepEqual(doc, saved);
  const imported = [
    newPage('another-pdf', 'Imported again', 600, 800, {
      annotations: [structuredClone(annotation)],
    }),
  ];
  normalizeReviewIdentities(imported, doc.pages);
  assert.notEqual(imported[0].annotations[0].id, a.id);
  assert.equal(imported[0].annotations[0].locked, true);
  assert.deepEqual(doc, saved);
});

test('shared Rust review fixture is accepted unchanged by the browser record validator', async () => {
  const { validateAnnotations } = await import('../web/lib/annotations.js');
  const fixture = JSON.parse(
    await readFile(
      new URL('../crates/pdf-studio-document/tests/fixtures/review-records.json', import.meta.url),
      'utf8',
    ),
  );
  assert.equal(fixture.version, 1);
  assert.equal(fixture.pages[0].annotations.length, 17);
  for (const page of fixture.pages)
    assert.doesNotThrow(() => validateAnnotations(page.annotations));
  const ink = fixture.pages[0].annotations.find((a) => a.kind === 'ink');
  assert.deepEqual(ink.paths[0], ink.points);
  assert.equal(fixture.pages[0].annotations[0].replies[1].inReplyTo, 'reply:one');
});
