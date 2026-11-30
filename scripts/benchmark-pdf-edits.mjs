#!/usr/bin/env node
/**
 * Actual Wasm/worker edit benchmark, excluding browser rendering and IndexedDB.
 *
 * node scripts/benchmark-pdf-edits.mjs --iterations 5 --pages 1,100,500
 *
 * Requires the current dist/engine build and the baseline engine extracted to
 * tmp/perf-baseline/dist/engine (override with --engine / --baseline-engine).
 * --baseline-only or --cached-only can run while the other build is unavailable.
 * --baseline-cached compares a baseline that already retains parsed sessions;
 * --incremental measures current delta checkpoints and font-configuration reuse.
 * The baseline worker and all its relative modules come from its exact Git tree.
 * Timings are observations, not test thresholds. Every saved result is opened
 * independently with PDF.js; both variants receive the same generated fixture.
 */
import assert from 'node:assert/strict';
import { readFile, writeFile, mkdtemp, mkdir, rm, symlink } from 'node:fs/promises';
import { dirname, join, resolve } from 'node:path';
import { tmpdir } from 'node:os';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { Worker, isMainThread, parentPort, workerData } from 'node:worker_threads';
import { PDFDocument, StandardFonts, rgb } from 'pdf-lib';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const reference = 'cf0d1ad234cb2f7d2c0b86594ddf66b5dfec797d';

const help = `Usage: node scripts/benchmark-pdf-edits.mjs [options]

  --pages 1,100,500          Generated document page counts
  --iterations 5            Edits per document and mode (1..100)
  --baseline-ref REF        Exact baseline commit (default: ${reference})
  --baseline-engine DIR     Frozen baseline engine (default: tmp/perf-baseline/dist/engine)
  --engine DIR              Current engine (default: PDF_STUDIO_ENGINE_DIR or dist/engine)
  --baseline-only           Run only the baseline
  --cached-only             Run only the current worker
  --baseline-cached         Baseline already caches parsed sessions; omit legacy refresh/reopens
  --incremental             Current worker uses delta-v1 and sends fonts only on initial load
  --out FILE                JSON report (default: tmp/performance/edit-benchmark.json)
  --help                    Show this help without running engines

The default retains the first-pass comparison: legacy baseline versus cached
current full checkpoints. Second-pass example, after rebuilding the current engine:

  node scripts/benchmark-pdf-edits.mjs --baseline-ref 56cad0a \\
    --baseline-engine /path/to/frozen-56cad/dist/engine \\
    --baseline-cached --incremental --pages 1,100,500 --iterations 5

Edit timing excludes independent PDF.js readback and complete-byte reconstruction
from append tails. Request byte metrics count submitted PDF/font payloads; they
do not measure browser IPC, rendering, asset loading, or IndexedDB persistence.
`;

async function extractBaseline(commit, temporary) {
  const directory = join(temporary, 'baseline'),
    archive = join(temporary, 'baseline-web.tar');
  await mkdir(directory);
  execFileSync('git', ['archive', '--format=tar', `--output=${archive}`, commit, 'web'], {
    cwd: root,
  });
  execFileSync('tar', ['-xf', archive, '-C', directory]);
  await rm(archive);
  // Preserve relative module resolution and ESM semantics without editing the
  // historical web files. Third-party package versions match the shared harness.
  await writeFile(join(directory, 'package.json'), '{"type":"module"}\n');
  await symlink(join(root, 'node_modules'), join(directory, 'node_modules'), 'dir');
  return join(directory, 'web');
}

async function optionalHash(file) {
  try {
    return createHash('sha256')
      .update(await readFile(file))
      .digest('hex');
  } catch (error) {
    if (error.code === 'ENOENT') return null;
    throw error;
  }
}

function statistics(samples) {
  const sorted = [...samples].sort((left, right) => left - right);
  const median = (values) =>
    (values[Math.floor((values.length - 1) / 2)] + values[Math.floor(values.length / 2)]) / 2;
  const steady = samples.slice(1).sort((left, right) => left - right);
  return {
    samplesMs: samples,
    firstMs: samples[0],
    medianMs: median(sorted),
    p95Ms: sorted[Math.min(sorted.length - 1, Math.ceil(sorted.length * 0.95) - 1)],
    steadyMedianMs: steady.length ? median(steady) : samples[0],
  };
}

function counters() {
  return { opens: 0, openMs: 0, calls: {}, methodMs: {} };
}

function subtract(current, before) {
  return {
    opens: current.opens - before.opens,
    openMs: current.openMs - before.openMs,
    calls: Object.fromEntries(
      Object.entries(current.calls).map(([name, value]) => [
        name,
        value - (before.calls[name] || 0),
      ]),
    ),
    methodMs: Object.fromEntries(
      Object.entries(current.methodMs).map(([name, value]) => [
        name,
        value - (before.methodMs[name] || 0),
      ]),
    ),
  };
}

async function fixture(pages) {
  const pdf = await PDFDocument.create();
  pdf.setCreationDate(new Date('2020-01-01T00:00:00Z'));
  pdf.setModificationDate(new Date('2020-01-01T00:00:00Z'));
  const face = await pdf.embedFont(StandardFonts.Helvetica);
  for (let index = 0; index < pages; index++) {
    const page = pdf.addPage([612, 792]);
    page.drawText(`Benchmark page ${index + 1} revision 0`, {
      x: 42,
      y: 740,
      size: 12,
      font: face,
    });
    for (let line = 1; line <= 16; line++)
      page.drawText(`Document text line ${line}: source objects must survive every edit.`, {
        x: 42,
        y: 720 - line * 24,
        size: 11,
        font: face,
      });
    page.drawRectangle({
      x: 42,
      y: 260,
      width: 300,
      height: 35,
      borderColor: rgb(0.2, 0.4, 0.6),
      borderWidth: 1,
    });
  }
  return new Uint8Array(await pdf.save());
}

async function workerRun() {
  const {
    mode,
    source,
    sourceRoot,
    engineDirectory,
    bytes,
    font,
    pages,
    iterations,
    baselineCached,
    incremental: requestedIncremental,
  } = workerData;
  const cached = mode === 'cached' || baselineCached,
    incremental = mode === 'cached' && requestedIncremental,
    fontConfigurationKey = `benchmark-font-${createHash('sha256').update(font).digest('hex')}`;
  const engineScript = pathToFileURL(join(engineDirectory, 'pdf_studio_wasm.js')).href;
  const engine = await import(engineScript);
  if (incremental)
    assert.equal(
      typeof engine.PdfEditorSession.prototype.saveCheckpointDelta,
      'function',
      '--incremental requires a rebuilt engine with saveCheckpointDelta; refusing a full-save fallback',
    );
  engine.initSync({ module: await readFile(join(engineDirectory, 'pdf_studio_wasm_bg.wasm')) });
  const pdfjs = await import('pdfjs-dist/legacy/build/pdf.mjs');
  const temporary = await mkdtemp(join(tmpdir(), 'pdf-studio-edit-benchmark-'));
  const metrics = (globalThis.__pdfEditMetrics = counters());
  const replies = new Map();
  const workerScope = {
    postMessage(message, transfer = []) {
      // Exercise the production transfer boundary instead of leaving worker output
      // attached to its sender, which could hide an immutable snapshot alias.
      replies.set(message.id, structuredClone(message, { transfer }));
    },
  };
  globalThis.__pdfEditWorkerScope = workerScope;
  const instrumentation = `
class PdfEditorSession {
  constructor(...args) {
    const metrics = globalThis.__pdfEditMetrics;
    metrics.opens++;
    const started = performance.now();
    let native;
    try { native = new NativePdfEditorSession(...args); }
    finally { metrics.openMs += performance.now() - started; }
    return new Proxy(native, {
      get(target, name) {
        const value = Reflect.get(target, name);
        if (typeof value !== 'function') return value;
        return (...args) => {
          metrics.calls[name] = (metrics.calls[name] || 0) + 1;
          const started = performance.now();
          try { return value.apply(target, args); }
          finally { metrics.methodMs[name] = (metrics.methodMs[name] || 0) + performance.now() - started; }
        };
      }
    });
  }
}
`;
  const adapted = `const self = globalThis.__pdfEditWorkerScope;\n${source}`
    .replaceAll("'./engine/pdf_studio_wasm.js'", JSON.stringify(engineScript))
    .replace(/(['"])\.\/lib\/([^'"]+)\1/g, (_, _quote, name) =>
      JSON.stringify(pathToFileURL(join(sourceRoot, 'lib', name)).href),
    )
    .replace(/\bPdfEditorSession,/, 'PdfEditorSession as NativePdfEditorSession,')
    .replace('const ready = init();', `${instrumentation}\nconst ready = init();`);
  assert.ok(adapted.includes('class PdfEditorSession'), 'worker instrumentation must be installed');
  try {
    const file = join(temporary, 'processing-worker.mjs');
    await writeFile(file, adapted);
    await import(pathToFileURL(file));
    let sequence = 0;
    const requestPayloads = Object.fromEntries(
      ['initial', 'edit', 'redundantRefresh', 'verification', 'control'].map((phase) => [
        phase,
        { requests: 0, sourceBytes: 0, fontBytes: 0 },
      ]),
    );
    const call = async (operation, payload = {}, phase = 'control') => {
      const id = ++sequence;
      const counts = requestPayloads[phase];
      counts.requests++;
      counts.sourceBytes += payload.bytes?.byteLength || 0;
      counts.fontBytes +=
        (payload.font?.byteLength || 0) +
        (payload.fonts || []).reduce((sum, face) => sum + (face.bytes?.byteLength || 0), 0);
      await workerScope.onmessage({ data: { id, operation, ...payload } });
      const reply = replies.get(id);
      replies.delete(id);
      assert.ok(reply, `${operation} must reply`);
      if (reply.error) throw new Error(`${operation}: ${reply.error}`);
      return reply.result;
    };
    await call('ready');
    const page = Math.floor(pages / 2);
    let sourceKey = `${pages}-revision-0`,
      currentBytes = bytes;
    let expected = `Benchmark page ${page + 1} revision 0`;
    const started = performance.now();
    let inspected = await call(
      'pdf-inspect',
      {
        bytes,
        page,
        ...(cached ? { sourceKey, font } : {}),
        ...(incremental ? { fontConfigurationKey } : {}),
      },
      'initial',
    );
    const initialMs = performance.now() - started;
    const initialWork = structuredClone(metrics);
    const editTimes = [],
      refreshTimes = [],
      totalTimes = [],
      checkpoints = {
        payloadBytes: 0,
        documentBytes: 0,
        kinds: { append: 0, replace: 0, unchanged: 0 },
        revisions: [],
      };
    let independentReadbackMs = 0,
      checkpointReconstructionMs = 0;
    for (let iteration = 1; iteration <= iterations; iteration++) {
      const run = inspected.runs.find((run) => run.text === expected);
      assert.ok(run?.editable, `revision ${iteration - 1} must expose the editable text`);
      const text = `Benchmark page ${page + 1} revision ${iteration}`;
      const resultSourceKey = `${pages}-revision-${iteration}`;
      const begin = performance.now();
      const edited = await call(
        'pdf-edit',
        {
          page,
          ...(incremental
            ? { fontConfigurationKey, fontConfigurationOnly: true, checkpointFormat: 'delta-v1' }
            : { font }),
          ...(cached ? { sourceKey, resultSourceKey } : { bytes: currentBytes }),
          commands: [
            { type: 'replace_text_run', page, run: run.index, expected_text: expected, text },
          ],
        },
        'edit',
      );
      const editEnd = performance.now();
      // The former host refresh reparsed and inspected the saved result after
      // every edit. The updated host installs the complete worker result.
      inspected = cached
        ? edited
        : await call('pdf-inspect', { bytes: edited.bytes, page }, 'redundantRefresh');
      const finished = performance.now();
      editTimes.push(editEnd - begin);
      refreshTimes.push(finished - editEnd);
      totalTimes.push(finished - begin);
      // Reconstruct only for independent verification. The production asset
      // pipeline instead composes lazy immutable Blob ranges; charging this
      // harness-only full allocation to the edit would misstate delta costs.
      const reconstructionStarted = performance.now();
      assert.ok(edited.bytes instanceof Uint8Array, 'checkpoint payload must be a byte array');
      if (incremental) assert.ok(edited.checkpoint, 'delta-v1 must return checkpoint metadata');
      const checkpoint = edited.checkpoint || {
        kind: 'replace',
        baseLength: currentBytes.byteLength,
        length: edited.bytes.byteLength,
      };
      const { kind, baseLength, length } = checkpoint;
      assert.ok(Object.hasOwn(checkpoints.kinds, kind), `invalid checkpoint kind: ${kind}`);
      assert.equal(baseLength, currentBytes.byteLength, 'checkpoint must name the exact base');
      assert.ok(Number.isSafeInteger(length) && length > 0);
      if (kind === 'replace') {
        assert.equal(length, edited.bytes.byteLength);
        currentBytes = edited.bytes;
      } else {
        assert.equal(length, baseLength + edited.bytes.byteLength);
        if (kind === 'unchanged') assert.equal(edited.bytes.byteLength, 0);
        else {
          assert.ok(edited.bytes.byteLength > 0);
          const composed = new Uint8Array(length);
          composed.set(currentBytes);
          composed.set(edited.bytes, baseLength);
          currentBytes = composed;
        }
      }
      checkpointReconstructionMs += performance.now() - reconstructionStarted;
      checkpoints.payloadBytes += edited.bytes.byteLength;
      checkpoints.documentBytes += length;
      checkpoints.kinds[kind]++;
      checkpoints.revisions.push({
        kind,
        baseLength,
        payloadBytes: edited.bytes.byteLength,
        documentBytes: length,
      });
      sourceKey = resultSourceKey;
      expected = text;
      // Verification happens outside the timed editing interval. Read each
      // checkpoint separately so a later successful edit cannot conceal an
      // invalid intermediate PDF, and do not retain all revision buffers.
      const verifyStarted = performance.now();
      const loading = pdfjs.getDocument({
        data: currentBytes.slice(),
        isEvalSupported: false,
        useSystemFonts: false,
        standardFontDataUrl: `${join(root, 'node_modules/pdfjs-dist/standard_fonts')}/`,
      });
      try {
        const parsed = await loading.promise;
        assert.equal(parsed.numPages, pages);
        for (const selected of new Set([0, page, pages - 1])) {
          const actual = (await (await parsed.getPage(selected + 1)).getTextContent()).items
            .map((item) => item.str || '')
            .join(' ');
          const header = selected === page ? expected : `Benchmark page ${selected + 1} revision 0`;
          assert.ok(
            actual.includes(header),
            `PDF.js must read saved revision ${iteration}: ${header}`,
          );
          assert.ok(actual.includes('Document text line 16:'), 'untouched page text must survive');
        }
      } finally {
        await loading.destroy();
      }
      independentReadbackMs += performance.now() - verifyStarted;
    }
    const editWork = subtract(metrics, initialWork);
    const cacheStats = cached ? await call('pdf-cache-stats') : null;
    if (incremental) {
      assert.equal(cacheStats.checkpointPayloadBytes, checkpoints.payloadBytes);
      assert.equal(cacheStats.checkpointDocumentBytes, checkpoints.documentBytes);
      assert.equal(cacheStats.incrementalCheckpoints, checkpoints.kinds.append);
      assert.equal(cacheStats.replacementCheckpoints, checkpoints.kinds.replace);
      assert.equal(cacheStats.unchangedCheckpoints, checkpoints.kinds.unchanged);
    }
    if (cached) {
      const beforeRead = structuredClone(metrics);
      const reread = await call(
        'pdf-inspect',
        {
          sourceKey,
          page,
          ...(incremental ? { fontConfigurationKey, fontConfigurationOnly: true } : { font }),
        },
        'verification',
      );
      assert.deepEqual(reread.objects, inspected.objects);
      assert.deepEqual(reread.runs, inspected.runs);
      assert.equal(metrics.opens, beforeRead.opens, 'a retained result must not be reparsed');
      assert.equal(
        metrics.calls.inspect,
        beforeRead.calls.inspect,
        'a retained result must not be rescanned',
      );
      await call('pdf-cache-clear');
    }
    return {
      mode,
      sessionMode: cached ? 'cached' : 'legacy-reopen',
      checkpointFormat: incremental ? 'delta-v1' : 'full',
      fontConfigurationReuse: incremental,
      pages,
      editedPage: page,
      inputBytes: bytes.length,
      outputBytes: currentBytes.length,
      iterations,
      initialMs,
      initialWork,
      editWork,
      cacheStats,
      requestPayloads,
      checkpoints,
      checkpointReconstructionMs,
      edit: statistics(editTimes),
      redundantRefresh: statistics(refreshTimes),
      total: statistics(totalTimes),
      independentReadback: true,
      independentReadbacks: iterations,
      independentReadbackMs,
    };
  } finally {
    await rm(temporary, { recursive: true, force: true });
  }
}

async function main() {
  const args = process.argv.slice(2);
  if (args.includes('--help') || args.includes('-h')) {
    console.log(help);
    return;
  }
  const option = (name, fallback) => {
    const assigned = args.find((argument) => argument.startsWith(`${name}=`));
    if (assigned) return assigned.slice(name.length + 1);
    const index = args.indexOf(name);
    if (index < 0) return fallback;
    assert.ok(args[index + 1] && !args[index + 1].startsWith('--'), `${name} requires a value`);
    return args[index + 1];
  };
  const pages = option('--pages', '1,100,500').split(',').map(Number);
  const iterations = Number(option('--iterations', '5'));
  assert.ok(pages.every((count) => Number.isInteger(count) && count > 0 && count <= 10000));
  assert.ok(Number.isInteger(iterations) && iterations > 0 && iterations <= 100);
  assert.ok(
    !(args.includes('--baseline-only') && args.includes('--cached-only')),
    'Choose only one of --baseline-only and --cached-only',
  );
  const baselineCached = args.includes('--baseline-cached'),
    incremental = args.includes('--incremental'),
    modes = args.includes('--baseline-only')
      ? ['baseline']
      : args.includes('--cached-only')
        ? ['cached']
        : ['baseline', 'cached'];
  const baselineRef = execFileSync(
    'git',
    ['rev-parse', '--verify', `${option('--baseline-ref', reference)}^{commit}`],
    { cwd: root, encoding: 'utf8' },
  ).trim();
  const engines = {
    baseline: resolve(root, option('--baseline-engine', 'tmp/perf-baseline/dist/engine')),
    cached: resolve(root, option('--engine', process.env.PDF_STUDIO_ENGINE_DIR || 'dist/engine')),
  };
  const temporary = await mkdtemp(join(tmpdir(), 'pdf-studio-edit-sources-'));
  try {
    const sourceRoots = {
      baseline: modes.includes('baseline') ? await extractBaseline(baselineRef, temporary) : null,
      cached: join(root, 'web'),
    };
    const sources = Object.fromEntries(
      await Promise.all(
        modes.map(async (mode) => [
          mode,
          await readFile(join(sourceRoots[mode], 'processing-worker.js'), 'utf8'),
        ]),
      ),
    );
    if (baselineCached && modes.includes('baseline'))
      assert.ok(
        sources.baseline.includes('PdfSessionCache'),
        '--baseline-cached requires a baseline ref that includes the parsed-session cache',
      );
    const font = new Uint8Array(
      await readFile(join(root, 'crates/pdf-studio-document/assets/DejaVuSans.ttf')),
    );
    const output = resolve(root, option('--out', 'tmp/performance/edit-benchmark.json'));
    const report = {
      generatedAt: new Date().toISOString(),
      node: process.version,
      baselineRef,
      configuration: { baselineCached, incremental },
      fontSha256: createHash('sha256').update(font).digest('hex'),
      artifacts: Object.fromEntries(
        await Promise.all(
          modes.map(async (mode) => {
            let buildInfo = null;
            try {
              buildInfo = JSON.parse(
                await readFile(join(dirname(engines[mode]), 'build-info.json'), 'utf8'),
              );
            } catch (error) {
              if (error.code !== 'ENOENT') throw error;
            }
            if (mode === 'baseline' && buildInfo?.commit)
              assert.equal(
                buildInfo.commit,
                baselineRef,
                'baseline engine must match its source ref',
              );
            const [sessionCacheSha256, byteSnapshotSha256] = await Promise.all([
              optionalHash(join(sourceRoots[mode], 'lib/pdf-session-cache.js')),
              optionalHash(join(sourceRoots[mode], 'lib/pdf-byte-snapshot.js')),
            ]);
            return [
              mode,
              {
                engineDirectory: engines[mode],
                sourceTree:
                  mode === 'baseline'
                    ? {
                        commit: baselineRef,
                        webTree: execFileSync('git', ['rev-parse', `${baselineRef}:web`], {
                          cwd: root,
                          encoding: 'utf8',
                        }).trim(),
                      }
                    : { workingDirectory: sourceRoots[mode] },
                wasmSha256: createHash('sha256')
                  .update(await readFile(join(engines[mode], 'pdf_studio_wasm_bg.wasm')))
                  .digest('hex'),
                workerSourceSha256: createHash('sha256').update(sources[mode]).digest('hex'),
                sessionCacheSha256,
                byteSnapshotSha256,
                buildInfo,
              },
            ];
          }),
        ),
      ),
      scope:
        'Actual Wasm + worker native text editing and inspection. Excludes browser rasterization, UI rendering, source loading, incoming browser IPC and IndexedDB persistence. Delta reconstruction and independent PDF.js readback occur outside edit timings.',
      requestPayloadSemantics:
        'Byte counts describe PDF/font payloads submitted to each worker operation, not measured browser IPC traffic. Third-party packages are shared by the harness; all baseline relative web modules come from the exact baseline Git tree.',
      fixture:
        '612x792 PDF pages: shared Helvetica resource, 17 text runs and one vector rectangle per page. Edit middle page; all modes receive identical bytes.',
      results: [],
    };
    await mkdir(dirname(output), { recursive: true });
    for (const count of pages) {
      const bytes = await fixture(count);
      for (const mode of modes) {
        console.log(`Benchmarking ${mode}: ${count} pages, ${iterations} edits`);
        const result = await new Promise((resolve, reject) => {
          const worker = new Worker(new URL(import.meta.url), {
            workerData: {
              mode,
              source: sources[mode],
              sourceRoot: sourceRoots[mode],
              engineDirectory: engines[mode],
              bytes,
              font,
              pages: count,
              iterations,
              baselineCached,
              incremental,
            },
          });
          worker.once('message', ({ result, error }) => {
            void worker.terminate();
            if (error) reject(new Error(error));
            else resolve(result);
          });
          worker.once('error', reject);
          worker.once('exit', (code) => {
            if (code) reject(new Error(`Benchmark worker exited with ${code}`));
          });
        });
        report.results.push(result);
        await writeFile(output, `${JSON.stringify(report, null, 2)}\n`);
        console.log(
          `${mode}: median ${result.total.medianMs.toFixed(1)} ms, steady median ${result.total.steadyMedianMs.toFixed(1)} ms, ${result.editWork.opens} edit-phase opens, ${result.checkpoints.payloadBytes}/${result.checkpoints.documentBytes} checkpoint payload/document bytes`,
        );
      }
    }
    console.log(`Saved ${output}`);
  } finally {
    await rm(temporary, { recursive: true, force: true });
  }
}

if (!isMainThread) {
  workerRun().then(
    (result) => parentPort.postMessage({ result }),
    (error) => parentPort.postMessage({ error: String(error.stack || error) }),
  );
} else await main();
