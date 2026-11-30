import { PDFDocument, PDFName, PDFDict, degrees } from 'pdf-lib';
import fontkit from '@pdf-lib/fontkit';
import { isEdited } from './model.js';
import { hasRedactions, rotateAnnotation } from './annotations.js';
import { visibleBox } from './pdf-source.js';
import { reconcileNativeAnnotations } from './pdf-review-save.js';
import { reorderPageLabels } from './pdf-page-labels.js';
import { MAX_NATIVE_ASSEMBLY_BYTES } from './pdf-native-assembly.js';
import {
  annotationSourceIdentity,
  legacyAnnotationIdentities,
} from './pdf-annotation-identities.js';

/** Whether pages can be saved in their original object graph, without re-layout. */
export function originalSaveCandidate(document) {
  return (
    document.pages.length > 0 &&
    document.pages.every(
      (page) =>
        !!page.pdfSourceId &&
        Number.isSafeInteger(page.pdfPage) &&
        page.pdfPage >= 0 &&
        !isEdited(page) &&
        !hasRedactions(page) &&
        !page.ocr?.length,
    )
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

function metadataChanges(pdf, requested) {
  const getters = {
    title: () => pdf.getTitle(),
    author: () => pdf.getAuthor(),
    subject: () => pdf.getSubject(),
    keywords: () => pdf.getKeywords(),
    creator: () => pdf.getCreator(),
    producer: () => pdf.getProducer(),
  };
  return Object.entries(requested).filter(([key, value]) => value !== (getters[key]() || ''));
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
  {
    loadFont,
    allowSignatureInvalidation = false,
    assembleNative,
    onWarnings = () => {},
    sourcePageCount,
    compactSource,
  } = {},
) {
  if (!originalSaveCandidate(document)) return null;
  const metadataRequest = requestedMetadata(document),
    sourceId = document.pages[0].pdfSourceId,
    original = await assets.get(sourceId);
  if (
    !Number.isSafeInteger(original.size) ||
    original.size < 1 ||
    original.size > MAX_NATIVE_ASSEMBLY_BYTES
  )
    throw new Error('Native PDF saving supports up to 256 MB of source files per export.');
  let exportSource;
  const sourceForExport = () =>
    (exportSource ||= (async () => {
      // Only the app can prove that a source is its own append-only working
      // revision. Imported PDFs, including already-incremental signed files,
      // must keep their exact original bytes unless an edit was requested.
      const result = compactSource ? await compactSource(sourceId, original) : original;
      if (!(result instanceof Blob) || !result.size || result.size > MAX_NATIVE_ASSEMBLY_BYTES)
        throw new Error('Native PDF export returned an invalid source file.');
      return result;
    })());
  if (
    sourcePageCount &&
    !Object.keys(metadataRequest).length &&
    document.pages.every(
      (page, index) =>
        page.pdfSourceId === sourceId &&
        page.pdfPage === index &&
        page.rotation === 0 &&
        JSON.stringify(page.annotations) === page.pdfAnnotationBaseline,
    )
  ) {
    // Page counts in project metadata are not evidence: a selected prefix of a
    // larger source also has consecutive indices. Ask the trusted source
    // reader, which can reuse the original PDF.js lease or read bounded ranges.
    const count = await sourcePageCount(sourceId);
    if (!Number.isSafeInteger(count) || count < 1)
      throw new Error('The original PDF has an invalid page count.');
    if (count === document.pages.length) return sourceForExport();
  }
  // App-produced checkpoint history is compacted before the mutation parser
  // sees it. Compaction retains current object identities for review readback.
  let bytes = new Uint8Array(await (await sourceForExport()).arrayBuffer());
  const first = await PDFDocument.load(bytes, { updateMetadata: false });
  let pdf = first,
    pages = pdf.getPages();
  const needsAssembly =
    pages.length !== document.pages.length ||
    document.pages.some(
      (p) => p.pdfSourceId !== document.pages[0].pdfSourceId || !pages[p.pdfPage],
    ) ||
    new Set(document.pages.map((p) => p.pdfPage)).size !== document.pages.length;
  if (needsAssembly) {
    if (!assembleNative) return null;
    const result = await assembleNative(document, assets);
    bytes = result.bytes;
    pdf = await PDFDocument.load(bytes, { updateMetadata: false });
    pages = pdf.getPages();
    if (pages.length !== document.pages.length)
      throw new Error('Native PDF page assembly is incomplete.');
    const groups = new Map();
    document.pages.forEach((page, index) => {
      if (!groups.has(page.pdfSourceId)) groups.set(page.pdfSourceId, []);
      groups.get(page.pdfSourceId).push({ page, index });
    });
    const mapped = document.pages.map((page, index) => ({ ...page, pdfPage: index }));
    for (const [sourceId, instances] of groups) {
      if (!instances.some(({ page }) => page.pdfImportedAnnotationIds?.length)) continue;
      const source =
        sourceId === document.pages[0].pdfSourceId
          ? first
          : await PDFDocument.load(await (await assets.get(sourceId)).arrayBuffer(), {
              updateMetadata: false,
            });
      for (const { page, index } of instances) {
        const originalPage = source.getPage(page.pdfPage);
        const oldRefs = originalPage.node.Annots()?.asArray() || [];
        const newRefs = pages[index].node.Annots()?.asArray() || [];
        if (oldRefs.length !== newRefs.length)
          throw new Error('Native assembly changed the annotation mapping unexpectedly.');
        const refs = new Map(
          oldRefs.map((raw, i) => [
            annotationSourceIdentity(raw, i),
            annotationSourceIdentity(newRefs[i], i),
          ]),
        );
        for (const [legacy, identity] of legacyAnnotationIdentities(
          oldRefs,
          page.pdfImportedAnnotationIds,
        ))
          refs.set(legacy, refs.get(identity));
        const remap = (annotation) => ({
          ...annotation,
          ...(annotation.sourceAnnotationId
            ? {
                sourceAnnotationId:
                  refs.get(annotation.sourceAnnotationId) || annotation.sourceAnnotationId,
              }
            : {}),
          ...(annotation.replies ? { replies: annotation.replies.map(remap) } : {}),
        });
        let baseline;
        try {
          baseline = JSON.parse(page.pdfAnnotationBaseline || '[]');
        } catch {
          throw new Error('The imported PDF review baseline is invalid.');
        }
        mapped[index].annotations = page.annotations.map(remap);
        mapped[index].pdfAnnotationBaseline = JSON.stringify(baseline.map(remap));
        mapped[index].pdfImportedAnnotationIds = (page.pdfImportedAnnotationIds || []).map(
          (id) => refs.get(id) || id,
        );
      }
    }
    document = { ...document, pages: mapped };
    const warnings = [
      ...new Set([
        ...(result.info?.warnings || []),
        ...(result.outcomes || []).flatMap((outcome) => outcome.warnings || []),
      ]),
    ];
    if (warnings.length) onWarnings(warnings);
  }
  const metadata = metadataChanges(pdf, metadataRequest);
  const changed =
    metadata.length > 0 ||
    document.pages.some(
      (page, index) =>
        page.rotation !== 0 ||
        page.pdfPage !== index ||
        JSON.stringify(page.annotations) !== page.pdfAnnotationBaseline,
    );
  if (!changed)
    return needsAssembly ? new Blob([bytes], { type: 'application/pdf' }) : sourceForExport();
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
