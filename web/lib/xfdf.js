import {
  normalizeAnnotation,
  validateAnnotations,
  annotationScale,
  TEXT_KINDS,
  MARKUP_KINDS,
} from './annotation-model.js';
import { annotationQuads } from './annotation-geometry.js';
import { annotationPdfRect, pdfPosition, pdfDate, isoPdfDate } from './pdf-annotations.js';
import { pipelinePlan, validateDocument, isEdited } from './model.js';
import { pageGeometry } from './pdf-layout.js';

const NS = 'http://ns.adobe.com/xfdf/';
const PS = 'https://wieslawsoltes.github.io/PdfStudio/xfdf/1';
const MAX_BYTES = 16 * 1024 * 1024,
  MAX_RECORDS = 20000;
const TAG = {
  note: 'text',
  text: 'freetext',
  'text-box': 'freetext',
  callout: 'freetext',
  ink: 'ink',
  line: 'line',
  arrow: 'line',
  rectangle: 'square',
  ellipse: 'circle',
  polygon: 'polygon',
  polyline: 'polyline',
  highlight: 'highlight',
  underline: 'underline',
  strikeout: 'strikeout',
  squiggly: 'squiggly',
  stamp: 'stamp',
  redact: 'redact',
};
const KIND = {
  text: 'note',
  freetext: 'text-box',
  ink: 'ink',
  line: 'line',
  square: 'rectangle',
  circle: 'ellipse',
  polygon: 'polygon',
  polyline: 'polyline',
  highlight: 'highlight',
  underline: 'underline',
  strikeout: 'strikeout',
  squiggly: 'squiggly',
  stamp: 'stamp',
  redact: 'redact',
};
const END = {
  none: 'None',
  'open-arrow': 'OpenArrow',
  'closed-arrow': 'ClosedArrow',
  circle: 'Circle',
  square: 'Square',
  diamond: 'Diamond',
};
const REVIEW = {
  none: 'None',
  accepted: 'Accepted',
  rejected: 'Rejected',
  cancelled: 'Cancelled',
  completed: 'Completed',
};
const xml = (value) => {
  const source = String(value ?? '');
  if (
    [...source].some((c) => {
      const code = c.codePointAt(0);
      return (
        (code < 32 && ![9, 10, 13].includes(code)) ||
        (code >= 0xd800 && code <= 0xdfff) ||
        code === 0xfffe ||
        code === 0xffff
      );
    })
  )
    throw new Error('Annotation text contains characters unsupported by XML.');
  return source.replace(
    /[&<>"']/g,
    (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&apos;' })[c],
  );
};
const attrs = (object) =>
  Object.entries(object)
    .filter(([, value]) => value !== undefined && value !== null)
    .map(([key, value]) => `${key}="${xml(value)}"`)
    .join(' ');
const coordinates = (points) =>
  points
    .flat()
    .map((v) => Number(v.toFixed(8)))
    .join(',');
const clamp = (value) => Math.max(0, Math.min(1, value));
const children = (node) =>
  Array.from(node.childNodes || []).filter((child) => child.nodeType === 1);
const local = (node) => node.localName || node.nodeName.split(':').at(-1);
const child = (node, name, namespace = NS) =>
  children(node).find((value) => local(value) === name && value.namespaceURI === namespace);
const childText = (node, name) => child(node, name)?.textContent || '';
function numericList(value) {
  if (typeof value !== 'string' || !value.trim()) return [];
  const numbers = value
    .trim()
    .split(/[\s,;]+/)
    .map(Number);
  if (numbers.some((v) => !Number.isFinite(v)) || numbers.length > 80000)
    throw new Error('Invalid XFDF coordinates.');
  return numbers;
}
const pairs = (values) => {
  if (values.length % 2) throw new Error('XFDF coordinates must be pairs.');
  const points = [];
  for (let i = 0; i < values.length; i += 2) points.push([values[i], values[i + 1]]);
  return points;
};
function numberAttribute(node, key, fallback) {
  const value = node.getAttribute(key);
  if (value === null || value === '') return fallback;
  const parsed = Number(value);
  if (!Number.isFinite(parsed)) throw new Error(`Invalid XFDF ${key}.`);
  return parsed;
}
function validateGeometries(geometries, count) {
  if (
    !Array.isArray(geometries) ||
    geometries.length !== count ||
    geometries.some(
      (g) =>
        !g ||
        ['left', 'bottom', 'width', 'height', 'pageWidth', 'pageHeight'].some(
          (key) => !Number.isFinite(g[key]),
        ) ||
        g.left < 0 ||
        g.bottom < 0 ||
        g.width <= 0 ||
        g.height <= 0 ||
        g.pageWidth <= 0 ||
        g.pageHeight <= 0 ||
        g.left + g.width > g.pageWidth + 1e-6 ||
        g.bottom + g.height > g.pageHeight + 1e-6,
    )
  )
    throw new Error('XFDF page geometry does not match the document.');
  return geometries;
}

/** Geometry of the current PDF export, before raster memory budgets. */
export function xfdfPageGeometries(document) {
  return document.pages.map((page) => {
    const [width, height] = pipelinePlan(page, page.width, page.height).logicalSize,
      odd = page.rotation % 180 !== 0;
    const physical =
      page.pdfWidth > 0 && page.pdfHeight > 0
        ? [
            width * (odd ? page.pdfHeight / page.height : page.pdfWidth / page.width),
            height * (odd ? page.pdfWidth / page.width : page.pdfHeight / page.height),
          ]
        : [(width * 72) / document.export.dpi, (height * 72) / document.export.dpi];
    return pageGeometry(width, height, document.export, physical);
  });
}
function extension(annotation, rect) {
  const data = { version: 1, kind: annotation.kind, rect };
  for (const key of [
    'point',
    'points',
    'paths',
    'quads',
    'callout',
    'size',
    'width',
    'sizeAxis',
    'rotation',
    'text',
    'fill',
    'borderStyle',
    'align',
  ])
    if (annotation[key] !== undefined) data[key] = annotation[key];
  return data;
}
function record(annotation, pageIndex, g) {
  const a = normalizeAnnotation(annotation),
    rect = annotationPdfRect(a, g),
    basis = annotationScale(a, g.width, g.height),
    flags = ['print', ...(a.locked ? ['locked'] : []), ...(a.hidden ? ['hidden'] : [])];
  const attributes = {
    page: pageIndex,
    rect: coordinates(rect),
    name: a.id,
    title: a.author,
    subject: a.subject,
    color: a.color || '#1a1a1a',
    opacity: a.opacity ?? (a.kind === 'highlight' ? 0.32 : 1),
    width: a.borderStyle === 'none' ? 0 : (a.width ?? 0.003) * basis,
    style: a.borderStyle === 'dashed' ? 'dash' : 'solid',
    flags: flags.join(','),
    creationdate: pdfDate(a.createdAt),
    date: pdfDate(a.modifiedAt),
    'interior-color': a.fill || undefined,
    'ps:resolved': a.resolved ? 'true' : 'false',
  };
  let content = `<contents>${xml(TEXT_KINDS.has(a.kind) ? a.text || a.contents || '' : a.contents || '')}</contents>`;
  if (a.kind === 'note') attributes.icon = 'Comment';
  if (a.kind === 'note') attributes.rotation = (360 - (a.rotation || 0)) % 360;
  if (a.kind === 'stamp')
    attributes.icon = (a.text || 'APPROVED').replace(/[^a-z0-9]/gi, '') || 'Draft';
  if (TEXT_KINDS.has(a.kind)) {
    attributes.rotation = (360 - (a.rotation || 0)) % 360;
    attributes.justification = a.align || 'left';
    content += `<defaultappearance>${xml(`/DejaVu ${(a.size || 0.03) * basis} Tf 0 0 0 rg`)}</defaultappearance>`;
    content += `<defaultstyle>${xml(`font: ${(a.size || 0.03) * basis}pt "DejaVu Sans"; color: ${a.color || '#1a1a1a'};`)}</defaultstyle>`;
  }
  if (a.callout) attributes.callout = coordinates(a.callout.map((p) => pdfPosition(g, p)));
  if (['line', 'arrow'].includes(a.kind)) {
    attributes.start = coordinates(pdfPosition(g, a.points[0]));
    attributes.end = coordinates(pdfPosition(g, a.points.at(-1)));
    attributes.head = END[a.startEnding || 'none'];
    attributes.tail = END[a.endEnding || (a.kind === 'arrow' ? 'open-arrow' : 'none')];
  }
  if (['polygon', 'polyline'].includes(a.kind)) {
    content += `<vertices>${coordinates(a.points.map((p) => pdfPosition(g, p)))}</vertices>`;
    attributes.head = END[a.startEnding || 'none'];
    attributes.tail = END[a.endEnding || 'none'];
  }
  if (a.kind === 'ink')
    content += `<inklist>${(a.paths || [a.points]).map((path) => `<gesture>${coordinates(path.map((p) => pdfPosition(g, p)))}</gesture>`).join('')}</inklist>`;
  if (MARKUP_KINDS.has(a.kind) || a.kind === 'redact')
    attributes.coords = coordinates(
      annotationQuads(a).flatMap((q) => [q[0], q[1], q[3], q[2]].map((p) => pdfPosition(g, p))),
    );
  content += `<ps:geometry>${xml(JSON.stringify(extension(a, rect)))}</ps:geometry><ps:comment>${xml(a.contents || '')}</ps:comment>`;
  let output = `<${TAG[a.kind]} ${attrs(attributes)}>${content}</${TAG[a.kind]}>`;
  for (const reply of a.replies || [])
    output += `<text ${attrs({ page: pageIndex, rect: coordinates([rect[0], rect[3], rect[0], rect[3]]), name: reply.id, title: reply.author || '', inreplyto: reply.inReplyTo || a.id, replytype: 'R', creationdate: pdfDate(reply.createdAt), date: pdfDate(reply.modifiedAt), flags: 'print' })}><contents>${xml(reply.contents || '')}</contents></text>`;
  if (a.status !== 'none' || a.resolved)
    output += `<text ${attrs({ page: pageIndex, rect: coordinates([rect[0], rect[3], rect[0], rect[3]]), name: crypto.randomUUID(), title: a.author, inreplyto: a.id, replytype: 'R', statemodel: 'Review', state: a.status !== 'none' ? REVIEW[a.status] : 'Completed', date: pdfDate(a.modifiedAt), flags: 'print' })}><contents/></text>`;
  return output;
}
export function exportXfdf(
  document,
  {
    filename = `${document.title || 'document'}.pdf`,
    pageGeometries = xfdfPageGeometries(document),
  } = {},
) {
  validateGeometries(pageGeometries, document.pages.length);
  const records = document.pages.flatMap((page, index) => {
    validateAnnotations(page.annotations);
    return page.annotations.map((a) => record(a, index, pageGeometries[index]));
  });
  const output = `<?xml version="1.0" encoding="UTF-8"?>\n<xfdf xmlns="${NS}" xmlns:ps="${PS}" xml:space="preserve" ps:document-id="${xml(document.id)}"><f href="${xml(filename)}"/><annots>${records.join('')}</annots></xfdf>`;
  if (new TextEncoder().encode(output).byteLength > MAX_BYTES)
    throw new Error('XFDF annotation data exceeds the 16 MB limit.');
  return output;
}
function importedGeometry(node, rect, sameDocument) {
  if (!sameDocument) return null;
  const item = child(node, 'geometry', PS);
  if (!item) return null;
  if (item.textContent.length > 2 * 1024 * 1024)
    throw new Error('XFDF geometry metadata is too large.');
  let data;
  try {
    data = JSON.parse(item.textContent);
  } catch {
    throw new Error('Invalid XFDF geometry metadata.');
  }
  if (
    data.version !== 1 ||
    data.rect?.length !== 4 ||
    data.rect.some((v, i) => !Number.isFinite(v) || Math.abs(v - rect[i]) > 1e-6)
  )
    return null;
  return data;
}
function mapper(page, g, useSourceGeometry) {
  if (useSourceGeometry && page.pdfSourceId && !isEdited(page) && page.rotation === 0) {
    const viewport = page.pdfViewport;
    if (viewport?.transform?.length === 6) {
      const [a, b, c, d, e, f] = viewport.transform;
      return {
        point: ([x, y]) => [
          clamp((a * x + c * y + e) / viewport.width),
          clamp((b * x + d * y + f) / viewport.height),
        ],
        scale: Math.hypot(a, b) / viewport.width,
        rotation: viewport.rotation || 0,
      };
    }
    const width = page.pdfWidth || g.width,
      height = page.pdfHeight || g.height;
    return {
      point: ([x, y]) => [clamp(x / width), clamp(1 - y / height)],
      scale: 1 / width,
      rotation: 0,
    };
  }
  return {
    point: ([x, y]) => [clamp((x - g.left) / g.width), clamp(1 - (y - g.bottom) / g.height)],
    scale: 1 / g.width,
    rotation: 0,
  };
}

/** Parse review records only. Linked PDFs, scripts, attachments and entities are never loaded. */
export function importXfdf(
  source,
  document,
  { DOMParser: Parser = globalThis.DOMParser, pageGeometries } = {},
) {
  if (typeof source !== 'string' || new TextEncoder().encode(source).byteLength > MAX_BYTES)
    throw new Error('XFDF exceeds the 16 MB import limit.');
  if (/<!\s*(?:DOCTYPE|ENTITY)\b/i.test(source))
    throw new Error('XFDF document types and entity declarations are not supported.');
  if (typeof Parser !== 'function')
    throw new Error('XML parsing is unavailable in this environment.');
  const errors = [];
  let dom;
  try {
    dom = new Parser({
      onError: (_level, message) => errors.push(message),
    }).parseFromString(source, 'application/xml');
  } catch {
    throw new Error('Malformed XFDF XML.');
  }
  if (
    errors.length ||
    dom.getElementsByTagName('parsererror').length ||
    !dom.documentElement ||
    local(dom.documentElement) !== 'xfdf' ||
    dom.documentElement.namespaceURI !== NS
  )
    throw new Error('Malformed or unsupported XFDF document.');
  const root = dom.documentElement,
    annots = child(root, 'annots');
  if (!annots) return { pages: [], warnings: [] };
  const nodes = children(annots);
  if (nodes.length > MAX_RECORDS) throw new Error('XFDF contains too many annotation records.');
  const sameDocument = root.getAttributeNS(PS, 'document-id') === document.id,
    geometries = validateGeometries(
      pageGeometries || xfdfPageGeometries(document),
      document.pages.length,
    ),
    groups = new Map(),
    ids = new Map(),
    pending = [],
    warnings = [];
  for (const node of nodes) {
    if (node.namespaceURI !== NS) continue;
    const tag = local(node),
      kind = KIND[tag];
    if (!kind) {
      warnings.push(`Unsupported XFDF annotation: ${tag}`);
      continue;
    }
    const pageIndex = numberAttribute(node, 'page', -1);
    if (!Number.isInteger(pageIndex) || pageIndex < 0 || pageIndex >= document.pages.length)
      throw new Error('XFDF refers to a page outside the open document.');
    const id = node.getAttribute('name') || crypto.randomUUID();
    if (ids.has(id)) throw new Error('XFDF contains duplicate annotation or reply identities.');
    const parent = node.getAttribute('inreplyto');
    if (parent) {
      pending.push({ node, id, parent, pageIndex });
      ids.set(id, null);
      continue;
    }
    const rect = numericList(node.getAttribute('rect'));
    if (rect.length !== 4)
      throw new Error('An XFDF annotation requires four rectangle coordinates.');
    const geometry = importedGeometry(node, rect, sameDocument),
      m = mapper(
        document.pages[pageIndex],
        geometries[pageIndex],
        !pageGeometries && !sameDocument,
      ),
      corners = [
        [rect[0], rect[1]],
        [rect[2], rect[3]],
      ].map(m.point),
      bounds = [
        [Math.min(...corners.map((p) => p[0])), Math.min(...corners.map((p) => p[1]))],
        [Math.max(...corners.map((p) => p[0])), Math.max(...corners.map((p) => p[1]))],
      ];
    const flags = (node.getAttribute('flags') || '').toLowerCase().split(/[\s,]+/),
      contents = childText(node, 'contents');
    const a = {
      id,
      kind: geometry?.kind && TAG[geometry.kind] === tag ? geometry.kind : kind,
      author: node.getAttribute('title') || node.getAttribute('creator') || '',
      subject: node.getAttribute('subject') || '',
      contents: TEXT_KINDS.has(kind)
        ? (child(node, 'comment', PS)?.textContent ?? contents)
        : contents,
      opacity: numberAttribute(node, 'opacity', kind === 'highlight' ? 0.32 : 1),
      color: node.getAttribute('color') || '#1a1a1a',
      fill: node.getAttribute('interior-color') || null,
      width: numberAttribute(node, 'width', 1) * m.scale,
      borderStyle:
        numberAttribute(node, 'width', 1) === 0
          ? 'none'
          : node.getAttribute('style') === 'dash'
            ? 'dashed'
            : 'solid',
      locked: flags.includes('locked'),
      hidden: flags.includes('hidden'),
      resolved: node.getAttributeNS(PS, 'resolved') === 'true',
      createdAt: isoPdfDate(node.getAttribute('creationdate')),
      modifiedAt: isoPdfDate(node.getAttribute('date')),
      replies: [],
    };
    if (!a.createdAt) delete a.createdAt;
    if (!a.modifiedAt) delete a.modifiedAt;
    if (['note', 'text', 'stamp'].includes(a.kind)) a.point = bounds[0];
    else a.points = bounds;
    if (TEXT_KINDS.has(a.kind)) {
      const fontSize =
        Number(/(?:^|\s)([\d.]+)\s+Tf\b/.exec(childText(node, 'defaultappearance'))?.[1]) ||
        Number(/([\d.]+)pt/.exec(childText(node, 'defaultstyle'))?.[1]) ||
        12;
      a.size = Math.min(1, fontSize * m.scale);
      a.text = contents;
      a.rotation = (((360 - numberAttribute(node, 'rotation', 0) + m.rotation) % 360) + 360) % 360;
      a.align = node.getAttribute('justification') || 'left';
    }
    if (a.kind === 'note')
      a.rotation = (((360 - numberAttribute(node, 'rotation', 0) + m.rotation) % 360) + 360) % 360;
    if (a.kind === 'stamp') a.text = node.getAttribute('icon') || 'STAMP';
    if (tag === 'line') {
      a.points = [
        ...pairs(numericList(node.getAttribute('start'))),
        ...pairs(numericList(node.getAttribute('end'))),
      ].map(m.point);
      if (a.points.length !== 2) throw new Error('An XFDF line requires start and end points.');
    }
    if (['line', 'polyline'].includes(tag)) {
      a.startEnding =
        Object.keys(END).find((key) => END[key] === node.getAttribute('head')) || 'none';
      a.endEnding =
        Object.keys(END).find((key) => END[key] === node.getAttribute('tail')) || 'none';
      if (tag === 'line' && (a.startEnding !== 'none' || a.endEnding !== 'none')) a.kind = 'arrow';
    }
    if (['polygon', 'polyline'].includes(tag))
      a.points = pairs(
        numericList(childText(node, 'vertices') || node.getAttribute('vertices')),
      ).map(m.point);
    if (tag === 'ink') {
      const ink = child(node, 'inklist'),
        paths = children(ink || {})
          .filter((n) => local(n) === 'gesture')
          .map((n) => pairs(numericList(n.textContent)).map(m.point));
      if (!paths.length) throw new Error('XFDF ink has no paths.');
      a.points = paths[0];
      if (paths.length > 1) a.paths = paths;
    }
    if (MARKUP_KINDS.has(a.kind) || a.kind === 'redact') {
      const coords = numericList(node.getAttribute('coords') || childText(node, 'coords'));
      if (coords.length) {
        if (coords.length % 8) throw new Error('XFDF text quads require groups of four points.');
        a.quads = [];
        for (let i = 0; i < coords.length; i += 8) {
          const q = pairs(coords.slice(i, i + 8)).map(m.point);
          a.quads.push([q[0], q[1], q[3], q[2]]);
        }
      }
    }
    const callout = node.getAttribute('callout');
    if (callout) {
      a.kind = 'callout';
      a.callout = pairs(numericList(callout)).map(m.point);
    }
    if (geometry) {
      // Only anchors/boxes lack an exact standard representation. Paths, quads,
      // line endings and style always come from the public XFDF fields so edits
      // made by another reviewer cannot be hidden by our optional extension.
      if (['note', 'text', 'stamp'].includes(a.kind) && geometry.point) a.point = geometry.point;
      if (
        ['text-box', 'callout', 'rectangle', 'ellipse', ...MARKUP_KINDS, 'redact'].includes(
          a.kind,
        ) &&
        geometry.points
      )
        a.points = geometry.points;
      if (geometry.sizeAxis === 'height') {
        a.sizeAxis = 'height';
        const ratio = geometries[pageIndex].width / geometries[pageIndex].height;
        a.width *= ratio;
        if (a.size) a.size *= ratio;
      }
      if (a.kind === 'note' && geometry.size) a.size = geometry.size;
      if (a.kind === 'stamp' && geometry.text) a.text = geometry.text;
      if (geometry.borderStyle === 'none' && a.width === 0 && geometry.width != null)
        a.width = geometry.width;
    }
    const normalized = normalizeAnnotation(a);
    ids.set(id, { annotation: normalized, pageIndex });
    if (!groups.has(pageIndex)) groups.set(pageIndex, []);
    groups.get(pageIndex).push(normalized);
  }
  // XFDF may carry only new replies. Resolve these against a detached copy of
  // the existing thread; never mutate the open project while parsing.
  const existing = new Map();
  for (const [pageIndex, page] of document.pages.entries())
    for (const annotation of page.annotations) {
      const value = { annotation, pageIndex };
      existing.set(annotation.id, value);
      for (const reply of annotation.replies || []) existing.set(reply.id, value);
    }
  const seedExisting = (id) => {
    if (ids.has(id) || !existing.has(id)) return ids.get(id);
    const original = existing.get(id);
    let target = ids.get(original.annotation.id);
    if (!target) {
      target = { annotation: structuredClone(original.annotation), pageIndex: original.pageIndex };
      if (!groups.has(target.pageIndex)) groups.set(target.pageIndex, []);
      groups.get(target.pageIndex).push(target.annotation);
      ids.set(target.annotation.id, target);
    }
    ids.set(id, target);
    return target;
  };
  let waiting = pending;
  for (let pass = 0; waiting.length && pass <= pending.length; pass++) {
    const rest = [];
    for (const item of waiting) {
      const target = ids.get(item.parent) || seedExisting(item.parent);
      if (!target) {
        rest.push(item);
        continue;
      }
      if (target.pageIndex !== item.pageIndex)
        throw new Error('An XFDF reply refers to a different page.');
      const state = item.node.getAttribute('state');
      if (state) {
        target.annotation.status =
          Object.keys(REVIEW).find((key) => REVIEW[key] === state) || 'none';
        if (state === 'Completed') target.annotation.resolved = true;
      } else {
        const reply = {
          id: item.id,
          author: item.node.getAttribute('title') || '',
          contents: childText(item.node, 'contents'),
          createdAt:
            isoPdfDate(item.node.getAttribute('creationdate')) || target.annotation.createdAt,
          modifiedAt: isoPdfDate(item.node.getAttribute('date')) || target.annotation.modifiedAt,
          inReplyTo: target.annotation.replies.some((r) => r.id === item.parent)
            ? item.parent
            : target.annotation.id,
        };
        const index = target.annotation.replies.findIndex((r) => r.id === item.id);
        if (index < 0) target.annotation.replies.push(reply);
        else target.annotation.replies[index] = reply;
      }
      ids.set(item.id, target);
    }
    if (rest.length === waiting.length)
      throw new Error('XFDF replies contain a missing parent or a cycle.');
    waiting = rest;
  }
  const pages = [...groups]
    .sort(([a], [b]) => a - b)
    .map(([pageIndex, annotations]) => {
      for (const a of annotations) {
        const sorted = [],
          seen = new Set([a.id]);
        let rest = a.replies || [];
        while (rest.length) {
          const next = [];
          for (const reply of rest) {
            if (!seen.has(reply.inReplyTo || a.id)) next.push(reply);
            else {
              sorted.push(reply);
              seen.add(reply.id);
            }
          }
          if (next.length === rest.length)
            throw new Error('XFDF replies contain a missing parent or a cycle.');
          rest = next;
        }
        a.replies = sorted;
      }
      validateAnnotations(annotations);
      return { pageIndex, annotations };
    });
  return { pages, warnings };
}

/** A complete candidate is validated before callers commit one undoable change. */
export function mergeXfdf(document, result) {
  const candidate = structuredClone(document),
    locations = new Map();
  for (const [pageIndex, page] of candidate.pages.entries())
    for (const annotation of page.annotations)
      locations.set(annotation.id, { pageIndex, annotation });
  for (const group of result.pages) {
    if (!candidate.pages[group.pageIndex]) throw new Error('XFDF refers to a missing page.');
    for (const annotation of group.annotations) {
      const found = locations.get(annotation.id);
      if (
        found?.annotation.locked &&
        (found.pageIndex !== group.pageIndex ||
          protectedFields(found.annotation) !== protectedFields(annotation))
      )
        throw new Error('Unlock the existing annotation before importing changes to it.');
      if (found)
        candidate.pages[found.pageIndex].annotations = candidate.pages[
          found.pageIndex
        ].annotations.filter((a) => a.id !== annotation.id);
      const incoming = found?.annotation.locked
        ? {
            ...structuredClone(found.annotation),
            replies: structuredClone(annotation.replies),
            status: annotation.status,
            resolved: annotation.resolved,
            modifiedAt: annotation.modifiedAt,
          }
        : structuredClone(annotation);
      if (found?.annotation.sourceAnnotationId)
        incoming.sourceAnnotationId = found.annotation.sourceAnnotationId;
      candidate.pages[group.pageIndex].annotations.push(incoming);
      locations.set(incoming.id, { pageIndex: group.pageIndex, annotation: incoming });
    }
  }
  validateDocument(candidate);
  return candidate;
}

function protectedFields(a) {
  const data = {
    kind: a.kind,
    point: a.point || (['note', 'text', 'stamp'].includes(a.kind) ? [0.1, 0.1] : null),
    points: a.points || null,
    paths: a.kind === 'ink' ? a.paths || [a.points] : null,
    quads: MARKUP_KINDS.has(a.kind) || a.kind === 'redact' ? annotationQuads(a) : null,
    callout: a.callout || null,
    size: a.size || 0.03,
    width: a.width ?? 0.003,
    sizeAxis: a.sizeAxis || 'width',
    rotation: a.rotation || 0,
    text: a.text || '',
    contents: a.contents || '',
    author: a.author || '',
    subject: a.subject || '',
    color: a.color || '#1a1a1a',
    fill: a.fill || null,
    opacity: a.opacity ?? (a.kind === 'highlight' ? 0.32 : 1),
    borderStyle: a.borderStyle || 'solid',
    align: a.align || 'left',
    startEnding: a.startEnding || 'none',
    endEnding: a.endEnding || (a.kind === 'arrow' ? 'open-arrow' : 'none'),
    hidden: !!a.hidden,
    locked: !!a.locked,
  };
  return JSON.stringify(data, (_key, value) =>
    typeof value === 'number' ? Math.round(value * 1e7) / 1e7 : value,
  );
}
