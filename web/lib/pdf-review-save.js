import { PDFDict, PDFName, PDFRef } from 'pdf-lib';
import { validateAnnotations, TEXT_KINDS } from './annotation-model.js';
import { writeNativeAnnotations } from './pdf-annotations.js';
import {
  annotationSourceIdentity,
  annotationIdentityResolver,
  legacyAnnotationIdentities,
} from './pdf-annotation-identities.js';

const text = (dict, key) => dict.get(PDFName.of(key))?.decodeText?.() || '';
function equal(a, b) {
  if (a === b) return true;
  if (typeof a === 'number' && typeof b === 'number')
    return Math.abs(a - b) <= 1e-10 * Math.max(1, Math.abs(a), Math.abs(b));
  if (!a || !b || typeof a !== 'object' || typeof b !== 'object') return false;
  if (Array.isArray(a) !== Array.isArray(b)) return false;
  const keysA = Object.keys(a)
    .filter((key) => a[key] !== undefined)
    .sort();
  const keysB = Object.keys(b)
    .filter((key) => b[key] !== undefined)
    .sort();
  return (
    keysA.length === keysB.length &&
    keysA.every((key, index) => key === keysB[index] && equal(a[key], b[key]))
  );
}
const canonical = (annotation) =>
  annotation && {
    ...annotation,
    rotation: annotation.rotation || 0,
    sizeAxis: annotation.sizeAxis || 'width',
  };
const APPEARANCE_KEYS = [
  'kind',
  'point',
  'points',
  'quads',
  'paths',
  'callout',
  'color',
  'fill',
  'opacity',
  'width',
  'size',
  'sizeAxis',
  'rotation',
  'borderStyle',
  'align',
  'text',
  'startEnding',
  'endEnding',
];
const appearanceOf = (annotation) => {
  const value = canonical(annotation);
  return APPEARANCE_KEYS.map((key) => value?.[key] ?? null);
};
const VISUAL_PDF_KEYS = [
  'Rect',
  'C',
  'CA',
  'BS',
  'IC',
  'Name',
  'DA',
  'Q',
  'Rotate',
  'RD',
  'IT',
  'CL',
  'LE',
  'L',
  'Vertices',
  'InkList',
  'QuadPoints',
  'AP',
  'DS',
  'RC',
  'PdfStudioGeometry',
];
// Only properties controlled by the portable review model are replaced. Popup
// relationships, custom application data and other extension entries survive.
const MANAGED_KEYS = [
  'Type',
  'Subtype',
  'Rect',
  'NM',
  'T',
  'Subj',
  'Contents',
  'CreationDate',
  'M',
  'F',
  'C',
  'CA',
  'BS',
  'IC',
  'P',
  'Name',
  'DA',
  'Q',
  'Rotate',
  'RD',
  'IT',
  'CL',
  'LE',
  'L',
  'Vertices',
  'InkList',
  'QuadPoints',
  'AP',
  'IRT',
  'RT',
  'State',
  'StateModel',
  'PdfStudioGeometry',
  'PdfStudioComment',
  'PdfStudioResolved',
];

function mergeDictionary(pdf, old, generated, { keepAppearance, preserveFlags = false }) {
  const next = old.dict.clone(pdf.context);
  for (const key of MANAGED_KEYS) next.delete(PDFName.of(key));
  for (const [key, value] of generated.dict.entries()) next.set(key, value);
  // Root state entries in older/nonconforming files are not represented by
  // the portable model; an ordinary comment edit must leave them intact.
  if (!generated.dict.get(PDFName.of('IRT')))
    for (const key of ['State', 'StateModel']) {
      const value = old.dict.get(PDFName.of(key));
      if (value) next.set(PDFName.of(key), value);
    }
  const oldFlags = old.dict.get(PDFName.of('F'))?.asNumber?.() || 0;
  const flags = generated.dict.get(PDFName.of('F'))?.asNumber?.() || 0;
  // Hidden and Locked belong to the editor. Preserve Print, NoZoom, NoRotate,
  // ReadOnly, ToggleNoView, LockedContents and unknown future bits verbatim.
  if (preserveFlags) {
    const originalFlags = old.dict.get(PDFName.of('F'));
    if (originalFlags) next.set(PDFName.of('F'), originalFlags);
    else next.delete(PDFName.of('F'));
  } else next.set(PDFName.of('F'), pdf.context.obj((oldFlags & ~130) | (flags & 130)));
  if (keepAppearance) {
    for (const key of VISUAL_PDF_KEYS) {
      const value = old.dict.get(PDFName.of(key));
      if (value) next.set(PDFName.of(key), value);
      else next.delete(PDFName.of(key));
    }
  } else {
    // A stale rich-text alternative must not override newly edited plain text.
    next.delete(PDFName.of('RC'));
    next.delete(PDFName.of('DS'));
  }
  if (old.raw instanceof PDFRef) pdf.context.assign(old.raw, next);
  else {
    for (const key of old.dict.keys()) old.dict.delete(key);
    for (const [key, value] of next.entries()) old.dict.set(key, value);
  }
  return old.raw;
}

/**
 * Reconcile review edits into the original PDF object graph. Unchanged records
 * retain their dictionaries and appearances; edited records retain their object
 * references, extension keys and popup/reply links. The source baseline, rather
 * than untrusted current source IDs, authorizes reuse of existing objects.
 */
export async function reconcileNativeAnnotations(
  page,
  current,
  geometry,
  loadFont,
  {
    baseline = [],
    importedIds = [],
    transform = (value) => value,
    toBaseline = (value) => value,
    forceAppearance = false,
  } = {},
) {
  validateAnnotations(current);
  validateAnnotations(baseline);
  const pdf = page.doc;
  const rawAnnotations = page.node.Annots()?.asArray() || [],
    sourceIdentity = annotationIdentityResolver(rawAnnotations);
  const originals = rawAnnotations.map((raw, index) => ({
    raw,
    key: annotationSourceIdentity(raw, index),
    dict: pdf.context.lookup(raw),
  }));
  const byRef = new Map(originals.map((entry) => [entry.key, entry]));
  // Older project snapshots used the whole direct dictionary as an identity.
  // Accept those only as aliases of this exact immutable source occurrence.
  for (const [legacy, identity] of legacyAnnotationIdentities(rawAnnotations, importedIds))
    byRef.set(legacy, byRef.get(identity));
  const managed = new Set((importedIds || []).map((id) => byRef.get(id)?.key || id));
  const before = new Map(baseline.map((annotation) => [annotation.id, annotation]));
  const after = new Map(current.map((annotation) => [annotation.id, toBaseline(annotation)]));
  const records = (annotations) =>
    new Map(
      annotations.flatMap((annotation) =>
        [annotation, ...(annotation.replies || [])].map((record) => [record.id, record]),
      ),
    );
  const previousRecords = records(baseline);
  const currentRecords = records(current);
  const roots = new Map();
  const reuse = new Map();
  for (const annotation of baseline) {
    const entry = byRef.get(annotation.sourceAnnotationId);
    if (!entry || !(entry.dict instanceof PDFDict) || !managed.has(entry.key)) continue;
    roots.set(entry.key, annotation.id);
    reuse.set(annotation.id, entry);
    for (const reply of annotation.replies || []) {
      const entry = byRef.get(reply.sourceAnnotationId);
      if (entry?.dict instanceof PDFDict && managed.has(entry.key)) reuse.set(reply.id, entry);
    }
  }
  const parents = new Map();
  for (const entry of originals) {
    if (!(entry.dict instanceof PDFDict)) continue;
    const parent =
      entry.dict.get(PDFName.of('IRT')) ||
      (text(entry.dict, 'Subtype') === 'Popup' && entry.dict.get(PDFName.of('Parent')));
    if (parent) parents.set(entry.key, sourceIdentity(parent));
  }
  const rootCache = new Map(roots);
  const rootOf = (key) => {
    const seen = new Set();
    while (!rootCache.has(key) && parents.has(key) && !seen.has(key)) {
      seen.add(key);
      key = parents.get(key);
    }
    const root = rootCache.get(key);
    rootCache.set(key, root);
    for (const child of seen) rootCache.set(child, root);
    return root;
  };
  const currentIds = new Set(current.map((annotation) => annotation.id));
  const unchanged = new Set(
    current
      .filter(
        (annotation) =>
          !forceAppearance &&
          reuse.has(annotation.id) &&
          equal(canonical(after.get(annotation.id)), canonical(before.get(annotation.id))),
      )
      .map((annotation) => annotation.id),
  );
  const changed = current.filter((annotation) => !unchanged.has(annotation.id));
  const generated = [];
  if (changed.length) {
    const count = originals.length;
    const font = changed.some((annotation) => TEXT_KINDS.has(annotation.kind))
      ? await loadFont()
      : null;
    await writeNativeAnnotations(page, changed.map(transform), geometry, font);
    for (const raw of page.node.Annots().asArray().slice(count))
      generated.push({ raw, key: raw.toString(), dict: pdf.context.lookup(raw) });
  }

  const groups = new Map(current.map((annotation) => [annotation.id, []]));
  const remap = new Map();
  const generatedRoot = new Map();
  const retained = new Set();
  const stateUnchanged = new Set(
    current
      .filter((annotation) => {
        const previous = before.get(annotation.id);
        return (
          previous &&
          annotation.status === previous.status &&
          annotation.resolved === previous.resolved
        );
      })
      .map((annotation) => annotation.id),
  );
  const originalStates = new Map();
  const otherStates = new Set();
  for (const entry of originals) {
    const root = rootOf(entry.key);
    if (
      root &&
      !roots.has(entry.key) &&
      entry.dict instanceof PDFDict &&
      entry.dict.get(PDFName.of('IRT')) &&
      text(entry.dict, 'State')
    ) {
      const model = text(entry.dict, 'StateModel');
      if (
        model === 'Review' ||
        (!model &&
          ['None', 'Accepted', 'Rejected', 'Cancelled', 'Completed'].includes(
            text(entry.dict, 'State'),
          ))
      ) {
        const list = originalStates.get(root) || [];
        list.push(entry);
        originalStates.set(root, list);
      } else otherStates.add(entry.key);
    }
  }
  for (const entry of generated) {
    const id = text(entry.dict, 'NM');
    const parent = entry.dict.get(PDFName.of('IRT'))?.toString();
    const root = parent ? generatedRoot.get(parent) : id;
    if (!groups.has(root))
      throw new Error('The generated PDF review thread has an invalid parent.');
    generatedRoot.set(entry.key, root);
    const state = !!text(entry.dict, 'State');
    if (state && stateUnchanged.has(root) && originalStates.has(root)) {
      pdf.context.delete(entry.raw);
      continue;
    }
    const old = state ? originalStates.get(root)?.at(-1) : reuse.get(id);
    let raw = entry.raw;
    if (old) {
      const unchangedReply =
        !state && id !== root && equal(previousRecords.get(id), currentRecords.get(id));
      const keepAppearance =
        !state &&
        (id !== root ||
          (!forceAppearance &&
            equal(appearanceOf(before.get(root)), appearanceOf(after.get(root)))));
      raw = unchangedReply
        ? old.raw
        : mergeDictionary(pdf, old, entry, {
            keepAppearance,
            preserveFlags: id !== root,
          });
      remap.set(entry.key, raw);
      retained.add(old.key);
    }
    groups.get(root).push(raw);
  }
  // Replies generated before their original parent is reused must point at the
  // retained object, including replies to replies. No whole-document rewriting.
  for (const group of groups.values())
    for (const raw of group) {
      const dict = pdf.context.lookup(raw);
      for (const key of ['IRT', 'Parent']) {
        const parent = dict.get(PDFName.of(key));
        const replacement = parent && remap.get(parent.toString());
        if (replacement) dict.set(PDFName.of(key), replacement);
      }
    }
  for (const entry of generated) if (remap.has(entry.key)) pdf.context.delete(entry.raw);

  const removed = new Set();
  for (const entry of originals) {
    const root = rootOf(entry.key);
    if (!root) {
      // Older project versions may have a managed ID without a rich baseline.
      // Their replaced records still need to be removed, never duplicated.
      if (managed.has(entry.key) && !retained.has(entry.key)) removed.add(entry.key);
      continue;
    }
    if (!currentIds.has(root)) removed.add(entry.key);
    else if (unchanged.has(root)) {
      groups.get(root).push(entry.raw);
      retained.add(entry.key);
    } else if (
      otherStates.has(entry.key) ||
      (stateUnchanged.has(root) && originalStates.get(root)?.includes(entry))
    ) {
      groups.get(root).push(entry.raw);
      retained.add(entry.key);
    } else if (managed.has(entry.key) && !retained.has(entry.key)) removed.add(entry.key);
  }
  // A removed parent must not leave an orphaned popup or an unsupported reply.
  const children = new Map();
  for (const [child, parent] of parents) {
    if (!children.has(parent)) children.set(parent, []);
    children.get(parent).push(child);
  }
  const pending = [...removed];
  for (let index = 0; index < pending.length; index++) {
    for (const child of children.get(pending[index]) || [])
      if (!removed.has(child)) {
        removed.add(child);
        pending.push(child);
      }
  }
  for (const entry of originals) {
    const root = rootOf(entry.key);
    if (root && groups.has(root) && !retained.has(entry.key) && !removed.has(entry.key))
      groups.get(root).push(entry.raw);
  }
  // Keep unsupported annotations in their existing slots. Reorder review groups
  // only at surviving review-root slots; new groups follow the original ones.
  const ordered = current.map((annotation) => groups.get(annotation.id));
  const result = [];
  let next = 0;
  for (const entry of originals) {
    const root = rootOf(entry.key);
    if (roots.has(entry.key)) {
      if (currentIds.has(root)) result.push(...(ordered[next++] || []));
    } else if (!root && !removed.has(entry.key)) result.push(entry.raw);
  }
  while (next < ordered.length) result.push(...ordered[next++]);
  if (result.length) page.node.set(PDFName.of('Annots'), pdf.context.obj(result));
  else page.node.delete(PDFName.of('Annots'));
}
