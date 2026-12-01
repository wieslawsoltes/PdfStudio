import {
  History,
  newDocument,
  newPage,
  DEFAULT_ADJUSTMENTS,
  MAX_PAGES,
  pipelineFor,
  pipelinePlan,
  clone,
  validQuad,
  isEdited,
} from './model.js';
import { AssetStore, download, safeFilename } from './storage.js';
import {
  decodeImage,
  makeCanvas,
  canvasBlob,
  thumbnail,
  imageDataCanvas,
  pixelBytes,
} from './images.js';
import { Processor, requestPdfSource } from './processor.js';
import { Camera } from './camera.js';
import { OcrEngine } from './ocr.js';
import { ocrSourceKey } from './ocr-source-key.js';
import {
  importPdf,
  assemblePdf,
  rasterizePdfPage,
  renderPdfPagePreview,
  clearPdfRenderCache,
  registerPdfRenderSources,
  pdfSourcePageCount,
} from './pdf.js';
import { saveOriginalPdf } from './pdf-native-save.js';
import { assembleNativePages } from './pdf-native-assembly.js';
import { PdfEditingWorkspace } from './pdf-editing.js';
import { SigningWorkspace } from './signing-workspace.js';
import {
  paintAnnotations,
  hasRedactions,
  annotationBounds,
  normalizeReviewIdentities,
} from './annotations.js';
import { StorageManager } from './storage-providers/index.js';
import {
  scanAdjustments,
  scanReport,
  detectedCrop,
  cropRatio,
  reliableSkew,
} from './scan-workflow.js';
import { exportXfdf, importXfdf, mergeXfdf } from './xfdf.js';
import { PagePreviewScheduler } from './page-previews.js';
import { ActivePreviewScheduler, activePreviewResolution } from './active-preview.js';
import { ProjectLibrary } from './project-library.js';
import { DocumentToolsWorkspace } from './document-tools.js';
import { UiStateTransport } from './ui-state-transport.js';
import { ScanBatchWorkspace } from './scan-batch-workspace.js';
import { batchPageBinding, tagCaptureBatch } from './scan-batch.js';

function recordScanReport(studio, page, analysis) {
  (studio.scanReports ||= new Map()).set(page.id, scanReport(analysis));
  (studio.scanReportBindings ||= new Map()).set(page.id, batchPageBinding(page));
  studio.scanReportsRevision = (studio.scanReportsRevision || 0) + 1;
}

export class StudioController {
  constructor(runtime, { storageConfig = globalThis.pdfStudioStorageConfig || {} } = {}) {
    this.runtime = runtime;
    this.history = new History(newDocument());
    this.assets = new AssetStore();
    this.projectLibrary = new ProjectLibrary(this);
    this.processor = new Processor();
    this.selectedId = null;
    this.selection = new Set();
    this.selectionRevision = 0;
    this.tool = 'select';
    this.zoom = 1;
    this.pageLayout = 'single';
    this.showCover = false;
    this.pagePreviewRevision = 0;
    this.pagePreviewDocument = null;
    this.pagePreviews = new PagePreviewScheduler({
      state: () => ({ document: this.document, revision: this.pagePreviewRevision }),
      render: async (page, maxSide, options) =>
        paintAnnotations(await this.processed(page, maxSide, options), page.annotations),
      deliver: (id, revision, image) =>
        this.runtime.studioSetPagePreview?.(
          id,
          revision,
          pixelBytes(image.pixels),
          image.width,
          image.height,
        ),
    });
    this.thumbnailPreviews = new PagePreviewScheduler({
      state: () => ({ document: this.document, revision: this.pagePreviewRevision }),
      limit: 32,
      residentLimit: 128,
      sentLimit: 128,
      minSide: 160,
      maxSide: 300,
      render: async (page, maxSide, options) =>
        thumbnail(paintAnnotations(await this.processed(page, maxSide, options), page.annotations)),
      deliver: (id, _revision, image) =>
        this.runtime.studioSetThumbnail(id, pixelBytes(image.pixels), image.width, image.height),
    });
    try {
      const layout = localStorage.getItem('pdf-studio-page-layout');
      if (['single', 'continuous', 'facing', 'grid'].includes(layout)) this.pageLayout = layout;
      this.showCover = localStorage.getItem('pdf-studio-show-cover') === 'true';
    } catch {}
    this.draftCrop = null;
    this.compare = false;
    this.busy = false;
    this.progress = 0;
    this.status = 'Your documents stay on this device';
    this.error = null;
    this.cameraOpen = false;
    this.cameraStatus = '';
    this.annotationText = 'Text';
    this.annotationSize = 16;
    this.annotationColor = '#1a1a1a';
    this.annotationOpacity = 1;
    this.annotationWidth = 2;
    this.annotationFill = 'none';
    this.annotationAuthor = 'You';
    this.annotationContents = '';
    this.annotationStamp = 'APPROVED';
    this.selectedAnnotationId = null;
    this.scanReports = new Map();
    this.scanReportBindings = new Map();
    this.scanReportsRevision = 0;
    this.scanBatch = new ScanBatchWorkspace(this);
    this.captureBatchId = null;
    this.documentLocations = new Map();
    this.storageSaveOperation = null;
    this.exportNotices = null;
    this.pdfEditing = new PdfEditingWorkspace(this);
    this.signing = new SigningWorkspace(this);
    this.documentTools = new DocumentToolsWorkspace(this);
    this.workspaceMode = 'guided';
    try {
      if (localStorage.getItem('pdf-studio-workspace-mode') === 'advanced')
        this.workspaceMode = 'advanced';
    } catch {}
    this.ocrLanguage = 'eng';
    this.previewEpoch = 0;
    this.interactionEpoch = 0;
    this.publishPending = false;
    this.renderTimer = 0;
    this.saveTimer = 0;
    this.readyState = false;
    this.observePixelRatio();
    this.lastEdit = null;
    this.storage = new StorageManager({
      config: storageConfig,
      onChange: () => this.publish(),
    });
    this.camera = new Camera(
      (image) => {
        if (this.cameraOpen) this.setPreview(image);
      },
      (status) => {
        this.cameraStatus = status;
        this.publish();
      },
    );
    this.ocrEngine = new OcrEngine((status, progress) => {
      this.status = `OCR: ${status}`;
      this.progress = progress;
      this.publish();
    });
  }
  get document() {
    return this.history.document;
  }
  get page() {
    if (this.indexedPages !== this.document.pages) {
      this.indexedPages = this.document.pages;
      this.pageIndex = new Map(this.document.pages.map((page) => [page.id, page]));
    }
    return this.pageIndex.get(this.selectedId) || null;
  }
  snapshot() {
    if (this.pagePreviewDocument !== this.document) {
      const transition = this.previewTransition;
      const retainsPreviews =
        transition?.before === this.pagePreviewDocument &&
        transition?.after === this.document &&
        transition.before.id === this.document.id;
      this.previewBaseRevision = retainsPreviews ? this.pagePreviewRevision : null;
      this.previewInvalidatedPages = retainsPreviews ? [...transition.ids] : [];
      this.pagePreviewDocument = this.document;
      this.pagePreviewRevision = (this.pagePreviewRevision || 0) + 1;
      this.previewTransition = null;
      const state = { document: this.document, revision: this.pagePreviewRevision };
      const invalidated = retainsPreviews ? this.previewInvalidatedPages : null;
      this.activePreviews?.advance(transition?.before, this.document, invalidated);
      this.pagePreviews?.advance(state, invalidated);
      this.thumbnailPreviews?.advance(state, invalidated);
    }
    const storage = this.storage?.snapshot();
    const page = this.page;
    const dimensions = page
      ? pipelinePlan(page, page.width, page.height).logicalSize
      : [1000, 1000];
    return {
      documentId: this.document.id,
      title: this.document.title,
      projectLibrary: this.projectLibrary?.snapshot(),
      status: this.status,
      busy: this.busy || !!storage?.busy || !!this.projectLibrary?.busy,
      progress: this.progress * 100,
      error: this.error,
      exportNotices:
        this.exportNotices?.documentId === this.document.id ? this.exportNotices.warnings : [],
      pdfEditing: this.pdfEditing?.snapshot() || null,
      signing: this.signing?.snapshot() || null,
      documentTools: this.documentTools?.snapshot() || null,
      workflow: this.workflows?.snapshot() || null,
      canPasteAnnotation: !!this.annotationClipboard,
      pages: this.document.pages.map((p) => {
        const [width, height] = pipelinePlan(p, p.width, p.height).logicalSize;
        return {
          id: p.id,
          name: p.name,
          width: Math.round(width),
          height: Math.round(height),
          selected: this.selection.has(p.id),
        };
      }),
      selectedId: this.selectedId,
      tool: this.tool,
      zoom: this.zoom,
      pageLayout: this.pageLayout,
      showCover: this.showCover,
      previewRevision: this.pagePreviewRevision,
      previewBaseRevision: this.previewBaseRevision ?? null,
      previewInvalidatedPages: this.previewInvalidatedPages || [],
      crop: this.tool === 'crop' ? this.draftCrop : null,
      cropAspect: this.page?.cropAspect || 'auto',
      adjustments: this.page?.adjustments || { ...DEFAULT_ADJUSTMENTS },
      export: this.document.export,
      canUndo: this.history.undoStack.length > 0,
      canRedo: this.history.redoStack.length > 0,
      cameraOpen: this.cameraOpen,
      cameraStatus: this.cameraStatus,
      compareOriginal: this.compare,
      previewIncludesAnnotations: true,
      annotationText: this.annotationText,
      annotationSize: this.annotationSize,
      annotationColor: this.annotationColor,
      annotationOpacity: this.annotationOpacity ?? 1,
      annotationWidth: this.annotationWidth ?? 2,
      annotationFill: this.annotationFill || 'none',
      annotationAuthor: this.annotationAuthor || 'You',
      annotationContents: this.annotationContents || '',
      annotationStamp: this.annotationStamp || 'APPROVED',
      selectedAnnotationId: this.selectedAnnotationId || null,
      annotations: (page?.annotations || []).map((annotation) => ({
        ...annotation,
        bounds: annotationBounds(annotation, ...dimensions),
      })),
      comments: this.document.pages.flatMap((page, pageIndex) =>
        page.annotations.map((annotation) => ({
          ...annotation,
          pageId: page.id,
          pageName: page.name,
          pageIndex,
        })),
      ),
      workspaceMode: this.workspaceMode || 'guided',
      scanReport: this.scanReports?.get(this.selectedId) || null,
      storage: storage
        ? {
            ...storage,
            busy: storage.busy || !!this.storageSaveOperation,
            status: this.storageSaveOperation && !storage.busy ? this.status : storage.status,
            progress: this.storageSaveOperation && !storage.busy ? this.progress : storage.progress,
            documentLocations: this.documentLocations?.get(this.document.id) || {},
          }
        : undefined,
      selectionCount: this.selection.size,
      ocrLanguage: this.ocrLanguage,
      ocrText: this.page?.ocrText || '',
    };
  }
  publish() {
    if (!this.readyState || this.publishPending) return;
    this.publishPending = true;
    queueMicrotask(() => {
      this.publishPending = false;
      try {
        (this.uiStateTransport ||= new UiStateTransport()).send(this.snapshot(), this.runtime);
      } catch (error) {
        console.error('View state update failed', error);
      }
    });
  }
  setPreview(image) {
    this.runtime.studioSetPreview(pixelBytes(image.pixels), image.width, image.height);
  }
  ready() {
    // Publishing the initial native state and finishing startup are different
    // boundaries. Every caller must await the same initialization operation.
    if (!this.initialization)
      this.initialization = this.initialize().catch((error) => {
        this.initialization = null;
        throw error;
      });
    return this.initialization;
  }
  async initialize() {
    const initial = this.document;
    this.readyState = true;
    this.publish();
    await this.assets.open();
    await this.projectLibrary.initialize().catch((error) => {
      this.projectLibrary.error = error.message;
      this.publish();
    });
    void this.storage.initialize().catch((error) => this.fail(error));
    let processingError;
    try {
      await this.processor.ready();
    } catch (error) {
      processingError = error;
    }
    try {
      const saved = await this.assets.restore();
      if (saved && this.document === initial) {
        this.history.replace(saved);
        registerPdfRenderSources(this.assets, saved.pages);
        this.projectLibrary.managed.add(saved.id);
        this.projectLibrary.lastSavedDocument = this.document;
        this.ensureSelection();
        this.status = `Restored ${saved.pages.length} page${saved.pages.length === 1 ? '' : 's'} from this device`;
        this.publish();
        await this.renderPreview().catch((error) => {
          this.error = `The project is open, but its preview could not be rendered: ${error.message}`;
          this.publish();
        });
        void this.refreshThumbnails();
      }
    } catch (error) {
      this.status =
        'The last project could not be restored. You can open a saved .pdfstudio project.';
      this.publish();
      console.warn(error);
    }
    try {
      const face = new FontFace(
        'DejaVu Sans',
        `url(${new URL('vendor/DejaVuSans.ttf', document.baseURI).href})`,
      );
      document.fonts.add(await face.load());
    } catch {
      /* PDF embeds its own font; the preview falls back to system sans-serif. */
    }
    await this.workflows?.initialize();
    if (processingError) this.fail(processingError);
  }
  ensureSelection() {
    const pageIds = new Set(this.document.pages.map((page) => page.id));
    if (!pageIds.has(this.selectedId)) this.selectedId = this.document.pages[0]?.id || null;
    this.selection = new Set([...this.selection].filter((id) => pageIds.has(id)));
    if (!this.selection.size && this.selectedId) this.selection.add(this.selectedId);
    if (!this.page?.annotations.some((a) => a.id === this.selectedAnnotationId))
      this.selectedAnnotationId = null;
  }
  change(
    label,
    mutator,
    {
      render = true,
      publish = true,
      coalesce = false,
      structural = false,
      invalidatedPageIds = null,
    } = {},
  ) {
    const previous = this.history.undoStack.length,
      before = this.document,
      context = `${this.document.id}:${[...this.selection].sort().join(',')}`;
    if (structural) {
      // Native PDF revisions replace the page array and each affected page.
      // Share immutable annotation/OCR arrays instead of cloning/serializing
      // every page twice solely to detect a no-op after a successful edit.
      const next = { ...this.document, export: { ...this.document.export } };
      mutator(next);
      if (!this.history.commit(label, next)) return false;
    } else if (!this.history.change(label, mutator)) return false;
    // Only native edits with an explicit visual dependency set may preserve
    // pixels. Missing publications, undo, and other mutations fall back to a
    // complete invalidation, so a retained preview cannot cross an unseen edit.
    if (structural && Array.isArray(invalidatedPageIds)) {
      const pending = this.previewTransition;
      this.previewTransition = {
        before: pending?.after === before ? pending.before : before,
        after: this.document,
        ids: new Set([...(pending?.after === before ? pending.ids : []), ...invalidatedPageIds]),
      };
    } else this.previewTransition = null;
    if (
      coalesce &&
      this.lastEdit?.label === label &&
      this.lastEdit.context === context &&
      Date.now() - this.lastEdit.time < 700 &&
      this.history.undoStack.length > previous &&
      previous > 0
    )
      this.history.undoStack.splice(-1, 1);
    this.lastEdit = { label, context, time: Date.now() };
    this.ensureSelection();
    // fail() mirrors its message into status. Clear that stale failure only
    // after a real commit, preserving a newer operation's progress or notice.
    if (this.error && this.status === this.error) this.status = label;
    this.error = null;
    this.scheduleSave();
    if (publish) this.publish();
    if (render) this.scheduleRender();
    return true;
  }
  scheduleSave() {
    clearTimeout(this.saveTimer);
    this.saveTimer = setTimeout(async () => {
      if (this.assets.error) {
        this.status =
          'Local storage is full or unavailable. Save a project file to keep your originals and edits.';
        this.publish();
        return;
      }
      try {
        if (this.projectLibrary) await this.projectLibrary.save(this.document);
        else await this.assets.save(this.document);
      } catch (error) {
        this.status = 'Automatic recovery could not be saved. Use Save project to keep your work.';
        this.publish();
        console.warn(error);
      }
    }, 600);
  }
  scheduleRender() {
    this.previewEpoch++;
    clearTimeout(this.renderTimer);
    this.renderTimer = setTimeout(
      () => void this.renderPreview().catch((error) => this.fail(error)),
      120,
    );
  }
  async processed(page, maxSide = 0, options = {}) {
    options.signal?.throwIfAborted();
    const image = await this.sourceImage(page, maxSide, options);
    options.signal?.throwIfAborted();
    if (!isEdited(page) && !page.rotation) return image;
    const result = await this.processor.call(
      'process',
      image,
      pipelineFor(page, image.width, image.height),
      options,
    );
    options.signal?.throwIfAborted();
    return result;
  }
  async sourceImage(page, maxSide = 0, options = {}) {
    return page.pdfLazyRaster
      ? renderPdfPagePreview(page, this.assets, maxSide, options)
      : decodeImage(await this.assets.get(page.sourceId), maxSide);
  }
  async cropSource(page, maxSide = 1200) {
    const image = await this.sourceImage(page, maxSide);
    if (!page.adjustments.lens) return image;
    return this.processor.call(
      'process',
      image,
      pipelineFor(
        {
          ...page,
          crop: null,
          rotation: 0,
          adjustments: { ...DEFAULT_ADJUSTMENTS, lens: page.adjustments.lens },
        },
        image.width,
        image.height,
      ),
    );
  }
  activePreviewScope() {
    const page = this.page;
    if (!page || this.cameraOpen) return null;
    return {
      document: this.document,
      page,
      mode: this.tool === 'crop' ? 'crop' : this.compare ? 'compare' : 'processed',
      epoch: this.previewEpoch,
    };
  }
  adaptivePdfPreview() {
    return (
      !!this.page?.pdfLazyRaster && !isEdited(this.page) && this.tool !== 'crop' && !this.compare
    );
  }
  activePreviewSize(cssMaxSide) {
    if (!this.adaptivePdfPreview()) return 1500;
    if (!Number.isFinite(cssMaxSide) || cssMaxSide <= 0) {
      try {
        const bounds = JSON.parse(this.runtime.studioImageBounds?.() || 'null');
        if (bounds?.width > 0 && bounds?.height > 0)
          cssMaxSide = Math.max(bounds.width, bounds.height);
      } catch {
        // Older embedding hosts have no geometry contract; retain their bound.
      }
    }
    return activePreviewResolution(cssMaxSide, globalThis.devicePixelRatio);
  }
  observePixelRatio() {
    if (!globalThis.matchMedia) return;
    const query = globalThis.matchMedia(`(resolution: ${globalThis.devicePixelRatio || 1}dppx)`);
    this.pixelRatioQuery = query;
    query.addEventListener(
      'change',
      () => {
        this.observePixelRatio();
        // CSS geometry need not change when moving a window between displays.
        // Reuse the last explicit native demand with the new physical scale.
        const demand = this.activePreviewDemand;
        if (
          this.pagePreviewDocument === this.document &&
          demand?.revision === this.pagePreviewRevision &&
          demand.id === this.page?.id
        )
          void this.renderPreview(demand.cssMaxSide).catch((error) => this.fail(error));
      },
      { once: true },
    );
  }
  async renderPreview(cssMaxSide) {
    if (this.cameraOpen) return;
    const page = this.page;
    if (!page) {
      this.activePreviews?.invalidate();
      this.activePreviewDemand = null;
      this.runtime.studioClearPreview();
      return;
    }
    this.activePreviews ||= new ActivePreviewScheduler({
      state: () => this.activePreviewScope(),
      render: async ({ page, mode }, maxSide, options) => {
        const image =
          mode === 'crop'
            ? await this.cropSource(page, maxSide)
            : mode === 'compare'
              ? await this.sourceImage(page, maxSide, options)
              : await this.processed(page, maxSide, options);
        return mode === 'processed' ? paintAnnotations(image, page.annotations) : image;
      },
      deliver: ({ page, mode }, image) => {
        this.setPreview(image);
        if (mode === 'processed') {
          const small = thumbnail(image);
          this.runtime.studioSetThumbnail(
            page.id,
            pixelBytes(small.pixels),
            small.width,
            small.height,
          );
        }
      },
    });
    return this.activePreviews.request(this.activePreviewSize(cssMaxSide));
  }
  requestThumbnails(command) {
    if (this.pagePreviewDocument !== this.document || command.revision !== this.pagePreviewRevision)
      return;
    this.thumbnailDemand = command;
    return this.thumbnailPreviews?.request(command);
  }
  requestPagePreviews(command) {
    if (this.pagePreviewDocument !== this.document || command.revision !== this.pagePreviewRevision)
      return;
    let active;
    if (command.active?.id === this.page?.id && this.adaptivePdfPreview()) {
      const cssMaxSide = Number(command.active.cssMaxSide);
      if (Number.isFinite(cssMaxSide) && cssMaxSide > 0) {
        this.activePreviewDemand = {
          revision: command.revision,
          id: command.active.id,
          cssMaxSide,
        };
        active = this.renderPreview(cssMaxSide);
      }
    }
    const pages = this.pagePreviews?.request(command);
    return active ? Promise.all([active, pages]) : pages;
  }
  async refreshThumbnails() {
    // The native virtual list reports mounted rows. Never sweep an entire
    // document in response to an edit; visible rows request their new revision.
    const demand = this.thumbnailDemand;
    if (this.pagePreviewDocument === this.document && demand?.revision === this.pagePreviewRevision)
      return this.thumbnailPreviews?.request(demand);
  }
  fail(error, guidanceOperation = this.guidanceOperation) {
    if (guidanceOperation) {
      if (error?.name === 'AbortError' || error?.kind === 'cancelled')
        guidanceOperation.cancelled = true;
      else guidanceOperation.error = error?.message || String(error);
    }
    this.error = error?.message || String(error);
    this.status = this.error;
    this.publish();
    console.error(error);
  }
  async run(label, action, { rethrow = false } = {}) {
    if (this.busy || this.projectLibrary?.busy) {
      if (this.guidanceOperation)
        this.guidanceOperation.error = 'Wait for the current document operation to finish.';
      if (rethrow) throw new Error('Wait for the current document operation to finish.');
      return;
    }
    const guidanceOperation = this.guidanceOperation;
    this.busy = true;
    this.error = null;
    this.status = label;
    this.progress = 0;
    this.publish();
    try {
      const result = await action();
      // Some actions publish their own completion message; retain it. If only
      // the starting label remains, do not leave idle UI claiming work continues.
      if (!this.error && this.status === label) this.status = 'Ready';
      return result;
    } catch (error) {
      if (guidanceOperation) {
        if (error?.name === 'AbortError' || error?.kind === 'cancelled')
          guidanceOperation.cancelled = true;
        else guidanceOperation.error = error?.message || String(error);
      }
      if (error?.name !== 'AbortError' && error?.kind !== 'cancelled') this.fail(error);
      else this.status = 'Operation cancelled';
      if (rethrow) throw error;
    } finally {
      this.busy = false;
      this.progress = 0;
      this.publish();
    }
  }
  progressUpdate = (message, value) => {
    this.status = message;
    this.progress = Math.max(0, Math.min(1, Number(value) || 0));
    this.publish();
  };
  async importFiles(files, { newProject = false, title } = {}) {
    files = [...files];
    if (!files.length) return;
    const captureBatchId = crypto.randomUUID();
    if (files.some((file) => /\.xfdf$/i.test(file.name || ''))) {
      if (files.length !== 1)
        throw new Error('Import a comment file on its own into the open document.');
      await this.importComments(files[0]);
      return;
    }
    const projects = files.filter((file) => /\.pdfstudio$/i.test(file.name || ''));
    if (projects.length) {
      if (files.length !== 1)
        throw new Error('Open a project on its own; import images and PDFs in a separate batch.');
      await this.openProject(projects[0]);
      return;
    }
    if (files.reduce((size, file) => size + file.size, 0) > 512 * 1024 * 1024)
      throw new Error('Import batches are limited to 512 MB. Import smaller batches.');
    if (newProject) this.requireProjectStorageSession();
    const target = newProject ? newDocument() : this.document;
    if (newProject)
      target.title = this.projectTitle(
        title ||
          (files.length === 1
            ? String(files[0].name || 'Imported document')
                .replace(/\.[^.]+$/, '')
                .slice(0, 200)
            : 'Imported documents'),
      );
    const imported = [];
    const locked = [];
    const failures = [];
    for (const [index, file] of files.entries()) {
      if (target.pages.length + imported.length >= MAX_PAGES) {
        failures.push(
          `The document reached the ${MAX_PAGES.toLocaleString()}-page limit; remaining files were not imported.`,
        );
        break;
      }
      this.progressUpdate(
        `Importing ${file.name || 'photo'} (${index + 1}/${files.length})`,
        index / files.length,
      );
      try {
        if (file.type === 'application/pdf' || /\.pdf$/i.test(file.name || '')) {
          imported.push(
            ...tagCaptureBatch(
              await importPdf(
                file,
                this.assets,
                this.progressUpdate,
                MAX_PAGES - target.pages.length - imported.length,
                { lazy: true },
              ),
              { id: captureBatchId, kind: 'import', sourceName: file.name },
            ),
          );
          continue;
        }
        const image = await decodeImage(file, 300);
        if (image.originalWidth > 20000 || image.originalHeight > 20000)
          throw new Error(
            'Image dimensions exceed 20,000 pixels. Resize the original before importing.',
          );
        const id = await this.assets.put(file);
        imported.push(
          ...tagCaptureBatch(
            [
              newPage(
                id,
                file.name || `Scan ${target.pages.length + imported.length + 1}`,
                image.originalWidth,
                image.originalHeight,
              ),
            ],
            { id: captureBatchId, kind: 'import', sourceName: file.name },
          ),
        );
      } catch (error) {
        if (error?.name === 'PasswordException') locked.push(file);
        else failures.push(`${file.name || 'Photo'}: ${error.message || error}`);
      }
    }
    // Reserve the entire deferred batch before committing any usable pages.
    // Locked files bind to the actual destination after that commit, rather
    // than to the previous project that happened to be active while parsing.
    if (locked.length) this.documentTools.ensureUnlockCapacity(locked.length);
    if (imported.length) {
      const firstPdf =
        target.pages.length === 0 &&
        files.length === 1 &&
        imported.every((page) => page.pdfSourceId);
      normalizeReviewIdentities(imported, target.pages);
      const append = (doc) => {
        doc.pages.push(...imported);
        if (firstPdf) {
          doc.title = newProject
            ? target.title
            : this.projectTitle(
                String(files[0].name || 'Document')
                  .replace(/\.pdf$/i, '')
                  .slice(0, 200) || 'Document',
              );
          doc.export.paper = 'original';
          doc.export.margins = 0;
        }
      };
      if (newProject) {
        append(target);
        // Parsing and validation finish before saving or replacing the current
        // project. A failed import must not activate an empty placeholder.
        await this.replaceProject(target, { label: 'Open imported document' });
      } else this.change('Import pages', append, { render: false });
      this.selectedId = imported[0].id;
      this.selection = new Set([this.selectedId]);
      this.tool = 'select';
      this.compare = false;
      if (!newProject)
        this.status = `Added ${imported.length} page${imported.length === 1 ? '' : 's'}`;
      this.publish();
      if (!newProject) {
        await this.renderPreview().catch((error) => {
          this.error = `The pages were imported, but their preview could not be rendered: ${error.message}`;
          this.publish();
        });
        void this.refreshThumbnails(imported);
      }
    }
    const deferredImport = locked.length
      ? this.documentTools.queueLockedBatch(locked, {
          batchId: captureBatchId,
          newProject: newProject && !imported.length,
          title: target.title,
        })
      : undefined;
    if (failures.length) {
      const error = new Error(
        `${imported.length ? `${imported.length} pages were added. ` : ''}${failures.join('\n')}`,
      );
      if (deferredImport) {
        // Keep the original operation attached to its pending password flow.
        // Report partial failure after that flow settles so a workflow cannot
        // retry while files from the same attempt are still able to import.
        this.error = error.message;
        this.publish();
        const completion = deferredImport.completion.then(() => {
          throw error;
        });
        void completion.catch(() => {});
        return Object.freeze({ ...deferredImport, completion });
      }
      throw error;
    }
    return deferredImport;
  }
  projectTitle(value = 'Untitled project') {
    const title = String(value || 'Untitled project').trim();
    if (!title || title.length > 200 || /[\u0000-\u001f]/.test(title))
      throw new Error('Enter a project name between 1 and 200 characters.');
    return title;
  }
  requireProjectStorageSession() {
    if (this.assets?.requiresReload)
      throw this.assets.error || new Error('Reload Pdf Studio before switching projects.');
  }
  async createProject(title) {
    this.requireProjectStorageSession();
    title = this.projectTitle(title);
    if (this.projectLibrary?.available) return this.projectLibrary.create(title);
    const document = newDocument();
    document.title = title;
    await this.activateDocument(document, { preserveHistory: true, label: 'New project' });
    this.status = `Created ${title}. Browser storage is unavailable; save a project file to keep your work.`;
    this.publish();
    return document;
  }
  async replaceProject(document, { label = 'Open project' } = {}) {
    this.requireProjectStorageSession();
    const persistent = !!this.projectLibrary?.available;
    if (persistent) {
      return this.projectLibrary.perform(async () => {
        await this.projectLibrary.flush({ duringOperation: true });
        await this.projectLibrary.save(document, { force: true });
        await this.activateDocument(document, { label });
        this.projectLibrary.lastSavedDocument = this.document;
        return this.document;
      });
    }
    await this.activateDocument(document, { preserveHistory: true, label });
    this.status = `Opened ${document.title}. Browser storage is unavailable; save a project file to keep your work.`;
    this.publish();
    return this.document;
  }
  async openProject(file) {
    this.requireProjectStorageSession();
    const document = await this.assets.unpack(file),
      first = document.pages[0];
    // Validate the original independently of optional image processing. A
    // failed processing worker must not prevent opening a healthy archive.
    if (first) await this.sourceImage(first, 300);
    return this.replaceProject(document);
  }
  async activateDocument(document, { preserveHistory = false, label = 'Open project' } = {}) {
    clearTimeout(this.saveTimer);
    clearTimeout(this.renderTimer);
    this.camera?.stop();
    this.cameraOpen = false;
    this.interactionEpoch++;
    this.previewEpoch++;
    this.lastEdit = null;
    this.previewTransition = null;
    this.activePreviews?.invalidate();
    this.pagePreviews?.invalidate();
    this.thumbnailPreviews?.invalidate();
    // These retire their old generation synchronously. Disposal can finish in
    // the background; the serial processor queue keeps its cache-clear barrier
    // ahead of all requests for the newly activated document.
    for (const [resource, dispose] of [
      ['text recognition', () => this.ocrEngine?.close()],
      ['PDF previews', () => clearPdfRenderCache(this.assets)],
      ['PDF processing cache', () => this.processor.request('pdf-cache-clear')],
    ]) {
      try {
        void Promise.resolve(dispose()).catch((error) =>
          console.warn(`Could not release previous ${resource} resources`, error),
        );
      } catch (error) {
        console.warn(`Could not release previous ${resource} resources`, error);
      }
    }
    registerPdfRenderSources(this.assets, document.pages);
    if (preserveHistory) this.history.commit(label, document);
    else this.history.replace(document);
    this.selectedId = null;
    this.selectedAnnotationId = null;
    this.selection.clear();
    this.selectionRevision = (this.selectionRevision || 0) + 1;
    this.ensureSelection();
    this.tool = 'select';
    this.draftCrop = null;
    this.compare = false;
    this.error = null;
    this.status = `Opened ${document.title}`;
    this.publish();
    await this.renderPreview().catch((error) => {
      this.error = `The project is open, but its preview could not be rendered: ${error.message}`;
      this.publish();
    });
    void this.refreshThumbnails();
  }
  async addBlank() {
    const canvas = makeCanvas(1240, 1754);
    try {
      const ctx = canvas.getContext('2d');
      ctx.fillStyle = '#fff';
      ctx.fillRect(0, 0, canvas.width, canvas.height);
      const id = await this.assets.put(await canvasBlob(canvas));
      const page = newPage(
        id,
        `Page ${this.document.pages.length + 1}`,
        canvas.width,
        canvas.height,
      );
      this.change('Add blank page', (doc) => doc.pages.push(page));
      this.selectedId = page.id;
      this.selection = new Set([page.id]);
      this.publish();
      this.scheduleRender();
    } finally {
      canvas.width = canvas.height = 1;
    }
  }
  async findEdges() {
    if (!this.page) return;
    const page = this.page,
      epoch = this.interactionEpoch,
      source = await this.cropSource(page, 1200);
    const analysis = await this.processor.call('analyze', source, {
      aspect_ratio: cropRatio(page.cropAspect),
    });
    const result = analysis.detection;
    if (epoch !== this.interactionEpoch || this.page?.id !== page.id) return;
    recordScanReport(this, page, analysis);
    this.tool = 'crop';
    this.compare = false;
    const points = result.quad?.points.map((p) => [
      Math.max(0, Math.min(1, p.x / Math.max(1, source.width - 1))),
      Math.max(0, Math.min(1, p.y / Math.max(1, source.height - 1))),
    ]);
    if (points && validQuad(points) && result.confidence >= 0.35) {
      this.draftCrop = points;
      this.status = `Edges found · ${Math.round(result.confidence * 100)}% confidence. Review the four corners before applying.`;
    } else {
      this.draftCrop = page.crop || [
        [0.03, 0.03],
        [0.97, 0.03],
        [0.97, 0.97],
        [0.03, 0.97],
      ];
      this.status =
        'The document boundary is uncertain. Drag the four corners to outline the page.';
    }
    this.publish();
    await this.renderPreview();
  }
  async analyzePages(
    ids,
    { enhance = false, prepare = false, signal, beforePage, onProgress } = {},
  ) {
    const sourceDocument = this.document;
    const assertCurrent = () => {
      if (signal?.aborted)
        throw signal.reason || new DOMException('Scan preparation cancelled.', 'AbortError');
      if (this.document !== sourceDocument)
        throw new Error(
          'The document changed during scan preparation. Review the current pages and try again.',
        );
    };
    const pages = this.document.pages.filter((p) => ids.has(p.id));
    if (!pages.length) return;
    if (prepare && pages.some((p) => p.annotations.length))
      throw new Error(
        'Remove annotations before preparing page geometry. Undo can restore the annotations. Auto-adjust can improve tone without moving annotations.',
      );
    const measured = new Map();
    let cropped = 0,
      aligned = 0;
    for (const [index, original] of pages.entries()) {
      await beforePage?.({ index, total: pages.length, pageId: original.id });
      assertCurrent();
      this.progressUpdate(
        `Analyzing ${original.name} (${index + 1}/${pages.length})`,
        index / pages.length,
      );
      const page = {
        ...original,
        adjustments: { ...original.adjustments },
        crop: original.crop ? clone(original.crop) : null,
      };
      let detection = null,
        boundaryWarnings = [];
      if (prepare) {
        const source = await this.cropSource(page, 1400);
        const found = await this.processor.call(
          'analyze',
          source,
          {
            aspect_ratio: cropRatio(page.cropAspect),
          },
          { signal },
        );
        assertCurrent();
        detection = found.detection;
        const crop = detectedCrop(detection, source.width, source.height);
        if (crop) {
          page.crop = crop;
          cropped++;
        } else
          boundaryWarnings.push(
            'No confident replacement crop was found; existing page boundaries were retained.',
          );
        if (detection.confidence < 0.75)
          boundaryWarnings.push('Review all crop corners before exporting.');
      }
      const neutral = {
        ...page,
        adjustments: {
          ...DEFAULT_ADJUSTMENTS,
          lens: page.adjustments.lens,
          deskew: prepare ? 0 : page.adjustments.deskew,
        },
      };
      const image = await this.processed(neutral, 1400, { signal });
      const analysis = await this.processor.call(
        'analyze',
        image,
        { detect_page: false },
        { signal },
      );
      assertCurrent();
      if (detection) analysis.detection = detection;
      analysis.warnings = [...boundaryWarnings, ...(analysis.warnings || [])];
      page.adjustments = scanAdjustments(analysis, page.adjustments);
      if (prepare && analysis.paper_like && reliableSkew(analysis.skew)) {
        page.adjustments.deskew = analysis.skew.degrees;
        aligned++;
      }
      recordScanReport(this, enhance || prepare ? page : original, analysis);
      measured.set(page.id, { adjustments: page.adjustments, crop: page.crop });
      onProgress?.({ completed: index + 1, total: pages.length });
    }
    assertCurrent();
    if (enhance || prepare) {
      this.change(
        prepare ? 'Prepare scans' : 'Auto-adjust scans',
        (doc) => {
          doc.pages = doc.pages.map((page) => {
            const next = measured.get(page.id);
            return next
              ? {
                  ...page,
                  adjustments: next.adjustments,
                  ...(prepare ? { crop: next.crop } : {}),
                  ocr: [],
                  ocrText: '',
                }
              : page;
          });
        },
        { structural: true, invalidatedPageIds: [...measured.keys()] },
      );
      this.tool = 'select';
      this.compare = false;
      this.draftCrop = null;
      void this.refreshThumbnails();
    }
    this.status = prepare
      ? `Prepared ${pages.length} page${pages.length === 1 ? '' : 's'} · ${cropped} crops · ${aligned} alignment measurements accepted. Review scan diagnostics.`
      : `${enhance ? 'Adjusted' : 'Analyzed'} ${pages.length} page${pages.length === 1 ? '' : 's'} using measured image quality.`;
    this.publish();
  }
  async capture({ replacePageId = null } = {}) {
    const epoch = this.camera.epoch,
      documentId = this.document.id,
      replacement = replacePageId
        ? this.document.pages.find((page) => page.id === replacePageId)
        : null;
    if (replacePageId && (!replacement || replacement.pdfSourceId))
      throw new Error('Choose a captured image page to retake.');
    if (replacement?.annotations?.length)
      throw new Error(
        'This page contains review annotations. Preserve or remove them before replacing its image.',
      );
    const check = () => {
      if (
        !this.cameraOpen ||
        this.camera.epoch !== epoch ||
        this.document.id !== documentId ||
        (replacement &&
          this.document.pages.find((page) => page.id === replacement.id) !== replacement)
      )
        throw new DOMException('Camera capture cancelled.', 'AbortError');
    };
    check();
    const blob = await this.camera.capture();
    const image = await decodeImage(blob, 1200);
    const analysis = await this.processor.call('analyze', image, {});
    const result = analysis.detection;
    check();
    const id = await this.assets.put(blob);
    check();
    const page = tagCaptureBatch(
      [
        newPage(
          id,
          `Scan ${this.document.pages.length + 1}`,
          image.originalWidth,
          image.originalHeight,
        ),
      ],
      {
        id: replacement?.captureBatchId || (this.captureBatchId ||= crypto.randomUUID()),
        kind: 'camera',
      },
    )[0];
    if (replacement) {
      page.id = replacement.id;
      page.name = replacement.name;
    }
    const points = result.quad?.points.map((p) => [
      Math.max(0, Math.min(1, p.x / Math.max(1, image.width - 1))),
      Math.max(0, Math.min(1, p.y / Math.max(1, image.height - 1))),
    ]);
    if (points && validQuad(points) && result.confidence >= 0.65) page.crop = points;
    page.adjustments = scanAdjustments(analysis);
    if (page.crop && analysis.paper_like && reliableSkew(analysis.skew))
      page.adjustments.deskew = analysis.skew.degrees;
    recordScanReport(this, page, analysis);
    this.change(
      replacement ? 'Retake scan page' : 'Capture page',
      (doc) => {
        if (replacement)
          doc.pages[doc.pages.findIndex((item) => item.id === replacement.id)] = page;
        else doc.pages.push(page);
      },
      { render: false },
    );
    this.selectedId = page.id;
    this.selection = new Set([page.id]);
    this.cameraStatus = `Captured ${this.document.pages.length} page${this.document.pages.length === 1 ? '' : 's'}. Position the next page, or choose Done to review.`;
    this.status = 'Page captured';
    this.publish();
    void this.refreshThumbnails([page]);
  }
  async recognize() {
    if (!this.page) return;
    const id = this.page.id,
      documentId = this.document.id,
      revision = JSON.stringify(this.page);
    const page = clone(this.page);
    if (hasRedactions(page))
      throw new Error(
        'Remove redactions before recognizing text. Redacted PDFs omit the text layer for privacy.',
      );
    const result = await this.ocrEngine.recognizeSource(
      ocrSourceKey(page),
      (options) => this.processed(page, 2600, options),
      this.ocrLanguage,
    );
    if (
      this.document.id !== documentId ||
      JSON.stringify(this.document.pages.find((p) => p.id === id)) !== revision
    )
      return;
    this.change(
      'Recognize text',
      (doc) => {
        const target = doc.pages.find((p) => p.id === id);
        target.ocr = result.words;
        target.ocrText = result.text;
      },
      { render: false },
    );
    this.status = `Recognized ${result.words.length} words. Export PDF to include searchable text.`;
  }
  async createPdf(selectedOnly = false, { sourceDocument = this.document } = {}) {
    const document = clone(sourceDocument);
    // Selection must not discard the source-wide redaction boundary: retained
    // sibling pages can reference hidden content from an omitted redacted page.
    const redactedSourceIds = new Set(
      document.pages
        .filter(hasRedactions)
        .map((page) => page.pdfSourceId)
        .filter(Boolean),
    );
    let warnings = [];
    if (selectedOnly) document.pages = document.pages.filter((p) => this.selection.has(p.id));
    const preserve =
      !document.export.flattenAnnotations &&
      document.export.paper === 'original' &&
      document.export.margins === 0 &&
      !document.export.watermark &&
      !document.export.pageNumbers &&
      !document.pages.some((page) => redactedSourceIds.has(page.pdfSourceId));
    const original = preserve
      ? await saveOriginalPdf(document, this.assets, {
          sourcePageCount: (sourceId) => pdfSourcePageCount(sourceId, this.assets),
          compactSource: async (sourceId, original) => {
            if (!(await this.assets.revisionInfo(sourceId)).appended) return original;
            const result = await requestPdfSource(
              this.processor,
              'pdf-save-compacted',
              {},
              sourceId,
              async () => new Uint8Array(await original.arrayBuffer()),
            );
            return result.unchanged
              ? original
              : new Blob([result.bytes], { type: 'application/pdf' });
          },
          onWarnings: (notices) => {
            warnings = [...new Set([...warnings, ...notices])];
          },
          assembleNative: (document, assets) =>
            assembleNativePages(document, assets, this.processor, this.progressUpdate),
          loadFont: async () => {
            const response = await fetch(
              new URL('vendor/DejaVuSans.ttf', globalThis.document.baseURI),
            );
            if (!response.ok) throw new Error('The annotation font could not be loaded.');
            return new Uint8Array(await response.arrayBuffer());
          },
        })
      : null;
    const blob =
      original ||
      (await assemblePdf(
        document,
        this.assets,
        async (page) => {
          const image = page.pdfSourceId
            ? await rasterizePdfPage(page, this.assets, document.export.dpi)
            : await decodeImage(await this.assets.get(page.sourceId));
          const plan = pipelinePlan(page, image.width, image.height),
            output = await this.processor.call('process', image, plan.settings);
          const odd = page.rotation % 180 !== 0,
            [logicalWidth, logicalHeight] = plan.logicalSize;
          if (image.natural) {
            output.physicalWidth =
              logicalWidth *
              (odd ? image.natural.height / image.height : image.natural.width / image.width);
            output.physicalHeight =
              logicalHeight *
              (odd ? image.natural.width / image.width : image.natural.height / image.height);
          } else {
            const sourceScale = Math.min(
              image.originalWidth / image.width,
              image.originalHeight / image.height,
            );
            output.physicalWidth = (logicalWidth * sourceScale * 72) / document.export.dpi;
            output.physicalHeight = (logicalHeight * sourceScale * 72) / document.export.dpi;
          }
          return output;
        },
        this.progressUpdate,
        { redactedSourceIds },
      ));
    this.exportNotices = { documentId: document.id, warnings };
    return {
      blob,
      document,
      warnings,
      name: `${safeFilename(document.title)}${selectedOnly ? '-selected' : ''}.pdf`,
    };
  }
  async exportPdf(selectedOnly = false) {
    const { blob, document, name, warnings } = await this.createPdf(selectedOnly);
    download(blob, name);
    this.status = `Exported ${document.pages.length} page${document.pages.length === 1 ? '' : 's'} · ${(blob.size / 1024 / 1024).toFixed(2)} MB${warnings.length ? ` · ${warnings.length} export notice${warnings.length === 1 ? '' : 's'} — see Last export notices` : ''}`;
  }
  async exportImage() {
    if (!this.page) return;
    const page = clone(this.page),
      image = paintAnnotations(await this.processed(page), page.annotations),
      canvas = imageDataCanvas(image);
    try {
      download(await canvasBlob(canvas), `${safeFilename(page.name)}.png`);
    } finally {
      canvas.width = canvas.height = 1;
    }
    this.status = 'Exported processed page as PNG';
  }
  async saveProject() {
    const document = clone(this.document);
    download(await this.assets.pack(document), `${safeFilename(document.title)}.pdfstudio`);
    this.status = document.pages.some(hasRedactions)
      ? 'Saved editable project; original content and redactions remain reversible'
      : 'Saved project with original images and reversible edits';
  }
  async importComments(file) {
    if (!this.document.pages.length)
      throw new Error('Open the matching PDF or project before importing comments.');
    if (file.size > 16 * 1024 * 1024) throw new Error('Comment files are limited to 16 MB.');
    const result = importXfdf(await file.text(), this.document);
    const candidate = mergeXfdf(this.document, result);
    const count = result.pages.reduce((total, page) => total + page.annotations.length, 0);
    this.change('Import review comments', (doc) => {
      doc.pages = candidate.pages;
    });
    this.status = `Imported ${count} annotation${count === 1 ? '' : 's'}${result.warnings.length ? ` · ${result.warnings.join(' ')}` : ''}`;
    void this.refreshThumbnails();
  }
  exportComments() {
    const xml = exportXfdf(this.document, { filename: `${safeFilename(this.document.title)}.pdf` });
    download(
      new Blob([xml], { type: 'application/vnd.adobe.xfdf' }),
      `${safeFilename(this.document.title)}.xfdf`,
    );
    this.status = 'Exported editable comments as XFDF';
    this.publish();
  }
}
