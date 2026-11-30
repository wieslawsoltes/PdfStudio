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
import { dispatchPdfEditing, PdfEditingWorkspace } from '../web/lib/pdf-editing.js';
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

const hierarchy = () => [
  object('group', [0, 0, 80, 140], { kind: 'form' }),
  object('nested', [10, 10, 60, 100], { kind: 'form', parent_id: 'group' }),
  object('text', [12, 12, 50, 20], { kind: 'text', parent_id: 'nested', text: 'Nested text' }),
  object('image', [20, 30, 50, 60], { kind: 'image', parent_id: 'nested' }),
  object('path', [30, 100, 40, 130], { parent_id: 'group' }),
  object('outside', [85, 10, 95, 30]),
  object('hidden', [85, 40, 95, 60], { visible: false }),
];

const selectionCommand = (workspace, ids, mode = 'replace') => ({
  type: 'pdf-object-select-many',
  ids,
  mode,
  sourceId: workspace.studio.page.pdfSourceId,
  pageIndex: workspace.studio.page.pdfPage,
  objectRevision: workspace.revision,
  selectionRevision: workspace.selectionRevision,
});

test('batch selection applies set operations while treating a Form and its descendants as one unit', async () => {
  const { workspace, calls } = harness(hierarchy());
  const select = (ids, mode) =>
    workspace.action('pdf-object-select-many', selectionCommand(workspace, ids, mode));
  await select(['text', 'group', 'nested', 'outside']);
  assert.deepEqual([...workspace.ids], ['group', 'outside']);
  await select(['text'], 'add');
  assert.deepEqual([...workspace.ids], ['outside', 'text']);
  await select(['nested'], 'add');
  assert.deepEqual([...workspace.ids], ['outside', 'nested']);
  await select(['text'], 'subtract');
  assert.deepEqual([...workspace.ids], ['outside']);
  await select(['group', 'outside']);
  await select(['image'], 'intersect');
  assert.deepEqual([...workspace.ids], ['group']);
  await select(['nested', 'outside'], 'toggle');
  assert.deepEqual([...workspace.ids], ['outside']);
  await select([], 'intersect');
  assert.deepEqual([...workspace.ids], []);
  assert.equal(calls.length, 0, 'selection creates no PDF revision');
});

test('a stale or malformed marquee never partially changes selection or mutates the PDF', async () => {
  const { workspace, editing, studio, calls } = harness(hierarchy());
  workspace.select(['outside']);
  const command = selectionCommand(workspace, ['text']);
  const originalRevision = workspace.selectionRevision;
  const invalid = [
    { sourceId: 'old-source' },
    { sourceId: undefined },
    { pageIndex: 1 },
    { pageIndex: undefined },
    { objectRevision: 'old' },
    { objectRevision: undefined },
    { selectionRevision: originalRevision - 1 },
    { selectionRevision: undefined },
    { ids: ['text', 'missing'] },
    { ids: ['text', 'text'] },
    { ids: ['hidden'] },
    { ids: [42] },
    { ids: null },
    { mode: 'union-and-delete' },
  ];
  for (const patch of invalid) {
    await assert.rejects(
      workspace.action(command.type, { ...command, ...patch }),
      /changed|selection|filtered/,
    );
    assert.deepEqual([...workspace.ids], ['outside']);
    assert.equal(workspace.selectionRevision, originalRevision);
  }
  editing.loaded = () => false;
  await assert.rejects(workspace.action(command.type, command), /context changed/);
  editing.loaded = () => true;
  studio.page.pdfSourceId = 'new-source';
  await assert.rejects(workspace.action(command.type, command), /context changed/);
  studio.page.pdfSourceId = command.sourceId;
  workspace.selectionOption('objectMarqueeMode', 'contain');
  await assert.rejects(workspace.action(command.type, command), /context changed/);
  workspace.select(['path']);
  await assert.rejects(workspace.action(command.type, command), /context changed/);
  assert.equal(calls.length, 0);
});

test('a marquee geometry budget failure preserves current selection and history', async () => {
  const { workspace, calls } = harness();
  workspace.select(['a', 'b']);
  const before = workspace.selectionRevision;
  await assert.rejects(
    workspace.action('pdf-object-select-many', {
      ...selectionCommand(workspace, []),
      limitReached: true,
    }),
    /Precision selection reached its geometry limit/,
  );
  assert.deepEqual([...workspace.ids], ['a', 'b']);
  assert.equal(workspace.selectionRevision, before);
  assert.equal(calls.length, 0);
});

test('typed selection, hidden-object inspection, similarity and inversion respect the active scope', async () => {
  const { workspace, calls } = harness(hierarchy());
  await workspace.action('pdf-object-select-all', {});
  assert.deepEqual([...workspace.ids], ['group', 'outside']);
  await assert.rejects(
    workspace.action('pdf-object-select', { id: 'hidden' }),
    /no longer available/,
  );
  await workspace.action('pdf-object-select', { id: 'hidden', allowHidden: true });
  assert.deepEqual([...workspace.ids], ['hidden']);
  await workspace.action('pdf-object-selection-filter', { value: 'text' });
  assert.deepEqual([...workspace.ids], []);
  assert.equal(workspace.snapshot(true).objectSelectableCount, 1);
  await workspace.action('pdf-object-select-all', {});
  assert.deepEqual([...workspace.ids], ['text']);
  await assert.rejects(
    workspace.action('pdf-object-select-many', selectionCommand(workspace, ['image'])),
    /filtered/,
  );
  await workspace.action('pdf-object-selection-filter', { value: 'all' });
  await workspace.action('pdf-object-select-invert', {});
  assert.deepEqual([...workspace.ids], ['image', 'path', 'outside']);
  workspace.select(['path']);
  await workspace.action('pdf-object-select-similar', { mode: 'kind' });
  assert.deepEqual([...workspace.ids], ['path', 'outside']);
  await workspace.action('pdf-object-isolate', { id: 'group' });
  await workspace.action('pdf-object-selection-filter', { value: 'path' });
  await workspace.action('pdf-object-select-all', {});
  assert.deepEqual([...workspace.ids], ['path']);
  assert.equal(workspace.snapshot(true).objectSelectableCount, 1);
  assert.equal(calls.length, 0);
});

test('group isolation supports nested navigation, prevents scope escape, and resets on source replacement', async () => {
  const { workspace, studio, calls } = harness(hierarchy());
  workspace.select(['group']);
  await assert.rejects(workspace.action('pdf-object-isolate', { id: 'missing' }), /Select a group/);
  assert.equal(workspace.isolationId, null);
  await workspace.action('pdf-object-select-children', {});
  assert.deepEqual([...workspace.ids], ['nested', 'path']);
  workspace.select(['text']);
  await workspace.action('pdf-object-select-parent', {});
  assert.deepEqual([...workspace.ids], ['nested']);
  await workspace.action('pdf-object-isolate', { id: 'group' });
  assert.deepEqual([...workspace.ids], []);
  assert.equal(workspace.snapshot(true).objectIsolationDepth, 1);
  await assert.rejects(
    workspace.action('pdf-object-select', { id: 'outside' }),
    /no longer available/,
  );
  await assert.rejects(
    workspace.action('pdf-object-select-many', selectionCommand(workspace, ['group'])),
    /filtered/,
  );
  await workspace.action('pdf-object-select', { id: 'nested' });
  await workspace.action('pdf-object-isolate', {});
  assert.equal(workspace.snapshot(true).objectIsolationDepth, 2);
  await workspace.action('pdf-object-select-all', {});
  assert.deepEqual([...workspace.ids], ['text', 'image']);
  workspace.select(['text']);
  await assert.rejects(workspace.action('pdf-object-select-parent', {}), /no selectable parent/);
  await workspace.action('pdf-object-exit-isolation', {});
  assert.equal(workspace.isolationId, 'group');
  assert.deepEqual([...workspace.ids], ['nested']);
  await workspace.action('pdf-object-exit-isolation', {});
  assert.equal(workspace.isolationId, null);
  assert.deepEqual([...workspace.ids], ['group']);
  await workspace.action('pdf-object-isolate', {});
  const stale = selectionCommand(workspace, ['path']);
  studio.page.pdfSourceId = 'edited-source';
  workspace.inspect(hierarchy(), 2);
  assert.equal(workspace.isolationId, null);
  assert.deepEqual([...workspace.ids], []);
  await assert.rejects(workspace.action(stale.type, stale), /context changed/);
  assert.equal(calls.length, 0);
});

test('overlap navigation retains a validated front-to-back stack and wraps in both directions', async () => {
  const { workspace, calls } = harness();
  const choose = { id: 'c', candidates: ['c', 'b', 'a'] };
  await workspace.action('pdf-object-select', choose);
  assert.equal(workspace.snapshot(true).objectHitStackIndex, 0);
  await workspace.action('pdf-object-cycle', { direction: 1 });
  assert.deepEqual([...workspace.ids], ['b']);
  assert.deepEqual(workspace.hitStack, choose.candidates);
  await workspace.action('pdf-object-cycle', { direction: -1 });
  assert.deepEqual([...workspace.ids], ['c']);
  await workspace.action('pdf-object-cycle', { direction: -1 });
  assert.deepEqual([...workspace.ids], ['a']);
  await workspace.action('pdf-object-cycle', { direction: 1 });
  assert.deepEqual([...workspace.ids], ['c']);
  for (const candidates of [['b'], ['c', 'c'], ['c', 'missing'], 'c']) {
    await assert.rejects(
      workspace.action('pdf-object-select', { id: 'c', candidates }),
      /overlap selection/,
    );
    assert.deepEqual(workspace.hitStack, choose.candidates);
    assert.deepEqual([...workspace.ids], ['c']);
  }
  await assert.rejects(workspace.action('pdf-object-cycle', { direction: 0 }), /next or previous/);
  const stale = workspace.selectionRevision;
  await workspace.action('pdf-object-selection-options', {
    key: 'objectSelectThrough',
    value: false,
  });
  assert.deepEqual(workspace.hitStack, []);
  await assert.rejects(
    workspace.action('pdf-object-cycle', { direction: 1, selectionRevision: stale }),
    /context changed/,
  );
  await assert.rejects(workspace.action('pdf-object-cycle', {}), /Click a group/);
  await workspace.action('pdf-object-select', choose);
  await workspace.action('pdf-object-selection-filter', { value: 'text' });
  assert.deepEqual(workspace.hitStack, []);
  assert.equal(calls.length, 0);
});

test('approximate overlap flags follow each candidate through cycling and invalidate with the stack', async () => {
  const { workspace } = harness();
  const command = {
    id: 'a',
    candidates: ['a', 'b', 'c'],
    approximate: false,
    approximateCandidates: ['b'],
  };
  await workspace.action('pdf-object-select', command);
  assert.equal(workspace.snapshot(true).objectHitApproximate, false);
  await workspace.action('pdf-object-cycle', { direction: 1 });
  assert.equal(workspace.snapshot(true).objectHitApproximate, true);
  await workspace.action('pdf-object-cycle', { direction: 1 });
  assert.equal(workspace.snapshot(true).objectHitApproximate, false);
  for (const approximateCandidates of [['missing'], ['b', 'b'], 'b']) {
    await assert.rejects(
      workspace.action('pdf-object-select', { ...command, approximateCandidates }),
      /overlap selection/,
    );
    assert.deepEqual([...workspace.ids], ['c']);
    assert.deepEqual(workspace.snapshot(true).objectHitApproximateIds, ['b']);
  }
  await workspace.action('pdf-object-select', { id: 'b', candidates: command.candidates });
  assert.equal(workspace.snapshot(true).objectHitApproximate, true);
  workspace.selectionOption('objectSnap', false);
  assert.equal(workspace.snapshot(true).objectHitApproximate, false);
  assert.deepEqual(workspace.snapshot(true).objectHitApproximateIds, []);
});

test('appearance similarity ignores text and geometry while respecting run font, size, weight and paint style', async () => {
  const run = {
    text: 'First',
    font: { kind: 'standard', name: 'Helvetica' },
    size: 12,
    weight: 400,
    color: [0.2, 0.3, 0.4],
  };
  const text = (id, patch = {}) =>
    object(id, [10, 10, 30, 30], {
      kind: 'text',
      fill: [0.2, 0.3, 0.4],
      font_size: 12,
      text_runs: [run],
      ...patch,
    });
  const { workspace } = harness([
    text('reference'),
    text('same', {
      bounds: [20, 20, 50, 40],
      text_runs: [{ ...run, text: 'Different words', size: 12.0000001 }],
    }),
    text('bold', { text_runs: [{ ...run, weight: 700 }] }),
    text('large', { text_runs: [{ ...run, size: 14 }] }),
    text('font', { text_runs: [{ ...run, font: { kind: 'standard', name: 'Courier' } }] }),
    text('color', { text_runs: [{ ...run, color: [0.9, 0.3, 0.4] }] }),
    text('hidden', { visible: false }),
    object('path', [10, 10, 30, 30], { fill: [0.2, 0.3, 0.4] }),
  ]);
  workspace.select(['reference']);
  await workspace.action('pdf-object-select-similar', { mode: 'style' });
  assert.deepEqual([...workspace.ids], ['reference', 'same']);
  await workspace.action('pdf-object-select-similar', { mode: 'kind' });
  assert.deepEqual([...workspace.ids], ['reference', 'same', 'bold', 'large', 'font', 'color']);
});

test('page alignment handles a single object and key alignment retains the last-added object across edits', async () => {
  const { workspace, editing, calls } = harness();
  workspace.select(['a']);
  await workspace.action('pdf-object-align', { alignment: 'right', reference: 'page' });
  const single = calls[0].commands[0];
  assert.equal(single.targets.length, 1);
  near(
    point(workspace.geometry().pdfToView, point(single.edit.transforms[0].matrix, [40, 120])),
    [1, 0.2],
  );
  workspace.select(['b', 'a']);
  editing.draft.objectAlignReference = 'key';
  for (let attempt = 0; attempt < 2; attempt++) {
    await workspace.action('pdf-object-align', { alignment: 'left' });
    const command = calls.at(-1).commands[0];
    near(command.edit.transforms.find((entry) => entry.id === 'a').matrix, [1, 0, 0, 1, 0, 0]);
    near(
      point(
        workspace.geometry().pdfToView,
        point(command.edit.transforms.find((entry) => entry.id === 'b').matrix, [60, 80]),
      ),
      [0.1, 70 / 150],
    );
    assert.equal(workspace.snapshot(true).objectKeyId, 'a');
    assert.deepEqual([...workspace.ids], ['b', 'a']);
  }
});

test('key-object alignment survives fresh occurrence IDs from the PDF transaction', async () => {
  const { workspace, editing, studio, calls } = harness();
  editing.apply = async (commands, label) => {
    calls.push({ commands, label });
    studio.page.pdfSourceId = 'rewritten-source';
    workspace.inspect(
      [
        object('fresh-a', [10, 100, 40, 120]),
        object('fresh-b', [10, 40, 40, 80]),
        object('c', [30, 20, 50, 30]),
      ],
      2,
    );
    return { outcomes: [{ object_ids: ['fresh-a', 'fresh-b'] }] };
  };
  workspace.select(['b', 'a']);
  await workspace.action('pdf-object-align', { alignment: 'left', reference: 'key' });
  assert.deepEqual([...workspace.ids], ['fresh-b', 'fresh-a']);
  assert.equal(workspace.snapshot(true).objectKeyId, 'fresh-a');
  assert.equal(calls.length, 1);
});

test('selection context changes reject stale transform completion even when IDs and bounds still match', async () => {
  const { workspace, studio, calls } = harness();
  workspace.select(['a']);
  const capture = workspace.snapshot(true);
  const command = {
    type: 'pdf-object-transform',
    ids: ['a'],
    sourceId: studio.page.pdfSourceId,
    pageIndex: 0,
    objectRevision: capture.objectRevision,
    selectionRevision: capture.objectSelectionRevision,
    expected: [{ id: 'a', fingerprint: 'hash-a' }],
    fromBounds: capture.objectSelectionBounds,
    bounds: [0.2, 0.2, 0.3, 20 / 150],
  };
  workspace.selectionOption('objectSelectionDrag', 'pan');
  await assert.rejects(workspace.action(command.type, command), /selection changed/);
  assert.equal(calls.length, 0);
});

test('smart-snap options invalidate captures only when changed and reject unknown settings', async () => {
  const { workspace, editing, calls } = harness();
  workspace.select(['a']);
  for (const key of ['objectSnap', 'objectSnapPage']) {
    assert.equal(editing.draft[key], 'true');
    const capture = selectionCommand(workspace, ['b']);
    await workspace.action('pdf-object-selection-options', { key, value: false });
    assert.equal(editing.draft[key], 'false');
    assert.equal(workspace.selectionRevision, capture.selectionRevision + 1);
    await assert.rejects(workspace.action(capture.type, capture), /context changed/);
    await workspace.action('pdf-object-selection-options', { key, value: 'false' });
    assert.equal(workspace.selectionRevision, capture.selectionRevision + 1);
    await assert.rejects(
      workspace.action('pdf-object-selection-options', { key, value: 'sometimes' }),
      /Unknown selection option/,
    );
    assert.equal(editing.draft[key], 'false');
  }
  await assert.rejects(
    workspace.action('pdf-object-selection-options', { key: 'objectSnapUnsafe', value: true }),
    /Unknown selection option/,
  );
  assert.equal(calls.length, 0);
});

test('object-list pagination counts filtered records and recomputes when leaving isolation', async () => {
  const { workspace, editing } = harness([
    object('group', [0, 0, 100, 150], { kind: 'form' }),
    ...Array.from({ length: 300 }, (_, index) => object(`path-${index}`, [1, 1, 2, 2])),
    ...Array.from({ length: 140 }, (_, index) =>
      object(`text-${index}`, [1, 1, 2, 2], { kind: 'text', parent_id: 'group', text: 'A' }),
    ),
  ]);
  workspace.filterSelection('text');
  workspace.select(['text-0']);
  assert.equal(editing.draft.objectListPage, '0');
  workspace.select(['text-139']);
  assert.equal(editing.draft.objectListPage, '1');
  await workspace.action('pdf-object-isolate', { id: 'group' });
  workspace.select(['text-0']);
  assert.equal(editing.draft.objectListPage, '0');
  await workspace.action('pdf-object-exit-isolation', {});
  workspace.filterSelection('all');
  workspace.select(['text-0']);
  assert.equal(editing.draft.objectListPage, '2');
});

test('equal-center distribution keeps endpoints fixed and emits one transactional transform for both axes', async () => {
  for (const axis of ['horizontal', 'vertical']) {
    const { workspace, calls } = harness();
    workspace.select(['a', 'b', 'c']);
    await workspace.action('pdf-object-distribute', { axis, spacing: 'centers' });
    assert.equal(calls.length, 1);
    assert.equal(calls[0].commands.length, 1);
    const geometry = workspace.geometry(),
      dimension = axis === 'horizontal' ? 0 : 1;
    const before = workspace
      .selected()
      .map((item) => ({
        id: item.id,
        center: point(geometry.pdfToView, [
          (item.bounds[0] + item.bounds[2]) / 2,
          (item.bounds[1] + item.bounds[3]) / 2,
        ]),
      }))
      .sort((a, b) => a.center[dimension] - b.center[dimension]);
    const transforms = calls[0].commands[0].edit.transforms;
    const after = before.map((item) =>
      point(
        geometry.pdfToView,
        point(
          transforms.find((entry) => entry.id === item.id).matrix,
          point(geometry.viewToPdf, item.center),
        ),
      ),
    );
    near(after[0], before[0].center);
    near(after.at(-1), before.at(-1).center);
    assert.ok(
      Math.abs(after[1][dimension] - (after[0][dimension] + after[2][dimension]) / 2) < 1e-8,
    );
    after.forEach((value, index) =>
      assert.ok(Math.abs(value[1 - dimension] - before[index].center[1 - dimension]) < 1e-8),
    );
  }
});

test('dense-page selection reuses lookup caches and bulk normalization remains linear', async () => {
  const count = 12000;
  const { workspace, calls } = harness(
    Array.from({ length: count }, (_, index) => object(`object-${index}`, [1, 1, 2, 2])),
  );
  workspace.snapshot(true);
  let pageReads = 0;
  workspace.items = new Proxy(workspace.items, {
    get(target, key, receiver) {
      if (typeof key === 'string' && /^\d+$/.test(key)) pageReads++;
      return Reflect.get(target, key, receiver);
    },
  });
  for (let index = 0; index < 20; index++) {
    workspace.select([`object-${index}`]);
    workspace.snapshot(true);
  }
  assert.equal(pageReads, 0, 'single-object selection must not scan all page objects');
  workspace.select(Array.from({ length: count / 2 }, (_, index) => `object-${index}`));
  let ancestryCalls = 0;
  const ancestors = workspace.ancestors.bind(workspace);
  workspace.ancestors = (id) => {
    ancestryCalls++;
    return ancestors(id);
  };
  await workspace.action(
    'pdf-object-select-many',
    selectionCommand(
      workspace,
      Array.from({ length: count / 2 }, (_, index) => `object-${index + count / 2}`),
      'add',
    ),
  );
  assert.equal(workspace.ids.size, count);
  assert.ok(ancestryCalls < count * 8, `bulk operation visited ancestry ${ancestryCalls} times`);
  assert.equal(pageReads, 0);
  assert.equal(calls.length, 0);
});

test('selection controls dispatch without entering the PDF mutation runner and preserve failure attribution', async () => {
  const { studio, editing, workspace, calls } = harness(hierarchy());
  const failures = [],
    original = { feature: 'objects' };
  studio.guidanceOperation = original;
  studio.run = () => assert.fail('ephemeral selection must not create a busy mutation task');
  studio.fail = (error, operation) => failures.push({ error, operation });
  editing.action = (type, command) => workspace.action(type, command);
  studio.pdfEditing = editing;
  const send = (type, command = {}) => dispatchPdfEditing(studio, { type, ...command });
  await send('pdf-object-selection-filter', { value: 'all' });
  await send('pdf-object-selection-options', { key: 'objectSelectionDrag', value: 'marquee' });
  await send('pdf-object-select-many', selectionCommand(workspace, ['text']));
  await send('pdf-object-select-parent');
  await send('pdf-object-select-children');
  await send('pdf-object-select-similar', { mode: 'kind' });
  await send('pdf-object-select-invert');
  await send('pdf-object-isolate', { id: 'group' });
  await send('pdf-object-exit-isolation');
  await send('pdf-object-select', { id: 'outside', candidates: ['outside', 'group'] });
  await send('pdf-object-cycle', { direction: 1 });
  assert.equal(failures.length, 0);
  await send('pdf-object-select-many', {
    ...selectionCommand(workspace, ['text']),
    sourceId: 'stale',
  });
  assert.equal(failures.length, 1);
  assert.match(failures[0].error.message, /context changed/);
  assert.equal(failures[0].operation, original);
  assert.equal(calls.length, 0);
});
