import test from 'node:test';
import assert from 'node:assert/strict';
import { addReply, createAnnotation, updateReply } from '../web/lib/annotations.js';
import { dispatchAnnotation } from '../web/lib/annotation-actions.js';
import { History, newDocument, newPage } from '../web/lib/model.js';
import { StudioController } from '../web/lib/controller.js';
import { installCommands } from '../web/lib/commands.js';

const created = '2026-11-28T09:00:00.000Z';
const edited = '2026-11-29T10:00:00.000Z';
function annotation() {
  let root = createAnnotation('note', { point: [0.3, 0.4] }, { id: 'root', now: created });
  root = addReply(root, 'Original reply', { author: 'Original author', now: created });
  root.replies[0].id = 'reply';
  root.replies[0].sourceAnnotationId = '18 0 R';
  root.replies[0].providerProvenance = { revision: 'r12', tags: ['reviewed', 3] };
  root = addReply(root, 'Nested reply', {
    author: 'Second author',
    inReplyTo: 'reply',
    now: created,
  });
  root.replies[1].id = 'child';
  return root;
}

test('updateReply retains source provenance, identities, creation and nested thread ancestry', () => {
  const root = annotation();
  const original = structuredClone(root);
  const updated = updateReply(
    root,
    'reply',
    { author: 'Wiesław', contents: 'Poprawiona odpowiedź — Ελληνικά' },
    { now: edited },
  );
  assert.deepEqual(root, original);
  assert.deepEqual(updated.replies[0], {
    ...original.replies[0],
    author: 'Wiesław',
    contents: 'Poprawiona odpowiedź — Ελληνικά',
    modifiedAt: edited,
  });
  assert.deepEqual(updated.replies[1], original.replies[1]);
  assert.equal(updated.modifiedAt, edited);
  assert.equal(updated.createdAt, original.createdAt);
  assert.equal(updateReply(root, 'reply', { contents: 'Original reply' }, { now: edited }), root);
});

test('reply updates validate patch text, immutable fields and optimistic revision guards', () => {
  const root = annotation();
  const original = structuredClone(root);
  for (const patch of [
    null,
    [],
    { id: 'other' },
    { inReplyTo: 'child' },
    { sourceAnnotationId: '99 0 R' },
    { createdAt: edited },
    { contents: null },
    { author: false },
    { contents: ' \n' },
    { contents: 'bad\0text' },
    { contents: 'x'.repeat(100001) },
    { author: 'x'.repeat(1001) },
  ]) {
    assert.throws(() => updateReply(root, 'reply', patch));
  }
  assert.throws(() => updateReply(root, 'missing', { contents: 'Changed' }), /no longer exists/);
  assert.throws(
    () => updateReply(root, 'reply', { contents: 'Changed' }, { expected: { contents: 'stale' } }),
    /changed while/,
  );
  assert.throws(
    () => updateReply(root, 'reply', { contents: 'Changed' }, { expected: { id: 'reply' } }),
    /revision guard/,
  );
  assert.throws(
    () => updateReply(root, 'reply', { contents: 'Changed' }, { now: 'not-a-date' }),
    /timestamp/,
  );
  assert.deepEqual(root, original);
  const updated = updateReply(
    root,
    'reply',
    { contents: 'Changed' },
    {
      now: edited,
      expected: { contents: 'Original reply', author: 'Original author', modifiedAt: created },
    },
  );
  assert.equal(updated.replies[0].contents, 'Changed');
  root.locked = true;
  assert.equal(
    updateReply(root, 'reply', { contents: 'Locked discussion remains editable' }).replies[0]
      .contents,
    'Locked discussion remains editable',
  );
});

function editor() {
  const document = newDocument();
  document.pages = [newPage('source', 'Page 1', 600, 800, { annotations: [annotation()] })];
  const studio = Object.create(StudioController.prototype);
  const events = { render: 0, publish: 0, save: 0, errors: [] };
  Object.assign(studio, {
    history: new History(document),
    selectedId: document.pages[0].id,
    selection: new Set([document.pages[0].id]),
    selectedAnnotationId: 'root',
    lastEdit: null,
    busy: false,
    compare: false,
    tool: 'select',
    scheduleSave() {
      events.save++;
    },
    publish() {
      events.publish++;
    },
    scheduleRender() {
      events.render++;
    },
    fail(error) {
      events.errors.push(error);
    },
  });
  return {
    studio,
    events,
    dispatch: installCommands(studio, { files: { click() {} }, project: { click() {} } }),
  };
}

test('native Save routes one atomic reply patch into undo history without rendering the page', () => {
  const { studio, events, dispatch } = editor();
  const before = structuredClone(studio.document);
  dispatch({
    type: 'annotation-reply-update',
    id: 'root',
    replyId: 'reply',
    patch: { author: 'Changed author', contents: 'Changed body' },
    expected: { contents: 'Original reply', author: 'Original author', modifiedAt: created },
    coalesce: false,
  });
  assert.deepEqual(events.errors, []);
  assert.equal(studio.page.annotations[0].replies[0].contents, 'Changed body');
  assert.equal(studio.history.undoStack.length, 1);
  assert.equal(events.render, 0);
  assert.equal(events.save, 1);
  assert.equal(studio.history.undo(), true);
  assert.deepEqual(studio.document, before);
  assert.equal(studio.history.redo(), true);
  assert.equal(studio.page.annotations[0].replies[0].author, 'Changed author');
});

test('continuous reply edits coalesce only within the same reply and separate explicit saves', () => {
  const { studio } = editor();
  const command = (replyId, contents, coalesce) =>
    dispatchAnnotation(studio, {
      type: 'annotation-reply-update',
      id: 'root',
      replyId,
      patch: { contents },
      coalesce,
    });
  command('reply', 'A', true);
  command('reply', 'AB', true);
  assert.equal(studio.history.undoStack.length, 1);
  command('child', 'C', true);
  assert.equal(studio.history.undoStack.length, 2);
  command('reply', 'ABC', true);
  assert.equal(studio.history.undoStack.length, 3);
  command('reply', 'ABCD', false);
  command('reply', 'ABCDE', false);
  assert.equal(studio.history.undoStack.length, 5);
  command('reply', 'ABCDE', false);
  assert.equal(studio.history.undoStack.length, 5);
});

test('rejected reply actions do not alter history and posting/deletion still work', () => {
  const { studio, events, dispatch } = editor();
  const before = structuredClone(studio.document);
  dispatch({
    type: 'annotation-reply-update',
    id: 'root',
    replyId: 'reply',
    patch: { contents: 'Changed' },
    expected: { contents: 'outdated' },
  });
  assert.equal(events.errors.length, 1);
  assert.deepEqual(studio.document, before);
  assert.equal(studio.history.undoStack.length, 0);
  dispatch({
    type: 'annotation-reply',
    id: 'root',
    contents: 'Another response',
    author: 'Reviewer',
  });
  assert.equal(studio.page.annotations[0].replies.length, 3);
  dispatch({ type: 'annotation-reply-delete', id: 'root', replyId: 'reply' });
  assert.equal(studio.page.annotations[0].replies.length, 1);
  assert.equal(studio.page.annotations[0].replies[0].contents, 'Another response');
});
