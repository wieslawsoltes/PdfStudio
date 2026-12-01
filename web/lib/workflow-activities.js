import { Zip, ZipPassThrough } from 'fflate';
import { rotatePage } from './model.js';
import { parsePageRange } from './scan-batch.js';
import { ocrSourceKey } from './ocr-source-key.js';
import { hasRedactions } from './annotations.js';
import { download, safeFilename } from './storage.js';
import { validOcrLanguage } from './ocr.js';

const cancelled = () => new DOMException('Workflow operation cancelled.', 'AbortError');

async function digest(value) {
  const hash = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(value));
  return [...new Uint8Array(hash)].map((byte) => byte.toString(16).padStart(2, '0')).join('');
}

const textReceipt = (page) => digest(JSON.stringify([page.ocr || [], page.ocrText || '']));

/** Durable chunk commits keep recognition sequential and bound staged text.
 * Receipts are published only after the actual OCR model is durably saved. */
async function recognizeBatch(studio, context) {
  const {
    config,
    signal,
    progress = () => {},
    beforePage = async () => {},
    saveProgress = async () => {},
  } = context;
  const task = (context.task ||= {});
  if (!validOcrLanguage(config.language)) throw new Error('Choose a supported OCR language.');
  if (typeof studio.projectLibrary?.flush !== 'function')
    throw new Error('Project recovery storage is required for a resumable OCR workflow.');
  const ids = workflowPageIds(studio, config),
    selected = new Set(ids),
    documentId = studio.document.id;
  task.completed = Object.assign(
    Object.create(null),
    Object.fromEntries(Object.entries(task.completed || {}).filter(([id]) => selected.has(id))),
  );
  const skipped = new Set(
    (Array.isArray(task.skipped) ? task.skipped : []).filter((id) => selected.has(id)),
  );
  let document = studio.document,
    words = 0,
    recognized = 0,
    newlyRecognized = 0,
    commits = 0;
  const pages = new Map(document.pages.map((page) => [page.id, page]));
  const pending = new Map();
  // Small jobs checkpoint every 8 pages; large jobs amortize project persistence
  // across at most 64 pages. A word budget bounds unusually dense OCR results.
  const chunkSize = Math.min(64, Math.max(8, Math.ceil(ids.length / 256)));
  let pendingWords = 0;
  const checkSignal = () => {
    if (signal?.aborted) throw signal.reason || cancelled();
  };
  const checkRevision = () => {
    if (studio.document !== document || studio.document.id !== documentId)
      throw new Error(
        'The document changed during recognition. Review the current pages before retrying.',
      );
  };
  const commitPending = async ({ allowCancelled = false } = {}) => {
    if (!pending.size) return;
    checkRevision();
    if (!allowCancelled) checkSignal();
    const staged = [...pending.values()];
    studio.change(
      'Recognize batch text',
      (target) => {
        target.pages = target.pages.map((page) => pending.get(page.id)?.page || page);
      },
      { structural: true, render: false, invalidatedPageIds: [] },
    );
    document = studio.document;
    for (const value of staged) pages.set(value.page.id, value.page);
    pending.clear();
    pendingWords = 0;
    commits++;
    // Saving a committed chunk is allowed after cancellation. Without it, a
    // successful recognition shown to the user could disappear on reload.
    await studio.projectLibrary.flush({ duringOperation: true });
    checkRevision();
    for (const value of staged) task.completed[value.page.id] = value.receipt;
    task.skipped = [...skipped];
    await saveProgress();
  };
  try {
    for (let index = 0; index < ids.length; index++) {
      await beforePage({
        index,
        total: ids.length,
        pageId: ids[index],
        checkpoint: () => commitPending({ allowCancelled: true }),
      });
      checkSignal();
      checkRevision();
      const page = pages.get(ids[index]);
      if (!page) throw new Error('A page was removed during recognition.');
      if (hasRedactions(page)) {
        skipped.add(page.id);
        delete task.completed[page.id];
      } else {
        skipped.delete(page.id);
        const sourceKey = ocrSourceKey(page);
        const input = await digest(JSON.stringify([config.language, sourceKey]));
        checkSignal();
        checkRevision();
        const previous = task.completed[page.id];
        const reusable = previous?.input === input && previous.output === (await textReceipt(page));
        checkSignal();
        checkRevision();
        if (reusable) {
          words += page.ocr?.length || 0;
        } else {
          delete task.completed[page.id];
          const result = await studio.ocrEngine.recognizeSource(
            sourceKey,
            (options) => studio.processed(page, 2600, options),
            config.language,
            { signal },
          );
          checkSignal();
          checkRevision();
          if (
            !Array.isArray(result?.words) ||
            result.words.length > 100000 ||
            typeof result.text !== 'string'
          )
            throw new Error('The OCR engine returned an invalid or oversized text layer.');
          const next = { ...page, ocr: result.words, ocrText: result.text };
          const output = await textReceipt(next);
          checkSignal();
          checkRevision();
          pending.set(page.id, { page: next, receipt: { input, output } });
          pendingWords += result.words.length;
          words += result.words.length;
          newlyRecognized++;
          if (pending.size >= chunkSize || pendingWords >= 32000) await commitPending();
        }
        recognized++;
      }
      task.skipped = [...skipped];
      progress(index + 1, ids.length, `Recognized ${index + 1} of ${ids.length} pages`);
    }
    await commitPending();
    checkSignal();
    checkRevision();
    task.skipped = [...skipped];
    await saveProgress();
    return {
      pages: ids.length,
      recognized,
      newlyRecognized,
      words,
      skipped: skipped.size,
      commits,
      message: `Recognized text on ${recognized} pages${skipped.size ? `; ${skipped.size} redacted pages were skipped` : ''}.`,
    };
  } catch (error) {
    // The failed/in-flight page is never staged. Earlier completed pages can
    // still be checkpointed, but never into a replacement source revision.
    if (pending.size && studio.document === document && studio.document.id === documentId)
      await commitPending({ allowCancelled: true });
    throw error;
  }
}

export function workflowPageIds(studio, config) {
  const pages = studio.document.pages;
  const ids =
    config.scope === 'selection'
      ? [...studio.selection]
      : config.scope === 'range'
        ? parsePageRange(config.range, pages)
        : pages.map((page) => page.id);
  if (!ids.length) throw new Error('Choose at least one page to process.');
  const valid = new Set(pages.map((page) => page.id));
  if (new Set(ids).size !== ids.length || ids.some((id) => !valid.has(id)))
    throw new Error('The selected pages changed. Review the page range.');
  return ids;
}

/** Batch work yields between pages and retains only one decoded image at a time.
 * Per-page OCR receipts refer to persisted document data, never image buffers. */
export async function executeWorkflowActivity(studio, effect, context) {
  const { config, signal, progress = () => {}, beforePage } = context;
  const check = () => {
    if (signal?.aborted) throw signal.reason || cancelled();
  };
  check();
  switch (effect.activity) {
    case 'batch.analyze': {
      const result = await studio.scanBatch.analyze({
        ids: workflowPageIds(studio, config),
        signal,
        beforePage,
        onProgress: (value) =>
          progress(
            value.completed,
            value.total,
            `Checking page ${value.completed} of ${value.total}`,
          ),
      });
      return {
        pages: result.pageCount,
        flagged: result.flaggedCount,
        message: studio.scanBatch.status,
      };
    }
    case 'batch.prepare': {
      const ids = workflowPageIds(studio, config);
      await studio.analyzePages(new Set(ids), {
        prepare: true,
        signal,
        beforePage,
        onProgress: ({ completed, total }) =>
          progress(completed, total, `Preparing page ${completed} of ${total}`),
      });
      return { pages: ids.length, message: studio.status };
    }
    case 'batch.ocr':
      return recognizeBatch(studio, context);
    case 'batch.order':
      return studio.scanBatch.applyOrder({ signal });
    case 'batch.rotate': {
      const rotation = Number(config.rotation),
        ids = new Set(workflowPageIds(studio, config));
      if (![90, 180, 270].includes(rotation))
        throw new Error('Choose a 90°, 180° or 270° rotation.');
      studio.change(
        'Rotate workflow pages',
        (target) => {
          target.pages = target.pages.map((page) => {
            if (!ids.has(page.id)) return page;
            const next = { ...page };
            rotatePage(next, rotation);
            return next;
          });
        },
        { structural: true, invalidatedPageIds: [...ids] },
      );
      return { pages: ids.size, rotation, message: `Rotated ${ids.size} pages by ${rotation}°.` };
    }
    case 'batch.create': {
      const result = await studio.scanBatch.createProjects({
        signal,
        operationId: effect.idempotency_key,
        onProgress: (value) =>
          progress(value.completed, value.total, 'Documents saved in Projects'),
      });
      return { outputs: result.outputs, message: studio.scanBatch.status };
    }
    case 'document.export': {
      const result = await studio.createPdf();
      check();
      download(result.blob, result.name);
      return {
        filename: result.name,
        bytes: result.blob.size,
        pages: result.document.pages.length,
        warnings: result.warnings,
        message: `Prepared ${result.name}; the browser download was requested. Check your downloads before sharing it.`,
      };
    }
    default:
      throw new Error('This workflow step requires its manual editor tool.');
  }
}

/** Export saved output projects without activating them or changing editor focus. */
export async function exportWorkflowOutputs(
  studio,
  outputs,
  { signal, onProgress = () => {}, beforePage = async () => {} } = {},
) {
  if (
    !Array.isArray(outputs) ||
    !outputs.length ||
    outputs.length > 1000 ||
    outputs.some((output) => typeof output?.id !== 'string' || !output.id) ||
    new Set(outputs.map((output) => output.id)).size !== outputs.length
  )
    throw new Error('Create documents before exporting the batch.');
  const chunks = [],
    names = new Set();
  const sourceTitle = studio.document.title;
  let bytes = 0,
    inputBytes = 0,
    failure;
  const check = () => {
    if (signal?.aborted) throw signal.reason || cancelled();
    if (failure) throw failure;
  };
  const zip = new Zip((error, chunk) => {
    if (error) {
      failure = error;
      return;
    }
    bytes += chunk.length;
    if (bytes > 512 * 1024 * 1024) {
      failure = new Error('The export exceeds 512 MB. Export fewer documents at a time.');
      return;
    }
    chunks.push(chunk);
  });
  try {
    for (const [index, output] of outputs.entries()) {
      await beforePage({ index, total: outputs.length, documentId: output.id });
      check();
      const sourceDocument = await studio.assets.readProject(output.id);
      check();
      const result = await studio.createPdf(false, { sourceDocument, signal });
      check();
      if (!(result.blob instanceof Blob))
        throw new Error('The PDF export did not produce a document.');
      inputBytes += result.blob.size;
      if (inputBytes > 512 * 1024 * 1024)
        throw new Error('The export exceeds 512 MB. Export fewer documents at a time.');
      let name = `${safeFilename(String(result.name || sourceDocument.title).replace(/\.pdf$/i, ''))}.pdf`,
        suffix = 2;
      while (names.has(name.normalize('NFKC').toLocaleLowerCase()))
        name = `${safeFilename(sourceDocument.title)}-${suffix++}.pdf`;
      names.add(name.normalize('NFKC').toLocaleLowerCase());
      const entry = new ZipPassThrough(name);
      zip.add(entry);
      // Avoid a second whole-PDF ArrayBuffer while the blob and previous output
      // files are resident. Stored ZIP entries are appended in bounded chunks.
      const reader = result.blob.stream().getReader();
      try {
        for (;;) {
          check();
          const { value, done } = await reader.read();
          check();
          if (done) break;
          entry.push(value, false);
        }
        entry.push(new Uint8Array(), true);
      } catch (error) {
        await reader.cancel(error).catch(() => {});
        throw error;
      } finally {
        reader.releaseLock();
      }
      check();
      onProgress(index + 1, outputs.length);
    }
    zip.end();
    check();
    const name = `${safeFilename(sourceTitle)}-documents.zip`;
    download(new Blob(chunks, { type: 'application/zip' }), name);
    return { filename: name, bytes, documents: outputs.length };
  } catch (error) {
    zip.terminate();
    chunks.length = 0;
    throw error;
  }
}
