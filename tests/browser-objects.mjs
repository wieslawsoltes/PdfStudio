#!/usr/bin/env node
// Actual native pointer/touch input, original-PDF mutations, and independently reopened output.
import { mkdtemp, mkdir, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { PDFDocument, PDFName, PDFRawStream } from 'pdf-lib';
import { open, sleep, assert, colours } from '../FerroUI/scripts/browser/harness.mjs';
import { pdfObjectFixture, replacementImageFixture } from './fixtures/pdf-object-fixture.mjs';

const stateExpression = 'JSON.parse(pdfStudio.studioState())';
const layoutExpression = 'JSON.parse(pdfStudio.studioLayout())';
const workspaceExpression = 'JSON.parse(pdfStudio.studioWorkspaceState())';
const temporary = await mkdtemp(join(tmpdir(), 'pdf-studio-object-workflow-'));
const report = { passed: false, stages: [] };
let page, failure, chooser;
const state = () => page.evaluate(stateExpression);
const selected = (snapshot) =>
  snapshot.pdfEditing.objects.filter((object) =>
    snapshot.pdfEditing.selectedObjectIds.includes(object.id),
  );
const near = (a, b, epsilon = 0.003) =>
  a.length === b.length && a.every((value, i) => Math.abs(value - b[i]) <= epsilon);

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
  const end = Date.now() + 20_000;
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
    (object) => object.kind === 'image' && object.parent_id === pasted.id,
  );
  assert(
    pastedImage && near(pasted.viewBounds, pastedImage.viewBounds),
    'The pasted selection must enclose its painted image rather than the source page',
  );
  await panelAction('pdf-object-mode', true);
  await page.waitFor(`!${workspaceExpression}.panelVisible`, 20_000);
  await capture('mobile-pdf-object-paste');
  console.log('ok  native cross-page copy/paste on rotated CropBox/UserUnit page');

  const bytes = await page.evaluate(
    '(async()=>Array.from(new Uint8Array(await (await pdfStudioHost.pdf.save()).blob.arrayBuffer())))()',
  );
  const saved = new Uint8Array(bytes),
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
