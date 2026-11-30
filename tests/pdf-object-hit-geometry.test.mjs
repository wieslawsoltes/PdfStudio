import test from 'node:test';
import assert from 'node:assert/strict';
import {
  objectPageGeometry,
  pdfObjectHit,
  pdfObjectClips,
  point,
} from '../web/lib/pdf-objects-geometry.js';

const info = {
  media_box: [-50, -30, 550, 770],
  crop_box: [-25, -10, 525, 740],
  rotation: 90,
  user_unit: 1.25,
};
const near = (a, b) =>
  assert.ok(
    a.every((v, i) => Math.abs(v - b[i]) < 1e-10),
    `${a} != ${b}`,
  );

test('painted quads project through CropBox, UserUnit, PDF rotation and displayed rotation', () => {
  const geometry = objectPageGeometry({ rotation: 270 }, info);
  const quad = [
    [-10, 20],
    [90, 30],
    [110, 100],
    [10, 90],
  ];
  const source = {
    hit: { quads: [quad], fill: true, clip_id: 2, approximate: true, truncated: false },
  };
  const result = pdfObjectHit(source, geometry);
  result.quads[0].forEach((p, i) => near(p, point(geometry.pdfToView, quad[i])));
  assert.equal(result.clip_id, 2);
  assert.equal(result.approximate, true);
  assert.equal(result.truncated, false);
  assert.deepEqual(source.hit.quads, [quad]);
});

test('stroke projection preserves local line width, dashes and nonuniform affine metric', () => {
  const geometry = objectPageGeometry({ rotation: 0 }, info);
  const matrix = [2, 0.5, 0.75, 3, 40, 60],
    local = [
      [3, 7],
      [20, 12],
    ];
  const source = {
    path: {
      paint: 'fill_stroke_even_odd',
      segments: local.map((p, i) => ({ type: i ? 'line' : 'move', to: point(matrix, p) })),
    },
    hit: {
      quads: [],
      fill: true,
      stroke: { matrix, width: 5, cap: 2, join: 0, miter_limit: 8, dash: [4, 3], dash_phase: 2 },
    },
  };
  const result = pdfObjectHit(source, geometry);
  result.path.forEach((s, i) => near(s.to, local[i]));
  result.path.forEach((s, i) =>
    near(point(result.matrix, s.to), point(geometry.pdfToView, source.path.segments[i].to)),
  );
  assert.equal(result.stroke.width, 5);
  assert.deepEqual(result.stroke.dash, [4, 3]);
  assert.equal(result.stroke.dash_phase, 2);
  assert.equal(result.even_odd, true);
});

test('shared clip chains preserve holes and parents without requiring editable-path validation', () => {
  const geometry = objectPageGeometry({ rotation: 180 }, info);
  const clips = [
    {
      parent: null,
      even_odd: true,
      segments: [{ type: 'move', to: [1, 2] }, { type: 'line', to: [8, 2] }, { type: 'close' }],
    },
    { parent: 0, even_odd: false, segments: [] },
  ];
  const result = pdfObjectClips(clips, geometry);
  assert.equal(result[0].even_odd, true);
  assert.equal(result[1].parent, 0);
  assert.deepEqual(result[1].segments, []);
  near(result[0].segments[0].to, point(geometry.pdfToView, [1, 2]));
  assert.deepEqual(clips[0].segments[0].to, [1, 2]);
});

test('singular stroke metrics use explicit conservative fallback and preserve unrelated inspection', () => {
  const geometry = objectPageGeometry({}, info);
  const result = pdfObjectHit(
    { hit: { quads: [], fill: false, stroke: { matrix: [0, 0, 0, 0, 0, 0], width: 1 } } },
    geometry,
  );
  assert.equal(result.approximate, true);
  assert.equal(result.truncated, true);
  assert.equal(result.path, null);
  assert.equal(result.stroke, null);
  assert.equal(pdfObjectHit({}, geometry), null);
});
