import {
  PDFDocument,
  PDFDict,
  PDFArray,
  PDFName,
  PDFNumber,
  PDFString,
  PDFHexString,
} from 'pdf-lib';
import {
  annotationSourceIdentity,
  isDirectAnnotationIdentity,
} from './pdf-annotation-identities.js';

const key = PDFName.of;

function cancelled(signal) {
  if (signal?.aborted)
    throw signal.reason instanceof Error
      ? signal.reason
      : new DOMException('PDF processing was cancelled.', 'AbortError');
}

function entries(page) {
  return (page.node.Annots()?.asArray() || []).map((raw, index) => ({
    raw,
    identity: annotationSourceIdentity(raw, index),
    dictionary: page.doc.context.lookup(raw),
  }));
}

function name(entry) {
  const value = entry.dictionary instanceof PDFDict ? entry.dictionary.lookup(key('NM')) : null;
  return value instanceof PDFString || value instanceof PDFHexString ? value.decodeText() : '';
}

function grouped(values, identify) {
  const result = new Map();
  for (const value of values) {
    const id = identify(value),
      group = result.get(id) || [];
    group.push(value);
    result.set(id, group);
  }
  return result;
}

/** Native numbers are f32 reals or exact integers. A token stream recognizes
 * that normalization without serialized dictionary copies or Number arrays
 * for large private strings. At most one decoded PDF string is held per walk. */
function* signatureTokens(value, budget = { visited: 0 }, depth = 0) {
  if (++budget.visited > 100_000 || depth > 64)
    throw new Error('A direct PDF annotation exceeds the identity comparison limit.');
  if (value instanceof PDFNumber) {
    const number = value.asNumber();
    yield `number:${Number.isInteger(number) ? number : Math.fround(number)}`;
  } else if (value instanceof PDFString || value instanceof PDFHexString) {
    yield 'string';
    yield value.asBytes();
  } else if (value instanceof PDFArray) {
    yield `array:${value.size()}`;
    for (let index = 0; index < value.size(); index++)
      yield* signatureTokens(value.get(index), budget, depth + 1);
  } else if (value instanceof PDFDict) {
    const entries = value.entries().sort(([a], [b]) => a.toString().localeCompare(b.toString()));
    yield `dictionary:${entries.length}`;
    for (const [name, item] of entries) {
      yield `key:${name.toString()}`;
      yield* signatureTokens(item, budget, depth + 1);
    }
  } else yield `scalar:${value?.toString()}`;
}

/** This compact hash only selects candidates. Exact token equality below
 * verifies every match, so a hash collision cannot authorize a wrong rebase. */
function fingerprint(value) {
  let first = 0x811c9dc5,
    second = 0x9e3779b9;
  const byte = (value) => {
    first = Math.imul(first ^ value, 0x01000193);
    second = Math.imul(second ^ value, 0x85ebca6b);
  };
  for (const token of signatureTokens(value)) {
    const text = typeof token === 'string';
    byte(text ? 1 : 2);
    for (let shift = 0; shift < 32; shift += 8) byte((token.length >>> shift) & 255);
    for (let index = 0; index < token.length; index++) {
      const unit = text ? token.charCodeAt(index) : token[index];
      byte(unit & 255);
      if (text) byte(unit >>> 8);
    }
  }
  return `${first >>> 0}:${second >>> 0}`;
}

function equivalent(left, right) {
  const a = signatureTokens(left),
    b = signatureTokens(right);
  for (;;) {
    const x = a.next(),
      y = b.next();
    if (x.done || y.done) return x.done === y.done;
    if (typeof x.value !== typeof y.value || x.value.length !== y.value.length) return false;
    if (typeof x.value === 'string') {
      if (x.value !== y.value) return false;
    } else {
      for (let index = 0; index < x.value.length; index++)
        if (x.value[index] !== y.value[index]) return false;
    }
  }
}

function remapIdentities(before, after, ids) {
  const oldEntries = entries(before),
    newEntries = entries(after),
    oldByIdentity = grouped(oldEntries, (entry) => entry.identity),
    oldByLegacyIdentity = ids.some((id) => id.trimStart().startsWith('<<'))
      ? grouped(oldEntries, (entry) => entry.raw.toString())
      : null,
    oldByName = grouped(oldEntries, name),
    newByName = grouped(newEntries, name),
    mapping = new Map(),
    used = new Map();
  let oldByFingerprint, newByFingerprint;
  const fail = () => {
    throw new Error(
      'A direct PDF review annotation could not be matched unambiguously after editing. The source revision and pending review edits were not changed.',
    );
  };
  for (const id of new Set(ids.filter(isDirectAnnotationIdentity))) {
    const originals = oldByIdentity.get(id) || oldByLegacyIdentity?.get(id);
    if (originals?.length !== 1 || !(originals[0].raw instanceof PDFDict)) fail();
    const original = originals[0],
      annotationName = name(original);
    let next;
    // NM is an identity only when it is unique on both sides. Duplicate names
    // fall back to complete passive dictionary equality, never array position.
    if (
      annotationName &&
      oldByName.get(annotationName)?.length === 1 &&
      newByName.get(annotationName)?.length === 1
    )
      next = newByName.get(annotationName)[0];
    else {
      oldByFingerprint ||= grouped(oldEntries, (entry) => fingerprint(entry.dictionary));
      newByFingerprint ||= grouped(newEntries, (entry) => fingerprint(entry.dictionary));
      const signature = fingerprint(original.dictionary),
        exact = (entry) => equivalent(original.dictionary, entry.dictionary),
        originals = (oldByFingerprint.get(signature) || []).filter(exact),
        candidates = (newByFingerprint.get(signature) || []).filter(exact);
      if (originals.length !== 1 || candidates.length !== 1) fail();
      next = candidates[0];
    }
    if (
      !(next.dictionary instanceof PDFDict) ||
      next.dictionary.get(key('Subtype'))?.toString() !==
        original.dictionary.get(key('Subtype'))?.toString() ||
      (used.has(next.identity) && used.get(next.identity) !== original.identity)
    )
      fail();
    used.set(next.identity, original.identity);
    if (id !== next.identity) mapping.set(id, next.identity);
  }
  return mapping;
}

function rebasePage(page, mapping) {
  const records = (values) =>
    values.map((record) => ({
      ...record,
      ...(mapping.has(record.sourceAnnotationId)
        ? { sourceAnnotationId: mapping.get(record.sourceAnnotationId) }
        : {}),
      ...(record.replies ? { replies: records(record.replies) } : {}),
    }));
  return {
    ...page,
    pdfImportedAnnotationIds: (page.pdfImportedAnnotationIds || []).map(
      (id) => mapping.get(id) || id,
    ),
    pdfAnnotationBaseline: JSON.stringify(records(JSON.parse(page.pdfAnnotationBaseline || '[]'))),
    annotations: records(page.annotations),
  };
}

/** Direct /Annots dictionaries use page-scoped slot identities; older projects
 * used their serialized dictionaries. Native checkpoints normalize numbers and
 * edits can change slots. Rebase only these
 * rare pages against both immutable sources; ordinary indirect references
 * retain the parser-free revision path. Return per-project-page copies so
 * duplicate views retain their own pending comments and logical identities. */
export async function rebasePdfReviewPages(
  file,
  assets,
  previousPages,
  { refreshAnnotations = [], signal, onParse = () => {} } = {},
) {
  if (!Array.isArray(previousPages)) return { pages: previousPages, rebased: new Map() };
  const refresh = new Set(refreshAnnotations),
    candidates = previousPages.filter(
      (page) =>
        !refresh.has(page.pdfPage) &&
        (page.pdfImportedAnnotationIds || []).some(isDirectAnnotationIdentity),
    ),
    rebased = new Map();
  if (!candidates.length) return { pages: previousPages, rebased };
  const load = async (blob) => {
    cancelled(signal);
    const pdf = await PDFDocument.load(await blob.arrayBuffer(), { updateMetadata: false });
    cancelled(signal);
    onParse();
    return pdf;
  };
  const next = await load(file),
    originals = new Map(),
    groups = grouped(candidates, (page) => `${page.pdfSourceId}:${page.pdfPage}`);
  for (const siblings of groups.values()) {
    const page = siblings[0];
    cancelled(signal);
    let original = originals.get(page.pdfSourceId);
    if (!original) {
      original = await load(await assets.get(page.pdfSourceId));
      originals.set(page.pdfSourceId, original);
    }
    const ids = siblings.flatMap((sibling) => sibling.pdfImportedAnnotationIds || []),
      mapping = remapIdentities(original.getPage(page.pdfPage), next.getPage(page.pdfPage), ids);
    if (mapping.size)
      for (const sibling of siblings) rebased.set(sibling.id, rebasePage(sibling, mapping));
  }
  return { pages: previousPages.map((page) => rebased.get(page.id) || page), rebased };
}
