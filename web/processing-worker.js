import { MAX_NATIVE_ASSEMBLY_BYTES } from './lib/pdf-native-assembly.js';
import { createCertificateDispatcher } from './lib/certificate-worker.js';
import { createFontDispatcher } from './lib/font-worker.js';
import { PdfSessionCache } from './lib/pdf-session-cache.js';
import { preservesPreparedCMaps } from './lib/pdf-cmap-checkpoint.js';
import * as certificateEngine from './engine/pdf_studio_wasm.js';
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
const certificateDispatch = createCertificateDispatcher(certificateEngine);
const fontDispatch = createFontDispatcher(certificateEngine);
const pdfSessions = new PdfSessionCache({
  create: (bytes, options) => new PdfEditorSession(bytes, options),
});
const composers = new Map();
const signatures = new Map();
const nativeAssemblies = new Map();
let nextNativeAssemblyId = 1;
let nextSignatureId = 1;
let nextComposerId = 1;
const MAX_CONCURRENT_EXPORTS = 2;
const cmapCache = new Map();
let cmapCacheBytes = 0;
const MAX_CMAP_BYTES = 32 * 1024 * 1024;

async function prepareCMaps(editor) {
  const attempted = new Set(),
    warnings = [];
  for (let depth = 0; depth < 32; depth++) {
    const missing = JSON.parse(editor.requiredCMaps()).filter((name) => !attempted.has(name));
    if (!missing.length) return warnings;
    for (const name of missing) {
      if (attempted.size >= 256) throw new Error('The PDF requests too many character maps.');
      attempted.add(name);
      if (typeof name !== 'string' || !/^[A-Za-z0-9_-]{1,128}$/.test(name)) {
        warnings.push('A PDF character-map resource has an unsupported name.');
        continue;
      }
      try {
        let bytes = cmapCache.get(name);
        if (!bytes) {
          const response = await fetch(new URL(`./vendor/cmaps/${name}.bcmap`, import.meta.url));
          if (!response.ok) throw new Error(`Character map ${name} is unavailable.`);
          if (Number(response.headers.get('content-length')) > MAX_CMAP_BYTES)
            throw new Error(`Character map ${name} exceeds the resource limit.`);
          bytes = new Uint8Array(await response.arrayBuffer());
          if (bytes.length > MAX_CMAP_BYTES) throw new Error(`Character map ${name} is too large.`);
          while (cmapCacheBytes + bytes.length > MAX_CMAP_BYTES && cmapCache.size) {
            const oldest = cmapCache.keys().next().value;
            cmapCacheBytes -= cmapCache.get(oldest).length;
            cmapCache.delete(oldest);
          }
          cmapCache.set(name, bytes);
          cmapCacheBytes += bytes.length;
        } else {
          cmapCache.delete(name);
          cmapCache.set(name, bytes);
        }
        editor.registerCMap(name, bytes);
      } catch (error) {
        warnings.push(String(error.message || error));
      }
    }
  }
  throw new Error('The PDF character-map inheritance is too deep.');
}

async function prepareSessionCMaps(entry) {
  if (!entry.cmapsPrepared) {
    if (entry.cmapWarnings.length) pdfSessions.invalidate(entry);
    pdfSessions.counters.cmapPasses++;
    entry.cmapWarnings = await prepareCMaps(entry.editor);
    // A failed resource fetch may succeed on the next explicit request. Never
    // freeze a failed character-map lookup into the parsed revision cache.
    entry.cmapsPrepared = entry.cmapWarnings.length === 0;
  }
  return entry.cmapWarnings;
}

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

async function handleMessage({ data }) {
  const { id, operation, pixels, width, height, settings = {} } = data;
  try {
    await ready;
    if (operation === 'ready') {
      self.postMessage({ id, result: true });
      return;
    }
    if (operation === 'pdf-cache-stats') {
      self.postMessage({ id, result: pdfSessions.stats() });
      return;
    }
    if (operation === 'pdf-cache-clear') {
      pdfSessions.clear(data.sourceKey);
      self.postMessage({ id, result: true });
      return;
    }
    if (operation.startsWith('certificate-')) {
      const result = await certificateDispatch(operation, data);
      self.postMessage(
        { id, result },
        result?.bytes instanceof Uint8Array ? [result.bytes.buffer] : [],
      );
      return;
    }
    if (operation.startsWith('font-container-')) {
      const result = await fontDispatch(operation, data);
      self.postMessage({ id, result }, result.bytes ? [result.bytes.buffer] : []);
      return;
    }
    if (operation === 'pdf-native-begin') {
      if (nativeAssemblies.size >= MAX_CONCURRENT_EXPORTS)
        throw new Error('Finish or cancel the current native PDF export first.');
      const bytes = new Uint8Array(data.bytes);
      if (!bytes.byteLength || bytes.byteLength > MAX_NATIVE_ASSEMBLY_BYTES)
        throw new Error('Native PDF assembly supports up to 256 MB of source files per export.');
      const editor = new PdfEditorSession(bytes, asJson(data.options || {}));
      try {
        const outcomes = JSON.parse(
          editor.apply(asJson([{ type: 'select_pages', pages: data.pages }])),
        );
        const pageCount = JSON.parse(editor.inspect()).pages.length;
        const assemblyId = nextNativeAssemblyId++;
        nativeAssemblies.set(assemblyId, { editor, outcomes, sourceBytes: bytes.byteLength });
        self.postMessage({ id, result: { assemblyId, pageCount } });
      } catch (error) {
        editor.free();
        throw error;
      }
      return;
    }
    if (['pdf-native-merge', 'pdf-native-finish', 'pdf-native-abort'].includes(operation)) {
      const session = nativeAssemblies.get(data.assemblyId);
      if (!session) throw new Error('The native PDF export session has ended.');
      const { editor, outcomes } = session;
      if (operation === 'pdf-native-abort') {
        nativeAssemblies.delete(data.assemblyId);
        editor.free();
        self.postMessage({ id, result: true });
        return;
      }
      if (operation === 'pdf-native-merge') {
        const bytes = new Uint8Array(data.bytes);
        if (!bytes.byteLength || session.sourceBytes + bytes.byteLength > MAX_NATIVE_ASSEMBLY_BYTES)
          throw new Error('Native PDF assembly supports up to 256 MB of source files per export.');
        const count = JSON.parse(editor.inspect()).pages.length;
        outcomes.push(JSON.parse(editor.merge(bytes, asJson(data.pages), count)));
        session.sourceBytes += bytes.byteLength;
        self.postMessage({ id, result: { pageCount: JSON.parse(editor.inspect()).pages.length } });
        return;
      }
      nativeAssemblies.delete(data.assemblyId);
      try {
        outcomes.push(
          ...JSON.parse(editor.apply(asJson([{ type: 'select_pages', pages: data.pages }]))),
        );
        const info = JSON.parse(editor.inspect()),
          bytes = editor.save();
        self.postMessage({ id, result: { info, outcomes, bytes } }, [bytes.buffer]);
      } finally {
        editor.free();
      }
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
    if (
      [
        'pdf-inspect',
        'pdf-edit',
        'pdf-save-compacted',
        'pdf-font',
        'pdf-export-objects',
        'pdf-layout-text',
        'pdf-tools',
        'pdf-preflight',
        'pdf-search',
        'pdf-compare',
        'pdf-protect',
        'pdf-unlock',
        'pdf-attachment',
        'pdf-story-layout',
        'pdf-analysis',
        'pdf-office-preview',
        'pdf-office-export',
        'pdf-xfa-datasets',
        'pdf-xfa-packet',
        'pdf-form-data',
      ].includes(operation)
    ) {
      const lease = pdfSessions.acquire(data, {
        mutable: operation === 'pdf-edit',
        ownedInput: true,
        preserveFonts: operation === 'pdf-save-compacted',
      });
      const entry = lease.entry,
        editor = entry.editor;
      let succeeded = false;
      try {
        // Compaction writes the current graph; it does not decode text or need
        // character maps. Keep export independent of optional resource fetches.
        if (operation !== 'pdf-save-compacted') await prepareSessionCMaps(entry);
        let toolResult;
        if (operation === 'pdf-save-compacted') {
          // Portable project metadata can request compaction but cannot grant
          // permission to invalidate signatures or emit decrypted content.
          const info = pdfSessions.json(entry, 'document', () => editor.inspect());
          toolResult =
            info.has_signatures || info.encrypted_input
              ? { unchanged: true }
              : { bytes: editor.saveCompacted() };
        } else if (operation === 'pdf-tools')
          toolResult = pdfSessions.json(entry, 'tools', () => editor.documentTools());
        else if (operation === 'pdf-preflight')
          // Profile names are scalar enum values, not pre-encoded JSON payloads.
          toolResult = JSON.parse(editor.preflight(JSON.stringify(data.profile ?? 'general')));
        else if (operation === 'pdf-search')
          toolResult = JSON.parse(editor.findText(asJson(data.query)));
        else if (operation === 'pdf-compare')
          toolResult = JSON.parse(
            editor.compareWith(new Uint8Array(data.otherBytes), asJson(data.otherOptions || {})),
          );
        else if (operation === 'pdf-story-layout')
          toolResult = JSON.parse(editor.layoutTextStory(asJson(data.story)));
        else if (operation === 'pdf-analysis')
          toolResult = JSON.parse(editor.analyzeText(data.page));
        else if (operation === 'pdf-office-preview')
          toolResult = JSON.parse(editor.analyzeOffice(asJson(data.conversion || {})));
        else if (operation === 'pdf-office-export') {
          const artifact = editor.exportOffice(asJson(data.conversion || {}));
          try {
            toolResult = {
              bytes: artifact.bytes(),
              mimeType: artifact.mimeType(),
              extension: artifact.extension(),
              report: JSON.parse(artifact.report()),
            };
          } finally {
            artifact.free();
          }
        } else if (operation === 'pdf-protect')
          toolResult = {
            bytes: editor.saveProtected(
              asJson(data.protection || {}),
              data.userPassword || '',
              data.ownerPassword || '',
            ),
          };
        else if (operation === 'pdf-unlock') toolResult = { bytes: editor.saveDecrypted() };
        else if (operation === 'pdf-attachment')
          toolResult = { bytes: editor.attachment(data.attachmentId) };
        else if (operation === 'pdf-xfa-datasets') toolResult = { bytes: editor.xfaDatasets() };
        else if (operation === 'pdf-xfa-packet')
          toolResult = { bytes: editor.xfaPacket(data.packetIndex) };
        else if (operation === 'pdf-form-data')
          toolResult = {
            bytes: editor.exportFormData(JSON.stringify(data.format), asJson(data.fields || [])),
          };
        if (toolResult !== undefined) {
          self.postMessage(
            { id, result: toolResult },
            toolResult.bytes ? [toolResult.bytes.buffer] : [],
          );
          succeeded = true;
          return;
        }
        if (operation === 'pdf-font') {
          self.postMessage({ id, result: true });
          succeeded = true;
          return;
        }
        if (operation === 'pdf-export-objects') {
          const bytes = editor.exportObjects(data.page, asJson(data.targets));
          self.postMessage({ id, result: { bytes } }, [bytes.buffer]);
          succeeded = true;
          return;
        }
        if (operation === 'pdf-layout-text') {
          self.postMessage({ id, result: JSON.parse(editor.layoutTextFrame(asJson(data.frame))) });
          succeeded = true;
          return;
        }
        const outcomes =
          operation === 'pdf-edit' ? JSON.parse(editor.apply(asJson(data.commands || []))) : [];
        if (operation === 'pdf-edit' && data.attachmentBytes)
          outcomes.push(
            JSON.parse(
              editor.addAttachment(
                asJson(data.attachmentOptions),
                new Uint8Array(data.attachmentBytes),
              ),
            ),
          );
        if (operation === 'pdf-edit' && data.formDataBytes)
          outcomes.push(
            ...JSON.parse(
              editor.importFormData(
                JSON.stringify(data.formDataFormat),
                new Uint8Array(data.formDataBytes),
                !!data.formDataIgnoreUnknown,
              ),
            ),
          );
        if (operation === 'pdf-edit' && data.outputProfileBytes)
          outcomes.push(
            JSON.parse(
              editor.setOutputIntent(
                data.outputProfileName,
                new Uint8Array(data.outputProfileBytes),
              ),
            ),
          );
        if (operation === 'pdf-edit' && data.clipboardBytes)
          outcomes.push(
            JSON.parse(
              editor.importObjects(
                data.page,
                new Uint8Array(data.clipboardBytes),
                asJson(data.clipboardMatrix),
              ),
            ),
          );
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
        // Install the exact serialized revision before computing targets. The
        // host can immediately reuse this inspection instead of parsing and
        // scanning the output again; its object fingerprints match Undo/reopen.
        const checkpointOptions = { preservePreparedCMaps: preservesPreparedCMaps(data) };
        const checkpoint =
          operation === 'pdf-edit' && data.checkpointFormat === 'delta-v1'
            ? pdfSessions.checkpointDelta(lease, checkpointOptions)
            : null;
        const outputBytes =
          operation === 'pdf-edit'
            ? checkpoint?.bytes || pdfSessions.checkpoint(lease, checkpointOptions)
            : null;
        const cmapWarnings = await prepareSessionCMaps(entry);
        const info = pdfSessions.json(entry, 'document', () => editor.inspect());
        info.warnings.push(...cmapWarnings);
        let fonts = [];
        try {
          fonts = pdfSessions.json(entry, 'fonts', () => editor.fonts());
        } catch (error) {
          info.warnings.push(`Font inspection: ${error.message || error}`);
        }
        let runs = [],
          images = [],
          objects = [],
          objectClips = [];
        if (Number.isInteger(data.page) && data.page < info.pages.length) {
          try {
            runs = pdfSessions.json(entry, `runs:${data.page}`, () => editor.textRuns(data.page));
          } catch (error) {
            info.warnings.push(`Text inspection: ${error.message || error}`);
          }
          try {
            images = pdfSessions.json(entry, `images:${data.page}`, () => editor.images(data.page));
          } catch (error) {
            info.warnings.push(`Image inspection: ${error.message || error}`);
          }
          try {
            if (typeof editor.objectScene === 'function') {
              const scene = pdfSessions.json(entry, `object-scene:${data.page}`, () =>
                editor.objectScene(data.page),
              );
              objects = scene.objects;
              objectClips = scene.clips;
            } else {
              objects = pdfSessions.json(entry, `objects:${data.page}`, () =>
                editor.objects(data.page),
              );
            }
          } catch (error) {
            info.warnings.push(`Object inspection: ${error.message || error}`);
          }
        }
        if (operation === 'pdf-edit') {
          const bytes = outputBytes;
          self.postMessage(
            {
              id,
              result: {
                info,
                runs,
                images,
                objects,
                objectClips,
                fonts,
                outcomes,
                bytes,
                ...(checkpoint
                  ? {
                      checkpoint: {
                        kind: checkpoint.kind,
                        baseLength: checkpoint.baseLength,
                        length: checkpoint.length,
                      },
                    }
                  : {}),
              },
            },
            [bytes.buffer],
          );
        } else
          self.postMessage({ id, result: { info, runs, images, objects, objectClips, fonts } });
        succeeded = true;
      } finally {
        pdfSessions.release(lease, succeeded);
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
    self.postMessage({
      id,
      error: String(error?.message || error),
      ...(typeof error?.code === 'string' && error.code.startsWith('PDF_SOURCE_')
        ? { code: error.code }
        : {}),
    });
  }
}

// Async CMap loading must not let two requests borrow a parsed revision at the
// same time, even when a caller does not use the host's normal serial queue.
let messages = Promise.resolve();
self.onmessage = (event) => {
  const pending = messages.then(
    () => handleMessage(event),
    () => handleMessage(event),
  );
  messages = pending.catch(() => {});
  return pending;
};
