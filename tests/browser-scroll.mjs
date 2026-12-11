#!/usr/bin/env node
// Real native ScrollViewer/VirtualizingStackPanel input against an authored
// 500-page project. No DOM scrolling substitute or synthetic native UI state.
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createCanvas } from '@napi-rs/canvas';
import { strToU8, zipSync } from 'fflate';
import { newDocument, newPage } from '../web/lib/model.js';
import { assert, open, sleep } from '../FerroUI/scripts/browser/harness.mjs';

const site = process.argv[2] || 'dist';
const inputs = await mkdtemp(join(tmpdir(), 'pdf-studio-scroll-'));
const stateExpression = 'JSON.parse(globalThis.pdfStudio.studioState())';
const layoutExpression = 'JSON.parse(globalThis.pdfStudio.studioLayout())';
const canvasExpression = 'JSON.parse(globalThis.pdfStudio.studioPageView())';
const pagesExpression = 'JSON.parse(globalThis.pdfStudio.studioPagesView())';
const workspaceExpression = 'JSON.parse(globalThis.pdfStudio.studioWorkspaceState())';
const report = { fixture: { pages: 500, assets: 1, width: 400, height: 566 }, stages: [] };
const failures = [];
let page;

const document = newDocument();
document.title = '500-page native scrolling fixture';
document.pages = Array.from({ length: 500 }, (_, index) =>
  newPage('scroll-fixture-asset', `Scrolling page ${index + 1}`, 400, 566),
);
const source = createCanvas(400, 566);
source.getContext('2d').fillStyle = '#fff';
source.getContext('2d').fillRect(0, 0, 400, 566);
const png = source.toBuffer('image/png');
const fixturePath = join(inputs, 'Native scrolling.pdfstudio');
await writeFile(
  fixturePath,
  zipSync({
    'document.json': strToU8(JSON.stringify(document)),
    'asset-types.json': strToU8(JSON.stringify({ 'scroll-fixture-asset': 'image/png' })),
    'assets/scroll-fixture-asset': png,
  }),
);

try {
  page = await open(site, { width: 1280, height: 900, network: true, navigate: false });
  page.on('Network.responseReceived', ({ response }) => {
    if (response.status >= 400) failures.push(`HTTP ${response.status}: ${response.url}`);
  });
  await page.navigate();
  await page.waitFor(
    `globalThis.pdfStudioHost && globalThis.pdfStudio?.studioPagesView && ${layoutExpression}.some(x=>x.name==='open-project')`,
    180_000,
  );
  await page.waitForView();

  const state = () => page.evaluate(stateExpression);
  const canvas = () => page.evaluate(canvasExpression);
  const pages = () => page.evaluate(pagesExpression);
  const workspace = () => page.evaluate(workspaceExpression);
  const content = (snapshot) =>
    JSON.stringify({
      title: snapshot.title,
      pages: snapshot.pages.map(({ id, name, width, height }) => ({ id, name, width, height })),
      comments: snapshot.comments,
      annotations: snapshot.annotations,
      export: snapshot.export,
      canUndo: snapshot.canUndo,
      canRedo: snapshot.canRedo,
      previewRevision: snapshot.previewRevision,
    });
  const selectedPages = (snapshot) =>
    snapshot.pages.filter((item) => item.selected).map((item) => item.id);
  async function frames(count = 2) {
    await page.evaluate(
      `new Promise(resolve=>{let left=${count};const next=()=>--left?requestAnimationFrame(next):resolve(true);requestAnimationFrame(next);})`,
    );
  }
  async function settled(predicate = 'true') {
    await page.waitFor(
      `(()=>{const s=${stateExpression};return !s.busy&&!s.error&&(${predicate});})()`,
      60_000,
    );
    await frames();
    return state();
  }
  async function previewsIdle() {
    await frames();
    await page.waitFor('globalThis.__scrollProbe.pendingPreviews===0', 60_000);
    await frames();
  }
  async function bounds(name) {
    const query = `${layoutExpression}.find(x=>x.name===${JSON.stringify(name)}&&x.width>0&&x.height>0&&x.x>=-1&&x.y>=-1&&x.x+x.width<=innerWidth+1&&x.y+x.height<=innerHeight+1)`;
    let previous;
    const end = Date.now() + 45_000;
    while (Date.now() < end) {
      await frames();
      const current = await page.evaluate(query);
      if (
        current &&
        previous &&
        ['x', 'y', 'width', 'height'].every((key) => Math.abs(current[key] - previous[key]) < 0.01)
      )
        return current;
      previous = current;
    }
    throw new Error(`Native control ${name} never reached stable visible bounds`);
  }
  async function click(name) {
    const rect = await bounds(name);
    await page.click(rect.x + rect.width / 2, rect.y + rect.height / 2);
  }
  async function touch(type, points, timestamp) {
    const result = await page.send('Input.dispatchTouchEvent', {
      type,
      ...(timestamp === undefined ? {} : { timestamp: timestamp / 1000 }),
      touchPoints: points.map((point, index) => ({
        id: index + 1,
        radiusX: 2,
        radiusY: 2,
        force: 1,
        ...point,
      })),
    });
    assert(!result.error, `Native touch input failed: ${JSON.stringify(result)}`);
  }
  async function tap(name) {
    const rect = await bounds(name);
    assert(rect.width >= 44 && rect.height >= 44, `${name} is not a 44px touch target`);
    await touch('touchStart', [{ x: rect.x + rect.width / 2, y: rect.y + rect.height / 2 }]);
    await touch('touchEnd', []);
    await sleep(100);
  }
  async function scrollTo(name, owner) {
    let previous;
    let pixelsPerWheelPixel = 1;
    let maxStep = 300;
    for (let attempt = 0; attempt < 20; attempt++) {
      const result = await page.evaluate(
        `(()=>{const all=${layoutExpression},view=all.find(x=>x.name===${JSON.stringify(owner)}),item=all.find(x=>x.name===${JSON.stringify(name)});if(!view||!item)return null;const top=Math.max(0,view.y),bottom=Math.min(innerHeight,view.y+view.height);return {ready:item.y>=top&&item.y+item.height<=bottom,fits:item.height<=bottom-top,x:view.x+view.width/2,y:(top+bottom)/2,itemY:item.y,delta:item.y+item.height/2-(top+bottom)/2};})()`,
      );
      assert(result, `Missing ${name} in ${owner}`);
      assert(result.fits, `${name} cannot fit in ${owner}`);
      if (result.ready) return bounds(name);
      // Align the target using measured native motion. A fixed minimum wheel
      // step can bounce a 96px row forever in a 113px phone viewport.
      if (previous) {
        const motion = previous.itemY - result.itemY;
        if (motion * previous.wheel > 0) {
          pixelsPerWheelPixel = Math.max(0.05, Math.min(20, motion / previous.wheel));
        }
        if (previous.delta * result.delta < 0) maxStep = Math.max(1, maxStep / 2);
      }
      const wheelDelta =
        Math.sign(result.delta) *
        Math.min(maxStep, Math.max(0.5, Math.abs(result.delta) / pixelsPerWheelPixel));
      previous = { itemY: result.itemY, delta: result.delta, wheel: wheelDelta };
      await page.wheel(result.x, result.y, 0, wheelDelta);
    }
    throw new Error(`${name} could not be reached in ${owner}`);
  }
  async function part(owner, name) {
    return page.evaluate(
      `(()=>{const all=${layoutExpression},host=all.find(x=>x.name===${JSON.stringify(owner)});return host&&all.find(x=>x.name===${JSON.stringify(name)}&&x.width>0&&x.height>0&&x.x>=host.x-1&&x.y>=host.y-1&&x.x+x.width<=host.x+host.width+1&&x.y+x.height<=host.y+host.height+1);})()`,
    );
  }
  async function dragScrollbar(owner, fraction) {
    assert(
      owner === 'document-scroll' || owner === 'pages-scroll',
      `No native scroll metrics for ${owner}`,
    );
    const requestedFraction = Math.max(0, Math.min(1, fraction));
    const bar = await part(owner, 'PART_VerticalScrollBar');
    assert(bar, `${owner} has no actual vertical native scrollbar`);
    await page.mouseMove(bar.x + bar.width / 2, bar.y + bar.height / 2);
    await sleep(200);
    const thumb = await part(owner, 'VerticalThumb');
    const up = await part(owner, 'PART_LineUpButton');
    const down = await part(owner, 'PART_LineDownButton');
    assert(thumb && up && down, `${owner} native scrollbar parts are missing`);
    const x = thumb.x + thumb.width / 2;
    const start = thumb.y + thumb.height / 2;
    const top = up.y + up.height + thumb.height / 2;
    const bottom = down.y - thumb.height / 2;
    const trackTravel = bottom - top;
    assert(trackTravel > 0, `${owner} scrollbar thumb has no usable travel`);
    // Endpoints exercise native clamping, not the rounded rendered thumb
    // centre: a subpixel track error can represent a whole document row.
    const endpointOvershoot = requestedFraction === 0 ? -8 : requestedFraction === 1 ? 8 : 0;
    const target = top + trackTravel * requestedFraction + endpointOvershoot;
    await page.mouseMove(x, start);
    await page.mouseDown(x, start);
    for (let step = 1; step <= 8; step++) {
      await page.send('Input.dispatchMouseEvent', {
        type: 'mouseMoved',
        x,
        y: start + ((target - start) * step) / 8,
        buttons: 1,
        pointerType: 'mouse',
      });
      await sleep(12);
    }
    await page.mouseUp(x, target);
    await frames();
    const native = await (owner === 'document-scroll' ? canvas() : pages());
    const nativeOffset = owner === 'document-scroll' ? native.scrollY : native.offset.y;
    const nativeExtent = owner === 'document-scroll' ? native.extentHeight : native.extent.height;
    const nativeViewport =
      owner === 'document-scroll' ? native.viewportHeight : native.viewport.height;
    const nativeRange = nativeExtent - nativeViewport;
    assert(nativeRange > 0, `${owner} native scroll range is empty`);
    const actualFraction = nativeOffset / nativeRange;
    const errorInTrackPixels = Math.abs(actualFraction - requestedFraction) * trackTravel;
    const drag = {
      owner,
      requestedFraction,
      actualFraction,
      nativeOffset,
      nativeRange,
      nativeExtent,
      nativeViewport,
      trackTravel,
      errorInTrackPixels,
      endpointOvershoot,
    };
    (report.scrollbarDrags ??= []).push(drag);
    // Pointer moves deliberately stay batched between native layouts. Track
    // must use each move once even before its thumb has been arranged again.
    assert(
      errorInTrackPixels <= 2,
      `${owner} thumb missed its requested position by more than 2 track pixels: ${JSON.stringify(drag)}`,
    );
    if (requestedFraction === 0 || requestedFraction === 1) {
      assert(
        Math.abs(nativeOffset - nativeRange * requestedFraction) <= 0.000001,
        `${owner} did not clamp to the exact native endpoint: ${JSON.stringify(drag)}`,
      );
    }
  }
  async function focusCanvas() {
    const rect = await bounds('document-canvas');
    // The page-layout gutter focuses the actual canvas without activating a
    // different page or hitting a review object.
    await page.click(rect.x + 4, rect.y + Math.min(60, rect.height / 2));
  }
  async function wheel(deltaY, modifiers = 0, deltaX = 0) {
    const rect = await bounds('document-canvas');
    const result = await page.send('Input.dispatchMouseEvent', {
      type: 'mouseWheel',
      x: rect.x + rect.width / 2,
      y: rect.y + rect.height / 2,
      deltaX,
      deltaY,
      modifiers,
      pointerType: 'mouse',
    });
    assert(!result.error, 'Native wheel dispatch failed');
    await frames();
  }
  async function openPages(touchInput = false) {
    await (touchInput ? tap('task-pages') : click('nav-pages'));
    await page.waitFor(
      `${workspaceExpression}.panel==='pages'&&${workspaceExpression}.panelVisible&&${pagesExpression}?.visible`,
      45_000,
    );
    await bounds('pages-scroll');
    await page.waitFor(
      `${pagesExpression}?.virtualizing&&${pagesExpression}.viewport.height>0&&${pagesExpression}.realizedCount>0`,
      45_000,
    );
  }
  async function closePages(touchInput = false) {
    await (touchInput ? tap('close-inspector') : click('close-inspector'));
    await page.waitFor(`!${workspaceExpression}.panelVisible`, 45_000);
    await frames();
  }
  async function visibleRows() {
    return page.evaluate(
      `(()=>{const all=${layoutExpression},view=all.find(x=>x.name==='pages-scroll');return !view?[]:all.filter(x=>x.name.startsWith('page-row-')&&x.y>=view.y&&x.y+x.height<=view.y+view.height&&x.x>=view.x&&x.x+x.width<=view.x+view.width).map(x=>({...x,id:x.name.slice('page-row-'.length)}));})()`,
    );
  }
  async function reachableRow(excludedId) {
    let row = (await visibleRows()).find((item) => item.id !== excludedId);
    if (row) return row;
    // A short viewport can stop between two rows. Use real scrolling to align
    // an intersecting realized row before requiring its complete touch target.
    const id = await page.evaluate(
      `(()=>{const all=${layoutExpression},view=all.find(x=>x.name==='pages-scroll');if(!view)return null;const row=all.filter(x=>x.name.startsWith('page-row-')&&x.name!==${JSON.stringify(`page-row-${excludedId}`)}&&x.y<view.y+view.height&&x.y+x.height>view.y).sort((a,b)=>Math.abs(a.y-view.y)-Math.abs(b.y-view.y))[0];return row?.name.slice('page-row-'.length);})()`,
    );
    assert(id, 'No realized row intersects the page-list viewport');
    // Align the complete 96px row, including its batch checkbox. The inner
    // page button is only 90px tall and can already fit while the row remains
    // clipped by 3px at either edge of a short phone viewport.
    await scrollTo(`page-row-${id}`, 'pages-scroll');
    await frames();
    row = (await visibleRows()).find((item) => item.id === id);
    assert(row, 'A complete page row cannot fit in the page-list viewport');
    return row;
  }
  async function checkCanvas(label) {
    const view = await canvas();
    const rect = await bounds('document-canvas');
    const host = await bounds('document-scroll');
    assert(
      view.backend === 'ferroui-logical-scroll',
      `${label}: canvas is not logically scrollable`,
    );
    assert(view.totalPages === 500, `${label}: document page count changed`);
    assert(
      view.cachedPages <= 12 && view.cachedBytes <= 64 * 1024 * 1024,
      `${label}: bitmap cache is unbounded`,
    );
    assert(
      view.renderedPages <= 12 && view.visible.length <= 12,
      `${label}: painting escaped the viewport`,
    );
    assert(view.scrollX >= -1 && view.scrollY >= -1, `${label}: negative native scroll offset`);
    assert(
      view.scrollY <= Math.max(0, view.extentHeight - view.viewportHeight) + 1,
      `${label}: offset exceeds native extent`,
    );
    assert(
      rect.height <= host.height + 1 && rect.width <= host.width + 1,
      `${label}: canvas was made document-sized`,
    );
    assert(
      Math.abs(rect.height - view.viewportHeight) <= 1 &&
        Math.abs(rect.width - view.viewportWidth) <= 1,
      `${label}: physical canvas and logical viewport disagree`,
    );
    return view;
  }
  async function checkReadingFooter() {
    const view = await canvas();
    const first = view.firstVisibleIndex + 1;
    const last = view.lastVisibleIndex + 1;
    const text = first === last ? `${first} / 500` : `${first}–${last} / 500`;
    const accessible =
      first === last
        ? `Viewing page ${first} of 500. Open page navigation and layout`
        : `Viewing pages ${first} through ${last} of 500. Open page navigation and layout`;
    await page.waitFor(
      `document.querySelector('[data-ferroui-name="page-position"]')?.getAttribute('aria-label')===${JSON.stringify(accessible)}`,
      45_000,
    );
    await page.waitFor(
      `(()=>{const all=${layoutExpression},button=all.find(x=>x.name==='page-position');return button&&all.some(x=>['TextBlock','AccessText'].includes(x.type)&&x.text===${JSON.stringify(text)}&&x.x>=button.x-1&&x.y>=button.y-1&&x.x+x.width<=button.x+button.width+1&&x.y+x.height<=button.y+button.height+1);})()`,
      45_000,
    );
  }
  async function checkList(label) {
    const view = await pages();
    assert(
      view?.visible && view.virtualizing && view.count === 500,
      `${label}: pages are not a native virtual list`,
    );
    assert(
      view.realizedCount > 0 && view.realizedCount <= 32,
      `${label}: realized ${view.realizedCount} page rows`,
    );
    assert(view.inertia && !view.chaining, `${label}: page-list scrolling policy changed`);
    assert(
      view.viewport.height > 0 && view.extent.height > view.viewport.height * 20,
      `${label}: list lacks a finite scrolling viewport`,
    );
    return view;
  }
  async function record(label) {
    report.stages.push({
      label,
      workspace: await workspace(),
      canvas: await checkCanvas(label),
      pages: await pages(),
    });
    await mkdir('tmp', { recursive: true });
    await writeFile('tmp/scroll-performance.json', `${JSON.stringify(report, null, 2)}\n`);
  }
  async function capture(name) {
    await sleep(700);
    await frames();
    await page.screenshot(`tmp/${name}-scroll-editor.png`);
  }

  // Observe existing public calls; every command/result and native bitmap is
  // forwarded unchanged. No controller internals or replacement UI are used.
  report.observation = await page.evaluate(`(()=>{
    const probe=globalThis.__scrollProbe={pendingPreviews:0,thumbnailCalls:0,thumbnailIds:new Set()};
    const host=globalThis.pdfStudioHost,dispatch=host.dispatch;
    host.dispatch=function(command){
      const data=typeof command==='string'?JSON.parse(command):command;
      if(!['view-pages','view-thumbnails'].includes(data?.type))return dispatch.call(host,command);
      probe.pendingPreviews++;
      let result;try{result=dispatch.call(host,command);}catch(error){probe.pendingPreviews--;throw error;}
      Promise.resolve(result).then(()=>probe.pendingPreviews--,()=>probe.pendingPreviews--);
      return result;
    };
    const runtime=globalThis.pdfStudio,original=runtime.studioSetThumbnail;
    const descriptor=Object.getOwnPropertyDescriptor(runtime,'studioSetThumbnail');
    const writable=!descriptor||descriptor.writable||!!descriptor.set;
    probe.thumbnailObservable=!!writable&&Reflect.set(runtime,'studioSetThumbnail',function(...args){
      probe.thumbnailCalls++;probe.thumbnailIds.add(args[0]);return original.apply(runtime,args);
    });
    return {thumbnailObservable:probe.thumbnailObservable};
  })()`);

  let chooser;
  page.on('Page.fileChooserOpened', (event) => {
    chooser = event;
  });
  await scrollTo('open-project', 'home-scroll');
  await page.send('Page.setInterceptFileChooserDialog', { enabled: true });
  try {
    await click('open-project');
    const deadline = Date.now() + 45_000;
    while (!chooser && Date.now() < deadline) await sleep(50);
    assert(chooser?.backendNodeId, 'Open project did not show the real file chooser');
    const selected = await page.send('DOM.setFileInputFiles', {
      backendNodeId: chooser.backendNodeId,
      files: [fixturePath],
    });
    assert(!selected.error, 'Could not select the authored scrolling project');
  } finally {
    await page.send('Page.setInterceptFileChooserDialog', { enabled: false });
  }
  await settled('s.pages.length===500&&!!s.selectedId');
  await page.evaluate(
    `(async()=>{await pdfStudioHost.dispatch({type:'page-layout',value:'continuous'});await pdfStudioHost.dispatch({type:'zoom',value:1});await pdfStudioHost.dispatch({type:'tool',tool:'select'});})()`,
  );
  await settled("s.pageLayout==='continuous'&&s.zoom===1&&s.tool==='select'");
  await page.waitFor(
    `${canvasExpression}.totalPages===500&&${canvasExpression}.visible.length>0`,
    30_000,
  );
  if (report.observation.thumbnailObservable) {
    await previewsIdle();
    const initialThumbnails = await page.evaluate('globalThis.__scrollProbe.thumbnailIds.size');
    assert(
      initialThumbnails > 0 && initialThumbnails <= 33,
      `Initial rendering generated ${initialThumbnails} thumbnails instead of visible demand`,
    );
    report.initialThumbnails = initialThumbnails;
    report.thumbnailCalls = await page.evaluate('globalThis.__scrollProbe.thumbnailCalls');
    console.log(`ok  500-page project opened with ${initialThumbnails} demand-loaded thumbnails`);
  }
  await previewsIdle();
  const baseline = content(await state());
  async function documentUnchanged(label) {
    const snapshot = await settled();
    assert(
      content(snapshot) === baseline,
      `${label}: a viewing gesture changed document content or history`,
    );
  }
  await record('desktop: imported 500-page project');

  const initial = await canvas();
  const initialState = await state();
  assert(
    await part('document-scroll', 'PART_VerticalScrollBar'),
    'Long document has no native Auto scrollbar',
  );
  for (let step = 0; step < 5; step++) await wheel(240);
  await page.waitFor(`${canvasExpression}.scrollY>${initial.scrollY + 20}`, 45_000);
  await previewsIdle();
  const scrolled = await canvas();
  assert(
    scrolled.layoutBuilds === initial.layoutBuilds,
    'Ordinary scrolling rebuilt the 500-page layout',
  );
  assert(scrolled.scrollUpdates > initial.scrollUpdates, 'Wheel did not reach the native offset');
  assert(
    (await state()).zoom === initialState.zoom &&
      (await state()).selectedId === initialState.selectedId,
    'Ordinary wheel zoomed or activated a different page',
  );
  for (let step = 0; step < 5; step++) await wheel(-240);
  await previewsIdle();
  const returned = await canvas();
  assert(
    Math.abs(returned.scrollY - initial.scrollY) <= 1,
    'Reverse wheel did not restore the native offset',
  );
  assert(
    returned.previewDeliveries === scrolled.previewDeliveries,
    'Backscroll re-rendered pages still held by the native bitmap cache',
  );
  assert(returned.layoutBuilds === initial.layoutBuilds, 'Backscroll rebuilt document geometry');
  const idleRequests = returned.previewRequests;
  await frames(8);
  assert(
    (await canvas()).previewRequests === idleRequests,
    'Idle painting repeatedly requested the same page previews',
  );
  await documentUnchanged('desktop wheel and cache reuse');
  await record('desktop: wheel and cached backscroll');

  const pageDown = await part('document-scroll', 'PART_PageDownButton');
  assert(pageDown && pageDown.height > 0, 'Native scrollbar page-down track is missing');
  await page.click(pageDown.x + pageDown.width / 2, pageDown.y + Math.min(30, pageDown.height / 2));
  await page.waitFor(`${canvasExpression}.scrollY>${returned.scrollY + 20}`, 45_000);
  const beforeDrag = await canvas();
  await dragScrollbar('document-scroll', 0.55);
  await page.waitFor(`${canvasExpression}.firstVisibleIndex>200`, 45_000);
  const afterDrag = await checkCanvas('desktop native scrollbar');
  assert(
    afterDrag.layoutBuilds === beforeDrag.layoutBuilds,
    'Scrollbar dragging rebuilt the page layout',
  );
  await checkReadingFooter();
  assert(
    (await state()).selectedId === initialState.selectedId,
    'Updating the visible-range footer changed the editing page',
  );
  await capture('desktop-native');
  await focusCanvas();
  await page.press('Home');
  await page.waitFor(`${canvasExpression}.scrollY<1`, 45_000);
  const home = await canvas();
  await page.press('PageDown');
  await page.waitFor(`${canvasExpression}.scrollY>${home.scrollY + 20}`, 45_000);
  await page.press('End');
  await page.waitFor(`${canvasExpression}.lastVisibleIndex===499`, 45_000);
  await page.press('Home');
  await page.waitFor(`${canvasExpression}.scrollY<1`, 45_000);
  assert(
    (await state()).selectedId === initialState.selectedId,
    'Multipage navigation keys changed the active page',
  );

  async function scrollBeyondSelectedFirstPage() {
    for (let step = 0; step < 40 && (await canvas()).firstVisibleIndex < 1; step++)
      await wheel(120);
    assert(
      (await canvas()).firstVisibleIndex === 1,
      'Could not reach the second-page reading range',
    );
    assert(
      (await state()).selectedId === initialState.selectedId,
      'Scrolling changed the selected first page',
    );
    await checkReadingFooter();
  }
  await scrollBeyondSelectedFirstPage();
  await click('previous-page');
  await page.waitFor(`${canvasExpression}.firstVisibleIndex===0`, 45_000);
  assert(
    (await state()).selectedId === initialState.selectedId,
    'Previous did not retain the already-selected first page',
  );
  await checkReadingFooter();
  await scrollBeyondSelectedFirstPage();
  async function goToPage(number) {
    const viewport = await canvas();
    await click('page-position');
    await page.waitFor(
      `${workspaceExpression}.panel==='view'&&${workspaceExpression}.panelVisible`,
      45_000,
    );
    await scrollTo('view-page-number', 'inspector-scroll');
    await click('view-page-number');
    await page.press('a', ['ctrl']);
    await page.type(String(number));
    await scrollTo('view-go-page', 'inspector-scroll');
    await click('view-go-page');
    // Closing a docked View pane changes page widths and reflows the canvas.
    // Assert the reading range only after that real layout and host echo settle.
    await page.waitFor(
      `!${workspaceExpression}.panelVisible&&Math.abs(${canvasExpression}.viewportWidth-${viewport.viewportWidth})<=1&&Math.abs(${canvasExpression}.viewportHeight-${viewport.viewportHeight})<=1`,
      45_000,
    );
    await settled(`s.selectedId===${JSON.stringify(document.pages[number - 1].id)}`);
    await frames();
  }
  await goToPage(1);
  await page.waitFor(
    `!${workspaceExpression}.panelVisible&&${canvasExpression}.firstVisibleIndex===0`,
    45_000,
  );
  assert(
    (await state()).selectedId === initialState.selectedId,
    'Go to page failed to reveal the already-selected first page',
  );
  await checkReadingFooter();
  await documentUnchanged('visible-range footer and same-page navigation');
  await record('desktop: reading range and explicit same-page reveal');

  // A previous page's caption touching the viewport boundary has no visible
  // area. Counting it makes Previous skip a page after an explicit navigation.
  await goToPage(397);
  assert((await canvas()).firstVisibleIndex === 396, 'Go to page counted a clipped previous page');
  await checkReadingFooter();
  await click('previous-page');
  await settled(`s.selectedId===${JSON.stringify(document.pages[395].id)}`);
  assert((await canvas()).firstVisibleIndex === 395, 'Previous skipped the adjacent reading page');
  await checkReadingFooter();
  await documentUnchanged('precise reading-page boundaries');
  await record('desktop: exact reading boundary and adjacent Previous');
  await goToPage(1);
  await page.waitFor(`${canvasExpression}.firstVisibleIndex===0`, 45_000);

  const zoomBefore = (await state()).zoom;
  const beforeZoomLayout = (await canvas()).layoutBuilds;
  await wheel(-120, 2);
  await page.waitFor(`${stateExpression}.zoom>${zoomBefore}`, 45_000);
  await previewsIdle();
  assert(
    (await canvas()).layoutBuilds > beforeZoomLayout,
    'Ctrl-wheel did not update zoom geometry',
  );
  await page.evaluate("pdfStudioHost.dispatch({type:'zoom',value:1})");
  await settled('s.zoom===1');
  await documentUnchanged('native scrollbar, keyboard and Ctrl-wheel');
  await record('desktop: native scrollbar and keyboard');

  await openPages();
  const listStart = await checkList('desktop initial page list');
  const activeBeforeList = (await state()).selectedId;
  const batchBeforeList = selectedPages(await state());
  await dragScrollbar('pages-scroll', 0.8);
  await page.waitFor(`${pagesExpression}.firstRealizedIndex>300`, 45_000);
  const listFar = await checkList('desktop far page list');
  assert(
    listFar.sourceRevision === listStart.sourceRevision &&
      listFar.selectionReveals === listStart.selectionReveals,
    'Scrolling replaced the list source or revealed the active page again',
  );
  assert(
    (await state()).selectedId === activeBeforeList,
    'Scrolling page thumbnails activated a different page',
  );
  const rows = await visibleRows();
  assert(rows.length > 0, 'No fully visible virtual page row is reachable');
  const row = rows.find((item) => item.id !== activeBeforeList);
  assert(row, 'No independent batch-selection target is visible');
  await click(`select-${row.id}`);
  await page.waitFor(
    `${stateExpression}.pages.find(x=>x.id===${JSON.stringify(row.id)}).selected`,
    45_000,
  );
  assert((await state()).selectedId === activeBeforeList, 'A batch checkbox activated its page');
  const batchAfterToggle = selectedPages(await state());
  assert(
    batchAfterToggle.length === batchBeforeList.length + 1,
    'Batch checkbox changed unrelated page selections',
  );
  await dragScrollbar('pages-scroll', 0.2);
  await page.waitFor(`${pagesExpression}.lastRealizedIndex<150`, 45_000);
  assert(
    JSON.stringify(selectedPages(await state())) === JSON.stringify(batchAfterToggle),
    'Recycling page rows changed batch selection',
  );
  await dragScrollbar('pages-scroll', 0.8);
  await page.waitFor(`${pagesExpression}.firstRealizedIndex>300`, 45_000);
  const targetRow = (await visibleRows())[0];
  await previewsIdle();
  const beforeThumbnail = await checkList('before targeted thumbnail');
  assert(beforeThumbnail.cachedThumbnails <= 128, 'Native thumbnail retention exceeded its bound');
  if (report.observation.thumbnailObservable) {
    const loaded = await page.evaluate(
      `globalThis.__scrollProbe.thumbnailIds.has(${JSON.stringify(targetRow.id)})`,
    );
    assert(loaded, 'A newly visible recycled page row did not request its thumbnail');
  }
  const canvasBeforeThumbnail = await canvas();
  await page.evaluate(`(async()=>{
    const bytes=Uint8Array.from(atob(${JSON.stringify(png.toString('base64'))}),c=>c.charCodeAt(0));
    const bitmap=await createImageBitmap(new Blob([bytes],{type:'image/png'}));
    const canvas=document.createElement('canvas');canvas.width=130;canvas.height=184;
    try{const context=canvas.getContext('2d');context.drawImage(bitmap,0,0,130,184);const pixels=context.getImageData(0,0,130,184).data;pdfStudio.studioSetThumbnail(${JSON.stringify(targetRow.id)},new Uint8Array(pixels.buffer,pixels.byteOffset,pixels.byteLength),130,184);}finally{bitmap.close();canvas.width=canvas.height=1;}
  })()`);
  await page.waitFor(`${pagesExpression}.rowRenders>${beforeThumbnail.rowRenders}`, 45_000);
  const afterThumbnail = await pages();
  const canvasAfterThumbnail = await canvas();
  assert(
    canvasAfterThumbnail.thumbnailInvalidations === canvasBeforeThumbnail.thumbnailInvalidations &&
      canvasAfterThumbnail.layoutBuilds === canvasBeforeThumbnail.layoutBuilds,
    'An offscreen thumbnail repainted or rebuilt the document canvas',
  );
  assert(
    afterThumbnail.rowRenders - beforeThumbnail.rowRenders <= beforeThumbnail.realizedCount,
    'One thumbnail refreshed unrelated page rows',
  );
  assert(
    afterThumbnail.sourceRevision === beforeThumbnail.sourceRevision &&
      afterThumbnail.selectionReveals === beforeThumbnail.selectionReveals,
    'A thumbnail replaced the list source or revealed selection',
  );
  assert(
    Math.abs(afterThumbnail.offset.y - beforeThumbnail.offset.y) <= 1,
    'A thumbnail reset the page-list scroll offset',
  );
  await capture('desktop-virtual-pages');
  await click(`page-${targetRow.id}`);
  await settled(`s.selectedId===${JSON.stringify(targetRow.id)}`);
  await page.waitFor(
    `${canvasExpression}.visible.some(x=>x.id===${JSON.stringify(targetRow.id)})`,
    45_000,
  );
  await documentUnchanged('virtual list recycling and selection');
  await record('desktop: virtual pages and targeted thumbnail');

  // Single-page keyboard navigation still selects/reveals a document page;
  // the virtual list must follow explicit selection without changing source.
  await page.evaluate("pdfStudioHost.dispatch({type:'page-layout',value:'single'})");
  await settled("s.pageLayout==='single'");
  await focusCanvas();
  const beforeReveal = await pages();
  await page.press('Home');
  await settled(`s.selectedId===${JSON.stringify(document.pages[0].id)}`);
  await page.waitFor(
    `${pagesExpression}.selectedIndex===0&&${pagesExpression}.firstRealizedIndex===0`,
    45_000,
  );
  await page.press('End');
  await settled(`s.selectedId===${JSON.stringify(document.pages[499].id)}`);
  await page.waitFor(
    `${pagesExpression}.selectedIndex===499&&${pagesExpression}.lastRealizedIndex===499`,
    45_000,
  );
  const revealed = await pages();
  assert(
    revealed.sourceRevision === beforeReveal.sourceRevision &&
      revealed.selectionReveals > beforeReveal.selectionReveals,
    'Explicit page navigation did not reveal selection in the same virtual source',
  );
  await closePages();
  await page.evaluate("pdfStudioHost.dispatch({type:'page-layout',value:'continuous'})");
  await settled("s.pageLayout==='continuous'");
  await focusCanvas();
  await page.press('Home');
  await page.waitFor(`${canvasExpression}.scrollY<1`, 45_000);
  await documentUnchanged('explicit selected-page reveal');

  // Reading can move far from the editing selection. Clicking that same
  // selected page in the virtual list must still navigate to it explicitly.
  await openPages();
  await page.waitFor(`${pagesExpression}.lastRealizedIndex===499`, 45_000);
  await click(`page-${document.pages[499].id}`);
  await page.waitFor(`${canvasExpression}.visible.some(item=>item.index===499)`, 45_000);
  assert(
    (await state()).selectedId === document.pages[499].id,
    'Revealing the selected page from Pages changed the editing selection',
  );
  await closePages();
  await focusCanvas();
  await page.press('Home');
  await page.waitFor(`${canvasExpression}.scrollY<1`, 45_000);
  await documentUnchanged('selected-page thumbnail navigation');

  async function flick(owner = 'document-canvas') {
    const rect = await bounds(owner);
    const x = rect.x + rect.width * 0.55;
    const start = rect.y + rect.height * 0.78;
    const end = rect.y + rect.height * 0.28;
    const trace = { owner, x, start, end, startedAt: Date.now(), samplePeriodMs: 16, samples: [] };
    (report.flicks ??= []).push(trace);
    // Timestamp real CDP input at the touch screen's sampling cadence. Awaiting
    // each browser acknowledgement can otherwise insert >40ms gaps, which the
    // native velocity tracker correctly interprets as a stopped finger. Keep
    // each event behind wall time, as in FerroUI's rendered swipe regression.
    let timestamp = trace.startedAt;
    await touch('touchStart', [{ x, y: start }], timestamp);
    for (let step = 1; step <= 8; step++) {
      await sleep(16);
      timestamp += trace.samplePeriodMs;
      await touch('touchMove', [{ x, y: start + ((end - start) * step) / 8 }], timestamp);
      trace.samples.push(Date.now() - trace.startedAt);
    }
    await sleep(trace.samplePeriodMs);
    timestamp += trace.samplePeriodMs;
    await touch('touchEnd', [], timestamp);
    trace.eventDurationMs = timestamp - trace.startedAt;
    trace.releasedAfter = Date.now() - trace.startedAt;
  }
  async function exerciseInertia(label) {
    const before = await canvas();
    const selected = (await state()).selectedId;
    await flick();
    const released = await canvas();
    await page.waitFor(
      `${canvasExpression}.inertiaActive&&${canvasExpression}.scrollY>${released.scrollY + 10}`,
      3000,
    );
    const coasting = await canvas();
    await page.waitFor(
      `!${canvasExpression}.inertiaActive&&!${canvasExpression}.gestureActive`,
      10_000,
    );
    const ended = await canvas();
    assert(
      ended.scrollY > coasting.scrollY &&
        ended.scrollY < ended.extentHeight - ended.viewportHeight - 100,
      `${label}: inertia failed to stop naturally away from the document boundary`,
    );
    assert(
      ended.gesturesEnded > before.gesturesEnded && ended.layoutBuilds === before.layoutBuilds,
      `${label}: native lifecycle or cached geometry changed during inertia`,
    );
    assert(
      (await state()).selectedId === selected,
      `${label}: a touch scroll activated another page`,
    );
    report.stages.push({ label: `${label}: natural inertia`, before, released, coasting, ended });

    await flick();
    await page.waitFor(`${canvasExpression}.inertiaActive`, 3000);
    const rect = await bounds('document-canvas');
    const point = { x: rect.x + 4, y: rect.y + rect.height / 2 };
    await touch('touchStart', [point]);
    await page.waitFor(`!${canvasExpression}.inertiaActive`, 3000);
    const stopped = await canvas();
    await sleep(200);
    assert(
      Math.abs((await canvas()).scrollY - stopped.scrollY) <= 1,
      `${label}: a new contact did not cancel native inertia`,
    );
    await touch('touchEnd', []);
    await documentUnchanged(`${label} native inertia`);
    report.stages.push({
      label: `${label}: inertia lifecycle`,
      before,
      released,
      coasting,
      ended,
      stopped,
    });
    await record(`${label}: inertia and new-contact cancellation`);
  }
  async function interruptHeldTouchWithSheet(drawing) {
    const before = await canvas();
    const selected = (await state()).selectedId;
    const rect = await bounds('document-canvas');
    const image = await page.evaluate('JSON.parse(globalThis.pdfStudio.studioImageBounds())');
    assert(image, 'No real page is available for the held-gesture regression');
    const start = drawing
      ? {
          x: image.x + image.width * 0.3,
          y: image.y + Math.min(image.height * 0.3, rect.height * 0.3),
        }
      : { x: rect.x + rect.width * 0.55, y: rect.y + rect.height * 0.7 };
    let held = start;
    await touch('touchStart', [start]);
    for (let step = 1; step <= 4; step++) {
      held = { x: start.x + (drawing ? step * 12 : 0), y: start.y + step * (drawing ? 12 : -16) };
      await sleep(16);
      await touch('touchMove', [held]);
    }
    if (!drawing)
      await page.waitFor(
        `${canvasExpression}.gestureActive&&${canvasExpression}.scrollY>${before.scrollY + 10}`,
        3000,
      );
    assert((await state()).annotations.length === 0, 'A held drawing committed before release');

    // A mouse is a separate input device: it opens/closes the real mobile
    // sheet while the original finger remains held on the canvas.
    await click('task-pages');
    await page.waitFor(
      `${workspaceExpression}.panel==='pages'&&${workspaceExpression}.panelVisible`,
      45_000,
    );
    const covered = await canvas();
    await click('close-inspector');
    await page.waitFor(`!${workspaceExpression}.panelVisible`, 45_000);
    const uncovered = await canvas();
    await touch('touchMove', [
      { x: held.x + (drawing ? 16 : 0), y: held.y + (drawing ? 16 : -32) },
    ]);
    await touch('touchEnd', []);
    await page.waitFor(
      `!${canvasExpression}.gestureActive&&!${canvasExpression}.inertiaActive`,
      3000,
    );
    await frames(8);
    const released = await canvas();
    assert(
      Math.abs(released.scrollY - uncovered.scrollY) <= 1 &&
        Math.abs(released.scrollX - uncovered.scrollX) <= 1,
      `${drawing ? 'Drawing' : 'Native drag'} resumed after its sheet was dismissed`,
    );
    assert(
      (await state()).selectedId === selected,
      'An interrupted gesture activated another page',
    );
    await documentUnchanged(
      drawing ? 'modal interruption of a held drawing' : 'modal interruption of a held native drag',
    );
    report.stages.push({
      label: drawing
        ? 'phone: sheet cancels held drawing'
        : 'phone: sheet cancels held native drag',
      before,
      covered,
      uncovered,
      released,
    });
  }
  await page.send('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 2 });
  await exerciseInertia('desktop touch');

  for (const viewport of [
    { name: 'phone', width: 390, height: 844 },
    { name: 'short-phone', width: 390, height: 300 },
  ]) {
    await page.resize(viewport.width, viewport.height);
    await page.waitFor(
      `${workspaceExpression}.width===${viewport.width}&&${workspaceExpression}.height===${viewport.height}`,
      45_000,
    );
    await page.evaluate("pdfStudioHost.dispatch({type:'zoom',value:1})");
    await settled('s.zoom===1');
    await openPages(true);
    await checkList(`${viewport.name} initial page list`);
    await dragScrollbar('pages-scroll', 0);
    await page.waitFor(`${pagesExpression}.firstRealizedIndex===0`, 45_000);
    await scrollTo(`page-${document.pages[0].id}`, 'pages-scroll');
    await tap(`page-${document.pages[0].id}`);
    await settled(`s.selectedId===${JSON.stringify(document.pages[0].id)}`);
    await page.waitFor(`!${workspaceExpression}.panelVisible`, 45_000);
    await openPages(true);
    const listBefore = await checkList(`${viewport.name} before touch scroll`);
    const batchBeforeTouch = selectedPages(await state());
    await flick('pages-scroll');
    await page.waitFor(`${pagesExpression}.offset.y>${listBefore.offset.y + 20}`, 45_000);
    // A second contact stops list inertia before testing row controls.
    const listRect = await bounds('pages-scroll');
    await touch('touchStart', [{ x: listRect.x + 3, y: listRect.y + listRect.height / 2 }]);
    // Cancel the interruption contact so it cannot click a row/checkbox.
    await touch('touchCancel', []);
    await frames();
    const listAfter = await checkList(`${viewport.name} after touch scroll`);
    assert(
      listAfter.sourceRevision === listBefore.sourceRevision &&
        listAfter.selectionReveals === listBefore.selectionReveals,
      'Touch list scrolling reset its source or selected-page reveal',
    );
    assert(
      (await state()).selectedId === document.pages[0].id,
      'Touch list scrolling activated a row',
    );
    assert(
      JSON.stringify(selectedPages(await state())) === JSON.stringify(batchBeforeTouch),
      'Touch list scrolling toggled a batch checkbox',
    );
    const row = await reachableRow(document.pages[0].id);
    for (const name of [`select-${row.id}`, `page-${row.id}`, 'page-options', 'select-all']) {
      const target = await bounds(name);
      assert(
        target.width >= 44 && target.height >= 44,
        `${viewport.name}: ${name} is not touch-sized`,
      );
    }
    await tap(`select-${row.id}`);
    await settled();
    assert(
      (await state()).selectedId === document.pages[0].id,
      'A mobile batch checkbox activated its page',
    );
    const beforeActions = await pages();
    await tap('page-options');
    for (const name of ['page-up', 'page-down', 'duplicate', 'delete', 'rotate']) {
      await scrollTo(name, 'page-actions-scroll');
      const target = await bounds(name);
      assert(
        target.width >= 44 && target.height >= 44,
        `${viewport.name}: page action ${name} is too small`,
      );
    }
    await tap('page-options');
    const afterActions = await checkList(`${viewport.name} restored page list`);
    assert(
      afterActions.sourceRevision === beforeActions.sourceRevision &&
        Math.abs(afterActions.offset.y - beforeActions.offset.y) <= 1,
      'Page actions discarded the virtual list position',
    );
    await capture(`${viewport.name}-virtual-pages`);
    await closePages(true);
    await documentUnchanged(`${viewport.name} page-list controls`);
    await record(`${viewport.name}: bounded virtual page list`);

    if (viewport.name === 'phone') {
      await exerciseInertia('phone touch');
      await focusCanvas();
      await page.press('Home');
      await page.waitFor(`${canvasExpression}.scrollY<1`, 45_000);
      await interruptHeldTouchWithSheet(false);
      await focusCanvas();
      await page.press('Home');
      await page.waitFor(`${canvasExpression}.scrollY<1`, 45_000);
      await page.evaluate("pdfStudioHost.dispatch({type:'tool',tool:'rectangle'})");
      await settled("s.tool==='rectangle'");
      await interruptHeldTouchWithSheet(true);
      const rect = await bounds('document-canvas');
      const centre = { x: rect.x + rect.width / 2, y: rect.y + Math.min(rect.height * 0.4, 200) };
      const beforePinch = (await state()).zoom;
      await touch('touchStart', [
        { x: centre.x - 35, y: centre.y },
        { x: centre.x + 35, y: centre.y },
      ]);
      for (let step = 1; step <= 6; step++) {
        await sleep(16);
        await touch('touchMove', [
          { x: centre.x - 35 - step * 6, y: centre.y },
          { x: centre.x + 35 + step * 6, y: centre.y },
        ]);
      }
      await touch('touchEnd', []);
      await page.waitFor(`${stateExpression}.zoom>${beforePinch * 1.2}`, 45_000);
      assert(!(await canvas()).inertiaActive, 'Pinch zoom left an inertial scroll running');
      await documentUnchanged('two-finger pinch while a drawing tool is selected');
      assert(
        (await state()).annotations.length === 0,
        'Two-finger navigation created an annotation',
      );
      await page.evaluate("pdfStudioHost.dispatch({type:'tool',tool:'select'})");
      await settled("s.tool==='select'");
      await capture('phone-native');
      await record('phone: pinch and annotation arbitration');
    }
  }
  await previewsIdle();
  await documentUnchanged('completed scrolling workflows');
  await record('completed');
  assert(failures.length === 0, `Browser resource failures: ${failures.join('\n')}`);
  assert(page.errors.length === 0, `Browser runtime errors: ${page.errors.join('\n')}`);
  console.log(
    'Pdf Studio native scrolling workflow passed (500 pages, bounded canvas and virtual list)',
  );
} catch (error) {
  if (page) {
    await page.screenshot('tmp/scroll-failure.png').catch(() => {});
    report.failure = String(error?.stack || error);
    report.browserErrors = [...page.errors];
    report.resourceFailures = [...failures];
    report.failureState = await page
      .evaluate(
        `({state:${stateExpression},canvas:${canvasExpression},pages:${pagesExpression},workspace:${workspaceExpression},layout:${layoutExpression}})`,
      )
      .catch(() => null);
    await mkdir('tmp', { recursive: true });
    await writeFile('tmp/scroll-performance.json', `${JSON.stringify(report, null, 2)}\n`);
    console.error(JSON.stringify(report.failureState, null, 2));
  }
  throw error;
} finally {
  await page?.close();
  await rm(inputs, { recursive: true, force: true });
}
