import { StudioController } from './lib/controller.js';
import { installCommands } from './lib/commands.js';
import { storageApi } from './lib/storage-actions.js';
import { PdfSignatureService } from './lib/pdf-signatures.js';
import { projectApi } from './lib/project-library.js';
import { loadStorageConfiguration } from './lib/storage-config.js';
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
    pdfImage = picker('image/*', false);
  const dispatch = installCommands(studio, { files, project, comments, pdfImage });
  pdfImage.addEventListener('change', () => {
    const file = pdfImage.files[0],
      request = studio.pdfImageRequest;
    pdfImage.value = '';
    studio.pdfImageRequest = null;
    if (file && request)
      void studio.run('Editing PDF image…', async () => {
        if (
          studio.document.id !== request.documentId ||
          studio.page?.id !== request.pageId ||
          studio.page?.pdfSourceId !== request.sourceId
        )
          throw new Error(
            'The selected document changed. Choose the image again for the current PDF page.',
          );
        await studio.pdfEditing.image(file, request.replace);
      });
  });
  comments.addEventListener('change', () => {
    const picked = comments.files[0];
    comments.value = '';
    if (picked) void studio.run('Importing review comments…', () => studio.importComments(picked));
  });
  files.addEventListener('change', () => {
    const picked = [...files.files];
    const newProject = studio.projectImportRequested;
    studio.projectImportRequested = false;
    files.value = '';
    if (picked.length)
      void studio.run('Importing files…', async () => {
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
  project.addEventListener('change', () => {
    const picked = project.files[0];
    project.value = '';
    if (picked) void studio.run('Opening project…', () => studio.openProject(picked));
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
      void studio.run('Importing clipboard image…', () => studio.importFiles(images));
    }
  });
  window.addEventListener('keydown', (event) => {
    // Native controls handle keys synchronously. In particular, NavigationView
    // may already have closed its drawer; do not also dismiss the task pane.
    if (event.defaultPrevented) return;
    const modifier = event.ctrlKey || event.metaKey;
    const editing = event.target?.closest?.('input,textarea,[contenteditable="true"]');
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
    pdf: {
      inspect: () =>
        studio.run('Inspecting PDF…', () => studio.pdfEditing.refresh(), { rethrow: true }),
      apply: (commands) =>
        studio.run('Editing PDF…', () => studio.pdfEditing.apply(commands), { rethrow: true }),
      save: () => studio.run('Saving PDF…', () => studio.createPdf(), { rethrow: true }),
    },
    signing: studio.signing.client,
    signatures: new PdfSignatureService(studio.processor),
  };
  // Exposed for application integrations and deterministic end-to-end testing.
  globalThis.pdfStudioHost = host;
  return host;
}
