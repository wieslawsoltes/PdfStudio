#!/usr/bin/env node
// Real native input verifies that guidance observes completed operations and
// never performs an editor action merely because a help or Next button is used.
// Every browser instance uses the harness's isolated temporary profile.
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { open, sleep, assert } from '../FerroUI/scripts/browser/harness.mjs';

const site = process.argv[2] || 'dist';
const stateExpression = 'JSON.parse(globalThis.pdfStudio.studioState())';
const layoutExpression = 'JSON.parse(globalThis.pdfStudio.studioLayout())';
const workspaceExpression = 'JSON.parse(globalThis.pdfStudio.studioWorkspaceState())';
const guidanceExpression = 'JSON.parse(globalThis.pdfStudio.studioGuidanceState())';
const nativeFocusExpression = `(()=>{const container=document.querySelector('.ferroui-container'),id=container?.getAttribute('aria-activedescendant'),peer=id&&document.getElementById(id);return {id,name:peer?.getAttribute('data-ferroui-name'),type:peer?.getAttribute('data-ferroui-type')};})()`;
const manifest = JSON.parse(
  await readFile(new URL('../crates/pdf-studio-ui/src/guidance_catalog.json', import.meta.url)),
);
const report = { passed: false, stages: [], layouts: [], externalRequests: [] };
const expectedErrorIndexes = new Set();
let page;

const state = () => page.evaluate(stateExpression);
const guidance = () => page.evaluate(guidanceExpression);
const workspace = () => page.evaluate(workspaceExpression);
const layout = () => page.evaluate(layoutExpression);
const topicId = (help) => (typeof help.topic === 'string' ? help.topic : help.topic?.id);

async function guidanceCommand(type, id) {
  const command = id === undefined ? { type } : { type, id };
  await page.evaluate(
    `globalThis.pdfStudio.studioGuidanceCommand(${JSON.stringify(JSON.stringify(command))})`,
  );
}

async function nativeCommand(command) {
  // This export enters exactly the dispatcher used by native controls. It does
  // not grant a receipt, alter the guide state, or bypass command validation.
  await page.evaluate(
    `globalThis.pdfStudio.studioGuidanceDispatch(${JSON.stringify(JSON.stringify(command))})`,
  );
}

async function frame() {
  await page.evaluate(
    'new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve(true))))',
  );
}

async function focused(name) {
  await page.waitFor(`${nativeFocusExpression}.name===${JSON.stringify(name)}`, 15_000);
  return page.evaluate(nativeFocusExpression);
}

async function tabTo(name) {
  const visited = [];
  for (let attempt = 0; attempt < 64; attempt++) {
    const current = await page.evaluate(nativeFocusExpression);
    if (current.name === name) return current;
    visited.push(current.name || current.type || '<no native focus>');
    await page.press('Tab');
    await frame();
  }
  throw new Error(`Native Tab navigation did not reach ${name}: ${visited.join(' → ')}`);
}

async function beginHelpIdentityProbe() {
  await page.evaluate(`(()=>{
    const state={ids:new Set(),observer:null};
    const inspect=node=>{
      if(node.nodeType!==1)return;
      for(const peer of [node,...node.querySelectorAll('[data-ferroui-name="PART_CloseButton"]')]){
        if(peer.getAttribute('data-ferroui-name')==='PART_CloseButton')state.ids.add(peer.id);
      }
    };
    state.observer=new MutationObserver(records=>{
      for(const record of records)for(const node of record.addedNodes)inspect(node);
    });
    state.observer.observe(document,{subtree:true,childList:true});
    globalThis.__guidanceHelpIdentity=state;
  })()`);
}

async function finishHelpIdentityProbe() {
  return page.evaluate(`(()=>{
    const state=globalThis.__guidanceHelpIdentity;
    state.observer.disconnect();
    const ids=[...state.ids];
    delete globalThis.__guidanceHelpIdentity;
    return ids;
  })()`);
}

async function settled(predicate = 'true', { error = false } = {}) {
  await page.waitFor(
    `(()=>{const s=${stateExpression};return !s.busy&&(${predicate});})()`,
    60_000,
  );
  const snapshot = await state();
  if (!error) assert(!snapshot.error, `Application error: ${snapshot.error}`);
  return snapshot;
}

function identity(snapshot, { pixels = false } = {}) {
  return JSON.stringify({
    documentId: snapshot.documentId,
    title: snapshot.title,
    pages: snapshot.pages,
    selectedId: snapshot.selectedId,
    annotations: snapshot.annotations,
    comments: snapshot.comments,
    adjustments: snapshot.adjustments,
    crop: snapshot.crop,
    cropAspect: snapshot.cropAspect,
    export: snapshot.export,
    ocrText: snapshot.ocrText,
    canUndo: snapshot.canUndo,
    canRedo: snapshot.canRedo,
    ...(pixels ? { previewRevision: snapshot.previewRevision } : {}),
  });
}

async function unchanged(before, message, options) {
  await frame();
  assert(identity(await state(), options) === before, message);
}

async function rawRect(name) {
  return page.evaluate(
    `(()=>{const r=${layoutExpression}.find(x=>x.name===${JSON.stringify(name)}&&x.width>0&&x.height>0);return r?{...r,height:r.type==='Expander'?Math.min(r.height,44):r.height}:null;})()`,
  );
}

async function rect(name) {
  const end = Date.now() + 15_000;
  let previous;
  while (Date.now() < end) {
    await frame();
    const current = await rawRect(name);
    const viewport = await page.evaluate('({width:innerWidth,height:innerHeight})');
    if (
      current &&
      current.x >= -1 &&
      current.y >= -1 &&
      current.x + current.width <= viewport.width + 1 &&
      current.y + current.height <= viewport.height + 1 &&
      previous &&
      ['x', 'y', 'width', 'height'].every((key) => Math.abs(current[key] - previous[key]) < 0.1)
    )
      return current;
    previous = current;
  }
  throw new Error(
    `Native control ${name} has no stable visible bounds: ${JSON.stringify(previous)}`,
  );
}

async function activate(name, touch = false) {
  const target = await rect(name);
  assert(
    target.width >= 43.9 && target.height >= 43.9,
    `${name} is smaller than a 44-pixel input target: ${JSON.stringify(target)}`,
  );
  const x = target.x + target.width / 2,
    y = target.y + target.height / 2;
  if (touch) {
    await page.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y }] });
    await page.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
    await sleep(150);
  } else await page.click(x, y);
  return target;
}

async function scrollTo(name, owner) {
  // Only wheel a native scroll viewport. The diagnostic API never brings an
  // item into view or edits a retained control on behalf of this test.
  let previous,
    pixelsPerWheelPixel = 1,
    maxStep = 240;
  for (let attempt = 0; attempt < 36; attempt++) {
    const position = await page.evaluate(
      `(()=>{const all=${layoutExpression},r=all.find(x=>x.name===${JSON.stringify(name)}&&x.width>0&&x.height>0),v=all.find(x=>x.name===${JSON.stringify(owner)}&&x.width>0&&x.height>0);if(!r||!v)return null;const top=Math.max(0,v.y),bottom=Math.min(innerHeight,v.y+v.height),height=r.type==='Expander'?Math.min(r.height,44):r.height;return {ready:r.y>=top-1&&r.y+height<=bottom+1,fits:height<=bottom-top,x:v.x+v.width/2,y:(top+bottom)/2,itemY:r.y,delta:r.y+height/2-(top+bottom)/2};})()`,
    );
    assert(position, `${name} or native scroll viewport ${owner} is missing`);
    assert(position.fits, `${name} cannot fit inside ${owner}`);
    if (position.ready) return;
    if (previous) {
      const motion = previous.itemY - position.itemY;
      if (motion * previous.wheel > 0)
        pixelsPerWheelPixel = Math.max(0.05, Math.min(20, motion / previous.wheel));
      if (previous.delta * position.delta < 0) maxStep = Math.max(1, maxStep / 2);
    }
    const wheel =
      Math.sign(position.delta) *
      Math.min(maxStep, Math.max(0.5, Math.abs(position.delta) / pixelsPerWheelPixel));
    previous = { itemY: position.itemY, delta: position.delta, wheel };
    await page.wheel(position.x, position.y, 0, wheel);
  }
  throw new Error(`${name} could not be reached in ${owner}`);
}

async function waitGuide(predicate) {
  await page.waitFor(
    `(()=>{const g=${guidanceExpression}.guide;return g&&(${predicate});})()`,
    20_000,
  );
  return (await guidance()).guide;
}

async function startGuide(id) {
  await guidanceCommand('guide-start', id);
  return waitGuide(`g.id===${JSON.stringify(id)}&&g.status==='active'&&g.index===0`);
}

async function workflowStarted(id) {
  const feature = manifest.find((item) => item.id === id);
  const primary = feature?.actions.find(
    (item) => item.id === feature.primary || item.command === feature.primary,
  );
  const resolvedId = primary ? `${feature.id}/${primary.id}` : id;
  await page.waitFor(
    `(()=>{const a=${stateExpression}.workflow?.active;return a?.templateId===${JSON.stringify(`tool:${resolvedId}`)}&&a.current?.id==='prepare'&&!['cancelled','canceled','completed','succeeded'].includes(a.status);})()`,
    20_000,
  );
  const active = (await state()).workflow.active;
  assert(
    (await workspace()).destination === 'workflows',
    'Guide me did not open the workflow workspace',
  );
  assert(!(await guidance()).help.visible, 'Help remained over the workflow');
  assert(!(await guidance()).guide, 'Guide me kept a competing legacy guide active');
  await nativeCommand({ type: 'workflow', action: 'cancel', runId: active.id });
  await page.waitFor(
    `(()=>{const r=${stateExpression}.workflow?.active;return !r||['cancelled','canceled'].includes(r.status);})()`,
    20_000,
  );
}

async function actionStep(touch = false) {
  await activate('PART_NextButton', touch);
  return waitGuide('g.index===1');
}

async function closeGuide(touch = false) {
  const current = (await guidance()).guide;
  if (!current || current.status === 'cancelled') return;
  await activate('PART_CancelButton', touch);
  await page.waitFor(
    `(()=>{const g=${guidanceExpression}.guide;return !g||g.status==='cancelled';})()`,
    15_000,
  );
}

async function pageActions() {
  if (!(await rawRect('rotate'))) {
    await activate('page-options');
    await page.waitFor(`${layoutExpression}.some(x=>x.name==='rotate')`, 15_000);
  }
  await scrollTo('rotate', 'page-actions-scroll');
}

async function functionKey(shift = false) {
  for (const type of ['keyDown', 'keyUp']) {
    await page.send('Input.dispatchKeyEvent', {
      type,
      key: 'F1',
      code: 'F1',
      windowsVirtualKeyCode: 112,
      nativeVirtualKeyCode: 112,
      modifiers: shift ? 8 : 0,
    });
  }
}

async function screenshot(name) {
  // Navigation and theme transitions complete before pixel evidence is saved;
  // state and geometry assertions above do not depend on animation timing.
  await sleep(700);
  await frame();
  const path = `tmp/guidance-${name}.png`;
  const image = await page.screenshot(path);
  return { path, width: image.width, height: image.height };
}

async function verifyCatalog() {
  const before = identity(await state());
  const runtime = (await guidance()).catalog;
  assert(Array.isArray(runtime), 'Guidance diagnostic did not expose a catalog');
  assert(
    JSON.stringify(runtime.map((x) => x.id).sort()) ===
      JSON.stringify(manifest.map((x) => x.id).sort()),
    'A catalog area is missing from native guidance',
  );
  const areas = new Set(),
    tasks = new Set();
  let actions = 0;
  for (const expected of manifest) {
    const area = runtime.find((item) => item.id === expected.id);
    assert(!areas.has(area.id), `Duplicate guidance area ${area.id}`);
    areas.add(area.id);
    assert(
      area.title && area.category && area.destination && area.requires,
      `${area.id} lacks navigation or prerequisite metadata`,
    );
    assert(
      JSON.stringify(area.actions.map((x) => x.id).sort()) ===
        JSON.stringify(expected.actions.map((x) => `${expected.id}/${x.id}`).sort()),
      `${area.id} lost a specialized action guide`,
    );
    for (const action of area.actions) {
      const id = action.id;
      assert(id.startsWith(`${area.id}/`), `${id} is not scoped to its feature`);
      assert(
        !tasks.has(id) && action.title && action.command && action.anchor,
        `${id} has invalid action metadata`,
      );
      tasks.add(id);
      actions++;
    }
    await guidanceCommand('help-open', area.id);
    const help = (await guidance()).help;
    assert(help.visible && topicId(help) === area.id, `${area.id} has no native help topic`);
    await guidanceCommand('help-close');
    await startGuide(area.id);
    await guidanceCommand('guide-cancel');
  }
  await unchanged(before, 'Opening help or starting/cancelling a guide changed the document');
  report.stages.push({
    name: 'catalog-coverage',
    areas: areas.size,
    actions,
    noEditorActions: true,
  });
}

async function verifyOperationProof() {
  const before = identity(await state());
  await startGuide('open/add-blank');
  await unchanged(before, 'Starting the blank-page guide created a page');
  let guide = await actionStep();
  assert(
    !guide.canAdvance && !guide.pending,
    'The execution step accepted missing operation proof',
  );
  await guidanceCommand('guide-next');
  guide = (await guidance()).guide;
  assert(guide.index === 1 && !guide.canAdvance, 'Next bypassed the required blank-page operation');
  await unchanged(before, 'Next executed the blank-page action');
  await activate('empty-blank');
  await settled('s.pages.length===1');
  await waitGuide('g.index===1&&g.canAdvance&&!g.pending');
  await activate('PART_NextButton');
  await waitGuide('g.index===2');
  const review = identity(await state());
  await activate('PART_NextButton');
  await waitGuide("g.status==='completed'");
  await unchanged(review, 'Completing review repeated the operation');
  await guidanceCommand('guide-cancel');

  // A second real action lets restart prove it discards prior success while
  // preserving the document. No synthetic completion receipt is supplied.
  await startGuide('open/add-blank');
  await actionStep();
  await activate('empty-blank');
  await settled('s.pages.length===2');
  await waitGuide('g.canAdvance&&!g.pending');
  const completedAction = identity(await state());
  await guidanceCommand('guide-restart');
  await waitGuide("g.status==='active'&&g.index===0&&!g.pending");
  await actionStep();
  guide = (await guidance()).guide;
  assert(!guide.canAdvance, 'Restart retained an old completion receipt');
  await unchanged(completedAction, 'Restart edited the document');
  await closeGuide();
  report.stages.push({
    name: 'real-operation-proof',
    pagesAdded: 2,
    navigationDoesNotExecute: true,
    restartClearsProof: true,
  });
}

async function verifyFailureAndScope() {
  await startGuide('pages/rotate');
  await actionStep();
  const before = identity(await state(), { pixels: true });
  const errorStart = page.errors.length;
  await nativeCommand({ type: 'rotate', degrees: 45 });
  let guide = await waitGuide('g.index===1&&!g.pending&&Boolean(g.error)');
  assert(!guide.canAdvance, 'A rejected rotation unlocked Next');
  for (let index = errorStart; index < page.errors.length; index++) {
    if (page.errors[index].includes('Page rotation must be a multiple of 90 degrees.'))
      expectedErrorIndexes.add(index);
  }
  assert(expectedErrorIndexes.size > 0, 'Rejected rotation did not report its validation error');
  await unchanged(before, 'Rejected rotation changed the document', { pixels: true });
  await pageActions();
  await activate('rotate');
  await settled();
  guide = await waitGuide('g.index===1&&g.canAdvance&&!g.pending');
  assert(!guide.error, 'Successful retry retained the previous operation error');
  const scope = JSON.stringify(guide.scope);

  const first = (await state()).pages[0].id;
  await activate('page-options');
  await page.waitFor(
    `${layoutExpression}.some(x=>x.name===${JSON.stringify(`page-${first}`)})`,
    15_000,
  );
  await activate(`page-${first}`);
  await settled(`s.selectedId===${JSON.stringify(first)}`);
  await page.waitFor(
    `JSON.stringify(${guidanceExpression}.guide.scope)!==${JSON.stringify(scope)}`,
    20_000,
  );
  guide = (await guidance()).guide;
  assert(
    guide.index === 0 || !guide.canAdvance,
    'Changing the active page retained another page’s receipt',
  );
  if (guide.index === 0) await actionStep();
  assert(!(await guidance()).guide.canAdvance, 'The new page inherited completed action proof');
  await closeGuide();
  report.stages.push({
    name: 'failure-retry-scope',
    invalidRotationRejected: true,
    nativeRetrySucceeded: true,
    pageChangeClearsProof: true,
  });
}

async function verifyHelpInput() {
  await startGuide('pages/rotate');
  await closeGuide();
  await pageActions();
  const before = identity(await state(), { pixels: true });
  await guidanceCommand('help-inspect');
  await page.waitFor(`${guidanceExpression}.help.mode==='inspect'`, 15_000);
  await activate('rotate');
  await page.waitFor(
    `${guidanceExpression}.help.visible&&${guidanceExpression}.help.mode!=='inspect'`,
    15_000,
  );
  const inspected = (await guidance()).help;
  assert(topicId(inspected)?.startsWith('pages'), 'Inspecting Rotate opened unrelated help');
  await focused('PART_CloseButton');
  await unchanged(before, 'Help inspection executed Rotate on pointer press or release', {
    pixels: true,
  });
  const previous = await workspace();
  await page.press('Escape');
  await page.waitFor(`!${guidanceExpression}.help.visible`, 15_000);
  assert(
    (await workspace()).panelVisible === previous.panelVisible,
    'Escape dismissed the task pane beneath help',
  );

  // Resolving a spotlight changes the overlay's dim rectangles. The callout
  // must retain its native identity and focus while those siblings change.
  await frame();
  await beginHelpIdentityProbe();
  await guidanceCommand('help-open', 'pages/rotate');
  await page.waitFor(
    `${guidanceExpression}.help.visible&&${guidanceExpression}.help.anchor`,
    15_000,
  );
  const closeFocus = await focused('PART_CloseButton');
  await frame();
  const closeIdentities = await finishHelpIdentityProbe();
  assert(
    closeIdentities.length === 1 && closeIdentities[0] === closeFocus.id,
    `Anchor reconciliation recreated the focused help control: ${JSON.stringify({ closeIdentities, closeFocus })}`,
  );
  await page.press('Escape');
  await page.waitFor(`!${guidanceExpression}.help.visible`, 15_000);

  await guidanceCommand('help-inspect');
  await page.waitFor(`${guidanceExpression}.help.mode==='inspect'`, 15_000);
  await tabTo('rotate');
  await page.send('Input.dispatchKeyEvent', {
    type: 'keyDown',
    key: ' ',
    code: 'Space',
    windowsVirtualKeyCode: 32,
    nativeVirtualKeyCode: 32,
  });
  await page.waitFor(
    `${guidanceExpression}.help.visible&&${guidanceExpression}.help.mode==='browse'`,
    15_000,
  );
  await focused('PART_CloseButton');
  await page.send('Input.dispatchKeyEvent', {
    type: 'keyUp',
    key: ' ',
    code: 'Space',
    windowsVirtualKeyCode: 32,
    nativeVirtualKeyCode: 32,
  });
  await frame();
  assert(
    (await guidance()).help.visible,
    'Space key-up activated the newly focused help Close button',
  );
  assert(
    topicId((await guidance()).help)?.startsWith('pages'),
    'Space inspection opened unrelated help',
  );
  await unchanged(before, 'Space inspection executed Rotate on key-down or key-up', {
    pixels: true,
  });
  await page.press('Escape');
  await page.waitFor(`!${guidanceExpression}.help.visible`, 15_000);

  await functionKey();
  await page.waitFor(`${guidanceExpression}.help.visible`, 15_000);
  await focused('PART_CloseButton');
  await activate('PART_CloseButton');
  await page.waitFor(`!${guidanceExpression}.help.visible`, 15_000);
  await functionKey(true);
  await page.waitFor(`${guidanceExpression}.help.mode==='inspect'`, 15_000);
  await page.press('Escape');
  await page.waitFor(
    `${guidanceExpression}.help.mode!=='inspect'&&!${guidanceExpression}.help.visible`,
    15_000,
  );
  await unchanged(before, 'Help shortcuts or dismissal changed the document', { pixels: true });
  report.stages.push({
    name: 'help-input',
    inspectConsumesPointer: true,
    inspectConsumesSpaceKeyUp: true,
    calloutRetainsNativeIdentity: true,
    nativeCloseFocus: true,
    f1: true,
    shiftF1: true,
    escapeOnlyDismissesHelp: true,
  });
}

async function verifyLayouts() {
  for (const viewport of [
    { name: 'desktop', width: 1280, height: 900, touch: false },
    { name: 'phone', width: 320, height: 740, touch: true },
    { name: 'landscape', width: 740, height: 320, touch: true },
  ]) {
    await page.resize(viewport.width, viewport.height);
    await page.waitFor(`${workspaceExpression}.width===${viewport.width}`, 20_000);
    for (const theme of ['light', 'dark']) {
      await nativeCommand({ type: 'appearance', value: theme });
      await page.waitFor(
        `JSON.parse(globalThis.pdfStudio.studioAppearance()).effective===${JSON.stringify(theme)}`,
        15_000,
      );
      const before = identity(await state());
      await guidanceCommand('help-open', 'pages/rotate');
      await page.waitFor(`${guidanceExpression}.help.visible`, 15_000);
      const helpCard = await rect('help-card');
      const close = await rect('PART_CloseButton');
      const guide = await rect('PART_StartGuideButton');
      for (const [name, target] of [
        ['PART_CloseButton', close],
        ['PART_StartGuideButton', guide],
      ]) {
        assert(
          target.width >= 43.9 && target.height >= 43.9,
          `${name} is too small at ${viewport.name}`,
        );
        assert(
          target.x >= helpCard.x - 1 &&
            target.x + target.width <= helpCard.x + helpCard.width + 1 &&
            target.y >= helpCard.y - 1 &&
            target.y + target.height <= helpCard.y + helpCard.height + 1,
          `${name} escapes the help card at ${viewport.name}`,
        );
      }
      const helpImage = await screenshot(`${viewport.name}-${theme}-help`);
      await activate('PART_StartGuideButton', viewport.touch);
      await workflowStarted('pages/rotate');
      // The visible entry now opens a durable executable workflow. Keep the
      // explicit legacy embedding contract's adaptive layout regression too.
      await startGuide('pages/rotate');
      await actionStep(viewport.touch);
      assert(
        !(await guidance()).guide.canAdvance,
        `Responsive guide bypassed execution at ${viewport.name}`,
      );
      // The guide must leave a real usable tool viewport, including on short
      // landscape screens where fixed chrome can otherwise consume it all.
      await pageActions();
      const actionViewport = await rect('page-actions-scroll');
      assert(
        actionViewport.height >= 43.9,
        `Guide leaves no complete action target in the tool at ${viewport.name}`,
      );
      const instructionViewport = await rect('guide-instructions-scroll');
      const stepTitle = await rect('PART_StepTitle');
      assert(
        stepTitle.y >= instructionViewport.y - 1 &&
          stepTitle.y + stepTitle.height <= instructionViewport.y + instructionViewport.height + 1,
        `Current step title is clipped by guide chrome at ${viewport.name}`,
      );
      const next = await rect('PART_NextButton');
      const cancel = await rect('PART_CancelButton');
      assert(
        next.width >= 43.9 && next.height >= 43.9 && cancel.width >= 43.9 && cancel.height >= 43.9,
        `Guide footer targets are too small at ${viewport.name}`,
      );
      const guideImage = await screenshot(`${viewport.name}-${theme}-guide`);
      await guidanceCommand('help-inspect');
      await focused('help-inspect-close');
      await page.press('Escape');
      await page.waitFor(`!${guidanceExpression}.help.visible`, 15_000);
      assert(
        (await guidance()).guide?.status === 'active',
        `Escape dismissed the guide beneath inspection at ${viewport.name}`,
      );
      await closeGuide(viewport.touch);
      await unchanged(before, 'Theme or responsive guidance changed the document');
      report.layouts.push({ ...viewport, theme, helpCard, helpImage, guideImage });
    }
  }
}

async function verifyNativeLibrary() {
  await page.resize(1280, 900);
  await page.waitFor(`${workspaceExpression}.width===1280`, 20_000);
  const before = identity(await state());
  await activate('workspace-help');
  await page.waitFor(
    `${guidanceExpression}.help.visible||${guidanceExpression}.library.visible`,
    15_000,
  );
  await guidanceCommand('help-close');
  for (const mode of ['help', 'guide']) {
    await guidanceCommand(`${mode}-library`);
    await page.waitFor(
      `${guidanceExpression}.library.visible&&${guidanceExpression}.library.mode===${JSON.stringify(mode)}`,
      15_000,
    );
    await focused('guidance-search');
    await page.type('rotate');
    await page.waitFor(`${guidanceExpression}.library.query==='rotate'`, 15_000);
    await focused('guidance-search');
    await page.press('a', ['ctrl']);
    await page.press('Backspace');
    await page.waitFor(`${guidanceExpression}.library.query===''`, 15_000);
    await focused('guidance-search');
    const controls = await layout();
    const owner = controls.find(
      (item) => item.type === 'ScrollViewer' && /guidance|library/.test(item.name),
    )?.name;
    assert(owner, 'Guidance library has no bounded native scroll viewport');
    await scrollTo('guidance-task-pages', owner);
    await activate('guidance-task-pages');
    await page.waitFor(`${guidanceExpression}.help.visible`, 15_000);
    assert(topicId((await guidance()).help) === 'pages', `${mode} library opened the wrong task`);
    await activate('PART_StartGuideButton');
    await workflowStarted('pages');
    await startGuide('pages');
    await closeGuide();
  }
  await unchanged(before, 'Opening a library task executed a document command');
  report.stages.push({
    name: 'native-entry-points',
    workspaceHelp: true,
    helpLibrary: true,
    guideLibrary: true,
    librarySearchAutofocus: true,
    librarySearchRetainsFocus: true,
  });
}

try {
  await mkdir('tmp', { recursive: true });
  page = await open(site, { width: 1280, height: 900, navigate: false, network: true });
  page.on('Network.requestWillBeSent', ({ request }) => {
    if (/^https?:/.test(request.url) && !/^http:\/\/127\.0\.0\.1(?::\d+)?\//.test(request.url))
      report.externalRequests.push(request.url);
  });
  await page.navigate();
  await page.waitFor(
    `globalThis.pdfStudioHost&&globalThis.pdfStudio?.studioGuidanceState&&globalThis.pdfStudio?.studioGuidanceCommand&&globalThis.pdfStudio?.studioGuidanceDispatch&&${layoutExpression}.some(x=>x.name==='empty-blank')`,
    180_000,
  );
  await page.waitForView();
  report.browser = (await page.browser()).product;
  await verifyCatalog();
  await verifyOperationProof();
  await verifyFailureAndScope();
  await verifyHelpInput();
  await verifyLayouts();
  await verifyNativeLibrary();
  assert(
    report.externalRequests.length === 0,
    `Guidance made an external request: ${report.externalRequests.join(', ')}`,
  );
  const unexpectedErrors = page.errors.filter((_, index) => !expectedErrorIndexes.has(index));
  assert(unexpectedErrors.length === 0, `Browser errors: ${unexpectedErrors.join('\n')}`);
  report.expectedValidationErrors = expectedErrorIndexes.size;
  report.passed = true;
  console.log(JSON.stringify(report, null, 2));
  console.log('Native guidance, operation-proof and contextual-help verification passed.');
} catch (error) {
  report.error = error?.stack || String(error);
  if (page) {
    report.lastGuidance = await guidance().catch(() => null);
    report.lastWorkspace = await workspace().catch(() => null);
    report.lastLayout = await layout().catch(() => null);
    report.failureImage = await screenshot('failure').catch(() => null);
  }
  throw error;
} finally {
  await mkdir('tmp', { recursive: true });
  await writeFile('tmp/guidance-browser-report.json', `${JSON.stringify(report, null, 2)}\n`);
  if (page) await page.close();
}
