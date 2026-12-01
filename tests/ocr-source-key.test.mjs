import test from 'node:test';
import assert from 'node:assert/strict';
import { ocrSourceKey } from '../web/lib/ocr-source-key.js';
import { newPage } from '../web/lib/model.js';

function fixture() {
  return {
    ...newPage('image-a', 'Scan', 1200, 1600),
    pdfSourceId: 'pdf-a',
    pdfPage: 4,
    pdfLazyRaster: true,
    pdfWidth: 600,
    pdfHeight: 800,
    pdfRotation: 0,
    pdfImportedAnnotationIds: ['review-a'],
  };
}

test('OCR identities change for every source or pixel-processing revision', () => {
  const page = fixture(),
    key = ocrSourceKey(page);
  for (const patch of [
    { sourceId: 'image-b' },
    { pdfSourceId: 'pdf-b' },
    { pdfPage: 5 },
    { pdfLazyRaster: false },
    { width: 1300 },
    { height: 1700 },
    { pdfWidth: 610 },
    { pdfHeight: 810 },
    { pdfRotation: 90 },
    { pdfImportedAnnotationIds: ['review-b'] },
    { rotation: 90 },
    { cropAspect: 'a4' },
    {
      crop: [
        [0.1, 0],
        [1, 0],
        [1, 1],
        [0.1, 1],
      ],
    },
    { adjustments: { ...page.adjustments, brightness: 12 } },
  ])
    assert.notEqual(ocrSourceKey({ ...page, ...patch }), key, JSON.stringify(patch));
  assert.notEqual(ocrSourceKey(page, 1300), key);
});

test('OCR results, duplicate page identity and review overlays reuse the same source recipe', () => {
  const page = fixture();
  assert.equal(
    ocrSourceKey({
      ...page,
      id: 'duplicate-page',
      name: 'Renamed',
      annotations: [{ type: 'note', text: 'Review' }],
      ocr: [{ text: 'Recognized', confidence: 95 }],
      ocrText: 'Recognized',
      selected: true,
    }),
    ocrSourceKey(page),
  );
});
