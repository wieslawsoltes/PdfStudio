/** Only immutable source data and pixel-affecting processing settings identify
 * OCR input. Recognized words, review overlays, names and selection do not. */
export function ocrSourceKey(page, maxSide = 2600) {
  return JSON.stringify({
    version: 1,
    sourceId: page.sourceId,
    pdfSourceId: page.pdfSourceId || null,
    pdfPage: page.pdfPage ?? null,
    pdfLazyRaster: !!page.pdfLazyRaster,
    width: page.width,
    height: page.height,
    pdfWidth: page.pdfWidth ?? null,
    pdfHeight: page.pdfHeight ?? null,
    pdfRotation: page.pdfRotation ?? null,
    pdfImportedAnnotationIds: page.pdfImportedAnnotationIds || [],
    rotation: page.rotation,
    crop: page.crop,
    cropAspect: page.cropAspect || 'auto',
    adjustments: page.adjustments,
    maxSide,
  });
}
