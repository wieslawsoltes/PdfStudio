import test from 'node:test';
import assert from 'node:assert/strict';
import { StudioController } from '../web/lib/controller.js';
import { installCommands } from '../web/lib/commands.js';
import { History, newDocument, newPage } from '../web/lib/model.js';

function editor() {
  const document = newDocument();
  document.pages = [0, 1].map((pageIndex) => ({
    ...newPage(`preview-${pageIndex}`, `Page ${pageIndex + 1}`, 600, 800),
    pdfSourceId: 'original-pdf',
    pdfPage: pageIndex,
  }));
  const studio = Object.assign(Object.create(StudioController.prototype), {
    history: new History(document),
    selectedId: document.pages[0].id,
    selection: new Set([document.pages[0].id]),
    tool: 'pdf-object',
    draftCrop: null,
    interactionEpoch: 0,
    scheduleSave() {},
    publish() {},
    scheduleRender() {},
    async refreshThumbnails() {},
    fail(error) {
      throw error;
    },
  });
  return { studio, dispatch: installCommands(studio, {}) };
}

test('undo and redo preserve PDF object mode across immutable source revisions', () => {
  const { studio, dispatch } = editor();
  studio.history.change('Move PDF object', (document) => {
    for (const page of document.pages) page.pdfSourceId = 'edited-pdf';
  });
  dispatch({ type: 'undo' });
  assert.equal(studio.page.pdfSourceId, 'original-pdf');
  assert.equal(studio.tool, 'pdf-object');
  dispatch({ type: 'redo' });
  assert.equal(studio.page.pdfSourceId, 'edited-pdf');
  assert.equal(studio.tool, 'pdf-object');
  assert.equal(studio.interactionEpoch, 2);
});

test('page navigation retains PDF object mode only for original eligible PDF pages', () => {
  for (const destination of ['pdf', 'scan', 'effects', 'crop']) {
    const { studio, dispatch } = editor();
    const next = studio.document.pages[1];
    if (destination === 'scan') delete next.pdfSourceId;
    if (destination === 'effects') next.adjustments.brightness = 20;
    if (destination === 'crop')
      next.crop = [
        [0, 0],
        [1, 0],
        [1, 1],
        [0, 1],
      ];
    dispatch({ type: 'select-page', id: next.id });
    assert.equal(studio.selectedId, next.id);
    assert.equal(studio.tool, destination === 'pdf' ? 'pdf-object' : 'select');
  }
});

test('history restoration exits object mode when restored page is not eligible', () => {
  for (const prior of ['scan', 'effects', 'empty']) {
    const { studio, dispatch } = editor();
    if (prior === 'scan') delete studio.page.pdfSourceId;
    if (prior === 'effects') studio.page.adjustments.brightness = 20;
    if (prior === 'empty') studio.document.pages = [];
    studio.history.change('Create editable PDF page', (document) => {
      if (!document.pages.length) document.pages.push(newPage('preview-new', 'New', 600, 800));
      document.pages[0].pdfSourceId = 'edited-pdf';
      document.pages[0].pdfPage = 0;
      document.pages[0].adjustments.brightness = 0;
    });
    studio.ensureSelection();
    dispatch({ type: 'undo' });
    assert.equal(studio.tool, 'select');
  }
});

test('history and page navigation preserve the existing reset behavior for annotation and crop tools', () => {
  for (const tool of ['select', 'text', 'highlight', 'ink', 'crop']) {
    for (const action of ['undo', 'select-page']) {
      const { studio, dispatch } = editor();
      studio.tool = tool;
      studio.draftCrop = [
        [0, 0],
        [1, 0],
        [1, 1],
        [0, 1],
      ];
      studio.history.change('Rename project', (document) => {
        document.title = 'Changed';
      });
      dispatch({ type: action, id: studio.document.pages[1].id });
      assert.equal(studio.tool, 'select');
      if (action === 'undo') assert.equal(studio.draftCrop, null);
    }
  }
});
