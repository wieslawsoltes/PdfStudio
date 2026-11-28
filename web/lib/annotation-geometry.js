import {
  annotationScale,
  annotationTextAxes,
  TEXT_KINDS,
  POINT_KINDS,
  MARKUP_KINDS,
  updateAnnotation,
} from './annotation-model.js';
const clamp = (value, min, max) => Math.max(min, Math.min(max, value));
let context;
function measure(text, size) {
  if (globalThis.document?.createElement) {
    context ||= document.createElement('canvas').getContext('2d');
    context.font = `${size}px 'DejaVu Sans', sans-serif`;
    return context.measureText(text).width;
  }
  return [...text].length * size * 0.6;
}
export function annotationQuads(annotation) {
  if (annotation.quads?.length) return annotation.quads;
  if (!annotation.points?.length) return [];
  const a = annotation.points[0],
    b = annotation.points.at(-1),
    x = Math.min(a[0], b[0]),
    y = Math.min(a[1], b[1]),
    r = Math.max(a[0], b[0]),
    bottom = Math.max(a[1], b[1]);
  return [
    [
      [x, y],
      [r, y],
      [r, bottom],
      [x, bottom],
    ],
  ];
}
export function annotationTextLayout(annotation, width, height, measureText = measure) {
  const basis = annotationScale(annotation, width, height),
    size = (annotation.size || 0.03) * basis,
    [cos, sin] = annotationTextAxes(annotation);
  let anchor = (annotation.point || [0.1, 0.1]).map((v, i) => v * (i ? height : width)),
    boxWidth = Infinity,
    boxHeight = Infinity,
    padding = 0;
  if (['text-box', 'callout'].includes(annotation.kind)) {
    const a = annotation.points[0],
      b = annotation.points.at(-1),
      left = Math.min(a[0], b[0]) * width,
      top = Math.min(a[1], b[1]) * height,
      right = Math.max(a[0], b[0]) * width,
      bottom = Math.max(a[1], b[1]) * height;
    anchor = [
      [left, top],
      [right, top],
      [right, bottom],
      [left, bottom],
    ][(annotation.rotation || 0) / 90];
    boxWidth = sin ? bottom - top : right - left;
    boxHeight = sin ? right - left : bottom - top;
    padding = Math.min(size * 0.25, boxWidth / 8, boxHeight / 8);
  }
  const lines = [];
  for (const paragraph of (annotation.text || '').split(/\r\n|\r|\n/)) {
    if (!Number.isFinite(boxWidth)) {
      lines.push(paragraph);
      continue;
    }
    let line = '';
    for (const word of paragraph.split(/(\s+)/u)) {
      if (line && measureText(line + word, size) > Math.max(1, boxWidth - padding * 2)) {
        lines.push(line.trimEnd());
        line = word.trimStart();
      } else line += word;
    }
    lines.push(line);
  }
  const lineWidths = lines.map((line) => measureText(line, size));
  const localWidth = Number.isFinite(boxWidth) ? boxWidth : Math.max(size * 0.25, ...lineWidths),
    localHeight = Number.isFinite(boxHeight)
      ? boxHeight
      : size * (1.2 * Math.max(1, lines.length) + 0.15);
  return {
    anchor,
    size,
    cos,
    sin,
    padding,
    width: localWidth,
    height: localHeight,
    lines: lines.map((text, i) => ({
      text,
      x:
        padding +
        (annotation.align === 'center'
          ? (localWidth - padding * 2 - lineWidths[i]) / 2
          : annotation.align === 'right'
            ? localWidth - padding * 2 - lineWidths[i]
            : 0),
      y: padding + size * (1 + i * 1.2),
    })),
  };
}
function framePoints(layout) {
  return [
    [0, 0],
    [layout.width, 0],
    [layout.width, layout.height],
    [0, layout.height],
  ].map(([x, y]) => [
    layout.anchor[0] + x * layout.cos - y * layout.sin,
    layout.anchor[1] + x * layout.sin + y * layout.cos,
  ]);
}
export function annotationBounds(annotation, width = 1000, height = 1000) {
  const basis = annotationScale(annotation, width, height),
    stroke = (annotation.width ?? 0.003) * basis;
  let points;
  if (TEXT_KINDS.has(annotation.kind)) {
    const layout = annotationTextLayout(annotation, width, height);
    if (annotation.kind === 'stamp') {
      layout.width += layout.size * 0.7;
      layout.height = layout.size * 1.6;
    }
    points = framePoints(layout);
  } else if (annotation.kind === 'note') {
    const [x, y] = annotation.point || [0.1, 0.1],
      side = (annotation.size || 0.03) * basis,
      [cos, sin] = annotationTextAxes(annotation);
    points = framePoints({ anchor: [x * width, y * height], width: side, height: side, cos, sin });
  } else
    points = (annotation.quads?.flat() || annotation.paths?.flat() || annotation.points || []).map(
      ([x, y]) => [x * width, y * height],
    );
  if (annotation.callout)
    points.push(...annotation.callout.map(([x, y]) => [x * width, y * height]));
  const endings =
    annotation.kind === 'arrow' ||
    annotation.kind === 'callout' ||
    (annotation.startEnding && annotation.startEnding !== 'none') ||
    (annotation.endEnding && annotation.endEnding !== 'none');
  const margin = ['redact', 'highlight'].includes(annotation.kind)
    ? 0
    : Math.max(
        stroke / 2,
        endings ? stroke * 5 : annotation.kind === 'squiggly' ? stroke * 1.5 : 0,
      );
  const xs = points.map((p) => p[0]),
    ys = points.map((p) => p[1]);
  const x = Math.min(...xs) - margin,
    y = Math.min(...ys) - margin,
    right = Math.max(...xs) + margin,
    bottom = Math.max(...ys) + margin;
  return [x / width, y / height, (right - x) / width, (bottom - y) / height];
}
function segmentDistance(point, a, b) {
  const dx = b[0] - a[0],
    dy = b[1] - a[1],
    den = dx * dx + dy * dy,
    t = den ? clamp(((point[0] - a[0]) * dx + (point[1] - a[1]) * dy) / den, 0, 1) : 0;
  return Math.hypot(point[0] - a[0] - t * dx, point[1] - a[1] - t * dy);
}
function polygonContains(point, points) {
  let inside = false;
  for (let i = 0, j = points.length - 1; i < points.length; j = i++) {
    const a = points[i],
      b = points[j];
    if (
      a[1] > point[1] !== b[1] > point[1] &&
      point[0] < ((b[0] - a[0]) * (point[1] - a[1])) / (b[1] - a[1]) + a[0]
    )
      inside = !inside;
  }
  return inside;
}
export function hitTestAnnotation(
  annotation,
  point,
  { width = 1000, height = 1000, tolerance = 6 } = {},
) {
  if (annotation.hidden) return false;
  const p = [point[0] * width, point[1] * height],
    bounds = annotationBounds(annotation, width, height),
    left = bounds[0] * width,
    top = bounds[1] * height,
    right = left + bounds[2] * width,
    bottom = top + bounds[3] * height;
  if (
    p[0] < left - tolerance ||
    p[0] > right + tolerance ||
    p[1] < top - tolerance ||
    p[1] > bottom + tolerance
  )
    return false;
  const points = (annotation.points || []).map(([x, y]) => [x * width, y * height]);
  if (annotation.kind === 'ink' && annotation.paths)
    return annotation.paths.some((path) =>
      path
        .slice(1)
        .some(
          (end, i) =>
            segmentDistance(
              p,
              [path[i][0] * width, path[i][1] * height],
              [end[0] * width, end[1] * height],
            ) <=
            tolerance +
              ((annotation.width ?? 0.003) * annotationScale(annotation, width, height)) / 2,
        ),
    );
  if (
    POINT_KINDS.has(annotation.kind) ||
    ['text-box', 'callout', 'redact'].includes(annotation.kind)
  )
    return true;
  if (MARKUP_KINDS.has(annotation.kind))
    return annotationQuads(annotation).some(
      (q) =>
        polygonContains(
          p,
          q.map(([x, y]) => [x * width, y * height]),
        ) ||
        q.some(
          (a, i) =>
            segmentDistance(
              p,
              [a[0] * width, a[1] * height],
              [q[(i + 1) % 4][0] * width, q[(i + 1) % 4][1] * height],
            ) <= tolerance,
        ),
    );
  if (annotation.kind === 'ellipse') {
    const a = points[0],
      b = points.at(-1),
      rx = Math.abs(a[0] - b[0]) / 2,
      ry = Math.abs(a[1] - b[1]) / 2,
      cx = (a[0] + b[0]) / 2,
      cy = (a[1] + b[1]) / 2,
      d = Math.hypot((p[0] - cx) / rx, (p[1] - cy) / ry);
    return annotation.fill
      ? d <= 1 + tolerance / Math.min(rx, ry)
      : Math.abs(d - 1) <= tolerance / Math.min(rx, ry);
  }
  if (annotation.kind === 'rectangle') {
    const a = points[0],
      b = points.at(-1);
    points.splice(
      0,
      points.length,
      [a[0], a[1]],
      [b[0], a[1]],
      [b[0], b[1]],
      [a[0], b[1]],
      [a[0], a[1]],
    );
    if (annotation.fill) return true;
  }
  if (annotation.kind === 'polygon') {
    if (annotation.fill && polygonContains(p, points)) return true;
    points.push(points[0]);
  }
  const radius =
    tolerance + ((annotation.width ?? 0.003) * annotationScale(annotation, width, height)) / 2;
  return points.slice(1).some((end, i) => segmentDistance(p, points[i], end) <= radius);
}
export function hitTestAnnotations(annotations, point, options) {
  for (let i = annotations.length - 1; i >= 0; i--)
    if (hitTestAnnotation(annotations[i], point, options)) return annotations[i];
  return null;
}
function mapGeometry(annotation, map) {
  const patch = {};
  if (annotation.point) patch.point = map(annotation.point);
  if (annotation.points) patch.points = annotation.points.map(map);
  if (annotation.quads) patch.quads = annotation.quads.map((q) => q.map(map));
  if (annotation.paths) patch.paths = annotation.paths.map((path) => path.map(map));
  if (annotation.callout) patch.callout = annotation.callout.map(map);
  return patch;
}
export function moveAnnotation(annotation, dx, dy, options = {}) {
  if (!Number.isFinite(dx) || !Number.isFinite(dy))
    throw new Error('Invalid annotation translation.');
  if (POINT_KINDS.has(annotation.kind) && !annotation.point)
    annotation = { ...annotation, point: [0.1, 0.1] };
  const all = [
    ...(annotation.point ? [annotation.point] : []),
    ...(annotation.points || []),
    ...(annotation.quads?.flat() || []),
    ...(annotation.paths?.flat() || []),
    ...(annotation.callout || []),
  ];
  dx = clamp(dx, -Math.min(...all.map((p) => p[0])), 1 - Math.max(...all.map((p) => p[0])));
  dy = clamp(dy, -Math.min(...all.map((p) => p[1])), 1 - Math.max(...all.map((p) => p[1])));
  return updateAnnotation(
    annotation,
    mapGeometry(annotation, ([x, y]) => [x + dx, y + dy]),
    options,
  );
}
export function resizeAnnotation(
  annotation,
  bounds,
  { width = 1000, height = 1000, ...options } = {},
) {
  if (
    !Array.isArray(bounds) ||
    bounds.length !== 4 ||
    bounds.some((v) => !Number.isFinite(v)) ||
    bounds[0] < 0 ||
    bounds[1] < 0 ||
    bounds[2] <= 0 ||
    bounds[3] <= 0 ||
    bounds[0] + bounds[2] > 1 ||
    bounds[1] + bounds[3] > 1
  )
    throw new Error('Invalid annotation resize bounds.');
  if (POINT_KINDS.has(annotation.kind) && !annotation.point)
    annotation = { ...annotation, point: [0.1, 0.1] };
  const old = annotationBounds(annotation, width, height),
    sx = bounds[2] / old[2],
    sy = bounds[3] / old[3];
  const patch = mapGeometry(annotation, ([x, y]) => [
    clamp(bounds[0] + (x - old[0]) * sx, 0, 1),
    clamp(bounds[1] + (y - old[1]) * sy, 0, 1),
  ]);
  if (TEXT_KINDS.has(annotation.kind) || annotation.kind === 'note')
    patch.size = Math.min(1, (annotation.size || 0.03) * Math.min(sx, sy));
  return updateAnnotation(annotation, patch, options);
}
export function rotateAnnotation(annotation, turns) {
  turns = ((turns % 4) + 4) % 4;
  if (!turns) return annotation;
  const rotate = ([x, y]) => {
    for (let i = 0; i < turns; i++) [x, y] = [1 - y, x];
    return [x, y];
  };
  const copy = structuredClone(annotation);
  Object.assign(copy, mapGeometry(copy, rotate));
  if (POINT_KINDS.has(copy.kind) && !copy.point) copy.point = rotate([0.1, 0.1]);
  if (turns % 2) {
    if (copy.sizeAxis === 'height') delete copy.sizeAxis;
    else copy.sizeAxis = 'height';
  }
  if (TEXT_KINDS.has(copy.kind) || copy.kind === 'note') {
    const angle = ((copy.rotation || 0) + turns * 90) % 360;
    if (angle) copy.rotation = angle;
    else delete copy.rotation;
  }
  return copy;
}
