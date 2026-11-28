import test from 'node:test';
import assert from 'node:assert/strict';
import { newPage, pipelineFor, pipelinePlan } from '../web/lib/model.js';
import {
  budgetPipeline,
  browserPixelBudget,
  naturalQuadSize,
  pipelineDimensions,
  rotatedSize,
} from '../web/lib/processing-geometry.js';
import { pageGeometry } from '../web/lib/pdf-layout.js';

function checkBudget(recipe, width, height, limit) {
  const sizes = pipelineDimensions(recipe, width, height);
  for (const size of Object.values(sizes)) {
    assert.ok(size.every((value) => Number.isInteger(value) && value > 0 && value <= 32768));
    assert.ok(size[0] * size[1] <= limit, `${size.join(' × ')} exceeds ${limit} pixels`);
  }
  return sizes;
}

test('a wide receipt is reduced before expanded deskew for both browser budgets', () => {
  const page = newPage('source', 'Long receipt', 20000, 1000);
  page.adjustments.deskew = 15;
  for (const limit of [24_000_000, 12_000_000]) {
    const recipe = pipelineFor(page, 20000, 1000, limit),
      sizes = checkBudget(recipe, 20000, 1000, limit);
    assert.equal(recipe.quad, null, 'un-cropped images retain the area-aware resize path');
    assert.equal(recipe.rotation_degrees, 15);
    assert.ok(
      recipe.output_size[0] < 10000,
      'the 20MP source must shrink before its 120MP expansion',
    );
    assert.ok(sizes.output[0] * sizes.output[1] > limit * 0.99, 'retain available resolution');
  }
  assert.equal(page.crop, null);
  assert.equal(page.width, 20000);
  assert.equal(page.height, 1000);
});

test('large diamond rectification is budgeted without moving any source corner', () => {
  const page = newPage('source', 'Perspective receipt', 20000, 1000);
  page.crop = [
    [0, 0.5],
    [0.5, 0],
    [1, 0.5],
    [0.5, 1],
  ];
  const expected = page.crop.map(([x, y]) => ({ x: x * 19999, y: y * 999 }));
  assert.deepEqual(naturalQuadSize({ points: expected }), [10013, 10013]);
  for (const limit of [24_000_000, 12_000_000]) {
    const recipe = pipelineFor(page, 20000, 1000, limit);
    assert.deepEqual(recipe.quad.points, expected);
    const sizes = checkBudget(recipe, 20000, 1000, limit);
    assert.equal(sizes.intermediate[0], sizes.intermediate[1]);
    assert.ok(sizes.output[0] * sizes.output[1] > limit * 0.99);
  }
  assert.deepEqual(page.crop, [
    [0, 0.5],
    [0.5, 0],
    [1, 0.5],
    [0.5, 1],
  ]);
});

test('locked paper aspect survives a simultaneous quarter turn and negative deskew budget', () => {
  const page = newPage('source', 'Paper', 20000, 1000);
  page.crop = [
    [0, 0.5],
    [0.5, 0],
    [1, 0.5],
    [0.5, 1],
  ];
  page.cropAspect = 'a4';
  page.rotation = 90;
  page.adjustments.deskew = -15;
  const recipe = pipelineFor(page, 20000, 1000, 12_000_000);
  checkBudget(recipe, 20000, 1000, 12_000_000);
  assert.ok(Math.abs(recipe.output_size[0] / recipe.output_size[1] - 210 / 297) < 0.001);
  assert.equal(recipe.rotation_quarters, 1);
  assert.equal(recipe.rotation_degrees, -15);
});

test('under-budget identity recipes keep exact dimensions and avoid resampling', () => {
  const page = newPage('source', 'Small page', 600, 780),
    recipe = pipelineFor(page, 600, 780);
  assert.equal(recipe.output_size, null);
  assert.equal(recipe.quad, null);
  assert.deepEqual(pipelineDimensions(recipe, 600, 780), {
    intermediate: [600, 780],
    output: [600, 780],
  });
  assert.equal(budgetPipeline(recipe, 600, 780), recipe);
});

test('raster budgeting preserves logical physical dimensions for original-size PDF pages', () => {
  const page = newPage('source', 'Wide receipt', 20000, 1000);
  page.adjustments.deskew = 15;
  const options = { paper: 'original', orientation: 'auto', dpi: 200, margins: 0 };
  const plans = [24_000_000, 12_000_000].map((limit) => pipelinePlan(page, 20000, 1000, limit));
  assert.deepEqual(plans[0].logicalSize, [19578, 6143]);
  assert.deepEqual(plans[1].logicalSize, plans[0].logicalSize);
  assert.notDeepEqual(plans[1].settings.output_size, plans[0].settings.output_size);
  const sizes = plans.map((plan) => {
    const output = pipelineDimensions(plan.settings, 20000, 1000).output;
    const physical = plan.logicalSize.map((value) => (value * 72) / options.dpi);
    const geometry = pageGeometry(...output, options, physical);
    return [geometry.pageWidth, geometry.pageHeight];
  });
  assert.deepEqual(sizes[0], sizes[1]);
  assert.deepEqual(sizes[0], [(19578 * 72) / 200, (6143 * 72) / 200]);
});

test('rotation planning matches pixel-center extents and quarter-turn symmetry', () => {
  assert.deepEqual(rotatedSize(600, 780, 0, 0), [600, 780]);
  assert.deepEqual(rotatedSize(600, 780, 1, 0), [780, 600]);
  assert.deepEqual(rotatedSize(600, 780, 0, 90), [780, 600]);
  assert.deepEqual(rotatedSize(600, 780, 0, -90), [780, 600]);
  assert.deepEqual(rotatedSize(20000, 1000, 0, 15), [19578, 6143]);
  for (const angle of [-15, -3.25, 3.25, 15]) {
    const base = rotatedSize(600, 780, 0, angle);
    assert.deepEqual(rotatedSize(600, 780, 1, angle), [base[1], base[0]]);
  }
  assert.deepEqual(rotatedSize(600, 780, 0, 0.01), [600, 780], 'match core no-op angle threshold');
});

test('device budget is shared by decode and processing, with conservative low-memory and touch limits', () => {
  const navigatorDescriptor = Object.getOwnPropertyDescriptor(globalThis, 'navigator');
  const mediaDescriptor = Object.getOwnPropertyDescriptor(globalThis, 'matchMedia');
  try {
    Object.defineProperty(globalThis, 'navigator', {
      configurable: true,
      value: { deviceMemory: 8 },
    });
    Object.defineProperty(globalThis, 'matchMedia', {
      configurable: true,
      value: () => ({ matches: false }),
    });
    assert.equal(browserPixelBudget(), 24_000_000);
    Object.defineProperty(globalThis, 'navigator', {
      configurable: true,
      value: { deviceMemory: 4 },
    });
    assert.equal(browserPixelBudget(), 12_000_000);
    Object.defineProperty(globalThis, 'navigator', { configurable: true, value: {} });
    Object.defineProperty(globalThis, 'matchMedia', {
      configurable: true,
      value: () => ({ matches: true }),
    });
    assert.equal(browserPixelBudget(), 12_000_000);
    const page = newPage('source', 'Receipt', 20000, 1000);
    page.adjustments.deskew = 15;
    checkBudget(pipelineFor(page, 20000, 1000), 20000, 1000, 12_000_000);
  } finally {
    if (navigatorDescriptor) Object.defineProperty(globalThis, 'navigator', navigatorDescriptor);
    else delete globalThis.navigator;
    if (mediaDescriptor) Object.defineProperty(globalThis, 'matchMedia', mediaDescriptor);
    else delete globalThis.matchMedia;
  }
});

test('invalid budgets and impossible minimum quad rasters fail before pixel work', () => {
  assert.throws(() => budgetPipeline({}, 600, 780, NaN), /budget/);
  assert.throws(() => budgetPipeline({}, 600, 780, 40_000_001), /budget/);
  assert.throws(() => budgetPipeline({}, 0, 780), /dimensions/);
  const quad = {
    points: [
      { x: 0, y: 0 },
      { x: 9, y: 0 },
      { x: 9, y: 9 },
      { x: 0, y: 9 },
    ],
  };
  assert.throws(() => budgetPipeline({ quad, rotation_degrees: 45 }, 10, 10, 4), /too small/);
});
