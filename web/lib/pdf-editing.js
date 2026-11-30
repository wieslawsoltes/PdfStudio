import { revisePdf } from './pdf.js';
import { isEdited, clone } from './model.js';
import { decodeImage, imageDataCanvas, canvasBlob } from './images.js';
import { PdfObjectWorkspace, OBJECT_DRAFT } from './pdf-objects.js';
import { fittedImagePlacement } from './pdf-objects-geometry.js';
import { fieldOptions } from './form-tools.js';
import { requestPdfSource } from './processor.js';
import { checkpointResult, preparePdfCheckpoint } from './pdf-checkpoint.js';

const DEFAULT_DRAFT = Object.freeze({
  ...OBJECT_DRAFT,
  text: '',
  size: '12',
  x: '72',
  y: '720',
  color: '#202020',
  selectedRun: '',
  replacement: '',
  fieldName: '',
  fieldValue: '',
  fieldKind: 'text',
  fieldWidth: '200',
  fieldHeight: '28',
  fieldOptions: '',
  fieldRequired: 'false',
  cropLeft: '0',
  cropBottom: '0',
  cropRight: '0',
  cropTop: '0',
  metadataTitle: '',
  metadataAuthor: '',
  metadataSubject: '',
  bookmarkTitle: '',
  selectedImage: '',
  imageWidth: '200',
  imageHeight: '150',
  fontImportName: '',
});

function numeric(value, label, min = -100000, max = 100000) {
  const number = Number(value);
  if (String(value).trim() === '' || !Number.isFinite(number) || number < min || number > max)
    throw new Error(`${label} must be a number between ${min} and ${max}.`);
  return number;
}
function color(value) {
  if (!/^#[0-9a-f]{6}$/i.test(value)) throw new Error('Use a six-digit hexadecimal text color.');
  return [1, 3, 5].map((index) => parseInt(value.slice(index, index + 2), 16) / 255);
}
function isPasswordField(field) {
  return field?.field_type === 'Tx' && (field.flags & (1 << 13)) !== 0;
}

/** Original PDF edits are immutable source revisions in the same project history. */
export class PdfEditingWorkspace {
  #lastEditTimings = null;

  /** Successful native-edit stage durations only; never source or review data. */
  get lastEditTimings() {
    return this.#lastEditTimings;
  }

  constructor(studio) {
    this.studio = studio;
    this.sourceId = null;
    this.pageIndex = -1;
    this.info = null;
    this.runs = [];
    this.images = [];
    this.fonts = [{ key: 'default', name: 'DejaVu Sans', reusable: true }];
    this.registeredFonts = new Map();
    this.draft = { ...DEFAULT_DRAFT };
    this.font = null;
    this.fontConfigurationKey = crypto.randomUUID();
    this.pendingFont = null;
    this.fontImportEpoch = 0;
    this.epoch = 0;
    this.documentId = null;
    this.pageId = null;
    this.objectEditing = new PdfObjectWorkspace(this);
  }
  loaded() {
    const page = this.studio.page;
    return (
      !!page?.pdfSourceId &&
      !!this.info &&
      this.sourceId === page.pdfSourceId &&
      this.pageIndex === page.pdfPage &&
      this.pageId === page.id &&
      this.documentId === this.studio.document.id
    );
  }
  snapshot() {
    const page = this.studio.page;
    const loaded = this.loaded();
    return {
      available: !!page?.pdfSourceId,
      loaded,
      inspectionEpoch: this.epoch,
      editable: loaded && !this.info.has_signatures && !isEdited(page),
      documentId: this.studio.document.id,
      modelPageId: page?.id || '',
      sourceId: page?.pdfSourceId || '',
      pageIndex: page?.pdfPage ?? 0,
      info: loaded ? this.info : null,
      runs: loaded ? this.runs : [],
      images: loaded ? this.images : [],
      pendingFont: this.fontImportSnapshot(),
      ...this.objectEditing.snapshot(loaded),
      draft: {
        ...this.draft,
        ...(isPasswordField(this.info?.fields?.find((field) => field.name === this.draft.fieldName))
          ? { fieldValue: '' }
          : {}),
      },
    };
  }
  option(key, value) {
    if (!(key in DEFAULT_DRAFT)) throw new Error('Unknown PDF editing option.');
    if (
      key === 'fieldValue' &&
      String(value) &&
      isPasswordField(this.info?.fields?.find((field) => field.name === this.draft.fieldName))
    ) {
      this.draft.fieldValue = '';
      throw new Error(
        'Password field values are transient and cannot be saved. Use Clear stored values in Field properties.',
      );
    }
    if (key === 'fontImportName' && this.pendingFont?.busy)
      throw new Error('Wait for the current font import to finish.');
    this.draft[key] = String(value).slice(0, 32000);
    if (key === 'objectNodeSegment' || key === 'objectNodeHandle')
      this.objectEditing.updateNodeDraft();
    this.studio.publish();
  }
  async refresh() {
    const page = this.studio.page;
    if (!page?.pdfSourceId) throw new Error('Open an existing PDF to use its text and form tools.');
    const epoch = ++this.epoch,
      sourceId = page.pdfSourceId,
      index = page.pdfPage,
      documentId = this.studio.document.id,
      pageId = page.id;
    const result = await this.request('pdf-inspect', { page: index }, sourceId);
    if (
      epoch !== this.epoch ||
      this.studio.document.id !== documentId ||
      this.studio.page?.id !== pageId ||
      this.studio.page?.pdfSourceId !== sourceId ||
      this.studio.page?.pdfPage !== index
    )
      return;
    this.adoptInspection(result, page, epoch);
    this.studio.status = `PDF details · ${this.runs.length} text ${this.runs.length === 1 ? 'segment' : 'segments'} · ${this.info.fields.length} form ${this.info.fields.length === 1 ? 'field' : 'fields'}`;
    this.studio.publish();
    return result;
  }
  /** Reuse the authoritative post-checkpoint inspection returned by the edit. */
  adoptInspection(result, page, epoch = ++this.epoch) {
    this.sourceId = page.pdfSourceId;
    this.pageIndex = page.pdfPage;
    this.documentId = this.studio.document.id;
    this.pageId = page.id;
    this.info = {
      ...result.info,
      warnings: [...new Set([...(result.info.warnings || []), ...(page.pdfEditWarnings || [])])],
    };
    this.runs = result.runs;
    this.images = result.images || [];
    this.fonts = [
      { key: 'default', name: this.objectEditing.fontName, reusable: true },
      ...(result.fonts || []).filter((font) => font.key !== 'default'),
    ];
    this.objectEditing.inspect(result.objects || [], epoch, result.objectClips || []);
    const run =
      this.runs.find((item) => String(item.index) === this.draft.selectedRun) ||
      this.runs.find((item) => item.editable) ||
      this.runs[0];
    this.draft.selectedRun = run ? String(run.index) : '';
    this.draft.replacement = run?.text || '';
    const field =
      this.info.fields.find((item) => item.name === this.draft.fieldName) ||
      this.info.fields.find((item) => item.editable) ||
      this.info.fields[0];
    this.draft.fieldName = field?.name || '';
    this.draft.fieldValue = isPasswordField(field)
      ? ''
      : Array.isArray(field?.value.value)
        ? field.value.value.join('\n')
        : String(field?.value.value ?? '');
    this.draft.selectedImage =
      this.images.find((item) => item.resource_name === this.draft.selectedImage)?.resource_name ||
      this.images[0]?.resource_name ||
      '';
    this.draft.metadataTitle = result.info.metadata.Title || '';
    this.draft.metadataAuthor = result.info.metadata.Author || '';
    this.draft.metadataSubject = result.info.metadata.Subject || '';
  }
  async request(operation, payload = {}, sourceId = this.studio.page?.pdfSourceId) {
    return requestPdfSource(
      this.studio.processor,
      operation,
      {
        font: await this.fontBytes(),
        fonts: [...this.registeredFonts].map(([name, bytes]) => ({ name, bytes })),
        fontConfigurationKey: this.fontConfigurationKey,
        ...payload,
      },
      sourceId,
      async () => new Uint8Array(await (await this.studio.assets.get(sourceId)).arrayBuffer()),
    );
  }
  async fontBytes() {
    if (!this.font) {
      const response = await fetch(new URL('vendor/DejaVuSans.ttf', globalThis.document.baseURI));
      if (!response.ok) throw new Error('The PDF editing font could not be loaded.');
      this.font = new Uint8Array(await response.arrayBuffer());
    }
    return this.font;
  }
  async apply(commands, label = 'Edit PDF', image = {}) {
    const started = performance.now();
    const studio = this.studio,
      page = studio.page;
    if (!page?.pdfSourceId || isEdited(page))
      throw new Error('Use an original PDF page without scan effects for native content editing.');
    const sourceId = page.pdfSourceId;
    const before = studio.document;
    const unchanged = () =>
      studio.document === before &&
      studio.page?.id === page.id &&
      studio.page?.pdfSourceId === sourceId &&
      studio.page?.pdfPage === page.pdfPage;
    const supported = new Set([
      'layers',
      'accessibility',
      'production',
      'apply_text_story',
      'form_workflow',
      'add_text',
      'add_text_frame',
      'replace_text_run',
      'set_crop_box',
      'reset_crop_box',
      'set_metadata',
      'add_annotation',
      'update_annotation',
      'replace_annotation',
      'delete_annotation',
      'set_field_value',
      'add_field',
      'set_bookmarks',
      'add_bookmark',
      'edit_objects',
      'set_image_transform',
      'delete_image',
    ]);
    if (!Array.isArray(commands) || commands.some((command) => !supported.has(command.type)))
      throw new Error(
        'Use Organize pages for structural changes. The reusable PDF engine exposes structural batch editing separately.',
      );
    const geometric = new Set(
      commands
        .filter((command) => ['set_crop_box', 'reset_crop_box'].includes(command.type))
        .map((command) => command.page),
    );
    for (const command of commands)
      if (command.type === 'production' && command.command.type === 'set_page_boxes') {
        const pages = command.command.pages;
        (pages.length
          ? pages
          : before.pages.filter((item) => item.pdfSourceId === sourceId).map((item) => item.pdfPage)
        ).forEach((index) => geometric.add(index));
      }
    if (
      before.pages.some(
        (p) => p.pdfSourceId === sourceId && geometric.has(p.pdfPage) && p.annotations.length,
      )
    )
      throw new Error(
        'Remove review annotations before changing native page geometry; undo can restore them.',
      );
    const annotationPages = new Set(
      commands.filter((command) => /annotation/.test(command.type)).map((command) => command.page),
    );
    if (
      before.pages.some(
        (p) =>
          p.pdfSourceId === sourceId &&
          annotationPages.has(p.pdfPage) &&
          JSON.stringify(p.annotations) !== p.pdfAnnotationBaseline,
      )
    )
      throw new Error(
        'This page has pending review edits. Use the annotation editor for those changes before issuing native annotation commands.',
      );
    const resultSourceKey = crypto.randomUUID();
    const requestStarted = performance.now();
    const result = await this.request(
      'pdf-edit',
      {
        page: page.pdfPage,
        commands,
        ...image,
        resultSourceKey,
        ...(typeof studio.assets.putRevision === 'function'
          ? { checkpointFormat: 'delta-v1' }
          : {}),
      },
      sourceId,
    );
    const requestFinished = performance.now();
    if (!unchanged()) throw new Error('The selected document changed while editing. Try again.');
    const contentPages = new Set([
      ...(image.affectedPages || []),
      ...geometric,
      ...commands
        .filter((command) =>
          [
            'add_text',
            'add_text_frame',
            'replace_text_run',
            'add_field',
            'set_image_transform',
            'delete_image',
          ].includes(command.type),
        )
        .map((command) => command.page),
    ]);
    for (const command of commands) {
      if (command.type === 'layers')
        before.pages
          .filter((p) => p.pdfSourceId === sourceId)
          .forEach((p) => contentPages.add(p.pdfPage));
      if (command.type === 'form_workflow')
        before.pages
          .filter((p) => p.pdfSourceId === sourceId)
          .forEach((p) => contentPages.add(p.pdfPage));
      if (
        command.type === 'production' &&
        (['remove_signatures', 'remove_attachment'].includes(command.command.type) ||
          (command.command.type === 'sanitize' && command.command.options.attachments))
      )
        before.pages
          .filter((p) => p.pdfSourceId === sourceId)
          .forEach((p) => contentPages.add(p.pdfPage));
      if (command.type === 'apply_text_story')
        command.story.frames.forEach((frame) => {
          contentPages.add(frame.page);
          if (frame.target_page != null) contentPages.add(frame.target_page);
        });
      if (command.type === 'production' && command.command.type === 'set_page_boxes')
        command.command.pages.forEach((index) => contentPages.add(index));
      if (
        command.type === 'production' &&
        command.command.type === 'sanitize' &&
        command.command.options.comments
      )
        before.pages
          .filter((p) => p.pdfSourceId === sourceId)
          .forEach((p) => annotationPages.add(p.pdfPage));
    }
    for (const command of commands.filter((item) => item.type === 'edit_objects')) {
      if (command.edit.type === 'copy_to_page') {
        contentPages.add(command.edit.page);
        if (command.edit.remove_original) contentPages.add(command.page);
      } else contentPages.add(command.page);
    }
    if (image.imageBytes || image.clipboardBytes) contentPages.add(page.pdfPage);
    if (image.formDataBytes)
      before.pages
        .filter((item) => item.pdfSourceId === sourceId)
        .forEach((item) => contentPages.add(item.pdfPage));
    for (const command of commands.filter((item) => item.type === 'set_field_value')) {
      // A value can feed a declarative calculation on another page. Refresh
      // native widget pages while retaining unrelated scan/OCR page caches.
      const widgets = result.info.fields.flatMap((item) => item.widgets || []);
      if (!widgets.length || widgets.some((widget) => widget.page == null))
        before.pages
          .filter((item) => item.pdfSourceId === sourceId)
          .forEach((item) => contentPages.add(item.pdfPage));
      else widgets.forEach((widget) => contentPages.add(widget.page));
    }
    const revisionStarted = performance.now();
    const checkpoint = await preparePdfCheckpoint(result, sourceId, studio.assets);
    const revisedSource = await revisePdf(
      checkpoint.file,
      studio.assets,
      [...new Set([...contentPages, ...annotationPages])],
      studio.progressUpdate,
      {
        lazy: true,
        sourceId: resultSourceKey,
        info: result.info,
        previousPages: before.pages.filter((item) => item.pdfSourceId === sourceId),
        refreshAnnotations: [...new Set([...annotationPages, ...geometric])],
        ...(checkpoint.persistSource ? { persistSource: checkpoint.persistSource } : {}),
      },
    );
    const revisionFinished = performance.now();
    if (!unchanged()) throw new Error('The selected document changed while editing. Try again.');
    // Native content edits preserve page identity; render only changed pages.
    if (
      revisedSource.pageCount !== result.info.pages.length ||
      before.pages.some(
        (old) => old.pdfSourceId === sourceId && old.pdfPage >= revisedSource.pageCount,
      )
    )
      throw new Error('The edited PDF page count is inconsistent.');
    const imported = new Map(revisedSource.pages.map((revised) => [revised.pdfPage, revised]));
    const warnings = [
      ...new Set([
        ...(result.info.warnings || []),
        ...(result.outcomes || []).flatMap((outcome) => outcome.warnings || []),
      ]),
    ].slice(0, 20);
    const visualPages = new Set([...contentPages, ...annotationPages]);
    const invalidatedPageIds = before.pages
      .filter((item) => item.pdfSourceId === sourceId && visualPages.has(item.pdfPage))
      .map((item) => item.id);
    studio.change(
      label,
      (document) => {
        for (const command of commands.filter((item) => item.type === 'set_metadata')) {
          document.pdfMetadata = { ...document.pdfMetadata, ...command.metadata };
          if (command.metadata.author != null) document.export.author = command.metadata.author;
          if (command.metadata.subject != null) document.export.subject = command.metadata.subject;
        }
        document.pages = document.pages.map((old) => {
          if (old.pdfSourceId !== sourceId) return old;
          const revised = imported.get(old.pdfPage),
            rebased = revisedSource.reviewRebases?.get(old.id),
            retained = rebased || old;
          if (!revised)
            return {
              ...retained,
              ...(old.pdfLazyRaster ? { sourceId: revisedSource.pdfSourceId } : {}),
              pdfSourceId: revisedSource.pdfSourceId,
              pdfEditWarnings: warnings,
            };
          return {
            ...revised,
            id: old.id,
            name: old.name,
            rotation: old.rotation,
            crop: old.crop,
            cropAspect: old.cropAspect,
            adjustments: old.adjustments,
            annotations: annotationPages.has(old.pdfPage)
              ? revised.annotations
              : retained.annotations,
            ...(rebased && !annotationPages.has(old.pdfPage)
              ? {
                  pdfImportedAnnotationIds: rebased.pdfImportedAnnotationIds,
                  pdfAnnotationBaseline: rebased.pdfAnnotationBaseline,
                }
              : {}),
            ocr: contentPages.has(old.pdfPage) ? [] : old.ocr || [],
            ocrText: contentPages.has(old.pdfPage) ? '' : old.ocrText || '',
            pdfEditWarnings: warnings,
          };
        });
      },
      { render: false, structural: true, invalidatedPageIds },
    );
    this.adoptInspection(result, studio.page);
    const commitFinished = performance.now();
    const renderSelected = visualPages.has(page.pdfPage);
    if (renderSelected) await studio.renderPreview();
    const previewFinished = renderSelected ? performance.now() : commitFinished;
    void studio.refreshThumbnails();
    studio.status = warnings.length ? `${label} · ${warnings[0]}` : label;
    // run() publishes the completed operation immediately in its finally.
    // Standalone consumers still need publication; a busy operation otherwise
    // reconciles the same document twice before its promise settles.
    if (!studio.busy) studio.publish();
    const finished = performance.now();
    this.#lastEditTimings = Object.freeze({
      totalMs: finished - started,
      validationMs: requestStarted - started,
      requestMs: requestFinished - requestStarted,
      revisionPreparationMs: revisionStarted - requestFinished,
      reviseMs: revisionFinished - revisionStarted,
      commitMs: commitFinished - revisionFinished,
      previewMs: previewFinished - commitFinished,
      publishMs: finished - previewFinished,
    });
    return checkpointResult(result, checkpoint.file, revisedSource.pdfSourceId);
  }
  imageRequest(replace = false) {
    const page = this.studio.page;
    if (!page?.pdfSourceId) throw new Error('Open an existing PDF first.');
    let objectTarget = null;
    if (replace && this.studio.tool === 'pdf-object') {
      const objects = this.objectEditing.requireSelection('replace_image');
      if (objects.length !== 1) throw new Error('Select one image object to replace.');
      objectTarget = { id: objects[0].id, fingerprint: objects[0].fingerprint };
    }
    return {
      documentId: this.studio.document.id,
      pageId: page.id,
      sourceId: page.pdfSourceId,
      pageIndex: page.pdfPage,
      replace,
      objectTarget,
      objectRevision: this.objectEditing.revision,
      imageResource: replace && !objectTarget ? this.draft.selectedImage : '',
      objectMode: this.studio.tool === 'pdf-object',
      draft: { ...this.draft },
    };
  }
  async image(file, replace = false, request = this.imageRequest(replace)) {
    if (!file || file.size > 64 * 1024 * 1024)
      throw new Error('Choose an image smaller than 64 MB.');
    if (!this.snapshot().loaded) await this.refresh();
    const resource = request.imageResource;
    const valid = () =>
      request.documentId === this.studio.document.id &&
      request.pageId === this.studio.page?.id &&
      request.sourceId === this.studio.page?.pdfSourceId &&
      request.pageIndex === this.studio.page?.pdfPage;
    if (!valid())
      throw new Error('The selected PDF changed while choosing an image. Choose it again.');
    if (
      replace &&
      !request.objectTarget &&
      !this.images.some((item) => item.resource_name === resource)
    )
      throw new Error('Select an image resource on this page to replace.');
    const decoded = await decodeImage(file, 8000, undefined, {
      preserveAlpha: !!request.objectTarget || !replace,
    });
    if (!valid())
      throw new Error('The selected PDF changed while decoding the image. Choose it again.');
    if (request.objectTarget) {
      const objects = this.objectEditing.requireSelection('replace_image');
      if (
        objects.length !== 1 ||
        objects[0].id !== request.objectTarget.id ||
        objects[0].fingerprint !== request.objectTarget.fingerprint ||
        this.objectEditing.revision !== request.objectRevision
      )
        throw new Error(
          'The image selection changed while choosing its replacement. Choose it again.',
        );
    }
    const d = request.draft;
    if (request.objectTarget || !replace) {
      let placement = {};
      if (!request.objectTarget) {
        if (request.objectMode)
          placement = fittedImagePlacement(
            this.objectEditing.geometry(),
            decoded.width,
            decoded.height,
          );
        else {
          const x = numeric(d.x, 'X'),
            y = numeric(d.y, 'Y');
          placement.rect = [
            x,
            y,
            x + numeric(d.imageWidth, 'Image width', 1, 20000),
            y + numeric(d.imageHeight, 'Image height', 1, 20000),
          ];
        }
      }
      const result = await this.apply([], replace ? 'Replace PDF image' : 'Add PDF image', {
        imageBytes: new Uint8Array(decoded.pixels),
        imageWidth: decoded.width,
        imageHeight: decoded.height,
        imageFormat: 'rgba',
        imageTarget: request.objectTarget,
        imageRect: placement.rect,
        imageTransform: placement.transform,
      });
      this.objectEditing.select(
        (result.outcomes || []).flatMap((outcome) => outcome.object_ids || []),
      );
      return result;
    }
    // Retain the legacy resource-wide replacement API. Object editing above is
    // per occurrence and preserves alpha through the RGBA engine path.
    const canvas = imageDataCanvas(decoded);
    try {
      const context = canvas.getContext('2d');
      context.globalCompositeOperation = 'destination-over';
      context.fillStyle = '#fff';
      context.fillRect(0, 0, canvas.width, canvas.height);
      const bytes = new Uint8Array(
        await (await canvasBlob(canvas, 'image/jpeg', 0.95)).arrayBuffer(),
      );
      return this.apply([], 'Replace PDF image', {
        imageBytes: bytes,
        imageResource: resource,
      });
    } finally {
      canvas.width = canvas.height = 1;
    }
  }
  fontImportCurrent(pending) {
    const page = this.studio.page;
    return (
      !!pending &&
      this.pendingFont === pending &&
      pending.token === this.fontImportEpoch &&
      this.studio.document === pending.document &&
      page?.id === pending.pageId &&
      page.pdfSourceId === pending.sourceId &&
      page.pdfPage === pending.pageIndex
    );
  }
  fontImportSnapshot() {
    const pending = this.pendingFont;
    if (!pending) return null;
    if (!this.fontImportCurrent(pending)) {
      this.cancelFontImport(false);
      return null;
    }
    return {
      fileName: pending.fileName,
      format: pending.info.format,
      faces: pending.info.faces,
      faceIndex: pending.faceIndex,
      busy: pending.busy,
      error: pending.error || '',
    };
  }
  fontImportName(face, fileName) {
    const base = String(
      face?.name || fileName.replace(/\.(ttf|otf|ttc|otc|woff2?)$/i, '') || 'Imported font',
    )
      .replace(/[\u0000-\u001f\u007f]/g, '')
      .trim();
    let name = '';
    for (const char of base) {
      if (new TextEncoder().encode(name + char).length > 220) break;
      name += char;
    }
    name ||= 'Imported font';
    let candidate = name,
      suffix = 2;
    while (this.registeredFonts.has(candidate)) candidate = `${name} (${suffix++})`;
    return candidate;
  }
  cancelFontImport(publish = true) {
    ++this.fontImportEpoch;
    this.pendingFont = null;
    this.draft.fontImportName = '';
    if (publish) this.studio.publish();
  }
  selectFontFace(index) {
    const pending = this.pendingFont;
    if (!this.fontImportCurrent(pending))
      throw new Error('Choose the font file again for this PDF.');
    if (pending.busy) throw new Error('Wait for the current font import to finish.');
    const face = pending.info.faces.find((face) => face.index === index);
    if (!face) throw new Error('This font face is unavailable.');
    pending.faceIndex = face.index;
    pending.error = '';
    this.draft.fontImportName = this.fontImportName(face, pending.fileName);
    this.studio.publish();
  }
  async setFont(file, request) {
    if (!file || file.size <= 0 || file.size > 32 * 1024 * 1024)
      throw new Error(
        'Choose a TTF, OpenType, collection, WOFF, or supported WOFF2 file up to 32 MB.',
      );
    const before = this.studio.document,
      page = this.studio.page;
    if (
      !page?.pdfSourceId ||
      (request &&
        (request.documentId !== before.id ||
          request.sourceId !== page.pdfSourceId ||
          request.pageId !== page.id))
    )
      throw new Error('The selected PDF changed. Choose the font again.');
    this.cancelFontImport(false);
    const token = this.fontImportEpoch;
    const bytes = new Uint8Array(await file.arrayBuffer());
    if (!bytes.byteLength || bytes.byteLength > 32 * 1024 * 1024)
      throw new Error('The font file exceeds the 32 MB container limit.');
    const info = await this.studio.processor.request('font-container-inspect', { bytes });
    if (
      token !== this.fontImportEpoch ||
      this.studio.document !== before ||
      this.studio.page?.id !== page.id ||
      this.studio.page?.pdfSourceId !== page.pdfSourceId
    )
      throw new Error('The document changed while inspecting the font. Choose it again.');
    if (!Array.isArray(info.faces) || !info.faces.length || info.faces.length > 256)
      throw new Error('The font has no usable face inventory.');
    const face = info.faces.find((face) => face.embeddable) || info.faces[0];
    this.pendingFont = {
      token,
      document: before,
      sourceId: page.pdfSourceId,
      pageId: page.id,
      pageIndex: page.pdfPage,
      bytes,
      fileName: String(file.name || 'Font file').slice(0, 512),
      info,
      faceIndex: face.index,
      busy: false,
      error: '',
    };
    this.draft.fontImportName = this.fontImportName(face, this.pendingFont.fileName);
    this.studio.status =
      info.faces.length > 1
        ? 'Choose a font face, then import it'
        : 'Review the font, then import it';
    this.studio.publish();
    return this.fontImportSnapshot();
  }
  async importFont() {
    const pending = this.pendingFont;
    if (!this.fontImportCurrent(pending))
      throw new Error('Choose the font file again for this PDF.');
    if (pending.busy) throw new Error('This font is already being imported.');
    const face = pending.info.faces.find((face) => face.index === pending.faceIndex);
    if (!face?.embeddable)
      throw new Error(face?.reason || 'This face cannot be embedded for PDF editing.');
    const name = this.draft.fontImportName.trim();
    if (!name || new TextEncoder().encode(name).length > 256 || /[\u0000-\u001f\u007f]/.test(name))
      throw new Error('Enter a font library name of 1–256 bytes without control characters.');
    if (this.registeredFonts.size >= 64 && !this.registeredFonts.has(name))
      throw new Error('The font library supports up to 64 custom fonts.');
    pending.busy = true;
    pending.error = '';
    this.studio.publish();
    try {
      const extracted = await this.studio.processor.request('font-container-extract', {
        bytes: pending.bytes,
        index: pending.faceIndex,
      });
      if (!this.fontImportCurrent(pending))
        throw new Error('The document or font selection changed during import.');
      const font = new Uint8Array(extracted.bytes);
      if (!font.byteLength || font.byteLength > 32 * 1024 * 1024)
        throw new Error('The normalized font exceeds the 32 MB program limit.');
      const retainedBytes = [...this.registeredFonts].reduce(
        (sum, [key, data]) => sum + (key === name ? 0 : data.byteLength),
        0,
      );
      // The worker retains the selected default and the named registration.
      if (retainedBytes + font.byteLength * 2 > 128 * 1024 * 1024)
        throw new Error('The custom fonts and default font must fit within 128 MB.');
      if (!this.fontImportCurrent(pending))
        throw new Error('The document changed while importing the font.');
      const configurationKey = crypto.randomUUID();
      await requestPdfSource(
        this.studio.processor,
        'pdf-font',
        {
          font,
          fontConfigurationKey: configurationKey,
          fonts: [...this.registeredFonts]
            .filter(([key]) => key !== name)
            .map(([name, bytes]) => ({ name, bytes }))
            .concat({ name, bytes: font }),
        },
        pending.sourceId,
        async () =>
          new Uint8Array(await (await this.studio.assets.get(pending.sourceId)).arrayBuffer()),
      );
      if (!this.fontImportCurrent(pending))
        throw new Error('The document changed while importing the font.');
      this.font = font;
      this.fontConfigurationKey = configurationKey;
      this.objectEditing.fontName = name;
      this.registeredFonts.set(name, font);
      this.fonts = this.fonts.filter(
        (entry) => entry.key !== `registered:${name}` && entry.key !== 'default',
      );
      const metadata = {
        name,
        family: face.family,
        weight: face.weight,
        italic: face.italic,
        reusable: true,
      };
      this.fonts.unshift(
        { ...metadata, key: 'default' },
        { ...metadata, key: `registered:${name}`, registered: true },
      );
      this.draft.objectRunFont = `registered:${name}`;
      if (this.studio.documentTools?.draft)
        this.studio.documentTools.draft.storyFont = `registered:${name}`;
      this.cancelFontImport(false);
      this.studio.status = `Imported ${name} for new and replacement PDF text`;
      this.studio.publish();
    } catch (error) {
      if (this.fontImportCurrent(pending)) {
        pending.busy = false;
        pending.error = String(error.message || error);
        this.studio.publish();
      }
      throw error;
    }
  }
  async action(type, command = {}) {
    if (type === 'pdf-font-face-select') return this.selectFontFace(command.index);
    if (type === 'pdf-font-cancel') return this.cancelFontImport();
    if (type === 'pdf-font-import') return this.importFont();
    if (type === 'pdf-object-properties') return;
    if (type === 'pdf-inspect') return this.refresh();
    if (type === 'pdf-object-mode' && command.value === false)
      return this.objectEditing.action(type, command);
    if (!this.snapshot().loaded) await this.refresh();
    if (type.startsWith('pdf-object-')) return this.objectEditing.action(type, command);
    const page = this.studio.page.pdfPage,
      d = this.draft;
    switch (type) {
      case 'pdf-select-image':
        if (!this.images.some((item) => item.resource_name === command.name))
          throw new Error('This image resource is no longer available.');
        this.draft.selectedImage = command.name;
        this.studio.publish();
        return;
      case 'pdf-add-text':
        if (!d.text.trim()) throw new Error('Enter text to add.');
        return this.apply(
          [
            {
              type: 'add_text',
              page,
              text: d.text,
              at: [numeric(d.x, 'X'), numeric(d.y, 'Y')],
              size: numeric(d.size, 'Font size', 1, 500),
              color: color(d.color),
            },
          ],
          'Add PDF text',
        );
      case 'pdf-select-run': {
        const run = this.runs.find((run) => run.index === Number(command.index));
        if (!run) throw new Error('This text run is no longer available.');
        this.draft.selectedRun = String(run.index);
        this.draft.replacement = run.text || '';
        this.studio.publish();
        return;
      }
      case 'pdf-replace-text': {
        const run = this.runs.find((run) => String(run.index) === d.selectedRun);
        if (!run?.editable)
          throw new Error(run?.unsupported_reason || 'Select an editable text run.');
        return this.apply(
          [
            {
              type: 'replace_text_run',
              page,
              run: run.index,
              expected_text: run.text,
              text: d.replacement,
            },
          ],
          'Replace PDF text',
        );
      }
      case 'pdf-select-field': {
        const field = this.info.fields.find((field) => field.name === command.name);
        if (!field) throw new Error('This form field is no longer available.');
        d.fieldName = field.name;
        d.fieldValue = isPasswordField(field)
          ? ''
          : Array.isArray(field.value.value)
            ? field.value.value.join('\n')
            : String(field.value.value ?? '');
        this.studio.documentTools?.selectForm(field.name);
        this.studio.publish();
        return;
      }
      case 'pdf-set-field': {
        const field = this.info.fields.find((field) => field.name === d.fieldName);
        if (isPasswordField(field)) {
          d.fieldValue = '';
          throw new Error(
            'Password field values are transient and cannot be saved. Use Clear stored values in Field properties.',
          );
        }
        if (!field?.editable)
          throw new Error(field?.unsupported_reason || 'Select an editable form field.');
        const value =
          field.field_type === 'Btn'
            ? !(field.flags & (1 << 15)) && !(field.flags & (1 << 16))
              ? { kind: 'checked', value: d.fieldValue === 'true' }
              : { kind: 'name', value: d.fieldValue }
            : field.field_type === 'Ch'
              ? { kind: 'choices', value: d.fieldValue.split('\n').filter(Boolean) }
              : { kind: 'text', value: d.fieldValue };
        return this.apply([{ type: 'set_field_value', name: field.name, value }], 'Fill PDF form');
      }
      case 'pdf-add-field': {
        const x = numeric(d.x, 'X'),
          y = numeric(d.y, 'Y');
        const kind =
          d.fieldKind === 'checkbox'
            ? { kind: 'checkbox', checked: false }
            : ['dropdown', 'listbox', 'multiselect'].includes(d.fieldKind)
              ? {
                  kind: 'choice',
                  options: fieldOptions(d.fieldOptions),
                  selected: d.fieldValue.split('\n').filter(Boolean),
                  multi_select: d.fieldKind === 'multiselect',
                  combo: d.fieldKind === 'dropdown',
                }
              : { kind: 'text', value: d.fieldValue, multiline: d.fieldKind === 'multiline' };
        const rect = [
          x,
          y,
          x + numeric(d.fieldWidth, 'Width', 1, 20000),
          y + numeric(d.fieldHeight, 'Height', 1, 20000),
        ];
        const required =
          d.fieldRequired === 'true'
            ? [
                {
                  type: 'form_workflow',
                  command: { type: 'patch_field', name: d.fieldName, patch: { required: true } },
                },
              ]
            : [];
        if (d.fieldKind === 'signature')
          return this.apply(
            [
              {
                type: 'form_workflow',
                command: { type: 'add_signature_field', page, name: d.fieldName, rect },
              },
              ...required,
            ],
            'Create signature field',
          );
        if (d.fieldKind === 'radio') {
          const options = fieldOptions(d.fieldOptions);
          if (options.length < 2 || options.length > 256)
            throw new Error('A radio group needs 2 to 256 choices.');
          const size = Math.min(
            numeric(d.fieldWidth, 'Width', 1, 20000),
            numeric(d.fieldHeight, 'Height', 1, 20000),
          );
          const widgets = options.map((option, index) => ({
            value: option.export,
            rect: [x, y - index * (size + 8), x + size, y - index * (size + 8) + size],
          }));
          const box = this.info?.pages?.[page]?.crop_box;
          if (
            box &&
            widgets.some(
              ({ rect }) =>
                rect[0] < box[0] || rect[1] < box[1] || rect[2] > box[2] || rect[3] > box[3],
            )
          )
            throw new Error(
              'The radio group does not fit on this page. Reduce its diameter or move its starting position.',
            );
          return this.apply(
            [
              {
                type: 'form_workflow',
                command: {
                  type: 'add_radio_group',
                  page,
                  name: d.fieldName,
                  options: widgets,
                  selected: d.fieldValue || null,
                },
              },
              ...required,
            ],
            'Create radio button group',
          );
        }
        return this.apply(
          [
            {
              type: 'add_field',
              page,
              field: {
                name: d.fieldName,
                rect: [
                  x,
                  y,
                  x + numeric(d.fieldWidth, 'Width', 1, 20000),
                  y + numeric(d.fieldHeight, 'Height', 1, 20000),
                ],
                kind,
                required: d.fieldRequired === 'true',
              },
            },
          ],
          'Create PDF form field',
        );
      }
      case 'pdf-crop-page': {
        const box = this.info.pages[page].media_box;
        const rect = [
          box[0] + numeric(d.cropLeft, 'Left inset', 0),
          box[1] + numeric(d.cropBottom, 'Bottom inset', 0),
          box[2] - numeric(d.cropRight, 'Right inset', 0),
          box[3] - numeric(d.cropTop, 'Top inset', 0),
        ];
        return this.apply([{ type: 'set_crop_box', page, rect }], 'Crop PDF page box');
      }
      case 'pdf-reset-crop':
        return this.apply([{ type: 'reset_crop_box', page }], 'Reset PDF page box');
      case 'pdf-metadata':
        return this.apply(
          [
            {
              type: 'set_metadata',
              metadata: {
                title: d.metadataTitle,
                author: d.metadataAuthor,
                subject: d.metadataSubject,
              },
            },
          ],
          'Update PDF properties',
        );
      case 'pdf-bookmark': {
        return this.apply(
          [
            {
              type: 'add_bookmark',
              bookmark: { title: d.bookmarkTitle, page, open: true, children: [] },
            },
          ],
          'Add PDF bookmark',
        );
      }
      default:
        throw new Error('Unknown PDF editing action.');
    }
  }
}

export function dispatchPdfEditing(studio, command) {
  if (command.type === 'pdf-object-properties') return;
  if (command.type === 'pdf-option') return studio.pdfEditing.option(command.key, command.value);
  if (
    command.type.startsWith('pdf-select-') ||
    [
      'pdf-font-face-select',
      'pdf-font-cancel',
      'pdf-object-select',
      'pdf-object-select-many',
      'pdf-object-selection-filter',
      'pdf-object-selection-options',
      'pdf-object-cycle',
      'pdf-object-isolate',
      'pdf-object-exit-isolation',
      'pdf-object-select-parent',
      'pdf-object-select-children',
      'pdf-object-select-similar',
      'pdf-object-select-invert',
      'pdf-object-select-all',
      'pdf-object-clear',
      'pdf-object-reset-font',
      'pdf-object-path-mode',
      'pdf-object-node-select',
      'pdf-object-run-select',
      'pdf-object-run-add',
      'pdf-object-run-delete',
      'pdf-object-run-apply',
    ].includes(command.type)
  ) {
    const guidanceOperation = studio.guidanceOperation ?? null;
    return studio.pdfEditing
      .action(command.type, command)
      .catch((error) => studio.fail(error, guidanceOperation));
  }
  return studio.run('Editing PDF…', () => studio.pdfEditing.action(command.type, command));
}
