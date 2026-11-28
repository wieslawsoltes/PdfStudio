import {
  validateAnnotations,
  annotationScale,
  annotationTextAxes,
  TEXT_KINDS,
  MARKUP_KINDS,
} from './annotation-model.js';
import { annotationTextLayout, annotationQuads } from './annotation-geometry.js';
export * from './annotation-model.js';
export * from './annotation-geometry.js';

/** Opaque whole-pixel masks are applied last, independently of overlay opacity. */
export function burnRedactions(image, annotations) {
  const masks = annotations.filter((a) => a.kind === 'redact');
  if (!masks.length) return image;
  validateAnnotations(masks);
  const { width, height } = image;
  if (
    !Number.isInteger(width) ||
    !Number.isInteger(height) ||
    width < 1 ||
    height < 1 ||
    image.pixels?.length !== width * height * 4
  )
    throw new Error('Invalid redaction image.');
  const pixels = new Uint8ClampedArray(image.pixels);
  for (const a of masks)
    for (const quad of annotationQuads(a)) {
      const x0 = Math.max(0, Math.floor(Math.min(...quad.map((p) => p[0])) * width)),
        y0 = Math.max(0, Math.floor(Math.min(...quad.map((p) => p[1])) * height));
      const x1 = Math.min(width, Math.ceil(Math.max(...quad.map((p) => p[0])) * width)),
        y1 = Math.min(height, Math.ceil(Math.max(...quad.map((p) => p[1])) * height));
      for (let y = y0; y < y1; y++)
        for (let x = x0; x < x1; x++) {
          const offset = (y * width + x) * 4;
          pixels[offset] = pixels[offset + 1] = pixels[offset + 2] = 0;
          pixels[offset + 3] = 255;
        }
    }
  return { ...image, pixels };
}
function path(context, points, close = false) {
  context.beginPath();
  context.moveTo(...points[0]);
  for (const p of points.slice(1)) context.lineTo(...p);
  if (close) context.closePath();
}
function ending(context, end, previous, type, width) {
  if (!type || type === 'none') return;
  const dx = previous[0] - end[0],
    dy = previous[1] - end[1],
    length = Math.hypot(dx, dy);
  if (!length) return;
  const ux = dx / length,
    uy = dy / length,
    s = width * 4,
    left = [end[0] + ux * s - uy * s * 0.45, end[1] + uy * s + ux * s * 0.45],
    right = [end[0] + ux * s + uy * s * 0.45, end[1] + uy * s - ux * s * 0.45];
  context.save();
  context.setLineDash([]);
  context.fillStyle = context.strokeStyle;
  if (type === 'circle') {
    context.beginPath();
    context.arc(...end, s * 0.35, 0, Math.PI * 2);
    context.fill();
  } else if (type === 'square')
    context.fillRect(end[0] - s * 0.35, end[1] - s * 0.35, s * 0.7, s * 0.7);
  else if (type === 'diamond') {
    path(
      context,
      [
        [end[0], end[1] - s * 0.5],
        [end[0] + s * 0.5, end[1]],
        [end[0], end[1] + s * 0.5],
        [end[0] - s * 0.5, end[1]],
      ],
      true,
    );
    context.fill();
  } else {
    path(context, [left, end, right], type === 'closed-arrow');
    if (type === 'closed-arrow') context.fill();
    else context.stroke();
  }
  context.restore();
}
export function drawCanvasAnnotation(context, a, width, height) {
  if (a.hidden || a.kind === 'redact') return;
  const basis = annotationScale(a, width, height),
    lineWidth = Math.max(0.1, (a.width ?? 0.003) * basis),
    points = (a.points || []).map(([x, y]) => [x * width, y * height]);
  context.save();
  try {
    context.strokeStyle = a.color || '#1a1a1a';
    context.fillStyle = a.fill || a.color || '#1a1a1a';
    context.lineWidth = lineWidth;
    context.lineJoin = 'round';
    context.lineCap = 'round';
    context.globalAlpha = a.opacity ?? (a.kind === 'highlight' ? 0.32 : 1);
    if (a.borderStyle === 'dashed') context.setLineDash([lineWidth * 3, lineWidth * 2]);
    if (MARKUP_KINDS.has(a.kind)) {
      if (a.kind === 'highlight') {
        context.globalCompositeOperation = 'multiply';
        context.fillStyle = a.color || '#ffd43b';
      }
      for (const q of annotationQuads(a).map((quad) =>
        quad.map(([x, y]) => [x * width, y * height]),
      )) {
        if (a.kind === 'highlight') {
          path(context, q, true);
          context.fill();
          continue;
        }
        let start = q[3],
          end = q[2];
        if (a.kind === 'strikeout') {
          start = [(q[0][0] + q[3][0]) / 2, (q[0][1] + q[3][1]) / 2];
          end = [(q[1][0] + q[2][0]) / 2, (q[1][1] + q[2][1]) / 2];
        }
        if (a.kind === 'squiggly') {
          const dx = end[0] - start[0],
            dy = end[1] - start[1],
            distance = Math.hypot(dx, dy),
            steps = Math.min(
              10000,
              Math.max(2, Math.ceil(distance / Math.max(basis * 0.001, lineWidth * 2))),
            ),
            wave = [];
          for (let i = 0; i <= steps; i++) {
            const offset = i === 0 || i === steps ? 0 : (i % 2 ? 1 : -1) * lineWidth;
            wave.push([
              start[0] + (dx * i) / steps - (dy / (distance || 1)) * offset,
              start[1] + (dy * i) / steps + (dx / (distance || 1)) * offset,
            ]);
          }
          path(context, wave);
        } else path(context, [start, end]);
        context.stroke();
      }
    } else if (a.kind === 'note') {
      const [x, y] = a.point || [0.1, 0.1],
        size = (a.size || 0.03) * basis,
        [cos, sin] = annotationTextAxes(a);
      context.transform(cos, sin, -sin, cos, x * width, y * height);
      context.fillStyle = a.fill || '#fff2ad';
      context.fillRect(0, 0, size, size);
      context.strokeRect(0, 0, size, size);
      path(context, [
        [size * 0.25, size * 0.35],
        [size * 0.75, size * 0.35],
      ]);
      context.stroke();
      path(context, [
        [size * 0.25, size * 0.6],
        [size * 0.6, size * 0.6],
      ]);
      context.stroke();
    } else if (TEXT_KINDS.has(a.kind)) {
      if (a.kind === 'callout' && a.callout) {
        const leader = a.callout.map(([x, y]) => [x * width, y * height]);
        path(context, leader);
        context.stroke();
        ending(context, leader[0], leader[1], a.startEnding || 'open-arrow', lineWidth);
      }
      const layout = annotationTextLayout(a, width, height);
      context.transform(layout.cos, layout.sin, -layout.sin, layout.cos, ...layout.anchor);
      if (a.kind === 'stamp') {
        const w = layout.width + layout.size * 0.7,
          h = layout.size * 1.6;
        if (a.fill) {
          context.fillStyle = a.fill;
          context.fillRect(0, 0, w, h);
        }
        if (a.borderStyle !== 'none') context.strokeRect(0, 0, w, h);
        layout.lines = [
          { text: a.text || 'APPROVED', x: layout.size * 0.35, y: layout.size * 1.15 },
        ];
      } else if (a.kind !== 'text') {
        if (a.fill) {
          context.fillStyle = a.fill;
          context.fillRect(0, 0, layout.width, layout.height);
        }
        if (a.borderStyle !== 'none') context.strokeRect(0, 0, layout.width, layout.height);
        context.beginPath();
        context.rect(0, 0, layout.width, layout.height);
        context.clip();
      }
      context.fillStyle = a.color || '#1a1a1a';
      context.font = `${layout.size}px 'DejaVu Sans', sans-serif`;
      context.textBaseline = 'alphabetic';
      for (const line of layout.lines) context.fillText(line.text, line.x, line.y);
    } else if (['rectangle', 'ellipse'].includes(a.kind)) {
      const first = points[0],
        last = points.at(-1),
        x = Math.min(first[0], last[0]),
        y = Math.min(first[1], last[1]),
        w = Math.abs(first[0] - last[0]),
        h = Math.abs(first[1] - last[1]);
      context.beginPath();
      if (a.kind === 'ellipse')
        context.ellipse(x + w / 2, y + h / 2, w / 2, h / 2, 0, 0, Math.PI * 2);
      else context.rect(x, y, w, h);
      if (a.fill) {
        context.fillStyle = a.fill;
        context.fill();
      }
      if (a.borderStyle !== 'none') context.stroke();
    } else if (a.kind === 'ink' && a.paths) {
      for (const stroke of a.paths) {
        path(
          context,
          stroke.map(([x, y]) => [x * width, y * height]),
        );
        context.stroke();
      }
    } else {
      path(context, points, a.kind === 'polygon');
      if (a.kind === 'polygon' && a.fill) {
        context.fillStyle = a.fill;
        context.fill();
      }
      if (a.borderStyle !== 'none') context.stroke();
      if (['line', 'arrow', 'polyline'].includes(a.kind)) {
        ending(context, points[0], points[1], a.startEnding, lineWidth);
        ending(
          context,
          points.at(-1),
          points.at(-2),
          a.endEnding || (a.kind === 'arrow' ? 'open-arrow' : 'none'),
          lineWidth,
        );
      }
    }
  } finally {
    context.restore();
  }
}
export function paintAnnotations(image, annotations) {
  validateAnnotations(annotations);
  if (!annotations.length) return image;
  if (!annotations.some((a) => a.kind !== 'redact' && !a.hidden))
    return burnRedactions(image, annotations);
  const canvas = document.createElement('canvas');
  canvas.width = image.width;
  canvas.height = image.height;
  try {
    const context = canvas.getContext('2d');
    context.putImageData(
      new ImageData(new Uint8ClampedArray(image.pixels), image.width, image.height),
      0,
      0,
    );
    for (const a of annotations) drawCanvasAnnotation(context, a, image.width, image.height);
    return burnRedactions(
      { ...image, pixels: context.getImageData(0, 0, canvas.width, canvas.height).data },
      annotations,
    );
  } finally {
    canvas.width = canvas.height = 1;
  }
}
export function hasRedactions(page) {
  return page.annotations?.some((a) => a.kind === 'redact') || false;
}
