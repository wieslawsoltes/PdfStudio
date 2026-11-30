#!/usr/bin/env node
// Actual FerroUI application, browser PDF.js, compiled editing worker and IndexedDB.
// Timings are observations; deterministic work/cache counts are the regression gates.
// PDF_PERFORMANCE_PAGES=2000 PDF_PERFORMANCE_EDITS=3 node tests/browser-pdf-performance.mjs dist
import { mkdtemp, mkdir, writeFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { PDFDocument, StandardFonts, rgb } from 'pdf-lib';
import { open, sleep, assert } from '../FerroUI/scripts/browser/harness.mjs';

const site = process.argv[2] || 'dist';
const largePages = Number(process.env.PDF_PERFORMANCE_PAGES || 2000);
const iterations = Number(process.env.PDF_PERFORMANCE_EDITS || 3);
assert(
  Number.isSafeInteger(largePages) && largePages >= 2 && largePages <= 10000,
  'Invalid page count',
);
assert(
  Number.isSafeInteger(iterations) && iterations >= 2 && iterations <= 20,
  'Invalid edit count',
);
const temporary = await mkdtemp(join(tmpdir(), 'pdf-studio-browser-performance-'));
const stateExpression = 'JSON.parse(pdfStudio.studioState())';
const viewExpression = 'JSON.parse(pdfStudio.studioPageView())';
// Observe actual browser Worker construction, independently of application
// counters. Forward every constructor call without changing its arguments.
const workerProbe = `(()=>{
  globalThis.__pdfRendererWorkerStarts=0;
  globalThis.Worker=new Proxy(globalThis.Worker,{construct(target,args,newTarget){
    const worker=Reflect.construct(target,args,newTarget);
    if(new URL(String(args[0]),document.baseURI).pathname.endsWith('/vendor/pdf.worker.mjs'))__pdfRendererWorkerStarts++;
    return worker;
  }});
})()`;
const report = {
  fixtures: [],
  timingScope:
    'File selection to native preview delivery; edit call includes render/storage/worker',
  passed: false,
};
let page, failure;
await mkdir('tmp', { recursive: true });

async function fixture(count) {
  const pdf = await PDFDocument.create();
  const font = await pdf.embedFont(StandardFonts.Helvetica);
  for (let index = 0; index < count; index++) {
    const sheet = pdf.addPage([612, 792]);
    sheet.drawText(`Performance page ${index + 1} revision 0`, { x: 42, y: 740, size: 12, font });
    sheet.drawText(`Untouched document content ${index + 1}`, { x: 42, y: 690, size: 11, font });
    sheet.drawRectangle({ x: 42, y: 550, width: 300, height: 50, color: rgb(0.2, 0.4, 0.7) });
  }
  const file = join(temporary, `Performance-${count}.pdf`);
  const bytes = await pdf.save();
  await writeFile(file, bytes);
  return { file, size: bytes.byteLength };
}

async function frames() {
  await page.evaluate(
    'new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve(true))))',
  );
}
async function settled(predicate = 'true') {
  await page.waitFor(
    `(()=>{const s=${stateExpression};return !s.busy&&(s.error||(${predicate}));})()`,
    180000,
  );
  const state = await page.evaluate(stateExpression);
  assert(!state.error, `Application error: ${state.error}`);
  await frames();
  return state;
}
async function idle() {
  await settled();
  await page.waitFor('__pdfPerformance.pending===0', 180000);
  // Native demand is posted at background priority after layout. Two stable
  // observations ensure its final queued request has also crossed the bridge.
  let previous;
  for (let attempt = 0; attempt < 100; attempt++) {
    await frames();
    const value = await page.evaluate(
      '(async()=>({stats:await pdfStudioHost.pdf.performance(),pending:__pdfPerformance.pending,deliveries:__pdfPerformance.deliveries}))()',
    );
    const key = JSON.stringify(value);
    if (!value.pending && key === previous) return value.stats;
    previous = key;
    await sleep(100);
  }
  throw new Error('Preview work did not settle');
}
async function storageInventory() {
  return page.evaluate(`new Promise((resolve,reject)=>{
    const request=indexedDB.open('pdf-studio-v1');request.onerror=()=>reject(request.error);
    request.onsuccess=()=>{const db=request.result,stores=['assets'];if(db.objectStoreNames.contains('assetFragments'))stores.push('assetFragments');
      const tx=db.transaction(stores,'readonly');
      const result={count:0,bytes:0,types:{},storedBlobBytes:0,revisionMetadataBytes:0,revisions:0,fragments:0};
      for(const store of stores){const cursor=tx.objectStore(store).openCursor();
      cursor.onsuccess=()=>{const item=cursor.result;if(!item)return;const value=item.value;
        if(store==='assets'){result.count++;result.bytes+=value.size;result.types[value.type]=(result.types[value.type]||0)+1;}
        else result.fragments++;
        if(value instanceof Blob)result.storedBlobBytes+=value.size;
        else{result.revisions++;result.revisionMetadataBytes+=new TextEncoder().encode(JSON.stringify(value)).length;}
        item.continue();};}
      tx.oncomplete=()=>{db.close();resolve(result);};tx.onerror=()=>{db.close();reject(tx.error);};};})`);
}
async function readSaved(count, expected) {
  const encoded = await page.evaluate(`(async()=>{
    const bytes=new Uint8Array(await (await pdfStudioHost.pdf.save()).blob.arrayBuffer());let binary='';
    for(let offset=0;offset<bytes.length;offset+=32768)binary+=String.fromCharCode(...bytes.subarray(offset,offset+32768));
    return btoa(binary);})()`);
  const bytes = new Uint8Array(Buffer.from(encoded, 'base64'));
  const native = await PDFDocument.load(bytes);
  assert(native.getPageCount() === count, 'Saved page count changed');
  assert(native.getTitle() === 'Measured metadata only', 'Saved metadata revision was lost');
  const pdfjs = await import('pdfjs-dist/legacy/build/pdf.mjs');
  const loading = pdfjs.getDocument({
    data: bytes.slice(),
    isEvalSupported: false,
    useSystemFonts: false,
    standardFontDataUrl: new URL('../node_modules/pdfjs-dist/standard_fonts/', import.meta.url)
      .pathname,
  });
  try {
    const document = await loading.promise;
    const text = async (index) =>
      (await (await document.getPage(index)).getTextContent()).items
        .map((item) => item.str || '')
        .join(' ');
    assert((await text(1)).includes(expected), `Independent saved text readback lost ${expected}`);
    assert(
      (await text(count)).includes(`Untouched document content ${count}`),
      'Untouched last page content changed',
    );
  } finally {
    await loading.destroy();
  }
  return {
    bytes: bytes.byteLength,
    pages: count,
    firstPageText: expected,
    lastPagePreserved: true,
  };
}
async function verifyThumbnailPixels(count, path) {
  const regions = await page.evaluate(`(()=>{
    const layout=JSON.parse(pdfStudio.studioLayout()),pane=layout.find(item=>item.name==='pages-scroll');
    const buttons=new Map(layout.map(item=>[item.name,item]));
    return ${stateExpression}.pages.flatMap((item,index)=>{
      const button=buttons.get('page-'+item.id);if(!button||!pane)return [];
      // Native row's 56 x 72 thumbnail sits inside 8px button padding.
      const x=Math.ceil(button.x+8),y=Math.ceil(button.y+(button.height-72)/2);
      return button.width>0&&y>=pane.y&&y+72<=pane.y+pane.height&&x+56<=innerWidth
        ?[{page:index+1,x,y,width:56,height:72}]:[];
    });})()`);
  assert(regions.length >= Math.min(count, 2), 'Visible native thumbnail regions are missing');
  let result;
  for (let attempt = 0; attempt < 10; attempt++) {
    const shot = await page.screenshot(path);
    result = regions.map((region) => {
      let bluePixels = 0;
      for (let y = region.y; y < region.y + region.height; y++)
        for (let x = region.x; x < region.x + region.width; x++) {
          const [r, g, b] = shot.pixel(x, y);
          if (r >= 30 && r <= 80 && g >= 70 && g <= 130 && b >= 145 && b <= 210 && b > g + 40)
            bluePixels++;
        }
      return { page: region.page, bluePixels };
    });
    if (result.every((item) => item.bluePixels >= 20))
      return { framesChecked: attempt + 1, pages: result };
    await frames();
    await sleep(100);
  }
  assert(false, `Native thumbnails lost fixture content: ${JSON.stringify(result)}`);
}
async function activeRaster() {
  const view = await page.evaluate(viewExpression);
  const dpr = await page.evaluate('devicePixelRatio');
  const expected = Math.min(
    1500,
    Math.max(128, Math.ceil((view.activePreviewCssMaxSide * dpr * 1.25) / 128) * 128),
  );
  const actual = Math.max(view.activeImageWidth, view.activeImageHeight);
  assert(Number.isFinite(expected) && expected > 0, 'Native active preview demand is missing');
  assert(
    actual >= expected - 1 && actual <= 1500,
    `Active preview undersampled display: ${actual} for ${expected}`,
  );
  return {
    cssMaxSide: view.activePreviewCssMaxSide,
    dpr,
    width: view.activeImageWidth,
    height: view.activeImageHeight,
    expected,
  };
}
async function verifyAdaptivePreview(count, item) {
  const progress = (item.adaptivePreview = {});
  await page.evaluate("pdfStudioHost.dispatch({type:'page-layout',value:'single'})");
  await idle();
  const normal = await activeRaster();
  progress.normal = normal;
  await page.evaluate("pdfStudioHost.dispatch({type:'zoom',value:1.1})");
  await page.waitFor(`${viewExpression}.activeImageHeight>${normal.height}`, 60000);
  await idle();
  const zoomed = await activeRaster();
  progress.zoomed = zoomed;
  await page.resize(1280, 1200);
  await page.waitFor(`${viewExpression}.activeImageHeight>${zoomed.height}`, 60000);
  await idle();
  const enlarged = await activeRaster();
  progress.enlarged = enlarged;
  // Chromium's CDP-only DPR override changes devicePixelRatio but does not
  // dispatch media-query/resize events until a viewport resize. A one-pixel
  // height nudge exercises the real browser events, then restores identical
  // CSS bounds; this width-fitted page keeps the same logical draw size.
  await page.send('Emulation.setDeviceMetricsOverride', {
    width: 1280,
    height: 1201,
    deviceScaleFactor: 2,
    mobile: false,
  });
  await frames();
  await page.send('Emulation.setDeviceMetricsOverride', {
    width: 1280,
    height: 1200,
    deviceScaleFactor: 2,
    mobile: false,
  });
  await page.waitFor(`devicePixelRatio===2&&${viewExpression}.activeImageHeight>=1499`, 60000);
  await idle();
  const retina = await activeRaster();
  progress.retina = retina;
  assert(
    Math.abs(retina.cssMaxSide - enlarged.cssMaxSide) <= 1,
    'DPR verification must preserve the CSS page bounds',
  );
  await page.send('Emulation.setDeviceMetricsOverride', {
    width: 1280,
    height: 900,
    deviceScaleFactor: 1,
    mobile: false,
  });
  await page.evaluate("pdfStudioHost.dispatch({type:'zoom',value:2})");
  await idle();
  const canvas = await page.evaluate(
    "JSON.parse(pdfStudio.studioLayout()).find(item=>item.name==='document-canvas')",
  );
  await page.wheel(canvas.x + canvas.width / 2, canvas.y + canvas.height / 2, 0, 180);
  await idle();
  const before = await page.evaluate(viewExpression);
  assert(
    before.scrollY > 0 &&
      before.extentHeight > before.viewportHeight &&
      Math.abs(before.scrollY - (before.extentHeight - before.viewportHeight) / 2) > 5,
    'Native zoom/pan setup failed',
  );
  await page.evaluate(`(async()=>{
    const expected='Performance page 1 revision ${iterations}',text='Performance page 1 revision ${iterations + 1}';
    const run=__pdfPerformance.runs.find(run=>run.text===expected&&run.editable);
    if(!run)throw new Error('Missing pan-edit run');
    const result=await pdfStudioHost.pdf.apply([{type:'replace_text_run',page:0,run:run.index,expected_text:expected,text}]);
    __pdfPerformance.runs=result.runs;
  })()`);
  await idle();
  const after = await page.evaluate(viewExpression);
  assert(
    Math.abs(after.scrollY - before.scrollY) <= 1 && Math.abs(after.scrollX - before.scrollX) <= 1,
    `Native source edit reset pan: ${before.scrollX},${before.scrollY} -> ${after.scrollX},${after.scrollY}`,
  );
  assert((await page.evaluate(stateExpression)).zoom === 2, 'Native source edit reset zoom');
  await page.evaluate("pdfStudioHost.dispatch({type:'undo'})");
  await idle();
  await page.evaluate(`(async()=>{
    const result=await pdfStudioHost.pdf.inspect();__pdfPerformance.runs=result.runs;
    if(!result.runs.some(run=>run.text==='Performance page 1 revision ${iterations}'))throw new Error('Pan regression undo lost text');
  })()`);
  await page.evaluate(
    `pdfStudioHost.dispatch({type:'zoom',value:1});pdfStudioHost.dispatch({type:'page-layout',value:${JSON.stringify(count > 1 ? 'facing' : 'single')}})`,
  );
  await idle();
  return {
    normal,
    zoomed,
    enlarged,
    retina,
    panBefore: { x: before.scrollX, y: before.scrollY },
    panAfter: { x: after.scrollX, y: after.scrollY },
  };
}
function checkBudgets(stats, view) {
  assert(stats.render.pngAssets === 0, 'Editing/import persisted an eager page PNG');
  assert(
    stats.render.previewPages <= 8 && stats.render.previewBytes <= 32 * 1024 * 1024,
    'Preview pixel budget exceeded',
  );
  assert(stats.render.documents <= 3, 'Parsed renderer document budget exceeded');
  assert(
    stats.editor.entries <= stats.editor.limits.entries,
    'Parsed editor entry budget exceeded',
  );
  assert(
    stats.editor.inspectionBytes <= stats.editor.limits.inspectionBytes * stats.editor.entries,
    'Inspection cache budget exceeded',
  );
  assert(
    view.cachedPages <= view.cacheLimit && view.cachedBytes <= view.cacheByteLimit,
    'Native bitmap budget exceeded',
  );
}

try {
  for (const count of [1, largePages]) {
    const source = await fixture(count);
    const item = { pages: count, sourceBytes: source.size, edits: [] };
    report.fixtures.push(item);
    page = await open(site, { width: 1280, height: 900, network: true, initScript: workerProbe });
    report.browser = (await page.browser()).product;
    await page.waitFor(
      'globalThis.pdfStudioHost?.pdf?.performance && globalThis.pdfStudio?.studioPageView',
      180000,
    );
    await page.waitForView();
    await page.evaluate(`(()=>{
      const probe=globalThis.__pdfPerformance={pending:0,deliveries:0,pageDeliveries:{},runs:[]};
      const host=pdfStudioHost,dispatch=host.dispatch;
      host.dispatch=function(command){const data=typeof command==='string'?JSON.parse(command):command;
        if(data?.type==='view-pages'){probe.activeDemand=data.active;probe.demandRevision=data.revision;}
        if(!['view-pages','view-thumbnails'].includes(data?.type))return dispatch.call(host,command);
        probe.pending++;let result;try{result=dispatch.call(host,command);}catch(error){probe.pending--;throw error;}
        Promise.resolve(result).then(()=>probe.pending--,()=>probe.pending--);return result;};
      for(const method of ['studioSetPreview','studioSetPagePreview','studioSetThumbnail']){
        const original=pdfStudio[method];const wrapped=function(...args){probe.deliveries++;
          if(method==='studioSetPreview'&&probe.started!=null&&probe.firstPreviewMs==null)probe.firstPreviewMs=performance.now()-probe.started;
          if(method==='studioSetPagePreview')probe.pageDeliveries[args[0]]=(probe.pageDeliveries[args[0]]||0)+1;
          return original.apply(pdfStudio,args);};
        if(!Reflect.set(pdfStudio,method,wrapped))throw new Error('Native bridge cannot be observed');}
    })()`);
    let chooser;
    page.on('Page.fileChooserOpened', (event) => {
      chooser = event;
    });
    await page.send('Page.setInterceptFileChooserDialog', { enabled: true });
    const button = await page.evaluate(
      `JSON.parse(pdfStudio.studioLayout()).find(item=>item.name==='empty-import'&&item.width>0&&item.height>0)`,
    );
    assert(button, 'Native import action is missing');
    await page.click(button.x + button.width / 2, button.y + button.height / 2);
    for (let attempt = 0; !chooser && attempt < 100; attempt++) await sleep(50);
    assert(chooser?.backendNodeId, 'Native import did not open a file chooser');
    await page.evaluate('__pdfPerformance.started=performance.now()');
    const selected = await page.send('DOM.setFileInputFiles', {
      backendNodeId: chooser.backendNodeId,
      files: [source.file],
    });
    assert(!selected.error, 'PDF file selection failed');
    await page.send('Page.setInterceptFileChooserDialog', { enabled: false });
    await settled(`s.pages.length===${count}&&!!s.selectedId`);
    item.import = await idle();
    item.firstPreviewMs = await page.evaluate('__pdfPerformance.firstPreviewMs');
    assert(Number.isFinite(item.firstPreviewMs), 'Import did not deliver a native preview');
    item.importAssets = await storageInventory();
    assert(
      item.importAssets.count === 1 && item.importAssets.types['application/pdf'] === 1,
      'Import must retain exactly one source PDF',
    );
    assert(item.import.render.renders <= 4, 'Opening the document rendered offscreen pages');
    assert(item.import.render.workerStarts === 1, 'Import must start exactly one PDF.js worker');

    if (count > 1) {
      await page.evaluate("pdfStudioHost.dispatch({type:'page-layout',value:'facing'})");
      await settled("s.pageLayout==='facing'");
      await page.waitFor(
        `${viewExpression}.cachedPages>=1&&${viewExpression}.visible.length>=2`,
        60000,
      );
    }
    // Keep the real virtual Pages drawer mounted while editing, so cache
    // preservation covers its demand and not only the main canvas.
    const organize = await page.evaluate(
      "JSON.parse(pdfStudio.studioLayout()).find(item=>item.name==='nav-pages'&&item.width>0&&item.height>0)",
    );
    assert(organize, 'Native Pages navigation is missing');
    await page.click(organize.x + organize.width / 2, organize.y + organize.height / 2);
    await page.waitFor('JSON.parse(pdfStudio.studioPagesView()).cachedThumbnails>0', 60000);
    await idle();
    await page.evaluate(
      '(async()=>{const result=await pdfStudioHost.pdf.inspect();__pdfPerformance.runs=result.runs;})()',
    );
    const before = await idle();
    const unaffectedId = count > 1 ? (await page.evaluate(stateExpression)).pages[1].id : null;
    const unaffectedDeliveries = unaffectedId
      ? await page.evaluate(`__pdfPerformance.pageDeliveries[${JSON.stringify(unaffectedId)}]||0`)
      : 0;
    for (let iteration = 1; iteration <= iterations; iteration++) {
      item.edits.push(
        await page.evaluate(`(async()=>{
        const expected='Performance page 1 revision ${iteration - 1}',text='Performance page 1 revision ${iteration}';
        const run=__pdfPerformance.runs.find(run=>run.text===expected&&run.editable);
        if(!run)throw new Error('Missing editable text '+expected);
        const started=performance.now();const result=await pdfStudioHost.pdf.apply([{type:'replace_text_run',page:0,run:run.index,expected_text:expected,text}],{includeBytes:false});
        const elapsedMs=performance.now()-started;__pdfPerformance.runs=result.runs;
        if(!result.runs.some(run=>run.text===text))throw new Error('Edit result inspection is stale');
        const timings=(await pdfStudioHost.pdf.performance()).lastEdit;
        if(!timings||!Number.isFinite(timings.totalMs))throw new Error('Edit timings are missing');
        if(!(result.sourceBlob instanceof Blob))throw new Error('Missing lazy source revision');
        return {iteration:${iteration},elapsedMs,timings,checkpoint:result.checkpoint,sourceBytes:result.sourceBlob.size};})()`),
      );
      await idle();
      item.edits.at(-1).preview = await activeRaster();
      assert(
        Math.max(item.edits.at(-1).preview.width, item.edits.at(-1).preview.height) < 1500,
        'A normal viewport unnecessarily requested the full active preview cap',
      );
    }
    item.afterEdits = await idle();
    assert(
      item.afterEdits.render.workerStarts === before.render.workerStarts,
      'Repeated edits started additional PDF.js workers',
    );
    assert(
      item.afterEdits.editor.opens === before.editor.opens,
      'Repeated edits reparsed the immutable source',
    );
    assert(
      item.afterEdits.editor.checkpoints - before.editor.checkpoints === iterations,
      'Each edit must checkpoint exactly once',
    );
    assert(
      item.afterEdits.editor.incrementalCheckpoints > before.editor.incrementalCheckpoints,
      'Repeated ordinary edits never produced an incremental checkpoint',
    );
    assert(
      item.afterEdits.transport.fontBytesSent === before.transport.fontBytesSent,
      'Repeated edits retransferred an unchanged font configuration',
    );
    assert(
      item.afterEdits.storage.revisionWrites > before.storage.revisionWrites,
      'Repeated edits never persisted a shared-prefix revision',
    );
    assert(
      item.afterEdits.editor.sourceMaterializations === before.editor.sourceMaterializations,
      'Repeated edits materialized a complete cached worker source',
    );
    if (unaffectedId) {
      const deliveries = await page.evaluate(
        `__pdfPerformance.pageDeliveries[${JSON.stringify(unaffectedId)}]||0`,
      );
      assert(
        deliveries === unaffectedDeliveries,
        'Editing page one rerendered an unchanged visible sibling',
      );
    }
    item.adaptivePreview = await verifyAdaptivePreview(count, item);
    const beforeMetadata = await idle();
    await page.evaluate(
      "pdfStudioHost.pdf.apply([{type:'set_metadata',metadata:{title:'Measured metadata only'}}]).then(()=>true)",
    );
    item.afterMetadata = await idle();
    assert(
      item.afterMetadata.render.renders === beforeMetadata.render.renders,
      'Metadata-only edit triggered PDF rasterization',
    );
    assert(
      item.afterMetadata.editor.opens === beforeMetadata.editor.opens,
      'Metadata edit reparsed the editor',
    );
    for (const [command, expected] of [
      ['undo', iterations],
      ['undo', iterations - 1],
      ['redo', iterations],
      ['redo', iterations],
    ]) {
      await page.evaluate(`pdfStudioHost.dispatch({type:${JSON.stringify(command)}})`);
      await idle();
      const found = await page.evaluate(
        `(async()=>{const result=await pdfStudioHost.pdf.inspect();return result.runs.some(run=>run.text==='Performance page 1 revision ${expected}');})()`,
      );
      assert(found, `${command} did not restore the authoritative PDF text`);
    }
    item.readback = await readSaved(count, `Performance page 1 revision ${iterations}`);
    item.final = await idle();
    item.nativeView = await page.evaluate(viewExpression);
    item.nativePages = await page.evaluate('JSON.parse(pdfStudio.studioPagesView())');
    item.assets = await storageInventory();
    item.rendererWorkerStarts = await page.evaluate('__pdfRendererWorkerStarts');
    assert(
      item.rendererWorkerStarts === 1 && item.final.render.workerStarts === 1,
      'Source revisions must share one actual PDF.js worker',
    );
    assert(item.final.render.workerFailures === 0, 'PDF.js worker initialization failed');
    assert(!item.assets.types['image/png'], 'Native PDF edits persisted PNG assets');
    checkBudgets(item.final, item.nativeView);
    assert(item.nativePages.cachedThumbnails <= 128, 'Native thumbnail budget exceeded');
    item.thumbnailPixels = await verifyThumbnailPixels(
      count,
      `tmp/pdf-browser-performance-${count}.png`,
    );
    assert(page.errors.length === 0, `Browser errors: ${page.errors.join('\n')}`);
    item.passed = true;
    await page.close();
    page = null;
    await writeFile('tmp/pdf-browser-performance.json', `${JSON.stringify(report, null, 2)}\n`);
    console.log(
      `PDF ${count} pages: first preview ${item.firstPreviewMs.toFixed(1)} ms; edits ${item.edits.map((edit) => edit.elapsedMs.toFixed(1)).join(', ')} ms`,
    );
  }
  report.passed = true;
} catch (error) {
  failure = error;
  report.error = String(error.stack || error);
  if (page) {
    report.failureState = await page.evaluate(stateExpression).catch(() => null);
    report.failureView = await page.evaluate(viewExpression).catch(() => null);
    report.failurePreviewProbe = await page
      .evaluate(
        `({dpr:devicePixelRatio,
      activeDemand:globalThis.__pdfPerformance?.activeDemand,
      demandRevision:globalThis.__pdfPerformance?.demandRevision})`,
      )
      .catch(() => null);
    await page.screenshot('tmp/pdf-browser-performance-failure.png').catch(() => {});
  }
} finally {
  if (page) await page.close().catch(() => {});
  await writeFile('tmp/pdf-browser-performance.json', `${JSON.stringify(report, null, 2)}\n`);
  await rm(temporary, { recursive: true, force: true });
}
if (failure) throw failure;
console.log('Pdf Studio actual browser PDF performance regressions passed');
