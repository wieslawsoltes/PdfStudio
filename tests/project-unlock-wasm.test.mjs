import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { resolve, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { PDFDocument } from 'pdf-lib';
import { IDBFactory } from 'fake-indexeddb';
import { DOMMatrix, Path2D, ImageData } from '@napi-rs/canvas';
import { StudioController } from '../web/lib/controller.js';
import { DocumentToolsWorkspace } from '../web/lib/document-tools.js';
import { AssetStore } from '../web/lib/storage.js';
import { ProjectLibrary } from '../web/lib/project-library.js';
import { History, newDocument } from '../web/lib/model.js';

const root = fileURLToPath(new URL('..', import.meta.url));
const engineDirectory = resolve(root, process.env.PDF_STUDIO_ENGINE_DIR || 'dist/engine');
let binary;
try {
  binary = await readFile(join(engineDirectory, 'pdf_studio_wasm_bg.wasm'));
} catch (error) {
  if (process.env.PDF_STUDIO_REQUIRE_WASM === '1') throw error;
  test(
    'compiled protected-project opening integration',
    { skip: 'Build the actual Wasm engine first.' },
    () => {},
  );
}

if (binary) {
  Object.assign(globalThis, {
    DOMMatrix,
    Path2D,
    ImageData,
    document: { baseURI: pathToFileURL(join(root, 'dist') + '/').href },
  });
  // Match the existing PDF integration harness: the legacy entry point installs
  // the typed-array compatibility methods needed by PDF.js under Node.
  await import('pdfjs-dist/legacy/build/pdf.mjs');
  const engine = await import(pathToFileURL(join(engineDirectory, 'pdf_studio_wasm.js')));
  engine.initSync({ module: binary });
  const pdf = await PDFDocument.create();
  pdf.addPage([180, 240]).drawText('Protected project import', { x: 10, y: 180, size: 10 });
  const original = new Uint8Array(await pdf.save());
  const editor = new engine.PdfEditorSession(original, '{}');
  let protectedBytes;
  try {
    protectedBytes = editor.saveProtected('{}', 'reader-password', 'owner-password');
  } finally {
    editor.free();
  }
  const plain = (name = 'Previous.pdf') => new File([original], name, { type: 'application/pdf' });
  const locked = (name = 'Locked.pdf') =>
    new File([protectedBytes], name, { type: 'application/pdf' });

  async function fixture(t, { persistent = true } = {}) {
    const assets = await new AssetStore({
      indexedDBImpl: persistent ? new IDBFactory() : null,
    }).open();
    const studio = Object.assign(Object.create(StudioController.prototype), {
      assets,
      history: new History(newDocument()),
      selection: new Set(),
      selectedId: null,
      selectedAnnotationId: null,
      selectionRevision: 0,
      previewEpoch: 0,
      interactionEpoch: 0,
      saveTimer: 0,
      renderTimer: 0,
      camera: { stop() {} },
      processor: {
        async request(operation, data) {
          if (operation !== 'pdf-unlock') return;
          const session = new engine.PdfEditorSession(data.bytes, JSON.stringify(data.options));
          try {
            return { bytes: session.saveDecrypted() };
          } finally {
            session.free();
          }
        },
      },
      publish() {},
      scheduleSave() {},
      scheduleRender() {},
      progressUpdate() {},
      async renderPreview() {},
      async refreshThumbnails() {},
    });
    studio.documentTools = new DocumentToolsWorkspace(studio);
    studio.projectLibrary = new ProjectLibrary(studio);
    await studio.projectLibrary.initialize();
    await studio.importFiles([plain()]);
    if (persistent) await studio.projectLibrary.flush();
    t.after(() => {
      studio.documentTools.dispose();
      assets.db?.close();
    });
    return { studio, assets };
  }

  const unlock = (studio, password = 'reader-password') => {
    studio.documentTools.secret('unlock', password);
    return studio.documentTools.unlock();
  };

  test('actual protected New/Open retains its source, retries, and groups multiple locked PDFs in one new project', async (t) => {
    const { studio, assets } = await fixture(t);
    const previous = studio.document;
    const receipt = await studio.importFiles([locked('One.pdf'), locked('Two.pdf')], {
      newProject: true,
      title: 'Protected batch',
    });
    assert.equal(receipt.kind, 'deferred-document-import');
    assert.equal(studio.document, previous);
    assert.equal(studio.documentTools.pendingUnlock.length, 2);
    await assert.rejects(unlock(studio, 'incorrect-password'), /password/i);
    assert.equal(studio.document, previous);
    assert.equal(studio.documentTools.pendingUnlock.length, 2);
    let completed = false;
    void receipt.completion.then(() => {
      completed = true;
    });
    await unlock(studio);
    const openedId = studio.document.id;
    assert.notEqual(openedId, previous.id);
    assert.equal(studio.document.title, 'Protected batch');
    assert.equal(studio.document.pages.length, 1);
    assert.equal(completed, false);
    await unlock(studio);
    assert.equal(studio.document.id, openedId);
    assert.equal(studio.document.pages.length, 2);
    assert.deepEqual(await receipt.completion, { documentId: openedId, importedFiles: 2 });
    assert.deepEqual(await assets.readProject(previous.id), previous);
  });

  test('actual mixed New/Open queues protected pages against its newly activated project', async (t) => {
    const { studio, assets } = await fixture(t);
    const previous = studio.document;
    const receipt = await studio.importFiles([locked(), plain('Readable.pdf')], {
      newProject: true,
      title: 'Mixed batch',
    });
    const openedId = studio.document.id;
    assert.notEqual(openedId, previous.id);
    assert.equal(studio.document.pages.length, 1);
    assert.equal(studio.documentTools.pendingUnlock[0].documentId, openedId);
    await unlock(studio);
    assert.equal(studio.document.id, openedId);
    assert.equal(studio.document.pages.length, 2);
    await receipt.completion;
    assert.deepEqual(await assets.readProject(previous.id), previous);
  });

  test('ordinary import failures retain the protected-batch receipt until its real import finishes', async (t) => {
    const { studio } = await fixture(t);
    const previous = studio.document;
    const receipt = await studio.importFiles(
      [locked(), new File(['invalid PDF'], 'Broken.pdf', { type: 'application/pdf' })],
      { newProject: true, title: 'Partially readable batch' },
    );
    assert.equal(receipt.kind, 'deferred-document-import');
    assert.equal(studio.document, previous);
    assert.match(studio.error, /Broken.pdf/);
    let settled = false;
    void receipt.completion.then(
      () => {
        settled = true;
      },
      () => {
        settled = true;
      },
    );
    await Promise.resolve();
    assert.equal(settled, false);
    await unlock(studio);
    await assert.rejects(receipt.completion, /Broken.pdf/);
    assert.notEqual(studio.document.id, previous.id);
    assert.equal(studio.document.pages.length, 1);
    assert.equal(studio.documentTools.pendingUnlock.length, 0);
  });

  test('late cancellation cannot settle before an actual protected-project commit completes', async (t) => {
    const { studio, assets } = await fixture(t);
    const previous = studio.document;
    const receipt = await studio.importFiles([locked()], { newProject: true });
    const replace = studio.replaceProject.bind(studio);
    let enter, release;
    const entered = new Promise((resolve) => (enter = resolve));
    const gate = new Promise((resolve) => (release = resolve));
    studio.replaceProject = async (...args) => {
      enter();
      await gate;
      return replace(...args);
    };
    const opening = unlock(studio);
    await entered;
    let settled = false;
    void receipt.completion.then(
      () => {
        settled = true;
      },
      () => {
        settled = true;
      },
    );
    receipt.cancel();
    await Promise.resolve();
    const settledBeforeCommit = settled;
    release();
    await opening;
    const result = await receipt.completion;
    assert.equal(settledBeforeCommit, false);
    assert.equal(result.documentId, studio.document.id);
    assert.equal(result.importedFiles, 1);
    assert.notEqual(studio.document.id, previous.id);
    assert.equal(studio.document.pages.length, 1);
    assert.deepEqual(await assets.readProject(previous.id), previous);
  });

  test('actual protected Add commits once even if preview rendering fails after import', async (t) => {
    const { studio } = await fixture(t);
    const previousId = studio.document.id;
    const receipt = await studio.importFiles([locked()]);
    studio.renderPreview = async () => {
      throw new Error('Preview unavailable');
    };
    await unlock(studio);
    await receipt.completion;
    assert.equal(studio.document.id, previousId);
    assert.equal(studio.document.pages.length, 2);
    assert.equal(studio.documentTools.pendingUnlock.length, 0);
    assert.match(studio.error, /pages were imported.*Preview unavailable/);
    await assert.rejects(unlock(studio), /Choose a password-protected PDF/);
    assert.equal(studio.document.pages.length, 2);
  });

  test('actual protected New/Open retains its pending file across a persistence failure', async (t) => {
    const { studio, assets } = await fixture(t);
    const previous = studio.document;
    const receipt = await studio.importFiles([locked()], { newProject: true });
    const save = assets.save.bind(assets);
    assets.save = async () => {
      throw new Error('Quota exhausted');
    };
    await assert.rejects(unlock(studio), /Quota exhausted/);
    assert.equal(studio.document, previous);
    assert.equal(studio.documentTools.pendingUnlock.length, 1);
    assets.save = save;
    await unlock(studio);
    await receipt.completion;
    assert.notEqual(studio.document.id, previous.id);
    assert.equal(studio.document.pages.length, 1);
    assert.deepEqual(await assets.readProject(previous.id), previous);
  });

  test('cancelling an actual deferred protected import retains the original project', async (t) => {
    const { studio } = await fixture(t);
    const previous = studio.document;
    const receipt = await studio.importFiles([locked()], { newProject: true });
    receipt.cancel();
    await assert.rejects(receipt.completion, { name: 'AbortError' });
    assert.equal(studio.document, previous);
    assert.equal(studio.documentTools.pendingUnlock.length, 0);
  });

  test('actual protected New/Open without IndexedDB preserves the previous document in Undo', async (t) => {
    const { studio } = await fixture(t, { persistent: false });
    const previous = studio.document;
    const receipt = await studio.importFiles([locked()], { newProject: true });
    await unlock(studio);
    await receipt.completion;
    assert.notEqual(studio.document.id, previous.id);
    assert.equal(studio.document.pages.length, 1);
    studio.history.undo();
    assert.equal(studio.document, previous);
  });
}
