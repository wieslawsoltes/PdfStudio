import { DEFAULT_ADJUSTMENTS, clamp, validQuad } from './model.js';

/** Convert the reusable engine's normalized recipe into editor units. */
export function scanAdjustments(analysis, previous = DEFAULT_ADJUSTMENTS) {
  const recipe = analysis.recommended || {};
  return {
    ...DEFAULT_ADJUSTMENTS,
    deskew: previous.deskew || 0,
    lens: previous.lens || 0,
    preset: recipe.auto_levels ? 'auto' : 'original',
    shadow: clamp((recipe.illumination || 0) * 100, 0, 100),
    sharpen: clamp((recipe.sharpness || 0) * 100, 0, 100),
    localContrast: clamp((recipe.local_contrast || 0) * 100, 0, 100),
    whiteBalance: clamp((recipe.white_balance || 0) * 100, 0, 100),
  };
}

export function scanReport(analysis) {
  return {
    summary: String(analysis.summary || 'Scan analysis complete'),
    warnings: [...(analysis.warnings || [])],
    confidence: clamp(analysis.detection?.confidence, 0, 1),
    skewDegrees: Number(analysis.skew?.degrees) || 0,
    skewConfidence: clamp(analysis.skew?.confidence, 0, 1),
    shadowRange: clamp(analysis.quality?.shadow_range, 0, 1),
    paperBrightness: clamp(analysis.quality?.paper_brightness, 0, 255),
  };
}

export function detectedCrop(detection, width, height, minimumConfidence = 0.65) {
  const points = detection?.quad?.points?.map((p) => [
    clamp(p.x / Math.max(1, width - 1), 0, 1),
    clamp(p.y / Math.max(1, height - 1), 0, 1),
  ]);
  return detection?.confidence >= minimumConfidence && validQuad(points) ? points : null;
}

export function cropRatio(value) {
  return (
    { a4: 210 / 297, 'a4-landscape': 297 / 210, letter: 8.5 / 11, 'letter-landscape': 11 / 8.5 }[
      value
    ] || null
  );
}

/** Expand/contract a convex outline around its center, constrained to the source. */
export function cropMargin(points, amount) {
  if (!validQuad(points) || !Number.isFinite(Number(amount)))
    throw new Error('Choose a valid crop before adjusting its margin.');
  amount = clamp(amount, -0.2, 0.2);
  const center = points.reduce(([x, y], p) => [x + p[0] / 4, y + p[1] / 4], [0, 0]);
  const scale = 1 + amount * 2;
  const result = points.map(([x, y]) => [
    clamp(center[0] + (x - center[0]) * scale, 0, 1),
    clamp(center[1] + (y - center[1]) * scale, 0, 1),
  ]);
  if (!validQuad(result)) throw new Error('This margin would collapse or cross crop corners.');
  return result;
}

export function reliableSkew(value) {
  return (
    Number.isFinite(value?.degrees) &&
    Number.isFinite(value?.confidence) &&
    value.confidence >= 0.12 &&
    Math.abs(value.degrees) <= 12
  );
}
