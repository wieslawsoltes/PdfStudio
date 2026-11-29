import { StudioController } from './lib/controller.js';
import { installCommands } from './lib/commands.js';
import { storageApi } from './lib/storage-actions.js';

export { setupViewport } from './lib/viewport.js';

/** Browser capabilities adapter. Every visible editor control is rendered by FerroUI. */
export async function setupHost(runtime) {
  const studio = new StudioController(runtime);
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
    comments = picker('.xfdf,application/vnd.adobe.xfdf', false);
  const dispatch = installCommands(studio, { files, project, comments });
  comments.addEventListener('change', () => {
    const picked = comments.files[0];
    comments.value = '';
    if (picked) void studio.run('Importing review comments…', () => studio.importComments(picked));
  });
  files.addEventListener('change', () => {
    const picked = [...files.files];
    files.value = '';
    if (picked.length) void studio.run('Importing files…', () => studio.importFiles(picked));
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
        void studio.assets.save(studio.document).catch(() => {});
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
  };
  // Exposed for application integrations and deterministic end-to-end testing.
  globalThis.pdfStudioHost = host;
  return host;
}
