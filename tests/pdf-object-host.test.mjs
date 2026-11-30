import test from 'node:test';
import assert from 'node:assert/strict';
import {
  affine,
  approximatelyEqual,
  boundsTransform,
  fittedImagePlacement,
  inverse,
  multiply,
  objectPageGeometry,
  pdfObjectBounds,
  point,
  rotationTransform,
  viewDeltaToPdf,
} from '../web/lib/pdf-objects-geometry.js';
import { PdfEditingWorkspace } from '../web/lib/pdf-editing.js';
import { PdfObjectWorkspace, OBJECT_DRAFT } from '../web/lib/pdf-objects.js';

const near = (actual, expected, message = '') =>
  assert.ok(
    approximatelyEqual(actual, expected, 1e-8),
    `${message}: ${JSON.stringify(actual)} != ${JSON.stringify(expected)}`,
  );
const pageInfo = {
  media_box: [-80, -40, 420, 660],
  crop_box: [-30, 20, 370, 620],
  user_unit: 2,
  rotation: 0,
};

test('PDF object coordinates preserve nonzero CropBox origins, UserUnit, and every source/display quarter-turn', () => {
  const pdfCorners = [
    [-30, 620],
    [370, 620],
    [370, 20],
    [-30, 20],
  ];
  const expected = [
    [0, 0],
    [1, 0],
    [1, 1],
    [0, 1],
  ];
  for (const native of [0, 90, 180, 270])
    for (const studio of [0, 90, 180, 270]) {
      const geometry = objectPageGeometry({ rotation: studio }, { ...pageInfo, rotation: native });
      const offset = ((native + studio) / 90) % 4;
      pdfCorners.forEach((corner, index) =>
        near(
          point(geometry.pdfToView, corner),
          expected[(index + offset) % 4],
          `native ${native}, display ${studio}, corner ${index}`,
        ),
      );
      near(point(geometry.viewToPdf, point(geometry.pdfToView, [123, 456])), [123, 456]);
      assert.equal(geometry.width, (native + studio) % 180 ? 1200 : 800);
      assert.equal(geometry.height, (native + studio) % 180 ? 800 : 1200);
    }
});

test('existing PDF.js viewport is authoritative and view deltas are conjugated into PDF space', () => {
  const page = {
    rotation: 90,
    pdfViewport: { width: 1200, height: 800, transform: [0, 2, 2, 0, -40, 60] },
  };
  const geometry = objectPageGeometry(page, { ...pageInfo, rotation: 90 });
  const original = [120, 300],
    delta = [1.5, 0.1, -0.2, 0.8, 0.05, -0.1];
  const changed = point(viewDeltaToPdf(delta, geometry), original);
  near(point(geometry.pdfToView, changed), point(delta, point(geometry.pdfToView, original)));
  near(multiply(geometry.pdfToView, geometry.viewToPdf), [1, 0, 0, 1, 0, 0]);
});

test('rotation and image placement preserve physical aspect on nonsquare, rotated PDF pages', () => {
  for (const native of [0, 90, 180, 270])
    for (const studio of [0, 90, 180, 270]) {
      const geometry = objectPageGeometry({ rotation: studio }, { ...pageInfo, rotation: native });
      const bounds = [0.2, 0.3, 0.3, 0.2],
        matrix = rotationTransform(bounds, 90, geometry);
      const origin = point(matrix, [bounds[0], bounds[1]]),
        edge = point(matrix, [bounds[0] + bounds[2], bounds[1]]);
      assert.ok(
        Math.abs((edge[1] - origin[1]) * geometry.height - bounds[2] * geometry.width) < 1e-6,
      );
      assert.ok(Math.abs(edge[0] - origin[0]) < 1e-8);
      const fit = fittedImagePlacement(geometry, 300, 100),
        [l, b, r, t] = fit.rect;
      const final = multiply(
        geometry.pdfToView,
        multiply(fit.transform, [r - l, 0, 0, t - b, l, b]),
      );
      const bl = point(final, [0, 0]),
        br = point(final, [1, 0]),
        tl = point(final, [0, 1]);
      near([bl[1], tl[0]], [br[1], bl[0]]);
      assert.ok(br[0] > bl[0] && bl[1] > tl[1]);
      assert.ok(bl[0] >= 0 && br[0] <= 1 && tl[1] >= 0 && bl[1] <= 1);
      assert.ok(
        Math.abs(((br[0] - bl[0]) * geometry.width) / ((bl[1] - tl[1]) * geometry.height) - 3) <
          1e-8,
      );
    }
});

test('malformed or singular PDF object transformations are rejected before editing', () => {
  for (const matrix of [
    [1, 0, 0, 0, 0, 0],
    [1, 0, 0, 1, NaN, 0],
    [1, 0, 0, 1, 0],
  ])
    assert.throws(() => affine(matrix));
  assert.throws(() => inverse([0, 0, 0, 0, 0, 0]));
  assert.throws(() => boundsTransform([0, 0, 0, 1], [0, 0, 1, 1]));
  assert.throws(() => objectPageGeometry({ rotation: 45 }, pageInfo));
});

const capabilities = Object.fromEntries(
  [
    'transform',
    'delete',
    'duplicate',
    'arrange',
    'style',
    'replace_text',
    'replace_image',
    'clip',
    'copy',
  ].map((key) => [key, true]),
);
const object = (id, bounds, extra = {}) => ({
  id,
  fingerprint: `hash-${id}`,
  kind: 'path',
  bounds,
  capabilities: { ...capabilities },
  editable: true,
  ...extra,
});
function harness(
  items = [
    object('a', [10, 100, 40, 120]),
    object('b', [60, 40, 90, 80]),
    object('c', [30, 20, 50, 30]),
  ],
) {
  const pages = [
    {
      id: 'page-a',
      pdfSourceId: 'source-a',
      pdfPage: 0,
      rotation: 0,
      adjustments: {},
      pdfViewport: { width: 100, height: 150, transform: [1, 0, 0, -1, 0, 150] },
    },
    {
      id: 'page-b',
      pdfSourceId: 'source-a',
      pdfPage: 1,
      rotation: 90,
      adjustments: {},
      pdfViewport: { width: 300, height: 200, transform: [0, 2, 2, 0, 40, 60] },
    },
  ];
  // isEdited compares the full adjustment profile, as production documents do.
  const defaults = {
    preset: 'original',
    brightness: 0,
    contrast: 0,
    saturation: 0,
    sharpen: 0,
    denoise: 0,
    shadow: 0,
    deskew: 0,
    exposure: 0,
    gamma: 100,
    temperature: 0,
    tint: 0,
    highlights: 0,
    shadows: 0,
    lens: 0,
    localContrast: 0,
    whiteBalance: 0,
  };
  pages.forEach((page) => (page.adjustments = { ...defaults }));
  const studio = {
    document: { id: 'document-a', pages },
    selectedId: 'page-a',
    tool: 'pdf-object',
    get page() {
      return this.document.pages.find((page) => page.id === this.selectedId);
    },
    publish() {},
    status: '',
    assets: {
      async get() {
        return new Blob(['%PDF-source']);
      },
    },
    processor: {
      async request(operation) {
        assert.equal(operation, 'pdf-export-objects');
        return { bytes: new Uint8Array([37, 80, 68, 70]) };
      },
    },
  };
  const calls = [];
  const editing = {
    studio,
    registeredFonts: new Map(),
    async fontBytes() {
      return new Uint8Array([1]);
    },
    request: PdfEditingWorkspace.prototype.request,
    draft: { ...OBJECT_DRAFT },
    info: {
      pages: [
        { ...pageInfo, media_box: [0, 0, 100, 150], crop_box: [0, 0, 100, 150], user_unit: 1 },
        pageInfo,
      ],
    },
    loaded: () => true,
    async apply(commands, label, binary = {}) {
      calls.push({ commands, label, binary });
      return {
        outcomes: commands.map((command) => ({
          object_ids: command.targets.map((target) => target.id),
        })),
      };
    },
  };
  const workspace = new PdfObjectWorkspace(editing);
  workspace.inspect(items, 1);
  return { studio, editing, workspace, calls };
}

test('object gesture guard rejects stale page, source, revision, selection, fingerprints, and bounds', async () => {
  const { studio, workspace, calls } = harness();
  workspace.select(['a']);
  const state = workspace.snapshot(true);
  const command = {
    type: 'pdf-object-transform',
    ids: ['a'],
    sourceId: studio.page.pdfSourceId,
    pageIndex: 0,
    objectRevision: state.objectRevision,
    expected: [{ id: 'a', fingerprint: 'hash-a' }],
    fromBounds: state.objectSelectionBounds,
    bounds: [0.2, 0.2, 0.3, 20 / 150],
  };
  for (const patch of [
    { sourceId: 'other' },
    { pageIndex: 1 },
    { objectRevision: 'old' },
    { ids: ['b'] },
    { expected: [{ id: 'a', fingerprint: 'old' }] },
    { fromBounds: [0, 0, 1, 1] },
  ])
    await assert.rejects(
      workspace.action(command.type, { ...command, ...patch }),
      /changed|selection|Select/,
    );
  assert.equal(calls.length, 0);
  await workspace.action(command.type, command);
  assert.equal(calls.length, 1);
  const sent = calls[0].commands[0];
  assert.equal(sent.type, 'edit_objects');
  assert.deepEqual(sent.targets, [{ id: 'a', fingerprint: 'hash-a' }]);
  const g = workspace.geometry();
  const before = pdfObjectBounds(workspace.items[0], g);
  const after = point(g.pdfToView, point(sent.edit.matrix, [10, 120]));
  near(after, [command.bounds[0], command.bounds[1]]);
  assert.notDeepEqual(before, command.bounds);
});

test('alignment and distribution validate all targets in one atomic transform_each command', async () => {
  const { workspace, calls } = harness();
  workspace.select(['a', 'b', 'c']);
  await workspace.action('pdf-object-align', { alignment: 'left' });
  await workspace.action('pdf-object-distribute', { axis: 'vertical' });
  for (const call of calls) {
    assert.equal(call.commands.length, 1);
    const command = call.commands[0];
    assert.equal(command.edit.type, 'transform_each');
    assert.equal(command.targets.length, 3);
    assert.deepEqual(
      new Set(command.edit.transforms.map((item) => item.id)),
      new Set(['a', 'b', 'c']),
    );
  }
  const transforms = calls[0].commands[0].edit.transforms;
  for (const entry of transforms) {
    const item = workspace.items.find((item) => item.id === entry.id);
    const transformed = point(
      workspace.geometry().pdfToView,
      point(entry.matrix, [item.bounds[0], item.bounds[3]]),
    );
    assert.ok(Math.abs(transformed[0] - 0.1) < 1e-7);
  }
});

test('Form groups and their descendants cannot be selected for a double transform', async () => {
  const { workspace } = harness([
    object('form', [0, 0, 100, 150], { kind: 'form' }),
    object('child', [10, 10, 20, 20], { parent_id: 'form' }),
    object('other', [30, 30, 40, 40]),
  ]);
  await workspace.action('pdf-object-select-all', {});
  assert.deepEqual([...workspace.ids], ['form', 'other']);
  await workspace.action('pdf-object-select', { id: 'child', additive: true });
  assert.deepEqual([...workspace.ids], ['other', 'child']);
  await workspace.action('pdf-object-select', { id: 'form', additive: true });
  assert.deepEqual([...workspace.ids], ['other', 'form']);
});

test('portable clipboard retains physical placement across rotated pages and survives source revision/project changes', async () => {
  const { studio, workspace, calls } = harness();
  workspace.select(['a']);
  await workspace.copy(true);
  assert.equal(calls[0].commands[0].edit.type, 'delete');
  const sourceGeometry = workspace.geometry();
  studio.selectedId = 'page-b';
  workspace.inspect([], 2);
  assert.equal(workspace.snapshot(true).canPaste, true);
  const targetGeometry = workspace.geometry();
  await workspace.action('pdf-object-paste', {});
  const command = calls[1].binary;
  assert.deepEqual([...command.clipboardBytes], [37, 80, 68, 70]);
  const original = [10, 100],
    sourceView = point(sourceGeometry.pdfToView, original);
  const targetView = point(targetGeometry.pdfToView, point(command.clipboardMatrix, original));
  near(
    [targetView[0] * targetGeometry.width, targetView[1] * targetGeometry.height],
    [sourceView[0] * sourceGeometry.width + 12, sourceView[1] * sourceGeometry.height + 12],
  );
  studio.selectedId = 'page-a';
  workspace.inspect([object('a', [10, 100, 40, 120])], 3);
  workspace.select(['a']);
  await workspace.copy(false);
  studio.page.pdfSourceId = 'new-source';
  studio.document.id = 'another-project';
  workspace.inspect([object('a', [10, 100, 40, 120])], 4);
  assert.equal(workspace.snapshot(true).canPaste, true);
  await workspace.action('pdf-object-paste-in-place', {});
  near(calls.at(-1).binary.clipboardMatrix, [1, 0, 0, 1, 0, 0]);
});

test('per-object capabilities reject unsupported changes before a PDF revision is created', async () => {
  const { workspace, calls } = harness([
    object('blocked', [10, 10, 20, 20], {
      capabilities: { ...capabilities, style: false },
      unsupported_reason: 'Pattern color requires its original resource',
    }),
  ]);
  workspace.select(['blocked']);
  await assert.rejects(workspace.action('pdf-object-style', { target: 'fill' }), /Pattern color/);
  assert.equal(calls.length, 0);
});

test('text replacement validates the native engine font-size range before creating a revision', async () => {
  const { workspace, editing, calls } = harness([
    object('text', [10, 10, 20, 20], { kind: 'text', text: 'Original', font_size: 12 }),
  ]);
  workspace.select(['text']);
  for (const size of ['0.1', '1000.1', '', 'NaN']) {
    editing.draft.objectFontSize = size;
    await assert.rejects(
      workspace.action('pdf-object-text', {}),
      /Font size must be between 1 and 1000/,
    );
  }
  assert.equal(calls.length, 0);
  for (const size of ['1', '1000']) {
    editing.draft.objectFontSize = size;
    await workspace.action('pdf-object-text', {});
    assert.equal(calls.at(-1).commands[0].edit.size, Number(size));
  }
});

test('explicit object selection enters object mode without internal outcome selection changing tools', async () => {
  const { studio, workspace } = harness();
  for (const type of ['pdf-object-select', 'pdf-object-select-all']) {
    studio.tool = 'select';
    studio.compare = true;
    await workspace.action(type, { id: 'a' });
    assert.equal(studio.tool, 'pdf-object');
    assert.equal(studio.compare, false);
    assert.ok(workspace.ids.size);
  }
  studio.tool = 'select';
  workspace.select(['b']);
  assert.equal(studio.tool, 'select');
});
