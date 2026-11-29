import { revisePdf } from './pdf.js';
import { isEdited, clone } from './model.js';
import { decodeImage, imageDataCanvas, canvasBlob } from './images.js';
import { PdfObjectWorkspace, OBJECT_DRAFT } from './pdf-objects.js';
import { fittedImagePlacement } from './pdf-objects-geometry.js';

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

/** Original PDF edits are immutable source revisions in the same project history. */
export class PdfEditingWorkspace {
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
      editable: loaded && !this.info.has_signatures && !isEdited(page),
      documentId: this.studio.document.id,
      modelPageId: page?.id || '',
      sourceId: page?.pdfSourceId || '',
      pageIndex: page?.pdfPage ?? 0,
      info: loaded ? this.info : null,
      runs: loaded ? this.runs : [],
      images: loaded ? this.images : [],
      ...this.objectEditing.snapshot(loaded),
      draft: { ...this.draft },
    };
  }
  option(key, value) {
    if (!(key in DEFAULT_DRAFT)) throw new Error('Unknown PDF editing option.');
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
    const result = await this.studio.processor.request('pdf-inspect', {
      bytes: new Uint8Array(await (await this.studio.assets.get(sourceId)).arrayBuffer()),
      page: index,
      fonts: [...this.registeredFonts].map(([name, bytes]) => ({ name, bytes })),
    });
    if (
      epoch !== this.epoch ||
      this.studio.document.id !== documentId ||
      this.studio.page?.id !== pageId ||
      this.studio.page?.pdfSourceId !== sourceId ||
      this.studio.page?.pdfPage !== index
    )
      return;
    this.sourceId = sourceId;
    this.pageIndex = index;
    this.documentId = documentId;
    this.pageId = pageId;
    this.info = result.info;
    this.info.warnings = [
      ...new Set([...(this.info.warnings || []), ...(page.pdfEditWarnings || [])]),
    ];
    this.runs = result.runs;
    this.images = result.images || [];
    this.fonts = [
      { key: 'default', name: this.objectEditing.fontName, reusable: true },
      ...(result.fonts || []).filter((font) => font.key !== 'default'),
    ];
    this.objectEditing.inspect(result.objects || [], epoch);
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
    this.draft.fieldValue = Array.isArray(field?.value.value)
      ? field.value.value.join('\n')
      : String(field?.value.value ?? '');
    this.draft.selectedImage =
      this.images.find((item) => item.resource_name === this.draft.selectedImage)?.resource_name ||
      this.images[0]?.resource_name ||
      '';
    this.draft.metadataTitle = result.info.metadata.Title || '';
    this.draft.metadataAuthor = result.info.metadata.Author || '';
    this.draft.metadataSubject = result.info.metadata.Subject || '';
    this.studio.status = `PDF details · ${this.runs.length} text ${this.runs.length === 1 ? 'segment' : 'segments'} · ${this.info.fields.length} form ${this.info.fields.length === 1 ? 'field' : 'fields'}`;
    this.studio.publish();
    return result;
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
    const result = await studio.processor.request('pdf-edit', {
      bytes: new Uint8Array(await (await studio.assets.get(sourceId)).arrayBuffer()),
      font: await this.fontBytes(),
      fonts: [...this.registeredFonts].map(([name, bytes]) => ({ name, bytes })),
      page: page.pdfPage,
      commands,
      ...image,
    });
    if (!unchanged()) throw new Error('The selected document changed while editing. Try again.');
    const contentPages = new Set([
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
    for (const command of commands.filter((item) => item.type === 'edit_objects')) {
      if (command.edit.type === 'copy_to_page') {
        contentPages.add(command.edit.page);
        if (command.edit.remove_original) contentPages.add(command.page);
      } else contentPages.add(command.page);
    }
    if (image.imageBytes || image.clipboardBytes) contentPages.add(page.pdfPage);
    for (const command of commands.filter((item) => item.type === 'set_field_value')) {
      const field = result.info.fields.find((item) => item.name === command.name);
      if (!field?.widgets?.length || field.widgets.some((widget) => widget.page == null))
        before.pages
          .filter((item) => item.pdfSourceId === sourceId)
          .forEach((item) => contentPages.add(item.pdfPage));
      else field.widgets.forEach((widget) => contentPages.add(widget.page));
    }
    const revisedSource = await revisePdf(
      new File([result.bytes], 'Edited document.pdf', { type: 'application/pdf' }),
      studio.assets,
      [...new Set([...contentPages, ...annotationPages])],
      studio.progressUpdate,
    );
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
          const revised = imported.get(old.pdfPage);
          if (!revised)
            return { ...old, pdfSourceId: revisedSource.pdfSourceId, pdfEditWarnings: warnings };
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
              : clone(old.annotations),
            ocr: contentPages.has(old.pdfPage) ? [] : clone(old.ocr || []),
            ocrText: contentPages.has(old.pdfPage) ? '' : old.ocrText || '',
            pdfEditWarnings: warnings,
          };
        });
      },
      { render: false },
    );
    this.sourceId = null;
    await studio.renderPreview();
    void studio.refreshThumbnails();
    await this.refresh();
    studio.status = warnings.length ? `${label} · ${warnings[0]}` : label;
    studio.publish();
    return result;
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
  async setFont(file, request) {
    if (!file || file.size <= 0 || file.size > 32 * 1024 * 1024)
      throw new Error('Choose a TrueType font smaller than 32 MB.');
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
    const name = file.name.replace(/\.(ttf|otf)$/i, '').trim() || 'Selected TrueType font';
    if (new TextEncoder().encode(name).length > 256 || /[\u0000-\u001f\u007f]/.test(name))
      throw new Error('Use a font filename of up to 256 bytes without control characters.');
    if (this.registeredFonts.size >= 64 && !this.registeredFonts.has(name))
      throw new Error('The font library supports up to 64 custom fonts.');
    const retainedBytes = [...this.registeredFonts].reduce(
      (sum, [key, data]) => sum + (key === name ? 0 : data.byteLength),
      0,
    );
    // Native sessions retain both the chosen default and the named registry.
    if (retainedBytes + file.size * 2 > 128 * 1024 * 1024)
      throw new Error('The custom fonts and default font must fit within 128 MB.');
    const font = new Uint8Array(await file.arrayBuffer());
    await this.studio.processor.request('pdf-font', {
      bytes: new Uint8Array(await (await this.studio.assets.get(page.pdfSourceId)).arrayBuffer()),
      font,
      fonts: [...this.registeredFonts]
        .filter(([key]) => key !== name)
        .map(([name, bytes]) => ({ name, bytes }))
        .concat({ name, bytes: font }),
    });
    if (this.studio.document !== before || this.studio.page?.id !== page.id)
      throw new Error('The document changed while loading the font. Choose it again.');
    this.font = font;
    this.objectEditing.fontName = name;
    this.registeredFonts.set(name, font);
    this.fonts = this.fonts.filter(
      (entry) => entry.key !== `registered:${name}` && entry.key !== 'default',
    );
    this.fonts.unshift(
      { key: 'default', name, reusable: true },
      { key: `registered:${name}`, name, reusable: true, registered: true },
    );
    this.draft.objectRunFont = `registered:${name}`;
    this.studio.status = 'Font selected for new and replacement PDF text';
    this.studio.publish();
  }
  async action(type, command = {}) {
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
        d.fieldValue = Array.isArray(field.value.value)
          ? field.value.value.join('\n')
          : String(field.value.value ?? '');
        this.studio.publish();
        return;
      }
      case 'pdf-set-field': {
        const field = this.info.fields.find((field) => field.name === d.fieldName);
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
            : { kind: 'text', value: d.fieldValue, multiline: d.fieldKind === 'multiline' };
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
      'pdf-object-select',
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
  )
    return studio.pdfEditing.action(command.type, command).catch((error) => studio.fail(error));
  return studio.run('Editing PDF…', () => studio.pdfEditing.action(command.type, command));
}
