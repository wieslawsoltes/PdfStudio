/** Portable review records. Coordinates are normalized in processed-page space. */
export const ANNOTATION_KINDS = Object.freeze([
  'note',
  'text',
  'text-box',
  'callout',
  'ink',
  'line',
  'arrow',
  'rectangle',
  'ellipse',
  'polygon',
  'polyline',
  'highlight',
  'underline',
  'strikeout',
  'squiggly',
  'stamp',
  'redact',
]);
export const REVIEW_STATUSES = Object.freeze([
  'none',
  'accepted',
  'rejected',
  'cancelled',
  'completed',
]);
export const LINE_ENDINGS = Object.freeze([
  'none',
  'open-arrow',
  'closed-arrow',
  'circle',
  'square',
  'diamond',
]);
export const TEXT_KINDS = new Set(['text', 'text-box', 'callout', 'stamp']);
export const POINT_KINDS = new Set(['note', 'text', 'stamp']);
export const MARKUP_KINDS = new Set(['highlight', 'underline', 'strikeout', 'squiggly']);
export const BOX_KINDS = new Set([
  'text-box',
  'callout',
  'rectangle',
  'ellipse',
  'highlight',
  'redact',
]);
const KINDS = new Set(ANNOTATION_KINDS);
const SAFE_ID = /^[^\u0000-\u001f\u007f]{1,200}$/u;
const COLOR = /^#[0-9a-f]{6}$/i;
export const normalizedPoint = (point) =>
  Array.isArray(point) &&
  point.length === 2 &&
  point.every((v) => Number.isFinite(v) && v >= 0 && v <= 1);
const isoNow = () => new Date().toISOString();
const validDate = (value) =>
  typeof value === 'string' && value.length <= 40 && Number.isFinite(Date.parse(value));
const text = (value, max, label) => {
  if (value != null && (typeof value !== 'string' || value.length > max))
    throw new Error(`Invalid annotation ${label}.`);
};
const flag = (value, label) => {
  if (value != null && typeof value !== 'boolean') throw new Error(`Invalid annotation ${label}.`);
};

export function annotationScale(annotation, width, height) {
  return annotation.sizeAxis === 'height' ? height : width;
}
export function annotationTextAxes(annotation) {
  return [
    [1, 0],
    [0, 1],
    [-1, 0],
    [0, -1],
  ][(annotation.rotation || 0) / 90];
}

export function validateAnnotations(annotations) {
  if (!Array.isArray(annotations) || annotations.length > 10000)
    throw new Error('Invalid page annotations.');
  const ids = new Set();
  for (const a of annotations) {
    if (!a || !KINDS.has(a.kind)) throw new Error('Unsupported annotation type.');
    if (a.id != null) {
      if (typeof a.id !== 'string' || !SAFE_ID.test(a.id) || ids.has(a.id))
        throw new Error('Invalid or duplicate annotation identity.');
      ids.add(a.id);
    }
    for (const key of ['color', 'fill'])
      if (a[key] != null && !COLOR.test(a[key])) throw new Error(`Invalid annotation ${key}.`);
    if (a.opacity != null && (!Number.isFinite(a.opacity) || a.opacity < 0 || a.opacity > 1))
      throw new Error('Invalid annotation opacity.');
    if (a.sizeAxis != null && !['width', 'height'].includes(a.sizeAxis))
      throw new Error('Invalid annotation sizing axis.');
    if (
      a.rotation != null &&
      (![0, 90, 180, 270].includes(a.rotation) || !(TEXT_KINDS.has(a.kind) || a.kind === 'note'))
    )
      throw new Error('Invalid annotation text rotation.');
    if (a.width != null && (!Number.isFinite(a.width) || a.width < 0 || a.width > 1))
      throw new Error('Invalid annotation width.');
    if (a.size != null && (!Number.isFinite(a.size) || a.size <= 0 || a.size > 1))
      throw new Error('Invalid annotation font size.');
    if (a.borderStyle != null && !['solid', 'dashed', 'none'].includes(a.borderStyle))
      throw new Error('Invalid annotation border style.');
    if (a.align != null && !['left', 'center', 'right'].includes(a.align))
      throw new Error('Invalid annotation text alignment.');
    for (const key of ['startEnding', 'endEnding'])
      if (a[key] != null && !LINE_ENDINGS.includes(a[key]))
        throw new Error('Invalid annotation line ending.');
    for (const key of ['author', 'subject']) text(a[key], 1000, key);
    for (const key of ['contents', 'text']) text(a[key], 100000, key);
    for (const key of ['createdAt', 'modifiedAt'])
      if (a[key] != null && !validDate(a[key])) throw new Error('Invalid annotation timestamp.');
    for (const key of ['locked', 'resolved', 'hidden']) flag(a[key], key);
    if (a.status != null && !REVIEW_STATUSES.includes(a.status))
      throw new Error('Invalid annotation review status.');
    if (a.sourceAnnotationId != null) text(a.sourceAnnotationId, 200, 'source identity');
    if (POINT_KINDS.has(a.kind)) {
      if (!normalizedPoint(a.point || [0.1, 0.1]))
        throw new Error('Invalid annotation coordinates.');
    } else {
      const minimum = a.kind === 'polygon' ? 3 : 2;
      if (
        !Array.isArray(a.points) ||
        a.points.length < minimum ||
        a.points.length > 20000 ||
        !a.points.every(normalizedPoint)
      )
        throw new Error('Invalid annotation coordinates.');
      if (BOX_KINDS.has(a.kind)) {
        const first = a.points[0],
          last = a.points.at(-1);
        if (first[0] === last[0] || first[1] === last[1])
          throw new Error('A rectangular annotation must cover a nonempty area.');
      }
      if (a.point != null && !normalizedPoint(a.point))
        throw new Error('Invalid annotation coordinates.');
    }
    if (
      a.callout != null &&
      (!Array.isArray(a.callout) ||
        a.callout.length < 2 ||
        a.callout.length > 3 ||
        !a.callout.every(normalizedPoint))
    )
      throw new Error('Invalid annotation callout.');
    if (a.quads != null) {
      if (
        !Array.isArray(a.quads) ||
        a.quads.length > 10000 ||
        !a.quads.every(
          (q) =>
            Array.isArray(q) &&
            q.length === 4 &&
            q.every(normalizedPoint) &&
            Math.abs(
              q.reduce((sum, p, i) => sum + p[0] * q[(i + 1) % 4][1] - p[1] * q[(i + 1) % 4][0], 0),
            ) > 1e-10,
        )
      )
        throw new Error('Invalid annotation text quadrilaterals.');
    }
    if (
      a.paths != null &&
      (a.kind !== 'ink' ||
        !Array.isArray(a.paths) ||
        !a.paths.length ||
        a.paths.length > 1000 ||
        a.paths.some(
          (path) => !Array.isArray(path) || path.length < 2 || !path.every(normalizedPoint),
        ) ||
        a.paths.reduce((count, path) => count + path.length, 0) > 20000)
    )
      throw new Error('Invalid ink paths.');
    if (a.replies != null) {
      if (!Array.isArray(a.replies) || a.replies.length > 10000)
        throw new Error('Invalid annotation replies.');
      const replyIds = new Set([a.id]);
      for (const reply of a.replies) {
        if (
          !reply ||
          typeof reply.id !== 'string' ||
          !SAFE_ID.test(reply.id) ||
          ids.has(reply.id) ||
          replyIds.has(reply.id)
        )
          throw new Error('Invalid or duplicate reply identity.');
        if (reply.inReplyTo != null && !replyIds.has(reply.inReplyTo))
          throw new Error('A reply must refer to the annotation or an earlier reply.');
        text(reply.author, 1000, 'reply author');
        text(reply.contents, 100000, 'reply contents');
        for (const key of ['createdAt', 'modifiedAt'])
          if (reply[key] != null && !validDate(reply[key]))
            throw new Error('Invalid reply timestamp.');
        replyIds.add(reply.id);
        ids.add(reply.id);
      }
    }
  }
  return annotations;
}

export function normalizeAnnotation(value, { now = isoNow(), id = crypto.randomUUID() } = {}) {
  const annotation = {
    id,
    author: '',
    subject: '',
    contents: '',
    createdAt: now,
    modifiedAt: now,
    status: 'none',
    resolved: false,
    locked: false,
    replies: [],
    ...structuredClone(value),
  };
  annotation.replies = (annotation.replies || []).map((reply) => ({
    id: crypto.randomUUID(),
    author: '',
    contents: '',
    createdAt: now,
    modifiedAt: now,
    inReplyTo: annotation.id,
    ...reply,
  }));
  validateAnnotations([annotation]);
  return annotation;
}
export function normalizeAnnotations(values, options) {
  const result = values.map((value) => normalizeAnnotation(value, options));
  validateAnnotations(result);
  return result;
}

/** Reconcile identities when combining documents or restoring legacy page copies.
 * Only collisions are rekeyed. Source references, locks and provenance remain intact.
 */
export function normalizeReviewIdentities(pages, existingPages = []) {
  const used = new Set(
    existingPages
      .flatMap((page) =>
        (page.annotations || []).flatMap((a) => [a.id, ...(a.replies || []).map((r) => r.id)]),
      )
      .filter(Boolean),
  );
  for (const page of pages) {
    page.annotations = page.annotations.map((value) => {
      let annotation = normalizeAnnotation(value);
      const identities = [annotation.id, ...(annotation.replies || []).map((r) => r.id)];
      if (identities.some((id) => used.has(id))) {
        const replacements = new Map(identities.map((id) => [id, crypto.randomUUID()]));
        annotation.id = replacements.get(annotation.id);
        annotation.replies = annotation.replies.map((reply) => ({
          ...reply,
          id: replacements.get(reply.id),
          inReplyTo: replacements.get(reply.inReplyTo) || annotation.id,
        }));
      }
      used.add(annotation.id);
      for (const reply of annotation.replies || []) used.add(reply.id);
      return annotation;
    });
    validateAnnotations(page.annotations);
  }
  return pages;
}

export function createAnnotation(kind, geometry = {}, options = {}) {
  const annotation = {
    kind,
    color: kind === 'highlight' ? '#ffd43b' : '#1a1a1a',
    opacity: kind === 'highlight' ? 0.32 : 1,
    width: 0.003,
    size: 0.03,
    ...geometry,
  };
  if (POINT_KINDS.has(kind)) annotation.point ||= [0.1, 0.1];
  if (kind === 'arrow') annotation.endEnding ||= 'open-arrow';
  if (kind === 'stamp') annotation.text ||= 'APPROVED';
  if (kind === 'text-box' || kind === 'callout') annotation.fill ??= '#ffffff';
  if (kind === 'callout' && !annotation.callout && annotation.points) {
    const [a, b] = annotation.points;
    annotation.callout = [
      [Math.max(0, Math.min(a[0], b[0]) - 0.08), Math.min(1, Math.max(a[1], b[1]) + 0.05)],
      [Math.min(a[0], b[0]), (a[1] + b[1]) / 2],
    ];
  }
  return normalizeAnnotation(annotation, options);
}

const PATCH_KEYS = new Set([
  'point',
  'points',
  'quads',
  'paths',
  'callout',
  'color',
  'opacity',
  'fill',
  'width',
  'size',
  'sizeAxis',
  'rotation',
  'borderStyle',
  'align',
  'text',
  'author',
  'subject',
  'contents',
  'status',
  'resolved',
  'locked',
  'hidden',
  'startEnding',
  'endEnding',
]);
export function updateAnnotation(annotation, patch, { now = isoNow() } = {}) {
  if (
    !patch ||
    typeof patch !== 'object' ||
    Array.isArray(patch) ||
    Object.keys(patch).some((key) => !PATCH_KEYS.has(key))
  )
    throw new Error('Unsupported annotation update.');
  if (
    annotation.locked &&
    Object.keys(patch).some((key) => !['locked', 'resolved', 'status'].includes(key))
  )
    throw new Error('Unlock the annotation before editing its content or geometry.');
  const updated = { ...structuredClone(annotation), ...structuredClone(patch) };
  validateAnnotations([updated]);
  if (JSON.stringify(updated) === JSON.stringify(annotation)) return annotation;
  updated.modifiedAt = now;
  return updated;
}
export function deleteAnnotation(annotations, id) {
  const found = annotations.find((a) => a.id === id);
  if (found?.locked) throw new Error('Unlock the annotation before deleting it.');
  return annotations.filter((a) => a.id !== id);
}
export function duplicateAnnotation(annotation, { now = isoNow() } = {}) {
  const copy = structuredClone(annotation);
  copy.id = crypto.randomUUID();
  copy.createdAt = copy.modifiedAt = now;
  copy.locked = false;
  delete copy.sourceAnnotationId;
  const ids = new Map([[annotation.id, copy.id]]);
  copy.replies = (copy.replies || []).map((reply) => {
    const id = crypto.randomUUID();
    ids.set(reply.id, id);
    return { ...reply, id, inReplyTo: ids.get(reply.inReplyTo) || copy.id };
  });
  validateAnnotations([copy]);
  return copy;
}
export function addReply(
  annotation,
  contents,
  { author = '', inReplyTo = annotation.id, now = isoNow() } = {},
) {
  if (typeof contents !== 'string' || !contents.trim())
    throw new Error('A comment reply must contain text.');
  const updated = structuredClone(annotation);
  updated.replies ||= [];
  updated.replies.push({
    id: crypto.randomUUID(),
    author,
    contents,
    inReplyTo,
    createdAt: now,
    modifiedAt: now,
  });
  updated.modifiedAt = now;
  validateAnnotations([updated]);
  return updated;
}

/** Immutable reply text edit. Identity, ancestry and unknown source data survive.
 * `expected` optionally guards a draft against changes made after it was opened.
 */
export function updateReply(annotation, replyId, patch, { now = isoNow(), expected } = {}) {
  validateAnnotations([annotation]);
  if (
    !patch ||
    typeof patch !== 'object' ||
    Array.isArray(patch) ||
    Object.keys(patch).some((key) => !['author', 'contents'].includes(key))
  )
    throw new Error('Unsupported reply update. Only author and contents can be edited.');
  if (!validDate(now)) throw new Error('Invalid reply modification timestamp.');
  for (const [key, value] of Object.entries(patch)) {
    if (typeof value !== 'string') throw new Error(`Invalid reply ${key}.`);
    text(value, key === 'author' ? 1000 : 100000, `reply ${key}`);
    if (/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f]/u.test(value))
      throw new Error(`Invalid control character in reply ${key}.`);
  }
  if (Object.hasOwn(patch, 'contents') && !patch.contents.trim())
    throw new Error('A comment reply must contain text.');
  const index = annotation.replies?.findIndex((reply) => reply.id === replyId) ?? -1;
  if (index < 0) throw new Error('The comment reply no longer exists.');
  const reply = annotation.replies[index];
  if (expected !== undefined) {
    if (
      !expected ||
      typeof expected !== 'object' ||
      Array.isArray(expected) ||
      Object.entries(expected).some(
        ([key, value]) =>
          !['author', 'contents', 'modifiedAt'].includes(key) || typeof value !== 'string',
      )
    )
      throw new Error('Invalid reply revision guard.');
    if (Object.entries(expected).some(([key, value]) => (reply[key] ?? '') !== value))
      throw new Error('This reply changed while you were editing. Reload it before saving.');
  }
  if (Object.entries(patch).every(([key, value]) => (reply[key] ?? '') === value))
    return annotation;
  const updated = structuredClone(annotation);
  Object.assign(updated.replies[index], patch, { modifiedAt: now });
  updated.modifiedAt = now;
  validateAnnotations([updated]);
  return updated;
}

export function setAnnotationResolved(annotation, resolved, options) {
  return updateAnnotation(
    annotation,
    {
      resolved: !!resolved,
      status: resolved
        ? annotation.status && annotation.status !== 'none'
          ? annotation.status
          : 'completed'
        : annotation.status === 'completed'
          ? 'none'
          : annotation.status || 'none',
    },
    options,
  );
}
export function deleteReply(annotation, id, { now = isoNow() } = {}) {
  const copy = structuredClone(annotation),
    removed = new Set([id]);
  for (const reply of copy.replies || []) if (removed.has(reply.inReplyTo)) removed.add(reply.id);
  copy.replies = (copy.replies || []).filter((reply) => !removed.has(reply.id));
  copy.modifiedAt = now;
  return copy;
}
