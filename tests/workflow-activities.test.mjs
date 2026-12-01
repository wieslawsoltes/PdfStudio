import test from 'node:test';
import assert from 'node:assert/strict';
import { unzipSync, strFromU8 } from 'fflate';
import { newDocument, newPage } from '../web/lib/model.js';
import {
  executeWorkflowActivity,
  exportWorkflowOutputs,
  workflowPageIds,
} from '../web/lib/workflow-activities.js';

const text = (value) => ({
  words: [{ text: value, confidence: 99, x: 0.1, y: 0.1, width: 0.2, height: 0.05 }],
  text: value,
});

function fixture(count = 17) {
  const document = newDocument();
  document.title = 'Workflow source';
  document.pages = Array.from({ length: count }, (_value, n) =>
    newPage(`original-${n}`, `Page ${n + 1}`, 30, 40),
  );
  let active = 0;
  const studio = {
    document,
    selection: new Set(),
    calls: [],
    loads: [],
    events: [],
    maxActive: 0,
    changes: 0,
    flushes: 0,
    durable: structuredClone(document),
    change(label, action, options) {
      assert.equal(label, 'Recognize batch text');
      assert.equal(options.structural, true);
      assert.equal(options.render, false);
      assert.deepEqual(options.invalidatedPageIds, []);
      const next = { ...this.document, export: { ...this.document.export } };
      action(next);
      this.document = next;
      this.changes++;
      this.events.push('commit');
      return true;
    },
    async processed(page) {
      this.loads.push(page.id);
      return { width: 1, height: 1, pixels: new Uint8Array(4) };
    },
  };
  studio.projectLibrary = {
    async flush(options) {
      assert.equal(options.duringOperation, true);
      studio.flushes++;
      studio.durable = structuredClone(studio.document);
      studio.events.push('flush');
    },
  };
  studio.ocrEngine = {
    async recognizeSource(key, load, language, { signal }) {
      assert.equal(signal.aborted, false);
      active++;
      studio.maxActive = Math.max(studio.maxActive, active);
      studio.calls.push({ key, language });
      try {
        await load({ signal });
        return text(`Recognized ${JSON.parse(key).sourceId}`);
      } finally {
        active--;
      }
    },
  };
  const controller = new AbortController();
  const context = {
    config: { scope: 'all', language: 'eng' },
    signal: controller.signal,
    task: {},
    progress() {},
    async beforePage() {},
    async saveProgress() {
      for (const id of Object.keys(context.task.completed || {}))
        assert.ok(studio.durable.pages.find((page) => page.id === id)?.ocrText);
      studio.events.push('receipt');
    },
  };
  return { studio, context, controller };
}
const recognize = (studio, context) =>
  executeWorkflowActivity(studio, { activity: 'batch.ocr' }, context);

test('batch OCR is sequential, indexes input pages and persists one chunk per eight pages', async () => {
  const { studio, context } = fixture(17);
  const source = studio.document;
  const result = await recognize(studio, context);
  assert.equal(studio.maxActive, 1);
  assert.equal(studio.calls.length, 17);
  assert.equal(studio.loads.length, 17);
  assert.equal(studio.changes, 3);
  assert.equal(studio.flushes, 3);
  assert.deepEqual(studio.events.slice(0, 3), ['commit', 'flush', 'receipt']);
  assert.equal(result.recognized, 17);
  assert.equal(result.newlyRecognized, 17);
  assert.equal(result.words, 17);
  assert.equal(Object.keys(context.task.completed).length, 17);
  assert.ok(
    Object.values(context.task.completed).every(
      (receipt) => /^[0-9a-f]{64}$/.test(receipt.input) && /^[0-9a-f]{64}$/.test(receipt.output),
    ),
  );
  assert.ok(source.pages.every((page) => page.ocr.length === 0));
});

test('resume verifies persisted text and skips completed pages without rendering or OCR', async () => {
  const { studio, context } = fixture(9);
  await recognize(studio, context);
  studio.calls = [];
  studio.loads = [];
  studio.changes = studio.flushes = 0;
  const result = await recognize(studio, context);
  assert.equal(studio.calls.length, 0);
  assert.equal(studio.loads.length, 0);
  assert.equal(studio.changes, 0);
  assert.equal(studio.flushes, 0);
  assert.equal(result.recognized, 9);
  assert.equal(result.newlyRecognized, 0);
  assert.equal(result.words, 9);
});

test('cancellation discards the in-flight page and durably retains previously completed pages', async () => {
  const { studio, context, controller } = fixture(5);
  const normal = studio.ocrEngine.recognizeSource.bind(studio.ocrEngine);
  studio.ocrEngine.recognizeSource = async (...args) => {
    const result = await normal(...args);
    if (studio.calls.length === 3) controller.abort();
    return result;
  };
  await assert.rejects(recognize(studio, context), { name: 'AbortError' });
  assert.equal(studio.calls.length, 3);
  assert.deepEqual(
    studio.durable.pages.map((page) => page.ocr.length),
    [1, 1, 0, 0, 0],
  );
  assert.equal(Object.keys(context.task.completed).length, 2);
  studio.ocrEngine.recognizeSource = normal;
  studio.calls = [];
  studio.loads = [];
  context.signal = new AbortController().signal;
  const resumed = await recognize(studio, context);
  assert.equal(studio.calls.length, 3);
  assert.equal(resumed.recognized, 5);
});

test('a failed OCR page preserves earlier completed work and leaves the failed page retryable', async () => {
  const { studio, context } = fixture(4);
  const normal = studio.ocrEngine.recognizeSource.bind(studio.ocrEngine);
  let requests = 0;
  studio.ocrEngine.recognizeSource = (...args) => {
    if (++requests === 3) throw new Error('Recognition worker failed');
    return normal(...args);
  };
  await assert.rejects(recognize(studio, context), /worker failed/);
  assert.equal(studio.flushes, 1);
  assert.equal(Object.keys(context.task.completed).length, 2);
  assert.deepEqual(
    studio.document.pages.map((page) => page.ocr.length),
    [1, 1, 0, 0],
  );
});

test('source changes during recognition invalidate staged results without mutating the replacement document', async () => {
  const { studio, context } = fixture(3);
  context.beforePage = ({ index }) => {
    if (index === 1)
      studio.document = {
        ...studio.document,
        pages: studio.document.pages.map((page, n) =>
          n === 0 ? { ...page, cropAspect: 'a4' } : page,
        ),
      };
  };
  await assert.rejects(recognize(studio, context), /document changed/);
  assert.equal(studio.changes, 0);
  assert.equal(studio.flushes, 0);
  assert.equal(studio.document.pages[0].cropAspect, 'a4');
  assert.ok(studio.document.pages.every((page) => page.ocr.length === 0));
});

test('a page changed while the worker is running cannot receive the old OCR result', async () => {
  const { studio, context } = fixture(1);
  studio.ocrEngine.recognizeSource = async () => {
    studio.document = {
      ...studio.document,
      pages: studio.document.pages.map((page) => ({ ...page, sourceId: 'replacement' })),
    };
    return text('Old source content');
  };
  await assert.rejects(recognize(studio, context), /document changed/);
  assert.equal(studio.document.pages[0].sourceId, 'replacement');
  assert.equal(studio.document.pages[0].ocr.length, 0);
});

test('clearing or editing a recognized text layer invalidates only its persisted receipt', async () => {
  const { studio, context } = fixture(3);
  await recognize(studio, context);
  studio.calls = [];
  studio.document = {
    ...studio.document,
    pages: studio.document.pages.map((page, n) =>
      n === 1 ? { ...page, ocr: [], ocrText: '' } : page,
    ),
  };
  const result = await recognize(studio, context);
  assert.equal(studio.calls.length, 1);
  assert.equal(JSON.parse(studio.calls[0].key).sourceId, 'original-1');
  assert.equal(result.newlyRecognized, 1);
});

test('crop aspect and language changes invalidate OCR input receipts and cache keys', async () => {
  const { studio, context } = fixture(2);
  await recognize(studio, context);
  studio.calls = [];
  studio.document = {
    ...studio.document,
    pages: studio.document.pages.map((page, n) => (n === 0 ? { ...page, cropAspect: 'a4' } : page)),
  };
  await recognize(studio, context);
  assert.equal(studio.calls.length, 1);
  assert.equal(JSON.parse(studio.calls[0].key).cropAspect, 'a4');
  studio.calls = [];
  context.config.language = 'pol';
  await recognize(studio, context);
  assert.equal(studio.calls.length, 2);
  assert.ok(studio.calls.every((call) => call.language === 'pol'));
});

test('redacted pages are skipped and never counted as completed text recognition', async () => {
  const { studio, context } = fixture(3);
  const redacted = studio.document.pages[1];
  redacted.annotations.push({
    id: 'redaction',
    kind: 'redact',
    x: 0.1,
    y: 0.1,
    width: 0.2,
    height: 0.2,
  });
  context.task.completed = { [redacted.id]: 'legacy-completion' };
  const result = await recognize(studio, context);
  assert.equal(studio.calls.length, 2);
  assert.equal(result.skipped, 1);
  assert.equal(result.recognized, 2);
  assert.deepEqual(context.task.skipped, [redacted.id]);
  assert.equal(context.task.completed[redacted.id], undefined);
  assert.equal(studio.document.pages[1], redacted);
});

test('persistence failure does not certify text receipts and retry can save the retained text', async () => {
  const { studio, context } = fixture(2);
  const flush = studio.projectLibrary.flush;
  studio.projectLibrary.flush = async () => {
    throw new Error('Quota exceeded');
  };
  await assert.rejects(recognize(studio, context), /Quota exceeded/);
  assert.equal(Object.keys(context.task.completed).length, 0);
  assert.equal(studio.document.pages[0].ocr.length, 1);
  studio.projectLibrary.flush = flush;
  await recognize(studio, context);
  assert.equal(Object.keys(context.task.completed).length, 2);
});

test('pause guard can persist completed staged pages before waiting', async () => {
  const { studio, context } = fixture(3);
  let observed = false;
  context.beforePage = async ({ index, checkpoint }) => {
    if (index === 1) {
      await checkpoint();
      assert.equal(studio.durable.pages[0].ocr.length, 1);
      assert.equal(Object.keys(context.task.completed).length, 1);
      observed = true;
    }
  };
  await recognize(studio, context);
  assert.equal(observed, true);
  assert.equal(studio.flushes, 2);
});

test('unsupported language and a stale page selection fail before OCR starts', async () => {
  const { studio, context } = fixture(3);
  context.config.language = '../custom-language';
  await assert.rejects(recognize(studio, context), /supported OCR language/);
  assert.equal(studio.calls.length, 0);
  studio.selection = new Set(['missing']);
  assert.throws(() => workflowPageIds(studio, { scope: 'selection' }), /selected pages changed/);
});

test('batch rotation shares untouched pages and commits selected geometry in one undoable revision', async () => {
  const { studio } = fixture(4),
    source = studio.document;
  studio.selection = new Set([source.pages[1].id, source.pages[3].id]);
  let commits = 0;
  studio.change = (label, action, options) => {
    assert.equal(label, 'Rotate workflow pages');
    assert.equal(options.structural, true);
    assert.deepEqual(options.invalidatedPageIds, [...studio.selection]);
    const next = { ...source };
    action(next);
    studio.document = next;
    commits++;
  };
  const result = await executeWorkflowActivity(
    studio,
    { activity: 'batch.rotate' },
    {
      config: { scope: 'selection', rotation: 90 },
      signal: new AbortController().signal,
    },
  );
  assert.equal(result.pages, 2);
  assert.equal(commits, 1);
  assert.equal(studio.document.pages[0], source.pages[0]);
  assert.equal(studio.document.pages[2], source.pages[2]);
  assert.notEqual(studio.document.pages[1], source.pages[1]);
  assert.equal(studio.document.pages[1].rotation, 90);
  assert.equal(source.pages[1].rotation, 0);
});

async function downloads(t) {
  const previous = {
    document: globalThis.document,
    create: URL.createObjectURL,
    revoke: URL.revokeObjectURL,
    setTimeout: globalThis.setTimeout,
  };
  const blobs = new Map(),
    saved = [];
  URL.createObjectURL = (blob) => {
    const url = `blob:test-${blobs.size}`;
    blobs.set(url, blob);
    return url;
  };
  URL.revokeObjectURL = (url) => blobs.delete(url);
  globalThis.setTimeout = (...args) => {
    const timer = previous.setTimeout(...args);
    if (args[1] === 60000) timer.unref();
    return timer;
  };
  globalThis.document = {
    body: { append() {} },
    createElement(tag) {
      assert.equal(tag, 'a');
      return {
        click() {
          saved.push({ blob: blobs.get(this.href), name: this.download });
        },
        remove() {},
      };
    },
  };
  t.after(() => {
    globalThis.document = previous.document;
    URL.createObjectURL = previous.create;
    URL.revokeObjectURL = previous.revoke;
    globalThis.setTimeout = previous.setTimeout;
  });
  return saved;
}

test('batch ZIP export reads saved projects without activation and streams PDF blobs', async (t) => {
  const saved = await downloads(t),
    source = { id: 'current', title: 'Source' };
  const studio = {
    document: source,
    reads: [],
    assets: {
      async readProject(id) {
        studio.reads.push(id);
        return { id, title: 'Same' };
      },
    },
    async createPdf(selectedOnly, { sourceDocument }) {
      assert.equal(selectedOnly, false);
      assert.equal(studio.document, source);
      const blob = new Blob([`%PDF ${sourceDocument.id}`], { type: 'application/pdf' });
      blob.arrayBuffer = () => {
        throw new Error('Do not allocate a second whole PDF buffer');
      };
      return { blob, name: 'Same.pdf' };
    },
  };
  const result = await exportWorkflowOutputs(studio, [{ id: 'one' }, { id: 'two' }]);
  assert.equal(result.documents, 2);
  assert.equal(saved.length, 1);
  assert.equal(saved[0].name, 'Source-documents.zip');
  const entries = unzipSync(new Uint8Array(await saved[0].blob.arrayBuffer()));
  assert.deepEqual(Object.keys(entries), ['Same.pdf', 'Same-2.pdf']);
  assert.equal(strFromU8(entries['Same.pdf']), '%PDF one');
  assert.equal(strFromU8(entries['Same-2.pdf']), '%PDF two');
  assert.equal(studio.document, source);
});

test('cancelled batch export never requests a partial ZIP download', async (t) => {
  const saved = await downloads(t),
    abort = new AbortController();
  let generated = 0;
  const studio = {
    document: { title: 'Source' },
    assets: {
      async readProject(id) {
        return { id, title: id };
      },
    },
    async createPdf() {
      generated++;
      return { blob: new Blob(['%PDF']), name: 'Page.pdf' };
    },
  };
  await assert.rejects(
    exportWorkflowOutputs(studio, [{ id: 'one' }, { id: 'two' }], {
      signal: abort.signal,
      onProgress(completed) {
        if (completed === 1) abort.abort();
      },
    }),
    { name: 'AbortError' },
  );
  assert.equal(generated, 1);
  assert.equal(saved.length, 0);
});

test('oversized or duplicate exports fail before reading a whole oversized blob', async (t) => {
  const saved = await downloads(t);
  let readStream = false;
  const blob = new Blob(['small']);
  Object.defineProperty(blob, 'size', { value: 512 * 1024 * 1024 + 1 });
  blob.stream = () => {
    readStream = true;
    throw new Error('Must not stream');
  };
  const studio = {
    document: { title: 'Source' },
    assets: {
      async readProject(id) {
        return { id, title: id };
      },
    },
    async createPdf() {
      return { blob, name: 'Large.pdf' };
    },
  };
  await assert.rejects(exportWorkflowOutputs(studio, [{ id: 'one' }]), /exceeds 512 MB/);
  await assert.rejects(
    exportWorkflowOutputs(studio, [{ id: 'one' }, { id: 'one' }]),
    /Create documents/,
  );
  assert.equal(readStream, false);
  assert.equal(saved.length, 0);
});
