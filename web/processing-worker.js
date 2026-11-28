import init, {
  analyze,
  detect,
  process_image,
  skew,
  PdfComposer,
} from './engine/pdf_studio_wasm.js';

const ready = init();
const composers = new Map();
let nextComposerId = 1;
const MAX_CONCURRENT_EXPORTS = 2;

function composerFor(id) {
  const composer = composers.get(id);
  if (!composer) throw new Error('PDF export session does not exist or has finished.');
  return composer;
}

function pageIdentifier(value) {
  if (typeof value === 'number' && (!Number.isSafeInteger(value) || value < 1)) {
    throw new Error('PDF page id must be a positive safe integer, bigint, or integer string.');
  }
  if (!['number', 'bigint', 'string'].includes(typeof value) || !/^\d+$/.test(String(value))) {
    throw new Error('PDF page id must be a positive integer.');
  }
  const id = BigInt(value);
  if (id < 1n || id > 0xffffffffffffffffn) throw new Error('PDF page id is outside the u64 range.');
  return id;
}

function asJson(value) {
  return typeof value === 'string' ? value : JSON.stringify(value);
}

self.onmessage = async ({ data }) => {
  const { id, operation, pixels, width, height, settings = {} } = data;
  try {
    await ready;
    if (operation === 'ready') {
      self.postMessage({ id, result: true });
      return;
    }

    // PDF sessions keep binary pixels outside JSON. Call pdf-abort when a host
    // cancels export; terminating the worker also releases the whole instance.
    if (operation === 'pdf-begin') {
      if (composers.size >= MAX_CONCURRENT_EXPORTS)
        throw new Error('Finish or cancel an existing PDF export first.');
      const composer = PdfComposer.begin(asJson(data.document), asJson(data.options || {}));
      const composerId = nextComposerId++;
      composers.set(composerId, composer);
      self.postMessage({ id, result: { composerId, totalPages: composer.totalPages } });
      return;
    }
    if (operation === 'pdf-abort') {
      const composer = composerFor(data.composerId);
      composers.delete(data.composerId);
      composer.free();
      self.postMessage({ id, result: true });
      return;
    }
    if (operation === 'pdf-push-rgba' || operation === 'pdf-push-jpeg') {
      const composer = composerFor(data.composerId);
      const pageId = pageIdentifier(data.pageId);
      if (operation === 'pdf-push-rgba')
        composer.pushRgba(pageId, new Uint8Array(pixels), width, height);
      else composer.pushJpeg(pageId, new Uint8Array(data.bytes), width, height);
      self.postMessage({
        id,
        result: { suppliedPages: composer.suppliedPages, retainedBytes: composer.retainedBytes },
      });
      return;
    }
    if (operation === 'pdf-finish') {
      const composer = composerFor(data.composerId);
      const bytes = composer.finish();
      composers.delete(data.composerId);
      composer.free();
      self.postMessage({ id, result: { bytes } }, [bytes.buffer]);
      return;
    }

    const input = new Uint8Array(pixels);
    if (operation === 'analyze') {
      self.postMessage({
        id,
        result: JSON.parse(analyze(input, width, height, JSON.stringify(settings))),
      });
      return;
    }
    if (operation === 'detect') {
      self.postMessage({
        id,
        result: JSON.parse(detect(input, width, height, JSON.stringify(settings))),
      });
      return;
    }
    if (operation === 'skew') {
      self.postMessage({ id, result: JSON.parse(skew(input, width, height, 15)) });
      return;
    }
    if (operation !== 'process') throw new Error(`Unknown image operation: ${operation}`);
    const output = process_image(input, width, height, JSON.stringify(settings));
    try {
      const result = { width: output.width, height: output.height, pixels: output.take_pixels() };
      self.postMessage({ id, result }, [result.pixels.buffer]);
    } finally {
      output.free();
    }
  } catch (error) {
    self.postMessage({ id, error: String(error?.message || error) });
  }
};
