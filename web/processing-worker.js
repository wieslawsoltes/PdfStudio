import init, {
  analyze,
  detect,
  process_image,
  skew,
  PdfComposer,
  PdfEditorSession,
  PdfSigningSession,
} from './engine/pdf_studio_wasm.js';

const ready = init();
const composers = new Map();
const signatures = new Map();
let nextSignatureId = 1;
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
    if (operation === 'signature-prepare') {
      if (signatures.size >= 2)
        throw new Error('Finish or cancel an existing signing reservation first.');
      const session = new PdfSigningSession(new Uint8Array(data.bytes), asJson(data.options || {}));
      const signatureId = nextSignatureId++;
      try {
        const digest = session.digest(),
          preparedBytes = session.preparedBytes();
        const result = {
          signatureId,
          digest,
          preparedBytes,
          byteRange: JSON.parse(session.byteRange()),
          reservedBytes: session.reservedBytes(),
        };
        signatures.set(signatureId, session);
        self.postMessage({ id, result }, [digest.buffer, preparedBytes.buffer]);
      } catch (error) {
        signatures.delete(signatureId);
        session.free();
        throw error;
      }
      return;
    }
    if (operation === 'signature-complete' || operation === 'signature-cancel') {
      const session = signatures.get(data.signatureId);
      if (!session) throw new Error('This signing reservation has finished or was cancelled.');
      signatures.delete(data.signatureId);
      try {
        if (operation === 'signature-complete') {
          const bytes = session.complete(new Uint8Array(data.cms));
          self.postMessage({ id, result: { bytes } }, [bytes.buffer]);
        } else {
          session.cancel();
          self.postMessage({ id, result: true });
        }
      } finally {
        session.free();
      }
      return;
    }
    if (operation === 'pdf-inspect' || operation === 'pdf-edit' || operation === 'pdf-font') {
      const editor = new PdfEditorSession(new Uint8Array(data.bytes), asJson(data.options || {}));
      try {
        if (data.font) editor.setFont(new Uint8Array(data.font));
        if (operation === 'pdf-font') {
          self.postMessage({ id, result: true });
          return;
        }
        const outcomes =
          operation === 'pdf-edit' ? JSON.parse(editor.apply(asJson(data.commands || []))) : [];
        if (operation === 'pdf-edit' && data.imageBytes) {
          const bytes = new Uint8Array(data.imageBytes);
          const output =
            data.imageFormat === 'rgba'
              ? data.imageTarget
                ? editor.replaceObjectRgba(
                    data.page,
                    asJson(data.imageTarget),
                    data.imageWidth,
                    data.imageHeight,
                    bytes,
                  )
                : editor.addRgba(
                    data.page,
                    asJson(data.imageRect),
                    data.imageWidth,
                    data.imageHeight,
                    bytes,
                  )
              : data.imageTarget
                ? editor.replaceObjectJpeg(data.page, asJson(data.imageTarget), bytes)
                : data.imageResource
                  ? editor.replaceJpeg(data.page, data.imageResource, bytes)
                  : editor.addJpeg(data.page, asJson(data.imageRect), bytes);
          const imageOutcome = JSON.parse(output);
          if (data.imageTransform) {
            const ids = new Set(imageOutcome.object_ids || []);
            const targets = JSON.parse(editor.objects(data.page))
              .filter((object) => ids.has(object.id))
              .map(({ id, fingerprint }) => ({ id, fingerprint }));
            if (targets.length !== 1)
              throw new Error('The inserted image could not be located for placement.');
            imageOutcome.object_ids = [];
            outcomes.push(
              imageOutcome,
              ...JSON.parse(
                editor.apply(
                  asJson([
                    {
                      type: 'edit_objects',
                      page: data.page,
                      targets,
                      edit: { type: 'transform', matrix: data.imageTransform },
                    },
                  ]),
                ),
              ),
            );
          } else outcomes.push(imageOutcome);
        }
        const info = JSON.parse(editor.inspect());
        let runs = [],
          images = [],
          objects = [];
        if (Number.isInteger(data.page) && data.page < info.pages.length) {
          try {
            runs = JSON.parse(editor.textRuns(data.page));
          } catch (error) {
            info.warnings.push(`Text inspection: ${error.message || error}`);
          }
          try {
            images = JSON.parse(editor.images(data.page));
          } catch (error) {
            info.warnings.push(`Image inspection: ${error.message || error}`);
          }
          try {
            objects = JSON.parse(editor.objects(data.page));
          } catch (error) {
            info.warnings.push(`Object inspection: ${error.message || error}`);
          }
        }
        if (operation === 'pdf-edit') {
          const bytes = editor.save();
          self.postMessage({ id, result: { info, runs, images, objects, outcomes, bytes } }, [
            bytes.buffer,
          ]);
        } else self.postMessage({ id, result: { info, runs, images, objects } });
      } finally {
        editor.free();
      }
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
