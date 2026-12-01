import test from 'node:test';
import assert from 'node:assert/strict';
import { createGuidanceBridge } from '../web/lib/guidance.js';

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
  click() {
    this.clicks++;
  }
  select(files = [{ name: 'document.pdf' }]) {
    this.files = files;
    this.value = files.length ? 'selected' : '';
    this.dispatchEvent(new Event('change'));
  }
  cancel() {
    this.dispatchEvent(new Event('cancel'));
  }
}
function fixture({ picker = null, ready = Promise.resolve(), matches = () => true } = {}) {
  const receipts = [],
    errors = [],
    operations = [],
    legacy = [];
  const studio = { busy: false, storage: { busy: false }, projectLibrary: { busy: false } };
  let valid = true;
  const observer = {
    beginCommand(command) {
      if (!matches(command)) return null;
      const operation = { id: operations.length + 1, ready };
      operations.push(operation);
      return operation;
    },
    validateCommand(operation) {
      assert.ok(operations.includes(operation));
      if (!valid) throw new DOMException('The workflow or document changed.', 'AbortError');
    },
    async finishCommand(operation, status, message) {
      receipts.push({ id: operation.id, status, message });
    },
    failed(error) {
      errors.push(error);
    },
  };
  const runtime = { studioGuidanceReceipt: (json) => legacy.push(JSON.parse(json)) };
  const bridge = createGuidanceBridge(studio, runtime, picker ? { files: picker } : {}, {
    observer,
  });
  return {
    studio,
    runtime,
    observer,
    bridge,
    receipts,
    errors,
    operations,
    legacy,
    invalidate() {
      valid = false;
    },
  };
}

const pendingImport = () => {
  const result = deferred();
  result.promise.catch(() => {});
  return {
    ...result,
    handle: {
      kind: 'deferred-document-import',
      completion: result.promise,
      cancel() {
        result.reject(new DOMException('Import cancelled', 'AbortError'));
      },
    },
  };
};

test('a protected import waits for actual unlock completion while leaving the editor idle', async () => {
  const picker = new Picker(),
    batch = pendingImport(),
    f = fixture({ picker });
  const run = async (action) => {
    f.studio.busy = true;
    try {
      return await action();
    } finally {
      f.studio.busy = false;
    }
  };
  const finish = f.observer.finishCommand.bind(f.observer);
  f.observer.finishCommand = (...args) => {
    assert.equal(f.studio.busy, false, 'unlock must release busy before successor scheduling');
    return finish(...args);
  };
  const legacyReceipt = f.runtime.studioGuidanceReceipt;
  f.runtime.studioGuidanceReceipt = (value) => {
    assert.equal(f.studio.busy, false, 'legacy guides must also observe settled unlock work');
    legacyReceipt(value);
  };
  f.bridge.listen(picker, () => {
    picker.value = '';
    return run(async () => batch.handle);
  });
  f.bridge.wrap(() => picker.click())({ type: 'project-import', guidance: 'locked-import' });
  picker.select();
  await settle();
  assert.equal(f.studio.busy, false);
  assert.deepEqual(f.receipts, []);
  assert.deepEqual(f.legacy, []);
  await run(async () => batch.resolve({ documentId: 'unlocked-document', importedFiles: 1 }));
  await settle();
  assert.equal(f.receipts[0].status, 'succeeded');
  assert.deepEqual(f.legacy, [{ token: 'locked-import', status: 'succeeded', message: '' }]);
});

test('ordinary deferred imports return their handle without holding manual command dispatch open', async () => {
  const f = fixture({ matches: () => false }),
    batch = pendingImport(),
    result = Promise.resolve(batch.handle);
  const work = f.bridge.wrap(() => result)({ type: 'storage-open' });
  assert.equal(work, result);
  assert.equal(await work, batch.handle);
  assert.deepEqual(f.receipts, []);
  batch.handle.cancel();
  await settle();
});

test('unrelated completion properties do not defer a command receipt', async () => {
  const f = fixture(),
    result = { completion: new Promise(() => {}) };
  assert.equal(await f.bridge.wrap(() => result)({ type: 'expected' }), result);
  assert.equal(f.receipts[0].status, 'succeeded');
});

test('native callbacks can discard a deferred command promise without an unhandled cancellation', async () => {
  const f = fixture(),
    batch = pendingImport();
  f.bridge.wrap(() => batch.handle)({ type: 'storage-open' });
  await settle();
  batch.handle.cancel();
  await settle();
  assert.deepEqual(
    f.receipts.map((item) => item.status),
    ['cancelled'],
  );
  assert.deepEqual(f.errors, []);
});

test('a cancelled deferred selection cannot clear a newer file selection', async () => {
  const picker = new Picker(),
    first = pendingImport(),
    second = pendingImport(),
    f = fixture({ picker });
  let selections = 0;
  f.bridge.listen(picker, () => (++selections === 1 ? first.handle : second.handle));
  const dispatch = f.bridge.wrap(() => picker.click());
  dispatch({ type: 'import' });
  picker.select([{ name: 'first.pdf' }]);
  await settle();
  dispatch({ type: 'import' });
  picker.select([{ name: 'second.pdf' }]);
  await settle();
  first.handle.cancel();
  await settle();
  assert.equal(picker.value, 'selected');
  second.resolve({ documentId: 'second-document', importedFiles: 1 });
  await settle();
  assert.deepEqual(
    f.receipts.map((item) => item.status),
    ['cancelled', 'succeeded'],
  );
});

test('manual workflow execution waits for its durable start receipt before dispatching', async () => {
  const journal = deferred(),
    f = fixture({ ready: journal.promise });
  let calls = 0;
  const work = f.bridge.wrap(() => {
    calls++;
    return 'edited';
  })({ type: 'pdf-apply' });
  await settle();
  assert.equal(calls, 0);
  assert.deepEqual(f.receipts, []);
  journal.resolve();
  assert.equal(await work, 'edited');
  assert.equal(calls, 1);
  assert.deepEqual(f.receipts, [{ id: 1, status: 'succeeded', message: '' }]);
});

test('a rejected journal write never executes the pending editor operation', async () => {
  const journal = deferred(),
    f = fixture({ ready: journal.promise });
  let calls = 0;
  const work = f.bridge.wrap(() => calls++)({ type: 'pdf-apply' });
  const failure = new DOMException('Recovery storage full', 'QuotaExceededError');
  journal.reject(failure);
  await assert.rejects(work, (error) => error === failure);
  assert.equal(calls, 0);
  assert.equal(f.receipts.length, 1);
  assert.equal(f.receipts[0].status, 'failed');
  assert.match(f.receipts[0].message, /storage full/);
});

test('non-picker manual work revalidates the run after asynchronous checkpoint persistence', async () => {
  const journal = deferred(),
    f = fixture({ ready: journal.promise });
  let calls = 0;
  const work = f.bridge.wrap(() => calls++)({ type: 'pdf-apply' });
  f.invalidate();
  journal.resolve();
  await assert.rejects(work, { name: 'AbortError' });
  assert.equal(calls, 0);
  assert.deepEqual(
    f.receipts.map((item) => item.status),
    ['cancelled'],
  );
});

test('picker opens synchronously but file processing waits for the journal', async () => {
  const picker = new Picker(),
    journal = deferred(),
    f = fixture({ picker, ready: journal.promise });
  let imports = 0;
  f.bridge.listen(picker, () => {
    imports++;
  });
  const dispatch = f.bridge.wrap(() => picker.click());
  dispatch({ type: 'import' });
  assert.equal(picker.clicks, 1);
  assert.equal(f.receipts.length, 0, 'opening a picker is not successful completion');
  picker.select();
  await settle();
  assert.equal(imports, 0);
  journal.resolve();
  await settle();
  assert.equal(imports, 1);
  assert.equal(f.receipts[0].status, 'succeeded');
});

test('a picker returning to another workflow or document cannot mutate replacement content', async () => {
  const picker = new Picker(),
    f = fixture({ picker });
  let imports = 0;
  f.bridge.listen(picker, () => {
    imports++;
  });
  f.bridge.wrap(() => picker.click())({ type: 'import' });
  f.invalidate();
  picker.select();
  await settle();
  assert.equal(imports, 0);
  assert.deepEqual(
    f.receipts.map((item) => item.status),
    ['cancelled'],
  );
  assert.equal(picker.value, '', 'the rejected selection must remain retryable');
});

test('file processing is rejected when checkpoint persistence fails after the picker opened', async () => {
  const picker = new Picker(),
    journal = deferred(),
    f = fixture({ picker, ready: journal.promise });
  let imports = 0;
  f.bridge.listen(picker, () => {
    imports++;
  });
  f.bridge.wrap(() => picker.click())({ type: 'import' });
  picker.select();
  journal.reject(new Error('Could not save workflow recovery'));
  await settle();
  assert.equal(imports, 0);
  assert.equal(f.receipts.length, 1);
  assert.equal(f.receipts[0].status, 'failed');
  assert.equal(picker.value, '', 'the handler did not run to reset the input');
});

test('the same project file can be selected again after its workflow journal fails', async () => {
  class FilePicker extends Picker {
    select(files = [{ name: 'document.pdfstudio' }]) {
      const value = files.map((file) => file.name).join('|');
      // Native inputs report cancel if the selected files did not change.
      if (value === this.value) return this.cancel();
      this.files = files;
      this.value = value;
      this.dispatchEvent(new Event('change'));
    }
  }
  const picker = new FilePicker(),
    journal = deferred(),
    f = fixture({ picker, ready: journal.promise });
  const begin = f.observer.beginCommand.bind(f.observer);
  f.observer.beginCommand = (command) => {
    const operation = begin(command);
    if (operation.id > 1) operation.ready = Promise.resolve();
    return operation;
  };
  let opened = 0;
  f.bridge.listen(picker, () => {
    opened++;
    picker.value = '';
  });
  const dispatch = f.bridge.wrap(() => picker.click());
  dispatch({ type: 'import' });
  picker.select();
  journal.reject(new Error('Recovery storage failed'));
  await settle();
  assert.equal(opened, 0);
  dispatch({ type: 'import' });
  picker.select();
  await settle();
  assert.equal(opened, 1);
  assert.deepEqual(
    f.receipts.map((item) => item.status),
    ['failed', 'succeeded'],
  );
});

test('an earlier failed chooser does not clear a newer selection waiting for its own journal', async () => {
  const picker = new Picker(),
    first = deferred(),
    second = deferred(),
    f = fixture({ picker, ready: first.promise });
  const begin = f.observer.beginCommand.bind(f.observer);
  f.observer.beginCommand = (command) => {
    const operation = begin(command);
    if (operation.id > 1) operation.ready = second.promise;
    return operation;
  };
  const imported = [];
  f.bridge.listen(picker, () => {
    imported.push(...picker.files.map((file) => file.name));
    picker.value = '';
  });
  const dispatch = f.bridge.wrap(() => picker.click());
  dispatch({ type: 'import' });
  picker.select([{ name: 'first.pdf' }]);
  dispatch({ type: 'import' });
  picker.select([{ name: 'second.pdf' }]);
  first.reject(new Error('First journal failed'));
  await settle();
  assert.equal(picker.value, 'selected');
  second.resolve();
  await settle();
  assert.deepEqual(imported, ['second.pdf']);
  assert.deepEqual(
    f.receipts.map((item) => item.status),
    ['failed', 'succeeded'],
  );
});

test('dismissing a chooser returns one cancellation and never a success', async () => {
  const picker = new Picker(),
    f = fixture({ picker });
  let imports = 0;
  f.bridge.listen(picker, () => {
    imports++;
  });
  f.bridge.wrap(() => picker.click())({ type: 'import' });
  picker.cancel();
  picker.cancel();
  await settle();
  assert.equal(imports, 0);
  assert.deepEqual(
    f.receipts.map((item) => item.status),
    ['cancelled'],
  );
});

test('ordinary manual commands retain their result and never acquire an unrelated workflow receipt', async () => {
  const f = fixture({ matches: (command) => command.type === 'expected' });
  const result = Promise.resolve('ordinary result');
  const dispatch = f.bridge.wrap(() => result);
  assert.equal(dispatch({ type: 'unrelated' }), result);
  assert.equal(await result, 'ordinary result');
  assert.equal(f.receipts.length, 0);
  assert.equal(f.operations.length, 0);
});

test('busy picker return does not dispatch work or claim successful completion', async () => {
  const picker = new Picker(),
    f = fixture({ picker });
  let imports = 0;
  f.bridge.listen(picker, () => {
    imports++;
  });
  f.bridge.wrap(() => picker.click())({ type: 'import' });
  f.studio.busy = true;
  picker.select();
  await settle();
  assert.equal(imports, 0);
  assert.equal(picker.value, '');
  assert.equal(f.receipts[0].status, 'failed');
});

test('legacy and workflow receipts observe the same actual completion without exposing arguments', async () => {
  const f = fixture();
  const work = deferred();
  const command = {
    type: 'expected',
    guidance: 'guide-ticket',
    password: 'never-record-this',
    bytes: [1, 2, 3],
  };
  const complete = f.bridge.wrap(() => work.promise)(command);
  await settle();
  assert.equal(f.receipts.length, 0);
  assert.equal(f.legacy.length, 0);
  work.resolve('result');
  await complete;
  assert.equal(f.receipts[0].status, 'succeeded');
  assert.deepEqual(f.legacy, [{ token: 'guide-ticket', status: 'succeeded', message: '' }]);
  assert.equal(JSON.stringify([f.receipts, f.legacy]).includes('never-record-this'), false);
});

test('a replacement chooser cancels the earlier receipt and transfers file ownership once', async () => {
  const picker = new Picker(),
    f = fixture({ picker });
  let imports = 0;
  f.bridge.listen(picker, () => {
    imports++;
  });
  const dispatch = f.bridge.wrap(() => picker.click());
  dispatch({ type: 'import' });
  dispatch({ type: 'import' });
  picker.select();
  await settle();
  assert.equal(imports, 1);
  assert.deepEqual(
    f.receipts.map(({ id, status }) => ({ id, status })),
    [
      { id: 1, status: 'cancelled' },
      { id: 2, status: 'succeeded' },
    ],
  );
});
