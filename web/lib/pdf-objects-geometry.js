/** PDF content uses unrotated user space; the editor uses normalized displayed pages. */
const finite = (value) => Number.isFinite(value) && Math.abs(value) <= 1e9;

export function affine(value) {
  if (!Array.isArray(value) || value.length !== 6 || !value.every(finite))
    throw new Error('The object transformation must contain six finite numbers.');
  const determinant = value[0] * value[3] - value[1] * value[2];
  if (Math.abs(determinant) < 1e-12)
    throw new Error('The object transformation cannot collapse an object to a line.');
  return [...value];
}

/** A × B: apply B first, then A. */
export function multiply(A, B) {
  return [
    A[0] * B[0] + A[2] * B[1],
    A[1] * B[0] + A[3] * B[1],
    A[0] * B[2] + A[2] * B[3],
    A[1] * B[2] + A[3] * B[3],
    A[0] * B[4] + A[2] * B[5] + A[4],
    A[1] * B[4] + A[3] * B[5] + A[5],
  ];
}

export function inverse(value) {
  const [a, b, c, d, e, f] = affine(value),
    determinant = a * d - b * c;
  return [
    d / determinant,
    -b / determinant,
    -c / determinant,
    a / determinant,
    (c * f - d * e) / determinant,
    (b * e - a * f) / determinant,
  ];
}

export function point(matrix, [x, y]) {
  return [matrix[0] * x + matrix[2] * y + matrix[4], matrix[1] * x + matrix[3] * y + matrix[5]];
}

export function rect(value, { nonempty = true } = {}) {
  if (
    !Array.isArray(value) ||
    value.length !== 4 ||
    !value.every(finite) ||
    value[2] < 0 ||
    value[3] < 0 ||
    (nonempty && (value[2] <= 1e-12 || value[3] <= 1e-12))
  )
    throw new Error('The object bounds must have finite coordinates and positive dimensions.');
  return [...value];
}

export function transformRect(matrix, value) {
  const [x, y, width, height] = rect(value, { nonempty: false });
  const corners = [
    [x, y],
    [x + width, y],
    [x + width, y + height],
    [x, y + height],
  ].map((p) => point(matrix, p));
  const xs = corners.map((p) => p[0]),
    ys = corners.map((p) => p[1]);
  const left = Math.min(...xs),
    top = Math.min(...ys);
  return [left, top, Math.max(...xs) - left, Math.max(...ys) - top];
}

function fallbackViewport(info) {
  if (!info) throw new Error('Refresh PDF details before editing its objects.');
  const media = info.media_box,
    crop = info.crop_box || media;
  if (![media, crop].every((v) => Array.isArray(v) && v.length === 4 && v.every(finite)))
    throw new Error('The PDF page has no usable page geometry.');
  const l = Math.max(media[0], crop[0]),
    b = Math.max(media[1], crop[1]),
    r = Math.min(media[2], crop[2]),
    t = Math.min(media[3], crop[3]);
  const unit = info.user_unit || 1,
    rotation = (((info.rotation || 0) % 360) + 360) % 360;
  if (!(r > l && t > b && unit > 0 && finite(unit)) || ![0, 90, 180, 270].includes(rotation))
    throw new Error('The PDF page geometry is invalid.');
  const transforms = {
    0: [1, 0, 0, -1, -l, t],
    90: [0, 1, 1, 0, -b, -l],
    180: [-1, 0, 0, 1, r, -b],
    270: [0, -1, -1, 0, t, r],
  };
  return {
    width: (rotation % 180 ? t - b : r - l) * unit,
    height: (rotation % 180 ? r - l : t - b) * unit,
    transform: transforms[rotation].map((v) => v * unit),
  };
}

/** Reuse PDF.js's actual viewport to preserve CropBox origins, Rotate, and UserUnit. */
export function objectPageGeometry(page, info) {
  const viewport = page.pdfViewport || fallbackViewport(info);
  if (
    !(
      finite(viewport.width) &&
      viewport.width > 0 &&
      finite(viewport.height) &&
      viewport.height > 0
    )
  )
    throw new Error('The PDF viewport has invalid dimensions.');
  const base = multiply(
    [1 / viewport.width, 0, 0, 1 / viewport.height, 0, 0],
    affine(viewport.transform),
  );
  const rotation = (((page.rotation || 0) % 360) + 360) % 360;
  const turns = {
    0: [1, 0, 0, 1, 0, 0],
    90: [0, 1, -1, 0, 1, 0],
    180: [-1, 0, 0, -1, 1, 1],
    270: [0, -1, 1, 0, 0, 1],
  };
  if (!turns[rotation]) throw new Error('Unsupported displayed page rotation.');
  const pdfToView = multiply(turns[rotation], base);
  return {
    pdfToView,
    viewToPdf: inverse(pdfToView),
    width: rotation % 180 ? viewport.height : viewport.width,
    height: rotation % 180 ? viewport.width : viewport.height,
  };
}

export function pdfObjectBounds(object, geometry) {
  const bounds = object.bounds;
  if (!Array.isArray(bounds) || bounds.length !== 4 || !bounds.every(finite)) return null;
  if (bounds[2] < bounds[0] || bounds[3] < bounds[1]) return null;
  return transformRect(geometry.pdfToView, [
    bounds[0],
    bounds[1],
    bounds[2] - bounds[0],
    bounds[3] - bounds[1],
  ]);
}

/** Project paint metadata without flattening curves or decoding image pixels.
 * Path strokes retain their local metric and affine CTM: scaling a line width
 * by one scalar cannot represent a sheared or nonuniformly scaled PDF stroke.
 */
export function pdfObjectHit(object, geometry) {
  const hit = object.hit;
  if (!hit) return null;
  const result = {
    ...hit,
    quads: (hit.quads || []).map((quad) => quad.map((p) => point(geometry.pdfToView, p))),
    stroke: null,
    path: null,
  };
  let matrix = geometry.pdfToView;
  if (hit.stroke) {
    try {
      const local = inverse(hit.stroke.matrix);
      matrix = multiply(geometry.pdfToView, hit.stroke.matrix);
      result.stroke = { ...hit.stroke, matrix };
      result.path = projectSegments(object.path?.segments || [], local);
    } catch {
      // Singular paint CTMs have no reliable inverse stroke metric. Preserve a
      // conservative target and report its approximation instead of throwing
      // away inspection of every other object on the page.
      result.approximate = true;
      result.truncated = true;
    }
  } else if (object.path) {
    result.path = projectSegments(object.path.segments, geometry.pdfToView);
    matrix = [1, 0, 0, 1, 0, 0];
  }
  result.matrix = matrix;
  result.even_odd = object.path?.paint?.includes('even_odd') || false;
  return result;
}

function projectSegments(segments, matrix) {
  return segments.map((segment) => {
    const result = { ...segment };
    for (const key of ['to', 'control1', 'control2'])
      if (segment[key]) result[key] = point(matrix, segment[key]);
    return result;
  });
}

/** Keep the clip pool shared; every occurrence references a persistent chain. */
export function pdfObjectClips(clips, geometry) {
  return clips.map((clip) => ({
    parent: clip.parent,
    even_odd: !!clip.even_odd,
    segments: projectSegments(clip.segments || [], geometry.pdfToView),
  }));
}

export function unionBounds(objects) {
  const bounds = objects.map((object) => object.viewBounds).filter(Boolean);
  if (!bounds.length) return null;
  const x = Math.min(...bounds.map((b) => b[0])),
    y = Math.min(...bounds.map((b) => b[1]));
  return [
    x,
    y,
    Math.max(...bounds.map((b) => b[0] + b[2])) - x,
    Math.max(...bounds.map((b) => b[1] + b[3])) - y,
  ];
}

export function boundsTransform(from, to) {
  rect(from);
  rect(to);
  const sx = to[2] / from[2],
    sy = to[3] / from[3];
  return affine([sx, 0, 0, sy, to[0] - from[0] * sx, to[1] - from[1] * sy]);
}

export function viewDeltaToPdf(matrix, geometry) {
  return affine(multiply(geometry.viewToPdf, multiply(affine(matrix), geometry.pdfToView)));
}

/** Rotate clockwise in physical display points, preserving lengths on rectangular pages. */
export function rotationTransform(bounds, degrees, geometry) {
  rect(bounds);
  if (!finite(degrees)) throw new Error('Rotation must be a finite number of degrees.');
  const radians = (degrees * Math.PI) / 180,
    cos = Math.cos(radians),
    sin = Math.sin(radians);
  const a = cos,
    b = (sin * geometry.width) / geometry.height,
    c = (-sin * geometry.height) / geometry.width,
    d = cos;
  const x = bounds[0] + bounds[2] / 2,
    y = bounds[1] + bounds[3] / 2;
  return affine([a, b, c, d, x - a * x - c * y, y - b * x - d * y]);
}

export function flipTransform(bounds, axis) {
  rect(bounds);
  if (axis !== 'horizontal' && axis !== 'vertical') throw new Error('Unknown flip axis.');
  return axis === 'horizontal'
    ? [-1, 0, 0, 1, bounds[0] * 2 + bounds[2], 0]
    : [1, 0, 0, -1, 0, bounds[1] * 2 + bounds[3]];
}

export function approximatelyEqual(a, b, tolerance = 1e-7) {
  return (
    Array.isArray(a) &&
    Array.isArray(b) &&
    a.length === b.length &&
    a.every((v, i) => Math.abs(v - b[i]) <= tolerance * Math.max(1, Math.abs(v), Math.abs(b[i])))
  );
}

/** Center a newly inserted image upright within the visible, possibly rotated page. */
export function fittedImagePlacement(geometry, width, height) {
  if (!(finite(width) && finite(height) && width > 0 && height > 0))
    throw new Error('Invalid image dimensions.');
  const scale = Math.min((geometry.width * 0.6) / width, (geometry.height * 0.6) / height);
  const w = (width * scale) / geometry.width,
    h = (height * scale) / geometry.height;
  const viewBounds = [(1 - w) / 2, (1 - h) / 2, w, h];
  const bounds = transformRect(geometry.viewToPdf, viewBounds);
  const initial = [bounds[2], 0, 0, bounds[3], bounds[0], bounds[1]];
  const placed = multiply(geometry.viewToPdf, [w, 0, 0, -h, viewBounds[0], viewBounds[1] + h]);
  return {
    rect: [bounds[0], bounds[1], bounds[0] + bounds[2], bounds[1] + bounds[3]],
    transform: affine(multiply(placed, inverse(initial))),
  };
}
