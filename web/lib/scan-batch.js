import { MAX_PAGES } from './model.js';

/** Planning is metadata-only. Originals and the open document are never mutated. */
export const DEFAULT_BATCH_RECIPE = Object.freeze({
  scope: 'all',
  range: '',
  order: 'original',
  frontCount: null,
  reverseBacks: true,
  split: 'all',
  pagesPerDocument: 1,
  boundaries: '',
  nameTemplate: '{title}-{nnn}',
  excludeSeparators: false,
  separatorIds: [],
  contentPageIds: [],
  confirmedSeparatorIds: [],
});

const MAX_OUTPUTS = 1000;
const ORDERS = new Set(['original', 'reverse', 'name', 'duplex']);
const SPLITS = new Set(['all', 'fixed', 'manual', 'source', 'capture', 'blank']);
const controlCharacters = /[\u0000-\u001f\u007f]/;
const naturalOrder = new Intl.Collator('en', { numeric: true, sensitivity: 'base' });

function identity(value, label) {
  if (typeof value !== 'string' || !value || value.length > 200 || controlCharacters.test(value))
    throw new Error(`Invalid ${label} identity.`);
  return value;
}

function indexedPages(document) {
  if (!document || !Array.isArray(document.pages) || document.pages.length > MAX_PAGES)
    throw new Error('Open a valid document before organizing a batch.');
  identity(document.id, 'document');
  const index = new Map();
  for (const page of document.pages) {
    identity(page.id, 'page');
    if (index.has(page.id)) throw new Error('The document contains duplicate page identities.');
    index.set(page.id, page);
  }
  return index;
}

/** Exact, serializable binding to the inputs that affect order, names and page geometry. */
export function batchSourceBinding(document) {
  indexedPages(document);
  return JSON.stringify([
    document.id,
    document.modified ?? null,
    document.title,
    document.pages.map((page) => [
      page.id,
      page.sourceId,
      page.pdfSourceId ?? null,
      page.pdfPage ?? null,
      page.name,
      page.rotation,
      page.crop,
      page.cropAspect,
      page.adjustments,
      page.annotations,
      page.captureBatchId ?? null,
      page.acquisitionSourceId ?? null,
      page.sourceName ?? null,
    ]),
  ]);
}

/** Analysis belongs to the displayed page recipe, not just its original image. */
export function batchPageBinding(page) {
  return JSON.stringify([
    page.id,
    page.sourceId,
    page.pdfSourceId ?? null,
    page.pdfPage ?? null,
    page.rotation,
    page.crop,
    page.cropAspect,
    page.adjustments,
    page.annotations,
  ]);
}

/** Page numbers are one-based; output is stable document order, without duplicates. */
export function parsePageRange(text, pages) {
  if (!Array.isArray(pages) || pages.length > MAX_PAGES) throw new Error('Invalid page range.');
  const source = String(text ?? '')
    .trim()
    .toLowerCase();
  if (source.length > 10000) throw new Error('The page range is too long.');
  if (!source || source === 'all') return pages.map((page) => page.id);
  const numbers = new Set();
  const endpoint = (value) => {
    const number = value === 'last' ? pages.length : Number(value);
    if (!Number.isSafeInteger(number) || number < 1 || number > pages.length)
      throw new Error(`Page ${value} is outside this ${pages.length}-page document.`);
    return number;
  };
  for (const term of source.split(',')) {
    const token = term.trim();
    if (token === 'odd' || token === 'even') {
      for (let n = token === 'odd' ? 1 : 2; n <= pages.length; n += 2) numbers.add(n);
      continue;
    }
    const match = /^(\d+|last)(?:\s*-\s*(\d+|last))?$/.exec(token);
    if (!match)
      throw new Error('Use page numbers, ranges, odd, even or last, such as 1-3, 5, last.');
    const start = endpoint(match[1]),
      end = endpoint(match[2] ?? match[1]);
    if (start > end)
      throw new Error('Write ranges in ascending order; use Reverse to reverse a batch.');
    for (let n = start; n <= end; n++) numbers.add(n);
  }
  return pages.filter((_page, index) => numbers.has(index + 1)).map((page) => page.id);
}

export function normalizeBatchRecipe(value = {}) {
  const recipe = { ...DEFAULT_BATCH_RECIPE, ...value };
  if (!['all', 'selection', 'range'].includes(recipe.scope))
    throw new Error('Unknown batch scope.');
  if (!ORDERS.has(recipe.order)) throw new Error('Unknown page ordering method.');
  if (!SPLITS.has(recipe.split)) throw new Error('Unknown document separation method.');
  if (typeof recipe.reverseBacks !== 'boolean' || typeof recipe.excludeSeparators !== 'boolean')
    throw new Error('Invalid batch option.');
  for (const key of ['separatorIds', 'contentPageIds', 'confirmedSeparatorIds']) {
    if (!Array.isArray(recipe[key]) || recipe[key].length > MAX_PAGES)
      throw new Error('Invalid separator page selection.');
    recipe[key] = [...new Set(recipe[key].map((id) => identity(id, 'separator')))];
  }
  const contentPages = new Set(recipe.contentPageIds);
  if (recipe.separatorIds.some((id) => contentPages.has(id)))
    throw new Error('A page cannot be marked as both content and a separator.');
  validateBatchNameTemplate(recipe.nameTemplate);
  return recipe;
}

export function validateBatchNameTemplate(template) {
  if (
    typeof template !== 'string' ||
    !template.trim() ||
    template.length > 180 ||
    controlCharacters.test(template) ||
    /[/\\<>:"|?*]/.test(template)
  )
    throw new Error('Use a name pattern of 1–180 characters without file-path characters.');
  const remainder = template.replace(/\{(title|n|nnn|date|source)\}/g, '');
  if (/[{}]/.test(remainder))
    throw new Error('Supported name tokens are {title}, {n}, {nnn}, {date} and {source}.');
  if (/^\.+$/.test(template.trim())) throw new Error('Enter a document name, not a path.');
  return template.trim();
}

function cleanName(value) {
  const name = String(value || 'Document')
    .replace(/[\u0000-\u001f\u007f/\\<>:"|?*]/g, ' ')
    .replace(/\s+/g, ' ')
    .trim()
    .replace(/[. ]+$/g, '');
  return name || 'Document';
}

export function batchOutputName(template, { title, number, date, source }) {
  validateBatchNameTemplate(template);
  if (!Number.isSafeInteger(number) || number < 1 || number > MAX_OUTPUTS)
    throw new Error('Invalid output document number.');
  if (typeof date !== 'string' || !/^\d{4}-\d{2}-\d{2}$/.test(date))
    throw new Error('Invalid batch date.');
  const values = {
    title: cleanName(title),
    n: String(number),
    nnn: String(number).padStart(3, '0'),
    date,
    source: cleanName(source).replace(/\.(pdf|png|jpe?g|tiff?|webp)$/i, ''),
  };
  const name = cleanName(
    template.replace(/\{(title|n|nnn|date|source)\}/g, (_match, key) => values[key]),
  );
  if (name.length > 250)
    throw new Error('The resulting document name exceeds 250 characters. Shorten the pattern.');
  return name;
}

/** Tag acquisition metadata without touching originals or changing stable page identities. */
export function tagCaptureBatch(
  pages,
  { id = crypto.randomUUID(), kind = 'import', sourceName = '' } = {},
) {
  identity(id, 'capture batch');
  if (!['import', 'camera', 'scanner'].includes(kind)) throw new Error('Unknown acquisition kind.');
  return pages.map((page, index) => ({
    ...page,
    captureBatchId: id,
    captureKind: kind,
    captureIndex: index,
    acquisitionSourceId: page.acquisitionSourceId || page.pdfSourceId || page.sourceId,
    sourceName: String(sourceName || page.sourceName || page.name || '').slice(0, 250),
  }));
}

function orderedPages(pages, recipe) {
  if (recipe.order === 'reverse') return [...pages].reverse();
  if (recipe.order === 'name')
    return pages
      .map((page, index) => ({ page, index }))
      .sort(
        (a, b) => naturalOrder.compare(a.page.name || '', b.page.name || '') || a.index - b.index,
      )
      .map(({ page }) => page);
  if (recipe.order !== 'duplex') return [...pages];
  const frontCount =
    recipe.frontCount == null || recipe.frontCount === ''
      ? Math.ceil(pages.length / 2)
      : Number(recipe.frontCount);
  const backCount = pages.length - frontCount;
  if (
    !Number.isSafeInteger(frontCount) ||
    frontCount < 1 ||
    backCount < 0 ||
    backCount > frontCount ||
    frontCount - backCount > 1
  )
    throw new Error(
      'Manual duplex needs equal front/back counts, or one final front without a back.',
    );
  const fronts = pages.slice(0, frontCount),
    backs = pages.slice(frontCount);
  if (recipe.reverseBacks) backs.reverse();
  const result = [];
  for (let i = 0; i < frontCount; i++) {
    result.push(fronts[i]);
    if (backs[i]) result.push(backs[i]);
  }
  return result;
}

function evidenceFor(evidence, page) {
  const item = evidence instanceof Map ? evidence.get(page.id) : evidence?.[page.id];
  // Most large imported documents have no scan evidence yet. Do not serialize
  // every processing recipe and annotation merely to discover an absent entry.
  return item && item.binding === batchPageBinding(page) ? item : null;
}

/** A reviewed plan partitions selected pages. Unselected/source pages are never removed. */
export function planScanBatch(
  document,
  settings = {},
  {
    selection = [],
    evidence = new Map(),
    date = new Date().toISOString().slice(0, 10),
    id = crypto.randomUUID(),
  } = {},
) {
  const index = indexedPages(document),
    recipe = normalizeBatchRecipe(settings);
  identity(id, 'batch plan');
  if (id.length > 180) throw new Error('The batch plan identity is too long.');
  const selectedIds =
    recipe.scope === 'range'
      ? parsePageRange(recipe.range, document.pages)
      : recipe.scope === 'selection'
        ? [...selection]
        : document.pages.map((page) => page.id);
  const selected = new Set(selectedIds);
  if (selected.size !== selectedIds.length || selectedIds.some((key) => !index.has(key)))
    throw new Error('The batch selection contains missing or repeated pages.');
  const pages = orderedPages(
    document.pages.filter((page) => selected.has(page.id)),
    recipe,
  );
  if (!pages.length) throw new Error('Add pages or select the pages to organize.');
  const issues = [],
    separators = new Set(),
    confirmed = new Set(recipe.confirmedSeparatorIds);
  let boundaries = new Set();
  if (recipe.split === 'manual') {
    // Boundary numbers refer to the displayed, ordered batch preview; each starts a new document.
    boundaries = new Set(parsePageRange(recipe.boundaries || '1', pages));
    boundaries.add(pages[0].id);
  }
  if (recipe.split === 'blank') {
    const keep = new Set(recipe.contentPageIds);
    const candidates = [
      ...new Set([
        ...pages
          .filter((page) => evidenceFor(evidence, page)?.blankCandidate && !keep.has(page.id))
          .map((page) => page.id),
        ...recipe.separatorIds,
      ]),
    ];
    for (const key of candidates) {
      if (!selected.has(key)) throw new Error('A separator is outside the chosen batch.');
      separators.add(key);
    }
    if (!separators.size)
      issues.push({
        kind: 'information',
        code: 'no-separators',
        message: 'No blank separator candidates were found. Analyze pages or choose a separator.',
      });
    if (recipe.excludeSeparators && [...separators].some((key) => !confirmed.has(key)))
      issues.push({
        kind: 'blocking',
        code: 'review-separators',
        message: 'Review and confirm every separator before excluding it from new documents.',
      });
  }
  if (
    recipe.split === 'fixed' &&
    (!Number.isSafeInteger(Number(recipe.pagesPerDocument)) ||
      Number(recipe.pagesPerDocument) < 1 ||
      Number(recipe.pagesPerDocument) > MAX_PAGES)
  )
    throw new Error('Pages per document must be a whole number between 1 and 10,000.');
  const groups = [],
    excluded = [];
  let current = [],
    previousKey = null;
  const flush = () => {
    if (current.length) {
      groups.push(current);
      current = [];
    }
  };
  for (const page of pages) {
    const sourceKey =
      recipe.split === 'capture'
        ? page.captureBatchId || page.acquisitionSourceId || page.pdfSourceId || page.sourceId
        : page.acquisitionSourceId || page.pdfSourceId || page.sourceId;
    if (
      (recipe.split === 'manual' && boundaries.has(page.id)) ||
      (recipe.split === 'fixed' && current.length >= Number(recipe.pagesPerDocument)) ||
      (['source', 'capture'].includes(recipe.split) &&
        previousKey !== null &&
        previousKey !== sourceKey)
    )
      flush();
    if (recipe.split === 'blank' && separators.has(page.id)) {
      // Keeping a separator appends it to the preceding document; leading separators stay in their own group.
      if (recipe.excludeSeparators) excluded.push(page.id);
      else current.push(page);
      flush();
    } else current.push(page);
    previousKey = sourceKey;
  }
  flush();
  if (!groups.length)
    issues.push({
      kind: 'blocking',
      code: 'empty-output',
      message: 'Every chosen page is a separator. Keep a page or change the separation settings.',
    });
  if (groups.length > MAX_OUTPUTS)
    throw new Error(`Create at most ${MAX_OUTPUTS} documents per batch. Choose a smaller range.`);
  const names = new Set();
  const outputs = groups.map((group, index) => {
    const title = batchOutputName(recipe.nameTemplate, {
      title: document.title,
      number: index + 1,
      date,
      source: group[0].sourceName || group[0].name,
    });
    const collision = title.normalize('NFKC').toLocaleLowerCase();
    if (names.has(collision))
      throw new Error('The naming pattern produces duplicate names. Add {n} or {nnn}.');
    names.add(collision);
    return {
      id: `${id}:${index + 1}`,
      title,
      pageIds: group.map((page) => page.id),
      pageCount: group.length,
    };
  });
  return {
    version: 1,
    id,
    documentId: document.id,
    sourceBinding: batchSourceBinding(document),
    recipe,
    sourcePageIds: document.pages.map((page) => page.id),
    selectedPageIds: pages.map((page) => page.id),
    outputs,
    excludedPageIds: excluded,
    separatorPageIds: [...separators],
    issues,
    canApply: !issues.some((issue) => issue.kind === 'blocking'),
    pageCount: pages.length,
    outputPageCount: outputs.reduce((count, item) => count + item.pageCount, 0),
  };
}

/** Validate both the current source binding and the complete output partition. */
export function validateBatchPlan(plan, document, { allowPending = false } = {}) {
  const index = indexedPages(document);
  if (
    !plan ||
    plan.version !== 1 ||
    plan.documentId !== document.id ||
    plan.sourceBinding !== batchSourceBinding(document)
  )
    throw new Error(
      'The document changed after preview. Preview the batch again before applying it.',
    );
  identity(plan.id, 'batch plan');
  if (
    !Array.isArray(plan.sourcePageIds) ||
    plan.sourcePageIds.length !== document.pages.length ||
    plan.sourcePageIds.some((id, n) => id !== document.pages[n].id)
  )
    throw new Error('Invalid batch source inventory.');
  if (
    !Array.isArray(plan.selectedPageIds) ||
    !plan.selectedPageIds.length ||
    !Array.isArray(plan.excludedPageIds) ||
    !Array.isArray(plan.outputs) ||
    (!allowPending && !plan.outputs.length) ||
    plan.outputs.length > MAX_OUTPUTS
  )
    throw new Error('Invalid batch output plan.');
  const selected = new Set(plan.selectedPageIds);
  if (selected.size !== plan.selectedPageIds.length || [...selected].some((id) => !index.has(id)))
    throw new Error('Invalid batch page selection.');
  const outputIds = new Set(),
    outputNames = new Set(),
    seen = new Set();
  for (const output of plan.outputs) {
    identity(output.id, 'output');
    if (
      outputIds.has(output.id) ||
      typeof output.title !== 'string' ||
      !output.title.trim() ||
      output.title.length > 250 ||
      controlCharacters.test(output.title) ||
      !Array.isArray(output.pageIds) ||
      !output.pageIds.length ||
      output.pageCount !== output.pageIds.length
    )
      throw new Error('Invalid output document.');
    const name = output.title.normalize('NFKC').toLocaleLowerCase();
    if (outputNames.has(name)) throw new Error('Output document names must be distinct.');
    outputNames.add(name);
    outputIds.add(output.id);
    for (const key of output.pageIds) {
      if (!selected.has(key) || seen.has(key))
        throw new Error('The output plan repeats or invents a page.');
      seen.add(key);
    }
  }
  const separators = new Set(plan.separatorPageIds || []);
  const confirmed = new Set(plan.recipe?.confirmedSeparatorIds || []);
  for (const key of plan.excludedPageIds) {
    if (
      !selected.has(key) ||
      seen.has(key) ||
      !separators.has(key) ||
      (!allowPending && !confirmed.has(key)) ||
      plan.recipe?.split !== 'blank' ||
      plan.recipe?.excludeSeparators !== true
    )
      throw new Error('Only explicitly reviewed separator pages may be excluded.');
    seen.add(key);
  }
  if (seen.size !== selected.size) throw new Error('The output plan loses selected pages.');
  if (!allowPending && (!plan.canApply || plan.issues?.some((issue) => issue.kind === 'blocking')))
    throw new Error('Resolve the batch review issues before applying it.');
  return plan;
}

/** Reorder selected slots in one immutable revision; no separator is deleted here. */
export function applyBatchOrder(document, plan) {
  validateBatchPlan(plan, document);
  const index = new Map(document.pages.map((page) => [page.id, page]));
  const selected = new Set(plan.selectedPageIds);
  let next = 0,
    changed = false;
  const pages = document.pages.map((page) => {
    if (!selected.has(page.id)) return page;
    const replacement = index.get(plan.selectedPageIds[next++]);
    if (replacement !== page) changed = true;
    return replacement;
  });
  return changed ? { ...document, pages } : document;
}

/** New project snapshots share immutable asset references. Source/current stays intact. */
export function deriveBatchDocuments(document, plan) {
  validateBatchPlan(plan, document);
  const index = new Map(document.pages.map((page) => [page.id, page]));
  return plan.outputs.map((output) => ({
    ...document,
    id: output.id,
    title: output.title,
    pages: output.pageIds.map((id) => index.get(id)),
    export: { ...document.export },
    modified: Date.now(),
    batchOrigin: {
      planId: plan.id,
      sourceDocumentId: document.id,
      sourcePageIds: [...output.pageIds],
    },
  }));
}

/** Bounded image statistics are review evidence, never automatic deletion decisions. */
export function analyzeScanPixels(image, { whiteThreshold = 242, coverageThreshold = 0.003 } = {}) {
  const { width, height } = image || {};
  if (
    !Number.isSafeInteger(width) ||
    !Number.isSafeInteger(height) ||
    width < 1 ||
    height < 1 ||
    !Number.isFinite(whiteThreshold) ||
    whiteThreshold < 128 ||
    whiteThreshold > 255 ||
    !Number.isFinite(coverageThreshold) ||
    coverageThreshold < 0 ||
    coverageThreshold > 0.05
  )
    throw new Error('Invalid scan quality input.');
  const raw = image.pixels;
  const bytes = ArrayBuffer.isView(raw)
    ? new Uint8Array(raw.buffer, raw.byteOffset, raw.byteLength)
    : raw instanceof ArrayBuffer
      ? new Uint8Array(raw)
      : null;
  if (!bytes || bytes.length < width * height * 4) throw new Error('Scan pixels are incomplete.');
  const luminance = (x, y) => {
    const at = (y * width + x) * 4,
      alpha = bytes[at + 3] / 255;
    return (
      ((2126 * bytes[at] + 7152 * bytes[at + 1] + 722 * bytes[at + 2]) / 10000) * alpha +
      255 * (1 - alpha)
    );
  };
  const columns = Math.min(256, width),
    rows = Math.min(256, height);
  let ink = 0,
    sum = 0,
    sumSquared = 0,
    edges = 0,
    edgeCount = 0;
  const previous = new Float64Array(columns);
  for (let y = 0; y < rows; y++) {
    let left = 0;
    for (let x = 0; x < columns; x++) {
      const value = luminance(
        Math.min(width - 1, Math.floor(((x + 0.5) * width) / columns)),
        Math.min(height - 1, Math.floor(((y + 0.5) * height) / rows)),
      );
      if (value < whiteThreshold) ink++;
      sum += value;
      sumSquared += value * value;
      if (x) {
        edges += Math.abs(value - left);
        edgeCount++;
      }
      if (y) {
        edges += Math.abs(value - previous[x]);
        edgeCount++;
      }
      left = value;
      previous[x] = value;
    }
  }
  const samples = columns * rows,
    brightness = sum / samples;
  // dHash is a compact possible-duplicate signal; equal hashes are not proof of equal pages.
  let signature = '';
  for (let y = 0; y < 8; y++) {
    let row = 0;
    const py = Math.min(height - 1, Math.floor(((y + 0.5) * height) / 8));
    for (let x = 0; x < 8; x++) {
      const a = luminance(Math.min(width - 1, Math.floor((x * width) / 9)), py);
      const b = luminance(Math.min(width - 1, Math.floor(((x + 1) * width) / 9)), py);
      row = (row << 1) | (a > b ? 1 : 0);
    }
    signature += row.toString(16).padStart(2, '0');
  }
  const inkCoverage = ink / samples;
  return {
    samples,
    inkCoverage,
    brightness,
    deviation: Math.sqrt(Math.max(0, sumSquared / samples - brightness * brightness)),
    edgeEnergy: edges / Math.max(1, edgeCount),
    signature,
    blankCandidate: inkCoverage <= coverageThreshold && brightness >= whiteThreshold,
    whiteThreshold,
    coverageThreshold,
  };
}

export function reviewScanBatch(
  pages,
  { evidence = new Map(), reports = new Map(), reportBindings } = {},
) {
  const duplicateGroups = new Map(),
    findings = [],
    analyzed = new Set();
  for (const page of pages) {
    const measured = evidenceFor(evidence, page);
    let report = reports instanceof Map ? reports.get(page.id) : reports?.[page.id];
    if (report && reportBindings) {
      const binding =
        reportBindings instanceof Map ? reportBindings.get(page.id) : reportBindings[page.id];
      // Older hosts can supply unbound reports. Once a host supplies bindings,
      // missing and stale records are ignored, including after a crop or retake.
      // Pages with no report incur no source serialization.
      if (typeof binding !== 'string' || binding !== (measured?.binding ?? batchPageBinding(page)))
        report = null;
    }
    const issues = [];
    if (measured) {
      analyzed.add(page.id);
      if (measured.blankCandidate)
        issues.push({
          code: 'blank',
          message: 'Possible blank page. Inspect it before using it as a separator.',
        });
      if (measured.brightness < 110)
        issues.push({
          code: 'dark',
          message: 'This page is unusually dark. Check exposure and legibility.',
        });
      if (!measured.blankCandidate && measured.signature && measured.inkCoverage > 0.003) {
        const key = `${Math.round((page.width / page.height) * 100)}:${measured.signature}:${Math.round(measured.brightness / 10)}`;
        const first = duplicateGroups.get(key);
        if (first)
          issues.push({
            code: 'duplicate',
            relatedPageId: first,
            message: 'Visually similar to another page. Compare both before removing either.',
          });
        else duplicateGroups.set(key, page.id);
      }
    }
    if (report) {
      if (Number.isFinite(report.confidence) && report.confidence < 0.65)
        issues.push({ code: 'crop', message: 'The detected page boundary needs review.' });
      for (const warning of (report.warnings || []).slice(0, 8))
        issues.push({ code: 'scan', message: String(warning).slice(0, 500) });
    }
    if (issues.length) findings.push({ pageId: page.id, name: page.name, issues });
  }
  return {
    pageCount: pages.length,
    analyzedCount: analyzed.size,
    pendingCount: pages.length - analyzed.size,
    flaggedCount: findings.length,
    findings,
  };
}
