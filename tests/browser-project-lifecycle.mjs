#!/usr/bin/env node
// Ordinary project creation/opening from a fresh browser, before any workflow
// or editing tour. Uses native controls, real IndexedDB, real file pickers and
// actual project downloads in an isolated profile.
import { mkdir, mkdtemp, readdir, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { PDFDocument } from 'pdf-lib';
import { open, sleep, assert } from '../FerroUI/scripts/browser/harness.mjs';

const site = process.argv[2] || 'dist';
const temporary = await mkdtemp(join(tmpdir(), 'pdf-studio-project-lifecycle-'));
const report = { passed: false, stages: [], externalRequests: [] };
const stateExpression = 'JSON.parse(pdfStudio.studioState())';
const layoutExpression = 'JSON.parse(pdfStudio.studioLayout())';
const workspaceExpression = 'JSON.parse(pdfStudio.studioWorkspaceState())';
let page, chooser;
let storageUnavailable = false;
const state = () => page.evaluate(stateExpression);
const workspace = () => page.evaluate(workspaceExpression);
function stage(value) {
  report.stages.push(value);
  console.log(`Project lifecycle: ${value.name}`);
}
async function frames() {
  await page.evaluate(
    'new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))',
  );
}
async function settled(predicate = 'true', timeout = 30_000) {
  await page.waitFor(
    `(()=>{const s=${stateExpression};return !s.busy&&!s.projectLibrary.busy&&(${predicate});})()`,
    timeout,
  );
  const value = await state();
  assert(!value.error, `Application error: ${value.error}`);
  if (storageUnavailable) {
    assert(
      !value.projectLibrary.available,
      'The no-IndexedDB fixture unexpectedly has project storage',
    );
  } else {
    assert(!value.projectLibrary.error, `Project error: ${value.projectLibrary.error}`);
    assert(!value.workflow?.error, `Workflow error: ${value.workflow?.error}`);
  }
  return value;
}
async function ready() {
  await page.waitFor(`globalThis.pdfStudioHost&&globalThis.pdfStudio?.studioLayout`, 180_000);
  await page.evaluate('pdfStudioHost.ready().then(()=>true)');
  await page.waitFor(
    `${stateExpression}.projectLibrary?.available===${!storageUnavailable}`,
    30000,
  );
  await page.waitForView();
  await page.waitFor(
    "(()=>{const splash=document.querySelector('.ferroui-splash');return !splash||getComputedStyle(splash).display==='none';})()",
    30_000,
  );
  return settled();
}
async function rect(name) {
  let previous;
  const deadline = Date.now() + 15_000;
  while (Date.now() < deadline) {
    await frames();
    const result = await page.evaluate(
      `(()=>{const r=${layoutExpression}.find(x=>x.name===${JSON.stringify(name)}&&x.width>0&&x.height>0);return r?{...r,height:r.type==='Expander'?Math.min(r.height,44):r.height}:null;})()`,
    );
    const viewport = await page.evaluate('({width:innerWidth,height:innerHeight})');
    if (
      result &&
      result.x >= -1 &&
      result.y >= -1 &&
      result.x + result.width <= viewport.width + 1 &&
      result.y + result.height <= viewport.height + 1 &&
      previous &&
      ['x', 'y', 'width', 'height'].every((key) => Math.abs(result[key] - previous[key]) < 0.1)
    )
      return result;
    previous = result;
  }
  throw new Error(`Native control ${name} is not reachable: ${JSON.stringify(previous)}`);
}
async function scrollTo(name, owner) {
  let previous,
    pixelsPerWheel = 1,
    maxStep = 300;
  for (let attempt = 0; attempt < 65; attempt++) {
    await frames();
    const position = await page.evaluate(
      `(()=>{const all=${layoutExpression},r=all.find(x=>x.name===${JSON.stringify(name)}&&x.width>0&&x.height>0),v=all.find(x=>x.name===${JSON.stringify(owner)}&&x.width>0&&x.height>0);if(!r||!v)return null;const top=Math.max(0,v.y),bottom=Math.min(innerHeight,v.y+v.height),height=r.type==='Expander'?Math.min(r.height,44):r.height;return {ready:r.y>=top-1&&r.y+height<=bottom+1,x:v.x+v.width/2,y:(top+bottom)/2,itemY:r.y,delta:r.y+height/2-(top+bottom)/2};})()`,
    );
    assert(position, `Missing ${name} or ${owner}`);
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
  throw new Error(`Cannot scroll ${name} into ${owner}`);
}
async function click(name, owner) {
  if (owner) await scrollTo(name, owner);
  const value = await rect(name);
  await page.click(value.x + value.width / 2, value.y + value.height / 2);
}
async function navigate(destination) {
  const current = await workspace();
  if (current.phone && !current.navigationOverlayOpen) {
    await click('toggle-navigation');
    await page.waitFor(`${workspaceExpression}.navigationOverlayOpen`, 15000);
  }
  await click(`nav-${destination}`);
  await page.waitFor(`${workspaceExpression}.destination===${JSON.stringify(destination)}`, 15000);
  await settled();
}
async function projects() {
  await navigate('files');
  await click('files-projects-tab');
  await page.waitFor(
    `${layoutExpression}.some(x=>x.name==='project-new'&&x.width>0&&x.height>0)`,
    15000,
  );
}
async function projectControl(name) {
  const separate = await page.evaluate(
    `${layoutExpression}.some(x=>x.name==='projects-details-scroll'&&x.width>0&&x.height>0)`,
  );
  await click(
    name,
    separate && /^project-(open|rename|favorite|trash|duplicate)/.test(name)
      ? 'projects-details-scroll'
      : 'projects-scroll',
  );
}
async function selectProject(id) {
  await projectControl(`project-item-${id}`);
  return settled(`s.projectLibrary.selectedId===${JSON.stringify(id)}`);
}
async function openSaved(id) {
  await projects();
  await selectProject(id);
  await projectControl('project-open');
  return settled(`s.projectLibrary.currentId===${JSON.stringify(id)}`);
}
async function pick(name, file, owner = 'home-scroll') {
  chooser = null;
  await page.send('Page.setInterceptFileChooserDialog', { enabled: true });
  try {
    await click(name, owner);
    const deadline = Date.now() + 15000;
    while (!chooser && Date.now() < deadline) await sleep(25);
    assert(chooser?.backendNodeId, `${name} did not open the native chooser`);
    const result = await page.send('DOM.setFileInputFiles', {
      backendNodeId: chooser.backendNodeId,
      files: [file],
    });
    assert(!result.error, `Could not choose ${file}: ${JSON.stringify(result)}`);
  } finally {
    await page.send('Page.setInterceptFileChooserDialog', { enabled: false });
  }
}
async function download(extension, directory = temporary) {
  const deadline = Date.now() + 30000;
  while (Date.now() < deadline) {
    const names = await readdir(directory);
    const result = names.find((name) => name.endsWith(extension));
    if (result && !names.some((name) => name.endsWith('.crdownload')))
      return join(directory, result);
    await sleep(50);
  }
  throw new Error(`Download ${extension} did not finish`);
}
async function showWorkflowTool(templateId) {
  // Select the definition through the native command boundary, then exercise
  // its actual Continue/Open tool controls. Library search is covered by the
  // workflow suite; this gate targets destination routing and real receipts.
  await page.evaluate(
    `pdfStudio.studioGuidanceDispatch(${JSON.stringify(JSON.stringify({ type: 'workflow', action: 'start', templateId }))})`,
  );
  await settled(
    `s.workflow.active?.templateId===${JSON.stringify(templateId)}&&s.workflow.active.current.id==='prepare'`,
  );
  await click('workflow-advance', 'workflows-scroll');
  await settled("s.workflow.active.current.id==='perform'");
  await click('workflow-show-tool', 'workflows-scroll');
}
async function finishWorkflow() {
  await settled("s.workflow.active.current.id==='review'");
  await click('workflow-return');
  await page.waitFor(`${workspaceExpression}.destination==='workflows'`, 15000);
  await click('workflow-advance', 'workflows-scroll');
  await settled("s.workflow.active.status==='completed'");
}
function observePage() {
  page.on('Page.fileChooserOpened', (event) => {
    chooser = event;
  });
  page.on('Network.requestWillBeSent', ({ request }) => {
    if (/^https?:/.test(request.url) && !/^http:\/\/127\.0\.0\.1(?::\d+)?\//.test(request.url))
      report.externalRequests.push(request.url);
  });
}
async function verifyTemporaryProjects() {
  await page.close();
  page = null;
  storageUnavailable = true;
  const directory = join(temporary, 'temporary-project-downloads');
  await mkdir(directory);
  page = await open(site, {
    width: 1280,
    height: 900,
    network: true,
    navigate: false,
    initScript:
      "Object.defineProperty(globalThis,'indexedDB',{value:undefined,configurable:true});",
  });
  observePage();
  await page.browserSend('Browser.setDownloadBehavior', {
    behavior: 'allow',
    downloadPath: directory,
  });
  await page.navigate();
  await ready();
  await click('home-new-project', 'home-scroll');
  let current = await settled('s.pages.length===0&&s.canUndo');
  const temporaryId = current.documentId;
  await rect('home-current-document');
  await page.screenshot('tmp/project-lifecycle-temporary.png');
  await click('empty-blank', 'home-scroll');
  current = await settled('s.pages.length===1', 60000);
  const pageId = current.pages[0].id;
  await projects();
  await projectControl('project-new');
  await settled(`s.pages.length===0&&s.documentId!==${JSON.stringify(temporaryId)}&&s.canUndo`);
  await page.press('z', ['ctrl']);
  await settled(
    `s.documentId===${JSON.stringify(temporaryId)}&&s.pages.length===1&&s.pages[0].id===${JSON.stringify(pageId)}`,
  );
  await click('nav-export');
  await page.waitFor(`${workspaceExpression}.panel==='export'`, 15000);
  await click('save-project', 'inspector-scroll');
  const archive = await download('.pdfstudio', directory);
  await settled();
  await navigate('home');
  await click('home-new-project', 'home-scroll');
  current = await settled(`s.pages.length===0&&s.documentId!==${JSON.stringify(temporaryId)}`);
  const beforeOpen = current.documentId;
  await pick('open-project', archive);
  await settled(`s.pages.length===1&&s.pages[0].id===${JSON.stringify(pageId)}`, 60000);
  await page.press('z', ['ctrl']);
  await settled(`s.documentId===${JSON.stringify(beforeOpen)}&&s.pages.length===0`);
  assert(page.errors.length === 0, `Temporary-project browser errors: ${page.errors.join('\n')}`);
  stage({ name: 'unavailable-indexeddb-create-export-open-and-undo', temporaryId, pageId });
}

try {
  await mkdir('tmp', { recursive: true });
  const pdf = await PDFDocument.create();
  pdf
    .addPage([420, 595])
    .drawText('Ordinary project lifecycle, page one', { x: 30, y: 500, size: 14 });
  pdf
    .addPage([420, 595])
    .drawText('Ordinary project lifecycle, page two', { x: 30, y: 500, size: 14 });
  const fixture = join(temporary, 'project-input.pdf');
  await writeFile(fixture, await pdf.save());
  page = await open(site, { width: 1280, height: 900, network: true, navigate: false });
  observePage();
  await page.browserSend('Browser.setDownloadBehavior', {
    behavior: 'allow',
    downloadPath: temporary,
  });
  await page.navigate();
  let initial = await ready();
  assert(
    initial.pages.length === 0 && !initial.projectLibrary.currentId,
    'Cold start already has a project',
  );
  assert(!initial.workflow?.active, 'Cold start unexpectedly has an active workflow');

  await click('home-new-project', 'home-scroll');
  let current = await settled('s.projectLibrary.currentId&&s.pages.length===0');
  const first = current.projectLibrary.currentId;
  assert(
    current.projectLibrary.items.some((item) => item.id === first && item.pageCount === 0),
    'New empty project is missing from its catalog',
  );
  await rect('home-current-document');
  await rect('empty-import');
  await rect('empty-blank');
  await page.screenshot('tmp/project-lifecycle-empty-desktop.png');
  stage({ name: 'cold-start-create', id: first, pageCount: 0 });

  await page.navigate();
  current = await ready();
  assert(
    current.projectLibrary.currentId === first && current.pages.length === 0,
    'Reload did not restore the empty current project',
  );
  await click('home-new-project', 'home-scroll');
  current = await settled(
    `s.projectLibrary.currentId&&s.projectLibrary.currentId!==${JSON.stringify(first)}&&s.pages.length===0`,
  );
  const second = current.projectLibrary.currentId;
  await click(`home-project-${first}`, 'home-scroll');
  await settled(`s.projectLibrary.currentId===${JSON.stringify(first)}&&s.pages.length===0`);
  await click('empty-blank', 'home-scroll');
  current = await settled(
    `s.projectLibrary.currentId===${JSON.stringify(first)}&&s.pages.length===1`,
    60000,
  );
  assert(current.selectedId, 'Adding a blank page did not select it');
  await page.waitFor(`${workspaceExpression}.destination==='document'`, 15000);
  const blankPage = current.pages[0].id;
  stage({ name: 'empty-reload-home-open-add-page', first, second, blankPage });

  current = await openSaved(second);
  assert(current.pages.length === 0, 'Opening the empty project retained another project’s page');
  await page.waitFor(`${workspaceExpression}.destination==='home'`, 15000);
  await pick('empty-import', fixture);
  current = await settled(
    `s.projectLibrary.currentId===${JSON.stringify(second)}&&s.pages.length===2`,
    120000,
  );
  const importedIds = current.pages.map((item) => item.id);
  await openSaved(first);
  await settled(`s.pages.length===1&&s.pages[0].id===${JSON.stringify(blankPage)}`);
  current = await openSaved(second);
  assert(
    JSON.stringify(current.pages.map((item) => item.id)) === JSON.stringify(importedIds),
    'Project reopening changed imported page identities',
  );
  await openSaved(second);
  await page.waitFor(`${workspaceExpression}.destination==='document'`, 15000);
  stage({ name: 'files-open-empty-import-and-switch', first, second, importedIds });

  await click('nav-export');
  await page.waitFor(`${workspaceExpression}.panel==='export'`, 15000);
  await click('save-project', 'inspector-scroll');
  const archive = await download('.pdfstudio');
  await settled();
  await navigate('home');
  await click('home-new-project', 'home-scroll');
  current = await settled(
    `s.projectLibrary.currentId!==${JSON.stringify(second)}&&s.pages.length===0`,
  );
  const third = current.projectLibrary.currentId;
  await pick('open-project', archive);
  current = await settled('s.pages.length===2', 120000);
  assert(
    JSON.stringify(current.pages.map((item) => item.id)) === JSON.stringify(importedIds),
    'Archive opening changed imported page identities',
  );
  assert(
    current.projectLibrary.currentId && current.projectLibrary.currentId !== third,
    'Archive opening did not activate its managed project',
  );
  stage({
    name: 'native-project-download-and-file-open',
    pageCount: current.pages.length,
    projectId: current.projectLibrary.currentId,
  });

  await projects();
  const beforeFailedImport = await state();
  const retryFile = join(temporary, 'unreadable.pdf');
  await writeFile(retryFile, 'This is not a PDF document.');
  await pick('project-import', retryFile, 'projects-scroll');
  await page.waitFor(
    `(()=>{const s=${stateExpression};return !s.busy&&!s.projectLibrary.busy&&s.error?.includes('unreadable.pdf');})()`,
    30000,
  );
  current = await state();
  assert(
    current.projectLibrary.currentId === beforeFailedImport.projectLibrary.currentId &&
      JSON.stringify(current.pages.map((item) => item.id)) ===
        JSON.stringify(beforeFailedImport.pages.map((item) => item.id)),
    'A failed project import replaced the current document with an empty project',
  );
  assert(
    current.projectLibrary.items.length === beforeFailedImport.projectLibrary.items.length,
    'A failed import left a phantom project in the library',
  );
  await writeFile(retryFile, await pdf.save());
  await pick('project-import', retryFile, 'projects-scroll');
  current = await settled(
    `s.pages.length===2&&s.projectLibrary.currentId!==${JSON.stringify(beforeFailedImport.projectLibrary.currentId)}`,
    120000,
  );
  stage({
    name: 'failed-project-import-retains-source-and-retries',
    projectId: current.projectLibrary.currentId,
  });

  await page.resize(390, 844);
  await page.waitFor(`${workspaceExpression}.width===390&&${workspaceExpression}.phone`, 15000);
  await openSaved(first);
  await settled(`s.pages.length===1&&s.pages[0].id===${JSON.stringify(blankPage)}`);
  await navigate('home');
  await click('home-new-project', 'home-scroll');
  current = await settled(
    `s.pages.length===0&&s.projectLibrary.currentId!==${JSON.stringify(first)}`,
  );
  await rect('home-current-document');
  await click('empty-blank', 'home-scroll');
  await settled('s.pages.length===1', 60000);
  await page.screenshot('tmp/project-lifecycle-mobile.png');
  stage({ name: 'mobile-project-create-open', width: 390, height: 844 });
  assert(
    !(await state()).workflow?.active,
    'Ordinary project actions implicitly started a workflow',
  );

  await page.resize(1280, 900);
  await page.waitFor(`${workspaceExpression}.width===1280&&!${workspaceExpression}.phone`, 15000);
  await navigate('files');
  await click('files-locations-tab');
  await page.waitFor(
    `${layoutExpression}.some(x=>x.name==='storage-provider'&&x.width>0&&x.height>0)`,
    15000,
  );
  const beforeGuidedNew = (await state()).projectLibrary.currentId;
  await showWorkflowTool('tool:projects/project-new');
  await rect('workflow-return');
  await projectControl('project-new');
  current = await settled(
    `s.projectLibrary.currentId!==${JSON.stringify(beforeGuidedNew)}&&s.pages.length===0&&s.workflow.active.current.id==='review'`,
  );
  await rect('home-current-document');
  await rect('workflow-return');
  await finishWorkflow();
  stage({
    name: 'project-workflow-selects-projects-from-locations',
    projectId: current.projectLibrary.currentId,
  });

  await projects();
  await showWorkflowTool('tool:files/storage-refresh');
  await click('storage-refresh', 'files-scroll');
  await finishWorkflow();
  stage({ name: 'file-workflow-selects-locations-from-projects' });

  await showWorkflowTool('tool:projects/project-open');
  await selectProject(first);
  await projectControl('project-open');
  current = await settled(
    `s.projectLibrary.currentId===${JSON.stringify(first)}&&s.pages.length===1&&s.workflow.active.current.id==='review'`,
  );
  assert(current.pages[0].id === blankPage, 'Guided project opening changed its page identity');
  await finishWorkflow();
  stage({ name: 'guided-saved-project-open' });

  await showWorkflowTool('tool:open/open-project');
  await rect('workflow-return');
  await pick('open-project', archive);
  await settled("s.pages.length===2&&s.workflow.active.current.id==='review'", 120000);
  await finishWorkflow();
  stage({ name: 'guided-archive-open-and-document-rebind' });

  const expectedValidationErrors = page.errors.filter((error) => error.includes('unreadable.pdf'));
  const browserErrors = page.errors.filter((error) => !error.includes('unreadable.pdf'));
  report.expectedValidationErrors = expectedValidationErrors.length;
  assert(
    expectedValidationErrors.length === 1,
    'Expected one handled invalid-PDF validation error',
  );
  assert(browserErrors.length === 0, `Browser errors: ${browserErrors.join('\n')}`);
  await verifyTemporaryProjects();
  assert(
    report.externalRequests.length === 0,
    'Ordinary project actions made unexpected external network requests',
  );
  report.passed = true;
  console.log(JSON.stringify(report, null, 2));
  console.log(
    'Native cold-start project creation, empty/nonempty reopening, file import/export and mobile lifecycle passed.',
  );
} catch (error) {
  report.error = error?.stack || String(error);
  if (page) {
    report.lastState = await state().catch(() => null);
    report.lastWorkspace = await workspace().catch(() => null);
    report.lastLayout = await page.evaluate(layoutExpression).catch(() => null);
    await page.screenshot('tmp/project-lifecycle-failure.png').catch(() => {});
  }
  throw error;
} finally {
  await writeFile(
    'tmp/project-lifecycle-browser-report.json',
    JSON.stringify(report, null, 2) + '\n',
  );
  if (page) await page.close();
  await rm(temporary, { recursive: true, force: true });
}
