import { browserPixelBudget } from './processing-geometry.js';
export { MAX_IMAGE_PIXELS } from './processing-geometry.js';

/** View RGBA bytes without copying or detaching an existing image buffer. */
export function pixelBytes(pixels) {
  if (pixels instanceof Uint8Array) return pixels;
  if (ArrayBuffer.isView(pixels))
    return new Uint8Array(pixels.buffer, pixels.byteOffset, pixels.byteLength);
  return new Uint8Array(pixels);
}

export function makeCanvas(width, height) {
  const canvas = document.createElement('canvas');
  canvas.width = width;
  canvas.height = height;
  return canvas;
}
export function imageDataCanvas(image) {
  const canvas = makeCanvas(image.width, image.height);
  const pixels = pixelBytes(image.pixels);
  canvas
    .getContext('2d', { willReadFrequently: true })
    .putImageData(
      new ImageData(
        new Uint8ClampedArray(pixels.buffer, pixels.byteOffset, pixels.byteLength),
        image.width,
        image.height,
      ),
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
export async function decodeImage(
  blob,
  maxSide = 0,
  maxPixels = browserPixelBudget(),
  { preserveAlpha = false } = {},
) {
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
    if (!preserveAlpha) {
      context.fillStyle = '#fff';
      context.fillRect(0, 0, width, height);
    }
    context.imageSmoothingEnabled = width !== originalWidth || height !== originalHeight;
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
  if (!Number.isFinite(width) || width <= 0) throw new Error('Invalid thumbnail size.');
  const maxWidth = Math.max(1, Math.round(width));
  const maxHeight = Math.max(1, Math.round(width * 1.5));
  const scale = Math.min(maxWidth / image.width, maxHeight / image.height);
  const targetWidth = Math.max(1, Math.min(maxWidth, Math.round(image.width * scale)));
  const targetHeight = Math.max(1, Math.min(maxHeight, Math.round(image.height * scale)));
  const canvas = imageDataCanvas(image);
  let out;
  try {
    out = makeCanvas(targetWidth, targetHeight);
    const ctx = out.getContext('2d', { willReadFrequently: true });
    ctx.imageSmoothingQuality = 'high';
    ctx.drawImage(canvas, 0, 0, out.width, out.height);
    const data = ctx.getImageData(0, 0, out.width, out.height);
    return { width: out.width, height: out.height, pixels: data.data };
  } finally {
    canvas.width = canvas.height = 1;
    if (out) out.width = out.height = 1;
  }
}
