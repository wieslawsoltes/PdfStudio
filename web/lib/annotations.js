const KINDS = new Set(['text', 'ink', 'line', 'highlight', 'rectangle', 'redact']);
const normalized = (p) =>
  Array.isArray(p) && p.length === 2 && p.every((v) => Number.isFinite(v) && v >= 0 && v <= 1);

/** Validate imported overlays before drawing, particularly destructive redactions. */
export function validateAnnotations(annotations) {
  if (!Array.isArray(annotations) || annotations.length > 10000)
    throw new Error('Invalid page annotations.');
  for (const a of annotations) {
    if (!a || !KINDS.has(a.kind)) throw new Error('Unsupported annotation type.');
    if (a.color != null && !/^#[0-9a-f]{6}$/i.test(a.color))
      throw new Error('Invalid annotation color.');
    if (a.sizeAxis != null && !['width', 'height'].includes(a.sizeAxis))
      throw new Error('Invalid annotation sizing axis.');
    if (a.rotation != null && (![0, 90, 180, 270].includes(a.rotation) || a.kind !== 'text'))
      throw new Error('Invalid annotation text rotation.');
    if (a.width != null && (!Number.isFinite(a.width) || a.width <= 0 || a.width > 1))
      throw new Error('Invalid annotation width.');
    if (a.kind === 'text') {
      if (
        !normalized(a.point || [0.1, 0.1]) ||
        typeof (a.text ?? '') !== 'string' ||
        (a.text?.length || 0) > 100000
      )
        throw new Error('Invalid text annotation.');
      if (a.size != null && (!Number.isFinite(a.size) || a.size <= 0 || a.size > 1))
        throw new Error('Invalid annotation font size.');
    } else {
      if (
        !Array.isArray(a.points) ||
        a.points.length < 2 ||
        a.points.length > 20000 ||
        !a.points.every(normalized)
      )
        throw new Error('Invalid annotation coordinates.');
      if (['highlight', 'rectangle', 'redact'].includes(a.kind)) {
        const [first, last] = [a.points[0], a.points.at(-1)];
        if (first[0] === last[0] || first[1] === last[1])
          throw new Error('A rectangular annotation must cover a nonempty area.');
      }
    }
  }
  return annotations;
}

/** Legacy overlays use width. Swapping the basis on odd turns preserves lengths. */
export function annotationScale(annotation, width, height) {
  return annotation.sizeAxis === 'height' ? height : width;
}

/** Clockwise text axes in a coordinate system with downward-positive y. */
export function annotationTextAxes(annotation) {
  return [
    [1, 0],
    [0, 1],
    [-1, 0],
    [0, -1],
  ][(annotation.rotation || 0) / 90];
}

/** Overwrite whole pixels without antialiasing, expanding fractional edges outwards. */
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
  for (const a of masks) {
    const first = a.points[0],
      last = a.points.at(-1);
    const x0 = Math.max(0, Math.floor(Math.min(first[0], last[0]) * width));
    const y0 = Math.max(0, Math.floor(Math.min(first[1], last[1]) * height));
    const x1 = Math.min(width, Math.ceil(Math.max(first[0], last[0]) * width));
    const y1 = Math.min(height, Math.ceil(Math.max(first[1], last[1]) * height));
    for (let y = y0; y < y1; y++)
      for (let x = x0; x < x1; x++) {
        const offset = (y * width + x) * 4;
        pixels[offset] = pixels[offset + 1] = pixels[offset + 2] = 0;
        pixels[offset + 3] = 255;
      }
  }
  return { ...image, pixels };
}

export function paintAnnotations(image, annotations) {
  validateAnnotations(annotations);
  if (!annotations.length) return image;
  const visible = annotations.filter((a) => a.kind !== 'redact');
  if (!visible.length) return burnRedactions(image, annotations);
  const canvas = document.createElement('canvas');
  canvas.width = image.width;
  canvas.height = image.height;
  try {
    const ctx = canvas.getContext('2d');
    ctx.putImageData(
      new ImageData(new Uint8ClampedArray(image.pixels), image.width, image.height),
      0,
      0,
    );
    for (const a of visible) {
      const basis = annotationScale(a, image.width, image.height);
      ctx.save();
      ctx.strokeStyle = a.color || '#1a1a1a';
      ctx.fillStyle = a.color || '#1a1a1a';
      ctx.lineWidth = (a.width || 0.003) * basis;
      ctx.lineJoin = 'round';
      ctx.lineCap = 'round';
      const points = (a.points || []).map(([x, y]) => [x * image.width, y * image.height]);
      if (a.kind === 'text') {
        const size = (a.size || 0.03) * basis,
          [cos, sin] = annotationTextAxes(a),
          [x, y] = a.point || [0.1, 0.1];
        ctx.font = `${size}px 'DejaVu Sans', sans-serif`;
        ctx.textBaseline = 'alphabetic';
        // The same local alphabetic baseline (one em below the anchor) is used
        // in PDF output. Transform the whole local frame, including line advance.
        ctx.transform(cos, sin, -sin, cos, x * image.width, y * image.height);
        for (const [i, line] of (a.text || '').split(/\r\n|\r|\n/).entries())
          ctx.fillText(line, 0, size * (1 + i * 1.2));
      } else if (['highlight', 'rectangle'].includes(a.kind)) {
        const x = Math.min(points[0][0], points.at(-1)[0]),
          y = Math.min(points[0][1], points.at(-1)[1]),
          w = Math.abs(points[0][0] - points.at(-1)[0]),
          h = Math.abs(points[0][1] - points.at(-1)[1]);
        if (a.kind === 'highlight') {
          ctx.globalAlpha = 0.32;
          ctx.fillStyle = '#ffd43b';
          ctx.globalCompositeOperation = 'multiply';
          ctx.fillRect(x, y, w, h);
        } else ctx.strokeRect(x, y, w, h);
      } else {
        ctx.beginPath();
        ctx.moveTo(...points[0]);
        for (const p of points.slice(1)) ctx.lineTo(...p);
        ctx.stroke();
      }
      ctx.restore();
    }
    // Redactions are always last, even when later-created text/ink overlaps them.
    return burnRedactions(
      { ...image, pixels: ctx.getImageData(0, 0, canvas.width, canvas.height).data },
      annotations,
    );
  } finally {
    canvas.width = canvas.height = 1;
  }
}
export function hasRedactions(page) {
  return page.annotations?.some((a) => a.kind === 'redact') || false;
}
