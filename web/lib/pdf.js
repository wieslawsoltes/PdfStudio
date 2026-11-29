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
import { newPage, isEdited, clamp } from './model.js';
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
  visibleBox,
  nativePageSize,
  pageNeedsRaster,
  copyUriLinks,
} from './pdf-source.js';
import { browserPixelBudget } from './processing-geometry.js';
import {
  drawPdfAnnotations,
  writeNativeAnnotations,
  readNativeAnnotations,
  stripManagedAnnotations,
} from './pdf-annotations.js';
export { pageGeometry, exportRasterSize } from './pdf-layout.js';

let rendererPromise;
export async function pdfRenderer() {
  if (!rendererPromise)
    rendererPromise = import(new URL('vendor/pdf.mjs', document.baseURI).href).then((pdfjs) => {
      pdfjs.GlobalWorkerOptions.workerSrc = new URL('vendor/pdf.worker.mjs', document.baseURI).href;
      return pdfjs;
    });
  return rendererPromise;
}
async function openRenderedPdf(blob) {
  const pdfjs = await pdfRenderer();
  const task = pdfjs.getDocument({
    data: new Uint8Array(await blob.arrayBuffer()),
    isEvalSupported: false,
    cMapUrl: new URL('vendor/cmaps/', document.baseURI).href,
    cMapPacked: true,
    standardFontDataUrl: new URL('vendor/standard_fonts/', document.baseURI).href,
    wasmUrl: new URL('vendor/pdfjs-wasm/', document.baseURI).href,
  });
  try {
    return await task.promise;
  } catch (error) {
    await task.destroy();
    throw error;
  }
}
async function renderSourcePage(source, dpi) {
  const natural = source.getViewport({ scale: 1 });
  const scale = Math.min(
    dpi / 72,
    Math.sqrt(Math.min(MAX_EXPORT_PIXELS, browserPixelBudget()) / (natural.width * natural.height)),
  );
  const viewport = source.getViewport({ scale }),
    canvas = makeCanvas(
      Math.max(1, Math.floor(viewport.width)),
      Math.max(1, Math.floor(viewport.height)),
    );
  try {
    await source.render({
      canvasContext: canvas.getContext('2d'),
      canvas,
      viewport,
      background: '#fff',
    }).promise;
    return {
      width: canvas.width,
      height: canvas.height,
      pixels: canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data,
      natural,
    };
  } finally {
    source.cleanup();
    canvas.width = canvas.height = 1;
  }
}
export async function importPdf(file, assets, onProgress = () => {}, remaining = 500) {
  return (await readPdf(file, assets, onProgress, remaining)).pages;
}

/** Import a new immutable source revision, rasterizing only the changed source pages. */
export async function revisePdf(file, assets, pageIndices, onProgress = () => {}) {
  if (
    !Array.isArray(pageIndices) ||
    pageIndices.some((index) => !Number.isInteger(index) || index < 0)
  )
    throw new Error('PDF revision page indices must be nonnegative integers.');
  return readPdf(
    file,
    assets,
    onProgress,
    500,
    [...new Set(pageIndices)].sort((a, b) => a - b),
  );
}

async function readPdf(file, assets, onProgress, remaining, selected = null) {
  const original = await openRenderedPdf(file);
  let renderedPdf = original;
  const pages = [];
  try {
    if (original.isPureXfa)
      throw new Error('This PDF uses XFA forms. Print it to a standard PDF before importing.');
    if (original.numPages > remaining)
      throw new Error(
        `This PDF contains ${original.numPages} pages. A project supports up to 500 pages.`,
      );
    const indices = selected || Array.from({ length: original.numPages }, (_, index) => index);
    if (indices.some((index) => index >= original.numPages))
      throw new Error('A changed PDF page is missing from the source revision.');
    if (!indices.length)
      return { pdfSourceId: await assets.put(file), pages: [], pageCount: original.numPages };
    const sourceDocument = await PDFDocument.load(await file.arrayBuffer());
    const reviews = [];
    for (const index of indices) {
      const source = await original.getPage(index + 1);
      const review = readNativeAnnotations(
        sourceDocument.getPage(index),
        source.getViewport({ scale: 1 }),
      );
      reviews[index] = review;
      stripManagedAnnotations(sourceDocument.getPage(index), review.importedIds);
      source.cleanup();
    }
    if (reviews.some((review) => review.importedIds.length))
      renderedPdf = await openRenderedPdf(
        new Blob([await sourceDocument.save({ updateFieldAppearances: false })], {
          type: 'application/pdf',
        }),
      );
    const pdfSourceId = await assets.put(file);
    for (const [position, index] of indices.entries()) {
      onProgress(
        `Importing ${file.name || 'PDF'}: page ${index + 1} of ${renderedPdf.numPages}`,
        position / indices.length,
      );
      const source = await renderedPdf.getPage(index + 1),
        rotation = source.rotate,
        viewport = source.getViewport({ scale: 1 });
      const rendered = await renderSourcePage(source, 200),
        canvas = imageDataCanvas(rendered);
      try {
        const sourceId = await assets.put(await canvasBlob(canvas));
        pages.push(
          newPage(
            sourceId,
            `${String(file.name || 'Document').replace(/\.pdf$/i, '')} · ${index + 1}`,
            rendered.width,
            rendered.height,
            {
              pdfSourceId,
              pdfPage: index,
              pdfWidth: rendered.natural.width,
              pdfHeight: rendered.natural.height,
              pdfRotation: rotation,
              pdfViewport: {
                width: viewport.width,
                height: viewport.height,
                rotation: viewport.rotation,
                transform: [...viewport.transform],
              },
              annotations: reviews[index].annotations,
              pdfAnnotationBaseline: JSON.stringify(reviews[index].annotations),
              pdfImportedAnnotationIds: reviews[index].importedIds,
              pdfImportWarnings: reviews[index].warnings,
            },
          ),
        );
      } finally {
        canvas.width = canvas.height = 1;
      }
    }
    return { pdfSourceId, pages, pageCount: original.numPages };
  } finally {
    if (renderedPdf !== original) await renderedPdf.loadingTask.destroy();
    await original.loadingTask.destroy();
  }
}

/** Re-render immutable source content, excluding editable imported appearances. */
export async function rasterizePdfPage(page, assets, dpi) {
  let blob = await assets.get(page.pdfSourceId);
  if (page.pdfImportedAnnotationIds?.length) {
    const editable = await PDFDocument.load(await blob.arrayBuffer());
    if (
      !Number.isInteger(page.pdfPage) ||
      page.pdfPage < 0 ||
      page.pdfPage >= editable.getPageCount()
    )
      throw new Error('The original PDF page is missing.');
    stripManagedAnnotations(editable.getPage(page.pdfPage), page.pdfImportedAnnotationIds);
    blob = new Blob([await editable.save({ updateFieldAppearances: false })], {
      type: 'application/pdf',
    });
  }
  const pdf = await openRenderedPdf(blob);
  try {
    if (!Number.isInteger(page.pdfPage) || page.pdfPage < 0 || page.pdfPage >= pdf.numPages)
      throw new Error('The original PDF page is missing.');
    return await renderSourcePage(await pdf.getPage(page.pdfPage + 1), clamp(dpi, 72, 600));
  } finally {
    await pdf.loadingTask.destroy();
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
        originalPage = original.document.getPage(source.pdfPage);
        stripManagedAnnotations(originalPage, source.pdfImportedAnnotationIds);
        vector = !pageNeedsRaster(originalPage);
        if (vector) {
          box = visibleBox(originalPage);
          physical = nativePageSize(originalPage);
          if (odd) physical.reverse();
          [width, height] = physical;
          rotation = (((originalPage.getRotation().angle + source.rotation) % 360) + 360) % 360;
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
      copyUriLinks(originalPage, page, box, rotation, g);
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
