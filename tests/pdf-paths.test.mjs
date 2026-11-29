import test from 'node:test';
import assert from 'node:assert/strict';
import {
  validatePath,
  transformPath,
  movePathNode,
  insertPathNode,
  deletePathNode,
  convertPathNode,
} from '../web/lib/pdf-paths.js';
import { approximatelyEqual, objectPageGeometry } from '../web/lib/pdf-objects-geometry.js';

const curve = {
  paint: 'fill_stroke_even_odd',
  segments: [
    { type: 'move', to: [10, 20] },
    { type: 'cubic', control1: [40, 100], control2: [160, -30], to: [200, 40] },
    { type: 'cubic', control1: [230, 50], control2: [260, 100], to: [300, 60] },
    { type: 'line', to: [10, 20] },
    { type: 'close' },
  ],
};
const near = (a, b) => assert.ok(approximatelyEqual(a, b, 1e-9), `${a} != ${b}`);
const sample = (start, segment, t) =>
  start.map(
    (v, i) =>
      (1 - t) ** 3 * v +
      3 * (1 - t) ** 2 * t * segment.control1[i] +
      3 * (1 - t) * t * t * segment.control2[i] +
      t ** 3 * segment.to[i],
  );

test('Bézier node insertion preserves every sampled point and original paint semantics', () => {
  const before = structuredClone(curve),
    result = insertPathNode(curve, 1, 0.35);
  assert.deepEqual(curve, before);
  assert.equal(result.path.paint, curve.paint);
  assert.equal(result.segment, 1);
  for (let index = 0; index <= 40; index++) {
    const t = index / 40;
    const split =
      t <= 0.35
        ? sample(curve.segments[0].to, result.path.segments[1], t / 0.35)
        : sample(result.path.segments[1].to, result.path.segments[2], (t - 0.35) / 0.65);
    near(split, sample(curve.segments[0].to, curve.segments[1], t));
  }
});

test('moving an anchor carries incoming/outgoing controls without moving adjacent anchors', () => {
  const result = movePathNode(curve, 1, 'anchor', [220, 70]);
  near(result.segments[1].control2, [180, 0]);
  near(result.segments[2].control1, [250, 80]);
  near(result.segments[2].to, [300, 60]);
  near(result.segments[1].control1, [40, 100]);
  near(curve.segments[1].to, [200, 40]);
});

test('linked Bézier controls preserve opposite physical length through rotated non-square pages', () => {
  const geometry = objectPageGeometry(
    { rotation: 90 },
    {
      media_box: [-80, -40, 420, 660],
      crop_box: [-30, 20, 370, 620],
      user_unit: 2,
      rotation: 270,
    },
  );
  const result = movePathNode(curve, 1, 'control2', [180, 80], { keepTangent: true });
  const anchor = result.segments[1].to,
    opposite = result.segments[2].control1;
  const originalLength = Math.hypot(30, 10);
  assert.ok(
    Math.abs(Math.hypot(opposite[0] - anchor[0], opposite[1] - anchor[1]) - originalLength) < 1e-9,
  );
  const displayed = transformPath(result, geometry.pdfToView);
  const a = displayed.segments[1].to,
    p = displayed.segments[2].control1;
  assert.ok(
    Math.abs(
      Math.hypot((p[0] - a[0]) * geometry.width, (p[1] - a[1]) * geometry.height) -
        originalLength * 2,
    ) < 1e-8,
  );
  near(transformPath(displayed, geometry.viewToPdf).segments[2].control1, opposite);
});

test('line-to-cubic conversion preserves the straight segment and subpaths', () => {
  const result = convertPathNode(curve, 3, 'cubic');
  for (const t of [0, 0.2, 0.8, 1])
    near(sample([300, 60], result.segments[3], t), [300 + (10 - 300) * t, 60 + (20 - 60) * t]);
  assert.deepEqual(convertPathNode(result, 3, 'line'), curve);
  assert.deepEqual(result.segments[4], { type: 'close' });
});

test('deleting a subpath start promotes its next anchor and retains independent subpaths', () => {
  const path = {
    paint: 'stroke',
    segments: [
      { type: 'move', to: [0, 0] },
      { type: 'line', to: [10, 10] },
      { type: 'line', to: [20, 0] },
      { type: 'move', to: [30, 30] },
      { type: 'line', to: [40, 40] },
    ],
  };
  const result = deletePathNode(path, 0).path;
  assert.deepEqual(result.segments[0], { type: 'move', to: [10, 10] });
  assert.deepEqual(result.segments.slice(-2), path.segments.slice(-2));
  assert.throws(() => deletePathNode(result, 0), /at least two/);
});

test('path editing rejects malformed geometry and closing/nonexistent handles', () => {
  assert.throws(() => validatePath({ paint: 'stroke', segments: [{ type: 'line', to: [0, 0] }] }));
  assert.throws(() => movePathNode(curve, 1, 'control1', [NaN, 1]));
  assert.throws(() => movePathNode(curve, 4, 'anchor', [0, 0]));
  assert.throws(() => insertPathNode(curve, 1, 0));
  assert.throws(() => convertPathNode(curve, 0, 'cubic'));
  assert.throws(() => deletePathNode(curve, 4));
});
