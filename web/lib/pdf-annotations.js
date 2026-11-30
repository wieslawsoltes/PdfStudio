import {
  PDFName,
  PDFString,
  PDFHexString,
  PDFDict,
  PDFArray,
  PDFRef,
  PDFPage,
  rgb,
  degrees,
  pushGraphicsState,
  popGraphicsState,
  setLineWidth,
  setStrokingColor,
  setFillingColor,
  setLineCap,
  LineCapStyle,
  setLineJoin,
  LineJoinStyle,
  setDashPattern,
  setGraphicsState,
  moveTo,
  lineTo,
  closePath,
  stroke,
  fill,
  fillAndStroke,
  clip,
  endPath,
} from 'pdf-lib';
import {
  validateAnnotations,
  normalizeAnnotation,
  annotationScale,
  TEXT_KINDS,
  MARKUP_KINDS,
} from './annotation-model.js';
import { annotationBounds, annotationTextLayout, annotationQuads } from './annotation-geometry.js';
import {
  annotationSourceIdentity,
  annotationIdentityResolver,
  legacyAnnotationIdentities,
} from './pdf-annotation-identities.js';

const SUBTYPES = {
  note: 'Text',
  text: 'FreeText',
  'text-box': 'FreeText',
  callout: 'FreeText',
  ink: 'Ink',
  line: 'Line',
  arrow: 'Line',
  rectangle: 'Square',
  ellipse: 'Circle',
  polygon: 'Polygon',
  polyline: 'PolyLine',
  highlight: 'Highlight',
  underline: 'Underline',
  strikeout: 'StrikeOut',
  squiggly: 'Squiggly',
  stamp: 'Stamp',
  redact: 'Redact',
};
const KINDS = {
  Text: 'note',
  FreeText: 'text-box',
  Ink: 'ink',
  Line: 'line',
  Square: 'rectangle',
  Circle: 'ellipse',
  Polygon: 'polygon',
  PolyLine: 'polyline',
  Highlight: 'highlight',
  Underline: 'underline',
  StrikeOut: 'strikeout',
  Squiggly: 'squiggly',
  Stamp: 'stamp',
  Redact: 'redact',
};
const ENDINGS = {
  none: 'None',
  'open-arrow': 'OpenArrow',
  'closed-arrow': 'ClosedArrow',
  circle: 'Circle',
  square: 'Square',
  diamond: 'Diamond',
};
const STATUS = {
  none: 'None',
  accepted: 'Accepted',
  rejected: 'Rejected',
  cancelled: 'Cancelled',
  completed: 'Completed',
};
const COLOR = /^#[0-9a-f]{6}$/i;
const number = (value, fallback = 0) => (Number.isFinite(value) ? value : fallback);
const clamp = (v, min = 0, max = 1) => Math.max(min, Math.min(max, v));
const name = (dict, key) => dict.get(PDFName.of(key))?.decodeText?.() || '';
const string = (dict, key) => dict.get(PDFName.of(key))?.decodeText?.() || '';
const numeric = (dict, key, fallback = 0) =>
  number(dict.get(PDFName.of(key))?.asNumber?.(), fallback);
const values = (array) =>
  array instanceof PDFArray ? array.asArray().map((value) => value.asNumber?.()) : [];
function color(hex) {
  const n = Number.parseInt(COLOR.test(hex || '') ? hex.slice(1) : '1a1a1a', 16);
  return rgb((n >> 16) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255);
}
const colorArray = (hex) => {
  const c = color(hex);
  return [c.red, c.green, c.blue];
};
function colorHex(components) {
  if (!components?.length) return '#1a1a1a';
  const rgb =
    components.length === 1
      ? [components[0], components[0], components[0]]
      : components.length === 4
        ? components.slice(0, 3).map((c) => 1 - Math.min(1, c + components[3]))
        : components.slice(0, 3);
  return (
    '#' +
    rgb
      .map((c) =>
        Math.round(clamp(c) * 255)
          .toString(16)
          .padStart(2, '0'),
      )
      .join('')
  );
}
function defaultAppearanceColor(value) {
  let result;
  for (const match of value.matchAll(/((?:[-+]?(?:\d+\.?\d*|\.\d+)\s+){1,4})(rg|g|k)\b/g)) {
    const components = match[1].trim().split(/\s+/).map(Number);
    if (components.length === { rg: 3, g: 1, k: 4 }[match[2]]) result = colorHex(components);
  }
  return result;
}
export function pdfDate(value) {
  return `D:${new Date(value || Date.now()).toISOString().replace(/[-:]/g, '').slice(0, 15).replace('T', '')}Z`;
}
export function isoPdfDate(value) {
  if (!value) return undefined;
  const match =
    /^(?:D:)?(\d{4})(\d{2})?(\d{2})?(\d{2})?(\d{2})?(\d{2})?(Z|[+-])?(\d{2})?'?(\d{2})?'?$/.exec(
      value,
    );
  if (!match) return Number.isFinite(Date.parse(value)) ? new Date(value).toISOString() : undefined;
  const [
    ,
    year,
    month = '01',
    day = '01',
    hour = '00',
    minute = '00',
    second = '00',
    zone = 'Z',
    zh = '00',
    zm = '00',
  ] = match;
  const stamp = `${year}-${month}-${day}T${hour}:${minute}:${second}${zone === 'Z' ? 'Z' : `${zone}${zh}:${zm}`}`;
  return Number.isFinite(Date.parse(stamp)) ? new Date(stamp).toISOString() : undefined;
}
export function pdfPosition(g, [x, y]) {
  return [g.left + x * g.width, g.bottom + (1 - y) * g.height];
}
export function annotationPdfRect(annotation, g) {
  const b = annotationBounds(annotation, g.width, g.height),
    left = g.left + clamp(b[0]) * g.width,
    right = g.left + clamp(b[0] + b[2]) * g.width,
    bottom = g.bottom + (1 - clamp(b[1] + b[3])) * g.height,
    top = g.bottom + (1 - clamp(b[1])) * g.height;
  return [left, bottom, right, top];
}
function graphics(page, opacity, blend) {
  return page.node.newExtGState(
    'GS',
    page.doc.context.obj({
      Type: 'ExtGState',
      ca: opacity,
      CA: opacity,
      ...(blend ? { BM: blend } : {}),
    }),
  );
}
function vectorPath(
  page,
  points,
  {
    closed = false,
    fillColor = null,
    strokeColor = '#1a1a1a',
    width = 1,
    opacity = 1,
    blend = null,
    dashed = false,
  } = {},
) {
  if (!points.length || (!fillColor && !strokeColor)) return;
  const ops = [
    pushGraphicsState(),
    setGraphicsState(graphics(page, opacity, blend)),
    setLineCap(LineCapStyle.Round),
    setLineJoin(LineJoinStyle.Round),
    setLineWidth(Math.max(0.01, width)),
  ];
  if (strokeColor) ops.push(setStrokingColor(color(strokeColor)));
  if (fillColor) ops.push(setFillingColor(color(fillColor)));
  if (dashed) ops.push(setDashPattern([width * 3, width * 2], 0));
  ops.push(moveTo(...points[0]), ...points.slice(1).map((p) => lineTo(...p)));
  if (closed) ops.push(closePath());
  ops.push(
    fillColor && strokeColor ? fillAndStroke() : fillColor ? fill() : stroke(),
    popGraphicsState(),
  );
  page.pushOperators(...ops);
}
function lineEnding(page, end, previous, type, style) {
  if (!type || type === 'none') return;
  const dx = previous[0] - end[0],
    dy = previous[1] - end[1],
    d = Math.hypot(dx, dy);
  if (!d) return;
  const ux = dx / d,
    uy = dy / d,
    s = style.width * 4,
    left = [end[0] + ux * s - uy * s * 0.45, end[1] + uy * s + ux * s * 0.45],
    right = [end[0] + ux * s + uy * s * 0.45, end[1] + uy * s - ux * s * 0.45];
  if (type === 'circle') {
    page.drawEllipse({
      x: end[0],
      y: end[1],
      xScale: s * 0.35,
      yScale: s * 0.35,
      color: color(style.strokeColor),
      opacity: style.opacity,
    });
    return;
  }
  if (type === 'square') {
    page.drawRectangle({
      x: end[0] - s * 0.35,
      y: end[1] - s * 0.35,
      width: s * 0.7,
      height: s * 0.7,
      color: color(style.strokeColor),
      opacity: style.opacity,
    });
    return;
  }
  const points =
    type === 'diamond'
      ? [
          [end[0], end[1] - s * 0.5],
          [end[0] + s * 0.5, end[1]],
          [end[0], end[1] + s * 0.5],
          [end[0] - s * 0.5, end[1]],
        ]
      : [left, end, right];
  vectorPath(page, points, {
    ...style,
    dashed: false,
    closed: type !== 'open-arrow',
    fillColor: type === 'open-arrow' ? null : style.strokeColor,
  });
}
export function drawPdfAnnotation(page, a, g, font) {
  if (a.hidden || a.kind === 'redact') return;
  const basis = annotationScale(a, g.width, g.height),
    width = Math.max(0.01, (a.width ?? 0.003) * basis),
    opacity = a.opacity ?? (a.kind === 'highlight' ? 0.32 : 1),
    style = {
      strokeColor: a.color || '#1a1a1a',
      width,
      opacity,
      dashed: a.borderStyle === 'dashed',
    };
  const points = (a.points || []).map((p) => pdfPosition(g, p));
  if (MARKUP_KINDS.has(a.kind)) {
    for (const q of annotationQuads(a).map((quad) => quad.map((p) => pdfPosition(g, p)))) {
      if (a.kind === 'highlight') {
        vectorPath(page, q, {
          closed: true,
          fillColor: a.color || '#ffd43b',
          strokeColor: null,
          opacity,
          blend: 'Multiply',
        });
        continue;
      }
      let start = q[3],
        end = q[2];
      if (a.kind === 'strikeout') {
        start = [(q[0][0] + q[3][0]) / 2, (q[0][1] + q[3][1]) / 2];
        end = [(q[1][0] + q[2][0]) / 2, (q[1][1] + q[2][1]) / 2];
      }
      let path = [start, end];
      if (a.kind === 'squiggly') {
        const dx = end[0] - start[0],
          dy = end[1] - start[1],
          distance = Math.hypot(dx, dy),
          steps = Math.min(
            10000,
            Math.max(2, Math.ceil(distance / Math.max(basis * 0.001, width * 2))),
          );
        path = [];
        for (let i = 0; i <= steps; i++) {
          const offset = i === 0 || i === steps ? 0 : (i % 2 ? 1 : -1) * width;
          path.push([
            start[0] + (dx * i) / steps + (dy / (distance || 1)) * offset,
            start[1] + (dy * i) / steps - (dx / (distance || 1)) * offset,
          ]);
        }
      }
      vectorPath(page, path, style);
    }
  } else if (a.kind === 'note') {
    const p = pdfPosition(g, a.point || [0.1, 0.1]),
      side = (a.size || 0.03) * basis,
      angle = ((a.rotation || 0) * Math.PI) / 180,
      cos = Math.cos(angle),
      sin = Math.sin(angle),
      at = ([x, y]) => [p[0] + x * cos - y * sin, p[1] - x * sin - y * cos];
    vectorPath(
      page,
      [
        [0, 0],
        [side, 0],
        [side, side],
        [0, side],
      ].map(at),
      { ...style, closed: true, fillColor: a.fill || '#fff2ad' },
    );
    vectorPath(
      page,
      [
        [side * 0.25, side * 0.35],
        [side * 0.75, side * 0.35],
      ].map(at),
      style,
    );
    vectorPath(
      page,
      [
        [side * 0.25, side * 0.6],
        [side * 0.6, side * 0.6],
      ].map(at),
      style,
    );
  } else if (TEXT_KINDS.has(a.kind)) {
    if (a.kind === 'callout' && a.callout) {
      const leader = a.callout.map((p) => pdfPosition(g, p));
      vectorPath(page, leader, style);
      lineEnding(page, leader[0], leader[1], a.startEnding || 'open-arrow', style);
    }
    const layout = annotationTextLayout(a, g.width, g.height, (line, size) =>
        font.widthOfTextAtSize(line, size),
      ),
      anchor = [g.left + layout.anchor[0], g.bottom + g.height - layout.anchor[1]],
      at = ([x, y]) => [
        anchor[0] + x * layout.cos - y * layout.sin,
        anchor[1] - x * layout.sin - y * layout.cos,
      ];
    if (a.kind === 'stamp') {
      layout.width += layout.size * 0.7;
      layout.height = layout.size * 1.6;
      layout.lines = [{ text: a.text || 'APPROVED', x: layout.size * 0.35, y: layout.size * 1.15 }];
    }
    if (a.kind !== 'text')
      vectorPath(
        page,
        [
          [0, 0],
          [layout.width, 0],
          [layout.width, layout.height],
          [0, layout.height],
        ].map(at),
        {
          ...style,
          closed: true,
          fillColor: a.fill || null,
          strokeColor: a.borderStyle === 'none' ? null : style.strokeColor,
        },
      );
    const clipped = a.kind === 'text-box' || a.kind === 'callout';
    if (clipped) {
      const corners = [
        [0, 0],
        [layout.width, 0],
        [layout.width, layout.height],
        [0, layout.height],
      ].map(at);
      page.pushOperators(
        pushGraphicsState(),
        moveTo(...corners[0]),
        ...corners.slice(1).map((p) => lineTo(...p)),
        closePath(),
        clip(),
        endPath(),
      );
    }
    for (const line of layout.lines) {
      if (line.y > layout.height && a.kind !== 'text') continue;
      const p = at([line.x, line.y]);
      page.drawText(line.text, {
        x: p[0],
        y: p[1],
        font,
        size: layout.size,
        color: color(a.color),
        rotate: degrees(-(a.rotation || 0)),
        opacity,
      });
    }
    if (clipped) page.pushOperators(popGraphicsState());
  } else if (a.kind === 'ellipse') {
    const first = points[0],
      last = points.at(-1);
    page.drawEllipse({
      x: (first[0] + last[0]) / 2,
      y: (first[1] + last[1]) / 2,
      xScale: Math.abs(first[0] - last[0]) / 2,
      yScale: Math.abs(first[1] - last[1]) / 2,
      ...(a.fill ? { color: color(a.fill) } : {}),
      ...(a.borderStyle !== 'none' ? { borderColor: color(a.color), borderWidth: width } : {}),
      opacity,
      borderOpacity: opacity,
    });
  } else if (a.kind === 'ink' && a.paths) {
    for (const path of a.paths)
      vectorPath(
        page,
        path.map((point) => pdfPosition(g, point)),
        style,
      );
  } else {
    if (a.kind === 'rectangle') {
      const first = points[0],
        last = points.at(-1);
      points.splice(
        0,
        points.length,
        [first[0], first[1]],
        [last[0], first[1]],
        [last[0], last[1]],
        [first[0], last[1]],
      );
    }
    vectorPath(page, points, {
      ...style,
      closed: ['polygon', 'rectangle'].includes(a.kind),
      fillColor: a.fill || null,
      strokeColor: a.borderStyle === 'none' ? null : style.strokeColor,
    });
    if (['line', 'arrow', 'polyline'].includes(a.kind)) {
      lineEnding(page, points[0], points[1], a.startEnding, style);
      lineEnding(
        page,
        points.at(-1),
        points.at(-2),
        a.endEnding || (a.kind === 'arrow' ? 'open-arrow' : 'none'),
        style,
      );
    }
  }
}
export function drawPdfAnnotations(page, annotations, g, font) {
  page.pushOperators(
    pushGraphicsState(),
    moveTo(g.left, g.bottom),
    lineTo(g.left + g.width, g.bottom),
    lineTo(g.left + g.width, g.bottom + g.height),
    lineTo(g.left, g.bottom + g.height),
    closePath(),
    clip(),
    endPath(),
  );
  for (const annotation of annotations) drawPdfAnnotation(page, annotation, g, font);
  page.pushOperators(popGraphicsState());
}

async function appearance(pdf, annotation, g, font, rect) {
  if (rect[2] <= rect[0] || rect[3] <= rect[1]) return null;
  // A detached page is a vector drawing surface; only its Form XObject remains.
  const surface = PDFPage.create(pdf);
  surface.pushOperators(pushGraphicsState(), popGraphicsState());
  surface.setSize(
    Math.max(1, g.pageWidth || g.left + g.width),
    Math.max(1, g.pageHeight || g.bottom + g.height),
  );
  drawPdfAnnotation(surface, { ...annotation, hidden: false }, g, font);
  const embedded = await pdf.embedPage(surface, {
    left: rect[0],
    bottom: rect[1],
    right: rect[2],
    top: rect[3],
  });
  await embedded.embed();
  for (const ref of surface.node.Contents()?.asArray?.() || [])
    if (ref instanceof PDFRef) pdf.context.delete(ref);
  pdf.context.delete(surface.ref);
  return embedded.ref;
}
function nativeGeometry(a, g, rect) {
  return {
    version: 1,
    kind: a.kind,
    rect,
    rotation: a.rotation || 0,
    fontSize: (a.size || 0.03) * annotationScale(a, g.width, g.height),
    lineWidth: (a.width ?? 0.003) * annotationScale(a, g.width, g.height),
    ...(a.point ? { anchor: pdfPosition(g, a.point) } : {}),
    ...(['text-box', 'callout', 'rectangle', 'ellipse'].includes(a.kind)
      ? { box: a.points.map((p) => pdfPosition(g, p)) }
      : {}),
    ...(a.kind === 'text' ? { anchor: pdfPosition(g, a.point || [0.1, 0.1]) } : {}),
  };
}
export async function writeNativeAnnotations(page, annotations, g, font) {
  validateAnnotations(annotations);
  const pdf = page.doc,
    existing = page.node.Annots(),
    refs = existing ? existing.asArray().slice() : [],
    parents = new Map();
  // Existing pages may already use /DejaVu (or any other friendly font name)
  // in their content streams. A unique resource key avoids replacing that
  // font while still giving FreeText default appearances a resolvable font.
  let fontKey;
  if (annotations.some((annotation) => SUBTYPES[annotation.kind] === 'FreeText')) {
    if (!font) throw new Error('A Unicode font is required for PDF text annotations.');
    // Resource dictionaries can be inherited or shared by several pages. Add a
    // page-local font entry without normalizing (and wrapping) source Contents.
    const resources = page.node.Resources()?.clone(pdf.context) || pdf.context.obj({});
    const fonts =
      resources.lookupMaybe(PDFName.of('Font'), PDFDict)?.clone(pdf.context) || pdf.context.obj({});
    fontKey = fonts.uniqueKey('PdfStudioReviewFont');
    fonts.set(fontKey, font.ref);
    resources.set(PDFName.of('Font'), fonts);
    page.node.set(PDFName.of('Resources'), resources);
  }
  for (const source of annotations) {
    if (source.kind === 'redact')
      throw new Error('Redactions must be applied to pixels before PDF annotation export.');
    const a = normalizeAnnotation(source),
      rect = annotationPdfRect(a, g),
      basis = annotationScale(a, g.width, g.height),
      subtype = SUBTYPES[a.kind],
      flags = 4 | (a.locked ? 128 : 0) | (a.hidden ? 2 : 0);
    const data = {
      Type: 'Annot',
      Subtype: subtype,
      Rect: rect,
      NM: PDFHexString.fromText(a.id),
      T: PDFHexString.fromText(a.author || ''),
      Subj: PDFHexString.fromText(a.subject || ''),
      Contents: PDFHexString.fromText(
        TEXT_KINDS.has(a.kind) ? a.text || a.contents || '' : a.contents || '',
      ),
      CreationDate: PDFString.of(pdfDate(a.createdAt)),
      M: PDFString.of(pdfDate(a.modifiedAt)),
      F: flags,
      C: colorArray(a.color || '#1a1a1a'),
      CA: a.opacity ?? (a.kind === 'highlight' ? 0.32 : 1),
      BS: {
        Type: 'Border',
        W: a.borderStyle === 'none' || a.kind === 'text' ? 0 : (a.width ?? 0.003) * basis,
        S: a.borderStyle === 'dashed' ? 'D' : 'S',
        ...(a.borderStyle === 'dashed' ? { D: [3, 2] } : {}),
      },
      P: page.ref,
      PdfStudioGeometry: PDFHexString.fromText(JSON.stringify(nativeGeometry(a, g, rect))),
      PdfStudioComment: PDFHexString.fromText(a.contents || ''),
      PdfStudioResolved: !!a.resolved,
    };
    if (a.fill) data.IC = colorArray(a.fill);
    if (subtype === 'Text') data.Name = 'Comment';
    if (subtype === 'FreeText') {
      data.DA = PDFString.of(
        `${fontKey.toString()} ${((a.size || 0.03) * basis).toFixed(5)} Tf ${colorArray(a.color).join(' ')} rg`,
      );
      data.Q = { left: 0, center: 1, right: 2 }[a.align || 'left'];
      data.Rotate = (360 - (a.rotation || 0)) % 360;
      if (a.points?.length) {
        const box = [pdfPosition(g, a.points[0]), pdfPosition(g, a.points.at(-1))];
        data.RD = [
          Math.max(0, Math.min(box[0][0], box[1][0]) - rect[0]),
          Math.max(0, Math.min(box[0][1], box[1][1]) - rect[1]),
          Math.max(0, rect[2] - Math.max(box[0][0], box[1][0])),
          Math.max(0, rect[3] - Math.max(box[0][1], box[1][1])),
        ];
      }
      if (a.kind === 'callout') {
        data.IT = 'FreeTextCallout';
        data.CL = (a.callout || []).flatMap((p) => pdfPosition(g, p));
        data.LE = ENDINGS[a.startEnding || 'open-arrow'];
      }
    }
    if (subtype === 'Stamp')
      data.Name = (a.text || 'APPROVED').replace(/[^a-z0-9]/gi, '') || 'Draft';
    if (subtype === 'Line') {
      data.L = [...pdfPosition(g, a.points[0]), ...pdfPosition(g, a.points.at(-1))];
      data.LE = [
        ENDINGS[a.startEnding || 'none'],
        ENDINGS[a.endEnding || (a.kind === 'arrow' ? 'open-arrow' : 'none')],
      ];
    }
    if (['Polygon', 'PolyLine'].includes(subtype)) {
      data.Vertices = a.points.flatMap((p) => pdfPosition(g, p));
      data.LE = [ENDINGS[a.startEnding || 'none'], ENDINGS[a.endEnding || 'none']];
    }
    if (subtype === 'Ink')
      data.InkList = (a.paths || [a.points]).map((path) => path.flatMap((p) => pdfPosition(g, p)));
    if (MARKUP_KINDS.has(a.kind))
      data.QuadPoints = annotationQuads(a).flatMap((q) =>
        [q[0], q[1], q[3], q[2]].flatMap((p) => pdfPosition(g, p)),
      );
    const ap = await appearance(pdf, a, g, font, rect);
    if (ap) data.AP = { N: ap };
    const ref = pdf.context.register(pdf.context.obj(data));
    refs.push(ref);
    parents.set(a.id, ref);
    for (const reply of a.replies || []) {
      const parent = parents.get(reply.inReplyTo) || ref;
      const replyRef = pdf.context.register(
        pdf.context.obj({
          Type: 'Annot',
          Subtype: 'Text',
          Rect: [rect[0], rect[3], rect[0], rect[3]],
          NM: PDFHexString.fromText(reply.id),
          T: PDFHexString.fromText(reply.author || ''),
          Contents: PDFHexString.fromText(reply.contents || ''),
          CreationDate: PDFString.of(pdfDate(reply.createdAt)),
          M: PDFString.of(pdfDate(reply.modifiedAt)),
          F: 4,
          IRT: parent,
          RT: 'R',
          P: page.ref,
        }),
      );
      parents.set(reply.id, replyRef);
      refs.push(replyRef);
    }
    if (a.status !== 'none' || a.resolved) {
      const state = a.status !== 'none' ? STATUS[a.status] : 'Completed';
      refs.push(
        pdf.context.register(
          pdf.context.obj({
            Type: 'Annot',
            Subtype: 'Text',
            Rect: [rect[0], rect[3], rect[0], rect[3]],
            NM: PDFHexString.fromText(`${a.id}:review`),
            T: PDFHexString.fromText(a.author || ''),
            Contents: PDFHexString.fromText(''),
            M: PDFString.of(pdfDate(a.modifiedAt)),
            IRT: ref,
            RT: 'R',
            State: PDFString.of(state),
            StateModel: PDFString.of('Review'),
            F: 4,
            P: page.ref,
          }),
        ),
      );
    }
  }
  if (refs.length) page.node.set(PDFName.of('Annots'), pdf.context.obj(refs));
}

export function stripManagedAnnotations(page, ids = []) {
  if (!ids?.length) return;
  const array = page.node.Annots();
  if (!array) return;
  const aliases = legacyAnnotationIdentities(array.asArray(), ids),
    selected = new Set(ids.map((id) => aliases.get(id) || id)),
    names = new Set(
      ids.filter(
        (id) =>
          !/^direct:\d+$/.test(id) && !/^\d+ \d+ R$/.test(id) && !id.trimStart().startsWith('<<'),
      ),
    );
  for (let i = array.size() - 1; i >= 0; i--) {
    const raw = array.get(i),
      dict = page.doc.context.lookup(raw);
    if (
      selected.has(annotationSourceIdentity(raw, i)) ||
      (dict instanceof PDFDict && names.has(string(dict, 'NM')))
    )
      array.remove(i);
  }
}
function lookup(dict, key) {
  try {
    return dict.lookupMaybe(PDFName.of(key), PDFDict);
  } catch {
    return undefined;
  }
}
function nums(dict, key) {
  try {
    return values(dict.lookupMaybe(PDFName.of(key), PDFArray));
  } catch {
    return [];
  }
}
function splitPairs(points) {
  const out = [];
  for (let i = 0; i + 1 < points.length; i += 2) out.push([points[i], points[i + 1]]);
  return out;
}
function ownGeometry(dict, rect) {
  try {
    const raw = string(dict, 'PdfStudioGeometry');
    if (raw.length > 16384) return null;
    const data = JSON.parse(raw);
    return data.version === 1 &&
      data.rect?.length === 4 &&
      data.rect.every((v, i) => Number.isFinite(v) && Math.abs(v - rect[i]) < 1e-6)
      ? data
      : null;
  } catch {
    return null;
  }
}
/** Import supported native annotations; unsupported records remain in the source. */
export function isEditableNativeAnnotationSubtype(subtype) {
  return Object.hasOwn(KINDS, subtype);
}

export function readNativeAnnotations(page, viewport) {
  const array = page.node.Annots(),
    annotations = [],
    importedIds = [],
    warnings = [],
    byReference = new Map(),
    replies = [];
  if (!array) return { annotations, importedIds, warnings };
  const sourceIdentity = annotationIdentityResolver(array.asArray());
  const usedIdentities = new Set();
  const identity = (candidate, reference) => {
    let value = candidate;
    if (
      !value ||
      value.length > 200 ||
      /[\u0000-\u001f\u007f]/u.test(value) ||
      usedIdentities.has(value)
    ) {
      value = reference.startsWith('direct:') ? `pdf:${page.ref}:${reference}` : `pdf:${reference}`;
      // Legacy direct dictionary identities contained line breaks. Portable
      // logical IDs remain compact even when reading such an older baseline.
      if (value.length > 200 || /[\u0000-\u001f\u007f]/u.test(value))
        value = `pdf:${page.ref}:annotation:${usedIdentities.size}`;
      const base = value;
      let suffix = 0;
      while (usedIdentities.has(value)) value = `${base}:${++suffix}`;
    }
    usedIdentities.add(value);
    return value;
  };
  const scale = Math.hypot(viewport.transform[0], viewport.transform[1]),
    toPoint = (p) => {
      const q = viewport.convertToViewportPoint(...p);
      return [clamp(q[0] / viewport.width), clamp(q[1] / viewport.height)];
    };
  for (let index = 0; index < array.size(); index++) {
    const ref = array.get(index),
      dict = page.doc.context.lookup(ref);
    if (!(dict instanceof PDFDict)) continue;
    const subtype = name(dict, 'Subtype'),
      kind = KINDS[subtype],
      refId = annotationSourceIdentity(ref, index);
    if (!kind) continue;
    const parent = dict.get(PDFName.of('IRT'));
    if (parent) {
      replies.push({ refId, parent: sourceIdentity(parent), dict });
      continue;
    }
    try {
      const rect = nums(dict, 'Rect');
      if (rect.length !== 4 || rect.some((v) => !Number.isFinite(v)))
        throw new Error('invalid bounds');
      const corners = [
          [rect[0], rect[1]],
          [rect[2], rect[1]],
          [rect[2], rect[3]],
          [rect[0], rect[3]],
        ].map(toPoint),
        xs = corners.map((p) => p[0]),
        ys = corners.map((p) => p[1]),
        bounds = [
          [Math.min(...xs), Math.min(...ys)],
          [Math.max(...xs), Math.max(...ys)],
        ];
      const geometry = ownGeometry(dict, rect),
        border = lookup(dict, 'BS'),
        oldBorder = nums(dict, 'Border'),
        borderWidth = border
          ? numeric(border, 'W', 1)
          : number(oldBorder[2], geometry?.lineWidth ?? 1),
        flags = numeric(dict, 'F'),
        rawId = identity(string(dict, 'NM'), refId);
      if (subtype === 'Stamp' && !geometry && lookup(dict, 'AP'))
        throw new Error('custom stamp artwork is preserved in the original PDF');
      const a = {
        id: rawId,
        kind: geometry?.kind && SUBTYPES[geometry.kind] === subtype ? geometry.kind : kind,
        author: string(dict, 'T'),
        subject: string(dict, 'Subj'),
        contents: TEXT_KINDS.has(kind)
          ? string(dict, 'PdfStudioComment') || string(dict, 'Contents')
          : string(dict, 'Contents'),
        createdAt: isoPdfDate(string(dict, 'CreationDate')),
        modifiedAt: isoPdfDate(string(dict, 'M')),
        color: colorHex(nums(dict, 'C')),
        fill: nums(dict, 'IC').length ? colorHex(nums(dict, 'IC')) : null,
        opacity: numeric(dict, 'CA', 1),
        width: (borderWidth * scale) / viewport.width,
        borderStyle:
          borderWidth === 0 ? 'none' : border && name(border, 'S') === 'D' ? 'dashed' : 'solid',
        locked: !!(flags & 128),
        hidden: !!(flags & 2),
        resolved: dict.get(PDFName.of('PdfStudioResolved'))?.asBoolean?.() || false,
        sourceAnnotationId: refId,
        replies: [],
      };
      if (!a.createdAt) delete a.createdAt;
      if (!a.modifiedAt) delete a.modifiedAt;
      if (['note', 'text', 'stamp'].includes(a.kind))
        a.point = geometry?.anchor ? toPoint(geometry.anchor) : bounds[0];
      else a.points = geometry?.box ? geometry.box.map(toPoint) : bounds;
      if (TEXT_KINDS.has(a.kind) || a.kind === 'note') {
        const fontSize =
          Number(/(?:^|\s)([\d.]+)\s+Tf\b/.exec(string(dict, 'DA'))?.[1]) ||
          geometry?.fontSize ||
          12;
        a.size = Math.min(1, (fontSize * scale) / viewport.width);
        a.rotation =
          ((dict.has(PDFName.of('Rotate'))
            ? (((360 - numeric(dict, 'Rotate')) % 360) + 360) % 360
            : geometry?.rotation || 0) +
            (viewport.rotation || 0)) %
          360;
        a.text = string(dict, 'Contents');
        a.align = ['left', 'center', 'right'][numeric(dict, 'Q')] || 'left';
        if (subtype === 'FreeText') a.color = defaultAppearanceColor(string(dict, 'DA')) || a.color;
      }
      if (a.kind === 'stamp') a.text = string(dict, 'Contents') || name(dict, 'Name') || 'STAMP';
      if (['Line', 'PolyLine'].includes(subtype)) {
        if (subtype === 'Line') a.points = splitPairs(nums(dict, 'L')).map(toPoint);
        const le = dict
          .lookupMaybe(PDFName.of('LE'), PDFArray)
          ?.asArray()
          .map((v) => v.decodeText?.());
        a.startEnding = Object.keys(ENDINGS).find((key) => ENDINGS[key] === le?.[0]) || 'none';
        a.endEnding = Object.keys(ENDINGS).find((key) => ENDINGS[key] === le?.[1]) || 'none';
        if (subtype === 'Line' && (a.endEnding !== 'none' || a.startEnding !== 'none'))
          a.kind = 'arrow';
      }
      if (['Polygon', 'PolyLine'].includes(subtype))
        a.points = splitPairs(nums(dict, 'Vertices')).map(toPoint);
      if (subtype === 'Ink') {
        const paths =
          dict
            .lookupMaybe(PDFName.of('InkList'), PDFArray)
            ?.asArray()
            .map((v) => splitPairs(values(v)).map(toPoint)) || [];
        if (!paths.length) throw new Error('ink annotation has no paths');
        a.points = paths[0];
        if (paths.length > 1) a.paths = paths;
      }
      if (MARKUP_KINDS.has(a.kind) || a.kind === 'redact') {
        const raw = nums(dict, 'QuadPoints');
        if (raw.length) {
          a.quads = [];
          for (let i = 0; i + 7 < raw.length; i += 8) {
            const q = splitPairs(raw.slice(i, i + 8)).map(toPoint);
            a.quads.push([q[0], q[1], q[3], q[2]]);
          }
        }
      }
      if (
        a.kind === 'callout' ||
        (subtype === 'FreeText' && name(dict, 'IT') === 'FreeTextCallout')
      ) {
        a.kind = 'callout';
        a.callout = splitPairs(nums(dict, 'CL')).map(toPoint);
      }
      const normalized = normalizeAnnotation(a);
      annotations.push(normalized);
      byReference.set(refId, normalized);
      importedIds.push(refId);
    } catch (error) {
      warnings.push(`${subtype} annotation retained in source: ${error.message}`);
    }
  }
  let pending = replies;
  for (let pass = 0; pending.length && pass < replies.length + 1; pass++) {
    const next = [];
    for (const reply of pending) {
      const parent = byReference.get(reply.parent);
      if (!parent) {
        next.push(reply);
        continue;
      }
      const state = string(reply.dict, 'State');
      if (state) {
        const stateModel = string(reply.dict, 'StateModel');
        if ((stateModel && stateModel !== 'Review') || !Object.values(STATUS).includes(state))
          continue;
        parent.status = Object.keys(STATUS).find((key) => STATUS[key] === state) || 'none';
        if (state === 'Completed') parent.resolved = true;
      } else {
        const id = identity(string(reply.dict, 'NM'), reply.refId),
          parentReply = parent.replies.find((value) => value.sourceAnnotationId === reply.parent);
        parent.replies.push({
          id,
          author: string(reply.dict, 'T'),
          contents: string(reply.dict, 'Contents'),
          createdAt: isoPdfDate(string(reply.dict, 'CreationDate')) || parent.createdAt,
          modifiedAt: isoPdfDate(string(reply.dict, 'M')) || parent.modifiedAt,
          inReplyTo: parentReply?.id || parent.id,
          sourceAnnotationId: reply.refId,
        });
      }
      byReference.set(reply.refId, parent);
      importedIds.push(reply.refId);
    }
    if (next.length === pending.length) break;
    pending = next;
  }
  validateAnnotations(annotations);
  return { annotations, importedIds, warnings };
}
