import {
  DEFAULT_ADJUSTMENTS,
  clone,
  clamp,
  validQuad,
  rotatePage,
  MAX_PAGES,
  newDocument,
  isEdited,
} from './model.js';
import { ANNOTATION_KINDS, duplicateAnnotation } from './annotations.js';
import { annotationTool, annotationDefaults, dispatchAnnotation } from './annotation-actions.js';
import { dispatchStorage } from './storage-actions.js';
import { cropMargin, reliableSkew } from './scan-workflow.js';
import { validOcrLanguage } from './ocr.js';
import { dispatchPdfEditing } from './pdf-editing.js';
import { dispatchSigning } from './signing-workspace.js';
import { dispatchProject } from './project-library.js';
import { dispatchDocumentTools } from './document-tools.js';

/** UI commands, keyboard shortcuts, and integrations share the same dispatcher. */
export function installCommands(studio, pickers) {
  const selectedIds = () =>
    studio.selection.size
      ? studio.selection
      : new Set(studio.selectedId ? [studio.selectedId] : []);
  const edit = (label, fn, options) => {
    const ids = selectedIds();
    return studio.change(
      label,
      (doc) => {
        for (const page of doc.pages) if (ids.has(page.id)) fn(page);
      },
      options,
    );
  };
  const geometryGuard = (page, changed = true) => {
    if (changed && page.annotations.length)
      throw new Error(
        'Remove annotations before changing crop, deskew, or lens geometry. Undo can restore the annotations.',
      );
  };
  const invalidate = () => {
    studio.interactionEpoch = (studio.interactionEpoch || 0) + 1;
    studio.lastEdit = null;
  };
  const resetToolForPage = () => {
    if (studio.tool !== 'pdf-object' || !studio.page?.pdfSourceId || isEdited(studio.page))
      studio.tool = 'select';
  };
  return function dispatch(command) {
    try {
      if (typeof command === 'string') command = JSON.parse(command);
      if (!command || typeof command !== 'object' || typeof command.type !== 'string')
        throw new Error('Invalid editor command.');
      const { type, value, key } = command;
      if (type === 'view-thumbnails') return studio.requestThumbnails?.(command);
      if (type === 'view-pages') {
        return studio.requestPagePreviews?.(command);
      }
      if (type === 'appearance') {
        studio.appearance?.setPreference(value);
        return;
      }
      if (type === 'workflow') return studio.workflows?.handle(command);
      if (
        (studio.busy || studio.storage?.busy) &&
        !['camera-close', 'crop-cancel', 'storage-cancel'].includes(type)
      )
        return;
      if (type.startsWith('storage-')) return dispatchStorage(studio, command);
      if (type.startsWith('doc-') || type.startsWith('cert-'))
        return dispatchDocumentTools(studio, command, pickers);
      if (type === 'project-import') {
        studio.projectImportRequested = true;
        pickers.files.click();
        return;
      }
      if (type.startsWith('project-')) return dispatchProject(studio, command);
      if (type === 'pdf-add-image' || type === 'pdf-replace-image') {
        if (!studio.page?.pdfSourceId) throw new Error('Open an existing PDF first.');
        studio.pdfImageRequest = studio.pdfEditing.imageRequest(type === 'pdf-replace-image');
        pickers.pdfImage.click();
        return;
      }
      if (type === 'pdf-object-font') {
        if (!studio.page?.pdfSourceId) throw new Error('Open an existing PDF first.');
        studio.pdfFontRequest = {
          documentId: studio.document.id,
          pageId: studio.page.id,
          sourceId: studio.page.pdfSourceId,
        };
        pickers.pdfFont.click();
        return;
      }
      if (type.startsWith('pdf-')) return dispatchPdfEditing(studio, command);
      if (type.startsWith('signing-')) return dispatchSigning(studio, command);
      if (type === 'annotate' || type.startsWith('annotation-'))
        return dispatchAnnotation(studio, command);
      switch (type) {
        case 'page-layout':
          if (!['single', 'continuous', 'facing', 'grid'].includes(value)) return;
          studio.pageLayout = value;
          try {
            localStorage.setItem('pdf-studio-page-layout', value);
          } catch {}
          studio.publish();
          return;
        case 'view-cover':
          studio.showCover = !!value;
          try {
            localStorage.setItem('pdf-studio-show-cover', String(studio.showCover));
          } catch {}
          studio.publish();
          return;
        case 'ui-mode':
          if (!['guided', 'advanced'].includes(value)) return;
          studio.workspaceMode = value;
          try {
            localStorage.setItem('pdf-studio-workspace-mode', value);
          } catch {}
          studio.publish();
          return;
        case 'new-document':
          if (studio.projectLibrary?.available)
            return studio.run('Creating project…', () => studio.projectLibrary.create());
          invalidate();
          studio.camera.stop();
          studio.cameraOpen = false;
          studio.change('New document', (doc) => Object.assign(doc, newDocument()));
          studio.selectedId = null;
          studio.selectedAnnotationId = null;
          studio.selection.clear();
          studio.selectionRevision = (studio.selectionRevision || 0) + 1;
          studio.tool = 'select';
          studio.draftCrop = null;
          studio.compare = false;
          studio.status = 'New document';
          studio.publish();
          return;
        case 'import':
          studio.projectImportRequested = false;
          pickers.files.click();
          return;
        case 'open-project':
          pickers.project.click();
          return;
        case 'comments-import':
          pickers.comments.click();
          return;
        case 'comments-export':
          return studio.run('Exporting comments…', () => studio.exportComments());
        case 'save-project':
          return studio.run('Saving project…', () => studio.saveProject());
        case 'export':
          return studio.run('Preparing PDF…', () => studio.exportPdf());
        case 'export-selected':
          return studio.run('Preparing selected pages…', () => studio.exportPdf(true));
        case 'export-image':
        case 'export-png':
          return studio.run('Preparing PNG…', () => studio.exportImage());
        case 'sample':
          return studio.run('Opening sample scan…', async () => {
            const response = await fetch(new URL('samples/scan-photo.png', document.baseURI));
            if (!response.ok) throw new Error('Sample scan could not be loaded.');
            await studio.importFiles([
              new File([await response.blob()], 'Sample document scan.png', { type: 'image/png' }),
            ]);
          });
        case 'add-blank':
          if (studio.document.pages.length >= MAX_PAGES)
            throw new Error(
              `This document has reached the ${MAX_PAGES.toLocaleString()}-page limit.`,
            );
          return studio.run('Adding page…', () => studio.addBlank());
        case 'camera':
          invalidate();
          studio.captureBatchId = crypto.randomUUID();
          return studio.run('Starting camera…', async () => {
            studio.cameraOpen = true;
            studio.tool = 'select';
            studio.previewEpoch++;
            studio.publish();
            try {
              await studio.camera.start();
            } catch (error) {
              studio.cameraOpen = false;
              studio.camera.stop();
              studio.scheduleRender();
              throw error;
            }
          });
        case 'camera-capture':
          if (studio.document.pages.length >= MAX_PAGES)
            throw new Error(
              `This document has reached the ${MAX_PAGES.toLocaleString()}-page limit.`,
            );
          return studio.run('Capturing page…', () => studio.capture());
        case 'camera-switch':
          return studio.run('Switching camera…', async () => {
            try {
              await studio.camera.switch();
            } catch (error) {
              studio.cameraOpen = false;
              studio.scheduleRender();
              throw error;
            }
          });
        case 'camera-close':
          invalidate();
          studio.camera.stop();
          studio.cameraOpen = false;
          studio.status = 'Review your captured pages, then export a PDF';
          studio.publish();
          studio.scheduleRender();
          return;
        case 'undo':
        case 'redo':
          invalidate();
          studio.history[type]();
          studio.ensureSelection();
          studio.draftCrop = null;
          resetToolForPage();
          studio.scheduleSave();
          studio.publish();
          studio.scheduleRender();
          void studio.refreshThumbnails();
          return;
        case 'select-page':
          if (!studio.document.pages.some((p) => p.id === command.id)) return;
          invalidate();
          studio.selectedId = command.id;
          studio.selectedAnnotationId = null;
          studio.selection = new Set([command.id]);
          resetToolForPage();
          studio.compare = false;
          // Keep magnification while moving through a document.
          studio.publish();
          studio.scheduleRender();
          return;
        case 'select-page-toggle':
          if (!studio.document.pages.some((p) => p.id === command.id)) return;
          invalidate();
          if (command.value) studio.selection.add(command.id);
          else studio.selection.delete(command.id);
          studio.selectionRevision = (studio.selectionRevision || 0) + 1;
          studio.publish();
          return;
        case 'select-all':
          invalidate();
          studio.selection = new Set(studio.document.pages.map((p) => p.id));
          studio.publish();
          return;
        case 'move-page': {
          const ids = selectedIds(),
            direction = command.direction === -1 ? -1 : 1;
          studio.change(
            'Reorder pages',
            (doc) => {
              if (direction < 0) {
                for (let i = 1; i < doc.pages.length; i++)
                  if (ids.has(doc.pages[i].id) && !ids.has(doc.pages[i - 1].id))
                    [doc.pages[i - 1], doc.pages[i]] = [doc.pages[i], doc.pages[i - 1]];
              } else {
                for (let i = doc.pages.length - 2; i >= 0; i--)
                  if (ids.has(doc.pages[i].id) && !ids.has(doc.pages[i + 1].id))
                    [doc.pages[i], doc.pages[i + 1]] = [doc.pages[i + 1], doc.pages[i]];
              }
            },
            { render: false },
          );
          return;
        }
        case 'duplicate': {
          if (studio.document.pages.length + selectedIds().size > MAX_PAGES)
            throw new Error(
              `Duplicating these pages would exceed the ${MAX_PAGES.toLocaleString()}-page limit.`,
            );
          const ids = selectedIds();
          studio.change(
            'Duplicate pages',
            (doc) => {
              doc.pages = doc.pages.flatMap((p) =>
                ids.has(p.id)
                  ? [
                      p,
                      {
                        ...clone(p),
                        id: crypto.randomUUID(),
                        name: `${p.name} copy`,
                        annotations: p.annotations.map((a) => duplicateAnnotation(a)),
                      },
                    ]
                  : [p],
              );
            },
            { render: false },
          );
          void studio.refreshThumbnails();
          return;
        }
        case 'delete': {
          const ids = selectedIds();
          studio.change('Delete pages', (doc) => {
            doc.pages = doc.pages.filter((p) => !ids.has(p.id));
          });
          studio.selection.clear();
          studio.selectionRevision = (studio.selectionRevision || 0) + 1;
          studio.ensureSelection();
          studio.publish();
          return;
        }
        case 'rotate': {
          const degrees = command.degrees === undefined ? 90 : Number(command.degrees);
          if (!Number.isFinite(degrees) || degrees % 90 !== 0)
            throw new Error('Page rotation must be a multiple of 90 degrees.');
          if (degrees % 360 === 0) return;
          edit('Rotate pages', (p) => {
            rotatePage(p, degrees);
            p.ocrText = '';
          });
          void studio.refreshThumbnails();
          return;
        }
        case 'rename-document':
          studio.change(
            'Rename document',
            (doc) => {
              const title = String(value).slice(0, 250);
              if (title === doc.title) return;
              doc.title = title;
              if (doc.pages.some((page) => page.pdfSourceId))
                doc.pdfMetadata = { ...doc.pdfMetadata, title: doc.title };
            },
            { render: false, coalesce: true },
          );
          return;
        case 'rename-page':
          if (studio.page) {
            const id = studio.page.id;
            studio.change(
              'Rename page',
              (doc) => {
                doc.pages.find((p) => p.id === id).name = String(value).slice(0, 250);
              },
              { render: false, coalesce: true },
            );
          }
          return;
        case 'tool': {
          if (
            !studio.page ||
            !['select', 'pan', 'crop', 'pdf-object', ...ANNOTATION_KINDS].includes(command.tool)
          )
            return;
          invalidate();
          annotationTool(studio, command.tool);
          studio.tool = command.tool;
          studio.compare = false;
          if (studio.tool === 'crop')
            studio.draftCrop = clone(
              studio.page.crop || [
                [0, 0],
                [1, 0],
                [1, 1],
                [0, 1],
              ],
            );
          studio.publish();
          studio.scheduleRender();
          return;
        }
        case 'crop-change':
          if (validQuad(command.points)) studio.draftCrop = command.points;
          return;
        case 'crop-reset':
          if (!studio.page) return;
          studio.draftCrop = [
            [0, 0],
            [1, 0],
            [1, 1],
            [0, 1],
          ];
          studio.tool = 'crop';
          studio.compare = false;
          studio.publish();
          studio.scheduleRender();
          return;
        case 'crop-margin':
          if (!studio.page) return;
          studio.draftCrop = cropMargin(
            studio.draftCrop ||
              studio.page?.crop || [
                [0, 0],
                [1, 0],
                [1, 1],
                [0, 1],
              ],
            value,
          );
          studio.publish();
          return;
        case 'crop-aspect':
          if (['auto', 'a4', 'a4-landscape', 'letter', 'letter-landscape'].includes(value))
            edit('Perspective aspect', (p) => {
              if (p.cropAspect === value) return;
              geometryGuard(p, !!p.crop);
              p.cropAspect = value;
              p.ocr = [];
              p.ocrText = '';
            });
          return;
        case 'apply-crop': {
          const points = command.points || studio.draftCrop;
          if (!validQuad(points))
            throw new Error('Crop corners must form a clockwise, convex page boundary.');
          if (!studio.page) return;
          geometryGuard(studio.page, JSON.stringify(studio.page.crop) !== JSON.stringify(points));
          const id = studio.page.id;
          studio.change('Perspective crop', (doc) => {
            const p = doc.pages.find((p) => p.id === id);
            p.crop = clone(points);
            p.ocr = [];
            p.ocrText = '';
          });
          studio.tool = 'select';
          studio.draftCrop = null;
          studio.status = 'Perspective corrected. Original image retained.';
          studio.publish();
          studio.scheduleRender();
          return;
        }
        case 'crop-cancel':
          invalidate();
          studio.tool = 'select';
          studio.draftCrop = null;
          studio.publish();
          studio.scheduleRender();
          return;
        case 'auto-crop':
          return studio.run('Detecting document boundaries…', () => studio.findEdges());
        case 'auto-enhance':
          return studio.run('Measuring scan quality…', () =>
            studio.analyzePages(selectedIds(), { enhance: true }),
          );
        case 'auto-prepare':
          return studio.run('Preparing scans…', () =>
            studio.analyzePages(selectedIds(), { prepare: true }),
          );
        case 'scan-analyze':
          return studio.run('Analyzing scans…', () => studio.analyzePages(selectedIds()));
        case 'auto-deskew':
          return studio.run('Measuring text alignment…', async () => {
            const pages = studio.document.pages.filter((p) => selectedIds().has(p.id));
            for (const p of pages) geometryGuard(p);
            const measured = new Map();
            for (const p of pages) {
              const image = await studio.processed(
                { ...p, adjustments: { ...p.adjustments, deskew: 0 } },
                1400,
              );
              const result = await studio.processor.call('skew', image);
              if (!Number.isFinite(result.degrees))
                throw new Error('Text alignment could not be measured.');
              if (reliableSkew(result)) measured.set(p.id, clamp(result.degrees, -12, 12));
            }
            studio.change('Align text', (doc) => {
              for (const page of doc.pages)
                if (measured.has(page.id)) {
                  page.adjustments.deskew = measured.get(page.id);
                  page.ocr = [];
                  page.ocrText = '';
                }
            });
            studio.status = `Aligned ${measured.size} page${measured.size === 1 ? '' : 's'}${measured.size < pages.length ? ` · ${pages.length - measured.size} uncertain measurements retained their existing alignment` : ''}`;
          });
        case 'preset':
          if (!['original', 'auto', 'color', 'grayscale', 'bw'].includes(value)) return;
          edit('Change scan filter', (p) => {
            if (p.adjustments.preset === value) return;
            p.adjustments.preset = value;
            p.ocr = [];
            p.ocrText = '';
          });
          return;
        case 'adjust': {
          const range = {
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
          }[key];
          if (!range) return;
          const changed = edit(
            `Adjust ${key}`,
            (p) => {
              const next = clamp(value, ...range);
              if (p.adjustments[key] === next) return;
              if (['deskew', 'lens'].includes(key)) geometryGuard(p);
              if (key === 'lens') p.crop = null;
              p.adjustments[key] = next;
              p.ocr = [];
              p.ocrText = '';
            },
            { coalesce: true },
          );
          if (key === 'lens' && changed) {
            studio.draftCrop = null;
            studio.status = 'Lens correction updated. Find edges or review crop corners again.';
            studio.publish();
          }
          return;
        }
        case 'reset': {
          let retained = false;
          edit('Reset image edits', (p) => {
            rotatePage(p, -p.rotation);
            const geometry = p.annotations.length
              ? { deskew: p.adjustments.deskew, lens: p.adjustments.lens }
              : {};
            if (p.annotations.length) {
              retained ||= !!p.crop || !!p.adjustments.deskew || !!p.adjustments.lens;
            } else {
              p.crop = null;
              p.cropAspect = 'auto';
            }
            p.adjustments = { ...DEFAULT_ADJUSTMENTS, ...geometry };
            p.ocr = [];
            p.ocrText = '';
          });
          studio.tool = 'select';
          studio.draftCrop = null;
          studio.status = retained
            ? 'Reset tone and rotation. Crop, deskew and lens settings were retained to keep annotations aligned. Remove annotations to reset geometry.'
            : 'Reset image edits';
          studio.publish();
          void studio.refreshThumbnails();
          return;
        }
        case 'apply-to-all':
          if (studio.page) {
            const adjustments = clone(studio.page.adjustments),
              ids = studio.selection.size > 1 ? studio.selection : null;
            studio.change('Apply scan adjustments', (doc) =>
              doc.pages.forEach((p) => {
                if (!ids || ids.has(p.id)) {
                  geometryGuard(
                    p,
                    p.adjustments.deskew !== adjustments.deskew ||
                      p.adjustments.lens !== adjustments.lens,
                  );
                  if (p.adjustments.lens !== adjustments.lens) p.crop = null;
                  p.adjustments = clone(adjustments);
                  p.ocr = [];
                  p.ocrText = '';
                }
              }),
            );
            void studio.refreshThumbnails();
          }
          return;
        case 'compare':
          invalidate();
          studio.compare = !!value;
          if (studio.compare) {
            studio.tool = 'select';
            studio.draftCrop = null;
          }
          studio.publish();
          studio.scheduleRender();
          return;
        case 'zoom':
          studio.zoom = clamp(value, 0.25, 8);
          studio.publish();
          return;
        case 'export-option': {
          const allowed = [
            'paper',
            'orientation',
            'quality',
            'dpi',
            'margins',
            'pageNumbers',
            'author',
            'subject',
            'watermark',
            'format',
            'flattenAnnotations',
          ];
          if (!allowed.includes(key)) return;
          const choices = {
            paper: ['A3', 'A4', 'A5', 'Letter', 'Legal', 'original'],
            orientation: ['portrait', 'landscape', 'auto'],
            format: ['jpeg', 'png'],
          };
          if (choices[key] && !choices[key].includes(value))
            throw new Error('Unsupported export setting.');
          const ranges = { quality: [25, 100], dpi: [72, 600], margins: [0, 80] };
          const next = ranges[key]
            ? clamp(value, ...ranges[key])
            : ['pageNumbers', 'flattenAnnotations'].includes(key)
              ? !!value
              : String(value).slice(0, 500);
          studio.change(
            'Export settings',
            (doc) => {
              doc.export[key] = next;
            },
            { render: false, coalesce: true },
          );
          return;
        }
        case 'text-option':
          return annotationDefaults(studio, key, value);
        case 'remove-annotations':
          edit('Remove annotations', (p) => {
            if (p.annotations.some((annotation) => annotation.locked))
              throw new Error('Unlock all annotations before clearing this page.');
            p.annotations = [];
          });
          return;
        case 'ocr-language':
        case 'ocr-option':
          if (!validOcrLanguage(value)) throw new Error('Unsupported OCR language.');
          studio.ocrLanguage = value;
          studio.publish();
          return;
        case 'ocr':
          return studio.run('Starting text recognition…', () => studio.recognize());
        case 'copy-text': {
          const guidanceOperation = studio.guidanceOperation ?? null;
          if (studio.page?.ocrText)
            return navigator.clipboard
              .writeText(studio.page.ocrText)
              .then(() => {
                studio.status = 'Recognized text copied';
                studio.publish();
              })
              .catch((error) => studio.fail(error, guidanceOperation));
          return;
        }
        case 'add-text':
          invalidate();
          studio.tool = 'text';
          studio.compare = false;
          studio.publish();
          studio.scheduleRender();
          return;
        default:
          console.warn('Unknown Pdf Studio command', type);
      }
    } catch (error) {
      studio.fail(error);
    }
  };
}
