import { clamp } from './model.js';
import { makeCanvas, imageDataCanvas } from './images.js';

const PAPER = {
  A3: [297, 420],
  A4: [210, 297],
  A5: [148, 210],
  Letter: [215.9, 279.4],
  Legal: [215.9, 355.6],
};
const mm = (value) => (value * 72) / 25.4;
export const MAX_EXPORT_PIXELS = 24_000_000;

/** Match-image paper preserves image physical size and adds requested margins. */
export function pageGeometry(width, height, options, physicalSize = null) {
  if (!Number.isFinite(width) || !Number.isFinite(height) || width <= 0 || height <= 0)
    throw new Error('Invalid export image dimensions.');
  if (!['portrait', 'landscape', 'auto'].includes(options.orientation))
    throw new Error('Invalid page orientation.');
  if (!Object.hasOwn(PAPER, options.paper) && options.paper !== 'original')
    throw new Error('Unsupported paper size.');
  if (
    !Number.isFinite(options.dpi) ||
    options.dpi < 72 ||
    options.dpi > 600 ||
    !Number.isFinite(options.margins) ||
    options.margins < 0 ||
    options.margins > 80
  )
    throw new Error('Invalid export resolution or margins.');
  const size = PAPER[options.paper],
    margin = mm(options.margins);
  let pageWidth, pageHeight;
  if (size) {
    [pageWidth, pageHeight] = size.map(mm);
    const landscape =
      options.orientation === 'landscape' || (options.orientation === 'auto' && width > height);
    if (landscape) [pageWidth, pageHeight] = [pageHeight, pageWidth];
  } else {
    const physical = physicalSize || [(width * 72) / options.dpi, (height * 72) / options.dpi];
    if (physical.some((v) => !Number.isFinite(v) || v <= 0))
      throw new Error('Invalid original page size.');
    [pageWidth, pageHeight] = physical.map((v) => v + 2 * margin);
  }
  if (pageWidth > 14400 || pageHeight > 14400)
    throw new Error(
      'PDF pages cannot exceed 200 inches. Choose a standard paper size or a higher DPI.',
    );
  if (pageWidth <= 2 * margin || pageHeight <= 2 * margin)
    throw new Error('Page margins leave no usable space.');
  const scale = Math.min((pageWidth - 2 * margin) / width, (pageHeight - 2 * margin) / height);
  const imageWidth = width * scale,
    imageHeight = height * scale;
  return {
    pageWidth,
    pageHeight,
    left: (pageWidth - imageWidth) / 2,
    bottom: (pageHeight - imageHeight) / 2,
    width: imageWidth,
    height: imageHeight,
  };
}

/** Bound output to selected physical DPI without inventing source pixels. */
export function exportRasterSize(width, height, geometry, dpi) {
  const scale = Math.min(
    1,
    (geometry.width * clamp(dpi, 72, 600)) / 72 / width,
    (geometry.height * clamp(dpi, 72, 600)) / 72 / height,
    Math.sqrt(MAX_EXPORT_PIXELS / (width * height)),
  );
  return {
    width: Math.max(1, Math.floor(width * scale)),
    height: Math.max(1, Math.floor(height * scale)),
  };
}

export function resizeRaster(image, width, height) {
  if (image.width === width && image.height === height) return image;
  const source = imageDataCanvas(image),
    canvas = makeCanvas(width, height);
  try {
    const ctx = canvas.getContext('2d');
    ctx.imageSmoothingEnabled = true;
    ctx.imageSmoothingQuality = 'high';
    ctx.drawImage(source, 0, 0, width, height);
    return { ...image, width, height, pixels: ctx.getImageData(0, 0, width, height).data };
  } finally {
    source.width = source.height = canvas.width = canvas.height = 1;
  }
}
