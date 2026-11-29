import test from 'node:test';
import assert from 'node:assert/strict';
import { PdfTextFrameDraft, TEXT_FRAME_DRAFT } from '../web/lib/pdf-text-frame.js';
import {
  objectPageGeometry,
  approximatelyEqual,
  multiply,
  point,
} from '../web/lib/pdf-objects-geometry.js';

function harness(sourceRotation = 90, displayRotation = 180) {
  const frame = {
    rect: [13.12345, 27.54321, 183.12345, 107.54321],
    runs: [
      {
        text: 'Styled paragraph',
        font: 'embedded:portable-font',
        size: 12,
        color: [0.2, 0.4, 0.6],
        weight: 400,
        italic: false,
        letter_spacing: 0,
        word_spacing: 0,
        baseline_shift: 0,
        underline: false,
        strike: false,
        language: 'en',
      },
    ],
    alignment: 'left',
    direction: 'auto',
    writing_mode: 'horizontal',
    line_spacing: 1.2,
    paragraph_spacing: 0,
    overflow: 'error',
  };
  const angle = Math.PI / 12;
  const object = {
    id: 'text-frame',
    capabilities: { reflow_text: true },
    text_frame: frame,
    text_frame_matrix: [
      Math.cos(angle),
      Math.sin(angle),
      -Math.sin(angle) * 0.8,
      Math.cos(angle) * 0.8,
      37.1234567,
      -12.7654321,
    ],
  };
  const geometry = objectPageGeometry(
    { rotation: displayRotation },
    {
      media_box: [-80, -40, 420, 660],
      crop_box: [-30, 20, 370, 620],
      user_unit: 1.25,
      rotation: sourceRotation,
    },
  );
  const owner = {
    revision: 'revision-1',
    selected: () => [object],
    geometry: () => geometry,
    draft: { ...TEXT_FRAME_DRAFT },
    studio: { publish() {}, status: '' },
  };
  const draft = new PdfTextFrameDraft(owner);
  draft.inspect();
  return { draft, owner, object, geometry };
}

test('style-only frame edits preserve exact affine placement and local rectangle on every page rotation', () => {
  for (const source of [0, 90, 180, 270])
    for (const display of [0, 90, 180, 270]) {
      const { draft, owner, object } = harness(source, display);
      owner.draft.objectRunColor = '#ff8800';
      const result = draft.value();
      assert.deepEqual(result.matrix, object.text_frame_matrix);
      assert.deepEqual(result.frame.rect, object.text_frame.rect);
      assert.deepEqual(result.frame.runs[0].color, [1, 136 / 255, 0]);
      assert.equal(result.frame.runs[0].font, 'embedded:portable-font');
      assert.deepEqual(object.text_frame.runs[0].color, [0.2, 0.4, 0.6]);
    }
});

test('changing text-frame width reflows its local extent while retaining glyph scale, skew and anchor', () => {
  const { draft, owner, object, geometry } = harness();
  const before = structuredClone(object);
  owner.draft.objectFrameWidth = String(Number(owner.draft.objectFrameWidth) + 40);
  const result = draft.value();
  assert.deepEqual(result.matrix.slice(0, 4), before.text_frame_matrix.slice(0, 4));
  assert.equal(result.frame.runs[0].size, before.text_frame.runs[0].size);
  assert.ok(result.frame.rect[2] > before.text_frame.rect[2]);
  const oldPoint = point(multiply(geometry.pdfToView, before.text_frame_matrix), [
    before.text_frame.rect[0],
    before.text_frame.rect[3],
  ]);
  const newPoint = point(multiply(geometry.pdfToView, result.matrix), [
    result.frame.rect[0],
    result.frame.rect[3],
  ]);
  assert.ok(approximatelyEqual(oldPoint, newPoint));
});

test('styled-run staging remains local until an explicit frame commit and resets on source revision', () => {
  const { draft, owner, object } = harness();
  owner.draft.objectRunText = 'Changed first run';
  draft.applyRun();
  draft.add();
  owner.draft.objectRunText = ' Second run';
  owner.draft.objectRunWeight = '700';
  const value = draft.value();
  assert.equal(value.frame.runs.length, 2);
  assert.equal(value.frame.runs[1].weight, 700);
  assert.equal(object.text_frame.runs.length, 1);
  owner.revision = 'revision-2';
  draft.inspect();
  assert.equal(draft.snapshot().runs.length, 1);
  assert.equal(owner.draft.objectRunText, 'Styled paragraph');
});

test('invalid frame/runs are rejected before a native edit is requested', () => {
  const { draft, owner } = harness();
  owner.draft.objectRunSize = 'NaN';
  assert.throws(() => draft.value(), /Font size/);
  owner.draft.objectRunSize = '12';
  owner.draft.objectFrameWidth = '-1';
  assert.throws(() => draft.value(), /Frame width/);
  owner.draft.objectFrameWidth = '200';
  owner.draft.objectRunLanguage = '../bad';
  assert.throws(() => draft.value(), /language code/);
});
