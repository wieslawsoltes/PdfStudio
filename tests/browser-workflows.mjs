#!/usr/bin/env node
// Native input exercises workflow orchestration against the compiled engine,
// actual PDF import, project database, and retained document workspace.
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { PDFDocument, StandardFonts, rgb } from 'pdf-lib';
import { open, sleep, assert } from '../FerroUI/scripts/browser/harness.mjs';

const site = process.argv[2] || 'dist';
const stateExpression = 'JSON.parse(pdfStudio.studioState())';
const layoutExpression = 'JSON.parse(pdfStudio.studioLayout())';
const workspaceExpression = 'JSON.parse(pdfStudio.studioWorkspaceState())';
const temporary = await mkdtemp(join(tmpdir(), 'pdf-studio-workflows-'));
const report = { passed: false, stages: [], layouts: [], externalRequests: [] };
let page, chooser;
const state = () => page.evaluate(stateExpression);
const workflow = async () => (await state()).workflow;
const workspace = () => page.evaluate(workspaceExpression);
const layout = () => page.evaluate(layoutExpression);

async function frames() {
  await page.evaluate(
    'new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve(true))))',
  );
}
async function wait(predicate, timeout = 60_000) {
  await page.waitFor(
    `(()=>{const s=${stateExpression},w=s.workflow,a=w?.active,c=a?.current;return !s.busy&&(${predicate});})()`,
    timeout,
  );
  const s = await state();
  assert(!s.error, `Application error: ${s.error}`);
  assert(!s.workflow?.error, `Workflow error: ${s.workflow?.error}`);
  return s;
}
async function native(command) {
  await page.evaluate(
    `pdfStudio.studioGuidanceDispatch(${JSON.stringify(JSON.stringify(command))})`,
  );
}
async function rawRect(name) {
  return page.evaluate(
    `(()=>{const r=${layoutExpression}.find(x=>x.name===${JSON.stringify(name)}&&x.width>0&&x.height>0);return r?{...r,height:r.type==='Expander'?Math.min(r.height,44):r.height}:null;})()`,
  );
}
async function rect(name) {
  let previous;
  const end = Date.now() + 45_000;
  while (Date.now() < end) {
    await frames();
    const r = await rawRect(name),
      viewport = await page.evaluate('({width:innerWidth,height:innerHeight})');
    if (
      r &&
      r.x >= -1 &&
      r.y >= -1 &&
      r.x + r.width <= viewport.width + 1 &&
      r.y + r.height <= viewport.height + 1 &&
      previous &&
      ['x', 'y', 'width', 'height'].every((key) => Math.abs(r[key] - previous[key]) < 0.1)
    )
      return r;
    previous = r;
  }
  throw new Error(`Native control ${name} is not reachable: ${JSON.stringify(previous)}`);
}
async function scrollTo(name, owner = 'workflows-scroll') {
  let previous,
    pixelsPerWheel = 1,
    maxStep = 300;
  for (let attempt = 0; attempt < 70; attempt++) {
    await frames();
    const position = await page.evaluate(
      `(()=>{const all=${layoutExpression},r=all.find(x=>x.name===${JSON.stringify(name)}&&x.width>0&&x.height>0),v=all.find(x=>x.name===${JSON.stringify(owner)}&&x.width>0&&x.height>0);if(!r||!v)return null;const top=Math.max(0,v.y),bottom=Math.min(innerHeight,v.y+v.height);return {ready:r.y>=top-1&&r.y+r.height<=bottom+1,fits:r.height<=bottom-top,x:v.x+v.width/2,y:(top+bottom)/2,itemY:r.y,delta:r.y+r.height/2-(top+bottom)/2};})()`,
    );
    assert(position, `${name} or ${owner} is missing`);
    assert(position.fits, `${name} cannot fit inside ${owner}`);
    if (position.ready) return;
    if (previous) {
      const motion = previous.itemY - position.itemY;
      if (motion * previous.wheel > 0)
        pixelsPerWheel = Math.max(0.05, Math.min(20, motion / previous.wheel));
      if (previous.delta * position.delta < 0) maxStep = Math.max(1, maxStep / 2);
    }
    const wheel =
      Math.sign(position.delta) *
      Math.min(maxStep, Math.max(0.5, Math.abs(position.delta) / pixelsPerWheel));
    previous = { itemY: position.itemY, delta: position.delta, wheel };
    await page.wheel(position.x, position.y, 0, wheel);
  }
  throw new Error(`Could not scroll to ${name}`);
}
async function activate(name, { scroll = true, touch = false, owner = 'workflows-scroll' } = {}) {
  if (scroll) await scrollTo(name, owner);
  const r = await rect(name);
  assert(r.width >= 43.9 && r.height >= 43.9, `${name} is smaller than44 CSS pixels`);
  const x = r.x + r.width / 2,
    y = r.y + r.height / 2;
  if (touch) {
    await page.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] });
    await page.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
    await sleep(100);
  } else await page.click(x, y);
  return r;
}
async function setText(key, value) {
  const name = `workflow-field-${key}`;
  await activate(name);
  await page.press('a', ['ctrl']);
  await page.type(String(value));
  await page.press('Tab');
  await wait(
    key === 'recipeName'
      ? `a.recipeName===${JSON.stringify(String(value))}`
      : `c.fields.some(f=>f.key===${JSON.stringify(key)}&&String(f.value)===${JSON.stringify(String(value))})`,
  );
}
async function select(key, value) {
  const field = (await workflow()).active.current.fields.find((field) => field.key === key);
  assert(field, `Missing workflow field ${key}`);
  const index = field.options.findIndex((option) => option.value === value);
  assert(index >= 0, `Missing option ${value}`);
  await activate(`workflow-field-${key}`);
  await page.press('Home');
  for (let i = 0; i < index; i++) await page.press('ArrowDown');
  await page.press('Enter');
  await wait(
    `c.fields.some(f=>f.key===${JSON.stringify(key)}&&f.value===${JSON.stringify(value)})`,
  );
}
async function screenshot(name) {
  const path = `tmp/workflows-${name}.png`;
  await page.screenshot(path);
  return path;
}
async function importFixture(file) {
  chooser = null;
  await page.send('Page.setInterceptFileChooserDialog', { enabled: true });
  try {
    await activate('workflow-execute-import');
    const end = Date.now() + 15_000;
    while (!chooser && Date.now() < end) await sleep(25);
    assert(chooser, 'The workflow import action did not open the native file chooser');
    await page.send('DOM.setFileInputFiles', {
      backendNodeId: chooser.backendNodeId,
      files: [file],
    });
  } finally {
    await page.send('Page.setInterceptFileChooserDialog', { enabled: false });
  }
  await wait('s.pages.length===6', 120_000);
}
async function start(id) {
  if (!(await workflow()).library) {
    if ((await workspace()).destination === 'workflows') await activate('workflow-library-return');
    else await native({ type: 'workflow', action: 'open' });
  }
  const s = await wait('w.library&&w.templates.length>300');
  const template = s.workflow.templates.find((item) => item.id === id);
  assert(template, `Missing workflow template ${id}`);
  await activate('workflow-search');
  await page.press('a', ['ctrl']);
  await page.type(template.title);
  await page.press('Tab');
  await frames();
  await activate(`workflow-template-${id}`);
  return wait(`a?.templateId===${JSON.stringify(id)}&&c?.id`);
}
async function advance(expected) {
  await activate('workflow-advance');
  return wait(
    expected === 'completed' ? "a.status==='completed'" : `c?.id===${JSON.stringify(expected)}`,
  );
}

async function verifyOrganize(file) {
  console.log(
    'Workflows: native library, PDF import, organization, output projects, and saved recipe.',
  );
  await scrollTo('home-workflows', 'home-scroll');
  await activate('home-workflows', { owner: 'home-scroll' });
  const initial = await wait('w.library&&w.templates.length>300');
  assert(initial.pages.length === 0, 'Opening workflows created a page');
  const templates = initial.workflow.templates;
  assert(
    ['scan-batch', 'organize-pages', 'batch-ocr', 'edit-document', 'recipe-builder'].every((id) =>
      templates.some((item) => item.id === id),
    ),
    'A built-in workflow is absent',
  );
  await start('organize-pages');
  let s = await wait("c.id==='collect'");
  assert(!s.workflow.active.current.canAdvance, 'An empty collection can advance');
  await activate('workflow-advance');
  assert(
    (await workflow()).active.current.id === 'collect',
    'Disabled Continue advanced an empty workflow',
  );
  await importFixture(file);
  const sourceIds = (await state()).pages.map((p) => p.id);
  if ((await workspace()).destination !== 'workflows')
    await activate('workflow-return', { scroll: false });
  await advance('organize');
  await select('split', 'fixed');
  await setText('pagesPerDocument', '2');
  await setText('nameTemplate', 'Workflow-{nnn}');
  await activate('workflow-execute-preview');
  s = await wait('c.preview.documents.length===3&&c.preview.documents.every(d=>d.pageCount===2)');
  assert(s.workflow.active.current.canAdvance, 'Valid document preview is blocked');
  report.stages.push({
    name: 'preview-three-documents',
    outputs: s.workflow.active.current.preview.documents,
    sourceIds,
  });
  await screenshot('organize-desktop');
  await activate('workflow-pause');
  await wait("a.status==='paused'");
  await activate('workflow-resume');
  await wait("a.status!=='paused'&&c.id==='organize'");
  await advance('create');
  await activate('workflow-execute-run-step');
  s = await wait("c.id==='review'&&a.results.length===3", 120_000);
  assert(
    s.pages.map((p) => p.id).join('|') === sourceIds.join('|'),
    'Creating output projects changed or discarded source pages',
  );
  const resultIds = s.workflow.active.results.map((result) => result.id);
  assert(new Set(resultIds).size === 3, 'Output projects did not have distinct identities');
  assert(
    s.workflow.active.results.every((result) => result.pageCount === 2),
    'Output page count differs from preview',
  );
  await advance('completed');
  await screenshot('results-desktop');
  await setText('recipeName', 'Two-page document archive');
  await activate('workflow-save-template');
  await wait("w.message.includes('Saved')&&w.message.includes('Two-page document archive')");
  const saved = await page.evaluate('pdfStudioHost.workflows.recipes()');
  const recipe = saved.find((item) => item.recipe.name === 'Two-page document archive');
  assert(
    recipe?.recipe.config.pagesPerDocument === 2,
    'The saved recipe lost its document boundary setting',
  );
  assert(recipe.recipe.templateId === 'organize-pages', 'The saved recipe lost its workflow type');
  report.stages.push({
    name: 'reusable-workflow-save',
    recipeId: recipe.id,
    title: recipe.recipe.name,
  });
  await activate(`workflow-result-${resultIds[0]}`);
  s = await wait('s.pages.length===2');
  assert(
    (await workspace()).destination === 'document',
    'Opening a result did not reveal its document',
  );
  report.stages.push({
    name: 'atomic-project-output',
    resultIds,
    openedTitle: s.title,
    pageCount: s.pages.length,
    pauseResume: true,
  });
}

async function verifyManualWorkflow() {
  console.log('Workflows: manual tool operation receipt.');
  await start('tool:pages/rotate');
  await advance('perform');
  assert(
    !(await workflow()).active.current.canAdvance,
    'A manual action can complete without a receipt',
  );
  const before = await state();
  await activate('workflow-show-tool');
  assert((await workspace()).destination === 'document', 'Manual tool is not visible');
  assert((await workspace()).panel === 'pages', 'Manual workflow opened the wrong tool');
  for (const [name, destination] of [
    ['nav-workflows', 'workflows'],
    ['nav-document', 'document'],
  ]) {
    const r = await rect(name);
    await page.click(r.x + r.width / 2, r.y + r.height / 2);
    await page.waitFor(
      `${workspaceExpression}.destination===${JSON.stringify(destination)}`,
      15_000,
    );
    if (destination === 'workflows') await wait('w.library');
  }
  await wait('!w.library&&w.templates.length===0');
  assert(
    (await workflow()).active.current.id === 'perform',
    'Leaving the library lost the pending manual task',
  );
  await rect('workflow-return');
  if (!(await rawRect('rotate'))) await activate('page-options', { scroll: false });
  await scrollTo('rotate', 'page-actions-scroll');
  await activate('rotate', { owner: 'page-actions-scroll' });
  await wait("a.current.id==='review'");
  const after = await state();
  assert(
    after.previewRevision !== before.previewRevision,
    'The real rotate command did not update document content',
  );
  await activate('workflow-return', { scroll: false });
  await wait("c.id==='review'");
  await advance('completed');
  report.stages.push({
    name: 'manual-tool-operation-proof',
    beforeRevision: before.previewRevision,
    afterRevision: after.previewRevision,
  });
}

async function verifyScanReview() {
  console.log('Workflows: scan quality review and confirmed separators.');
  await start('scan-batch');
  await activate('workflow-execute-add-blank');
  let s = await wait('s.pages.length===3');
  const blankId = s.pages[2].id;
  const sourceIds = s.pages.map((item) => item.id);
  if ((await workspace()).destination !== 'workflows')
    await activate('workflow-return', { scroll: false });
  await advance('analyze');
  await activate('workflow-execute-run-step');
  s = await wait("c.id==='quality'", 120_000);
  assert(s.pages.length === 3, 'Quality analysis deleted a source page');
  await select('reviewFilter', 'blank');
  s = await wait(`c.preview.pages.some(p=>p.id===${JSON.stringify(blankId)}&&p.issues.length)`);
  const finding = s.workflow.active.current.preview.pages.find((item) => item.id === blankId);
  await activate(`workflow-page-${blankId}`);
  await page.waitFor(`${workspaceExpression}.destination==='document'`, 15_000);
  await activate('workflow-return', { scroll: false });
  await activate('workflow-execute-mark-separator');
  await advance('organize');
  await select('split', 'blank');
  await activate('workflow-field-excludeSeparators');
  s = await wait("c.fields.some(f=>f.key==='excludeSeparators'&&f.value===true)");
  assert(!s.workflow.active.current.canAdvance, 'Unreviewed separator exclusion is permitted');
  await activate('workflow-execute-confirm-separators');
  s = await wait('c.canAdvance&&c.preview.documents.reduce((n,d)=>n+d.pageCount,0)===2');
  await advance('create');
  await activate('workflow-execute-run-step');
  s = await wait("c.id==='review'&&a.results.length===1", 120_000);
  assert(
    s.pages.map((item) => item.id).join('|') === sourceIds.join('|'),
    'Separator omission modified the original source stack',
  );
  assert(
    s.workflow.active.results[0].pageCount === 2,
    'The confirmed separator was not omitted from the output',
  );
  await advance('completed');
  report.stages.push({
    name: 'scan-quality-and-confirmed-separators',
    sourceIds,
    blankId,
    finding,
    outputPageCount: 2,
    sourcePageCount: 3,
  });
}

async function verifySimulatedCamera() {
  console.log('Workflows: simulated camera batches and page retake.');
  await start('scan-batch');
  const before = (await state()).pages.length;
  await activate('workflow-execute-camera');
  await wait('s.cameraOpen', 60_000);
  await page.waitFor("!!document.querySelector('video')?.videoWidth", 30_000);
  const stream = await page.evaluate("document.querySelector('video').srcObject.id");
  await activate('camera-capture', { scroll: false });
  let s = await wait(`s.cameraOpen&&s.pages.length===${before + 1}`, 120_000);
  const first = s.pages.at(-1).id;
  await activate('workflow-camera-next-document', { scroll: false });
  await wait("s.cameraOpen&&w.message.includes('new document')");
  assert(
    (await page.evaluate("document.querySelector('video').srcObject.id")) === stream,
    'Starting the next captured document restarted the camera stream',
  );
  await activate('camera-capture', { scroll: false });
  s = await wait(`s.cameraOpen&&s.pages.length===${before + 2}`, 120_000);
  const last = s.pages.at(-1).id;
  await activate('camera-close', { scroll: false });
  await wait('!s.cameraOpen');
  if ((await workspace()).destination !== 'workflows')
    await activate('workflow-return', { scroll: false });
  await select('scope', 'range');
  await setText('range', `${before + 1}-${before + 2}`);
  await wait('c.preview.documents.length===2&&c.preview.documents.every(d=>d.pageCount===1)');
  await advance('analyze');
  await activate('workflow-execute-run-step');
  await wait("c.id==='quality'", 120_000);
  await activate(`workflow-page-${last}`);
  await activate('workflow-return', { scroll: false });
  await activate('workflow-execute-camera');
  await wait('s.cameraOpen');
  await page.waitFor("!!document.querySelector('video')?.videoWidth", 30_000);
  const original = await state();
  await activate('workflow-camera-retake', { scroll: false });
  s = await wait(`s.cameraOpen&&s.previewRevision>${original.previewRevision}`, 120_000);
  assert(
    s.pages.map((item) => item.id).join('|') === original.pages.map((item) => item.id).join('|'),
    'Retaking a page appended or discarded a page instead of replacing its content',
  );
  assert(s.selectedId === last, 'Retaking changed the selected page identity');
  await activate('camera-close', { scroll: false });
  await wait(
    '!s.cameraOpen&&c.preview.documents.length===2&&c.preview.documents.every(d=>d.pageCount===1)',
  );
  if ((await workspace()).destination !== 'workflows')
    await activate('workflow-return', { scroll: false });
  await activate('workflow-cancel');
  await wait("a.status==='cancelled'");
  report.stages.push({
    name: 'simulated-camera-batches-and-retake',
    device: 'Chromium fake capture device',
    first,
    last,
    sourcePageCount: s.pages.length,
    retainedStream: true,
    retainedRetakeIdentity: true,
  });
}

async function verifyPhone() {
  console.log('Workflows: phone and short-phone native controls.');
  for (const viewport of [
    { name: 'phone', width: 320, height: 844 },
    { name: 'short-phone', width: 390, height: 360 },
  ]) {
    await page.resize(viewport.width, viewport.height);
    await page.waitFor(`${workspaceExpression}.width===${viewport.width}`, 20_000);
    await start('scan-batch');
    const targets = [];
    for (const name of [
      'workflow-field-scope',
      'workflow-execute-import',
      'workflow-execute-camera',
      'workflow-advance',
      'workflow-pause',
    ]) {
      await scrollTo(name);
      const r = await rect(name);
      assert(r.width >= 43.9 && r.height >= 43.9, `${name} is too small on ${viewport.name}`);
      targets.push({ name, ...r });
    }
    await scrollTo('workflow-execute-import');
    const image = await screenshot(viewport.name);
    await activate('workflow-execute-camera', { touch: true });
    await wait('s.cameraOpen');
    const cameraTargets = [];
    for (const name of [
      'camera-capture',
      'camera-switch',
      'camera-close',
      'workflow-camera-next-document',
    ]) {
      const r = await rect(name);
      assert(r.width >= 43.9 && r.height >= 43.9, `${name} is too small on ${viewport.name}`);
      cameraTargets.push({ name, ...r });
    }
    const cameraImage = await screenshot(`camera-${viewport.name}`);
    await activate('camera-close', { scroll: false, touch: true });
    await wait('!s.cameraOpen');
    if ((await workspace()).destination !== 'workflows')
      await activate('workflow-return', { scroll: false, touch: true });
    await activate('workflow-show-tool', { touch: true });
    await page.waitFor(`${workspaceExpression}.destination==='document'`, 15_000);
    const returnTarget = await rect('workflow-return');
    assert(returnTarget.height >= 44, 'Workflow return is inaccessible beside the manual canvas');
    await activate('workflow-return', { scroll: false, touch: true });
    await wait("a.templateId==='scan-batch'");
    await activate('workflow-cancel', { touch: true });
    await wait("a.status==='cancelled'");
    report.layouts.push({ ...viewport, targets, image, returnTarget, cameraTargets, cameraImage });
  }
}

try {
  await mkdir('tmp', { recursive: true });
  const doc = await PDFDocument.create(),
    font = await doc.embedFont(StandardFonts.Helvetica);
  for (let index = 0; index < 6; index++) {
    const p = doc.addPage([420, 595]);
    p.drawText(`Batch source page ${index + 1}`, {
      x: 36,
      y: 540,
      size: 20,
      font,
      color: rgb(0.1, 0.1, 0.1),
    });
    p.drawText(`Document ${Math.floor(index / 2) + 1} - ${index % 2 ? 'back' : 'front'}`, {
      x: 36,
      y: 500,
      size: 14,
      font,
    });
    p.drawRectangle({
      x: 36,
      y: 60,
      width: 348,
      height: 400,
      borderWidth: 1,
      borderColor: rgb(0.4, 0.4, 0.4),
    });
  }
  const file = join(temporary, 'workflow-six-pages.pdf');
  await writeFile(file, await doc.save());
  page = await open(site, {
    width: 1280,
    height: 900,
    navigate: false,
    network: true,
    chromeArgs: ['--use-fake-ui-for-media-stream', '--use-fake-device-for-media-stream'],
  });
  page.on('Page.fileChooserOpened', (value) => {
    chooser = value;
  });
  page.on('Network.requestWillBeSent', ({ request }) => {
    if (/^https?:/.test(request.url) && !/^http:\/\/127\.0\.0\.1(?::\d+)?\//.test(request.url))
      report.externalRequests.push(request.url);
  });
  await page.navigate();
  await page.waitFor(
    `globalThis.pdfStudioHost?.workflows&&globalThis.pdfStudio?.studioGuidanceDispatch&&${layoutExpression}.some(x=>x.name==='home-workflows')`,
    180_000,
  );
  await page.waitForView();
  await verifyOrganize(file);
  await verifyManualWorkflow();
  await verifyScanReview();
  await verifySimulatedCamera();
  await verifyPhone();
  assert(page.errors.length === 0, `Browser errors: ${page.errors.join('\n')}`);
  assert(
    report.externalRequests.length === 0,
    'Workflow UI made unexpected external network requests',
  );
  report.passed = true;
  console.log(JSON.stringify(report, null, 2));
  console.log(
    'Native workflow execution, batch organization, manual tools, and responsive layout passed.',
  );
} catch (error) {
  report.error = error?.stack || String(error);
  if (page) {
    report.lastState = await state().catch(() => null);
    report.lastWorkspace = await workspace().catch(() => null);
    report.lastLayout = await layout().catch(() => null);
    report.failureImage = await screenshot('failure').catch(() => null);
  }
  throw error;
} finally {
  await writeFile('tmp/workflows-browser-report.json', JSON.stringify(report, null, 2) + '\n');
  if (page) await page.close();
  await rm(temporary, { recursive: true, force: true });
}
