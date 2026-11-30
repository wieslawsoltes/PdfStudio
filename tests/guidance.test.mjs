import test from 'node:test';
import assert from 'node:assert/strict';
import { createGuidanceBridge } from '../web/lib/guidance.js';
import { StudioController } from '../web/lib/controller.js';
import { installCommands } from '../web/lib/commands.js';
import { SigningWorkspace } from '../web/lib/signing-workspace.js';
import { SigningOperations, SIGNING_OPERATION_LIMITS } from '../web/lib/signing-operations.js';

const deferred = () => {
  let resolve, reject;
  const promise = new Promise((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
};
const settle = () => new Promise((resolve) => setImmediate(resolve));

class Picker extends EventTarget {
  files = [];
  value = '';
  clicks = 0;
  removed = false;
  click() {
    this.clicks++;
  }
  select(files = [{ name: 'document.pdf' }]) {
    this.files = files;
    this.value = files.length ? 'selected-file' : '';
    this.dispatchEvent(new Event('change'));
    this.onchange?.();
  }
  cancel() {
    this.dispatchEvent(new Event('cancel'));
    this.oncancel?.();
  }
  remove() {
    this.removed = true;
  }
}

function fixture(pickers = {}) {
  const receipts = [];
  const studio = Object.assign(Object.create(StudioController.prototype), {
    busy: false,
    error: null,
    progress: 0,
    status: '',
    publish() {},
    snapshot() {
      assert.fail('Guidance must not snapshot the editor.');
    },
    pdfEditing: {
      snapshot() {
        assert.fail('Guidance must not inspect PDF objects.');
      },
    },
    documentTools: {
      snapshot() {
        assert.fail('Guidance must not inspect document tools.');
      },
    },
  });
  const runtime = {
    studioGuidanceReceipt: (json) => receipts.push(JSON.parse(json)),
  };
  return { studio, receipts, bridge: createGuidanceBridge(studio, runtime, pickers) };
}

test('ordinary commands preserve the existing return value without reading editor state or snapshots', () => {
  const studio = new Proxy(
    {},
    { get: (_target, key) => assert.fail(`Unexpected editor read: ${String(key)}`) },
  );
  const received = [];
  const result = Promise.resolve('ordinary result');
  const dispatch = createGuidanceBridge(studio, {
    studioGuidanceTicket() {
      assert.fail('Inactive guidance must not call native ticket matching.');
    },
    studioGuidanceReceipt() {
      assert.fail('Ordinary commands have no guidance receipt.');
    },
  }).wrap((command) => {
    received.push(command);
    return result;
  });
  const command = { type: 'adjust', key: 'brightness', value: 20 };
  assert.equal(dispatch(command), result);
  assert.equal(received[0], command);
  assert.equal(dispatch(JSON.stringify(command)), result);
  assert.deepEqual(received[1], command);
  assert.equal(dispatch('{broken-json'), result);
  assert.equal(received[2], '{broken-json');
});

test('active host keyboard commands request native tickets while state commands and decorated commands do not', async () => {
  const { studio } = fixture();
  const matches = [],
    received = [],
    receipts = [];
  const runtime = {
    studioGuidanceTicket(json) {
      const command = JSON.parse(json);
      matches.push(command);
      return command.type === 'undo' ? 'keyboard:undo' : '';
    },
    studioGuidanceReceipt(json) {
      receipts.push(JSON.parse(json));
    },
  };
  const dispatch = createGuidanceBridge(studio, runtime).wrap((command) => {
    received.push(command);
    return 'command result';
  });
  const shortcut = { type: 'undo' };
  assert.equal(dispatch(shortcut), 'command result');
  assert.deepEqual(matches, []);
  assert.equal(received[0], shortcut);
  dispatch({ type: 'guidance-state', enabled: true });
  assert.equal(received.length, 1);
  assert.equal(await dispatch(shortcut), 'command result');
  assert.deepEqual(shortcut, { type: 'undo' });
  assert.deepEqual(matches, [{ type: 'undo' }]);
  assert.deepEqual(received[1], { type: 'undo', guidance: 'keyboard:undo' });
  assert.deepEqual(receipts, [{ token: 'keyboard:undo', status: 'succeeded', message: '' }]);
  const ordinary = { type: 'zoom', value: 2 };
  assert.equal(dispatch(ordinary), 'command result');
  assert.equal(received[2], ordinary);
  await dispatch({ type: 'undo', guidance: 'native:already-decorated' });
  assert.equal(matches.length, 2);
  dispatch(JSON.stringify({ type: 'guidance-state', enabled: false }));
  assert.equal(dispatch(shortcut), 'command result');
  assert.equal(matches.length, 2);
  assert.equal(receipts.length, 2);
});

test('active guides skip native matching and JSON serialization for unrelated command types', async () => {
  const { studio } = fixture();
  const matched = [],
    received = [];
  const dispatch = createGuidanceBridge(studio, {
    studioGuidanceTicket(json) {
      matched.push(JSON.parse(json));
      return 'expected:undo';
    },
  }).wrap((command) => {
    received.push(command);
    return 'result';
  });
  dispatch({ type: 'guidance-state', enabled: true, commandType: 'undo' });
  const unrelated = {
    type: 'view-pages',
    toJSON() {
      assert.fail('Unrelated viewport demands must not be serialized for guidance.');
    },
  };
  assert.equal(dispatch(unrelated), 'result');
  assert.equal(received[0], unrelated);
  assert.deepEqual(matched, []);
  await dispatch({ type: 'undo' });
  assert.deepEqual(matched, [{ type: 'undo' }]);
  dispatch({ type: 'guidance-state', enabled: false, commandType: 'undo' });
  assert.equal(dispatch({ type: 'undo' }), 'result');
  assert.equal(matched.length, 1);
});

test('guided completion awaits the actual command and restores its operation context immediately', async () => {
  const { studio, receipts, bridge } = fixture();
  const work = deferred();
  const previous = { token: 'outer-operation' };
  studio.guidanceOperation = previous;
  const command = { type: 'export-pdf', guidance: 'guide:1', secret: 'never in a receipt' };
  const dispatch = bridge.wrap((received) => {
    assert.equal(received, command);
    assert.equal(studio.guidanceOperation.token, 'guide:1');
    return work.promise;
  });
  const completion = dispatch(command);
  assert.equal(studio.guidanceOperation, previous);
  await settle();
  assert.deepEqual(receipts, []);
  work.resolve('saved');
  assert.equal(await completion, 'saved');
  assert.deepEqual(receipts, [{ token: 'guide:1', status: 'succeeded', message: '' }]);
});

test('synchronous command failure is reported once while preserving the original exception', async () => {
  const { receipts, bridge } = fixture();
  const failure = new Error('Unsupported file');
  const dispatch = bridge.wrap(() => {
    throw failure;
  });
  await assert.rejects(
    dispatch({ type: 'export', guidance: 'failed:1' }),
    (error) => error === failure,
  );
  assert.deepEqual(receipts, [{ token: 'failed:1', status: 'failed', message: failure.message }]);
});

test('run failures swallowed by the controller still produce failed receipts, including repeated errors', async (t) => {
  t.mock.method(console, 'error', () => {});
  const { studio, receipts, bridge } = fixture();
  studio.error = 'Could not save';
  const dispatch = bridge.wrap(() =>
    studio.run('Saving…', async () => {
      await Promise.resolve();
      throw new Error('Could not save');
    }),
  );
  assert.equal(await dispatch({ type: 'export', guidance: 'failed:run' }), undefined);
  assert.equal(studio.busy, false);
  assert.deepEqual(receipts, [
    { token: 'failed:run', status: 'failed', message: 'Could not save' },
  ]);
});

test('clipboard, PDF and signing async dispatcher failures preserve their own captured guidance operation', async (t) => {
  t.mock.method(console, 'error', () => {});
  const savedNavigator = Object.getOwnPropertyDescriptor(globalThis, 'navigator');
  t.after(() => {
    if (savedNavigator) Object.defineProperty(globalThis, 'navigator', savedNavigator);
    else delete globalThis.navigator;
  });
  for (const type of ['copy-text', 'pdf-object-run-apply', 'signing-ops-preview']) {
    const { studio, receipts, bridge } = fixture();
    const prior = { token: 'unrelated-context' };
    studio.guidanceOperation = prior;
    studio.error = 'Repeated asynchronous failure';
    const fail = async () => {
      await Promise.resolve();
      throw new Error('Repeated asynchronous failure');
    };
    Object.defineProperty(studio, 'page', { value: { ocrText: 'Recognized text' } });
    Object.defineProperty(globalThis, 'navigator', {
      configurable: true,
      value: { clipboard: { writeText: fail } },
    });
    studio.pdfEditing.action = fail;
    studio.signing = { action: fail };
    await bridge.wrap(installCommands(studio, {}))({ type, guidance: `scoped:${type}` });
    assert.deepEqual(receipts, [
      { token: `scoped:${type}`, status: 'failed', message: 'Repeated asynchronous failure' },
    ]);
    assert.deepEqual(prior, { token: 'unrelated-context' });
  }
});

test('swallowed cancellation in non-run dispatchers remains cancellation', async (t) => {
  t.mock.method(console, 'error', () => {});
  for (const type of ['pdf-object-run-apply', 'signing-ops-preview']) {
    const { studio, receipts, bridge } = fixture();
    const cancel = async () => {
      throw Object.assign(new Error('Cancelled'), { name: 'AbortError' });
    };
    studio.pdfEditing.action = cancel;
    studio.signing = { action: cancel };
    await bridge.wrap(installCommands(studio, {}))({ type, guidance: `cancel:${type}` });
    assert.deepEqual(receipts, [{ token: `cancel:${type}`, status: 'cancelled', message: '' }]);
  }
});

test('unrelated background errors cannot turn successful guided work into failure', async (t) => {
  t.mock.method(console, 'error', () => {});
  const { studio, receipts, bridge } = fixture();
  const work = deferred();
  const completion = bridge.wrap(() => work.promise)({
    type: 'export',
    guidance: 'export:success',
  });
  studio.fail(new Error('A separate thumbnail failed'), null);
  work.resolve();
  await completion;
  assert.deepEqual(receipts, [{ token: 'export:success', status: 'succeeded', message: '' }]);
});

test('ordinary async dispatchers do not borrow a later guidance context for their failures', async (t) => {
  t.mock.method(console, 'error', () => {});
  const { studio, bridge } = fixture();
  const work = deferred();
  studio.pdfEditing.action = () => work.promise;
  const completion = bridge.wrap(installCommands(studio, {}))({ type: 'pdf-object-run-apply' });
  const laterOperation = { token: 'later' };
  studio.guidanceOperation = laterOperation;
  work.reject(new Error('Earlier non-guided command failed'));
  await completion;
  assert.deepEqual(laterOperation, { token: 'later' });
});

test('controller cancellation is distinct from failure even when run swallows it', async () => {
  for (const error of [
    Object.assign(new Error('Cancelled'), { name: 'AbortError' }),
    { kind: 'cancelled' },
  ]) {
    const { studio, receipts, bridge } = fixture();
    const dispatch = bridge.wrap(() =>
      studio.run('Working…', async () => {
        throw error;
      }),
    );
    await dispatch({ type: 'export', guidance: 'cancelled:run' });
    assert.deepEqual(receipts, [{ token: 'cancelled:run', status: 'cancelled', message: '' }]);
    assert.equal(studio.error, null);
  }
});

test('busy document, storage and project operations reject guides without dispatching', () => {
  for (const busy of [
    { busy: true },
    { storage: { busy: true } },
    { projectLibrary: { busy: true } },
  ]) {
    const { studio, receipts, bridge } = fixture();
    Object.assign(studio, busy);
    const dispatch = bridge.wrap(() => assert.fail('Busy command must not run.'));
    dispatch({ type: 'export', guidance: 'busy:1' });
    assert.equal(receipts.length, 1);
    assert.equal(receipts[0].status, 'failed');
    assert.match(receipts[0].message, /finish/);
  }
});

test('opening a file picker never completes the guide; the selected-file handler must finish', async () => {
  const files = new Picker();
  const { studio, receipts, bridge } = fixture({ files });
  const work = deferred();
  bridge.listen(files, () => studio.run('Importing…', () => work.promise));
  const dispatch = bridge.wrap(() => files.click());
  dispatch({ type: 'import', guidance: 'import:1' });
  await settle();
  assert.equal(files.clicks, 1);
  assert.deepEqual(receipts, []);
  files.select();
  assert.equal(studio.busy, true);
  assert.equal(studio.guidanceOperation, undefined);
  await settle();
  assert.deepEqual(receipts, []);
  work.resolve();
  await settle();
  assert.deepEqual(receipts, [{ token: 'import:1', status: 'succeeded', message: '' }]);
  files.cancel();
  assert.equal(receipts.length, 1);
});

test('service-upload chooser receipts follow actual staging, cancellation and retry without provider calls', async (t) => {
  const savedDocument = Object.getOwnPropertyDescriptor(globalThis, 'document');
  const inputs = [];
  Object.defineProperty(globalThis, 'document', {
    configurable: true,
    value: {
      body: { append() {} },
      createElement(name) {
        assert.equal(name, 'input');
        const input = new Picker();
        inputs.push(input);
        return input;
      },
    },
  });
  t.after(() => {
    if (savedDocument) Object.defineProperty(globalThis, 'document', savedDocument);
    else delete globalThis.document;
  });
  const { studio, receipts, bridge } = fixture();
  const operations = new SigningOperations({
    client: {
      snapshot: () => ({ connected: false, environment: 'demo', accounts: [] }),
      invoke() {
        assert.fail('Staging an upload must not call a provider.');
      },
    },
  });
  operations.select('Documents_PutDocument');
  studio.signing = Object.assign(Object.create(SigningWorkspace.prototype), { operations });
  const dispatch = bridge.wrap(installCommands(studio, {}));
  const first = dispatch({ type: 'signing-ops-file', guidance: 'upload:cancel' });
  await settle();
  assert.deepEqual(receipts, []);
  inputs[0].cancel();
  await first;
  assert.deepEqual(receipts[0], { token: 'upload:cancel', status: 'cancelled', message: '' });
  assert.equal(studio.error, null, 'cancelling a chooser is not a global failure');
  const failure = dispatch({ type: 'signing-ops-file', guidance: 'upload:failed' });
  inputs[1].select([{ size: SIGNING_OPERATION_LIMITS.fileBytes + 1 }]);
  await failure;
  assert.equal(receipts[1].status, 'failed');
  assert.match(receipts[1].message, /32 MB/);
  assert.match(operations.error, /32 MB/);
  assert.equal(studio.error, null, 'upload editor owns its file error presentation');
  const bytes = deferred();
  const success = dispatch({ type: 'signing-ops-file', guidance: 'upload:retry' });
  inputs[2].select([
    {
      size: 3,
      name: 'upload.bin',
      type: 'application/octet-stream',
      arrayBuffer: () => bytes.promise,
    },
  ]);
  await settle();
  assert.equal(receipts.length, 2, 'file selection must await actual byte staging');
  bytes.resolve(new Uint8Array([1, 2, 3]).buffer);
  await success;
  assert.deepEqual(receipts[2], { token: 'upload:retry', status: 'succeeded', message: '' });
  assert.equal(operations.error, '');
  assert.equal(operations.snapshot().files.length, 1);
  assert.ok(inputs.every((input) => input.removed));
});

test('picker handler rejections and swallowed run failures deliver failure without escaping the DOM listener', async (t) => {
  t.mock.method(console, 'error', () => {});
  for (const swallowed of [false, true]) {
    const files = new Picker();
    const { studio, receipts, bridge } = fixture({ files });
    const fail = async () => {
      throw new Error('Import failed');
    };
    bridge.listen(files, () => (swallowed ? studio.run('Importing…', fail) : fail()));
    const dispatch = bridge.wrap(() => files.click());
    dispatch({ type: 'import', guidance: 'import:failed' });
    files.select();
    await settle();
    assert.deepEqual(receipts, [
      { token: 'import:failed', status: 'failed', message: 'Import failed' },
    ]);
  }
});

test('picker cancellation and empty selections deliver cancellation exactly once', async () => {
  for (const emptySelection of [false, true]) {
    const files = new Picker();
    const { receipts, bridge } = fixture({ files });
    let imported = 0;
    bridge.listen(files, () => {
      if (files.files.length) imported++;
    });
    const dispatch = bridge.wrap(() => files.click());
    dispatch({ type: 'import', guidance: 'picker:cancel' });
    if (emptySelection) files.select([]);
    else files.cancel();
    files.cancel();
    await settle();
    assert.equal(imported, 0);
    assert.deepEqual(receipts, [{ token: 'picker:cancel', status: 'cancelled', message: '' }]);
  }
});

test('a later guided request takes picker ownership and cancels the previous ticket', async () => {
  const files = new Picker();
  const { receipts, bridge } = fixture({ files });
  bridge.listen(files, () => {});
  const dispatch = bridge.wrap(() => files.click());
  dispatch({ type: 'import', guidance: 'picker:old' });
  dispatch({ type: 'project-import', guidance: 'picker:new' });
  assert.deepEqual(receipts, [{ token: 'picker:old', status: 'cancelled', message: '' }]);
  files.select();
  await settle();
  assert.deepEqual(receipts[1], { token: 'picker:new', status: 'succeeded', message: '' });
  assert.equal(receipts.length, 2);
});

test('an ordinary command superseding a guided picker cannot accidentally complete the guide', async () => {
  const files = new Picker();
  const { receipts, bridge } = fixture({ files });
  let selections = 0;
  bridge.listen(files, () => {
    selections++;
  });
  const dispatch = bridge.wrap(() => files.click());
  dispatch({ type: 'project-import', guidance: 'picker:guided' });
  dispatch({ type: 'import' });
  files.select();
  await settle();
  assert.equal(selections, 1);
  assert.deepEqual(receipts, [{ token: 'picker:guided', status: 'cancelled', message: '' }]);
});

test('selection arriving after the app becomes busy fails instead of treating a skipped handler as success', () => {
  for (const busy of [
    { busy: true },
    { storage: { busy: true } },
    { projectLibrary: { busy: true } },
  ]) {
    const files = new Picker();
    const { studio, receipts, bridge } = fixture({ files });
    bridge.listen(files, () => assert.fail('Busy selection must not invoke its handler.'));
    const dispatch = bridge.wrap(() => files.click());
    dispatch({ type: 'import', guidance: 'picker:busy' });
    Object.assign(studio, busy);
    files.select();
    assert.equal(files.value, '');
    assert.equal(receipts.length, 1);
    assert.equal(receipts[0].status, 'failed');
    files.cancel();
    assert.equal(receipts.length, 1);
  }
});

test('asynchronous picker-opening failure and cancellation release ownership without false success', async () => {
  for (const cancelled of [false, true]) {
    const files = new Picker();
    const { receipts, bridge } = fixture({ files });
    bridge.listen(files, () => {});
    const failure = Object.assign(
      new Error('Picker unavailable'),
      cancelled ? { name: 'AbortError' } : {},
    );
    const dispatch = bridge.wrap(async () => {
      throw failure;
    });
    await assert.rejects(
      dispatch({ type: 'import', guidance: 'picker:open' }),
      (error) => error === failure,
    );
    files.cancel();
    assert.deepEqual(receipts, [
      {
        token: 'picker:open',
        status: cancelled ? 'cancelled' : 'failed',
        message: cancelled ? '' : 'Picker unavailable',
      },
    ]);
  }
});

test('a superseded picker rejection cannot remove a newer request from the same input', async () => {
  const files = new Picker();
  const { receipts, bridge } = fixture({ files });
  const old = deferred();
  bridge.listen(files, () => {});
  const dispatch = bridge.wrap((command) =>
    command.guidance === 'old' ? old.promise : files.click(),
  );
  const oldCompletion = dispatch({ type: 'import', guidance: 'old' });
  dispatch({ type: 'import', guidance: 'new' });
  old.reject(new Error('Earlier picker failed'));
  await assert.rejects(oldCompletion, /Earlier picker failed/);
  files.select();
  await settle();
  assert.deepEqual(receipts, [
    { token: 'old', status: 'cancelled', message: '' },
    { token: 'new', status: 'succeeded', message: '' },
  ]);
});
