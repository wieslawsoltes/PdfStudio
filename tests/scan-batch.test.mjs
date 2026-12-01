import test from 'node:test';
import assert from 'node:assert/strict';
import {
  analyzeScanPixels,
  applyBatchOrder,
  batchPageBinding,
  deriveBatchDocuments,
  normalizeBatchRecipe,
  parsePageRange,
  planScanBatch,
  reviewScanBatch,
  tagCaptureBatch,
  validateBatchNameTemplate,
  validateBatchPlan,
} from '../web/lib/scan-batch.js';
import { DEFAULT_ADJUSTMENTS, DEFAULT_EXPORT } from '../web/lib/model.js';
import { ScanBatchWorkspace } from '../web/lib/scan-batch-workspace.js';

const document = (count = 6) => ({
  version: 1,
  id: 'source-document',
  title: 'Receipts',
  modified: 100,
  export: { ...DEFAULT_EXPORT },
  pages: Array.from({ length: count }, (_value, index) => ({
    id: `page-${index + 1}`,
    sourceId: `source-${index + 1}`,
    name: `Scan ${index + 1}`,
    width: 100,
    height: 150,
    rotation: 0,
    crop: null,
    cropAspect: 'auto',
    adjustments: { ...DEFAULT_ADJUSTMENTS },
    annotations: [],
    ocr: [],
  })),
});
const ids = (pages) => pages.map((page) => page.id);
const planOptions = { id: 'batch-test', date: '2026-12-01' };
function whiteImage(width = 40, height = 60) {
  return { width, height, pixels: new Uint8ClampedArray(width * height * 4).fill(255) };
}
function inkImage() {
  const image = whiteImage();
  for (let y = 10; y < 40; y += 5)
    for (let x = 5; x < 32; x++) {
      const at = (y * image.width + x) * 4;
      image.pixels[at] = image.pixels[at + 1] = image.pixels[at + 2] = 0;
    }
  return image;
}
function blankEvidence(page) {
  return { ...analyzeScanPixels(whiteImage()), binding: batchPageBinding(page) };
}

test('quality review binds only pages with evidence in a 10,000-page document', () => {
  const source = document(10000),
    measured = source.pages[4321],
    evidence = new Map([[measured.id, blankEvidence(measured)]]);
  let recipeReads = 0;
  for (const page of source.pages) {
    const annotations = page.annotations;
    Object.defineProperty(page, 'annotations', {
      get() {
        recipeReads++;
        return annotations;
      },
    });
  }
  const review = reviewScanBatch(source.pages, { evidence });
  assert.equal(review.pageCount, 10000);
  assert.equal(review.analyzedCount, 1);
  assert.equal(review.pendingCount, 9999);
  assert.equal(recipeReads, 1);
  assert.deepEqual(
    review.findings.map((item) => item.pageId),
    [measured.id],
  );
});

test('range selection is bounded, deduplicated and preserves source order', () => {
  const pages = document(10).pages;
  assert.deepEqual(parsePageRange('1-3, 2, odd, last', pages), [
    'page-1',
    'page-2',
    'page-3',
    'page-5',
    'page-7',
    'page-9',
    'page-10',
  ]);
  assert.deepEqual(parsePageRange('even', pages), [
    'page-2',
    'page-4',
    'page-6',
    'page-8',
    'page-10',
  ]);
  assert.deepEqual(parsePageRange('', pages), ids(pages));
  for (const range of ['0', '11', '3-1', '1,,3', '-1', 'all,2', '1;2', '1.5'])
    assert.throws(() => parsePageRange(range, pages));
});

test('manual duplex handles reversed backs and an unmatched final front without losing pages', () => {
  const source = document(5);
  const reverse = planScanBatch(source, { order: 'duplex', reverseBacks: true }, planOptions);
  assert.deepEqual(reverse.selectedPageIds, ['page-1', 'page-5', 'page-2', 'page-4', 'page-3']);
  const straight = planScanBatch(source, { order: 'duplex', reverseBacks: false }, planOptions);
  assert.deepEqual(straight.selectedPageIds, ['page-1', 'page-4', 'page-2', 'page-5', 'page-3']);
  assert.throws(
    () => planScanBatch(source, { order: 'duplex', frontCount: 2 }, planOptions),
    /front\/back counts/,
  );
  assert.throws(
    () => planScanBatch(source, { order: 'duplex', frontCount: 4 }, planOptions),
    /front\/back counts/,
  );
  assert.deepEqual(ids(source.pages), ['page-1', 'page-2', 'page-3', 'page-4', 'page-5']);
});

test('reordering a selection only changes its original slots and preserves page references', () => {
  const source = document(6),
    before = JSON.stringify(source);
  const plan = planScanBatch(
    source,
    { scope: 'selection', order: 'reverse' },
    { ...planOptions, selection: ['page-2', 'page-4', 'page-6'] },
  );
  const ordered = applyBatchOrder(source, plan);
  assert.deepEqual(ids(ordered.pages), [
    'page-1',
    'page-6',
    'page-3',
    'page-4',
    'page-5',
    'page-2',
  ]);
  assert.equal(ordered.pages[1], source.pages[5]);
  assert.equal(ordered.pages[0], source.pages[0]);
  assert.equal(JSON.stringify(source), before);
  assert.equal(applyBatchOrder(source, planScanBatch(source, {}, planOptions)), source);
});

test('natural name ordering is stable and numeric', () => {
  const source = document(4);
  ['Page 10', 'Page 2', 'Page 1', 'Page 2'].forEach((name, n) => {
    source.pages[n].name = name;
  });
  const plan = planScanBatch(source, { order: 'name' }, planOptions);
  assert.deepEqual(plan.selectedPageIds, ['page-3', 'page-2', 'page-4', 'page-1']);
});

test('fixed output groups have deterministic names and share immutable original asset references', () => {
  const source = document(5);
  const plan = planScanBatch(
    source,
    { split: 'fixed', pagesPerDocument: 2, nameTemplate: '{title}-{date}-{nnn}' },
    planOptions,
  );
  const outputs = deriveBatchDocuments(source, plan);
  assert.deepEqual(
    outputs.map((item) => item.title),
    ['Receipts-2026-12-01-001', 'Receipts-2026-12-01-002', 'Receipts-2026-12-01-003'],
  );
  assert.deepEqual(
    outputs.map((item) => item.pages.length),
    [2, 2, 1],
  );
  assert.equal(outputs[0].pages[0], source.pages[0]);
  assert.equal(outputs[1].pages[0].sourceId, source.pages[2].sourceId);
  assert.notEqual(outputs[0].export, source.export);
  assert.deepEqual(outputs[0].batchOrigin.sourcePageIds, ['page-1', 'page-2']);
  assert.equal(source.pages.length, 5);
});

test('manual split numbers refer to the ordered preview and start new documents', () => {
  const plan = planScanBatch(
    document(6),
    { order: 'reverse', split: 'manual', boundaries: '3,5' },
    planOptions,
  );
  assert.deepEqual(
    plan.outputs.map((output) => output.pageIds),
    [
      ['page-6', 'page-5'],
      ['page-4', 'page-3'],
      ['page-2', 'page-1'],
    ],
  );
});

test('source and capture separation preserve contiguous runs instead of silently regrouping pages', () => {
  const source = document(5);
  ['a', 'a', 'b', 'b', 'a'].forEach((id, n) => {
    source.pages[n].pdfSourceId = id;
    source.pages[n].pdfPage = n;
  });
  assert.deepEqual(
    planScanBatch(source, { split: 'source' }, planOptions).outputs.map((group) => group.pageCount),
    [2, 2, 1],
  );
  source.pages = [
    ...tagCaptureBatch(source.pages.slice(0, 3), { id: 'one', kind: 'import' }),
    ...tagCaptureBatch(source.pages.slice(3), { id: 'two', kind: 'camera' }),
  ];
  assert.deepEqual(
    planScanBatch(source, { split: 'capture' }, planOptions).outputs.map(
      (group) => group.pageCount,
    ),
    [3, 2],
  );
});

test('original source grouping survives per-page PDF revisions after acquisition', () => {
  const source = document(3);
  source.pages = tagCaptureBatch(
    source.pages.map((page, n) => ({ ...page, pdfSourceId: 'original-pdf', pdfPage: n })),
    { id: 'import-pass' },
  );
  source.pages[0] = { ...source.pages[0], pdfSourceId: 'edited-pdf-revision' };
  const plan = planScanBatch(source, { split: 'source' }, planOptions);
  assert.equal(plan.outputs.length, 1);
  assert.equal(plan.outputs[0].pageCount, 3);
  assert.equal(deriveBatchDocuments(source, plan)[0].pages[0].pdfSourceId, 'edited-pdf-revision');
});

test('blank separator removal needs explicit review and never removes pages from the source', () => {
  const source = document(5);
  const evidence = new Map([['page-3', blankEvidence(source.pages[2])]]);
  const options = { ...planOptions, evidence };
  const kept = planScanBatch(source, { split: 'blank' }, options);
  assert.deepEqual(
    kept.outputs.map((group) => group.pageIds),
    [
      ['page-1', 'page-2', 'page-3'],
      ['page-4', 'page-5'],
    ],
  );
  const blocked = planScanBatch(source, { split: 'blank', excludeSeparators: true }, options);
  assert.equal(blocked.canApply, false);
  assert.equal(blocked.issues[0].code, 'review-separators');
  assert.throws(() => deriveBatchDocuments(source, blocked), /reviewed separator|review issues/);
  const reviewed = planScanBatch(
    source,
    { split: 'blank', excludeSeparators: true, confirmedSeparatorIds: ['page-3'] },
    options,
  );
  assert.equal(reviewed.canApply, true);
  assert.deepEqual(reviewed.excludedPageIds, ['page-3']);
  assert.equal(
    deriveBatchDocuments(source, reviewed).reduce((sum, doc) => sum + doc.pages.length, 0),
    4,
  );
  assert.equal(applyBatchOrder(source, reviewed), source);
  assert.equal(source.pages.length, 5);
});

test('blank evidence becomes invalid when the page geometry or annotations change', () => {
  const source = document(2),
    evidence = new Map([['page-1', blankEvidence(source.pages[0])]]);
  assert.deepEqual(
    planScanBatch(source, { split: 'blank' }, { ...planOptions, evidence }).separatorPageIds,
    ['page-1'],
  );
  source.pages[0].adjustments.brightness = -30;
  assert.deepEqual(
    planScanBatch(source, { split: 'blank' }, { ...planOptions, evidence }).separatorPageIds,
    [],
  );
  assert.equal(reviewScanBatch(source.pages, { evidence }).analyzedCount, 0);
});

test('explicit content decisions suppress automatic separator suggestions while manual separators add to them', () => {
  const source = document(5),
    evidence = new Map([
      ['page-2', blankEvidence(source.pages[1])],
      ['page-4', blankEvidence(source.pages[3])],
    ]);
  const options = { ...planOptions, evidence };
  const plan = planScanBatch(
    source,
    { split: 'blank', contentPageIds: ['page-2'], separatorIds: ['page-3'] },
    options,
  );
  assert.deepEqual(new Set(plan.separatorPageIds), new Set(['page-3', 'page-4']));
  assert.ok(plan.outputs[0].pageIds.includes('page-2'));
  const keepAll = planScanBatch(
    source,
    { split: 'blank', contentPageIds: ['page-2', 'page-4'] },
    options,
  );
  assert.deepEqual(keepAll.separatorPageIds, []);
  assert.throws(
    () =>
      planScanBatch(
        source,
        { split: 'blank', separatorIds: ['page-2'], contentPageIds: ['page-2'] },
        options,
      ),
    /both content and a separator/,
  );
});

test('all-separator outputs are blocked and leading/consecutive separators remain explicit', () => {
  const source = document(3);
  const evidence = new Map(source.pages.map((page) => [page.id, blankEvidence(page)]));
  const plan = planScanBatch(
    source,
    { split: 'blank', excludeSeparators: true, confirmedSeparatorIds: ids(source.pages) },
    { ...planOptions, evidence },
  );
  assert.equal(plan.outputs.length, 0);
  assert.equal(plan.canApply, false);
  assert.ok(plan.issues.some((issue) => issue.code === 'empty-output'));
  assert.throws(() => deriveBatchDocuments(source, plan));
});

test('previews reject stale source order, geometry, annotations, title and PDF revisions', () => {
  for (const mutate of [
    (source) => source.pages.reverse(),
    (source) => {
      source.pages[0].crop = [
        [0, 0],
        [1, 0],
        [1, 0.8],
        [0, 0.8],
      ];
    },
    (source) => {
      source.pages[0].rotation = 90;
    },
    (source) => {
      source.pages[0].annotations.push({ id: 'new', text: 'Not blank' });
    },
    (source) => {
      source.pages[0].sourceId = 'replacement';
    },
    (source) => {
      source.title = 'Renamed';
    },
  ]) {
    const source = document(),
      plan = planScanBatch(source, {}, planOptions);
    mutate(source);
    assert.throws(() => validateBatchPlan(plan, source), /changed after preview/);
  }
});

test('tampered partitions cannot drop, duplicate, invent or silently exclude pages', () => {
  for (const mutate of [
    (plan) => {
      plan.outputs[0].pageIds.pop();
      plan.outputs[0].pageCount--;
    },
    (plan) => {
      plan.outputs[0].pageIds[0] = 'invented';
    },
    (plan) => {
      plan.outputs[0].pageIds[1] = plan.outputs[0].pageIds[0];
    },
    (plan) => {
      plan.excludedPageIds = [plan.outputs[0].pageIds.pop()];
      plan.outputs[0].pageCount--;
    },
    (plan) => {
      plan.outputs[0].pageCount++;
    },
  ]) {
    const source = document(),
      plan = planScanBatch(source, {}, planOptions);
    mutate(plan);
    assert.throws(() => validateBatchPlan(plan, source));
  }
});

test('name patterns are bounded, portable and cannot silently collide', () => {
  for (const pattern of ['', '../output', 'C:\\scan', '{unknown}', '...', '{n', 'x\n'])
    assert.throws(() => validateBatchNameTemplate(pattern));
  assert.equal(validateBatchNameTemplate('{source}-{nnn}'), '{source}-{nnn}');
  assert.throws(
    () =>
      planScanBatch(
        document(3),
        { split: 'fixed', pagesPerDocument: 1, nameTemplate: 'Same' },
        planOptions,
      ),
    /duplicate names/,
  );
  assert.throws(() => normalizeBatchRecipe({ order: 'unknown' }));
  assert.throws(() =>
    planScanBatch(document(), { split: 'fixed', pagesPerDocument: 0 }, planOptions),
  );
});

test('scan statistics sample bounded pixels and classify only review candidates', () => {
  const blank = analyzeScanPixels(whiteImage(400, 600));
  assert.equal(blank.samples, 65536);
  assert.equal(blank.blankCandidate, true);
  assert.equal(blank.inkCoverage, 0);
  assert.equal(blank.brightness, 255);
  const ink = analyzeScanPixels(inkImage());
  assert.equal(ink.blankCandidate, false);
  assert.ok(ink.inkCoverage > 0);
  const transparent = whiteImage();
  transparent.pixels.fill(0);
  assert.equal(analyzeScanPixels(transparent).blankCandidate, true);
  assert.throws(
    () => analyzeScanPixels({ width: 10, height: 10, pixels: new Uint8Array(12) }),
    /incomplete/,
  );
});

test('possible duplicates are review findings, never output exclusions', () => {
  const source = document(3),
    measured = analyzeScanPixels(inkImage());
  const evidence = new Map(
    source.pages.map((page) => [page.id, { ...measured, binding: batchPageBinding(page) }]),
  );
  const review = reviewScanBatch(source.pages, { evidence });
  assert.equal(review.analyzedCount, 3);
  assert.equal(review.flaggedCount, 2);
  assert.equal(review.findings[0].issues[0].relatedPageId, 'page-1');
  assert.deepEqual(planScanBatch(source, {}, { ...planOptions, evidence }).excludedPageIds, []);
});

test('large plans partition 10,000 pages without loading or copying originals', () => {
  const source = document(10000);
  const plan = planScanBatch(source, { split: 'fixed', pagesPerDocument: 10 }, planOptions);
  assert.equal(plan.outputs.length, 1000);
  assert.equal(plan.outputPageCount, 10000);
  assert.equal(new Set(plan.outputs.flatMap((output) => output.pageIds)).size, 10000);
  validateBatchPlan(plan, source);
  assert.throws(
    () => planScanBatch(source, { split: 'fixed', pagesPerDocument: 1 }, planOptions),
    /at most 1000/,
  );
});

function host(source = document(4)) {
  return {
    document: source,
    selection: new Set(['page-1']),
    scanReports: new Map(),
    publications: 0,
    publish() {
      this.publications++;
    },
    changes: [],
    change(label, action, options) {
      assert.equal(options.structural, true);
      const before = this.document,
        after = { ...before, export: { ...before.export } };
      action(after);
      this.changes.push({ label, before });
      this.document = after;
      return true;
    },
    async processed() {
      return whiteImage();
    },
  };
}

test('workspace applies one undoable order revision and retains a valid output preview', () => {
  const studio = host(),
    batch = new ScanBatchWorkspace(studio);
  batch.preview({ order: 'reverse', split: 'fixed', pagesPerDocument: 2 });
  assert.equal(batch.applyOrder().changed, true);
  assert.deepEqual(ids(studio.document.pages), ['page-4', 'page-3', 'page-2', 'page-1']);
  assert.equal(studio.changes.length, 1);
  assert.equal(batch.snapshot().plan.canApply, true);
  assert.equal(batch.applyOrder().changed, false);
  studio.document = studio.changes[0].before;
  assert.equal(batch.snapshot().plan.stale, true);
  assert.throws(() => batch.applyOrder(), /Preview the current batch/);
});

test('quality review refreshes when an existing scan report is replaced', () => {
  const studio = host(),
    page = studio.document.pages[0],
    batch = new ScanBatchWorkspace(studio);
  studio.scanReportsRevision = 1;
  studio.scanReportBindings = new Map([[page.id, batchPageBinding(page)]]);
  studio.scanReports.set(page.id, { confidence: 0.1, warnings: ['Review the crop.'] });
  const before = batch.review();
  assert.equal(before.flaggedCount, 1);
  assert.equal(batch.review(), before);

  studio.scanReports.set(page.id, { confidence: 0.99, warnings: [] });
  studio.scanReportsRevision++;
  const after = batch.review();
  assert.notEqual(after, before);
  assert.equal(after.flaggedCount, 0);
  assert.equal(batch.review(), after);
});

test('source-bound scan reports are ignored after a changed crop or replacement image', () => {
  for (const change of [
    {
      crop: [
        [0.1, 0.1],
        [0.9, 0.1],
        [0.9, 0.9],
        [0.1, 0.9],
      ],
    },
    { sourceId: 'replacement-image' },
  ]) {
    const studio = host(),
      page = studio.document.pages[0],
      batch = new ScanBatchWorkspace(studio);
    studio.scanReports.set(page.id, { confidence: 0.1, warnings: [] });
    studio.scanReportBindings = new Map([[page.id, batchPageBinding(page)]]);
    assert.equal(batch.review().flaggedCount, 1);
    studio.document = {
      ...studio.document,
      pages: studio.document.pages.map((item) => (item === page ? { ...item, ...change } : item)),
    };
    assert.equal(batch.review().flaggedCount, 0);
    assert.equal(
      reviewScanBatch(studio.document.pages, { reports: studio.scanReports }).flaggedCount,
      1,
    );
    studio.scanReportBindings = new Map();
    assert.equal(batch.review().flaggedCount, 0);
  }
});

test('report source validation serializes only recorded pages in a 10,000-page document', () => {
  const studio = host(document(10000)),
    page = studio.document.pages[4321],
    batch = new ScanBatchWorkspace(studio);
  studio.scanReports.set(page.id, { confidence: 0.1, warnings: [] });
  studio.scanReportBindings = new Map([[page.id, batchPageBinding(page)]]);
  let recipeReads = 0;
  for (const item of studio.document.pages) {
    const annotations = item.annotations;
    Object.defineProperty(item, 'annotations', {
      get() {
        recipeReads++;
        return annotations;
      },
    });
  }
  const review = batch.review();
  assert.equal(review.flaggedCount, 1);
  assert.equal(recipeReads, 1);
  assert.equal(batch.review(), review);
  assert.equal(recipeReads, 1);
});

test('confirming 9,000 separators uses bounded membership work and retains 1,000 content pages', () => {
  const studio = host(document(10000)),
    batch = new ScanBatchWorkspace(studio),
    separators = studio.document.pages
      .filter((_page, index) => index % 10 !== 0)
      .map((page) => page.id);
  const plan = batch.preview({ split: 'blank', separatorIds: separators, excludeSeparators: true });
  assert.equal(plan.canApply, false);
  let inspected = 0;
  plan.separatorPageIds = new Proxy(plan.separatorPageIds, {
    get(target, key, receiver) {
      if (/^(0|[1-9]\d*)$/.test(String(key))) {
        inspected++;
        assert.ok(inspected <= separators.length * 2, 'separator validation must remain linear');
      }
      return Reflect.get(target, key, receiver);
    },
  });
  const confirmed = batch.confirmSeparators(separators);
  assert.equal(confirmed.canApply, true);
  assert.equal(confirmed.outputs.length, 1000);
  assert.equal(confirmed.outputPageCount, 1000);
  assert.equal(confirmed.excludedPageIds.length, 9000);
  assert.equal(studio.document.pages.length, 10000);
  assert.throws(() => batch.confirmSeparators(['not-a-separator']), /Confirm only separator/);
});

test('cancelled analysis retains finished measurements and never changes the document', async () => {
  const studio = host(),
    source = studio.document,
    batch = new ScanBatchWorkspace(studio);
  const abort = new AbortController();
  await assert.rejects(
    batch.analyze({
      signal: abort.signal,
      onProgress({ completed }) {
        if (completed === 2) abort.abort();
      },
    }),
    { name: 'AbortError' },
  );
  assert.equal(studio.document, source);
  assert.equal(batch.evidence.size, 2);
  assert.equal(batch.busy, false);
  assert.equal(batch.snapshot().review.analyzedCount, 2);
  await batch.analyze();
  assert.equal(batch.snapshot().review.analyzedCount, 4);
});

test('asynchronous analysis cannot attach evidence to a replacement revision', async () => {
  const studio = host(),
    batch = new ScanBatchWorkspace(studio);
  studio.processed = async () => {
    studio.document = { ...studio.document };
    return whiteImage();
  };
  await assert.rejects(batch.analyze(), /document changed/);
  assert.equal(batch.evidence.size, 0);
  assert.equal(studio.changes.length, 0);
});

test('annotated pages are never proposed as blank separators even when the underlying image is white', async () => {
  const studio = host(),
    batch = new ScanBatchWorkspace(studio);
  studio.document.pages[0].annotations = [{ id: 'note', kind: 'text', text: 'Keep me' }];
  await batch.analyze();
  const plan = batch.preview({ split: 'blank' });
  assert.equal(plan.separatorPageIds.includes('page-1'), false);
  assert.equal(plan.separatorPageIds.length, 3);
});

test('invalid configuration cannot poison the persistent batch draft', () => {
  const studio = host(),
    batch = new ScanBatchWorkspace(studio);
  assert.throws(() => batch.configure({ separatorIds: 'wrong' }));
  assert.deepEqual(batch.snapshot().recipe.separatorIds, []);
  assert.throws(() => batch.configure({ command: 'arbitrary-code' }));
});

test('checkpoint restores review evidence, exact plan identities and pending separator review', async () => {
  const studio = host(),
    batch = new ScanBatchWorkspace(studio);
  await batch.analyze();
  batch.preview(
    {
      split: 'blank',
      separatorIds: ['page-2'],
      contentPageIds: ['page-1', 'page-3', 'page-4'],
      excludeSeparators: true,
    },
    { id: 'durable-plan' },
  );
  const checkpoint = await batch.checkpoint();
  assert.equal(checkpoint.plan.id, 'durable-plan');
  assert.equal(checkpoint.sourceDigest.length, 64);
  assert.equal(checkpoint.plan.sourceBinding, undefined);
  assert.equal(checkpoint.evidence[0][1].binding, undefined);
  assert.equal(await batch.checkpoint(), checkpoint);
  const recovered = new ScanBatchWorkspace(host(structuredClone(studio.document)));
  assert.deepEqual(await recovered.restore(checkpoint), {
    restored: true,
    needsAnalysis: false,
    hasPlan: true,
  });
  assert.equal(recovered.snapshot().review.analyzedCount, 4);
  assert.equal(recovered.snapshot().plan.canApply, false);
  assert.deepEqual(
    recovered.plan.outputs.map((output) => output.id),
    checkpoint.plan.outputs.map((output) => output.id),
  );
  recovered.confirmSeparators(['page-2']);
  assert.equal(recovered.snapshot().plan.canApply, true);
});

test('checkpoint restore rejects a changed source revision and requires a fresh preview', async () => {
  const studio = host(),
    batch = new ScanBatchWorkspace(studio);
  await batch.analyze();
  batch.preview({ order: 'reverse' });
  const checkpoint = await batch.checkpoint();
  const source = structuredClone(studio.document);
  source.pages[0].rotation = 90;
  const recovered = new ScanBatchWorkspace(host(source));
  assert.deepEqual(await recovered.restore(checkpoint), {
    restored: false,
    reason: 'source-changed',
  });
  assert.equal(recovered.plan, null);
  assert.equal(recovered.evidence.size, 0);
  assert.throws(() => recovered.applyOrder(), /Preview/);
});

test('malformed checkpoints cannot partially replace an existing valid workspace', async () => {
  const studio = host(),
    batch = new ScanBatchWorkspace(studio);
  await batch.analyze();
  const plan = batch.preview({ order: 'reverse' });
  const checkpoint = structuredClone(await batch.checkpoint());
  checkpoint.evidence[1][1].inkCoverage = -1;
  await assert.rejects(batch.restore(checkpoint), /Invalid restored/);
  assert.equal(batch.plan, plan);
  assert.equal(batch.evidence.size, 4);
});

test('cooperative pause/cancel guard runs before each page and can stop before decoding', async () => {
  const studio = host(),
    batch = new ScanBatchWorkspace(studio),
    abort = new AbortController();
  let decoded = 0;
  studio.processed = async () => {
    decoded++;
    return whiteImage();
  };
  await assert.rejects(
    batch.analyze({
      signal: abort.signal,
      beforePage({ index }) {
        if (index === 1) abort.abort();
      },
    }),
    { name: 'AbortError' },
  );
  assert.equal(decoded, 1);
  assert.equal(batch.evidence.size, 1);
});
