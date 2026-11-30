#!/usr/bin/env node
// Real application, fixed source baseline, isolated instrumented host bundles.
// Production sources and compiled native assets are never modified.
// CHROME=/path/to/chrome node scripts/benchmark-pdf-preview.mjs --site dist
import { build } from 'esbuild';
import { mkdir, mkdtemp, readFile, readdir, rm, symlink, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { parseArgs } from 'node:util';
import { unzipSync } from 'fflate';
import { PDFDocument, StandardFonts, rgb } from 'pdf-lib';
import { open, sleep, assert } from '../FerroUI/scripts/browser/harness.mjs';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const { values } = parseArgs({
  options: {
    site: { type: 'string', default: 'dist' },
    output: { type: 'string', default: 'tmp/performance/pdf-preview-readback.json' },
    baseline: { type: 'string', default: '16ffe8e5bae2da7af4d052b4d6efe73fe6be5c0d' },
    variants: {
      type: 'string',
      default: 'baseline,all-readback,guarded-publication,all-readback-guarded',
    },
    edits: { type: 'string', default: '5' },
    'keep-temporary': { type: 'boolean', default: false },
    'prepare-only': { type: 'boolean', default: false },
  },
});
const nativeSite = resolve(root, values.site);
const reportPath = resolve(root, values.output);
const output = join(dirname(reportPath), `${basename(reportPath, '.json')}-artifacts`);
const cases = {
  baseline: {},
  'render-readback': { renderReadback: true },
  'render-thumb-readback': { renderReadback: true, thumbnailReadback: true },
  'render-copy-readback': { renderReadback: true, copyReadback: true },
  'render-copy-guarded': { renderReadback: true, copyReadback: true, guardPublication: true },
  'all-readback': {
    renderReadback: true,
    copyReadback: true,
    thumbnailReadback: true,
    sourceReadback: true,
  },
  'all-readback-guarded': {
    renderReadback: true,
    copyReadback: true,
    thumbnailReadback: true,
    sourceReadback: true,
    guardPublication: true,
  },
  'guarded-publication': { guardPublication: true },
  'render-guarded-publication': { renderReadback: true, guardPublication: true },
  'all-guarded-publication': {
    renderReadback: true,
    thumbnailReadback: true,
    guardPublication: true,
  },
};
const names = values.variants
  .split(',')
  .map((name) => name.trim())
  .filter(Boolean);
assert(
  names.length > 0 && new Set(names).size === names.length,
  'Choose distinct benchmark variants',
);
for (const name of names) assert(cases[name], `Unknown variant ${name}`);
const iterations = Number(values.edits);
assert(
  Number.isSafeInteger(iterations) && iterations >= 1 && iterations <= 20,
  'Edit count must be between 1 and 20',
);
let baselineCommit;
try {
  baselineCommit = execFileSync('git', ['rev-parse', '--verify', `${values.baseline}^{commit}`], {
    cwd: root,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  }).trim();
} catch {
  throw new Error(
    `The baseline commit ${values.baseline} is unavailable. Fetch that commit or pass --baseline <an equivalent local commit>.`,
  );
}
const temporary = await mkdtemp(join(tmpdir(), 'pdf-preview-probe-'));
const sourceRoot = join(temporary, 'source');
const report = {
  recordedAt: new Date().toISOString(),
  fixture: 'One 612x792 page, Helvetica, two text lines and blue rectangle',
  rasterizer: 'Chromium SwiftShader, same native application and completed-preview public API',
  viewport: { width: 1280, height: 900, scale: 1 },
  iterations,
  source: {
    baselineCommit,
    baselineTree: execFileSync('git', ['rev-parse', `${baselineCommit}^{tree}`], {
      cwd: root,
      encoding: 'utf8',
    }).trim(),
  },
  temporaryRetained: values['keep-temporary'],
  ...(values['keep-temporary'] ? { temporary } : {}),
  variants: [],
};
await mkdir(output, { recursive: true });

async function extractBaseline() {
  const archive = execFileSync(
    'git',
    [
      'archive',
      '--format=zip',
      baselineCommit,
      'web',
      'crates/pdf-studio-docusign/api/esignature-v2.1.json',
    ],
    { cwd: root, maxBuffer: 64 * 1024 * 1024 },
  );
  await mkdir(sourceRoot);
  for (const [name, bytes] of Object.entries(unzipSync(archive))) {
    if (name.endsWith('/')) continue;
    const path = resolve(sourceRoot, name);
    assert(path.startsWith(`${sourceRoot}/`), 'Archive path escapes isolated source directory');
    await mkdir(dirname(path), { recursive: true });
    await writeFile(path, bytes);
  }
  await symlink(join(root, 'node_modules'), join(sourceRoot, 'node_modules'), 'dir');
  report.source.files = {};
  for (const name of [
    'web/host.js',
    'web/lib/pdf.js',
    'web/lib/images.js',
    'web/lib/controller.js',
    'web/lib/pdf-editing.js',
  ]) {
    report.source.files[name] = createHash('sha256')
      .update(await readFile(join(sourceRoot, name)))
      .digest('hex');
  }
}

function replaceOnce(source, before, after, name) {
  assert(source.split(before).length === 2, `Instrumentation match was not unique: ${name}`);
  return source.replace(before, after);
}
function timed(start, name, meta = 'undefined') {
  return `globalThis.__previewProbe?.record(${JSON.stringify(name)},${start},performance.now(),${meta});`;
}
function instrumentation(options) {
  return {
    name: 'isolated-preview-profiling',
    setup(build) {
      build.onLoad(
        { filter: /\/web\/lib\/(pdf|images|controller|pdf-editing)\.js$/ },
        async ({ path }) => {
          let source = await readFile(path, 'utf8');
          if (path.endsWith('/pdf.js')) {
            source = replaceOnce(
              source,
              '  const source = await pdfBlobSource(pdfjs, blob, {',
              '  const __probeSourceStarted = performance.now();\n  const source = await pdfBlobSource(pdfjs, blob, {',
              'source setup start',
            );
            source = replaceOnce(
              source,
              '  task = pdfjs.getDocument({\n    ...source.parameters,',
              `  ${timed('__probeSourceStarted', 'pdf.source')}\n  const __probeOpenStarted = performance.now();\n  task = pdfjs.getDocument({\n    ...source.parameters,`,
              'document open start',
            );
            source = replaceOnce(
              source,
              '    const pdf = await Promise.race([task.promise, source.failure]);\n    checkAbort(signal);',
              `    const pdf = await Promise.race([task.promise, source.failure]);\n    ${timed('__probeOpenStarted', 'pdf.open')}\n    checkAbort(signal);`,
              'document open end',
            );
            const begin = source.indexOf('async function renderSourcePage(');
            const end = source.indexOf('\nfunction reviewRecord(', begin);
            assert(begin >= 0 && end > begin, 'Missing renderSourcePage boundary');
            let render = source.slice(begin, end);
            render = replaceOnce(
              render,
              '  let task;\n  const cancel',
              `  const __probeContextStarted = performance.now();\n  const context = canvas.getContext('2d'${options.renderReadback ? ', { willReadFrequently: true }' : ''});\n  ${timed('__probeContextStarted', 'pdf.context')}\n  let task;\n  const cancel`,
              'render context',
            );
            render = replaceOnce(
              render,
              "    task = source.render({\n      canvasContext: canvas.getContext('2d'),",
              '    const __probeRenderStarted = performance.now();\n    task = source.render({\n      canvasContext: context,',
              'render start',
            );
            render = replaceOnce(
              render,
              '    await task.promise;\n    checkAbort(signal);',
              `    ${timed('__probeRenderStarted', 'pdf.renderSubmit')}\n    await task.promise;\n    ${timed('__probeRenderStarted', 'pdf.render', '{ width, height }')}\n    checkAbort(signal);`,
              'render end',
            );
            render = replaceOnce(
              render,
              "    return {\n      width,\n      height,\n      pixels: canvas.getContext('2d').getImageData(0, 0, width, height).data,",
              `    const __probeReadbackStarted = performance.now();\n    const pixels = context.getImageData(0, 0, width, height).data;\n    ${timed('__probeReadbackStarted', 'pdf.readback', '{ width, height }')}\n    return {\n      width,\n      height,\n      pixels,`,
              'render readback',
            );
            render = replaceOnce(
              render,
              '    source.cleanup();\n    canvas.width = canvas.height = 1;',
              `    const __probeCleanupStarted = performance.now();\n    source.cleanup();\n    canvas.width = canvas.height = 1;\n    ${timed('__probeCleanupStarted', 'pdf.cleanup')}`,
              'render cleanup',
            );
            source = source.slice(0, begin) + render + source.slice(end);
            source = replaceOnce(
              source,
              '    return renderSourcePage(await pdf.getPage(page.pdfPage + 1), 200, {',
              `    const __probePageStarted = performance.now();\n    const __probePage = await pdf.getPage(page.pdfPage + 1);\n    ${timed('__probePageStarted', 'pdf.getPage')}\n    return renderSourcePage(__probePage, 200, {`,
              'getPage',
            );
            const copyBegin = source.indexOf('function copiedPreview(');
            const copyEnd = source.indexOf('\n/** Preview the immutable', copyBegin);
            assert(copyBegin >= 0 && copyEnd > copyBegin, 'Missing copiedPreview boundary');
            let copy = source.slice(copyBegin, copyEnd);
            copy = replaceOnce(
              copy,
              'function copiedPreview(image, maxSide, originalWidth, originalHeight) {',
              'function copiedPreview(image, maxSide, originalWidth, originalHeight) {\n  const __probeCopyStarted = performance.now();',
              'preview copy start',
            );
            copy = replaceOnce(
              copy,
              '  if (scale === 1) return { ...image, pixels: image.pixels.slice(), originalWidth, originalHeight };',
              `  if (scale === 1) {\n    const result = { ...image, pixels: image.pixels.slice(), originalWidth, originalHeight };\n    ${timed('__probeCopyStarted', 'pdf.previewCopy')}\n    return result;\n  }`,
              'preview copy fast path',
            );
            copy = replaceOnce(
              copy,
              "    const context = target.getContext('2d');",
              `    const context = target.getContext('2d'${options.copyReadback ? ', { willReadFrequently: true }' : ''});`,
              'preview copy context',
            );
            copy = replaceOnce(
              copy,
              '    context.drawImage(source, 0, 0, target.width, target.height);',
              `    const __probeDownsampleStarted = performance.now();\n    context.drawImage(source, 0, 0, target.width, target.height);\n    ${timed('__probeDownsampleStarted', 'pdf.downsampleDraw')}\n    const __probeDownsampleReadStarted = performance.now();\n    const __probeDownsamplePixels = context.getImageData(0, 0, target.width, target.height).data;\n    ${timed('__probeDownsampleReadStarted', 'pdf.downsampleRead')}`,
              'preview downsample draw',
            );
            copy = replaceOnce(
              copy,
              '      pixels: context.getImageData(0, 0, target.width, target.height).data,',
              '      pixels: __probeDownsamplePixels,',
              'preview downsample pixels',
            );
            copy = replaceOnce(
              copy,
              '    source.width = source.height = target.width = target.height = 1;',
              `    source.width = source.height = target.width = target.height = 1;\n    ${timed('__probeCopyStarted', 'pdf.downsample', '{ maxSide, width: image.width, height: image.height }')}`,
              'preview downsample end',
            );
            source = source.slice(0, copyBegin) + copy + source.slice(copyEnd);
          } else if (path.endsWith('/images.js')) {
            const imageBegin = source.indexOf('export function imageDataCanvas(');
            const imageEnd = source.indexOf('\nexport function canvasBlob', imageBegin);
            assert(imageBegin >= 0 && imageEnd > imageBegin, 'Missing imageDataCanvas boundary');
            let image = source.slice(imageBegin, imageEnd);
            image = replaceOnce(
              image,
              'export function imageDataCanvas(image) {',
              'export function imageDataCanvas(image) {\n  const __probeImageCanvasStarted = performance.now();',
              'image canvas start',
            );
            if (options.sourceReadback)
              image = replaceOnce(
                image,
                ".getContext('2d')",
                ".getContext('2d', { willReadFrequently: true })",
                'image canvas context',
              );
            image = replaceOnce(
              image,
              '  return canvas;',
              `  ${timed('__probeImageCanvasStarted', 'image.putPixels', '{ width: image.width, height: image.height }')}\n  return canvas;`,
              'image canvas end',
            );
            source = source.slice(0, imageBegin) + image + source.slice(imageEnd);
            source = replaceOnce(
              source,
              'export function thumbnail(image, width = 130) {',
              'export function thumbnail(image, width = 130) {\n  const __probeThumbStarted = performance.now();',
              'thumbnail start',
            );
            source = replaceOnce(
              source,
              "    const ctx = out.getContext('2d');",
              `    const ctx = out.getContext('2d'${options.thumbnailReadback ? ', { willReadFrequently: true }' : ''});`,
              'thumbnail context',
            );
            source = replaceOnce(
              source,
              '    if (out) out.width = out.height = 1;\n  }\n}',
              `    if (out) out.width = out.height = 1;\n    ${timed('__probeThumbStarted', 'thumbnail.build', '{ width: image.width, height: image.height }')}\n  }\n}`,
              'thumbnail end',
            );
          } else if (path.endsWith('/controller.js')) {
            source = replaceOnce(
              source,
              '        this.runtime.studioSetState(JSON.stringify(this.snapshot()));',
              `        const __probeSnapshotStarted = performance.now();\n        const __probeSnapshot = this.snapshot();\n        ${timed('__probeSnapshotStarted', 'state.snapshot', '{ busy: __probeSnapshot.busy }')}\n        const __probeEncodeStarted = performance.now();\n        const __probeEncoded = JSON.stringify(__probeSnapshot);\n        ${timed('__probeEncodeStarted', 'state.encode', '{ bytes: __probeEncoded.length, busy: __probeSnapshot.busy }')}\n        this.runtime.studioSetState(__probeEncoded);`,
              'state snapshot',
            );
          } else if (path.endsWith('/pdf-editing.js') && options.guardPublication) {
            source = replaceOnce(
              source,
              '    studio.status = warnings.length ? `${label} · ${warnings[0]}` : label;\n    studio.publish();',
              '    studio.status = warnings.length ? `${label} · ${warnings[0]}` : label;\n    if (!studio.busy) studio.publish();',
              'terminal publish guard',
            );
          }
          return { contents: source, loader: 'js', resolveDir: dirname(path) };
        },
      );
    },
  };
}

async function prepareSite(name) {
  const site = join(temporary, name);
  await mkdir(site);
  for (const item of await readdir(nativeSite)) {
    if (item.startsWith('host.js')) continue;
    await symlink(join(nativeSite, item), join(site, item));
  }
  await build({
    entryPoints: [join(sourceRoot, 'web/host.js')],
    outfile: join(site, 'host.js'),
    bundle: true,
    format: 'esm',
    platform: 'browser',
    target: ['es2022'],
    minify: true,
    sourcemap: true,
    legalComments: 'linked',
    plugins: [instrumentation(cases[name])],
  });
  return site;
}

const pdf = await PDFDocument.create();
const font = await pdf.embedFont(StandardFonts.Helvetica);
const sheet = pdf.addPage([612, 792]);
sheet.drawText('Performance page 1 revision 0', { x: 42, y: 740, size: 12, font });
sheet.drawText('Untouched document content 1', { x: 42, y: 690, size: 11, font });
sheet.drawRectangle({ x: 42, y: 550, width: 300, height: 50, color: rgb(0.2, 0.4, 0.7) });
const fixture = join(temporary, 'Performance-1.pdf');
const fixtureBytes = await pdf.save();
await writeFile(fixture, fixtureBytes);
report.sourceBytes = fixtureBytes.byteLength;
report.nativeWasmSha256 = createHash('sha256')
  .update(await readFile(join(nativeSite, 'pdf_studio.wasm')))
  .digest('hex');
report.editingWasmSha256 = createHash('sha256')
  .update(await readFile(join(nativeSite, 'engine/pdf_studio_wasm_bg.wasm')))
  .digest('hex');

const initScript = `(()=>{
  const probe=globalThis.__previewProbe={events:[],scope:'setup',pending:0,deliveries:0,runs:[],lastPreview:null};
  probe.record=(name,start,end,meta)=>{if(probe.events.length<20000)probe.events.push({name,start,end,duration:end-start,scope:probe.scope,...meta});};
})()`;
let page;
const stateExpression = 'JSON.parse(pdfStudio.studioState())';
async function frames() {
  await page.evaluate(
    'new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve(true))))',
  );
}
async function idle() {
  await page.waitFor(`!${stateExpression}.busy&&__previewProbe.pending===0`, 120000);
  const state = await page.evaluate(stateExpression);
  assert(!state.error, `Application error: ${state.error}`);
  let previous;
  for (let attempt = 0; attempt < 50; attempt++) {
    await frames();
    const value = await page.evaluate(
      '(async()=>({stats:await pdfStudioHost.pdf.performance(),pending:__previewProbe.pending,deliveries:__previewProbe.deliveries}))()',
    );
    const key = JSON.stringify(value);
    if (!value.pending && key === previous) return value.stats;
    previous = key;
    await sleep(100);
  }
  throw new Error('Preview work did not settle');
}
async function attachNativeProbe() {
  await page.evaluate(`(()=>{
    const probe=__previewProbe,host=pdfStudioHost,dispatch=host.dispatch;
    host.dispatch=function(command){const data=typeof command==='string'?JSON.parse(command):command;
      if(!['view-pages','view-thumbnails'].includes(data?.type))return dispatch.call(host,command);
      probe.pending++;let result;try{result=dispatch.call(host,command);}catch(error){probe.pending--;throw error;}
      Promise.resolve(result).then(()=>probe.pending--,()=>probe.pending--);return result;};
    for(const [method,name] of [['studioSetState','native.state'],['studioSetPreview','native.preview'],['studioSetPagePreview','native.pagePreview'],['studioSetThumbnail','native.thumbnail']]){
      const original=pdfStudio[method];const wrapped=function(...args){const started=performance.now();
        try{return original.apply(pdfStudio,args);}finally{
          probe.record(name,started,performance.now(),{bytes:args[0]?.byteLength??args[0]?.length});
          if(method!=='studioSetState')probe.deliveries++;
          if(method==='studioSetPreview')probe.lastPreview={pixels:args[0],width:args[1],height:args[2]};
        }};
      if(!Reflect.set(pdfStudio,method,wrapped))throw new Error('Native bridge cannot be observed');
    }
  })()`);
}
async function importFixture() {
  let chooser;
  page.on('Page.fileChooserOpened', (event) => {
    chooser = event;
  });
  await page.send('Page.setInterceptFileChooserDialog', { enabled: true });
  const button = await page.evaluate(
    "JSON.parse(pdfStudio.studioLayout()).find(item=>item.name==='empty-import'&&item.width>0&&item.height>0)",
  );
  assert(button, 'Import action missing');
  await page.click(button.x + button.width / 2, button.y + button.height / 2);
  for (let attempt = 0; !chooser && attempt < 100; attempt++) await sleep(50);
  assert(chooser?.backendNodeId, 'Import did not open a file chooser');
  const selected = await page.send('DOM.setFileInputFiles', {
    backendNodeId: chooser.backendNodeId,
    files: [fixture],
  });
  assert(!selected.error, 'File selection failed');
  await page.send('Page.setInterceptFileChooserDialog', { enabled: false });
  await page.waitFor(
    `!${stateExpression}.busy&&${stateExpression}.pages.length===1&&!!${stateExpression}.selectedId`,
    120000,
  );
  await idle();
  const organize = await page.evaluate(
    "JSON.parse(pdfStudio.studioLayout()).find(item=>item.name==='nav-pages'&&item.width>0&&item.height>0)",
  );
  assert(organize, 'Pages navigation missing');
  await page.click(organize.x + organize.width / 2, organize.y + organize.height / 2);
  await page.waitFor('JSON.parse(pdfStudio.studioPagesView()).cachedThumbnails>0', 60000);
  await idle();
  await page.evaluate(
    '(async()=>{const result=await pdfStudioHost.pdf.inspect();__previewProbe.runs=result.runs;})()',
  );
  return idle();
}
function totals(events) {
  const result = {};
  for (const event of events) {
    const item = (result[event.name] ||= { count: 0, ms: 0 });
    item.count++;
    item.ms += event.duration;
  }
  return result;
}
function median(values) {
  const ordered = [...values].sort((a, b) => a - b);
  const middle = Math.floor(ordered.length / 2);
  return ordered.length % 2 ? ordered[middle] : (ordered[middle - 1] + ordered[middle]) / 2;
}
function pixelDifference(left, right, width) {
  assert(left.length === right.length, 'Raster dimensions changed between variants');
  let changedBytes = 0,
    changedPixels = 0,
    sum = 0,
    maximum = 0;
  const bounds = { left: Infinity, top: Infinity, right: -1, bottom: -1 };
  for (let index = 0; index < left.length; index += 4) {
    let changed = false;
    for (let channel = 0; channel < 4; channel++) {
      const difference = Math.abs(left[index + channel] - right[index + channel]);
      if (difference) {
        changedBytes++;
        changed = true;
      }
      sum += difference;
      maximum = Math.max(maximum, difference);
    }
    if (changed) {
      changedPixels++;
      const x = (index / 4) % width,
        y = Math.floor(index / 4 / width);
      bounds.left = Math.min(bounds.left, x);
      bounds.top = Math.min(bounds.top, y);
      bounds.right = Math.max(bounds.right, x);
      bounds.bottom = Math.max(bounds.bottom, y);
    }
  }
  return {
    changedBytes,
    changedPixels,
    totalBytes: left.length,
    maxChannelDelta: maximum,
    meanAbsoluteChannelDelta: sum / left.length,
    bounds: changedPixels ? bounds : null,
  };
}
async function saveReport() {
  await writeFile(reportPath, JSON.stringify(report, null, 2) + '\n');
}

try {
  await extractBaseline();
  for (const name of names) {
    const site = await prepareSite(name);
    console.log(`Starting ${name}`);
    const item = {
      name,
      options: cases[name],
      hostSha256: createHash('sha256')
        .update(await readFile(join(site, 'host.js')))
        .digest('hex'),
      ...(values['keep-temporary'] ? { site } : {}),
      edits: [],
    };
    report.variants.push(item);
    if (values['prepare-only']) continue;
    page = await open(site, { ...report.viewport, network: true, initScript });
    item.browser = await page.browser();
    await page.waitFor(
      'globalThis.pdfStudioHost?.pdf?.performance&&globalThis.pdfStudio?.studioPageView',
      180000,
    );
    await page.waitForView();
    await attachNativeProbe();
    item.before = await importFixture();
    for (let iteration = 1; iteration <= iterations; iteration++) {
      const edited = await page.evaluate(`(async()=>{
        const probe=__previewProbe,expected='Performance page 1 revision ${iteration - 1}',text='Performance page 1 revision ${iteration}';
        const run=probe.runs.find(run=>run.text===expected&&run.editable);
        if(!run)throw new Error('Missing editable text '+expected);
        probe.scope='edit-${iteration}';const eventStart=probe.events.length,started=performance.now();
        const result=await pdfStudioHost.pdf.apply([{type:'replace_text_run',page:0,run:run.index,expected_text:expected,text}],{includeBytes:false});
        const finished=performance.now(),eventEnd=probe.events.length;probe.runs=result.runs;probe.source=result.sourceBlob;
        if(!result.runs.some(run=>run.text===text))throw new Error('Stale edit inspection');
        if(!(probe.source instanceof Blob))throw new Error('Missing lazy checkpoint Blob');
        const stats=await pdfStudioHost.pdf.performance();
        const active=JSON.parse(pdfStudio.studioPageView());
        return {iteration:${iteration},started,finished,elapsedMs:finished-started,eventStart,eventEnd,events:probe.events.slice(eventStart,eventEnd),timings:stats.lastEdit,sourceBytes:probe.source.size,active:{width:active.activeImageWidth,height:active.activeImageHeight,cssMaxSide:active.activePreviewCssMaxSide,dpr:devicePixelRatio}};
      })()`);
      edited.totals = totals(edited.events);
      item.edits.push(edited);
      await idle();
      edited.afterEvents = await page.evaluate(`__previewProbe.events.slice(${edited.eventEnd})`);
      edited.afterTotals = totals(edited.afterEvents);
      const preview = await page.evaluate(`(async()=>{
        const image=__previewProbe.lastPreview;if(!image)throw new Error('Missing delivered raster');
        const pixels=image.pixels,hash=Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',pixels))).map(b=>b.toString(16).padStart(2,'0')).join('');
        const x=Math.floor(image.width*150/612),y=Math.floor(image.height*(792-575)/792),i=(y*image.width+x)*4;
        return {width:image.width,height:image.height,sha256:hash,blue:Array.from(pixels.subarray(i,i+4))};
      })()`);
      assert(
        preview.width === 692 && preview.height === 896,
        `Unexpected raster size ${JSON.stringify(preview)}`,
      );
      assert(
        preview.blue[0] >= 45 &&
          preview.blue[0] <= 60 &&
          preview.blue[1] >= 95 &&
          preview.blue[1] <= 110 &&
          preview.blue[2] >= 170 &&
          preview.blue[2] <= 185 &&
          preview.blue[3] === 255,
        'Blue fixture pixels changed',
      );
      edited.preview = preview;
      console.log(
        `${name} edit ${iteration}: ${edited.elapsedMs.toFixed(1)} ms, preview ${edited.timings.previewMs.toFixed(1)}, render ${(edited.totals['pdf.render']?.ms || 0).toFixed(1)}, readback ${(edited.totals['pdf.readback']?.ms || 0).toFixed(1)}, state ${edited.totals['native.state']?.count || 0}/${(edited.totals['native.state']?.ms || 0).toFixed(1)} ms`,
      );
      await saveReport();
    }
    item.after = await idle();
    item.medianElapsedMs = median(item.edits.map((edit) => edit.elapsedMs));
    item.medianStages = Object.fromEntries(
      Object.keys(item.edits[0].totals).map((name) => [
        name,
        {
          count: median(item.edits.map((edit) => edit.totals[name]?.count || 0)),
          ms: median(item.edits.map((edit) => edit.totals[name]?.ms || 0)),
        },
      ]),
    );
    const exported = await page.evaluate(`(async()=>{
      const encode=(bytes)=>{let binary='';for(let offset=0;offset<bytes.length;offset+=32768)binary+=String.fromCharCode(...bytes.subarray(offset,offset+32768));return btoa(binary);};
      const source=encode(new Uint8Array(await (await pdfStudioHost.pdf.save()).blob.arrayBuffer()));
      const pixels=__previewProbe.lastPreview.pixels;
      return {source,pixels:encode(pixels)};
    })()`);
    const outputPdf = new Uint8Array(Buffer.from(exported.source, 'base64'));
    await writeFile(join(output, `${name}-final.pdf`), outputPdf);
    await writeFile(join(output, `${name}-final.rgba`), Buffer.from(exported.pixels, 'base64'));
    await page.screenshot(join(output, `${name}.png`));
    item.errors = [...page.errors];
    await page.close();
    page = null;
    assert(
      (await PDFDocument.load(outputPdf)).getPageCount() === 1,
      'Independent PDF-lib page count changed',
    );
    const pdfjs = await import('pdfjs-dist/legacy/build/pdf.mjs');
    const loading = pdfjs.getDocument({
      data: outputPdf.slice(),
      isEvalSupported: false,
      useSystemFonts: false,
      standardFontDataUrl: join(root, 'node_modules/pdfjs-dist/standard_fonts/'),
    });
    try {
      const doc = await loading.promise;
      const text = (await (await doc.getPage(1)).getTextContent()).items
        .map((item) => item.str || '')
        .join(' ');
      assert(
        text.includes(`Performance page 1 revision ${iterations}`) &&
          text.includes('Untouched document content 1'),
        `Independent PDF.js readback failed: ${text}`,
      );
      item.readback = { pages: 1, text, bytes: outputPdf.length };
    } finally {
      await loading.destroy();
    }
    console.log(`Finished ${name}: median ${item.medianElapsedMs.toFixed(1)} ms`);
    await saveReport();
  }
  if (!values['prepare-only'] && names.includes('baseline')) {
    const reference = await readFile(join(output, 'baseline-final.rgba'));
    for (const item of report.variants) {
      item.pixelDifferenceFromBaseline = pixelDifference(
        reference,
        await readFile(join(output, `${item.name}-final.rgba`)),
        item.edits.at(-1).preview.width,
      );
    }
  }
  report.passed = true;
  report.scope = values['prepare-only']
    ? 'Isolated baseline extraction and bundle generation only'
    : 'Actual browser edits, complete preview delivery, native raster and independent PDF readbacks';
} catch (error) {
  report.failure = error.stack;
  console.error(error);
  process.exitCode = 1;
} finally {
  if (page) await page.close();
  if (!values['keep-temporary']) await rm(temporary, { recursive: true, force: true });
  await saveReport();
  console.log(`Report ${reportPath}`);
}
