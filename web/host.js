import { StudioController } from './lib/controller.js';
import { installCommands } from './lib/commands.js';
import { createGuidanceBridge } from './lib/guidance.js';
import { storageApi } from './lib/storage-actions.js';
import { PdfSignatureService } from './lib/pdf-signatures.js';
import { projectApi } from './lib/project-library.js';
import { loadStorageConfiguration } from './lib/storage-config.js';
import { pdfRenderStatistics } from './lib/pdf.js';
import { WorkflowWorkspace } from './lib/workflow-workspace.js';
export { setupAppearance } from './lib/appearance.js';

export { setupViewport } from './lib/viewport.js';

/** Browser capabilities adapter. Every visible editor control is rendered by FerroUI. */
export async function setupHost(runtime, { appearance } = {}) {
  const storageConfig = await loadStorageConfiguration();
  const studio = new StudioController(runtime, { storageConfig });
  studio.appearance = appearance;
  function picker(accept, multiple) {
    const input = document.createElement('input');
    input.type = 'file';
    input.accept = accept;
    input.multiple = multiple;
    input.hidden = true;
    document.body.append(input);
    return input;
  }
  const files = picker('image/*,application/pdf,.pdfstudio,.xfdf', true),
    project = picker('.pdfstudio,application/zip', false),
    comments = picker('.xfdf,application/vnd.adobe.xfdf', false),
    pdfImage = picker('image/*', false),
    pdfFont = picker(
      '.ttf,.otf,.ttc,.otc,.woff,.woff2,font/ttf,font/otf,font/woff,font/woff2',
      false,
    ),
    attachment = picker('*/*', false),
    outputProfile = picker('.icc,.icm,application/vnd.iccprofile', false),
    comparePdf = picker('.pdf,application/pdf', false),
    certificate = picker('.p12,.pfx,.pem,application/x-pkcs12', false),
    trustCertificate = picker('.pem,.cer,.crt,.der,application/pkix-cert', true),
    signingEvidence = picker('.der,.ocsp,.crl,.cer,.crt,.pem', true),
    xfaDatasets = picker('.xml,.xdp,application/xml,text/xml', false),
    formData = picker('.fdf,.xfdf,application/vnd.fdf,application/vnd.adobe.xfdf', false),
    workflowRecipe = picker('.pdfworkflow.json,.json,application/json', false);
  const pickers = {
    files,
    project,
    comments,
    pdfImage,
    pdfFont,
    attachment,
    outputProfile,
    comparePdf,
    certificate,
    trustCertificate,
    signingEvidence,
    xfaDatasets,
    formData,
    workflowRecipe,
  };
  studio.workflows = new WorkflowWorkspace(studio, runtime, pickers);
  const guidance = createGuidanceBridge(studio, runtime, pickers, { observer: studio.workflows });
  const dispatch = guidance.wrap(installCommands(studio, pickers));
  studio.workflows.dispatchCommand = dispatch;
  workflowRecipe.addEventListener('change', () => {
    const file = workflowRecipe.files[0];
    workflowRecipe.value = '';
    if (file)
      void studio.workflows.importRecipe(file).catch((error) => studio.workflows.failed(error));
  });
  for (const [pickerControl, requestKey, method, label] of [
    [attachment, 'attachmentRequest', 'attachFile', 'Adding attachment…'],
    [outputProfile, 'outputProfileRequest', 'outputProfile', 'Embedding color profile…'],
    [comparePdf, 'comparePdfRequest', 'compareFile', 'Comparing documents…'],
    [xfaDatasets, 'xfaDatasetsRequest', 'importXfa', 'Importing form data…'],
    [formData, 'formDataRequest', 'importFormData', 'Importing field values…'],
  ])
    guidance.listen(pickerControl, () => {
      const file = pickerControl.files[0],
        request = studio[requestKey];
      pickerControl.value = '';
      studio[requestKey] = null;
      if (file && request)
        return studio.run(label, () => studio.documentTools[method](file, request));
    });
  guidance.listen(certificate, () => {
    const file = certificate.files[0];
    certificate.value = '';
    if (file) {
      if (file.size > 16 * 1024 * 1024) {
        studio.fail(new Error('Signing identity files are limited to 16 MB.'));
        return;
      }
      studio.documentTools.pendingIdentity = file;
      studio.publish();
    }
  });
  for (const [input, method, label] of [
    [trustCertificate, 'importTrust', 'Loading trusted certificates…'],
    [signingEvidence, 'importEvidence', 'Loading validation evidence…'],
  ])
    guidance.listen(input, () => {
      const files = [...input.files];
      input.value = '';
      if (files.length) return studio.run(label, () => studio.documentTools[method](files));
    });
  guidance.listen(pdfImage, () => {
    const file = pdfImage.files[0],
      request = studio.pdfImageRequest;
    pdfImage.value = '';
    studio.pdfImageRequest = null;
    if (file && request)
      return studio.run('Editing PDF image…', async () => {
        if (
          studio.document.id !== request.documentId ||
          studio.page?.id !== request.pageId ||
          studio.page?.pdfSourceId !== request.sourceId
        )
          throw new Error(
            'The selected document changed. Choose the image again for the current PDF page.',
          );
        await studio.pdfEditing.image(file, request.replace, request);
      });
  });
  guidance.listen(pdfFont, () => {
    const file = pdfFont.files[0],
      request = studio.pdfFontRequest;
    pdfFont.value = '';
    studio.pdfFontRequest = null;
    if (file && request)
      return studio.run('Loading PDF font…', () => studio.pdfEditing.setFont(file, request));
  });
  guidance.listen(comments, () => {
    const picked = comments.files[0];
    comments.value = '';
    if (picked)
      return studio.run('Importing review comments…', () => studio.importComments(picked));
  });
  guidance.listen(files, () => {
    const picked = [...files.files];
    const newProject = studio.projectImportRequested;
    studio.projectImportRequested = false;
    files.value = '';
    if (picked.length)
      return studio.run('Importing files…', async () => {
        if (newProject && !picked.some((file) => /\.(pdfstudio|xfdf)$/i.test(file.name))) {
          const title =
            picked.length === 1
              ? picked[0].name.replace(/\.[^.]+$/, '').slice(0, 200)
              : 'Imported documents';
          await studio.projectLibrary.create(title || 'Imported document');
        }
        await studio.importFiles(picked);
        if (newProject) await studio.projectLibrary.flush();
      });
  });
  files.addEventListener('cancel', () => {
    studio.projectImportRequested = false;
  });
  guidance.listen(project, () => {
    const picked = project.files[0];
    project.value = '';
    if (picked) return studio.run('Opening project…', () => studio.openProject(picked));
  });
  window.addEventListener('dragover', (event) => {
    event.preventDefault();
    if (event.dataTransfer) event.dataTransfer.dropEffect = 'copy';
  });
  window.addEventListener('drop', (event) => {
    event.preventDefault();
    if (event.dataTransfer?.files.length && !studio.busy)
      void studio.run('Importing dropped files…', () =>
        studio.importFiles([...event.dataTransfer.files]),
      );
  });
  window.addEventListener('paste', (event) => {
    const images = [...(event.clipboardData?.items || [])]
      .filter((item) => item.type.startsWith('image/'))
      .map((item) => item.getAsFile())
      .filter(Boolean);
    if (images.length && !studio.busy) {
      event.preventDefault();
      if (studio.tool === 'pdf-object' && studio.page?.pdfSourceId) {
        void studio.run('Pasting PDF image…', async () => {
          for (const file of images) await studio.pdfEditing.image(file, false);
        });
        return;
      }
      void studio.run('Importing clipboard image…', () => studio.importFiles(images));
    }
  });
  window.addEventListener('keydown', (event) => {
    // Native controls handle keys synchronously. In particular, NavigationView
    // may already have closed its drawer; do not also dismiss the task pane.
    if (event.defaultPrevented) return;
    if (event.key === 'F1') {
      event.preventDefault();
      runtime.studioGuidanceCommand?.(
        JSON.stringify({ type: event.shiftKey ? 'help-inspect' : 'help-context' }),
      );
      return;
    }
    const modifier = event.ctrlKey || event.metaKey;
    const editing = event.target?.closest?.('input,textarea,[contenteditable="true"]');
    if (!editing && studio.tool === 'pdf-object') {
      const objects = studio.pdfEditing.snapshot(),
        selectedIds = new Set(objects.selectedObjectIds),
        selectedObjects = objects.objects.filter((object) => selectedIds.has(object.id)),
        selected = selectedObjects.length > 0,
        can = (capability) =>
          objects.editable &&
          selected &&
          selectedObjects.every((object) => object.capabilities?.[capability]);
      const nodes =
        selectedObjects.length === 1 &&
        objects.draft.objectPathMode === 'nodes' &&
        can('edit_path');
      let objectCommand = null;
      if (nodes && ['Delete', 'Backspace'].includes(event.key)) {
        event.preventDefault();
        if (objects.draft.objectNodeHandle === 'anchor')
          dispatch({
            type: 'pdf-object-node-delete',
            segment: Number(objects.draft.objectNodeSegment),
          });
        return;
      } else if (can('delete') && ['Delete', 'Backspace'].includes(event.key))
        objectCommand = { type: 'pdf-object-delete' };
      else if (selected && event.key === 'Escape')
        objectCommand = nodes
          ? { type: 'pdf-object-path-mode', value: 'object' }
          : { type: 'pdf-object-clear' };
      else if (
        can('transform') &&
        !modifier &&
        ['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown'].includes(event.key)
      ) {
        const distance = event.shiftKey ? 10 : 1;
        objectCommand = {
          type: nodes ? 'pdf-object-node-nudge' : 'pdf-object-nudge',
          dx: event.key === 'ArrowLeft' ? -distance : event.key === 'ArrowRight' ? distance : 0,
          dy: event.key === 'ArrowUp' ? -distance : event.key === 'ArrowDown' ? distance : 0,
        };
      } else if (modifier) {
        const key = event.key.toLowerCase();
        if (key === 'a') objectCommand = { type: 'pdf-object-select-all' };
        else if (
          (key === 'c' && can('copy')) ||
          (key === 'x' && can('copy') && can('delete')) ||
          (key === 'd' && can('duplicate'))
        )
          objectCommand = {
            type: `pdf-object-${key === 'c' ? 'copy' : key === 'x' ? 'cut' : 'duplicate'}`,
          };
        else if (key === 'v' && objects.canPaste)
          objectCommand = {
            type: event.shiftKey ? 'pdf-object-paste-in-place' : 'pdf-object-paste',
          };
      }
      if (objectCommand) {
        event.preventDefault();
        dispatch(objectCommand);
        return;
      }
    }
    if (!editing && ['Delete', 'Backspace'].includes(event.key) && studio.selectedAnnotationId) {
      event.preventDefault();
      dispatch({ type: 'annotation-delete', id: studio.selectedAnnotationId });
      return;
    }
    if (modifier) {
      const key = event.key.toLowerCase();
      if (!editing && ['c', 'x'].includes(key) && studio.selectedAnnotationId) {
        event.preventDefault();
        dispatch({
          type: key === 'c' ? 'annotation-copy' : 'annotation-cut',
          id: studio.selectedAnnotationId,
        });
        return;
      }
      if (!editing && key === 'v' && studio.annotationClipboard && studio.page) {
        event.preventDefault();
        dispatch({ type: 'annotation-paste' });
        return;
      }
      if (!editing && key === 'd' && studio.selectedAnnotationId) {
        event.preventDefault();
        dispatch({ type: 'annotation-duplicate', id: studio.selectedAnnotationId });
        return;
      }
      if (editing && ['z', 'y'].includes(key)) return;
      const command =
        key === 'o'
          ? 'import'
          : key === 's'
            ? 'save-project'
            : key === 'e'
              ? 'export'
              : key === 'z'
                ? event.shiftKey
                  ? 'redo'
                  : 'undo'
                : key === 'y'
                  ? 'redo'
                  : null;
      if (command) {
        event.preventDefault();
        dispatch({ type: command });
      }
    }
    if (event.key === 'Escape' && !editing) {
      if (runtime.studioDismiss?.()) {
        event.preventDefault();
        return;
      }
      if (studio.cameraOpen || studio.tool === 'crop' || studio.selectedAnnotationId)
        event.preventDefault();
      if (studio.cameraOpen) dispatch({ type: 'camera-close' });
      else if (studio.tool === 'crop') dispatch({ type: 'crop-cancel' });
      else if (studio.selectedAnnotationId) dispatch({ type: 'annotation-select', id: null });
    }
  });
  window.addEventListener('pagehide', () => {
    studio.interactionEpoch++;
    studio.previewEpoch++;
    studio.camera.stop();
    studio.cameraOpen = false;
    studio.storageSaveOperation?.abort();
    studio.storage.cancel();
    void studio.ocrEngine.close();
    void studio.documentTools.dispose();
  });
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) {
      if (!studio.assets.error && studio.assets.db)
        void studio.projectLibrary.flush().catch(() => {});
      if (studio.cameraOpen) {
        studio.camera.stop();
        studio.cameraOpen = false;
        studio.status = 'Camera stopped while the app was in the background';
        studio.publish();
      }
    }
  });
  const host = {
    dispatch,
    ready: () => studio.ready(),
    snapshot: () => studio.snapshot(),
    storage: storageApi(studio.storage),
    projects: projectApi(studio.projectLibrary),
    workflows: {
      snapshot: () => studio.workflows.snapshot(),
      dispatch: (command) => studio.workflows.handle(command),
      history: () => studio.workflows.store.list(),
      recipes: () => studio.workflows.store.recipes(),
      report: () =>
        studio.workflows.active
          ? JSON.parse(
              studio.workflows.active.engine.report(JSON.stringify(studio.workflows.environment())),
            )
          : null,
    },
    pdf: {
      inspect: () =>
        studio.run('Inspecting PDF…', () => studio.pdfEditing.refresh(), { rethrow: true }),
      apply: (commands, { includeBytes = true } = {}) =>
        studio.run(
          'Editing PDF…',
          async () => {
            const result = await studio.pdfEditing.apply(commands);
            // Preserve the existing complete-byte API. Native UI commands use
            // the Blob-backed internal result; integrations can opt into that
            // same allocation-free result with includeBytes:false.
            if (includeBytes && !(result.bytes instanceof Uint8Array))
              result.bytes = new Uint8Array(await result.sourceBlob.arrayBuffer());
            return result;
          },
          { rethrow: true },
        ),
      save: () => studio.run('Saving PDF…', () => studio.createPdf(), { rethrow: true }),
      // Read-only counters for integrations and reproducible performance checks.
      // They contain no PDF text, annotation contents, credentials, or source bytes.
      performance: async () => ({
        uiState: studio.uiStateTransport?.lastDelivery || null,
        render: pdfRenderStatistics(studio.assets),
        editor: await studio.processor.request('pdf-cache-stats'),
        transport: studio.processor.stats?.() || null,
        storage: studio.assets.performance?.() || null,
        ocr: studio.ocrEngine?.snapshot?.() || null,
        lastEdit: studio.pdfEditing.lastEditTimings,
      }),
    },
    signing: studio.signing.client,
    signatures: new PdfSignatureService(studio.processor),
  };
  // Exposed for application integrations and deterministic end-to-end testing.
  globalThis.pdfStudioHost = host;
  return host;
}
