import test from 'node:test';
import assert from 'node:assert/strict';
import { DocumentToolsWorkspace } from '../web/lib/document-tools.js';
import { newDocument, newPage } from '../web/lib/model.js';

const tick = () => new Promise((resolve) => setImmediate(resolve));
const locked = (name = 'Locked.pdf') =>
  new File(['encrypted original'], name, { type: 'application/pdf' });
function deferred() {
  let resolve;
  const promise = new Promise((done) => (resolve = done));
  return { promise, resolve };
}
function fixture() {
  const studio = {
    document: {
      ...newDocument(),
      title: 'Previous project',
      pages: [newPage('original', 'Previous page', 100, 120)],
    },
    processor: {
      async request() {
        return { bytes: new Uint8Array([37, 80, 68, 70]) };
      },
    },
    publish() {},
  };
  const imports = [];
  studio.importFiles = async (files, options = {}) => {
    imports.push({ names: files.map((file) => file.name), options });
    const target = options.newProject
      ? { ...newDocument(), title: options.title || 'Imported PDF' }
      : studio.document;
    studio.document = {
      ...target,
      pages: [...target.pages, ...files.map((file) => newPage('decrypted', file.name, 100, 120))],
    };
  };
  return { studio, imports, tools: new DocumentToolsWorkspace(studio) };
}

test('a protected New/Open batch creates one project and appends later unlocked files to that project', async () => {
  const { studio, tools, imports } = fixture();
  const previous = studio.document;
  const handle = tools.queueLockedBatch([locked('One.pdf'), locked('Two.pdf')], {
    batchId: 'new-open-batch',
    newProject: true,
    title: 'Separate document',
  });
  assert.equal(handle.kind, 'deferred-document-import');
  assert.equal(studio.document, previous);
  let completed = false;
  handle.completion.then(
    () => (completed = true),
    () => (completed = true),
  );
  await tools.unlock();
  const openedId = studio.document.id;
  assert.notEqual(openedId, previous.id);
  assert.equal(studio.document.title, 'Separate document');
  assert.deepEqual(
    studio.document.pages.map((page) => page.name),
    ['One.pdf'],
  );
  assert.equal(tools.pendingUnlock[0].documentId, openedId);
  assert.equal(tools.pendingUnlock[0].newProject, false);
  await tick();
  assert.equal(completed, false);
  await tools.unlock();
  assert.equal(studio.document.id, openedId);
  assert.deepEqual(
    studio.document.pages.map((page) => page.name),
    ['One.pdf', 'Two.pdf'],
  );
  assert.deepEqual(
    previous.pages.map((page) => page.name),
    ['Previous page'],
  );
  assert.deepEqual(
    imports.map((call) => call.options),
    [
      { newProject: true, title: 'Separate document' },
      { newProject: false, title: 'Separate document' },
    ],
  );
  assert.deepEqual(await handle.completion, { documentId: openedId, importedFiles: 2 });
  assert.equal(tools.pendingUnlock.length, 0);
});

test('ordinary Add and a mixed batch already activated by its usable pages retain append intent', async () => {
  for (const context of [
    {},
    { batchId: 'mixed-batch', newProject: false, title: 'Mixed import' },
    { batchId: 'existing-long-title', newProject: false, title: 'A'.repeat(250) },
  ]) {
    const { studio, tools, imports } = fixture();
    const targetId = studio.document.id;
    const handle = tools.queueLockedBatch([locked('Remaining.pdf')], context);
    await tools.unlock();
    assert.equal(studio.document.id, targetId);
    assert.deepEqual(
      studio.document.pages.map((page) => page.name),
      ['Previous page', 'Remaining.pdf'],
    );
    assert.equal(imports[0].options.newProject, false);
    assert.deepEqual(await handle.completion, { documentId: targetId, importedFiles: 1 });
  }
});

test('a successful new-project unlock does not rebind a separately queued import', async () => {
  const { studio, tools } = fixture();
  const originalId = studio.document.id;
  const first = tools.queueLocked(locked('First.pdf'), { newProject: true });
  const other = tools.queueLocked(locked('Unrelated.pdf'));
  await tools.unlock();
  await first.completion;
  assert.equal(tools.pendingUnlock[0].documentId, originalId);
  await assert.rejects(tools.unlock(), /target project changed/);
  assert.equal(tools.pendingUnlock.length, 1);
  other.cancel();
  await assert.rejects(other.completion, { name: 'AbortError' });
});

test('failed downstream import retains its file, New/Open intent and completion for a successful retry', async () => {
  const { studio, tools, imports } = fixture();
  const original = studio.document;
  const handle = tools.queueLocked(locked(), { newProject: true, title: 'Retry target' });
  const importFiles = studio.importFiles;
  studio.importFiles = async () => {
    throw new Error('Project save quota exceeded');
  };
  let completed = false;
  handle.completion.then(
    () => (completed = true),
    () => (completed = true),
  );
  tools.secret('unlock', 'attempt password');
  await assert.rejects(tools.unlock(), /quota exceeded/);
  await tick();
  assert.equal(completed, false);
  assert.equal(studio.document, original);
  assert.equal(tools.pendingUnlock.length, 1);
  assert.equal(tools.pendingUnlock[0].newProject, true);
  assert.equal(tools.secretEpoch, 1);
  studio.importFiles = importFiles;
  await tools.unlock();
  assert.equal(imports.length, 1);
  assert.deepEqual(imports[0].options, { newProject: true, title: 'Retry target' });
  assert.equal(tools.pendingUnlock.length, 0);
  assert.deepEqual(await handle.completion, { documentId: studio.document.id, importedFiles: 1 });
});

test('protected import rejects same-project edits during either source reading or decryption', async () => {
  for (const stage of ['read', 'decrypt']) {
    const { studio, tools } = fixture();
    const file = locked();
    const gate = deferred();
    if (stage === 'read') file.arrayBuffer = () => gate.promise;
    else studio.processor.request = () => gate.promise;
    const handle = tools.queueLocked(file);
    studio.importFiles = () => assert.fail('Changed revisions must not receive decrypted pages');
    const unlocking = tools.unlock();
    await tick();
    studio.document = { ...studio.document, title: 'Edited while waiting' };
    gate.resolve(stage === 'read' ? new ArrayBuffer(4) : { bytes: new Uint8Array([1]) });
    await assert.rejects(unlocking, /target project changed/);
    assert.equal(tools.pendingUnlock.length, 1);
    handle.cancel();
    await assert.rejects(handle.completion, { name: 'AbortError' });
  }
});

test('a PDF that queues another password request is not counted as a completed import', async () => {
  const { studio, tools } = fixture();
  const handle = tools.queueLocked(locked('Original.pdf'), { newProject: true });
  studio.importFiles = async () => tools.queueLocked(locked('Still protected.pdf'));
  await assert.rejects(tools.unlock(), /still requires a password/);
  assert.deepEqual(
    tools.snapshot().pendingUnlock.map((item) => item.name),
    ['Original.pdf'],
  );
  assert.equal(tools.pendingUnlock[0].newProject, true);
  handle.cancel();
  await assert.rejects(handle.completion, { name: 'AbortError' });
});

test('cancelling one deferred batch keeps unrelated imports and prevents late decrypted input from importing', async () => {
  const { studio, tools } = fixture();
  const gate = deferred();
  studio.processor.request = () => gate.promise;
  const first = tools.queueLockedBatch([locked('One.pdf'), locked('Two.pdf')]);
  const other = tools.queueLocked(locked('Other.pdf'));
  studio.importFiles = () => assert.fail('A cancelled batch must not import its decrypted result');
  const unlocking = tools.unlock();
  await tick();
  first.cancel();
  gate.resolve({ bytes: new Uint8Array([1]) });
  await assert.rejects(unlocking, { name: 'AbortError' });
  await assert.rejects(first.completion, { name: 'AbortError' });
  assert.deepEqual(
    tools.snapshot().pendingUnlock.map((item) => item.name),
    ['Other.pdf'],
  );
  await tools.dispose();
  await assert.rejects(other.completion, { name: 'AbortError' });
  assert.equal(tools.pendingUnlock.length, 0);
});

test('Cancel import rejects the entire current batch and a cleared queue settles every remaining observer', async () => {
  const { tools } = fixture();
  const first = tools.queueLockedBatch([locked('One.pdf'), locked('Two.pdf')]);
  const second = tools.queueLocked(locked('Three.pdf'));
  tools.cancelUnlock();
  await assert.rejects(first.completion, { name: 'AbortError' });
  assert.equal(tools.pendingUnlock.length, 1);
  tools.clearPendingUnlocks();
  await assert.rejects(second.completion, { name: 'AbortError' });
  assert.equal(tools.pendingUnlock.length, 0);
});

test('protected batch capacity is checked atomically before committing an incoming batch', async () => {
  const { tools } = fixture();
  const existing = tools.queueLockedBatch(
    Array.from({ length: 7 }, (_, index) => locked(`${index}.pdf`)),
  );
  assert.doesNotThrow(() => tools.ensureUnlockCapacity(1));
  assert.throws(() => tools.ensureUnlockCapacity(2), /pending PDFs/);
  assert.throws(
    () => tools.queueLockedBatch([locked('Eight.pdf'), locked('Nine.pdf')]),
    /pending PDFs/,
  );
  assert.equal(tools.pendingUnlock.length, 7);
  assert.throws(() => tools.queueLocked(locked(), { newProject: 'true' }), /import context/);
  assert.equal(tools.pendingUnlock.length, 7);
  existing.cancel();
  await assert.rejects(existing.completion, { name: 'AbortError' });
});

test('cancellation during import waits for the real successful or partial document commit', async () => {
  for (const count of [1, 2]) {
    const { studio, tools } = fixture();
    const previous = studio.document;
    const importFiles = studio.importFiles;
    const entered = deferred(),
      release = deferred();
    studio.importFiles = async (...args) => {
      entered.resolve();
      await release.promise;
      return importFiles(...args);
    };
    const handle = tools.queueLockedBatch(
      Array.from({ length: count }, (_, index) => locked(`Part-${index}.pdf`)),
      { newProject: true, title: 'Committed import' },
    );
    let receipt;
    handle.completion.then(
      (value) => {
        receipt = { success: true, documentId: studio.document.id, value };
      },
      (error) => {
        receipt = { success: false, documentId: studio.document.id, error };
      },
    );
    const unlocking = tools.unlock();
    let earlyReceipt;
    try {
      await entered.promise;
      handle.cancel();
      await tick();
      earlyReceipt = receipt;
      assert.equal(tools.pendingUnlock.length, 0);
      assert.equal(studio.document, previous);
    } finally {
      release.resolve();
      await unlocking;
    }
    assert.equal(
      earlyReceipt,
      undefined,
      'Cancellation cannot settle while import can still commit',
    );
    if (count === 1) {
      assert.deepEqual(await handle.completion, {
        documentId: studio.document.id,
        importedFiles: 1,
      });
      assert.equal(receipt.success, true);
    } else {
      await assert.rejects(handle.completion, { name: 'AbortError' });
      assert.equal(receipt.success, false);
    }
    assert.notEqual(studio.document.id, previous.id);
    assert.equal(receipt.documentId, studio.document.id);
    assert.deepEqual(
      studio.document.pages.map((page) => page.name),
      ['Part-0.pdf'],
    );
  }
});

test('disposal during a failed downstream import waits until that failure can no longer mutate the document', async () => {
  const { studio, tools } = fixture();
  const previous = studio.document;
  const entered = deferred(),
    release = deferred();
  studio.importFiles = async () => {
    entered.resolve();
    await release.promise;
    throw new Error('Project save failed');
  };
  const handle = tools.queueLocked(locked(), { newProject: true });
  let settled = false;
  handle.completion.then(
    () => (settled = true),
    () => (settled = true),
  );
  const unlocking = tools.unlock();
  let earlySettlement;
  try {
    await entered.promise;
    await tools.dispose();
    await tick();
    earlySettlement = settled;
  } finally {
    release.resolve();
    await assert.rejects(unlocking, /Project save failed/);
  }
  assert.equal(earlySettlement, false);
  await assert.rejects(handle.completion, { name: 'AbortError' });
  assert.equal(studio.document, previous);
  assert.equal(tools.pendingUnlock.length, 0);
});
