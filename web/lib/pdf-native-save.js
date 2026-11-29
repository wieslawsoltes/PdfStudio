import { PDFDocument, PDFName, PDFDict, degrees } from 'pdf-lib';
import fontkit from '@pdf-lib/fontkit';
import { isEdited } from './model.js';
import { hasRedactions, rotateAnnotation } from './annotations.js';
import { visibleBox } from './pdf-source.js';
import { reconcileNativeAnnotations } from './pdf-review-save.js';
import { reorderPageLabels } from './pdf-page-labels.js';

/** Whether pages can be saved in their original object graph, without re-layout. */
export function originalSaveCandidate(document) {
  const sourceId = document.pages[0]?.pdfSourceId;
  return (
    !!sourceId &&
    document.pages.every(
      (page) =>
        page.pdfSourceId === sourceId &&
        !isEdited(page) &&
        !hasRedactions(page) &&
        !page.ocr?.length,
    ) &&
    new Set(document.pages.map((page) => page.pdfPage)).size === document.pages.length
  );
}

export function hasDigitalSignatures(pdf) {
  for (const [, object] of pdf.context.enumerateIndirectObjects()) {
    if (
      object instanceof PDFDict &&
      (object.has(PDFName.of('ByteRange')) || object.get(PDFName.of('Type'))?.toString() === '/Sig')
    )
      return true;
  }
  return false;
}

const METADATA_KEYS = Object.freeze([
  'title',
  'author',
  'subject',
  'keywords',
  'creator',
  'producer',
]);

function requestedMetadata(document) {
  const patch = document.pdfMetadata;
  if (
    patch != null &&
    (typeof patch !== 'object' ||
      Array.isArray(patch) ||
      Object.entries(patch).some(
        ([key, value]) =>
          !METADATA_KEYS.includes(key) || typeof value !== 'string' || value.length > 100000,
      ))
  )
    throw new Error('Invalid PDF metadata patch.');
  const metadata = { ...patch };
  // Export fields historically default to empty. Preserve original information
  // unless the user supplies an override, while pdfMetadata supports explicit
  // empty values for clearing existing information.
  for (const key of ['author', 'subject']) {
    const value = document.export?.[key];
    if (typeof value === 'string' && value.length) metadata[key] = value;
  }
  return metadata;
}

function metadataChanges(pdf, document) {
  const getters = {
    title: () => pdf.getTitle(),
    author: () => pdf.getAuthor(),
    subject: () => pdf.getSubject(),
    keywords: () => pdf.getKeywords(),
    creator: () => pdf.getCreator(),
    producer: () => pdf.getProducer(),
  };
  return Object.entries(requestedMetadata(document)).filter(
    ([key, value]) => value !== (getters[key]() || ''),
  );
}

/**
 * Save the existing catalog, page dictionaries, forms, outlines, attachments and
 * unknown annotations intact. Managed review annotations are the only replaced
 * objects. Re-layout, redaction and scan effects use the separate export path.
 * Font loading is injected so this API also works outside the browser.
 */
export async function saveOriginalPdf(
  document,
  assets,
  { loadFont, allowSignatureInvalidation = false } = {},
) {
  if (!originalSaveCandidate(document)) return null;
  const original = await assets.get(document.pages[0].pdfSourceId);
  const bytes = new Uint8Array(await original.arrayBuffer());
  const pdf = await PDFDocument.load(bytes, { updateMetadata: false });
  const pages = pdf.getPages();
  // Extraction/mixed-source assembly has different document-level semantics.
  // Never claim to retain a complete form/catalog for a partial page set.
  if (pages.length !== document.pages.length || document.pages.some((p) => !pages[p.pdfPage]))
    return null;
  const metadata = metadataChanges(pdf, document);
  const changed =
    metadata.length > 0 ||
    document.pages.some(
      (page, index) =>
        page.rotation !== 0 ||
        page.pdfPage !== index ||
        JSON.stringify(page.annotations) !== page.pdfAnnotationBaseline,
    );
  if (!changed) return new Blob([bytes], { type: 'application/pdf' });
  if (hasDigitalSignatures(pdf) && !allowSignatureInvalidation)
    throw new Error(
      'This PDF contains a digital signature. Editing its signed contents would invalidate that signature; open an unsigned original to make content changes.',
    );
  for (const [key, value] of metadata) {
    if (key === 'title') pdf.setTitle(value);
    else if (key === 'author') pdf.setAuthor(value);
    else if (key === 'subject') pdf.setSubject(value);
    else if (key === 'keywords') pdf.setKeywords([value]);
    else if (key === 'creator') pdf.setCreator(value);
    else pdf.setProducer(value);
  }
  let font;
  const ensureFont = async () => {
    if (!font) {
      if (!loadFont) throw new Error('A Unicode font is required to save review annotations.');
      pdf.registerFontkit(fontkit);
      font = await pdf.embedFont(await loadFont(), { subset: false });
    }
    return font;
  };
  for (const source of document.pages) {
    const page = pages[source.pdfPage];
    const rotation = (((page.getRotation().angle + source.rotation) % 360) + 360) % 360;
    if (source.rotation) page.setRotation(degrees(rotation));
    if (JSON.stringify(source.annotations) === source.pdfAnnotationBaseline && !source.rotation)
      continue;
    const box = visibleBox(page);
    const geometry = {
      left: box.left,
      bottom: box.bottom,
      width: box.right - box.left,
      height: box.top - box.bottom,
      pageWidth: page.getWidth(),
      pageHeight: page.getHeight(),
    };
    // Review geometry is normalized in the rotated PDF.js viewport. Convert
    // it back to unrotated PDF user space before writing native annotations.
    let baseline;
    try {
      baseline = JSON.parse(source.pdfAnnotationBaseline || '[]');
    } catch {
      throw new Error('The imported PDF review baseline is invalid. Reopen the source PDF.');
    }
    await reconcileNativeAnnotations(page, source.annotations, geometry, ensureFont, {
      baseline,
      importedIds: source.pdfImportedAnnotationIds,
      transform: (annotation) => rotateAnnotation(annotation, -rotation / 90),
      toBaseline: (annotation) => rotateAnnotation(annotation, -source.rotation / 90),
    });
  }
  if (document.pages.some((page, index) => page.pdfPage !== index)) {
    // Moving leaves out of nested /Pages nodes also changes their inheritance
    // chain. Capture the effective inheritable entries for every leaf before
    // changing any parent, retaining raw references and complete dictionaries.
    const inheritedNames = ['MediaBox', 'CropBox', 'Resources', 'Rotate'].map((name) =>
      PDFName.of(name),
    );
    const inheritedEntries = pages.map((page) =>
      inheritedNames.map((name) => [name, page.node.getInheritableAttribute(name)]),
    );
    const tree = pdf.catalog.Pages();
    const parent = pdf.catalog.get(PDFName.of('Pages'));
    reorderPageLabels(
      pdf,
      document.pages.map((page) => page.pdfPage),
    );
    tree.set(
      PDFName.of('Kids'),
      pdf.context.obj(document.pages.map((page) => pages[page.pdfPage].ref)),
    );
    tree.set(PDFName.of('Count'), pdf.context.obj(document.pages.length));
    for (const [index, page] of pages.entries()) {
      for (const [name, value] of inheritedEntries[index]) if (value) page.node.set(name, value);
      page.node.set(PDFName.of('Parent'), parent);
    }
  }
  return new Blob([await pdf.save({ updateFieldAppearances: false, useObjectStreams: true })], {
    type: 'application/pdf',
  });
}
