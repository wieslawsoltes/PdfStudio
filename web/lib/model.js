import {
  validateAnnotations,
  normalizeAnnotations,
  normalizeReviewIdentities,
  rotateAnnotation,
} from './annotations.js';

/** Persistent, image-free document model. Original blobs live in AssetStore. */
import { budgetPipeline, pipelineDimensions } from './processing-geometry.js';
export const PROJECT_VERSION = 1;
export const MAX_PAGES = 10000;
export const DEFAULT_ADJUSTMENTS = Object.freeze({
  preset: 'original',
  brightness: 0,
  contrast: 0,
  saturation: 0,
  sharpen: 0,
  denoise: 0,
  shadow: 0,
  deskew: 0,
  exposure: 0,
  gamma: 100,
  temperature: 0,
  tint: 0,
  highlights: 0,
  shadows: 0,
  lens: 0,
  localContrast: 0,
  whiteBalance: 0,
});
export const DEFAULT_EXPORT = Object.freeze({
  paper: 'A4',
  quality: 90,
  dpi: 200,
  margins: 10,
  orientation: 'auto',
  pageNumbers: false,
  author: '',
  subject: '',
  watermark: '',
  format: 'jpeg',
  flattenAnnotations: false,
});
export function newDocument() {
  return {
    version: PROJECT_VERSION,
    id: crypto.randomUUID(),
    title: 'Untitled document',
    pages: [],
    export: { ...DEFAULT_EXPORT },
    modified: Date.now(),
  };
}
export function newPage(sourceId, name, width, height, extra = {}) {
  if (!Number.isInteger(width) || !Number.isInteger(height) || width < 1 || height < 1)
    throw new Error('Image dimensions must be positive integers.');
  return {
    id: crypto.randomUUID(),
    sourceId,
    name,
    width,
    height,
    rotation: 0,
    crop: null,
    cropAspect: 'auto',
    adjustments: { ...DEFAULT_ADJUSTMENTS },
    annotations: [],
    ocr: [],
    ...extra,
  };
}
export function isEdited(page) {
  return (
    !!page.crop ||
    Object.entries(DEFAULT_ADJUSTMENTS).some(([key, value]) => page.adjustments[key] !== value)
  );
}
export function clone(value) {
  return structuredClone(value);
}
export function clamp(value, min, max) {
  return Math.min(max, Math.max(min, Number(value) || 0));
}
export function validQuad(points) {
  if (
    !Array.isArray(points) ||
    points.length !== 4 ||
    points.some(
      (p) =>
        !Array.isArray(p) || p.length !== 2 || p.some((v) => !Number.isFinite(v) || v < 0 || v > 1),
    )
  )
    return false;
  let sign = 0,
    area = 0;
  for (let i = 0; i < 4; i++) {
    const a = points[i],
      b = points[(i + 1) % 4],
      c = points[(i + 2) % 4];
    const z = (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]);
    if (Math.abs(z) < 1e-5) return false;
    if (sign && Math.sign(z) !== sign) return false;
    sign = Math.sign(z);
    area += a[0] * b[1] - a[1] * b[0];
  }
  return sign > 0 && area > 0.002;
}
export function pipelineFor(page, width, height, maxPixels) {
  return pipelinePlan(page, width, height, maxPixels).settings;
}
/** Separate physical geometry from raster sampling limits used by the worker. */
export function pipelinePlan(page, width, height, maxPixels) {
  const a = page.adjustments;
  let outputSize = null;
  const aspect = {
    a4: 210 / 297,
    'a4-landscape': 297 / 210,
    letter: 8.5 / 11,
    'letter-landscape': 11 / 8.5,
  }[page.cropAspect];
  if (page.crop && aspect) {
    const points = page.crop.map(([x, y]) => [x * (width - 1), y * (height - 1)]);
    const distance = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1]);
    const w = Math.max(distance(points[0], points[1]), distance(points[3], points[2])),
      h = Math.max(distance(points[0], points[3]), distance(points[1], points[2]));
    // Preserve the estimated pixel area while imposing the known paper ratio.
    const area = Math.max(4, w * h),
      scale = Math.min(1, Math.sqrt((width * height) / area));
    outputSize = [
      Math.max(2, Math.round(Math.sqrt(area * aspect) * scale)),
      Math.max(2, Math.round(Math.sqrt(area / aspect) * scale)),
    ];
  }
  const settings = {
    quad: page.crop
      ? { points: page.crop.map(([x, y]) => ({ x: x * (width - 1), y: y * (height - 1) })) }
      : null,
    output_size: outputSize,
    rotation_quarters: (((page.rotation / 90) % 4) + 4) % 4,
    rotation_degrees: a.deskew || 0,
    lens: a.lens ? { k1: a.lens / 100, k2: 0 } : null,
    adjustments: {
      brightness: (a.brightness || 0) / 100,
      contrast: 1 + (a.contrast || 0) / 100,
      saturation: 1 + (a.saturation || 0) / 100,
      sharpness: (a.sharpen || 0) / 40,
      denoise: Math.round((a.denoise || 0) / 50),
      illumination: (a.shadow || 0) / 100,
      auto_levels: a.preset === 'auto',
      exposure: (a.exposure || 0) / 100,
      gamma: (a.gamma ?? 100) / 100,
      temperature: (a.temperature || 0) / 100,
      tint: (a.tint || 0) / 100,
      highlights: (a.highlights || 0) / 100,
      shadows: (a.shadows || 0) / 100,
      local_contrast: (a.localContrast || 0) / 100,
      white_balance: (a.whiteBalance || 0) / 100,
    },
    filter:
      a.preset === 'bw'
        ? 'black_white'
        : a.preset === 'grayscale'
          ? 'grayscale'
          : a.preset === 'color' || a.preset === 'auto'
            ? 'color'
            : 'original',
  };
  return {
    settings: budgetPipeline(settings, width, height, maxPixels),
    logicalSize: pipelineDimensions(settings, width, height).output,
  };
}
export function rotatePoint([x, y], quarterTurns) {
  for (let i = 0; i < ((quarterTurns % 4) + 4) % 4; i++) [x, y] = [1 - y, x];
  return [x, y];
}
export function rotatePage(page, degrees) {
  if (!Number.isFinite(degrees) || degrees % 90 !== 0)
    throw new Error('Page rotation must be a multiple of 90 degrees.');
  const turns = (((degrees / 90) % 4) + 4) % 4;
  page.rotation = (page.rotation + turns * 90) % 360;
  page.annotations = page.annotations.map((annotation) => rotateAnnotation(annotation, turns));
  page.ocr = [];
  page.ocrText = '';
}
export function validateDocument(value) {
  if (
    !value ||
    value.version !== PROJECT_VERSION ||
    !Array.isArray(value.pages) ||
    value.pages.length > MAX_PAGES
  )
    throw new Error('Unsupported or invalid Pdf Studio project.');
  const ids = new Set();
  for (const p of value.pages) {
    if (
      typeof p.id !== 'string' ||
      !p.id ||
      ids.has(p.id) ||
      typeof p.sourceId !== 'string' ||
      !p.sourceId
    )
      throw new Error('Invalid page identity.');
    ids.add(p.id);
    if (
      p.pdfLazyRaster != null &&
      (typeof p.pdfLazyRaster !== 'boolean' ||
        (p.pdfLazyRaster &&
          (typeof p.pdfSourceId !== 'string' ||
            p.sourceId !== p.pdfSourceId ||
            !Number.isSafeInteger(p.pdfPage) ||
            p.pdfPage < 0)))
    )
      throw new Error('Invalid PDF page backing.');
    if (
      !Number.isInteger(p.width) ||
      !Number.isInteger(p.height) ||
      p.width < 1 ||
      p.height < 1 ||
      p.width > 20000 ||
      p.height > 20000
    )
      throw new Error('Invalid page dimensions.');
    if (p.crop && !validQuad(p.crop)) throw new Error('Invalid page crop.');
    if (![0, 90, 180, 270].includes(p.rotation)) throw new Error('Invalid page rotation.');
    p.adjustments = { ...DEFAULT_ADJUSTMENTS, ...p.adjustments };
    const ranges = {
      brightness: [-100, 100],
      contrast: [-90, 100],
      saturation: [-100, 100],
      sharpen: [0, 100],
      denoise: [0, 100],
      shadow: [0, 100],
      deskew: [-15, 15],
      exposure: [-200, 200],
      gamma: [50, 200],
      temperature: [-100, 100],
      tint: [-100, 100],
      highlights: [-100, 100],
      shadows: [-100, 100],
      lens: [-10, 10],
      localContrast: [0, 100],
      whiteBalance: [0, 100],
    };
    for (const [key, [min, max]] of Object.entries(ranges))
      if (
        !Number.isFinite(p.adjustments[key]) ||
        p.adjustments[key] < min ||
        p.adjustments[key] > max
      )
        throw new Error('Invalid adjustment.');
    if (!['original', 'auto', 'color', 'grayscale', 'bw'].includes(p.adjustments.preset))
      throw new Error('Invalid scan preset.');
    p.cropAspect = p.cropAspect || 'auto';
    if (!['auto', 'a4', 'a4-landscape', 'letter', 'letter-landscape'].includes(p.cropAspect))
      throw new Error('Invalid perspective aspect.');
    validateAnnotations(p.annotations);
    p.annotations = normalizeAnnotations(p.annotations);
    if (
      p.pdfImportedAnnotationIds != null &&
      (!Array.isArray(p.pdfImportedAnnotationIds) ||
        p.pdfImportedAnnotationIds.length > 20000 ||
        p.pdfImportedAnnotationIds.some((id) => typeof id !== 'string' || id.length > 200))
    )
      throw new Error('Invalid imported annotation identity.');
    if (
      p.pdfViewport != null &&
      (!p.pdfViewport ||
        !Number.isFinite(p.pdfViewport.width) ||
        p.pdfViewport.width <= 0 ||
        !Number.isFinite(p.pdfViewport.height) ||
        p.pdfViewport.height <= 0 ||
        ![0, 90, 180, 270].includes(p.pdfViewport.rotation) ||
        !Array.isArray(p.pdfViewport.transform) ||
        p.pdfViewport.transform.length !== 6 ||
        p.pdfViewport.transform.some((value) => !Number.isFinite(value)) ||
        Math.abs(
          p.pdfViewport.transform[0] * p.pdfViewport.transform[3] -
            p.pdfViewport.transform[1] * p.pdfViewport.transform[2],
        ) < 1e-12)
    )
      throw new Error('Invalid imported PDF coordinate transform.');
    if (!Array.isArray(p.ocr)) throw new Error('Invalid recognized text.');
  }
  normalizeReviewIdentities(value.pages);
  value.title = String(value.title || 'Untitled document').slice(0, 250);
  if (value.pdfMetadata != null) {
    if (
      typeof value.pdfMetadata !== 'object' ||
      Array.isArray(value.pdfMetadata) ||
      Object.entries(value.pdfMetadata).some(
        ([key, text]) =>
          !['title', 'author', 'subject', 'keywords', 'creator', 'producer'].includes(key) ||
          typeof text !== 'string' ||
          text.length > 100000,
      )
    )
      throw new Error('Invalid PDF metadata override.');
  }
  value.export = { ...DEFAULT_EXPORT, ...value.export };
  for (const [key, choices] of Object.entries({
    paper: ['A3', 'A4', 'A5', 'Letter', 'Legal', 'original'],
    orientation: ['portrait', 'landscape', 'auto'],
    format: ['jpeg', 'png'],
  }))
    if (!choices.includes(value.export[key])) throw new Error('Invalid export setting.');
  for (const [key, [min, max]] of Object.entries({
    quality: [25, 100],
    dpi: [72, 600],
    margins: [0, 80],
  }))
    if (!Number.isFinite(value.export[key]) || value.export[key] < min || value.export[key] > max)
      throw new Error('Invalid export setting.');
  if (
    typeof value.export.pageNumbers !== 'boolean' ||
    typeof value.export.flattenAnnotations !== 'boolean'
  )
    throw new Error('Invalid export setting.');
  for (const key of ['author', 'subject', 'watermark']) {
    if (typeof value.export[key] !== 'string') throw new Error('Invalid export setting.');
    value.export[key] = value.export[key].slice(0, 500);
  }
  return value;
}
export class History {
  constructor(document, limit = 80) {
    this.document = clone(document);
    this.undoStack = [];
    this.redoStack = [];
    this.limit = limit;
  }
  change(label, mutator) {
    const next = clone(this.document);
    mutator(next);
    if (JSON.stringify(next) === JSON.stringify(this.document)) return false;
    return this.commit(label, next);
  }
  /** Commit an immutable revision. Callers replace every container they edit. */
  commit(label, next) {
    if (next === this.document) return false;
    next = { ...next, modified: Date.now() };
    this.undoStack.push({ label, document: this.document });
    if (this.undoStack.length > this.limit) this.undoStack.shift();
    this.document = next;
    this.redoStack = [];
    return true;
  }
  undo() {
    const previous = this.undoStack.pop();
    if (!previous) return false;
    this.redoStack.push({ label: previous.label, document: this.document });
    this.document = previous.document;
    return true;
  }
  redo() {
    const next = this.redoStack.pop();
    if (!next) return false;
    this.undoStack.push({ label: next.label, document: this.document });
    this.document = next.document;
    return true;
  }
  replace(document) {
    this.document = clone(validateDocument(document));
    this.undoStack = [];
    this.redoStack = [];
  }
}
