import {
  PDFDocument,
  rgb,
  degrees,
  setTextRenderingMode,
  TextRenderingMode,
  pushGraphicsState,
  popGraphicsState,
  beginText,
  endText,
  setFontAndSize,
  setTextMatrix,
  showText,
  BlendMode,
  setLineCap,
  LineCapStyle,
  setLineJoin,
  LineJoinStyle,
  setLineWidth,
  setStrokingColor,
  moveTo,
  lineTo,
  stroke,
} from 'pdf-lib';
import fontkit from '@pdf-lib/fontkit';
import { newPage, isEdited, clamp, MAX_PAGES } from './model.js';
import { makeCanvas, canvasBlob, imageDataCanvas } from './images.js';
import {
  paintAnnotations,
  burnRedactions,
  hasRedactions,
  validateAnnotations,
} from './annotations.js';
import { pageGeometry, exportRasterSize, resizeRaster, MAX_EXPORT_PIXELS } from './pdf-layout.js';
import {
  loadVectorSource,
  vectorPageForView,
  visibleBox,
  nativePageSize,
  pageNeedsRaster,
  copyUriLinks,
} from './pdf-source.js';
import { browserPixelBudget } from './processing-geometry.js';
import { PdfRenderCache } from './pdf-render-cache.js';
import { SharedPdfWorker } from './pdf-render-worker.js';
import { pdfBlobSource } from './pdf-range-source.js';
import { rendererAnnotationIds, withHiddenRenderAnnotations } from './pdf-annotation-render.js';
import { rebasePdfReviewPages } from './pdf-review-rebase.js';
import {
  drawPdfAnnotations,
  writeNativeAnnotations,
  readNativeAnnotations,
  isEditableNativeAnnotationSubtype,
  stripManagedAnnotations,
} from './pdf-annotations.js';
export { pageGeometry, exportRasterSize } from './pdf-layout.js';

let rendererPromise;
const rendererWorker = new SharedPdfWorker(async () => {
  const pdfjs = await pdfRenderer();
  return new pdfjs.PDFWorker({ name: 'Pdf Studio previews' });
});
const renderStates = new WeakMap();
const PREVIEW_CACHE_BYTES = 32 * 1024 * 1024;
const PREVIEW_CACHE_PAGES = 8;
function renderState(assets) {
  let state = renderStates.get(assets);
  if (!state) {
    state = {
      documents: new PdfRenderCache(),
      reviews: new Map(),
      projectReviews: new Map(),
      images: new Map(),
      imageBytes: 0,
      imageJobs: new Map(),
      generation: 0,
      renders: 0,
      renderedPixels: 0,
      previewHits: 0,
      metadataPages: 0,
      pngAssets: 0,
      reviewParses: 0,
      strippedSources: 0,
      annotationMasks: 0,
      sourceReads: 0,
      sourceReadBytes: 0,
      rangeReads: 0,
      rangeReadBytes: 0,
      fullSourceReads: 0,
      fullSourceReadBytes: 0,
    };
    renderStates.set(assets, state);
  }
  return state;
}
function checkAbort(signal) {
  if (signal?.aborted)
    throw signal.reason instanceof Error
      ? signal.reason
      : new DOMException('PDF processing was cancelled.', 'AbortError');
}
function waitForPreview(promise, signal) {
  if (!signal) return promise;
  checkAbort(signal);
  // A waiting thumbnail/viewport owns its cancellation, never the render that
  // another caller started. Release the waiter immediately on navigation.
  return new Promise((resolve, reject) => {
    const cancel = () => {
      try {
        checkAbort(signal);
      } catch (error) {
        reject(error);
      }
    };
    signal.addEventListener('abort', cancel, { once: true });
    promise.then(
      (image) => {
        signal.removeEventListener('abort', cancel);
        resolve(image);
      },
      (error) => {
        signal.removeEventListener('abort', cancel);
        reject(error);
      },
    );
    if (signal.aborted) cancel();
  });
}
export function pdfRenderStatistics(assets) {
  const s = renderState(assets);
  return {
    ...s.documents.snapshot(),
    ...rendererWorker.snapshot(),
    renders: s.renders,
    renderedPixels: s.renderedPixels,
    previewHits: s.previewHits,
    metadataPages: s.metadataPages,
    pngAssets: s.pngAssets,
    reviewParses: s.reviewParses,
    strippedSources: s.strippedSources,
    annotationMasks: s.annotationMasks,
    sourceReads: s.sourceReads,
    sourceReadBytes: s.sourceReadBytes,
    rangeReads: s.rangeReads,
    rangeReadBytes: s.rangeReadBytes,
    fullSourceReads: s.fullSourceReads,
    fullSourceReadBytes: s.fullSourceReadBytes,
    previewPages: s.images.size,
    previewBytes: s.imageBytes,
  };
}
export async function clearPdfRenderCache(assets) {
  const s = renderStates.get(assets);
  if (!s) return;
  s.generation++;
  s.images.clear();
  s.imageBytes = 0;
  s.imageJobs.clear();
  s.reviews.clear();
  s.projectReviews.clear();
  await s.documents.clear();
}
export async function pdfRenderer() {
  if (!rendererPromise)
    rendererPromise = import(new URL('vendor/pdf.mjs', document.baseURI).href)
      .then((pdfjs) => {
        pdfjs.GlobalWorkerOptions.workerSrc = new URL(
          'vendor/pdf.worker.mjs',
          document.baseURI,
        ).href;
        return pdfjs;
      })
      .catch((error) => {
        rendererPromise = null;
        throw error;
      });
  return rendererPromise;
}
async function openRenderedPdf(blob, signal, state) {
  checkAbort(signal);
  const pdfjs = await pdfRenderer();
  checkAbort(signal);
  // Cancellation abandons this caller's wait, not the worker used by other
  // cached documents and immutable source revisions.
  const worker = await waitForPreview(rendererWorker.get(), signal);
  checkAbort(signal);
  let task;
  const source = await pdfBlobSource(pdfjs, blob, {
    signal,
    onRead: ({ bytes, kind }) => {
      if (!state) return;
      state.sourceReads++;
      state.sourceReadBytes += bytes;
      if (kind === 'full') {
        state.fullSourceReads++;
        state.fullSourceReadBytes += bytes;
      } else {
        state.rangeReads++;
        state.rangeReadBytes += bytes;
      }
    },
    onFailure: () => {
      void task?.destroy().catch(() => {});
    },
  });
  checkAbort(signal);
  task = pdfjs.getDocument({
    ...source.parameters,
    worker,
    isEvalSupported: false,
    cMapUrl: new URL('vendor/cmaps/', document.baseURI).href,
    cMapPacked: true,
    standardFontDataUrl: new URL('vendor/standard_fonts/', document.baseURI).href,
    wasmUrl: new URL('vendor/pdfjs-wasm/', document.baseURI).href,
  });
  const cancel = () => {
    void task.destroy().catch(() => {});
  };
  signal?.addEventListener('abort', cancel, { once: true });
  if (signal?.aborted) cancel();
  try {
    const pdf = await Promise.race([task.promise, source.failure]);
    checkAbort(signal);
    return pdf;
  } catch (error) {
    source.abort(error);
    await task.destroy();
    checkAbort(signal);
    throw error;
  } finally {
    signal?.removeEventListener('abort', cancel);
  }
}
function resource(blob, pdf) {
  return {
    blob,
    pdf,
    bytes: blob.size,
    isUsable: () => !pdf.loadingTask.destroyed,
    destroy: () => pdf.loadingTask.destroy(),
  };
}
async function sourceResource(blob, signal, state) {
  return resource(blob, await openRenderedPdf(blob, signal, state));
}

/** Authoritative source facts for an unchanged native export. This always
 * leases the original source, never a preview with removed annotations, and
 * does not enumerate pages or materialize the entire source buffer. */
export async function pdfSourcePageCount(sourceId, assets, { signal } = {}) {
  checkAbort(signal);
  if (typeof sourceId !== 'string' || !sourceId)
    throw new Error('The original PDF source is missing.');
  const state = renderState(assets),
    generation = state.generation;
  const checkGeneration = () => {
    if (generation !== state.generation)
      throw new DOMException('PDF processing was cancelled.', 'AbortError');
  };
  const reading = state.documents.with(
    sourceId,
    async () => {
      const blob = await assets.get(sourceId);
      checkGeneration();
      // The caller owns its wait, while another preview/export may share the
      // same opened source. Project clear still retires this document lease.
      return sourceResource(blob, undefined, state);
    },
    ({ pdf }) => {
      checkAbort(signal);
      checkGeneration();
      if (!Number.isSafeInteger(pdf.numPages) || pdf.numPages < 1)
        throw new Error('The original PDF has an invalid page count.');
      return pdf.numPages;
    },
  );
  return waitForPreview(reading, signal);
}
function sourceSize(natural, dpi = 200, maxSide = 0) {
  const scale = Math.min(
    dpi / 72,
    maxSide > 0 ? maxSide / Math.max(natural.width, natural.height) : Infinity,
    Math.sqrt(Math.min(MAX_EXPORT_PIXELS, browserPixelBudget()) / (natural.width * natural.height)),
  );
  return [
    Math.max(1, Math.floor(natural.width * scale)),
    Math.max(1, Math.floor(natural.height * scale)),
    scale,
  ];
}
async function renderSourcePage(
  source,
  dpi,
  { maxSide = 0, signal, state, preview = false, annotationMode } = {},
) {
  checkAbort(signal);
  const natural = source.getViewport({ scale: 1 });
  // A vector preview follows its bounded physical-pixel demand, including
  // tiny physical pages at high zoom. Export continues to honor its DPI.
  const samplingDpi =
    preview && maxSide > 0 ? (maxSide * 72) / Math.max(natural.width, natural.height) : dpi;
  const [width, height, scale] = sourceSize(natural, samplingDpi, maxSide);
  const viewport = source.getViewport({ scale }),
    canvas = makeCanvas(width, height),
    // Previews cross into the native canvas as CPU RGBA. Choose the backend
    // before the first draw to avoid a GPU upload/readback for every edit.
    context = canvas.getContext('2d', { willReadFrequently: true });
  let task;
  const cancel = () => task?.cancel();
  try {
    task = source.render({
      canvasContext: context,
      canvas,
      viewport,
      background: '#fff',
      ...(annotationMode === undefined ? {} : { annotationMode }),
    });
    signal?.addEventListener('abort', cancel, { once: true });
    if (signal?.aborted) cancel();
    await task.promise;
    checkAbort(signal);
    if (state) {
      state.renders++;
      state.renderedPixels += width * height;
    }
    return {
      width,
      height,
      pixels: context.getImageData(0, 0, width, height).data,
      natural,
    };
  } catch (error) {
    checkAbort(signal);
    throw error;
  } finally {
    signal?.removeEventListener('abort', cancel);
    source.cleanup();
    canvas.width = canvas.height = 1;
  }
}
function reviewRecord(reviews) {
  const pages = new Map(
    [...reviews]
      .filter(([, review]) => review.importedIds?.length)
      .map(([index, review]) => [index, [...review.importedIds]]),
  );
  return { token: crypto.randomUUID(), pages };
}
function recordReviews(state, sourceId, reviews) {
  state.reviews.delete(sourceId);
  state.reviews.set(sourceId, reviewRecord(reviews));
  while (state.reviews.size > 6) state.reviews.delete(state.reviews.keys().next().value);
}
/** Restore review grouping from persisted page metadata without parsing a PDF.
 * Only appearances recorded as imported are removed; editable overlay changes
 * never expand the set. The active project's descriptors have its page count
 * bound, separately from the six most recent imported/edited source revisions. */
export function registerPdfRenderSources(assets, pages) {
  const state = renderState(assets),
    sources = new Map();
  state.projectReviews.clear();
  for (const page of pages) {
    if (!Number.isInteger(page.pdfPage) || page.pdfPage < 0) continue;
    const ids = page.pdfImportedAnnotationIds;
    if (!Array.isArray(ids) || !ids.length) continue;
    const keys = new Set([page.pdfSourceId, ...(page.pdfLazyRaster ? [page.sourceId] : [])]);
    for (const sourceId of keys) {
      if (!sourceId) continue;
      let reviews = sources.get(sourceId);
      if (!reviews) sources.set(sourceId, (reviews = new Map()));
      reviews.set(page.pdfPage, { importedIds: ids });
    }
  }
  for (const [sourceId, reviews] of sources)
    state.projectReviews.set(sourceId, reviewRecord(reviews));
}
function renderSelection(state, page, sourceId) {
  const ids = page.pdfImportedAnnotationIds || [];
  if (!ids.length) return { key: sourceId, page: page.pdfPage, strips: null };
  const record = state.reviews.get(sourceId) || state.projectReviews.get(sourceId);
  if (record && JSON.stringify(record.pages.get(page.pdfPage) || []) === JSON.stringify(ids))
    return { key: `${sourceId}:review:${record.token}`, page: page.pdfPage, strips: record.pages };
  return {
    key: `${sourceId}:page:${page.pdfPage}:${JSON.stringify(ids)}`,
    page: page.pdfPage,
    strips: new Map([[page.pdfPage, ids]]),
  };
}
async function renderedSource(assets, sourceId, selection, action) {
  const state = renderState(assets);
  const renderIds = rendererAnnotationIds(selection.strips?.get(selection.page));
  if (renderIds !== null) {
    const fallback = Symbol('exact-source-strip');
    const result = await state.documents.with(
      sourceId,
      async () => sourceResource(await assets.get(sourceId), undefined, state),
      async ({ pdf }) => {
        if (!renderIds.length) return action(pdf, state);
        if (
          !Number.isInteger(selection.page) ||
          selection.page < 0 ||
          selection.page >= pdf.numPages
        )
          throw new Error('The original PDF page is missing.');
        const page = await pdf.getPage(selection.page + 1),
          annotations = await page.getAnnotations({ intent: 'any' }),
          actualIds = new Set(annotations.map((annotation) => annotation.id));
        if (!renderIds.every((id) => actualIds.has(id))) return fallback;
        const pdfjs = await pdfRenderer();
        return withHiddenRenderAnnotations(pdf, renderIds, async () => {
          state.annotationMasks++;
          return action(pdf, state, { annotationMode: pdfjs.AnnotationMode.ENABLE_STORAGE });
        });
      },
    );
    if (result !== fallback) return result;
  }
  return state.documents.with(
    selection.key,
    async () => {
      let blob = await assets.get(sourceId);
      if (selection.strips) {
        const editable = await PDFDocument.load(await blob.arrayBuffer());
        state.reviewParses++;
        for (const [index, ids] of selection.strips) {
          if (!Number.isInteger(index) || index < 0 || index >= editable.getPageCount())
            throw new Error('The original PDF page is missing.');
          stripManagedAnnotations(editable.getPage(index), ids);
        }
        blob = new Blob([await editable.save({ updateFieldAppearances: false })], {
          type: 'application/pdf',
        });
        state.strippedSources++;
      }
      return sourceResource(blob, undefined, state);
    },
    ({ pdf }) => action(pdf, state),
  );
}
function pageModel(sourceId, file, index, viewport, review, lazy, rasterId = sourceId) {
  const [width, height] = sourceSize(viewport);
  return newPage(
    rasterId,
    `${String(file.name || 'Document').replace(/\.pdf$/i, '')} · ${index + 1}`,
    width,
    height,
    {
      pdfSourceId: sourceId,
      pdfPage: index,
      ...(lazy ? { pdfLazyRaster: true } : {}),
      pdfWidth: viewport.width,
      pdfHeight: viewport.height,
      pdfRotation: viewport.rotation,
      pdfViewport: {
        width: viewport.width,
        height: viewport.height,
        rotation: viewport.rotation,
        transform: [...viewport.transform],
      },
      annotations: review.annotations,
      pdfAnnotationBaseline: JSON.stringify(review.annotations),
      pdfImportedAnnotationIds: review.importedIds,
      pdfImportWarnings: review.warnings,
    },
  );
}
const emptyReview = () => ({ annotations: [], importedIds: [], warnings: [] });
async function persistPdfSource(file, assets, sourceId, options) {
  const storedId = await (options.persistSource
    ? options.persistSource(file, sourceId)
    : assets.put(file, sourceId));
  if (storedId !== sourceId)
    throw new Error('The PDF asset store changed an immutable source identity.');
  return storedId;
}

export async function importPdf(
  file,
  assets,
  onProgress = () => {},
  remaining = MAX_PAGES,
  options = {},
) {
  return (await readPdf(file, assets, onProgress, remaining, null, options)).pages;
}

/** Import one immutable revision. Lazy app callers retain PDF-backed pages;
 * legacy callers can still request eager, durable PNG source assets. */
export async function revisePdf(file, assets, pageIndices, onProgress = () => {}, options = {}) {
  if (
    !Array.isArray(pageIndices) ||
    pageIndices.some((index) => !Number.isInteger(index) || index < 0)
  )
    throw new Error('PDF revision page indices must be nonnegative integers.');
  const indices = [...new Set(pageIndices)].sort((a, b) => a - b);
  const reviews = await rebasePdfReviewPages(file, assets, options.previousPages, {
    refreshAnnotations: options.refreshAnnotations,
    signal: options.signal,
    onParse: () => renderState(assets).reviewParses++,
  });
  options = { ...options, previousPages: reviews.pages };
  const complete = (result) =>
    reviews.rebased.size ? { ...result, reviewRebases: reviews.rebased } : result;
  if (options.lazy && options.info?.pages?.length && Array.isArray(options.previousPages)) {
    const pages = options.info.pages;
    const previous = new Map(options.previousPages.map((page) => [page.pdfPage, page]));
    const refresh = new Set(options.refreshAnnotations || []);
    // Geometry is authoritative native worker output from this exact revision.
    // Missing/partial external inspection data falls back to a real PDF read.
    if (
      indices.every(
        (index) =>
          previous.has(index) &&
          !refresh.has(index) &&
          pages[index]?.media_box?.length === 4 &&
          pages[index]?.crop_box?.length === 4,
      )
    ) {
      checkAbort(options.signal);
      const sourceId = options.sourceId || crypto.randomUUID();
      const reviews = new Map(
        options.previousPages.map((page) => [
          page.pdfPage,
          { ...emptyReview(), importedIds: page.pdfImportedAnnotationIds || [] },
        ]),
      );
      const result = indices.map((index) => {
        const old = previous.get(index);
        const review = {
          annotations: JSON.parse(old.pdfAnnotationBaseline || '[]'),
          importedIds: old.pdfImportedAnnotationIds || [],
          warnings: old.pdfImportWarnings || [],
        };
        return pageModel(sourceId, file, index, nativeViewport(pages[index]), review, true);
      });
      checkAbort(options.signal);
      await persistPdfSource(file, assets, sourceId, options);
      checkAbort(options.signal);
      recordReviews(renderState(assets), sourceId, reviews);
      return complete({ pdfSourceId: sourceId, pages: result, pageCount: pages.length });
    }
  }
  return complete(await readPdf(file, assets, onProgress, MAX_PAGES, indices, options));
}

/** Equivalent to PDF.js' scale-one PageViewport for native page inspection.
 * Crop origins, inherited rotation and UserUnit all affect the transformation. */
export function nativeViewport(info) {
  const media = info.media_box,
    crop = info.crop_box;
  if (
    ![media, crop].every(
      (box) => Array.isArray(box) && box.length === 4 && box.every(Number.isFinite),
    )
  )
    throw new Error('The PDF page has invalid visible bounds.');
  const normalize = ([x1, y1, x2, y2]) => [
    Math.min(x1, x2),
    Math.min(y1, y2),
    Math.max(x1, x2),
    Math.max(y1, y2),
  ];
  const mediaBounds = normalize(media),
    cropBounds = normalize(crop),
    intersection = [
      Math.max(mediaBounds[0], cropBounds[0]),
      Math.max(mediaBounds[1], cropBounds[1]),
      Math.min(mediaBounds[2], cropBounds[2]),
      Math.min(mediaBounds[3], cropBounds[3]),
    ];
  // PDF.js falls back to MediaBox for an empty/outside CropBox. Keep an
  // existing interoperable PDF editable even when its producer wrote that box.
  const box =
    intersection[2] > intersection[0] && intersection[3] > intersection[1]
      ? intersection
      : mediaBounds;
  const unit = info.user_unit ?? 1,
    rotation = (((info.rotation || 0) % 360) + 360) % 360;
  if (
    box[2] <= box[0] ||
    box[3] <= box[1] ||
    !Number.isFinite(unit) ||
    unit <= 0 ||
    ![0, 90, 180, 270].includes(rotation)
  )
    throw new Error('Unsupported PDF page transform.');
  const [a, b, c, d] = {
    0: [1, 0, 0, -1],
    90: [0, 1, 1, 0],
    180: [-1, 0, 0, 1],
    270: [0, -1, -1, 0],
  }[rotation];
  const cx = (box[0] + box[2]) / 2,
    cy = (box[1] + box[3]) / 2;
  const width = (rotation % 180 ? box[3] - box[1] : box[2] - box[0]) * unit;
  const height = (rotation % 180 ? box[2] - box[0] : box[3] - box[1]) * unit;
  return {
    width,
    height,
    rotation,
    transform: [
      a * unit,
      b * unit,
      c * unit,
      d * unit,
      width / 2 - a * unit * cx - c * unit * cy,
      height / 2 - b * unit * cx - d * unit * cy,
    ],
  };
}

async function readPdf(file, assets, onProgress, remaining, selected, options) {
  checkAbort(options.signal);
  const state = renderState(assets),
    sourceId = options.sourceId || crypto.randomUUID();
  const key = sourceId;
  try {
    return await state.documents.with(
      key,
      () => sourceResource(file, options.signal, state),
      async ({ pdf: original }) => {
        checkAbort(options.signal);
        if (original.isPureXfa)
          throw new Error('This PDF uses XFA forms. Print it to a standard PDF before importing.');
        if (original.numPages > remaining)
          throw new Error(
            `This PDF contains ${original.numPages} pages. The current project has room for ${remaining} more pages.`,
          );
        const indices = selected || Array.from({ length: original.numPages }, (_, index) => index);
        if (indices.some((index) => index >= original.numPages))
          throw new Error('A changed PDF page is missing from the source revision.');
        const reviews = new Map(),
          viewports = new Map();
        let sourceDocument,
          sourceDocumentPromise,
          lastMetadataProgress = -Infinity;
        const readMetadata = async (index) => {
          checkAbort(options.signal);
          const source = await original.getPage(index + 1);
          try {
            checkAbort(options.signal);
            const viewport = source.getViewport({ scale: 1 });
            viewports.set(index, viewport);
            let review = emptyReview();
            // Most PDFs contain no annotations. Avoid a second parser and full
            // byte copy entirely for these documents, retaining exact review
            // import for pages that do have annotations (including unsupported).
            const annotations = await source.getAnnotations({ intent: 'any' });
            checkAbort(options.signal);
            if (
              annotations.some(
                (annotation) =>
                  !annotation.subtype || isEditableNativeAnnotationSubtype(annotation.subtype),
              )
            ) {
              sourceDocumentPromise ||= (async () => {
                const document = await PDFDocument.load(await file.arrayBuffer());
                state.reviewParses++;
                return document;
              })();
              sourceDocument = await sourceDocumentPromise;
              checkAbort(options.signal);
              review = readNativeAnnotations(sourceDocument.getPage(index), viewport);
            }
            reviews.set(index, review);
            state.metadataPages++;
          } finally {
            source.cleanup();
          }
        };
        // Batch independent metadata requests to amortize cross-worker round
        // trips while bounding live page work. Every batch settles before the
        // document lease can close, including cancellation and malformed pages.
        for (let position = 0; position < indices.length; position += 8) {
          checkAbort(options.signal);
          const batch = indices.slice(position, position + 8),
            now = performance.now();
          if (
            position === 0 ||
            position + batch.length === indices.length ||
            now - lastMetadataProgress >= 60
          ) {
            lastMetadataProgress = now;
            onProgress(
              `Reading ${file.name || 'PDF'}: page ${batch[0] + 1} of ${original.numPages}`,
              position / Math.max(1, indices.length),
            );
          }
          const completed = await Promise.allSettled(batch.map(readMetadata)),
            failure = completed.find((result) => result.status === 'rejected');
          if (failure) throw failure.reason;
          if ((position + batch.length) % 32 === 0)
            await new Promise((resolve) => setTimeout(resolve, 0));
        }
        checkAbort(options.signal);
        await persistPdfSource(file, assets, sourceId, options);
        const allReviews = new Map(
          (options.previousPages || []).map((page) => [
            page.pdfPage,
            { ...emptyReview(), importedIds: page.pdfImportedAnnotationIds || [] },
          ]),
        );
        for (const [index, review] of reviews) allReviews.set(index, review);
        recordReviews(state, sourceId, allReviews);
        const pages = [];
        if (options.lazy) {
          for (const index of indices)
            pages.push(
              pageModel(sourceId, file, index, viewports.get(index), reviews.get(index), true),
            );
        } else {
          // Legacy eager consumers still receive the same PNG-backed model.
          let renderedPdf = original;
          if ([...reviews.values()].some((review) => review.importedIds.length)) {
            for (const [index, review] of reviews)
              stripManagedAnnotations(sourceDocument.getPage(index), review.importedIds);
            renderedPdf = await openRenderedPdf(
              new Blob([await sourceDocument.save({ updateFieldAppearances: false })], {
                type: 'application/pdf',
              }),
              options.signal,
              state,
            );
          }
          try {
            for (const [position, index] of indices.entries()) {
              checkAbort(options.signal);
              onProgress(
                `Importing ${file.name || 'PDF'}: page ${index + 1} of ${original.numPages}`,
                position / Math.max(1, indices.length),
              );
              const rendered = await renderSourcePage(await renderedPdf.getPage(index + 1), 200, {
                signal: options.signal,
                state,
              });
              const canvas = imageDataCanvas(rendered);
              try {
                const rasterId = await assets.put(await canvasBlob(canvas));
                state.pngAssets++;
                pages.push(
                  pageModel(
                    sourceId,
                    file,
                    index,
                    viewports.get(index),
                    reviews.get(index),
                    false,
                    rasterId,
                  ),
                );
              } finally {
                canvas.width = canvas.height = 1;
              }
            }
          } finally {
            if (renderedPdf !== original) await renderedPdf.loadingTask.destroy();
          }
        }
        checkAbort(options.signal);
        return { pdfSourceId: sourceId, pages, pageCount: original.numPages };
      },
    );
  } catch (error) {
    await state.documents.delete(key);
    throw error;
  } finally {
    // Eager consumers predate the explicit render-cache lifecycle. Preserve
    // their import-and-release behavior; lazy app sessions own retained docs.
    if (!options.lazy) await state.documents.delete(key);
  }
}

/** Re-render current source content for export, excluding editable imported
 * appearances. Consecutive pages share one parsed PDF.js document. */
export async function rasterizePdfPage(page, assets, dpi, { signal } = {}) {
  checkAbort(signal);
  const sourceId = page.pdfSourceId,
    state = renderState(assets);
  const selection = renderSelection(state, page, sourceId);
  return renderedSource(assets, sourceId, selection, async (pdf, state, rendering = {}) => {
    checkAbort(signal);
    if (!Number.isInteger(page.pdfPage) || page.pdfPage < 0 || page.pdfPage >= pdf.numPages)
      throw new Error('The original PDF page is missing.');
    return renderSourcePage(await pdf.getPage(page.pdfPage + 1), clamp(dpi, 72, 600), {
      signal,
      state,
      ...rendering,
    });
  });
}
function copiedPreview(image, maxSide, originalWidth, originalHeight) {
  const scale = maxSide > 0 ? Math.min(1, maxSide / Math.max(image.width, image.height)) : 1;
  if (scale === 1) return { ...image, pixels: image.pixels.slice(), originalWidth, originalHeight };
  const source = imageDataCanvas(image),
    target = makeCanvas(
      Math.max(1, Math.floor(image.width * scale)),
      Math.max(1, Math.floor(image.height * scale)),
    );
  try {
    const context = target.getContext('2d', { willReadFrequently: true });
    context.imageSmoothingQuality = 'high';
    context.drawImage(source, 0, 0, target.width, target.height);
    return {
      width: target.width,
      height: target.height,
      pixels: context.getImageData(0, 0, target.width, target.height).data,
      natural: image.natural,
      originalWidth,
      originalHeight,
    };
  } finally {
    source.width = source.height = target.width = target.height = 1;
  }
}
/** Preview the immutable visual backing at the requested display resolution.
 * Returned pixels are owned by the caller and may safely be transferred. */
export async function renderPdfPagePreview(page, assets, maxSide = 0, { signal } = {}) {
  if (!Number.isFinite(maxSide) || maxSide < 0) throw new Error('Invalid PDF preview size.');
  checkAbort(signal);
  const state = renderState(assets),
    sourceId = page.sourceId;
  const selection = renderSelection(state, page, sourceId),
    key = `${selection.key}:page:${page.pdfPage}`;
  const required = maxSide || Math.max(page.width, page.height),
    generation = state.generation;
  let cached = state.images.get(key);
  if (cached && cached.resolution >= required) {
    state.images.delete(key);
    state.images.set(key, cached);
    state.previewHits++;
    return copiedPreview(cached.image, maxSide, page.width, page.height);
  }
  // Deduplicate concurrent requests for this immutable page; a larger request
  // can follow the smaller result without duplicating identical work.
  const pending = state.imageJobs.get(key);
  if (pending) {
    try {
      const image = await waitForPreview(pending.promise, signal);
      checkAbort(signal);
      if (pending.resolution >= required) {
        // Share the completed work even when it exceeds the retained-pixel
        // budget or its project was retired while it ran. Every caller gets a
        // transferable copy; no retired cache is reopened or repopulated.
        state.previewHits++;
        return copiedPreview(image, maxSide, page.width, page.height);
      }
    } catch (error) {
      checkAbort(signal);
      // A cancelled offscreen request must not poison a new visible request
      // that happened to share its in-flight render.
      if (!pending.signal?.aborted) throw error;
    }
    if (generation !== state.generation)
      throw new DOMException('The PDF preview session was closed.', 'AbortError');
    return renderPdfPagePreview(page, assets, maxSide, { signal });
  }
  const job = renderedSource(assets, sourceId, selection, async (pdf, state, rendering = {}) => {
    checkAbort(signal);
    if (!Number.isInteger(page.pdfPage) || page.pdfPage < 0 || page.pdfPage >= pdf.numPages)
      throw new Error('The original PDF page is missing.');
    return renderSourcePage(await pdf.getPage(page.pdfPage + 1), 200, {
      maxSide,
      signal,
      state,
      preview: true,
      ...rendering,
    });
  });
  state.imageJobs.set(key, { promise: job, signal, resolution: required });
  try {
    const image = await job;
    checkAbort(signal);
    const bytes = image.pixels.byteLength;
    if (generation === state.generation && bytes <= PREVIEW_CACHE_BYTES) {
      const old = state.images.get(key);
      if (old) state.imageBytes -= old.image.pixels.byteLength;
      state.images.delete(key);
      state.images.set(key, { image, resolution: required });
      state.imageBytes += bytes;
      while (state.images.size > PREVIEW_CACHE_PAGES || state.imageBytes > PREVIEW_CACHE_BYTES) {
        const oldest = state.images.keys().next().value;
        state.imageBytes -= state.images.get(oldest).image.pixels.byteLength;
        state.images.delete(oldest);
      }
    }
    return copiedPreview(image, maxSide, page.width, page.height);
  } finally {
    if (state.imageJobs.get(key)?.promise === job) state.imageJobs.delete(key);
  }
}
function position(g, p) {
  return { x: g.left + p[0] * g.width, y: g.bottom + (1 - p[1]) * g.height };
}
function drawOcr(page, words, g, font) {
  if (!words?.length) return;
  const fontKey = page.node.newFontDictionary('OCR', font.ref);
  for (const word of words) {
    if (!word.text?.trim()) continue;
    if (
      typeof word.text !== 'string' ||
      word.text.length > 100000 ||
      [word.x, word.y, word.width, word.height].some((v) => !Number.isFinite(v)) ||
      word.x < 0 ||
      word.y < 0 ||
      word.width <= 0 ||
      word.height <= 0 ||
      word.x + word.width > 1.001 ||
      word.y + word.height > 1.001
    )
      throw new Error('Invalid recognized text coordinates.');
    const p = position(g, [word.x, word.y + word.height * 0.84]),
      size = Math.max(0.1, word.height * g.height * 0.85),
      textWidth = font.widthOfTextAtSize(word.text, size);
    if (textWidth <= 0) continue;
    // One word is one positioned run. maxWidth would wrap text and change boxes.
    const horizontal = (word.width * g.width) / textWidth;
    page.pushOperators(
      pushGraphicsState(),
      beginText(),
      setFontAndSize(fontKey, size),
      setTextRenderingMode(TextRenderingMode.Invisible),
      setTextMatrix(horizontal, 0, 0, 1, p.x, p.y),
      showText(font.encodeText(word.text)),
      endText(),
      popGraphicsState(),
    );
  }
}
function originalPhysicalSize(source, width, height) {
  if (source.pdfWidth > 0 && source.pdfHeight > 0) {
    const odd = source.rotation % 180 !== 0;
    const size = odd ? [source.pdfHeight, source.pdfWidth] : [source.pdfWidth, source.pdfHeight];
    // Cropping may alter aspect/extent. Uncropped pages retain their PDF size.
    if (!source.crop && !source.adjustments.deskew) return size;
  }
  return null;
}

/** Preserve source vectors unless pixel edits/redactions/unsupported appearances require rasterization. */
export async function assemblePdf(
  document,
  assets,
  renderPage,
  onProgress = () => {},
  { redactedSourceIds = [] } = {},
) {
  if (!document.pages.length) throw new Error('Add at least one page before exporting.');
  const options = document.export,
    pdf = await PDFDocument.create();
  pdf.registerFontkit(fontkit);
  pdf.setTitle(document.title);
  pdf.setAuthor(options.author || '');
  pdf.setSubject(options.subject || '');
  pdf.setCreator('Pdf Studio');
  pdf.setProducer('Pdf Studio / PDF-lib');
  pdf.setLanguage(options.language || 'en');
  const response = await fetch(new URL('vendor/DejaVuSans.ttf', globalThis.document.baseURI));
  if (!response.ok)
    throw new Error('The PDF font could not be loaded. Reload the application and try again.');
  const fontBytes = new Uint8Array(await response.arrayBuffer());
  let font;
  const ensureFont = async () =>
    font || (font = await pdf.embedFont(fontBytes, { subset: !!options.flattenAnnotations }));
  const originalPdfs = new Map();
  // Page resource dictionaries can reference hidden objects shared with another
  // page. Once any page of a source is redacted, no original object from that
  // source may be copied indirectly through a different exported page. Callers
  // exporting a selection carry the full project's source IDs into this scope.
  const redactedSources = new Set([
    ...redactedSourceIds,
    ...document.pages
      .filter(hasRedactions)
      .map((page) => page.pdfSourceId)
      .filter(Boolean),
  ]);
  for (let index = 0; index < document.pages.length; index++) {
    const source = document.pages[index];
    validateAnnotations(source.annotations);
    onProgress(
      `Exporting page ${index + 1} of ${document.pages.length}`,
      index / document.pages.length,
    );
    if (![0, 90, 180, 270].includes(source.rotation)) throw new Error('Invalid page rotation.');
    const redacted = hasRedactions(source),
      odd = source.rotation % 180 !== 0;
    let width = odd ? source.height : source.width,
      height = odd ? source.width : source.height,
      physical = originalPhysicalSize(source, width, height);
    let vector =
        !!source.pdfSourceId && !isEdited(source) && !redactedSources.has(source.pdfSourceId),
      originalPage,
      rotation,
      box;
    if (vector) {
      if (!originalPdfs.has(source.pdfSourceId)) {
        try {
          originalPdfs.set(
            source.pdfSourceId,
            await loadVectorSource(await assets.get(source.pdfSourceId), fontBytes),
          );
        } catch (error) {
          originalPdfs.set(source.pdfSourceId, { reason: error.message });
        }
      }
      const original = originalPdfs.get(source.pdfSourceId);
      if (original.reason) vector = false;
      else {
        if (
          !Number.isInteger(source.pdfPage) ||
          source.pdfPage < 0 ||
          source.pdfPage >= original.document.getPageCount()
        )
          throw new Error('The original PDF page is missing.');
        originalPage = vectorPageForView(original, source.pdfPage, source.pdfImportedAnnotationIds);
        vector = !pageNeedsRaster(originalPage);
        try {
          box = visibleBox(originalPage);
          physical = nativePageSize(originalPage);
          if (odd) physical.reverse();
          [width, height] = physical;
          rotation = (((originalPage.getRotation().angle + source.rotation) % 360) + 360) % 360;
        } catch (error) {
          if (vector) throw error;
          // PDF.js may render malformed native geometry. Copy links only when
          // the source-to-output coordinate transform can be established.
          box = null;
        }
      }
    }
    let prepared;
    if (!vector) {
      prepared = await renderPage(source, { dpi: options.dpi });
      width = prepared.width;
      height = prepared.height;
      if (prepared.physicalWidth > 0 && prepared.physicalHeight > 0)
        physical = [prepared.physicalWidth, prepared.physicalHeight];
    }
    const g = pageGeometry(width, height, options, physical),
      page = pdf.addPage([g.pageWidth, g.pageHeight]);
    page.drawRectangle({
      x: 0,
      y: 0,
      width: g.pageWidth,
      height: g.pageHeight,
      color: rgb(1, 1, 1),
    });
    if (vector) {
      // Empty PDF pages can legitimately have no Contents stream.
      if (originalPage.node.Contents()) {
        const embedded = await pdf.embedPage(originalPage, box);
        const rawWidth = rotation % 180 ? g.height : g.width,
          rawHeight = rotation % 180 ? g.width : g.height;
        const x = g.left + (rotation === 180 || rotation === 270 ? g.width : 0),
          y = g.bottom + (rotation === 90 || rotation === 180 ? g.height : 0);
        page.drawPage(embedded, {
          x,
          y,
          width: rawWidth,
          height: rawHeight,
          rotate: degrees(-rotation),
        });
      }
    } else {
      // Redacted pages contain only newly rasterized appearances. All overlays
      // are painted before the masks, and no OCR/source stream is copied.
      let raster = redacted ? paintAnnotations(prepared, source.annotations) : prepared;
      const target = exportRasterSize(raster.width, raster.height, g, options.dpi);
      raster = resizeRaster(raster, target.width, target.height);
      if (redacted) raster = burnRedactions(raster, source.annotations);
      const canvas = imageDataCanvas(raster),
        lossless = redacted || options.format === 'png' || source.adjustments.preset === 'bw';
      try {
        if (!lossless) {
          const context = canvas.getContext('2d');
          context.globalCompositeOperation = 'destination-over';
          context.fillStyle = '#fff';
          context.fillRect(0, 0, canvas.width, canvas.height);
        }
        const imageBytes = await (
          await canvasBlob(
            canvas,
            lossless ? 'image/png' : 'image/jpeg',
            clamp(options.quality, 25, 100) / 100,
          )
        ).arrayBuffer();
        const image = lossless ? await pdf.embedPng(imageBytes) : await pdf.embedJpg(imageBytes);
        page.drawImage(image, { x: g.left, y: g.bottom, width: g.width, height: g.height });
      } finally {
        canvas.width = canvas.height = 1;
      }
    }
    // A pristine native page may need a raster for an unsupported appearance.
    // Its links still have the same known native transform and remain usable.
    if (originalPage && box) copyUriLinks(originalPage, page, box, rotation, g);
    if (!redacted) {
      if (source.annotations.length) {
        if (options.flattenAnnotations)
          drawPdfAnnotations(page, source.annotations, g, await ensureFont());
        else await writeNativeAnnotations(page, source.annotations, g, await ensureFont());
      }
      if (source.ocr?.length) drawOcr(page, source.ocr, g, await ensureFont());
    }
    if (options.watermark)
      page.drawText(options.watermark, {
        x: g.pageWidth * 0.15,
        y: g.pageHeight * 0.5,
        font: await ensureFont(),
        size: Math.min(42, g.pageWidth / 12),
        color: rgb(0.35, 0.35, 0.35),
        opacity: 0.18,
        rotate: degrees(30),
      });
    if (options.pageNumbers) {
      const font = await ensureFont(),
        label = `${index + 1} / ${document.pages.length}`;
      page.drawText(label, {
        x: (g.pageWidth - font.widthOfTextAtSize(label, 9)) / 2,
        y: 10,
        font,
        size: 9,
        color: rgb(0.4, 0.4, 0.4),
      });
    }
  }
  return new Blob([await pdf.save({ useObjectStreams: true, addDefaultPage: false })], {
    type: 'application/pdf',
  });
}
