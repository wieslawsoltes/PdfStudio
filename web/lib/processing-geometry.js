/** Browser raster limits, shared by decoding and transformed-output planning. */
export const MAX_IMAGE_PIXELS = 24_000_000;
export const CONSTRAINED_IMAGE_PIXELS = 12_000_000;
const MAX_CORE_DIMENSION = 32_768;

export function browserPixelBudget() {
  const memory = globalThis.navigator?.deviceMemory;
  const coarse =
    typeof globalThis.matchMedia === 'function' &&
    globalThis.matchMedia('(pointer: coarse)').matches;
  return (memory > 0 && memory <= 4) || coarse ? CONSTRAINED_IMAGE_PIXELS : MAX_IMAGE_PIXELS;
}

/** Match Quad::natural_size: distances between pixel centers, rounded, plus one. */
export function naturalQuadSize(quad) {
  const p = quad.points,
    distance = (a, b) => Math.hypot(a.x - b.x, a.y - b.y);
  return [
    Math.round(Math.max(distance(p[0], p[1]), distance(p[3], p[2]))) + 1,
    Math.round(Math.max(distance(p[0], p[3]), distance(p[1], p[2]))) + 1,
  ];
}

/** Match the imaging core's quarter turns followed by expanded fine rotation. */
export function rotatedSize(width, height, quarters = 0, degrees = 0) {
  if (quarters % 2) [width, height] = [height, width];
  if (Math.abs(degrees) <= 0.01) return [width, height];
  const angle = ((degrees % 360) + 360) % 360,
    nearest = Math.round(angle / 90);
  if (Math.abs(angle - nearest * 90) < 1e-9) return nearest % 2 ? [height, width] : [width, height];
  const radians = (angle * Math.PI) / 180,
    sin = Math.abs(Math.sin(radians)),
    cos = Math.abs(Math.cos(radians));
  return [
    Math.ceil((width - 1) * cos + (height - 1) * sin) + 1,
    Math.ceil((width - 1) * sin + (height - 1) * cos) + 1,
  ];
}

/** Dimensions for the editor's crop/aspect/rotation recipe, before pixel work. */
export function pipelineDimensions(settings, width, height) {
  const intermediate =
    settings.output_size || (settings.quad ? naturalQuadSize(settings.quad) : [width, height]);
  return {
    intermediate: [...intermediate],
    output: rotatedSize(
      ...intermediate,
      settings.rotation_quarters || 0,
      settings.rotation_degrees || 0,
    ),
  };
}

/**
 * Cap both the rectified raster and its expanded rotation, preserving source
 * corner coordinates. A no-crop recipe uses the core's area-aware resize path;
 * a crop uses its existing homography with fewer destination samples.
 */
export function budgetPipeline(settings, width, height, maxPixels = browserPixelBudget()) {
  if (!Number.isSafeInteger(maxPixels) || maxPixels < 4 || maxPixels > 40_000_000)
    throw new Error('Invalid image processing budget.');
  const { intermediate, output } = pipelineDimensions(settings, width, height);
  if ([...intermediate, ...output].some((value) => !Number.isSafeInteger(value) || value < 1))
    throw new Error('Invalid processing dimensions.');
  const within = (size) =>
    size[0] <= MAX_CORE_DIMENSION &&
    size[1] <= MAX_CORE_DIMENSION &&
    size[0] * size[1] <= maxPixels;
  if (within(intermediate) && within(output)) return settings;
  const minimum = settings.quad ? 2 : 1;
  const scaled = (factor) =>
    intermediate.map((value) => Math.max(minimum, Math.floor((value - 1) * factor) + 1));
  const fits = (size) =>
    within(size) &&
    within(rotatedSize(...size, settings.rotation_quarters || 0, settings.rotation_degrees || 0));
  let low = 0,
    high = 1,
    best = scaled(0);
  if (!fits(best))
    throw new Error('The image processing budget is too small for this transformation.');
  // Rounded extents have steps. Search the monotonic integer result rather than
  // relying on a square-root estimate that can exceed the limit after rounding.
  for (let i = 0; i < 40; i++) {
    const middle = (low + high) / 2,
      size = scaled(middle);
    if (fits(size)) {
      low = middle;
      best = size;
    } else high = middle;
  }
  return { ...settings, output_size: best };
}
