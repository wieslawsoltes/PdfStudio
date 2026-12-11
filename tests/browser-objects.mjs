#!/usr/bin/env node
// Actual native pointer/touch input, original-PDF mutations, and independently reopened output.
import { mkdtemp, mkdir, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { PDFDocument, PDFName, PDFRawStream, PDFString, StandardFonts } from 'pdf-lib';
import { open, sleep, assert, colours } from '../FerroUI/scripts/browser/harness.mjs';
import { pdfObjectFixture, replacementImageFixture } from './fixtures/pdf-object-fixture.mjs';

const stateExpression = 'JSON.parse(pdfStudio.studioState())';
const layoutExpression = 'JSON.parse(pdfStudio.studioLayout())';
const workspaceExpression = 'JSON.parse(pdfStudio.studioWorkspaceState())';
const temporary = await mkdtemp(join(tmpdir(), 'pdf-studio-object-workflow-'));
const report = { passed: false, stages: [], pathSectionReopens: 0 };
const frameHead = 'Reflowed paragraph with original PDF content. ';
const frameTail =
  'Two styled runs wrap together inside a precise text frame and remain editable after copying to another document.';
let page, failure, chooser;
const state = () => page.evaluate(stateExpression);
const selected = (snapshot) =>
  snapshot.pdfEditing.objects.filter((object) =>
    snapshot.pdfEditing.selectedObjectIds.includes(object.id),
  );
const near = (a, b, epsilon = 0.003) =>
  a.length === b.length && a.every((value, i) => Math.abs(value - b[i]) <= epsilon);
function descendsFrom(object, id, objects) {
  const byId = new Map(objects.map((value) => [value.id, value]));
  const seen = new Set();
  let parent = object.parent_id;
  while (parent && !seen.has(parent)) {
    if (parent === id) return true;
    seen.add(parent);
    parent = byId.get(parent)?.parent_id;
  }
  return false;
}

async function settled(predicate = 'true') {
  await page.waitFor(
    `(()=>{const s=${stateExpression};return !s.busy && (s.error || (s.pdfEditing.loaded && (${predicate})));})()`,
    90_000,
  );
  const snapshot = await state();
  assert(!snapshot.error, `Application error: ${snapshot.error}`);
  return snapshot;
}
function rectExpression(name) {
  return `(()=>{const r=${layoutExpression}.find(x=>x.name===${JSON.stringify(name)}&&x.width>0&&x.height>0);return r?{...r,height:r.type==='Expander'?Math.min(r.height,44):r.height}:null;})()`;
}
async function rect(name) {
  const end = Date.now() + 45_000;
  let previous;
  while (Date.now() < end) {
    await page.evaluate(
      'new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve(true))))',
    );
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
async function activate(name, touch = false) {
  const r = await rect(name);
  assert(r.width >= 44 && r.height >= 44, `${name} is not a 44-pixel target`);
  if (touch) {
    await page.send('Input.dispatchTouchEvent', {
      type: 'touchStart',
      touchPoints: [{ x: r.x + r.width / 2, y: r.y + r.height / 2 }],
    });
    await page.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
    await sleep(150);
  } else await page.click(r.x + r.width / 2, r.y + r.height / 2);
}
async function scrollTo(name, owner = 'inspector-scroll') {
  let previous;
  let pixelsPerWheelPixel = 1;
  let maxStep = 300;
  for (let i = 0; i < 32; i++) {
    const p = await page.evaluate(
      `(()=>{const r=${rectExpression(name)},v=${layoutExpression}.find(x=>x.name===${JSON.stringify(owner)}&&x.width>0&&x.height>0);if(!r||!v)return null;const top=Math.max(0,v.y),bottom=Math.min(innerHeight,v.y+v.height);return {ready:r.y>=top-1&&r.y+r.height<=bottom+1,fits:r.height<=bottom-top,x:v.x+v.width/2,y:(top+bottom)/2,itemY:r.y,delta:r.y+r.height/2-(top+bottom)/2};})()`,
    );
    assert(p, `${name} or ${owner} is missing`);
    assert(p.fits, `${name} cannot fit within ${owner}`);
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
async function panelAction(name, touch = false) {
  if (
    name.startsWith('pdf-object-node-') &&
    !(await page.evaluate(`${layoutExpression}.some(x=>x.name===${JSON.stringify(name)})`))
  ) {
    await expand('pdf-object-path-section', name, touch);
    report.pathSectionReopens = (report.pathSectionReopens || 0) + 1;
  }
  await scrollTo(name);
  await activate(name, touch);
}
async function expand(name, target, touch = false) {
  if (await page.evaluate(`${layoutExpression}.some(x=>x.name===${JSON.stringify(target)})`))
    return;
  await panelAction(name, touch);
  await page.waitFor(`${layoutExpression}.some(x=>x.name===${JSON.stringify(target)})`, 20_000);
}
async function text(name, value, touch = false) {
  await panelAction(name, touch);
  await page.press('a', ['ctrl']);
  await page.type(value);
}
async function choice(name, index, touch = false) {
  await panelAction(name, touch);
  await page.press('Home');
  for (let i = 0; i < index; i++) await page.press('ArrowDown');
  await page.press('Enter');
}
async function checked(name, key, value, touch = false) {
  if (((await state()).pdfEditing.draft[key] === 'true') !== value) await panelAction(name, touch);
  await settled(`s.pdfEditing.draft[${JSON.stringify(key)}]===${JSON.stringify(String(value))}`);
}
function nodeOptions(path) {
  return path.segments.flatMap((segment, index) =>
    segment.type === 'close'
      ? []
      : [
          { segment: index, handle: 'anchor' },
          ...(segment.type === 'cubic'
            ? [
                { segment: index, handle: 'control1' },
                { segment: index, handle: 'control2' },
              ]
            : []),
        ],
  );
}
async function chooseNode(segment, handle) {
  const path = selected(await state())[0].viewPath;
  const index = nodeOptions(path).findIndex(
    (node) => node.segment === segment && node.handle === handle,
  );
  assert(index >= 0, `Node ${segment}/${handle} is missing`);
  await choice('pdf-object-node-list', index);
  await settled(
    `s.pdfEditing.draft.objectNodeSegment===${JSON.stringify(String(segment))}&&s.pdfEditing.draft.objectNodeHandle===${JSON.stringify(handle)}`,
  );
}
async function selectFromList(object) {
  const snapshot = await state();
  const index = snapshot.pdfEditing.objects.findIndex((item) => item.id === object.id);
  assert(index >= 0, 'The object is missing from the native selection list');
  await expand('pdf-object-list-section', 'pdf-object-list');
  const targetPage = Math.floor(index / 128);
  while (Number((await state()).pdfEditing.draft.objectListPage) !== targetPage) {
    const currentPage = Number((await state()).pdfEditing.draft.objectListPage);
    await panelAction(
      targetPage > currentPage ? 'pdf-object-list-next' : 'pdf-object-list-previous',
    );
  }
  await choice('pdf-object-list', index % 128);
  return settled(
    `s.pdfEditing.selectedObjectIds.length===1&&s.pdfEditing.selectedObjectIds[0]===${JSON.stringify(object.id)}`,
  );
}
async function newDocumentAndImport(file) {
  if (await page.evaluate(`${workspaceExpression}.panelVisible`)) await activate('close-inspector');
  await activate('document-actions');
  await panelAction('document-new');
  await page.waitFor(
    `!${stateExpression}.busy&&${stateExpression}.pages.length===0&&${workspaceExpression}.destination==='home'`,
    20_000,
  );
  await scrollTo('empty-import', 'home-scroll');
  await pickFile('empty-import', file);
  await page.waitFor(`!${stateExpression}.busy&&${stateExpression}.pages.length>0`, 90_000);
  await activate('nav-edit');
  return settled();
}
async function savedPdf() {
  return new Uint8Array(
    await page.evaluate(
      '(async()=>Array.from(new Uint8Array(await (await pdfStudioHost.pdf.save()).blob.arrayBuffer())))()',
    ),
  );
}
async function independentlyRead(bytes) {
  const pdfjs = await import('pdfjs-dist/legacy/build/pdf.mjs');
  const loading = pdfjs.getDocument({
    data: new Uint8Array(bytes),
    isEvalSupported: false,
    useSystemFonts: false,
    standardFontDataUrl: new URL('../node_modules/pdfjs-dist/standard_fonts/', import.meta.url)
      .pathname,
  });
  try {
    const pdf = await loading.promise;
    const content = await (await pdf.getPage(1)).getTextContent();
    return {
      text: content.items
        .map((item) => item.str || '')
        .join(' ')
        .replace(/\s+/g, ' '),
      items: content.items,
    };
  } finally {
    await loading.destroy();
  }
}
async function imageRect() {
  const end = Date.now() + 20_000;
  let previous;
  while (Date.now() < end) {
    await page.evaluate(
      'new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve(true))))',
    );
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
  throw new Error('The native page did not reach stable rendered bounds');
}
async function selectOnPage(object, touch = false) {
  const r = await imageRect(),
    b = object.viewBounds;
  const x = r.x + r.width * (b[0] + b[2] / 2),
    y = r.y + r.height * (b[1] + b[3] / 2);
  if (touch) {
    await page.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] });
    await page.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
  } else await page.click(x, y);
  return settled(`s.pdfEditing.selectedObjectIds.includes(${JSON.stringify(object.id)})`);
}
async function drag(from, to, touch = false) {
  if (touch)
    await page.send('Input.dispatchTouchEvent', {
      type: 'touchStart',
      touchPoints: [{ x: from[0], y: from[1] }],
    });
  else {
    await page.mouseMove(...from);
    await page.mouseDown(...from);
  }
  for (let i = 1; i <= 6; i++) {
    const x = from[0] + ((to[0] - from[0]) * i) / 6,
      y = from[1] + ((to[1] - from[1]) * i) / 6;
    if (touch)
      await page.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x, y }] });
    else await page.mouseMove(x, y);
    await sleep(16);
  }
  if (touch) await page.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
  else await page.mouseUp(...to);
}
async function pickFile(control, file) {
  chooser = null;
  await page.send('Page.setInterceptFileChooserDialog', { enabled: true });
  try {
    await activate(control);
    const end = Date.now() + 15_000;
    while (!chooser && Date.now() < end) await sleep(50);
    assert(chooser?.backendNodeId, `${control} did not open the file chooser`);
    await page.send('DOM.setFileInputFiles', {
      backendNodeId: chooser.backendNodeId,
      files: [file],
    });
  } finally {
    await page.send('Page.setInterceptFileChooserDialog', { enabled: false });
  }
}
async function capture(name) {
  await sleep(700);
  const shot = await page.screenshot(`tmp/${name}-editor.png`);
  assert(colours(shot) > 50, `${name} did not render`);
  report.stages.push({
    label: name,
    workspace: await page.evaluate(workspaceExpression),
    selection: selected(await state()).map(({ kind, viewBounds }) => ({ kind, viewBounds })),
    viewport: [shot.width, shot.height],
  });
}

try {
  const fixture = await pdfObjectFixture(),
    input = join(temporary, 'Editable objects.pdf');
  await writeFile(input, fixture.bytes);
  const replacement = join(temporary, 'Replacement with alpha.png');
  await writeFile(replacement, replacementImageFixture().png);
  page = await open(process.argv[2] || 'dist', { width: 1280, height: 900, navigate: false });
  page.on('Page.fileChooserOpened', (value) => {
    chooser = value;
  });
  await page.browserSend('Browser.setDownloadBehavior', {
    behavior: 'allow',
    downloadPath: temporary,
  });
  await page.navigate();
  await page.waitFor(
    `globalThis.pdfStudioHost && globalThis.pdfStudio?.studioLayout && ${stateExpression}.projectLibrary.available`,
    120_000,
  );
  await page.waitFor(
    `(()=>{const splash=document.querySelector('.ferroui-splash');return !splash||(splash.classList.contains('splash-close')&&getComputedStyle(splash).display==='none');})()`,
    30_000,
  );
  await pickFile('empty-import', input);
  await page.waitFor(`${stateExpression}.pages.length===2&&!${stateExpression}.busy`, 90_000);
  console.log('ok  authored mixed-content PDF imported through the native file action');
  await activate('nav-edit');
  await page.waitFor(
    `${workspaceExpression}.panel==='edit'&&${workspaceExpression}.panelVisible`,
    20_000,
  );
  const inspected = await settled('s.pdfEditing.objects.length>5');
  console.log(`ok  inspected ${inspected.pdfEditing.objects.length} native PDF occurrences`);
  assert(
    ['text', 'image', 'path', 'form'].every((kind) =>
      inspected.pdfEditing.objects.some((object) => object.kind === kind),
    ),
    'The mixed-content fixture was not inspected',
  );
  await panelAction('pdf-object-mode');
  await settled("s.tool==='pdf-object'");
  // This workflow asserts exact free-drag deltas. Smart alignment snapping is
  // exercised separately by browser-object-selection; configure this mode
  // through the actual native checkbox before testing unconstrained movement.
  await expand('pdf-object-selection-section', 'pdf-object-snap');
  await checked('pdf-object-snap', 'objectSnap', false);
  await panelAction('pdf-object-selection-section');
  await page.waitFor(`!${layoutExpression}.some(x=>x.name==='pdf-object-snap')`, 20_000);
  const firstImage = inspected.pdfEditing.objects
    .filter((object) => object.kind === 'image' && object.depth === 0)
    .sort((a, b) => a.bounds[0] - b.bounds[0])[0];
  let snapshot = await selectOnPage(firstImage);
  const originalSource = snapshot.pdfEditing.sourceId,
    originalBounds = selected(snapshot)[0].viewBounds;
  const r = await imageRect(),
    b = selected(snapshot)[0].viewBounds;
  const center = [r.x + r.width * (b[0] + b[2] / 2), r.y + r.height * (b[1] + b[3] / 2)];
  await drag(center, [center[0] + 24, center[1] + 18]);
  snapshot = await settled(
    `s.pdfEditing.sourceId!==${JSON.stringify(originalSource)}&&s.pdfEditing.selectedObjectIds.length===1`,
  );
  const movedSource = snapshot.pdfEditing.sourceId,
    movedBounds = selected(snapshot)[0].viewBounds;
  assert(
    near(movedBounds, [
      originalBounds[0] + 24 / r.width,
      originalBounds[1] + 18 / r.height,
      originalBounds[2],
      originalBounds[3],
    ]),
    'Native object drag did not commit its displayed transform',
  );
  await activate('undo');
  await settled(`s.pdfEditing.sourceId===${JSON.stringify(originalSource)}`);
  await activate('redo');
  snapshot = await settled(`s.pdfEditing.sourceId===${JSON.stringify(movedSource)}`);
  const movedImage = snapshot.pdfEditing.objects.find(
    (object) => object.kind === 'image' && near(object.viewBounds, movedBounds),
  );
  await selectOnPage(movedImage);
  const resizeRect = await imageRect(),
    corner = [
      resizeRect.x + resizeRect.width * (movedBounds[0] + movedBounds[2]),
      resizeRect.y + resizeRect.height * (movedBounds[1] + movedBounds[3]),
    ];
  await drag(corner, [corner[0] + 20, corner[1] + 15]);
  snapshot = await settled(
    `s.pdfEditing.sourceId!==${JSON.stringify(movedSource)}&&s.pdfEditing.selectedObjectIds.length===1`,
  );
  assert(
    selected(snapshot)[0].viewBounds[2] > movedBounds[2] + 0.005,
    'Native resize handle did not resize the object',
  );
  await capture('desktop-pdf-objects');
  console.log('ok  native object selection, pointer move/resize, undo and redo');

  await expand('pdf-object-geometry-section', 'pdf-object-rotate-right');
  let previous = snapshot.pdfEditing.sourceId;
  await panelAction('pdf-object-rotate-right');
  snapshot = await settled(
    `s.pdfEditing.sourceId!==${JSON.stringify(previous)}&&s.pdfEditing.selectedObjectIds.length===1`,
  );
  previous = snapshot.pdfEditing.sourceId;
  await panelAction('pdf-object-flip-horizontal');
  snapshot = await settled(`s.pdfEditing.sourceId!==${JSON.stringify(previous)}`);
  previous = snapshot.pdfEditing.sourceId;
  const imageBounds = selected(snapshot)[0].viewBounds;
  await scrollTo('pdf-object-replace-image');
  await pickFile('pdf-object-replace-image', replacement);
  snapshot = await settled(
    `s.pdfEditing.sourceId!==${JSON.stringify(previous)}&&s.pdfEditing.selectedObjectIds.length===1`,
  );
  assert(
    near(selected(snapshot)[0].viewBounds, imageBounds),
    'Replacing an image changed its placement',
  );
  const paragraph = snapshot.pdfEditing.objects.find(
    (object) => object.kind === 'text' && object.text?.includes(fixture.text),
  );
  await selectOnPage(paragraph);
  await expand('pdf-object-text-section', 'pdf-objectText');
  await text('pdf-objectText', 'Edited PDF paragraph');
  await text('pdf-objectFontSize', '19');
  previous = (await state()).pdfEditing.sourceId;
  await panelAction('pdf-object-text');
  snapshot = await settled(
    `s.pdfEditing.sourceId!==${JSON.stringify(previous)}&&s.pdfEditing.objects.some(object=>object.text?.includes('Edited PDF paragraph'))`,
  );
  await capture('desktop-pdf-text');
  console.log(
    'ok  contextual rotation, flip, transparent image replacement and original text replacement',
  );

  // Group two adjacent image occurrences through the native multi-select and
  // properties actions, then recover their independent editable occurrences.
  await expand('pdf-object-list-section', 'pdf-object-clear');
  await panelAction('pdf-object-clear');
  await checked('pdf-objectMultiSelect', 'objectMultiSelect', true);
  snapshot = await state();
  const groupImages = snapshot.pdfEditing.objects.filter(
    (object) => object.kind === 'image' && object.depth === 0,
  );
  assert(
    groupImages.length === 2,
    'The authored page must retain its two independent image occurrences',
  );
  const beforeGroupBounds = groupImages.map((object) => object.viewBounds);
  const totalImages = snapshot.pdfEditing.objects.filter(
    (object) => object.kind === 'image',
  ).length;
  for (const object of groupImages) await selectOnPage(object);
  await settled('s.pdfEditing.selectedObjectIds.length===2');
  await expand('pdf-object-arrange-section', 'pdf-object-group');
  previous = (await state()).pdfEditing.sourceId;
  await panelAction('pdf-object-group');
  snapshot = await settled(
    `s.pdfEditing.sourceId!==${JSON.stringify(previous)}&&s.pdfEditing.selectedObjectIds.length===1`,
  );
  assert(
    selected(snapshot)[0].kind === 'form' && selected(snapshot)[0].capabilities.ungroup,
    'Grouping must create one independently editable Form group',
  );
  assert(
    snapshot.pdfEditing.objects.filter((object) => object.kind === 'image').length === totalImages,
    'Grouping changed the image occurrence count',
  );
  await scrollTo('pdf-object-ungroup');
  await capture('desktop-pdf-group');
  previous = snapshot.pdfEditing.sourceId;
  await panelAction('pdf-object-ungroup');
  snapshot = await settled(
    `s.pdfEditing.sourceId!==${JSON.stringify(previous)}&&s.pdfEditing.selectedObjectIds.length===2`,
  );
  assert(
    selected(snapshot).every((object) => object.kind === 'image'),
    'Ungroup did not return the two editable images',
  );
  assert(
    beforeGroupBounds.every((bounds) =>
      selected(snapshot).some((object) => near(object.viewBounds, bounds)),
    ),
    'Group and ungroup changed member placement',
  );
  await checked('pdf-objectMultiSelect', 'objectMultiSelect', false);
  console.log('ok  native group/ungroup preserves editable image occurrences and placement');

  // Real canvas Bézier control manipulation plus exact native node operations.
  const curve = snapshot.pdfEditing.objects.find(
    (object) =>
      object.kind === 'path' &&
      object.depth === 0 &&
      object.viewPath?.segments.some((segment) => segment.type === 'cubic'),
  );
  assert(curve?.capabilities.edit_path, 'The authored cubic path must expose node editing');
  await selectOnPage(curve);
  await expand('pdf-object-path-section', 'pdf-object-path-start');
  await panelAction('pdf-object-path-start');
  snapshot = await settled("s.pdfEditing.draft.objectPathMode==='nodes'");
  let pathObject = selected(snapshot)[0];
  let cubic = pathObject.viewPath.segments.findIndex((segment) => segment.type === 'cubic');
  await chooseNode(cubic, 'control1');
  const pathRect = await imageRect(),
    control = pathObject.viewPath.segments[cubic].control1;
  const controlScreen = [
    pathRect.x + pathRect.width * control[0],
    pathRect.y + pathRect.height * control[1],
  ];
  previous = snapshot.pdfEditing.sourceId;
  await drag(controlScreen, [controlScreen[0] + 14, controlScreen[1] - 10]);
  snapshot = await settled(
    `s.pdfEditing.sourceId!==${JSON.stringify(previous)}&&s.pdfEditing.selectedObjectIds.length===1`,
  );
  pathObject = selected(snapshot)[0];
  assert(
    near(pathObject.viewPath.segments[cubic].control1, [
      control[0] + 14 / pathRect.width,
      control[1] - 10 / pathRect.height,
    ]),
    'The native Bézier control drag did not update the exact path point',
  );
  const segmentCount = pathObject.viewPath.segments.length;
  previous = snapshot.pdfEditing.sourceId;
  await panelAction('pdf-object-node-insert');
  snapshot = await settled(`s.pdfEditing.sourceId!==${JSON.stringify(previous)}`);
  assert(
    selected(snapshot)[0].viewPath.segments.length === segmentCount + 1,
    'Insert midpoint did not subdivide the cubic segment',
  );
  previous = snapshot.pdfEditing.sourceId;
  await panelAction('pdf-object-node-line');
  snapshot = await settled(`s.pdfEditing.sourceId!==${JSON.stringify(previous)}`);
  let activeSegment = Number(snapshot.pdfEditing.draft.objectNodeSegment);
  assert(
    selected(snapshot)[0].viewPath.segments[activeSegment].type === 'line',
    'Convert to line did not change the segment type',
  );
  previous = snapshot.pdfEditing.sourceId;
  await panelAction('pdf-object-node-curve');
  snapshot = await settled(`s.pdfEditing.sourceId!==${JSON.stringify(previous)}`);
  activeSegment = Number(snapshot.pdfEditing.draft.objectNodeSegment);
  assert(
    selected(snapshot)[0].viewPath.segments[activeSegment].type === 'cubic',
    'Convert to curve did not create Bézier controls',
  );
  await expand('pdf-object-path-section', 'pdf-object-node-list');
  await scrollTo('pdf-object-node-list');
  await capture('desktop-pdf-path-nodes');
  previous = snapshot.pdfEditing.sourceId;
  await panelAction('pdf-object-node-delete');
  snapshot = await settled(`s.pdfEditing.sourceId!==${JSON.stringify(previous)}`);
  assert(
    selected(snapshot)[0].viewPath.segments.length === segmentCount,
    'Delete node did not remove only the inserted anchor',
  );
  await activate('object-node-finish');
  await settled("s.pdfEditing.draft.objectPathMode==='object'");
  console.log(
    'ok  native Bézier control drag, subdivision, line/curve conversion and node deletion',
  );

  // Run changes remain staged until the native frame action commits one revision.
  const textObject = snapshot.pdfEditing.objects.find(
    (object) => object.kind === 'text' && object.text?.includes('Edited PDF paragraph'),
  );
  assert(
    textObject?.capabilities.reflow_text,
    'The edited paragraph must support a real text frame',
  );
  await selectOnPage(textObject);
  await expand('pdf-object-text-frame-section', 'pdf-object-frame-layout-section');
  await expand('pdf-object-frame-layout-section', 'pdf-objectFrameWidth');
  await text('pdf-objectFrameX', '60');
  await text('pdf-objectFrameY', '610');
  await text('pdf-objectFrameWidth', '300');
  await text('pdf-objectFrameHeight', '140');
  await text('pdf-objectFrameLineSpacing', '1.25');
  await choice('pdf-objectFrameAlignment', 3); // Center
  await settled("s.pdfEditing.draft.objectFrameAlignment==='center'");
  await expand('pdf-object-run-section', 'pdf-objectRunText');
  const beforeTextFrame = (await state()).pdfEditing.sourceId;
  await text('pdf-objectRunText', frameHead);
  await text('pdf-objectRunSize', '18');
  await text('pdf-objectRunColor', '#13599E');
  await checked('pdf-objectRunUnderline', 'objectRunUnderline', true);
  await panelAction('pdf-object-run-apply');
  snapshot = await settled(`s.pdfEditing.textFrame.runs[0].text===${JSON.stringify(frameHead)}`);
  assert(
    snapshot.pdfEditing.sourceId === beforeTextFrame,
    'Updating a staged run prematurely mutated the PDF',
  );
  await panelAction('pdf-object-run-add');
  await settled('s.pdfEditing.textFrame.runs.length===2');
  await text('pdf-objectRunText', frameTail);
  await text('pdf-objectRunSize', '14');
  await text('pdf-objectRunColor', '#9B173F');
  await checked('pdf-objectRunUnderline', 'objectRunUnderline', false);
  await panelAction('pdf-object-run-apply');
  snapshot = await settled(`s.pdfEditing.textFrame.runs[1].text===${JSON.stringify(frameTail)}`);
  assert(
    snapshot.pdfEditing.sourceId === beforeTextFrame,
    'Adding a styled run prematurely mutated the PDF',
  );
  await panelAction('pdf-object-text-frame');
  snapshot = await settled(
    `s.pdfEditing.sourceId!==${JSON.stringify(beforeTextFrame)}&&s.pdfEditing.selectedObjectIds.length===1`,
  );
  const frame = selected(snapshot)[0];
  assert(
    frame.kind === 'text' && frame.text_frame?.runs.length === 2,
    'Applying the frame must retain one logical text object and both styled runs',
  );
  assert(
    frame.text_frame.runs[0].underline &&
      !frame.text_frame.runs[1].underline &&
      frame.text_frame.runs[0].size === 18 &&
      frame.text_frame.runs[1].size === 14,
    'The frame lost its independent run formatting',
  );
  assert(
    frame.text_frame.alignment === 'center' &&
      near(frame.text_frame.rect, [60, 50, 360, 190], 0.01),
    'The frame did not preserve its requested placement and paragraph alignment',
  );
  const independentlyReflowed = await independentlyRead(await savedPdf());
  const frameLines = new Set(
    independentlyReflowed.items
      .filter((item) => item.str && item.transform?.[5] > 50 && item.transform[5] < 190)
      .map((item) => Math.round(item.transform[5] * 100) / 100),
  );
  assert(
    independentlyReflowed.text.includes('Reflowed paragraph') &&
      independentlyReflowed.text.includes('Two styled runs') &&
      frameLines.size >= 2,
    'Independent PDF.js extraction did not confirm wrapped, editable frame text',
  );
  await expand('pdf-object-text-frame-section', 'pdf-object-run-section');
  await expand('pdf-object-run-section', 'pdf-object-run-list');
  await scrollTo('pdf-object-run-list');
  await capture('desktop-pdf-text-frame');
  report.textFrame = {
    runs: 2,
    alignment: frame.text_frame.alignment,
    rect: frame.text_frame.rect,
    independentlyReadLines: frameLines.size,
  };
  console.log(
    'ok  staged mixed-style text frame, native paragraph layout, and independently verified line wrapping',
  );

  await page.resize(390, 844);
  await page.send('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 1 });
  await page.waitFor(
    `${workspaceExpression}.width===390&&${workspaceExpression}.height===844`,
    20_000,
  );
  if (await page.evaluate(`${workspaceExpression}.panelVisible`))
    await panelAction('pdf-object-mode', true);
  await page.waitFor(`!${workspaceExpression}.panelVisible`, 20_000);
  snapshot = await settled();
  const mobileImage = snapshot.pdfEditing.objects.find(
    (object) => object.kind === 'image' && object.depth === 0,
  );
  snapshot = await selectOnPage(mobileImage, true);
  const mobileRect = await imageRect(),
    mobileBounds = selected(snapshot)[0].viewBounds;
  const mobileCenter = [
    mobileRect.x + mobileRect.width * (mobileBounds[0] + mobileBounds[2] / 2),
    mobileRect.y + mobileRect.height * (mobileBounds[1] + mobileBounds[3] / 2),
  ];
  previous = snapshot.pdfEditing.sourceId;
  await drag(mobileCenter, [mobileCenter[0] + 12, mobileCenter[1] + 10], true);
  snapshot = await settled(
    `s.pdfEditing.sourceId!==${JSON.stringify(previous)}&&s.pdfEditing.selectedObjectIds.length===1`,
  );
  await activate('object-properties', true);
  await page.waitFor(
    `${workspaceExpression}.panel==='edit'&&${workspaceExpression}.panelVisible`,
    20_000,
  );
  await scrollTo('pdf-object-duplicate');
  await capture('mobile-pdf-objects');
  previous = snapshot.pdfEditing.sourceId;
  const imageCount = snapshot.pdfEditing.objects.filter((object) => object.kind === 'image').length;
  await panelAction('pdf-object-duplicate', true);
  snapshot = await settled(
    `s.pdfEditing.sourceId!==${JSON.stringify(previous)}&&s.pdfEditing.selectedObjectIds.length===1`,
  );
  assert(
    snapshot.pdfEditing.objects.filter((object) => object.kind === 'image').length ===
      imageCount + 1,
    'Duplicate did not add one image occurrence',
  );
  previous = snapshot.pdfEditing.sourceId;
  await panelAction('pdf-object-delete', true);
  snapshot = await settled(
    `s.pdfEditing.sourceId!==${JSON.stringify(previous)}&&s.pdfEditing.selectedObjectIds.length===0`,
  );
  assert(
    snapshot.pdfEditing.objects.filter((object) => object.kind === 'image').length === imageCount,
    'Delete did not remove only the duplicate',
  );
  console.log('ok  mobile native touch movement, contextual properties, duplicate and delete');

  await panelAction('pdf-object-mode', true);
  await page.waitFor(`!${workspaceExpression}.panelVisible`, 20_000);
  const copyImage = snapshot.pdfEditing.objects.find(
    (object) => object.kind === 'image' && object.depth === 0,
  );
  await selectOnPage(copyImage, true);
  await activate('object-properties', true);
  await expand('pdf-object-clipboard-section', 'pdf-object-copy', true);
  await panelAction('pdf-object-copy', true);
  await panelAction('pdf-object-mode', true);
  await page.waitFor(`!${workspaceExpression}.panelVisible`, 20_000);
  await activate('next-page', true);
  snapshot = await settled(
    "s.pdfEditing.pageIndex===1 && s.tool==='pdf-object' && s.pdfEditing.canPaste",
  );
  const destinationImages = snapshot.pdfEditing.objects.filter(
    (object) => object.kind === 'image',
  ).length;
  previous = snapshot.pdfEditing.sourceId;
  await activate('object-properties', true);
  await expand('pdf-object-clipboard-section', 'pdf-object-paste', true);
  await panelAction('pdf-object-paste', true);
  snapshot = await settled(
    `s.pdfEditing.sourceId!==${JSON.stringify(previous)}&&s.pdfEditing.selectedObjectIds.length===1`,
  );
  assert(
    snapshot.pdfEditing.objects.filter((object) => object.kind === 'image').length ===
      destinationImages + 1,
    'Pasting onto the rotated page did not preserve the image content',
  );
  const pasted = selected(snapshot)[0];
  const pastedImage = snapshot.pdfEditing.objects.find(
    (object) =>
      object.kind === 'image' && descendsFrom(object, pasted.id, snapshot.pdfEditing.objects),
  );
  assert(
    pastedImage && near(pasted.viewBounds, pastedImage.viewBounds),
    'The pasted selection must enclose its painted image rather than the source page',
  );
  await panelAction('pdf-object-mode', true);
  await page.waitFor(`!${workspaceExpression}.panelVisible`, 20_000);
  await capture('mobile-pdf-object-paste');
  console.log('ok  native cross-page copy/paste on rotated CropBox/UserUnit page');

  // The same node editor must remain a direct touch gesture, without opening a
  // properties sheet between the initial press and its drag.
  await activate('previous-page', true);
  snapshot = await settled("s.pdfEditing.pageIndex===0&&s.tool==='pdf-object'");
  const mobileCurve = snapshot.pdfEditing.objects.find(
    (object) =>
      object.kind === 'path' &&
      object.depth === 0 &&
      object.viewPath?.segments.some((segment) => segment.type === 'cubic'),
  );
  assert(mobileCurve, 'The edited cubic path must remain available on the original page');
  await selectOnPage(mobileCurve, true);
  await activate('object-properties', true);
  await expand('pdf-object-path-section', 'pdf-object-path-start', true);
  await panelAction('pdf-object-path-start', true);
  await page.waitFor(`!${workspaceExpression}.panelVisible`, 20_000);
  snapshot = await settled("s.pdfEditing.draft.objectPathMode==='nodes'");
  const mobileNodeRect = await imageRect();
  const mobilePath = selected(snapshot)[0].viewPath;
  const mobileCubic = mobilePath.segments.findIndex((segment) => segment.type === 'cubic');
  assert(mobileCubic === 1, 'The fixture must expose its first outgoing cubic handle directly');
  const mobileControl = mobilePath.segments[mobileCubic].control1;
  const mobileControlScreen = [
    mobileNodeRect.x + mobileNodeRect.width * mobileControl[0],
    mobileNodeRect.y + mobileNodeRect.height * mobileControl[1],
  ];
  previous = snapshot.pdfEditing.sourceId;
  await drag(mobileControlScreen, [mobileControlScreen[0] + 12, mobileControlScreen[1] + 8], true);
  snapshot = await settled(
    `s.pdfEditing.sourceId!==${JSON.stringify(previous)}&&s.pdfEditing.selectedObjectIds.length===1`,
  );
  assert(
    near(selected(snapshot)[0].viewPath.segments[mobileCubic].control1, [
      mobileControl[0] + 12 / mobileNodeRect.width,
      mobileControl[1] + 8 / mobileNodeRect.height,
    ]),
    'Native touch dragging did not update the Bézier control point',
  );
  assert(
    !(await page.evaluate(`${workspaceExpression}.panelVisible`)),
    'A touch node drag unexpectedly opened the inspector',
  );
  await capture('mobile-pdf-path-nodes');
  await activate('object-node-finish', true);
  await settled("s.pdfEditing.draft.objectPathMode==='object'");
  console.log('ok  real phone Bézier-handle touch editing without a modal interruption');

  const saved = await savedPdf(),
    parsed = await PDFDocument.load(saved);
  assert(parsed.getPageCount() === 2, 'Object editing changed the page count');
  assert(
    parsed.catalog.get(PDFName.of('PdfStudioObjectFixture'))?.decodeText() ===
      'preserve unknown catalog data',
    'Object editing lost the unknown catalog marker',
  );
  assert(parsed.catalog.get(PDFName.of('Names')), 'Object editing lost the attachment name tree');
  assert(
    parsed.context
      .enumerateIndirectObjects()
      .some(
        ([, object]) =>
          object instanceof PDFRawStream &&
          object.dict.get(PDFName.of('Subtype'))?.toString() === '/Image' &&
          object.dict.has(PDFName.of('SMask')),
      ),
    'The native image replacement lost its alpha soft mask',
  );
  await mkdir('tmp', { recursive: true });
  await writeFile('tmp/object-edited.pdf', saved);
  report.output = {
    bytes: saved.length,
    pages: parsed.getPageCount(),
    catalogPreserved: true,
    attachmentsPreserved: true,
    imageAlphaPreserved: true,
  };

  // Copy a styled frame and a vector path into a genuinely different PDF in a
  // new project. No source-resource references may leak into the destination.
  await page.send('Emulation.setTouchEmulationEnabled', { enabled: false });
  await page.resize(1280, 900);
  await page.waitFor(
    `${workspaceExpression}.width===1280&&${workspaceExpression}.height===900`,
    20_000,
  );
  snapshot = await settled();
  const portableFrame = snapshot.pdfEditing.objects.find(
    (object) =>
      object.kind === 'text' &&
      object.text_frame?.runs.some((run) => run.text.includes('Reflowed paragraph')),
  );
  let portablePath = snapshot.pdfEditing.objects.find(
    (object) =>
      object.kind === 'path' &&
      object.depth === 0 &&
      object.viewPath?.segments.some((segment) => segment.type === 'cubic'),
  );
  assert(portableFrame && portablePath, 'Portable copy requires the actual edited frame and path');
  await selectOnPage(portableFrame);
  if (!(await page.evaluate(`${workspaceExpression}.panelVisible`)))
    await activate('object-properties');
  // A frame's local layout rectangle and its placement matrix must both survive
  // portable copying and a later style-only reflow in the destination document.
  await expand('pdf-object-geometry-section', 'pdf-objectRotation');
  await text('pdf-objectRotation', '15');
  previous = (await state()).pdfEditing.sourceId;
  await panelAction('pdf-object-rotate');
  snapshot = await settled(
    `s.pdfEditing.sourceId!==${JSON.stringify(previous)}&&s.pdfEditing.selectedObjectIds.length===1`,
  );
  const portableFrameMatrix = selected(snapshot)[0].text_frame_matrix;
  assert(
    portableFrameMatrix && Math.abs(portableFrameMatrix[1]) > 0.1,
    'Rotating a styled frame did not retain its native layout transform',
  );
  portablePath = snapshot.pdfEditing.objects.find(
    (object) =>
      object.kind === 'path' &&
      object.depth === 0 &&
      object.viewPath?.segments.some((segment) => segment.type === 'cubic'),
  );
  await checked('pdf-objectMultiSelect', 'objectMultiSelect', true);
  await selectOnPage(portablePath);
  snapshot = await settled('s.pdfEditing.selectedObjectIds.length===2');
  const sourceDocument = snapshot.pdfEditing.documentId;
  const portableBounds = selected(snapshot).map((object) => object.viewBounds);
  await expand('pdf-object-clipboard-section', 'pdf-object-copy');
  await panelAction('pdf-object-copy');
  await settled('s.pdfEditing.clipboardCount===2');
  await checked('pdf-objectMultiSelect', 'objectMultiSelect', false);

  const destination = await PDFDocument.create();
  const destinationFont = await destination.embedFont(StandardFonts.Helvetica);
  destination.addPage([600, 800]).drawText('Independent clipboard destination', {
    x: 50,
    y: 745,
    font: destinationFont,
    size: 18,
  });
  destination.catalog.set(
    PDFName.of('PdfStudioClipboardTarget'),
    PDFString.of('preserve destination catalog'),
  );
  destination.setTitle('Independent clipboard destination');
  const destinationPath = join(temporary, 'Independent destination.pdf');
  await writeFile(destinationPath, await destination.save());
  snapshot = await newDocumentAndImport(destinationPath);
  assert(
    snapshot.pdfEditing.documentId !== sourceDocument && snapshot.pdfEditing.canPaste,
    'The portable clipboard must survive switching to a distinct project and PDF source',
  );
  const destinationDocument = snapshot.pdfEditing.documentId;
  const destinationObjectCount = snapshot.pdfEditing.objects.length;
  previous = snapshot.pdfEditing.sourceId;
  await expand('pdf-object-clipboard-section', 'pdf-object-paste-in-place');
  await panelAction('pdf-object-paste-in-place');
  snapshot = await settled(
    `s.pdfEditing.sourceId!==${JSON.stringify(previous)}&&s.pdfEditing.selectedObjectIds.length===2`,
  );
  assert(
    snapshot.pdfEditing.objects.length > destinationObjectCount,
    'Cross-document paste did not import native content occurrences',
  );
  assert(
    portableBounds.every((bounds) =>
      selected(snapshot).some((object) => near(object.viewBounds, bounds)),
    ),
    'Paste in place changed the displayed placement or size of a copied object',
  );
  const importedFrame = snapshot.pdfEditing.objects.find(
    (object) =>
      object.kind === 'text' &&
      object.text_frame?.runs.some((run) => run.text.includes('Reflowed paragraph')),
  );
  assert(
    importedFrame?.capabilities.reflow_text && importedFrame.text_frame.runs.length === 2,
    'Portable import lost editable text-frame metadata or run formatting',
  );
  const importedPath = snapshot.pdfEditing.objects.find(
    (object) =>
      object.kind === 'path' &&
      object.viewPath?.segments.some((segment) => segment.type === 'cubic'),
  );
  assert(importedPath?.capabilities.edit_path, 'Portable import lost editable Bézier path data');
  await scrollTo('pdf-object-paste-in-place');
  await capture('desktop-pdf-cross-document-paste');

  const importedFont = importedFrame.text_frame.runs[0].font;
  assert(
    typeof importedFont === 'string' && /^(embedded|standard):/.test(importedFont),
    'Saved text runs must reference a portable font identity',
  );
  const importedBounds = importedFrame.viewBounds;
  await selectFromList(importedFrame);
  await expand('pdf-object-text-frame-section', 'pdf-object-run-section');
  await expand('pdf-object-run-section', 'pdf-objectRunText');
  await settled(`s.pdfEditing.draft.objectRunFont===${JSON.stringify(importedFont)}`);
  await text('pdf-objectRunColor', '#254F7A');
  previous = (await state()).pdfEditing.sourceId;
  await panelAction('pdf-object-run-apply');
  await panelAction('pdf-object-text-frame');
  snapshot = await settled(
    `s.pdfEditing.sourceId!==${JSON.stringify(previous)}&&s.pdfEditing.selectedObjectIds.length===1`,
  );
  const reflowedImport = selected(snapshot)[0];
  assert(
    reflowedImport.text_frame?.runs[0].font === importedFont &&
      near(reflowedImport.text_frame.runs[0].color, [37 / 255, 79 / 255, 122 / 255], 0.0001),
    'Reflowing imported text did not reuse its embedded font and apply the changed run color',
  );
  assert(
    near(reflowedImport.viewBounds, importedBounds) &&
      near(reflowedImport.text_frame_matrix, portableFrameMatrix, 0.001),
    'Style-only reflow changed the imported frame placement or rotation',
  );
  await expand('pdf-object-text-frame-section', 'pdf-object-run-section');
  await expand('pdf-object-run-section', 'pdf-objectRunColor');
  await scrollTo('pdf-objectRunColor');
  await capture('desktop-pdf-imported-text-reflow');

  const crossDocumentBytes = await savedPdf();
  const crossDocumentPdf = await PDFDocument.load(crossDocumentBytes);
  assert(
    crossDocumentPdf.getPageCount() === 1,
    'Cross-document paste imported an unwanted source page',
  );
  assert(
    crossDocumentPdf.catalog.get(PDFName.of('PdfStudioClipboardTarget'))?.decodeText() ===
      'preserve destination catalog',
    'Cross-document paste replaced destination catalog data',
  );
  assert(
    !crossDocumentPdf.catalog.has(PDFName.of('PdfStudioObjectFixture')),
    'Portable paste copied source document catalog metadata',
  );
  const crossDocumentText = await independentlyRead(crossDocumentBytes);
  assert(
    crossDocumentText.text.includes('Independent clipboard destination') &&
      crossDocumentText.text.includes('Reflowed paragraph') &&
      crossDocumentText.text.includes('Two styled runs'),
    'Independent extraction did not find both the destination text and portable styled content',
  );
  const crossDocumentPath = join(temporary, 'Cross-document edited.pdf');
  await writeFile(crossDocumentPath, crossDocumentBytes);
  await writeFile('tmp/object-cross-document.pdf', crossDocumentBytes);
  snapshot = await newDocumentAndImport(crossDocumentPath);
  const reopenedFrame = snapshot.pdfEditing.objects.find(
    (object) =>
      object.kind === 'text' &&
      object.text_frame?.runs.some((run) => run.text.includes('Reflowed paragraph')),
  );
  assert(
    reopenedFrame?.capabilities.reflow_text &&
      reopenedFrame.text_frame.runs[0].underline &&
      reopenedFrame.text_frame.runs[0].size === 18 &&
      reopenedFrame.text_frame.runs[1].size === 14,
    'Saved portable content did not reopen with its native styled-run metadata',
  );
  assert(
    snapshot.pdfEditing.objects.some(
      (object) =>
        object.kind === 'path' &&
        object.capabilities.edit_path &&
        object.viewPath?.segments.some((segment) => segment.type === 'cubic'),
    ),
    'Saved portable vector content did not reopen as an editable path',
  );
  report.crossDocument = {
    sourceDocument,
    destinationDocument,
    reopenedDocument: snapshot.pdfEditing.documentId,
    copiedObjects: 2,
    nativeTextRuns: reopenedFrame.text_frame.runs.length,
    portableFontReflow: true,
    transformedFramePreserved: true,
    bytes: crossDocumentBytes.length,
    independentlyExtracted: true,
    destinationCatalogPreserved: true,
    reopenedEditable: true,
  };
  console.log(
    'ok  cross-project portable frame/path paste, independent save validation and native editable reopen',
  );
  assert(
    (report.pathSectionReopens || 0) === 0,
    'The active native node inspector collapsed after an edit',
  );
  assert(page.errors.length === 0, `Browser errors: ${page.errors.join('\n')}`);
  report.passed = true;
} catch (error) {
  failure = error;
  report.error = String(error.stack || error);
  if (page) {
    report.state = await state().catch(() => null);
    report.layout = await page.evaluate(layoutExpression).catch(() => null);
    await page.screenshot('tmp/browser-failure.png').catch(() => {});
    await writeFile('tmp/browser-failure-layout.json', JSON.stringify(report, null, 2)).catch(
      () => {},
    );
  }
} finally {
  if (page) {
    report.browserErrors = [...page.errors];
    await page.close().catch((error) => {
      failure ||= error;
    });
  }
  await mkdir('tmp', { recursive: true });
  await writeFile('tmp/object-editing.json', `${JSON.stringify(report, null, 2)}\n`);
  await rm(temporary, { recursive: true, force: true });
}
if (failure) throw failure;
console.log('Pdf Studio native PDF object editing workflow passed');
