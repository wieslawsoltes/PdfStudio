#!/usr/bin/env node
// Real native mouse/keyboard input against the compiled UI and PDF worker.
// Geometry, identity, work counts and bridge reuse are deterministic gates;
// elapsed times are observations, never a hardware-dependent pass condition.
import { mkdtemp, mkdir, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { open, sleep, assert, colours } from '../FerroUI/scripts/browser/harness.mjs';
import { objectSelectionFixture } from './fixtures/pdf-object-selection-fixture.mjs';
import { objectPageGeometry, point } from '../web/lib/pdf-objects-geometry.js';

const stateExpression = 'JSON.parse(pdfStudio.studioState())';
const layoutExpression = 'JSON.parse(pdfStudio.studioLayout())';
const viewExpression = 'JSON.parse(pdfStudio.studioPageView())';
const workspaceExpression = 'JSON.parse(pdfStudio.studioWorkspaceState())';
const temporary = await mkdtemp(join(tmpdir(), 'pdf-studio-object-selection-'));
const report = { passed: false, stages: [], picks: [], marquees: [], dense: null };
let page, failure, chooser;
await mkdir('tmp', { recursive: true });

const state = () => page.evaluate(stateExpression);
const picking = () => page.evaluate(`${viewExpression}.objectPicking`);
const ids = (snapshot) => snapshot.pdfEditing.selectedObjectIds;
const sorted = (values) => [...values].sort();
const sameIds = (actual, expected) =>
  JSON.stringify(sorted(actual)) === JSON.stringify(sorted(expected));
const near = (actual, expected, tolerance = 0.02) =>
  actual.length === expected.length &&
  actual.every((value, i) => Math.abs(value - expected[i]) <= tolerance);
const selected = (snapshot) =>
  snapshot.pdfEditing.objects.filter((object) => ids(snapshot).includes(object.id));
const modifiers = { alt: 1, ctrl: 2, meta: 4, shift: 8 };
const modifierMask = (keys) => keys.reduce((mask, key) => mask | modifiers[key], 0);

async function frames() {
  await page.evaluate(
    'new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve(true))))',
  );
}
async function settled(predicate = 'true', timeout = 90_000) {
  await page.waitFor(
    `(()=>{const s=${stateExpression};return !s.busy&&(s.error||(s.pdfEditing.loaded&&(${predicate})));})()`,
    timeout,
  );
  const snapshot = await state();
  assert(!snapshot.error, `Application error: ${snapshot.error}`);
  await frames();
  return snapshot;
}
function rectExpression(name) {
  return `(()=>{const r=${layoutExpression}.find(x=>x.name===${JSON.stringify(name)}&&x.width>0&&x.height>0);return r?{...r,height:r.type==='Expander'?Math.min(r.height,44):r.height}:null;})()`;
}
async function rect(name) {
  const end = Date.now() + 45_000;
  let previous;
  while (Date.now() < end) {
    await frames();
    const current = await page.evaluate(rectExpression(name));
    const viewport = await page.evaluate('({width:innerWidth,height:innerHeight})');
    if (
      current &&
      current.x >= -1 &&
      current.y >= -1 &&
      current.x + current.width <= viewport.width + 1 &&
      current.y + current.height <= viewport.height + 1 &&
      previous &&
      ['x', 'y', 'width', 'height'].every((key) => Math.abs(current[key] - previous[key]) < 0.01)
    )
      return current;
    previous = current;
  }
  throw new Error(`Native control ${name} never reached stable visible bounds`);
}
async function activate(name) {
  const r = await rect(name);
  assert(r.width >= 44 && r.height >= 44, `${name} is not a 44-pixel native target`);
  await page.click(r.x + r.width / 2, r.y + r.height / 2);
}
async function scrollTo(name, owner = 'inspector-scroll') {
  let previous;
  let pixelsPerWheelPixel = 1;
  let maxStep = 300;
  for (let attempt = 0; attempt < 32; attempt++) {
    const p = await page.evaluate(
      `(()=>{const r=${rectExpression(name)},v=${layoutExpression}.find(x=>x.name===${JSON.stringify(owner)}&&x.width>0&&x.height>0);if(!r||!v)return null;const top=Math.max(0,v.y),bottom=Math.min(innerHeight,v.y+v.height);return {ready:r.y>=top-1&&r.y+r.height<=bottom+1,fits:r.height<=bottom-top,x:v.x+v.width/2,y:(top+bottom)/2,itemY:r.y,delta:r.y+r.height/2-(top+bottom)/2};})()`,
    );
    assert(p, `${name} or ${owner} is missing`);
    assert(p.fits, `${name} cannot fit in ${owner}`);
    if (p.ready) return;
    if (previous) {
      const motion = previous.itemY - p.itemY;
      if (motion * previous.wheel > 0)
        pixelsPerWheelPixel = Math.max(0.05, Math.min(20, motion / previous.wheel));
      if (previous.delta * p.delta < 0) maxStep = Math.max(1, maxStep / 2);
    }
    const wheel =
      Math.sign(p.delta) *
      Math.min(maxStep, Math.max(0.5, Math.abs(p.delta) / pixelsPerWheelPixel));
    previous = { itemY: p.itemY, delta: p.delta, wheel };
    await page.wheel(p.x, p.y, 0, wheel);
  }
  throw new Error(`${name} cannot be reached by native scrolling`);
}
async function panelAction(name) {
  await scrollTo(name);
  await activate(name);
}
async function expand(name, target) {
  if (await page.evaluate(`${layoutExpression}.some(x=>x.name===${JSON.stringify(target)})`))
    return;
  await panelAction(name);
  await page.waitFor(`${layoutExpression}.some(x=>x.name===${JSON.stringify(target)})`, 20_000);
}
async function choice(name, index) {
  await panelAction(name);
  await page.press('Home');
  for (let i = 0; i < index; i++) await page.press('ArrowDown');
  await page.press('Enter');
}
async function expectComboLabel(name, expected) {
  await scrollTo(name);
  const bounds = await rect(name);
  const labels = await page.evaluate(`(()=>{
    const box=${JSON.stringify(bounds)};
    return ${layoutExpression}.filter(item=>item.type==='TextBlock'&&item.width>0&&item.height>0&&
      item.x+item.width/2>=box.x&&item.x+item.width/2<=box.x+box.width&&
      item.y+item.height/2>=box.y&&item.y+item.height/2<=box.y+box.height).map(item=>item.text);
  })()`);
  assert(
    labels.includes(expected),
    `${name} shows ${JSON.stringify(labels)} instead of the selected object's label ${expected}`,
  );
  return expected;
}
async function checked(name, key, value) {
  if (((await state()).pdfEditing.draft[key] === 'true') !== value) await panelAction(name);
  await settled(`s.pdfEditing.draft[${JSON.stringify(key)}]===${JSON.stringify(String(value))}`);
}
async function filter(value) {
  const values = ['all', 'text', 'image', 'path', 'form', 'shading'];
  await expand('pdf-object-selection-section', 'pdf-object-selection-filter');
  await choice('pdf-object-selection-filter', values.indexOf(value));
  await settled(`s.pdfEditing.draft.objectSelectionFilter===${JSON.stringify(value)}`);
}
async function imageRect() {
  const end = Date.now() + 45_000;
  let previous;
  while (Date.now() < end) {
    await frames();
    const current = await page.evaluate('JSON.parse(pdfStudio.studioImageBounds())');
    if (
      current?.width > 100 &&
      current?.height > 100 &&
      previous &&
      ['x', 'y', 'width', 'height'].every((key) => Math.abs(current[key] - previous[key]) < 0.01)
    )
      return current;
    previous = current;
  }
  throw new Error('The rendered native page did not reach stable bounds');
}
async function screen(pdfPoint, geometry = null) {
  const r = await imageRect();
  const normalized = geometry
    ? point(geometry.pdfToView, pdfPoint)
    : [pdfPoint[0] / 600, 1 - pdfPoint[1] / 800];
  return [r.x + normalized[0] * r.width, r.y + normalized[1] * r.height];
}
async function mouse(type, location, keys = [], buttons = 0) {
  await page.send('Input.dispatchMouseEvent', {
    type,
    x: location[0],
    y: location[1],
    modifiers: modifierMask(keys),
    button: type === 'mouseMoved' ? 'none' : 'left',
    buttons,
    clickCount: type === 'mouseMoved' ? 0 : 1,
    pointerType: 'mouse',
  });
}
async function clickPdf(location, keys = [], geometry = null) {
  const target = await screen(location, geometry);
  report.lastPointer = { pdfPoint: location, screenPoint: target, modifiers: keys };
  await mouse('mouseMoved', target, keys);
  await mouse('mousePressed', target, keys, 1);
  await mouse('mouseReleased', target, keys);
  await frames();
  await sleep(100);
}
async function clearCanvas(geometry = null) {
  // Both ordinary pages have an unpainted right margin. On the rotated page,
  // use a PDF-space point far from its two authored rectangles.
  // Keep the dense page's final column farther away than the screen-space
  // proximity allowance, otherwise clearing would legitimately pick that cell.
  await clickPdf(geometry ? [490, 690] : [590, 390], [], geometry);
  return settled('s.pdfEditing.selectedObjectIds.length===0');
}
async function expectPick(
  label,
  location,
  expected,
  { clear = true, keys = [], geometry = null } = {},
) {
  if (clear) await clearCanvas(geometry);
  const before = await state();
  await clickPdf(location, keys, geometry);
  const after = await settled();
  assert(
    sameIds(ids(after), expected),
    `${label}: selected ${JSON.stringify(ids(after))}, expected ${JSON.stringify(expected)}`,
  );
  assert(
    after.pdfEditing.sourceId === before.pdfEditing.sourceId,
    `${label}: selection mutated the PDF`,
  );
  report.picks.push({ label, pdfPoint: location, ids: ids(after), picking: await picking() });
  console.log(`ok  ${label}`);
  return after;
}
async function beginDrag(fromPdf, toPdf, keys = [], moveKeys = keys) {
  const from = await screen(fromPdf),
    to = await screen(toPdf);
  await mouse('mouseMoved', from, keys);
  await mouse('mousePressed', from, keys, 1);
  for (let i = 1; i <= 8; i++) {
    await mouse(
      'mouseMoved',
      [from[0] + ((to[0] - from[0]) * i) / 8, from[1] + ((to[1] - from[1]) * i) / 8],
      moveKeys,
      1,
    );
    await sleep(16);
  }
  await frames();
  return to;
}
async function marquee(label, from, to, expected, keys = []) {
  const before = await state();
  const endpoint = await beginDrag(from, to, keys);
  await mouse('mouseReleased', endpoint, keys);
  const after = await settled();
  assert(
    sameIds(ids(after), expected),
    `${label}: selected ${JSON.stringify(ids(after))}, expected ${JSON.stringify(expected)}`,
  );
  assert(
    after.pdfEditing.sourceId === before.pdfEditing.sourceId,
    `${label}: marquee mutated PDF content`,
  );
  report.marquees.push({
    label,
    from,
    to,
    modifiers: keys,
    ids: ids(after),
    picking: await picking(),
  });
  console.log(`ok  ${label}`);
  return after;
}
async function pickFile(control, file) {
  chooser = null;
  await page.send('Page.setInterceptFileChooserDialog', { enabled: true });
  try {
    await activate(control);
    const end = Date.now() + 15_000;
    while (!chooser && Date.now() < end) await sleep(50);
    assert(chooser?.backendNodeId, `${control} did not open the native file chooser`);
    await page.send('DOM.setFileInputFiles', {
      backendNodeId: chooser.backendNodeId,
      files: [file],
    });
  } finally {
    await page.send('Page.setInterceptFileChooserDialog', { enabled: false });
  }
}
async function capture(label) {
  await frames();
  const shot = await page.screenshot(`tmp/object-selection-${label}.png`);
  assert(colours(shot) > 50, `${label}: the native editor did not render`);
  report.stages.push({
    label,
    selection: ids(await state()),
    imageBounds: await imageRect(),
    picking: await picking(),
  });
}
function pathAt(objects, x, y, paint = 'fill', depth = 0) {
  const object = objects.find(
    (object) =>
      object.kind === 'path' &&
      object.depth === depth &&
      object.path?.paint === paint &&
      object.path.segments[0]?.type === 'move' &&
      near(object.path.segments[0].to, [x, y]),
  );
  assert(object, `Missing authored ${paint} path at ${x}, ${y} (depth ${depth})`);
  return object;
}

try {
  const fixture = await objectSelectionFixture();
  const input = join(temporary, 'Precision object selection.pdf');
  await writeFile(input, fixture.bytes);
  report.fixture = { pages: 3, bytes: fixture.bytes.byteLength, denseCount: fixture.denseCount };
  page = await open(process.argv[2] || 'dist', { width: 1440, height: 1000, navigate: false });
  page.on('Page.fileChooserOpened', (value) => {
    chooser = value;
  });
  await page.navigate();
  await page.waitFor(
    `globalThis.pdfStudioHost&&globalThis.pdfStudio?.studioLayout&&${stateExpression}.projectLibrary.available`,
    120_000,
  );
  // Observe the existing native bridge without changing, synthesizing or
  // suppressing commands. This catches feedback from programmatic control
  // binding after a genuine canvas selection (including paginated lists).
  await page.evaluate(`(()=>{
    const host=pdfStudioHost, dispatch=host.dispatch;
    globalThis.__objectSelectionCommands=[];
    host.dispatch=function(command){
      const value=typeof command==='string'?JSON.parse(command):command;
      if(value.type?.startsWith('pdf-object-')){
        __objectSelectionCommands.push({type:value.type,id:value.id,ids:value.ids,
          candidates:value.candidates,pageIndex:value.pageIndex,
          objectRevision:value.objectRevision,selectionRevision:value.selectionRevision});
        if(__objectSelectionCommands.length>32)__objectSelectionCommands.shift();
      }
      return dispatch.apply(this,arguments);
    };
  })()`);
  await page.waitFor(
    `(()=>{const splash=document.querySelector('.ferroui-splash');return !splash||(splash.classList.contains('splash-close')&&getComputedStyle(splash).display==='none');})()`,
    30_000,
  );
  await pickFile('empty-import', input);
  await page.waitFor(`${stateExpression}.pages.length===3&&!${stateExpression}.busy`, 90_000);
  await activate('nav-edit');
  const initial = await settled('s.pdfEditing.pageIndex===0&&s.pdfEditing.objects.length>15');
  assert(initial.pageLayout === 'single', 'Fresh test profile must use single-page display');
  await panelAction('pdf-object-mode');
  await settled("s.tool==='pdf-object'");
  const objects = initial.pdfEditing.objects;
  const ringBackground = pathAt(objects, 40, 600),
    ring = pathAt(objects, 60, 620, 'fill_even_odd');
  const diagonal = pathAt(objects, 250, 620, 'stroke'),
    dashed = pathAt(objects, 240, 600, 'stroke');
  const image = objects.find((object) => object.kind === 'image'),
    imageBackground = pathAt(objects, 420, 615);
  const clipped = pathAt(objects, 30, 400),
    clipBackground = pathAt(objects, 40, 410);
  const outline = pathAt(objects, 240, 430, 'stroke'),
    textBackground = pathAt(objects, 410, 470);
  const text = objects.find((object) => object.kind === 'text' && object.text === 'A    B');
  const overlap = [pathAt(objects, 40, 220), pathAt(objects, 60, 240), pathAt(objects, 80, 260)];
  const group = objects.find((object) => object.kind === 'form' && object.depth === 0);
  const inner = objects.find((object) => object.kind === 'form' && object.parent_id === group?.id);
  const innerLeaf = objects.find(
    (object) => object.kind === 'path' && object.parent_id === inner?.id,
  );
  const outerLeaf = objects.find(
    (object) => object.kind === 'path' && object.parent_id === group?.id,
  );
  const clippedGroupChild = pathAt(objects, 320, 270, 'fill', 1);
  const alphaPaints = objects.filter(
    (object) => object.kind === 'path' && near(object.path?.segments[0]?.to || [], [440, 220]),
  );
  const opaque = alphaPaints.find((object) => object.visible),
    invisible = alphaPaints.find((object) => !object.visible);
  const first = pathAt(objects, 40, 60),
    second = pathAt(objects, 170, 60);
  assert(
    image && text && innerLeaf && outerLeaf && opaque && invisible,
    'The fixture lost required authored object types',
  );
  assert(text.hit.quads.length === 2, 'Text picking must expose two nonspace glyphs');
  assert(
    dashed.hit.stroke.dash.length === 2 && clipped.hit.clip_id != null,
    'Dash and clipping metadata are missing',
  );
  assert(
    invisible.editable && !invisible.visible,
    'Zero-alpha paint must stay inspectable without becoming a canvas hit',
  );

  await expectPick('even-odd ring paint', [75, 680], [ring.id]);
  await expectPick('ring hole passes through to lower paint', [120, 680], [ringBackground.id]);
  await expectPick('diagonal stroke centerline', [320, 680], [diagonal.id]);
  await expectPick('diagonal AABB corner remains empty', [260, 730], []);
  await expectPick('painted dash segment', [250, 600], [dashed.id]);
  await expectPick('dash gap remains empty', [270, 600], []);
  await expectPick('closed stroke border', [240, 490], [outline.id]);
  await expectPick('closed stroke interior remains empty', [310, 490], []);
  await expectPick('transformed image quad', [492.5, 687.5], [image.id]);
  await expectPick('sheared image AABB corner passes through', [550, 635], [imageBackground.id]);
  await expectPick('clipped fill paint', [75, 490], [clipped.id]);
  await expectPick('even-odd clipping hole passes through', [120, 490], [clipBackground.id]);
  const [aQuad, bQuad] = text.hit.quads;
  const glyphPoint = [(aQuad[0][0] + aQuad[2][0]) / 2, (aQuad[0][1] + aQuad[2][1]) / 2];
  const spacePoint = [(aQuad[1][0] + bQuad[0][0]) / 2, glyphPoint[1]];
  await expectPick('text glyph stays above background paint', glyphPoint, [text.id]);
  await expectPick('text spaces pass through to background', spacePoint, [textBackground.id]);
  const alpha = await expectPick(
    'zero-alpha paint cannot steal selection',
    [500, 290],
    [opaque.id],
  );
  assert(
    !alpha.pdfEditing.objectHitStackIds.includes(invisible.id),
    'Invisible paint leaked into the overlap stack',
  );
  await capture('geometry');

  await expectPick('overlap frontmost paint', [100, 290], [overlap[2].id]);
  assert(
    (await state()).pdfEditing.objectHitStackIds.length === 3,
    'Overlap stack must contain all three painted objects',
  );
  await expand('pdf-object-selection-section', 'pdf-object-selection-filter');
  report.overlapInspector = {
    initialLabel: await expectComboLabel(
      'pdf-object-hit-stack',
      `${objects.indexOf(overlap[2]) + 1} · Shape`,
    ),
  };
  await expectPick('Alt cycles to the next paint', [100, 290], [overlap[1].id], {
    clear: false,
    keys: ['alt'],
  });
  await expectPick('Alt reaches the back paint', [100, 290], [overlap[0].id], {
    clear: false,
    keys: ['alt'],
  });
  await expectPick('Shift+Alt reverses overlap cycling', [100, 290], [overlap[1].id], {
    clear: false,
    keys: ['shift', 'alt'],
  });
  await choice('pdf-object-hit-stack', 0);
  const beforeKeyboardCycle = await settled(
    `s.pdfEditing.selectedObjectIds.length===1&&s.pdfEditing.selectedObjectIds[0]===${JSON.stringify(overlap[2].id)}`,
  );
  report.overlapInspector.keyboardLabels = [];
  for (const object of [overlap[1], overlap[0]]) {
    // Both changes use the same focused closed ComboBox. Replacing it on every
    // selection would lose focus and send the second arrow to another control.
    await page.press('ArrowDown');
    const keyboardSelected = await settled(
      `(s.pdfEditing.selectedObjectIds.length===1&&s.pdfEditing.selectedObjectIds[0]===${JSON.stringify(object.id)})||s.pdfEditing.sourceId!==${JSON.stringify(beforeKeyboardCycle.pdfEditing.sourceId)}`,
      20_000,
    );
    assert(
      sameIds(ids(keyboardSelected), [object.id]) &&
        keyboardSelected.pdfEditing.sourceId === beforeKeyboardCycle.pdfEditing.sourceId,
      'Successive native overlap choices lost focus or modified PDF content',
    );
    report.overlapInspector.keyboardLabels.push(
      await expectComboLabel('pdf-object-hit-stack', `${objects.indexOf(object) + 1} · Shape`),
    );
  }
  console.log('ok  overlap labels and successive native keyboard choices');

  // Keep keyboard focus on the closed native filter while hovering the page.
  // A filter change must retire the old hover without needing a pointer move.
  await filter('all');
  await mouse('mouseMoved', await screen([75, 680]));
  await frames();
  assert((await picking()).hoverId === ring.id, 'The ring did not establish the hover preview');
  await page.press('ArrowDown');
  await settled("s.pdfEditing.draft.objectSelectionFilter==='text'");
  assert((await picking()).hoverId === null, 'Changing the filter retained an excluded hover');
  await page.press('ArrowUp');
  await settled("s.pdfEditing.draft.objectSelectionFilter==='all'");
  report.hoverFilterInvalidation = true;
  console.log('ok  keyboard filter change invalidates stationary-pointer hover');

  await filter('image');
  await expectPick('native image filter excludes paths', [75, 680], []);
  await expectPick('native image filter accepts image quads', [492.5, 687.5], [image.id]);
  await filter('text');
  await expectPick('native text filter retains glyph coverage', glyphPoint, [text.id]);
  await expectPick('native text filter does not turn spaces into paint', spacePoint, []);
  await filter('form');
  await expectPick('group filter promotes nested painted content', [355, 305], [group.id]);
  await expectPick('clipped-out child does not create group paint', [325, 275], []);
  await clearCanvas();
  await marquee(
    'group enclosure counts painted descendants across clipping holes',
    [275, 325],
    [375, 225],
    [group.id],
  );
  await clearCanvas();
  await marquee(
    'group crossing accepts a partially intersected painted descendant',
    [375, 325],
    [345, 295],
    [group.id],
  );
  await filter('all');
  await expectPick(
    'normal selection drills to the nested painted leaf',
    [355, 305],
    [innerLeaf.id],
  );
  await panelAction('pdf-object-select-parent');
  await settled(
    `s.pdfEditing.selectedObjectIds.length===1&&s.pdfEditing.selectedObjectIds[0]===${JSON.stringify(inner.id)}`,
  );
  await panelAction('pdf-object-isolate');
  await settled(`s.pdfEditing.objectIsolationId===${JSON.stringify(inner.id)}`);
  await expectPick('inner-group isolation excludes sibling paint', [295, 250], []);
  await expectPick('inner-group isolation retains its child', [355, 305], [innerLeaf.id]);
  await panelAction('pdf-object-exit-isolation');
  await settled(`s.pdfEditing.objectIsolationId===${JSON.stringify(group.id)}`);
  await expectPick(
    'exiting one isolation level exposes the outer sibling',
    [295, 250],
    [outerLeaf.id],
  );
  await expectPick('outer-group isolation excludes page paint', [75, 680], []);
  await panelAction('pdf-object-exit-isolation');
  await settled('s.pdfEditing.objectIsolationId===null');
  await expectPick('empty space in a sparse Form bounding box is not paint', [325, 280], []);
  await capture('groups');

  await marquee('left-to-right partially enclosed shape is excluded', [30, 145], [100, 80], []);
  await marquee('right-to-left crossing selects touched paint', [100, 145], [30, 80], [first.id]);
  await marquee(
    'left-to-right enclosure selects the complete shape',
    [30, 145],
    [145, 45],
    [first.id],
  );
  await marquee(
    'right-to-left crossing selects the second shape',
    [230, 145],
    [190, 80],
    [second.id],
  );
  await marquee(
    'Shift adds an enclosed shape',
    [30, 145],
    [145, 45],
    [first.id, second.id],
    ['shift'],
  );
  await expectPick(
    'clicking a selected member preserves the multiple selection',
    [85, 95],
    [first.id, second.id],
    { clear: false },
  );
  await marquee('Alt subtracts an enclosed shape', [30, 145], [145, 45], [second.id], ['alt']);
  const beforeCancel = await state();
  let endpoint = await beginDrag([30, 145], [145, 45]);
  await capture('marquee');
  await page.press('Escape');
  await mouse('mouseReleased', endpoint);
  const cancelled = await settled();
  assert(
    sameIds(ids(cancelled), ids(beforeCancel)) &&
      cancelled.pdfEditing.sourceId === beforeCancel.pdfEditing.sourceId,
    'Escape must cancel the pending marquee without changing selection or PDF',
  );
  report.marquees.push({
    label: 'Escape cancellation',
    ids: ids(cancelled),
    sourceUnchanged: true,
  });

  await checked('pdf-object-snap', 'objectSnap', true);
  await expectPick('snap source shape', [85, 95], [first.id]);
  const beforeSnap = await state();
  endpoint = await beginDrag([85, 95], [123, 95]);
  const snapPreview = await picking();
  assert(
    snapPreview.snapGuides?.some((guide) => guide.axis === 0),
    'A near-alignment move must expose a native horizontal-axis snap guide',
  );
  assert(!snapPreview.snapLimitReached, 'Small-fixture snapping unexpectedly exhausted its budget');
  assert(
    (await state()).pdfEditing.sourceId === beforeSnap.pdfEditing.sourceId,
    'Drag preview must not commit before pointer release',
  );
  await capture('snap');
  await mouse('mouseReleased', endpoint);
  const snapped = await settled(
    `s.pdfEditing.sourceId!==${JSON.stringify(beforeSnap.pdfEditing.sourceId)}&&s.pdfEditing.selectedObjectIds.length===1`,
  );
  assert(
    near(selected(snapped)[0].bounds, [80, 60, 170, 130], 0.15),
    `Smart snapping did not align the moving edge: ${selected(snapped)[0].bounds}`,
  );
  report.snapping = {
    preview: snapPreview,
    requestedDx: 38,
    committedBounds: selected(snapped)[0].bounds,
  };

  // Undo changes the native source revision while a real pointer owns a
  // marquee capture. Its eventual release must not apply the stale gesture.
  endpoint = await beginDrag([30, 145], [230, 45]);
  await page.press('z', ['ctrl']);
  const afterUndo = await settled(
    `s.pdfEditing.sourceId===${JSON.stringify(beforeSnap.pdfEditing.sourceId)}`,
  );
  const undoSelection = ids(afterUndo);
  await mouse('mouseReleased', endpoint);
  const afterStaleRelease = await settled();
  assert(
    afterStaleRelease.pdfEditing.sourceId === beforeSnap.pdfEditing.sourceId &&
      sameIds(ids(afterStaleRelease), undoSelection),
    'A marquee captured against an obsolete source revision survived Undo',
  );
  report.staleGesture = { sourceChangedDuringCapture: true, releasePreservedUndoSelection: true };
  console.log('ok  smart move snapping, Escape and stale-revision gesture cancellation');

  // Alt held during movement bypasses snap; Alt at press is deliberately not
  // used because it is the separate overlap-cycling gesture.
  await expectPick('restored shape before snap bypass', [85, 95], [first.id]);
  endpoint = await beginDrag([85, 95], [123, 95], [], ['alt']);
  const bypass = await picking();
  assert(!bypass.snapGuides?.length, 'Alt movement must hide alignment guides');
  await mouse('mouseReleased', endpoint, ['alt']);
  const unsnapped = await settled(
    `s.pdfEditing.sourceId!==${JSON.stringify(beforeSnap.pdfEditing.sourceId)}&&s.pdfEditing.selectedObjectIds.length===1`,
  );
  assert(
    near(selected(unsnapped)[0].bounds, [78, 60, 168, 130], 0.15),
    'Alt movement did not preserve the unsnapped pointer displacement',
  );
  report.snapping.altBypassBounds = selected(unsnapped)[0].bounds;
  await page.press('z', ['ctrl']);
  await settled(`s.pdfEditing.sourceId===${JSON.stringify(beforeSnap.pdfEditing.sourceId)}`);

  // The clipped child is geometrically near an alignment anchor but paints
  // nothing. Its bounds must not attract movement; a nearby painted target may.
  await expectPick('restored shape before clipping-aware snap', [85, 95], [first.id]);
  const beforeClippedSnap = await state();
  endpoint = await beginDrag([85, 95], [284.5, 95]);
  const clippedSnap = await picking();
  const clippedChildKey = objects.indexOf(clippedGroupChild);
  assert(
    clippedSnap.snapGuides?.some((guide) => guide.axis === 0),
    'The clipping-aware snap preview lost nearby painted alignment targets',
  );
  assert(
    !clippedSnap.snapGuides.some((guide) => guide.key === clippedChildKey),
    'An object wholly inside a clipping hole attracted the movement snap',
  );
  assert(
    !clippedSnap.snapLimitReached,
    'Small clipping-aware snap preview unexpectedly exhausted its work budget',
  );
  report.snapping.clippedChild = {
    id: clippedGroupChild.id,
    key: clippedChildKey,
    preview: clippedSnap,
  };
  await page.press('Escape');
  await mouse('mouseReleased', endpoint);
  const clippedSnapCancelled = await settled();
  assert(
    clippedSnapCancelled.pdfEditing.sourceId === beforeClippedSnap.pdfEditing.sourceId &&
      sameIds(ids(clippedSnapCancelled), ids(beforeClippedSnap)),
    'Escape did not cancel the clipping-aware movement preview',
  );
  console.log('ok  clipped-out paint does not attract snapping');

  await clearCanvas();
  await page.press('PageDown');
  const dense = await settled(
    `s.pdfEditing.pageIndex===1&&s.pdfEditing.objects.length===${fixture.denseCount}`,
    120_000,
  );
  assert(
    (await picking()).indexedObjects === fixture.denseCount,
    'Dense page did not build one native index for all paint occurrences',
  );
  const densePoint = [20 + 64 * 4.375 + 1.25, 30 + 32 * 11.5 + 2.5];
  const denseCell = pathAt(dense.pdfEditing.objects, densePoint[0] - 1.25, densePoint[1] - 2.5);
  const denseScreen = await screen(densePoint);
  await mouse('mouseMoved', denseScreen);
  await frames();
  const cold = await picking();
  assert(cold.hoverId === denseCell.id, 'Dense-page hover did not choose the painted cell');
  assert(
    cold.testedObjects > 0 && cold.testedObjects < 128,
    `Dense hover tested ${cold.testedObjects} objects instead of spatial candidates`,
  );
  assert(!cold.limitReached, 'Dense-page point query exhausted the narrow-phase budget');
  // A full CSS pixel guarantees a new native pointer position even on browser
  // backends that quantize MouseEvent coordinates; the 2.5pt cell still contains it.
  await mouse('mouseMoved', [denseScreen[0] + 1, denseScreen[1]]);
  await frames();
  const warm = await picking();
  assert(
    warm.cacheHits > 0 && warm.preparedShapes === 0,
    'Repeated dense-page hover rebuilt geometry instead of reusing its bounded cache',
  );
  const transportBefore = await page.evaluate(
    '(async()=>(await pdfStudioHost.pdf.performance()).uiState)()',
  );
  assert(transportBefore?.key, 'Native state transport diagnostics are unavailable');
  report.dense = {
    objects: fixture.denseCount,
    expectedId: denseCell.id,
    pdfPoint: densePoint,
    screenPoint: denseScreen,
    cold,
    warm,
    transportBefore,
  };
  await clickPdf(densePoint);
  const denseSelected = await settled('s.pdfEditing.selectedObjectIds.length===1');
  assert(
    sameIds(ids(denseSelected), [denseCell.id]),
    `Dense click selected ${JSON.stringify(ids(denseSelected))} instead of ${denseCell.id}`,
  );
  const transportAfter = await page.evaluate(
    '(async()=>(await pdfStudioHost.pdf.performance()).uiState)()',
  );
  assert(
    transportAfter.reference === true && transportAfter.key === transportBefore.key,
    'Selection-only publication retransmitted immutable geometry',
  );
  const fullCharacters = JSON.stringify(denseSelected).length;
  assert(
    transportAfter.characters < fullCharacters / 20,
    `Selection transport is not compact (${transportAfter.characters} versus ${fullCharacters} characters)`,
  );
  assert(
    denseSelected.pdfEditing.objects.length === fixture.denseCount,
    'Public native snapshots lost retained geometry after reference delivery',
  );
  Object.assign(report.dense, { transportAfter, fullSnapshotCharacters: fullCharacters });
  await capture('dense');
  console.log(
    `ok  ${fixture.denseCount} objects: ${warm.testedObjects} spatial candidates, ${warm.cacheHits} cached preparations, retained geometry transport`,
  );

  // Canvas selection paginates the native inspector to the selected object.
  // Rejecting obsolete index callbacks must still allow real list interaction.
  const firstOnListPage = pathAt(denseSelected.pdfEditing.objects, 20, 30 + 32 * 11.5);
  assert(
    denseSelected.pdfEditing.draft.objectListPage === '32',
    'Canvas picking did not reveal the selected object on its inspector page',
  );
  await expand('pdf-object-list-section', 'pdf-object-list');
  const listLabel = await expectComboLabel(
    'pdf-object-list',
    `${denseSelected.pdfEditing.objects.findIndex((object) => object.id === denseCell.id) + 1} · Shape`,
  );
  await choice('pdf-object-list', 0);
  const listSelected = await settled(
    `s.pdfEditing.selectedObjectIds.length===1&&s.pdfEditing.selectedObjectIds[0]===${JSON.stringify(firstOnListPage.id)}`,
  );
  assert(
    listSelected.pdfEditing.sourceId === denseSelected.pdfEditing.sourceId &&
      listSelected.pdfEditing.draft.objectListPage === '32',
    'Real paginated-list input changed the PDF or selected a different list page',
  );
  report.dense.inspectorSelection = {
    page: 32,
    id: firstOnListPage.id,
    canvasLabel: listLabel,
    selectedLabel: await expectComboLabel(
      'pdf-object-list',
      `${denseSelected.pdfEditing.objects.indexOf(firstOnListPage) + 1} · Shape`,
    ),
  };
  console.log('ok  real native paginated-list selection after canvas picking');

  // The actual PDF viewport incorporates /Rotate, offset CropBox and UserUnit.
  // Use the exported projection helper rather than inferring a rotated AABB.
  await clearCanvas();
  await page.press('PageDown');
  const rotated = await settled('s.pdfEditing.pageIndex===2&&s.pdfEditing.objects.length===2');
  const info = rotated.pdfEditing.info.pages[2];
  assert(
    info.rotation === 90 && info.user_unit === 1.25,
    'The authored rotated page metadata was not preserved',
  );
  const geometry = objectPageGeometry({ rotation: 0 }, info);
  const rotatedRing = pathAt(rotated.pdfEditing.objects, 60, 120, 'fill_even_odd');
  const rotatedBackground = pathAt(rotated.pdfEditing.objects, 40, 100);
  await expectPick('rotated CropBox/UserUnit ring paint', [75, 190], [rotatedRing.id], {
    geometry,
  });
  await expectPick(
    'rotated CropBox/UserUnit ring hole passes through',
    [130, 190],
    [rotatedBackground.id],
    { geometry },
  );
  report.rotated = {
    rotation: info.rotation,
    cropBox: info.crop_box,
    userUnit: info.user_unit,
    pdfToView: geometry.pdfToView,
  };
  await capture('rotated');
  assert(page.errors.length === 0, `Browser errors: ${page.errors.join('\n')}`);
  report.passed = true;
} catch (error) {
  failure = error;
  report.error = String(error.stack || error);
  if (page) {
    const failed = await state().catch(() => null);
    report.state = failed
      ? {
          ...failed,
          pdfEditing: {
            ...failed.pdfEditing,
            objectCount: failed.pdfEditing.objects?.length,
            objects: failed.pdfEditing.objects?.slice(0, 40),
            objectClips: failed.pdfEditing.objectClips?.slice(0, 20),
          },
        }
      : null;
    report.layout = await page.evaluate(layoutExpression).catch(() => null);
    report.pageView = await page.evaluate(viewExpression).catch(() => null);
    report.commands = await page
      .evaluate('globalThis.__objectSelectionCommands||[]')
      .catch(() => []);
    await page.screenshot('tmp/object-selection-failure.png').catch(() => {});
  }
} finally {
  if (page) {
    report.browserErrors = [...page.errors];
    await page.close().catch((error) => {
      failure ||= error;
    });
  }
  await writeFile('tmp/object-selection.json', `${JSON.stringify(report, null, 2)}\n`);
  await rm(temporary, { recursive: true, force: true });
}
if (failure) throw failure;
console.log('Pdf Studio native precision object selection passed');
