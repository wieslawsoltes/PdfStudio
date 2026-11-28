import { browserPixelBudget } from './processing-geometry.js';
export { MAX_IMAGE_PIXELS } from './processing-geometry.js';
export function makeCanvas(width, height) {
  const canvas = document.createElement('canvas');
  canvas.width = width;
  canvas.height = height;
  return canvas;
}
export function imageDataCanvas(image) {
  const canvas = makeCanvas(image.width, image.height);
  canvas
    .getContext('2d')
    .putImageData(
      new ImageData(new Uint8ClampedArray(image.pixels), image.width, image.height),
      0,
      0,
    );
  return canvas;
}
export function canvasBlob(canvas, type = 'image/png', quality = 0.92) {
  return new Promise((resolve, reject) =>
    canvas.toBlob(
      (blob) => (blob ? resolve(blob) : reject(new Error('Image encoding failed.'))),
      type,
      quality,
    ),
  );
}
export async function decodeImage(blob, maxSide = 0, maxPixels = browserPixelBudget()) {
  if (!Number.isFinite(maxSide) || maxSide < 0 || !Number.isFinite(maxPixels) || maxPixels < 1)
    throw new Error('Invalid image processing budget.');
  let bitmap;
  try {
    bitmap = await createImageBitmap(blob, { imageOrientation: 'from-image' });
  } catch {
    const url = URL.createObjectURL(blob);
    try {
      bitmap = await new Promise((resolve, reject) => {
        const img = new Image();
        img.onload = () => resolve(img);
        img.onerror = () =>
          reject(
            new Error(
              'This image format cannot be decoded by this browser. Convert it to JPEG, PNG, or WebP.',
            ),
          );
        img.src = url;
      });
    } finally {
      URL.revokeObjectURL(url);
    }
  }
  let canvas;
  try {
    const originalWidth = bitmap.width,
      originalHeight = bitmap.height;
    if (!originalWidth || !originalHeight) throw new Error('Image is empty or damaged.');
    const scale = Math.min(
      1,
      maxSide ? maxSide / Math.max(originalWidth, originalHeight) : 1,
      Math.sqrt(maxPixels / (originalWidth * originalHeight)),
    );
    const width = Math.max(1, Math.floor(originalWidth * scale)),
      height = Math.max(1, Math.floor(originalHeight * scale));
    canvas = makeCanvas(width, height);
    const context = canvas.getContext('2d', { willReadFrequently: true });
    context.fillStyle = '#fff';
    context.fillRect(0, 0, width, height);
    context.imageSmoothingEnabled = true;
    context.imageSmoothingQuality = 'high';
    context.drawImage(bitmap, 0, 0, width, height);
    return {
      width,
      height,
      pixels: context.getImageData(0, 0, width, height).data,
      originalWidth,
      originalHeight,
    };
  } finally {
    bitmap.close?.();
    if (canvas) canvas.width = canvas.height = 1;
  }
}
export function thumbnail(image, width = 130) {
  const canvas = imageDataCanvas(image);
  let out;
  try {
    out = makeCanvas(width, Math.max(1, Math.round((image.height * width) / image.width)));
    const ctx = out.getContext('2d');
    ctx.imageSmoothingQuality = 'high';
    ctx.drawImage(canvas, 0, 0, out.width, out.height);
    const data = ctx.getImageData(0, 0, out.width, out.height);
    return { width: out.width, height: out.height, pixels: data.data };
  } finally {
    canvas.width = canvas.height = 1;
    if (out) out.width = out.height = 1;
  }
}
