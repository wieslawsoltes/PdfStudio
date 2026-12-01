import test from 'node:test';
import assert from 'node:assert/strict';
import { WorkflowWorkspace } from '../web/lib/workflow-workspace.js';
import { DEFAULT_WORKFLOW_CONFIG } from '../web/lib/workflow-presentation.js';
import { createGuidanceBridge } from '../web/lib/guidance.js';
import { definitionFor, resolveWorkflow } from '../web/lib/workflow-catalog.js';

const deferred = () => {
  let resolve, reject;
  const promise = new Promise((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
};
const turn = () => new Promise((resolve) => setImmediate(resolve));
const clone = (value) => structuredClone(value);
const pendingImport = () => {
  const result = deferred();
  result.promise.catch(() => {});
  const batch = { ...result, cancellations: 0 };
  batch.handle = {
    kind: 'deferred-document-import',
    completion: result.promise,
    cancel() {
      batch.cancellations++;
      batch.reject(new DOMException('Import cancelled', 'AbortError'));
    },
  };
  return batch;
};

/** A recording boundary, not a second implementation of the workflow engine.
 * These tests control only the few statuses needed to exercise host ordering.
 * The actual dependency, ticket and recovery semantics are tested in Rust and
 * in browser-workflows.mjs against the compiled WASM engine. */
class RecordingEngine {
  constructor(definition, id, scope) {
    this.definition = JSON.parse(definition);
    this.id = id;
    this.scope = scope;
    this.commands = [];
    this.status = 'running';
    this.stepStatus = 'ready';
    this.sequence = 0;
    this.freed = false;
    this.checkpointReads = 0;
    this.stepId = this.definition.steps[0].id;
  }
  view() {
    const running = ['running', 'cancelling'].includes(this.stepStatus);
    return {
      status: this.status,
      current_step: this.stepId,
      active_steps: running ? [this.stepId] : [],
      progress: this.stepStatus === 'succeeded' ? 1 : 0,
      completed_steps: this.stepStatus === 'succeeded' ? 1 : 0,
      total_steps: 1,
      steps: [
        {
          id: this.stepId,
          title: 'Test activity',
          instruction: 'Test activity',
          kind: 'activity',
          status: this.stepStatus,
          can_start: this.stepStatus === 'ready' && this.status !== 'paused',
          can_acknowledge: false,
          can_retry: this.stepStatus === 'failed',
          can_skip: false,
          blocked: [],
          progress: null,
        },
      ],
    };
  }
  send(json) {
    assert.equal(this.freed, false, 'a released engine must never receive a late callback');
    const command = JSON.parse(json);
    this.commands.push(command);
    const effects = [];
    if (command.type === 'start') {
      assert.equal(this.stepStatus, 'ready');
      this.stepStatus = 'running';
      this.ticket = `${this.id}:${++this.sequence}`;
      effects.push({
        kind: 'activity',
        ticket: this.ticket,
        step_id: this.stepId,
        run_id: this.id,
        scope: this.scope,
        activity: this.definition.steps[0].operation.key,
        idempotency_key: `${this.id}/${this.stepId}`,
        input: {},
        attempt: 1,
      });
    } else if (command.type === 'pause') this.status = 'paused';
    else if (command.type === 'resume') this.status = 'running';
    else if (command.type === 'cancel') {
      this.status = this.stepStatus === 'running' ? 'cancelling' : 'cancelled';
      if (this.stepStatus === 'running') {
        this.stepStatus = 'cancelling';
        effects.push({ kind: 'cancel_activity', ticket: this.ticket, step_id: this.stepId });
      }
    } else if (command.type === 'complete') {
      assert.equal(command.ticket, this.ticket);
      this.output = command.outcome;
      this.stepStatus =
        command.outcome.kind === 'succeeded'
          ? 'succeeded'
          : command.outcome.kind === 'cancelled'
            ? this.status === 'cancelling'
              ? 'cancelled'
              : 'ready'
            : 'failed';
      if (this.status === 'cancelling') this.status = 'cancelled';
      else if (this.stepStatus === 'succeeded') this.status = 'completed';
    }
    return JSON.stringify({ effects, snapshot: this.view() });
  }
  snapshot() {
    assert.equal(this.freed, false);
    return JSON.stringify(this.view());
  }
  checkpoint() {
    assert.equal(this.freed, false);
    this.checkpointReads++;
    return JSON.stringify({
      run_id: this.id,
      scope: this.scope,
      steps: this.view().steps,
      output: this.output,
      commands: this.commands.length,
    });
  }
  free() {
    this.freed = true;
  }
  static restore(definition, checkpoint, scope) {
    const saved = JSON.parse(checkpoint);
    if (saved.reject) throw new Error('Invalid saved checkpoint');
    const engine = new RecordingEngine(definition, saved.run_id, scope);
    engine.status = 'paused';
    return engine;
  }
}

function fixture({ activity = 'batch.analyze', realLaunch = false } = {}) {
  const studio = {
    document: {
      id: 'source',
      title: 'Source document',
      pages: [
        { id: 'page-1', name: 'First scan', annotations: [] },
        { id: 'page-2', name: 'Last scan', annotations: [] },
      ],
      modified: 'revision-1',
    },
    selectedId: 'page-1',
    selection: new Set(['page-1']),
    selectionRevision: 0,
    busy: false,
    storage: { busy: false },
    assets: { library: { revisions: new Map([['source', 'revision-1']]) } },
    status: 'The edit completed.',
    publish() {},
    projectLibrary: {
      available: true,
      busy: false,
      async flush() {},
      async open(id) {
        studio.document = { ...studio.document, id };
      },
    },
  };
  Object.defineProperty(studio, 'page', {
    get: () => studio.document.pages.find((page) => page.id === studio.selectedId),
  });
  studio.run = async (_label, action) => {
    studio.busy = true;
    try {
      return await action();
    } finally {
      studio.busy = false;
    }
  };
  const work = deferred();
  studio.scanBatch = {
    busy: false,
    plan: null,
    status: 'Checked pages.',
    checkpoint: async () => null,
    async analyze({ signal }) {
      const stop = () => work.reject(signal.reason);
      signal?.addEventListener('abort', stop, { once: true });
      try {
        return await work.promise;
      } finally {
        signal?.removeEventListener('abort', stop);
      }
    },
  };
  const writes = [],
    gates = [];
  const store = {
    saved: new Map(),
    async save(record) {
      writes.push(clone(record));
      const gate = gates.shift();
      if (gate) await gate.promise;
      store.saved.set(record.id, clone(record));
    },
    async load(id) {
      return clone(store.saved.get(id));
    },
  };
  const workspace = new WorkflowWorkspace(
    studio,
    { StudioWorkflowEngine: RecordingEngine },
    {},
    { store },
  );
  const definition = {
    id: 'host-test',
    version: 1,
    title: 'Host test',
    steps: [
      { id: 'work', title: 'Work', operation: { kind: 'activity', key: activity, input: {} } },
    ],
  };
  const engine = new RecordingEngine(JSON.stringify(definition), 'run-1', 'document:source');
  workspace.active = {
    id: 'run-1',
    templateId: 'custom',
    baseTemplateId: 'custom',
    template: { id: 'custom', title: 'Host test' },
    definition,
    config: clone(DEFAULT_WORKFLOW_CONFIG),
    engine,
    documentId: 'source',
    workspaceScope: false,
    planId: 'plan-1',
    results: [],
    tasks: {},
    lastResult: null,
    undispatched: new Map(),
    pauseRequested: false,
    stopRequested: false,
  };
  workspace.ensurePlan = () => true;
  const dispatched = [];
  if (!realLaunch)
    workspace.launch = (effect, run) => dispatched.push({ effect, run, status: engine.status });
  return { workspace, studio, engine, store, writes, gates, dispatched, work };
}

test('legacy saved project destinations are normalized without changing checkpoints or definitions', () => {
  for (const [templateId, guideId, expected] of [
    ['tool:projects', null, 'projects'],
    ['custom', 'projects/project-open', 'projects'],
    ['tool:files', null, 'files'],
    ['custom', 'files/storage-open', 'files'],
  ]) {
    const f = fixture({ activity: 'editor.command' });
    if (templateId !== 'custom') f.workspace.active.template = resolveWorkflow(templateId);
    f.workspace.active.definition.steps[0].target = 'files';
    if (guideId) f.workspace.active.definition.steps[0].operation.input.guideId = guideId;
    const view = f.engine.view.bind(f.engine);
    f.engine.view = () => {
      const snapshot = view();
      snapshot.steps[0].target = 'files';
      return snapshot;
    };
    const definition = JSON.stringify(f.workspace.active.definition),
      checkpoint = f.engine.checkpoint();
    assert.equal(f.workspace.snapshot().active.current.destination, expected, templateId);
    assert.equal(JSON.stringify(f.workspace.active.definition), definition);
    assert.equal(f.engine.checkpoint(), checkpoint);
  }
});

test('engine mutations serialize behind durable checkpoints without waiting for activity lifetime', async () => {
  const f = fixture(),
    gate = deferred();
  f.gates.push(gate);
  const start = f.workspace.transition({ type: 'start', step_id: 'work' });
  const pause = f.workspace.control({ action: 'pause', runId: 'run-1' });
  await turn();
  // The immediate pause intent rejects an undispatched queued start altogether.
  await assert.rejects(start, { name: 'AbortError' });
  assert.deepEqual(
    f.engine.commands.map((command) => command.type),
    ['pause'],
  );
  assert.equal(f.dispatched.length, 0);
  gate.resolve();
  await pause;
});

test('pause requested during a start write prevents dispatch until a durable resume', async () => {
  const f = fixture(),
    gate = deferred();
  f.gates.push(gate);
  const start = f.workspace.transition({ type: 'start', step_id: 'work' });
  await turn();
  const pause = f.workspace.control({ action: 'pause', runId: 'run-1' });
  await turn();
  assert.deepEqual(
    f.engine.commands.map((command) => command.type),
    ['start'],
  );
  assert.equal(f.dispatched.length, 0);
  gate.resolve();
  await Promise.all([start, pause]);
  assert.equal(f.engine.status, 'paused');
  assert.equal(f.dispatched.length, 0);
  await f.workspace.control({ action: 'resume', runId: 'run-1' });
  assert.equal(f.dispatched.length, 1);
  assert.equal(f.dispatched[0].status, 'running');
  await f.workspace.transition({ type: 'poll' });
  assert.equal(f.dispatched.length, 1, 'a later transition cannot dispatch the same ticket twice');
});

test('cancel during a start checkpoint settles the never-executed ticket without launching work', async () => {
  const f = fixture(),
    gate = deferred();
  f.gates.push(gate);
  const start = f.workspace.transition({ type: 'start', step_id: 'work' });
  await turn();
  const cancel = f.workspace.control({ action: 'cancel', runId: 'run-1' });
  assert.equal(f.workspace.active.stopRequested, true);
  assert.deepEqual(
    f.engine.commands.map((command) => command.type),
    ['start'],
  );
  gate.resolve();
  await Promise.all([start, cancel]);
  assert.equal(f.dispatched.length, 0);
  assert.equal(f.engine.status, 'cancelled');
  assert.deepEqual(
    f.engine.commands.map((command) => command.type),
    ['start', 'cancel', 'complete'],
  );
  assert.equal(f.workspace.active.undispatched.size, 0);
  assert.match(f.engine.output.message, /before execution/);
});

test('a rejected start checkpoint holds its effect and retry saves before one dispatch', async () => {
  const f = fixture(),
    gate = deferred();
  f.gates.push(gate);
  const start = f.workspace.transition({ type: 'start', step_id: 'work' });
  const rejected = assert.rejects(start, /storage full/);
  await turn();
  gate.reject(new Error('storage full'));
  await rejected;
  assert.equal(f.dispatched.length, 0);
  assert.equal(f.workspace.pendingJournal.run, f.workspace.active);
  assert.equal(f.workspace.active.undispatched.size, 1);
  await assert.rejects(f.workspace.transition({ type: 'resume' }), /Retry saving/);
  await f.workspace.retryJournal();
  assert.equal(f.dispatched.length, 1);
  assert.equal(f.workspace.pendingJournal, null);
  assert.equal(f.writes.at(-1).checkpoint.steps[0].status, 'running');
  await f.workspace.retryJournal();
  assert.equal(f.dispatched.length, 1);
});

test('cancellation remains available while the journal is poisoned and cannot replay held work', async () => {
  const f = fixture(),
    first = deferred(),
    second = deferred();
  f.gates.push(first);
  const start = f.workspace.transition({ type: 'start', step_id: 'work' });
  const firstFailure = assert.rejects(start, /quota/);
  await turn();
  first.reject(new Error('quota'));
  await firstFailure;
  f.gates.push(second);
  const cancel = f.workspace.control({ action: 'cancel', runId: 'run-1' });
  const secondFailure = assert.rejects(cancel, /quota/);
  await turn();
  second.reject(new Error('quota'));
  await secondFailure;
  assert.equal(f.engine.status, 'cancelled');
  assert.equal(f.workspace.active.undispatched.size, 0);
  await f.workspace.retryJournal();
  assert.equal(f.dispatched.length, 0);
  assert.equal(f.writes.at(-1).checkpoint.steps[0].status, 'cancelled');
});

test('receipts remain accepted while a journal write is poisoned and retain committed results', async () => {
  const f = fixture();
  await f.workspace.transition({ type: 'start', step_id: 'work' });
  const gate = deferred();
  f.gates.push(gate);
  const pause = f.workspace.control({ action: 'pause', runId: 'run-1' });
  const failed = assert.rejects(pause, /storage unavailable/);
  await turn();
  gate.reject(new Error('storage unavailable'));
  await failed;
  f.workspace.active.results = [{ id: 'output-1', title: 'Created document', pageCount: 2 }];
  await f.workspace.transition({
    type: 'complete',
    ticket: f.engine.ticket,
    outcome: { kind: 'succeeded', output: { documentCount: 1 } },
  });
  assert.equal(f.workspace.pendingJournal, null);
  assert.equal(f.engine.output.kind, 'succeeded');
  assert.equal(f.writes.at(-1).results[0].id, 'output-1');
  assert.equal(f.writes.at(-1).checkpoint.steps[0].status, 'succeeded');
});

test('stale source revisions and settings reject a held activity before execution', async () => {
  for (const change of [
    (f) => {
      f.studio.document = { ...f.studio.document, modified: 'newer' };
    },
    (f) => {
      f.workspace.settingsRevision++;
    },
    (f) => {
      f.studio.selection.delete('page-1');
      f.studio.selection.add('page-2');
    },
  ]) {
    const f = fixture(),
      gate = deferred();
    f.workspace.active.config.scope = 'selection';
    f.gates.push(gate);
    const start = f.workspace.transition({ type: 'start', step_id: 'work' });
    await turn();
    change(f);
    gate.resolve();
    await start;
    assert.equal(f.dispatched.length, 0);
    assert.equal(f.engine.output.kind, 'cancelled');
    assert.equal(f.workspace.active.undispatched.size, 0);
  }
});

test('an old queued callback cannot mutate a replacement engine', async () => {
  const f = fixture(),
    gate = deferred(),
    old = f.workspace.active;
  f.workspace.enqueueTransition(() => gate.promise);
  const late = f.workspace.transition({ type: 'poll' }, { run: old });
  const rejected = assert.rejects(late, { name: 'AbortError' });
  f.workspace.active = { ...old, id: 'replacement' };
  old.engine.free();
  gate.resolve();
  await rejected;
  assert.equal(f.engine.commands.length, 0);
});

test('manual tickets are queued and persist before the shared bridge executes a real edit', async () => {
  const f = fixture({ activity: 'editor.edit' }),
    gate = deferred();
  f.gates.push(gate);
  const bridge = createGuidanceBridge(f.studio, {}, {}, { observer: f.workspace });
  let edits = 0;
  const edit = bridge.wrap(() => {
    edits++;
    f.studio.document = { ...f.studio.document, modified: 'edited' };
  })({ type: 'pdf-object-delete' });
  assert.equal(f.engine.commands.length, 0, 'beginCommand does not bypass the transition queue');
  await turn();
  assert.equal(edits, 0);
  assert.equal(f.workspace.manualOperations.size, 1);
  gate.resolve();
  await edit;
  assert.equal(edits, 1);
  assert.equal(f.engine.output.kind, 'succeeded');
  assert.equal(f.engine.output.output.documentChanged, true);
  assert.equal(f.workspace.manualOperations.size, 0);
});

test('browsing the workflow library does not detach the active run from ordinary manual tools', async () => {
  const f = fixture({ activity: 'editor.edit' });
  f.workspace.library = true;
  const bridge = createGuidanceBridge(f.studio, {}, {}, { observer: f.workspace });
  await bridge.wrap(() => {
    f.studio.document = { ...f.studio.document, modified: 'edited-from-document-navigation' };
  })({ type: 'pdf-object-text' });
  assert.equal(f.engine.output.kind, 'succeeded');
  assert.equal(f.engine.output.output.documentChanged, true);
  assert.equal(f.workspace.manualOperations.size, 0);
  assert.equal(f.workspace.library, false, 'manual continuation releases the library payload');
});

test('a deferred project import keeps its original ticket through pause and unlock', async () => {
  const f = fixture({ activity: 'editor.command' }),
    batch = pendingImport();
  f.workspace.active.definition.steps[0].operation.input.guideId = 'projects/project-import';
  const bridge = createGuidanceBridge(f.studio, {}, {}, { observer: f.workspace });
  const work = bridge.wrap(() => f.studio.run('Importing', async () => batch.handle))({
    type: 'project-import',
  });
  await turn();
  const ticket = f.engine.ticket;
  assert.equal(f.studio.busy, false);
  assert.equal(f.engine.stepStatus, 'running');
  assert.equal(f.engine.output, undefined);
  await f.workspace.control({ action: 'pause', runId: 'run-1' });
  assert.equal(batch.cancellations, 0);
  f.studio.document = { ...f.studio.document, id: 'unlocked-document' };
  batch.resolve({ documentId: 'unlocked-document', importedFiles: 1 });
  await work;
  assert.equal(f.engine.output.kind, 'succeeded');
  assert.equal(f.engine.commands.at(-1).ticket, ticket);
  assert.equal(f.workspace.active.documentId, 'unlocked-document');
  assert.equal(f.workspace.active.originDocumentId, 'source');
  assert.equal(f.workspace.manualOperations.size, 0);
});

test('cancelling a workflow cancels only its registered pending import and settles the ticket', async () => {
  const f = fixture({ activity: 'editor.command' }),
    batch = pendingImport(),
    unrelated = pendingImport();
  f.workspace.active.definition.steps[0].operation.input.guideId = 'projects/project-import';
  const bridge = createGuidanceBridge(f.studio, {}, {}, { observer: f.workspace });
  const work = bridge.wrap(() => batch.handle)({ type: 'project-import' });
  const rejected = assert.rejects(work, { name: 'AbortError' });
  await turn();
  await f.workspace.control({ action: 'cancel', runId: 'run-1' });
  await rejected;
  assert.equal(batch.cancellations, 1);
  assert.equal(unrelated.cancellations, 0);
  assert.equal(f.engine.output.kind, 'cancelled');
  assert.equal(f.engine.status, 'cancelled');
  assert.equal(f.workspace.manualOperations.size, 0);
  unrelated.handle.cancel();
});

test('cancel requested before a deferred import registers also cancels its eventual batch', async () => {
  const f = fixture({ activity: 'editor.command' }),
    preparing = deferred(),
    batch = pendingImport();
  f.workspace.active.definition.steps[0].operation.input.guideId = 'projects/project-import';
  const bridge = createGuidanceBridge(f.studio, {}, {}, { observer: f.workspace });
  const work = bridge.wrap(() => preparing.promise)({ type: 'project-import' });
  const rejected = assert.rejects(work, { name: 'AbortError' });
  await turn();
  await f.workspace.control({ action: 'cancel', runId: 'run-1' });
  preparing.resolve(batch.handle);
  await rejected;
  assert.equal(batch.cancellations, 1);
  assert.equal(f.engine.output.kind, 'cancelled');
  assert.equal(f.workspace.manualOperations.size, 0);
});

test('cancelling a partially committed import retains its document and requires result review', async () => {
  const f = fixture({ activity: 'editor.command' }),
    batch = pendingImport();
  f.workspace.active.definition.steps[0].operation.input.guideId = 'projects/project-import';
  const bridge = createGuidanceBridge(f.studio, {}, {}, { observer: f.workspace });
  const work = bridge.wrap(() => {
    f.studio.document = { ...f.studio.document, id: 'partially-imported' };
    return batch.handle;
  })({ type: 'project-import' });
  const rejected = assert.rejects(work, { name: 'AbortError' });
  await turn();
  await f.workspace.control({ action: 'cancel', runId: 'run-1' });
  await rejected;
  assert.equal(f.studio.document.id, 'partially-imported');
  assert.equal(f.engine.output.kind, 'failed');
  assert.equal(f.engine.output.uncertain, true);
  assert.match(f.engine.output.message, /already imported are retained/);
  assert.equal(f.workspace.manualOperations.size, 0);
});

test('a deferred receipt cannot rebind the workflow to a different active document', async () => {
  for (const changeDuringFlush of [false, true]) {
    const f = fixture({ activity: 'editor.command' }),
      batch = pendingImport(),
      flush = deferred();
    f.workspace.active.definition.steps[0].operation.input.guideId = 'projects/project-import';
    const bridge = createGuidanceBridge(f.studio, {}, {}, { observer: f.workspace });
    const work = bridge.wrap(() => batch.handle)({ type: 'project-import' });
    await turn();
    f.studio.document = { ...f.studio.document, id: 'unlocked-document' };
    if (changeDuringFlush) f.studio.projectLibrary.flush = () => flush.promise;
    else f.studio.document = { ...f.studio.document, id: 'another-project' };
    batch.resolve({ documentId: 'unlocked-document', importedFiles: 1 });
    if (changeDuringFlush) {
      await turn();
      f.studio.document = { ...f.studio.document, id: 'another-project' };
      flush.resolve();
    }
    await work;
    assert.equal(f.engine.output.kind, 'failed');
    assert.equal(f.engine.output.uncertain, true);
    assert.equal(f.workspace.active.documentId, 'source');
    assert.equal(f.workspace.manualOperations.size, 0);
  }
});

test('leaving the native library releases discovery data without stopping the current run', async () => {
  const f = fixture({ activity: 'editor.edit' });
  const run = f.workspace.active;
  f.workspace.library = true;
  await f.workspace.handle({ type: 'workflow', action: 'background' });
  assert.equal(f.workspace.library, false);
  assert.equal(f.workspace.active, run);
  assert.deepEqual(f.engine.commands, []);
  assert.equal(f.engine.freed, false);
});

test('a manual operation cancelled before its flush creates no ticket and no false success', async () => {
  const f = fixture({ activity: 'editor.edit' }),
    flush = deferred();
  f.studio.projectLibrary.flush = () => flush.promise;
  const operation = f.workspace.beginCommand({ type: 'pdf-object-delete' });
  await turn();
  const finish = f.workspace.finishCommand(operation, 'cancelled');
  flush.resolve();
  await finish;
  assert.equal(f.engine.commands.length, 0);
  assert.equal(f.workspace.manualOperations.size, 0);
  assert.equal(operation.effect, null);
});

test('manual dispatch revalidates the page after the durable ticket was saved', async () => {
  const f = fixture({ activity: 'editor.edit' }),
    gate = deferred();
  f.gates.push(gate);
  const bridge = createGuidanceBridge(f.studio, {}, {}, { observer: f.workspace });
  let edits = 0;
  const edit = bridge.wrap(() => {
    edits++;
  })({ type: 'pdf-object-delete' });
  const rejected = assert.rejects(edit, { name: 'AbortError' });
  await turn();
  f.studio.selectedId = 'page-2';
  gate.resolve();
  await rejected;
  assert.equal(edits, 0);
  assert.equal(f.engine.output.kind, 'cancelled');
  assert.equal(f.workspace.manualOperations.size, 0);
});

test('a failed manual start journal never invokes the edit and settles its unexecuted ticket', async () => {
  const f = fixture({ activity: 'editor.edit' }),
    gate = deferred();
  f.gates.push(gate);
  const bridge = createGuidanceBridge(f.studio, {}, {}, { observer: f.workspace });
  let edits = 0;
  const edit = bridge.wrap(() => {
    edits++;
  })({ type: 'pdf-object-delete' });
  const rejected = assert.rejects(edit, /quota/);
  await turn();
  gate.reject(new Error('quota'));
  await rejected;
  assert.equal(edits, 0);
  assert.equal(f.engine.output.kind, 'cancelled');
  assert.equal(f.workspace.manualOperations.size, 0);
  assert.equal(f.workspace.active.undispatched.size, 0);
});

test('clicking an edit tool without an actual document mutation cannot complete the step', async () => {
  const f = fixture({ activity: 'editor.edit' });
  const bridge = createGuidanceBridge(f.studio, {}, {}, { observer: f.workspace });
  await bridge.wrap(() => {})({ type: 'pdf-object-delete' });
  assert.equal(f.engine.output.kind, 'failed');
  assert.match(f.engine.output.message, /No document change/);
});

test('a manual edit that commits while cancellation is pending keeps its successful receipt', async () => {
  const f = fixture({ activity: 'editor.edit' }),
    finish = deferred();
  const bridge = createGuidanceBridge(f.studio, {}, {}, { observer: f.workspace });
  const edit = bridge.wrap(async () => {
    await finish.promise;
    f.studio.document = { ...f.studio.document, modified: 'committed' };
  })({ type: 'pdf-object-delete' });
  await turn();
  await f.workspace.control({ action: 'cancel', runId: 'run-1' });
  assert.equal(f.engine.status, 'cancelling');
  finish.resolve();
  await edit;
  assert.equal(f.engine.output.kind, 'succeeded');
  assert.equal(f.writes.at(-1).checkpoint.output.kind, 'succeeded');
  assert.equal(f.workspace.manualOperations.size, 0);
});

test('cancel aborts an executing worker immediately while persistence is still pending', async () => {
  const f = fixture({ realLaunch: true });
  await f.workspace.transition({ type: 'start', step_id: 'work' });
  const state = f.workspace.effects.get(f.engine.ticket);
  assert.ok(state);
  const gate = deferred();
  f.gates.push(gate);
  const pause = f.workspace.control({ action: 'pause', runId: 'run-1' });
  await turn();
  const cancel = f.workspace.control({ action: 'cancel', runId: 'run-1' });
  assert.equal(state.abort.signal.aborted, true);
  gate.resolve();
  await Promise.all([pause, cancel, state.promise]);
  assert.equal(f.workspace.effects.size, 0);
  assert.equal(f.engine.output.kind, 'cancelled');
});

test('project identifiers survive a document flush failure after atomic batch creation', async () => {
  const f = fixture({ activity: 'batch.create', realLaunch: true });
  const outputs = [{ id: 'new-project', title: 'Saved output', pageCount: 2 }];
  f.studio.scanBatch.createProjects = async () => ({ outputs });
  f.studio.projectLibrary.flush = async () => {
    throw new Error('Source flush failed');
  };
  await f.workspace.transition({ type: 'start', step_id: 'work' });
  const state = f.workspace.effects.get(f.engine.ticket);
  await state.promise;
  assert.deepEqual(f.workspace.active.results, outputs);
  assert.equal(f.engine.output.kind, 'failed');
  assert.equal(f.engine.output.uncertain, true);
  assert.deepEqual(f.writes.at(-1).results, outputs);
});

test('invalid new definitions and restored checkpoints leave the active engine alive', async () => {
  const f = fixture(),
    original = f.workspace.active;
  f.workspace.runtime.StudioWorkflowEngine = class {
    constructor() {
      throw new Error('Invalid definition');
    }
  };
  await assert.rejects(f.workspace.start('scan-batch'), /Invalid definition/);
  assert.equal(f.workspace.active, original);
  assert.equal(f.engine.freed, false);
  assert.equal(f.workspace.switching, false);
  f.workspace.runtime.StudioWorkflowEngine = RecordingEngine;
  f.store.saved.set('bad-run', {
    version: 1,
    id: 'bad-run',
    documentId: 'source',
    title: 'Saved task',
    templateId: 'scan-batch',
    definition: definitionFor(resolveWorkflow('scan-batch'), clone(DEFAULT_WORKFLOW_CONFIG)),
    checkpoint: { run_id: 'bad-run', reject: true },
  });
  await assert.rejects(f.workspace.restore('bad-run'), /Invalid saved checkpoint/);
  assert.equal(f.workspace.active, original);
  assert.equal(f.engine.freed, false);
});

test('a staged replacement is discarded if the source changes while its flush is pending', async () => {
  const f = fixture(),
    flush = deferred(),
    engines = [];
  f.workspace.runtime.StudioWorkflowEngine = class extends RecordingEngine {
    constructor(...args) {
      super(...args);
      engines.push(this);
    }
  };
  f.studio.projectLibrary.flush = () => flush.promise;
  const start = f.workspace.start('scan-batch');
  const rejected = assert.rejects(start, { name: 'AbortError' });
  await turn();
  f.studio.document = { ...f.studio.document, id: 'another-document' };
  flush.resolve();
  await rejected;
  assert.equal(f.workspace.active.engine, f.engine);
  assert.equal(f.engine.freed, false);
  assert.equal(engines.length, 1);
  assert.equal(engines[0].freed, true);
});

test('pending modeless manual tickets prevent switching and freeing their engine', async () => {
  const f = fixture({ activity: 'editor.edit' });
  const operation = f.workspace.beginCommand({ type: 'pdf-object-delete' });
  await operation.ready;
  await assert.rejects(f.workspace.start('scan-batch'), /Finish or cancel/);
  assert.equal(f.engine.freed, false);
  await f.workspace.finishCommand(operation, 'cancelled');
  assert.equal(f.workspace.manualOperations.size, 0);
});

test('manual editing templates do not construct batch plans', () => {
  const f = fixture();
  for (const id of ['edit-document', 'review-document', 'publish-document']) {
    f.workspace.active.definition = definitionFor(
      resolveWorkflow(id),
      clone(DEFAULT_WORKFLOW_CONFIG),
    );
    assert.equal(f.workspace.isBatch(), false, id);
  }
  f.workspace.active.definition = definitionFor(
    resolveWorkflow('scan-batch'),
    clone(DEFAULT_WORKFLOW_CONFIG),
  );
  assert.equal(f.workspace.isBatch(), true);
});

test('area guide aliases resolve to canonical action workflow identities', async () => {
  const f = fixture({ activity: 'editor.edit' });
  const canonical = resolveWorkflow('tool:pages').id;
  await f.workspace.start('tool:pages');
  assert.equal(f.workspace.active.templateId, canonical);
  assert.equal(f.workspace.active.baseTemplateId, canonical);
  assert.equal(f.workspace.active.template.id, canonical);
});

test('finished batch runs do not replan or rescan pages during later manual edits', () => {
  const f = fixture();
  f.workspace.ensurePlan = WorkflowWorkspace.prototype.ensurePlan;
  f.workspace.active.definition = definitionFor(
    resolveWorkflow('scan-batch'),
    clone(DEFAULT_WORKFLOW_CONFIG),
  );
  f.studio.scanBatch.preview = () => assert.fail('a finished run must not rebuild its batch plan');
  f.studio.scanBatch.review = () => assert.fail('a finished run must not rescan quality findings');
  for (const status of ['completed', 'cancelled']) {
    f.workspace.active.lastStatus = status;
    for (let revision = 0; revision < 20; revision++) {
      f.studio.document = { ...f.studio.document, modified: `manual-edit-${revision}` };
      assert.equal(f.workspace.ensurePlan(), true);
      assert.deepEqual(f.workspace.batchView().documents, []);
    }
  }
  f.workspace.active.lastStatus = 'running';
  f.workspace.active.outputReviewAllowed = true;
  assert.equal(f.workspace.ensurePlan(), true);
  assert.deepEqual(f.workspace.batchView().pages, []);
});

test('output review scope checks reuse step metadata without reading full checkpoints', () => {
  const f = fixture();
  const run = f.workspace.active;
  run.results = [{ id: 'output-1' }];
  f.workspace.rememberSnapshot(run, {
    status: 'running',
    steps: [
      { id: 'work', status: 'succeeded' },
      { id: 'review', status: 'ready' },
    ],
  });
  f.studio.document = { ...f.studio.document, id: 'output-1' };
  for (let index = 0; index < 100; index++) assert.equal(f.workspace.scopeMatches(), true);
  assert.equal(f.engine.checkpointReads, 0);
  f.workspace.rememberSnapshot(run, {
    status: 'running',
    steps: [
      { id: 'work', status: 'running' },
      { id: 'review', status: 'pending' },
    ],
  });
  assert.equal(f.workspace.scopeMatches(), false);
});

test('metadata configuration does not invalidate a large batch plan', async () => {
  const f = fixture();
  const cache = { key: ['large-plan'], valid: true };
  f.workspace.planCache = cache;
  const revision = f.workspace.configRevision;
  await f.workspace.configure('recipeName', 'My recurring scan workflow');
  assert.equal(f.workspace.configRevision, revision);
  assert.equal(f.workspace.planCache, cache);
  await f.workspace.configure('language', 'pol');
  assert.equal(f.workspace.configRevision, revision);
  assert.equal(f.workspace.planCache, cache);
  await f.workspace.configure('split', 'fixed');
  assert.equal(f.workspace.configRevision, revision + 1);
  assert.equal(f.workspace.planCache, null);
});

test('separator overrides are explicit, mutually exclusive, and absent from exported recipes', async () => {
  const f = fixture();
  f.workspace.active.config.steps = ['batch.analyze'];
  f.workspace.active.config.confirmedSeparatorIds = ['page-1'];
  await f.workspace.execute('unmark-separator');
  assert.deepEqual(f.workspace.active.config.contentPageIds, ['page-1']);
  assert.deepEqual(f.workspace.active.config.separatorIds, []);
  assert.deepEqual(f.workspace.active.config.confirmedSeparatorIds, []);
  await f.workspace.execute('mark-separator');
  assert.deepEqual(f.workspace.active.config.contentPageIds, []);
  assert.deepEqual(f.workspace.active.config.separatorIds, ['page-1']);
  const exported = f.workspace.recipe();
  for (const key of ['separatorIds', 'contentPageIds', 'confirmedSeparatorIds'])
    assert.equal(Object.hasOwn(exported.config, key), false, key);
  await assert.rejects(
    f.workspace.configure('contentPageIds', ['page-2']),
    /Unknown workflow setting/,
  );
});

test('starting the next capture document preserves the active camera and creates a new group', async () => {
  const f = fixture();
  f.studio.cameraOpen = true;
  f.studio.captureBatchId = 'previous-group';
  await f.workspace.execute('capture-next-document');
  assert.equal(f.studio.cameraOpen, true);
  assert.notEqual(f.studio.captureBatchId, 'previous-group');
  assert.equal(f.workspace.active.config.split, 'capture');
  assert.match(f.workspace.message, /starts a new document/);
  assert.equal(f.writes.at(-1).config.split, 'capture');
});

test('successful custom workspace tools rebind the document while preserving the original Rust scope', async () => {
  const f = fixture({ activity: 'editor.command' });
  f.workspace.active.definition.steps[0].operation.input = { guideId: 'open/project-new' };
  f.workspace.active.tasks = { earlier: { completed: { 'page-1': 'old-source' } } };
  f.workspace.active.config.separatorIds = ['page-1'];
  f.workspace.active.config.contentPageIds = ['page-2'];
  f.workspace.active.config.confirmedSeparatorIds = ['page-1'];
  f.workspace.active.results = [{ id: 'earlier-output', title: 'Earlier document', pageCount: 2 }];
  const bridge = createGuidanceBridge(f.studio, {}, {}, { observer: f.workspace });
  await bridge.wrap(() => {
    f.studio.document = { ...f.studio.document, id: 'next-document', modified: 'next-revision' };
  })({ type: 'project-new' });
  const run = f.workspace.active;
  assert.equal(f.engine.output.kind, 'succeeded');
  assert.equal(run.documentId, 'next-document');
  assert.equal(run.originDocumentId, 'source');
  assert.equal(f.engine.scope, 'document:source');
  assert.notEqual(run.planId, 'plan-1');
  assert.deepEqual(run.tasks, {});
  assert.deepEqual(run.config.separatorIds, []);
  assert.deepEqual(run.config.contentPageIds, []);
  assert.deepEqual(run.config.confirmedSeparatorIds, []);
  assert.equal(run.results[0].id, 'earlier-output');
  assert.equal(f.writes.at(-1).documentId, 'next-document');
  assert.equal(f.writes.at(-1).originDocumentId, 'source');
  assert.equal(f.writes.at(-1).checkpoint.scope, 'document:source');
  await f.workspace.restore('run-1');
  assert.equal(f.workspace.active.documentId, 'next-document');
  assert.equal(f.workspace.active.originDocumentId, 'source');
  assert.equal(f.workspace.active.engine.scope, 'document:source');
});

test('a regular edit cannot silently rebind a workflow to a replacement document', async () => {
  const f = fixture({ activity: 'editor.edit' });
  const bridge = createGuidanceBridge(f.studio, {}, {}, { observer: f.workspace });
  await bridge.wrap(() => {
    f.studio.document = { ...f.studio.document, id: 'unrelated-document' };
  })({ type: 'pdf-object-delete' });
  assert.equal(f.engine.output.kind, 'failed');
  assert.equal(f.engine.output.uncertain, true);
  assert.equal(f.workspace.active.documentId, 'source');
});

test('a failed workspace operation cannot authorize a new document binding', async () => {
  const f = fixture({ activity: 'editor.command' });
  f.workspace.active.definition.steps[0].operation.input = { guideId: 'open/project-new' };
  const bridge = createGuidanceBridge(f.studio, {}, {}, { observer: f.workspace });
  await assert.rejects(
    bridge.wrap(() => {
      f.studio.document = { ...f.studio.document, id: 'incomplete-document' };
      throw new Error('Project write failed');
    })({ type: 'project-new' }),
    /Project write failed/,
  );
  assert.equal(f.engine.output.kind, 'failed');
  assert.equal(f.engine.output.uncertain, true);
  assert.equal(f.workspace.active.documentId, 'source');
});

test('later batch outputs retain earlier projects and deduplicate reconciled project IDs', async () => {
  const f = fixture({ activity: 'batch.create', realLaunch: true });
  f.workspace.active.results = [
    { id: 'prior-project', title: 'Earlier output', pageCount: 2 },
    { id: 'current-project', title: 'Recovered output', pageCount: 1 },
  ];
  f.studio.scanBatch.createProjects = async () => ({
    outputs: [{ id: 'current-project', title: 'Committed output', pageCount: 2 }],
  });
  await f.workspace.transition({ type: 'start', step_id: 'work' });
  await f.workspace.effects.get(f.engine.ticket).promise;
  assert.deepEqual(
    f.workspace.active.results.map((item) => item.id),
    ['prior-project', 'current-project'],
  );
  assert.equal(f.workspace.active.results[1].title, 'Committed output');
  assert.equal(f.engine.output.output.documentCount, 1);
  assert.equal(Object.hasOwn(f.engine.output.output, 'outputs'), false);
});

test('the total output ledger is bounded before a later creation step can commit projects', async () => {
  const f = fixture({ activity: 'batch.create' });
  f.workspace.active.results = Array.from({ length: 1000 }, (_, index) => ({
    id: `existing-${index}`,
  }));
  f.studio.scanBatch.plan = { outputs: [{ id: 'one-more-project' }] };
  await f.workspace.transition({ type: 'start', step_id: 'work' });
  assert.equal(f.dispatched.length, 0);
  assert.equal(f.engine.output.kind, 'failed');
  assert.match(f.engine.output.message, /1,000 output/);
  assert.equal(f.workspace.active.results.length, 1000);
});

test('bounded preview rows identify output boundaries and separator decisions explicitly', () => {
  const f = fixture({ activity: 'batch.create' });
  f.workspace.active.config.separatorIds = ['page-1'];
  f.workspace.active.config.confirmedSeparatorIds = ['page-1'];
  f.workspace.active.config.contentPageIds = ['page-2'];
  f.studio.scanBatch.review = () => ({ findings: [], flaggedCount: 0 });
  f.studio.scanBatch.plan = {
    pageCount: 2,
    separatorPageIds: ['page-1'],
    excludedPageIds: [],
    issues: [],
    outputs: [{ id: 'output', title: 'Document 001', pageIds: ['page-1', 'page-2'], pageCount: 2 }],
  };
  const view = f.workspace.batchView();
  assert.equal(view.documents[0].message, 'First scan → Last scan');
  assert.deepEqual(view.pages[0].issues, ['Confirmed separator']);
  assert.deepEqual(view.pages[1].issues, ['Keep as document content']);
  f.workspace.active.definition.steps[0].operation.key = 'batch.ocr';
  assert.deepEqual(f.workspace.batchView().documents, []);
  assert.match(f.workspace.batchView().summary, /^2 selected pages/);
});

test('paused and stopped workflows leave ordinary manual command dispatch available', async () => {
  const f = fixture({ activity: 'editor.edit' });
  const bridge = createGuidanceBridge(f.studio, {}, {}, { observer: f.workspace });
  let edits = 0;
  f.workspace.active.pauseRequested = true;
  await bridge.wrap(() => {
    edits++;
  })({ type: 'pdf-object-delete' });
  f.workspace.active.pauseRequested = false;
  f.workspace.active.stopRequested = true;
  await bridge.wrap(() => {
    edits++;
  })({ type: 'pdf-object-delete' });
  assert.equal(edits, 2);
  assert.equal(f.engine.commands.length, 0);
  assert.equal(f.workspace.manualOperations.size, 0);
});
