#!/usr/bin/env node
// Real FerroUI pointer input and actual exported PDF, using the pinned framework harness.
// The browser profile and downloaded documents are isolated from the user's browser.
import { mkdtemp, readdir, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { PDFDocument, PDFName, PDFDict, PDFString, StandardFonts } from 'pdf-lib';
import { open, sleep, assert, colours } from '../FerroUI/scripts/browser/harness.mjs';

const site = process.argv[2] || 'dist';
const downloads = await mkdtemp(join(tmpdir(), 'pdf-studio-exports-'));
const inputFiles = await mkdtemp(join(tmpdir(), 'pdf-studio-inputs-'));
let page;
const stateExpression = 'JSON.parse(globalThis.pdfStudio.studioState())';
const layoutExpression = 'JSON.parse(globalThis.pdfStudio.studioLayout())';
const workspaceExpression = 'JSON.parse(globalThis.pdfStudio.studioWorkspaceState())';
const failures = [];
const requests = new Map();
const viewportReport = [];

async function captureSettled(file, clip) {
  // Native NavigationView selection indicators animate for 600 ms, including
  // travel between menu rows and shrink/grow between the menu and footer.
  // Wait for that motion and paint before recording visual evidence; semantic
  // selection and layout assertions still run independently without this delay.
  await sleep(700);
  await page.evaluate(
    'new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve(true))))',
  );
  return page.screenshot(file, clip);
}

try {
  page = await open(site, { width: 1280, height: 900, network: true, navigate: false });
  page.on('Network.requestWillBeSent', (p) => requests.set(p.requestId, p.request.url));
  page.on('Network.responseReceived', (p) => {
    if (p.response.status >= 400) failures.push(`HTTP ${p.response.status}: ${p.response.url}`);
  });
  page.on('Network.loadingFailed', (p) => {
    if (!p.canceled) failures.push(`${p.errorText}: ${requests.get(p.requestId) || p.requestId}`);
  });
  const downloadResult = await page.browserSend('Browser.setDownloadBehavior', {
    behavior: 'allow',
    downloadPath: downloads,
  });
  assert(
    !downloadResult.error,
    `Could not configure isolated downloads: ${JSON.stringify(downloadResult)}`,
  );
  await page.navigate();
  await page.waitFor(
    `globalThis.pdfStudioHost && globalThis.pdfStudio?.studioLayout && ${layoutExpression}.some(x=>x.name==='sample')`,
    180_000,
  );
  await page.waitFor(
    `(()=>{const splash=document.querySelector('.ferroui-splash');return splash?.classList.contains('splash-close') && getComputedStyle(splash).display==='none';})()`,
    60_000,
  );

  const state = () => page.evaluate(stateExpression);
  const workspace = () => page.evaluate(workspaceExpression);
  const documentIdentity = (snapshot) =>
    JSON.stringify({
      title: snapshot.title,
      pages: snapshot.pages.map(({ id, name, width, height }) => ({ id, name, width, height })),
      selectedId: snapshot.selectedId,
      annotations: snapshot.annotations,
      comments: snapshot.comments,
      adjustments: snapshot.adjustments,
      cropAspect: snapshot.cropAspect,
      export: snapshot.export,
    });
  async function settled(predicate = 'true', timeout = 60_000) {
    await page.waitFor(
      `(()=>{const s=${stateExpression};return !s.busy && (${predicate});})()`,
      timeout,
    );
    const snapshot = await state();
    assert(!snapshot.error, `Application error: ${snapshot.error}`);
    return snapshot;
  }
  async function controlBounds(name) {
    const end = Date.now() + 45_000;
    let previous;
    while (Date.now() < end) {
      // Arranged bounds can precede the compositor's rendered hit-test scene,
      // especially when restoring a document reveals its navigation items.
      // Observe painted, stable bounds before sending one pointer interaction.
      await page.evaluate(
        'new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve(true))))',
      );
      const rect = await page.evaluate(
        `(()=>{const r=${layoutExpression}.find(x=>x.name===${JSON.stringify(name)} && x.width>0 && x.height>0 && x.x>=-1 && x.y>=-1 && x.x+x.width<=innerWidth+1 && x.y+x.height<=innerHeight+1);return r||null;})()`,
      );
      if (
        rect &&
        previous &&
        ['x', 'y', 'width', 'height'].every((key) => Math.abs(rect[key] - previous[key]) < 0.01)
      )
        return rect;
      previous = rect;
    }
    throw new Error(`Control ${name} never reached stable visible bounds`);
  }
  async function click(name) {
    const rect = await controlBounds(name);
    await page.click(rect.x + rect.width / 2, rect.y + rect.height / 2);
  }
  async function tap(name) {
    const rect = await controlBounds(name);
    assert(
      rect.width >= 44 && rect.height >= 44,
      `Touch target ${name} is smaller than 44 CSS pixels: ${JSON.stringify(rect)}`,
    );
    const started = await page.send('Input.dispatchTouchEvent', {
      type: 'touchStart',
      touchPoints: [{ x: rect.x + rect.width / 2, y: rect.y + rect.height / 2 }],
    });
    assert(!started.error, `Could not start touch input: ${JSON.stringify(started)}`);
    const ended = await page.send('Input.dispatchTouchEvent', {
      type: 'touchEnd',
      touchPoints: [],
    });
    assert(!ended.error, `Could not finish touch input: ${JSON.stringify(ended)}`);
    await sleep(150);
  }
  async function navigate(destination, touch = false) {
    const applicationDestinations = new Set(['home', 'files', 'tools', 'document', 'settings']);
    if (!applicationDestinations.has(destination) && (await workspace()).destination !== 'document')
      await navigate('document', touch);
    let before = await workspace();
    const activate = touch ? tap : click;
    if (before.focus) {
      await activate('exit-focus');
      await page.waitFor(`!${workspaceExpression}.focus`, 15_000);
      before = await workspace();
    }
    if (before.phone && !before.navigationOpen) {
      await activate('toggle-navigation');
      await page.waitFor(`${workspaceExpression}.navigationOverlayOpen`, 15_000);
    }
    const inNativeMenu = await page.evaluate(
      `(()=>{const elements=${layoutExpression};const menu=elements.find(x=>x.name==='MenuItemsScrollViewer'&&x.width>0&&x.height>0);const item=elements.find(x=>x.name===${JSON.stringify(`nav-${destination}`)}&&x.width>0&&x.height>0);return menu&&item&&item.x>=menu.x-1&&item.x+item.width<=menu.x+menu.width+1;})()`,
    );
    if (inNativeMenu && destination !== 'settings')
      await scrollControlTo(`nav-${destination}`, 'MenuItemsScrollViewer');
    await activate(`nav-${destination}`);
    if (before.phone) await page.waitFor(`!${workspaceExpression}.navigationOverlayOpen`, 15_000);
    await page.waitFor(
      applicationDestinations.has(destination)
        ? `${workspaceExpression}.destination===${JSON.stringify(destination)}`
        : `${workspaceExpression}.panel===${JSON.stringify(destination)} && ${workspaceExpression}.panelVisible`,
      15_000,
    );
    await settled();
  }
  async function fileCommand(action, touch = false) {
    if ((await workspace()).destination !== 'document') await navigate('document', touch);
    await (touch ? tap : click)('document-actions');
    await expectPanel('document');
    await scrollInspectorTo(`document-${action}`);
    await (touch ? tap : click)(`document-${action}`);
  }
  async function openTask(task, touch = false) {
    if (!touch) return navigate(task);
    await tap('task-tools');
    await expectPanel('tools');
    const card = `tool-${task === 'adjust' ? 'scan' : task}`;
    await scrollInspectorTo(card);
    await tap(card);
    await expectPanel(task);
  }
  async function closePanel(touch = false) {
    if ((await workspace()).panelVisible) {
      await (touch ? tap : click)('close-inspector');
      await page.waitFor(`!${workspaceExpression}.panelVisible`, 15_000);
    }
  }
  async function expectPanel(panel) {
    await page.waitFor(
      `(()=>{const w=${workspaceExpression};return w.destination==='document' && w.panelVisible && w.panel===${JSON.stringify(panel)};})()`,
      15_000,
    );
  }
  async function recordLayout(label) {
    const snapshot = await workspace();
    const elements = await page.evaluate(layoutExpression);
    const host = await page.evaluate(
      '({width:innerWidth,height:innerHeight,scrollWidth:document.documentElement.scrollWidth,scrollHeight:document.documentElement.scrollHeight})',
    );
    assert(
      host.scrollWidth <= host.width + 1 && host.scrollHeight <= host.height + 1,
      `${label}: the browser host overflows its viewport: ${JSON.stringify(host)}`,
    );
    const names = ['document-header', 'workspace-navigation'];
    const compactNavigation = snapshot.navigationPresentation === 'compact';
    if (compactNavigation) names.push('PART_PaneRoot');
    if (snapshot.navigationOverlayOpen)
      assert(
        !elements.some((element) => ['inspector-pane', 'mobile-taskbar'].includes(element.name)),
        `${label}: navigation overlaps a second sheet or taskbar`,
      );
    if (snapshot.phone && snapshot.shortHeight && snapshot.panelVisible)
      assert(
        !elements.some((element) => element.name === 'mobile-taskbar'),
        `${label}: the background taskbar consumes space needed by the short-height sheet`,
      );
    if (snapshot.destination === 'document') {
      names.push('document-canvas');
      if (snapshot.panelVisible) names.push('inspector-pane');
      if (
        snapshot.phone &&
        !snapshot.focus &&
        !snapshot.navigationOverlayOpen &&
        (await state()).tool !== 'crop' &&
        !(snapshot.shortHeight && snapshot.panelVisible)
      )
        names.push('mobile-taskbar');
    }
    assert(
      !elements.some((element) => element.name === 'command-bar'),
      `${label}: a duplicate global document command row is visible`,
    );
    if (snapshot.destination !== 'document') {
      assert(
        !elements.some((element) =>
          [
            'document-actions',
            'document-title',
            'export',
            'mobile-taskbar',
            'inspector-pane',
          ].includes(element.name),
        ),
        `${label}: document chrome leaks into the ${snapshot.destination} destination`,
      );
      assert(
        !elements.some((element) =>
          /^nav-(adjust|annotate|edit|forms|sign|ocr|pages|comments|export|view)$/.test(
            element.name,
          ),
        ),
        `${label}: document task navigation is visible outside the document`,
      );
    }
    const bounds = {};
    for (const name of names) bounds[name] = await controlBounds(name);
    if (compactNavigation) {
      const rail = bounds.PART_PaneRoot;
      const items = elements.filter((element) => element.name.startsWith('nav-'));
      assert(items.length > 0, `${label}: compact navigation contains no destinations`);
      for (const item of items)
        assert(
          item.width >= 44 &&
            item.height >= 44 &&
            item.x >= rail.x - 1 &&
            item.x + item.width <= rail.x + rail.width + 1,
          `${label}: compact navigation item ${item.name} extends outside the native rail: ${JSON.stringify({ item, rail })}`,
        );
    }
    if (snapshot.destination === 'document' && snapshot.panelVisible) {
      const canvas = bounds['document-canvas'],
        panel = bounds['inspector-pane'];
      if (snapshot.panelPresentation === 'left')
        assert(
          panel.x + panel.width <= canvas.x + 1,
          `${label}: the left pane covers the document`,
        );
      if (snapshot.panelPresentation === 'right')
        assert(
          canvas.x + canvas.width <= panel.x + 1,
          `${label}: the right pane covers the document`,
        );
    }
    assert(
      elements.filter((element) => element.name === 'inspector-pane').length <= 1 &&
        !(snapshot.panel !== 'pages' && elements.some((element) => element.name === 'pages-pane')),
      `${label}: more than one task pane is arranged`,
    );
    viewportReport.push({ label, host, workspace: snapshot, bounds });
    return snapshot;
  }
  async function selectedNavigation(expected) {
    await page.waitFor(
      `(()=>{const visible=new Set(${layoutExpression}.filter(x=>x.name?.startsWith('nav-')).map(x=>x.name));const selected=[...document.querySelectorAll('[data-ferroui-name^="nav-"][aria-selected="true"]')].filter(node=>visible.has(node.getAttribute('data-ferroui-name')));return selected.length===1&&selected[0].getAttribute('data-ferroui-name')===${JSON.stringify(`nav-${expected}`)};})()`,
      15_000,
    );
  }
  async function accessibleState(name, disabled) {
    const selector = JSON.stringify(`[data-ferroui-name="${name}"]`);
    await page.waitFor(
      `(()=>{const node=document.querySelector(${selector});return node && ${disabled ? "node.getAttribute('aria-disabled')==='true'" : '!node.closest(\'[aria-disabled="true"]\')'};})()`,
      15_000,
    );
    return page.evaluate(
      `(()=>{const node=document.querySelector(${selector});return {id:node.id,label:node.getAttribute('aria-label')};})()`,
    );
  }
  async function waitForDownload(extension) {
    const deadline = Date.now() + 90_000;
    while (Date.now() < deadline) {
      const names = await readdir(downloads);
      const downloaded = names.find((name) => name.toLowerCase().endsWith(extension));
      if (downloaded && !names.some((name) => name.endsWith('.crdownload'))) return downloaded;
      await sleep(150);
    }
    throw new Error(`The editor did not finish downloading ${extension}`);
  }
  async function scrollControlTo(name, containerName) {
    for (let attempt = 0; attempt < 16; attempt++) {
      const position = await page.evaluate(
        `(()=>{const elements=${layoutExpression};const viewport=elements.find(x=>x.name===${JSON.stringify(containerName)}&&x.width>0&&x.height>0);const target=elements.find(x=>x.name===${JSON.stringify(name)}&&x.width>0&&x.height>0);if(!viewport||!target)return null;const top=Math.max(0,viewport.y),bottom=Math.min(innerHeight,viewport.y+viewport.height),left=Math.max(0,viewport.x),right=Math.min(innerWidth,viewport.x+viewport.width);const delta=target.y<top?target.y-top:target.y+target.height-bottom;return {ready:target.y>=top-1&&target.y+target.height<=bottom+1&&target.x>=left-1&&target.x+target.width<=right+1,x:(left+right)/2,y:(top+bottom)/2,delta:Math.sign(delta)*Math.min(Math.max(Math.abs(delta)+8,24),Math.max(48,(bottom-top)*0.75))};})()`,
      );
      assert(position, `Control ${name} or scroll container ${containerName} was not found`);
      if (position.ready) return;
      await page.wheel(position.x, position.y, 0, position.delta);
    }
    throw new Error(`Control ${name} was not reachable in ${containerName} by scrolling`);
  }
  async function scrollInspectorTo(name) {
    if (name.startsWith('tool-')) {
      const catalogue = await page.evaluate(
        `(()=>{const elements=${layoutExpression};return !elements.some(x=>x.name===${JSON.stringify(name)})&&elements.some(x=>x.name==='annotation-tool-catalog');})()`,
      );
      if (catalogue) {
        await scrollControlTo('annotation-tool-catalog', 'inspector-scroll');
        await click('annotation-tool-catalog');
        await page.waitFor(`${layoutExpression}.some(x=>x.name===${JSON.stringify(name)})`, 15_000);
      }
    }
    await scrollControlTo(name, 'inspector-scroll');
  }
  async function verifyPanelButton(name, containerName = 'inspector-scroll') {
    await scrollControlTo(name, containerName);
    const target = await controlBounds(name);
    const elements = await page.evaluate(layoutExpression);
    const viewport = elements.find((element) => element.name === containerName);
    assert(
      target.width >= 44 && target.height >= 44,
      `${name}: action is smaller than a 44-pixel touch target`,
    );
    assert(
      viewport &&
        target.x >= viewport.x - 1 &&
        target.x + target.width <= viewport.x + viewport.width + 1,
      `${name}: action overflows its scroll viewport: ${JSON.stringify({ target, viewport })}`,
    );
    assert(target.icons?.length > 0, `${name}: action has no arranged native icon`);
    for (const icon of target.icons)
      assert(
        icon.width >= 16 &&
          icon.height >= 16 &&
          icon.x >= target.x - 1 &&
          icon.y >= target.y - 1 &&
          icon.x + icon.width <= target.x + target.width + 1 &&
          icon.y + icon.height <= target.y + target.height + 1,
        `${name}: native icon is clipped or too small: ${JSON.stringify({ target, icon })}`,
      );
    return target;
  }
  async function verifyActionRow(leftName, rightName, containerName = 'inspector-scroll') {
    await verifyPanelButton(leftName, containerName);
    await verifyPanelButton(rightName, containerName);
    const left = await controlBounds(leftName);
    const right = await controlBounds(rightName);
    const gap = right.x - left.x - left.width;
    assert(
      Math.abs(left.y - right.y) <= 1 &&
        Math.abs(left.height - right.height) <= 1 &&
        Math.abs(left.width - right.width) <= 1 &&
        gap >= 7 &&
        gap <= 9,
      `Actions are not an aligned, equal-width row: ${JSON.stringify({ left, right, gap })}`,
    );
    viewportReport.push({
      label: `Aligned actions: ${leftName} / ${rightName}`,
      workspace: await workspace(),
      actions: { left, right, gap },
    });
  }
  async function imageRect() {
    await page.waitFor(
      'globalThis.pdfStudio?.studioImageBounds && JSON.parse(globalThis.pdfStudio.studioImageBounds())?.width>100',
      15_000,
    );
    return page.evaluate('JSON.parse(globalThis.pdfStudio.studioImageBounds())');
  }
  async function scrollFilesTo(name) {
    if (!(await page.evaluate(`${layoutExpression}.some(x=>x.name==='storage-provider')`))) {
      await click('files-locations-tab');
      await page.waitFor(`${layoutExpression}.some(x=>x.name==='storage-provider')`, 15_000);
    }
    if (
      /^storage-(client-id|tenant|configure)$/.test(name) &&
      !(await page.evaluate(`${layoutExpression}.some(x=>x.name===${JSON.stringify(name)})`))
    ) {
      await scrollControlTo('storage-application-settings', 'files-scroll');
      await click('storage-application-settings');
      await page.waitFor(`${layoutExpression}.some(x=>x.name===${JSON.stringify(name)})`, 15_000);
    }
    const contextAction =
      /^storage-(save-|open-selected$|start-move$|move-|delete-|replace-|rename)/.test(name);
    const details = await page.evaluate(
      `${layoutExpression}.some(x=>x.name==='files-details-scroll')`,
    );
    if (contextAction && !details && /^storage-save-(project|pdf)$/.test(name)) {
      const visible = await page.evaluate(
        `${layoutExpression}.some(x=>x.name===${JSON.stringify(name)})`,
      );
      if (!visible) {
        await scrollControlTo('storage-document-actions', 'files-scroll');
        await click('storage-document-actions');
        await page.waitFor(`${layoutExpression}.some(x=>x.name===${JSON.stringify(name)})`, 15_000);
      }
    }
    await scrollControlTo(name, contextAction && details ? 'files-details-scroll' : 'files-scroll');
  }
  async function selectedStorageProvider() {
    await scrollFilesTo('storage-provider');
    const snapshot = await state();
    const provider = snapshot.storage.providers.find(
      (entry) => entry.id === snapshot.storage.activeProvider,
    );
    assert(provider?.label, 'The active storage provider has no display label');
    await page.waitFor(
      `(()=>{const elements=${layoutExpression};const picker=elements.find(x=>x.name==='storage-provider');return picker&&elements.some(x=>x.type==='TextBlock'&&x.text===${JSON.stringify(provider.label)}&&x.x>=picker.x-1&&x.y>=picker.y-1&&x.x+x.width<=picker.x+picker.width+1&&x.y+x.height<=picker.y+picker.height+1);})()`,
      15_000,
    );
  }
  async function drag(from, to) {
    await page.mouseMove(...from);
    await page.mouseDown(...from);
    for (let step = 1; step <= 6; step++)
      await page.mouseMove(
        from[0] + ((to[0] - from[0]) * step) / 6,
        from[1] + ((to[1] - from[1]) * step) / 6,
      );
    await page.mouseUp(...to);
  }

  await settled('s.pages.length===0');
  await recordLayout('home: empty');
  await selectedNavigation('home');
  assert(
    (await workspace()).navigationPresentation === 'expanded' &&
      (await workspace()).navigationWidth === 224,
    'Wide desktop did not start with labeled Fluent navigation',
  );
  await click('toggle-navigation');
  await page.waitFor(`${workspaceExpression}.navigationPresentation==='compact'`, 15_000);
  await navigate('files');
  await selectedNavigation('files');
  await navigate('home');
  await page.resize(1024, 768);
  await page.waitFor(`${workspaceExpression}.width===1024`, 15_000);
  await page.resize(1280, 900);
  await page.waitFor(`${workspaceExpression}.width===1280`, 15_000);
  assert(
    (await workspace()).navigationPresentation === 'compact' &&
      (await workspace()).navigationWidth === 56,
    'Navigation collapse preference was lost across destinations or resizing',
  );
  await click('toggle-navigation');
  await page.waitFor(`${workspaceExpression}.navigationPresentation==='expanded'`, 15_000);
  const empty = await captureSettled();
  assert(colours(empty) > 40, 'The application did not paint a usable interface');
  console.log(
    'ok  Fluent navigation, destination-scoped chrome and session-preserved desktop collapse',
  );

  // Common document entry points stay in the first viewport on small phones.
  // Check actual retained-control geometry before scrolling the Home surface.
  for (const viewport of [
    { name: 'phone-start', width: 320, height: 568 },
    { name: 'mobile-start', width: 390, height: 844 },
    { name: 'desktop-start', width: 1280, height: 900 },
  ]) {
    await page.resize(viewport.width, viewport.height);
    await page.waitFor(
      `${workspaceExpression}.width===${viewport.width} && ${workspaceExpression}.height===${viewport.height}`,
      15_000,
    );
    for (const name of ['empty-import', 'empty-camera', 'open-project', 'home-files'])
      await controlBounds(name);
    await verifyActionRow('empty-import', 'empty-camera', 'home-scroll');
    await recordLayout(`${viewport.name}: first-viewport entry points`);
    await captureSettled(`tmp/${viewport.name}-editor.png`);
  }
  console.log(
    'ok  compact Home entry points, aligned actions and native icons on phone and desktop',
  );

  await scrollControlTo('sample', 'home-scroll');
  await click('sample');
  const imported = await settled('s.pages.length===1 && !!s.selectedId');
  assert(
    imported.pages[0].width === 1100 && imported.pages[0].height === 850,
    'Unexpected sample image dimensions',
  );
  await accessibleState('export', false);
  assert(!(await workspace()).panelVisible, 'Opening a document unexpectedly opened a task drawer');
  const documentActions = await accessibleState('document-actions', false);
  assert(
    documentActions.label?.includes(imported.title),
    'The document menu has no accessible title',
  );
  await click('document-actions');
  await expectPanel('document');
  await verifyActionRow('document-import', 'document-camera');
  await scrollInspectorTo('document-save');
  assert(
    (await accessibleState('document-save', false)).label === 'Save project',
    'Project saving is not explicitly distinguished from PDF export',
  );
  await closePanel();
  await navigate('adjust');
  await accessibleState('auto-crop', false);
  assert(
    (await accessibleState('adjust-brightness', false)).label === 'Brightness',
    'Image adjustment slider has no accessible label',
  );
  await navigate('pages');
  const thumbnail = await accessibleState(`page-${imported.selectedId}`, false);
  assert(
    thumbnail.label?.startsWith('Page 1: ') && thumbnail.label.includes(imported.pages[0].name),
    `The page thumbnail has an unhelpful accessible name: ${thumbnail.label}`,
  );
  console.log('ok  reading-first import, explicit project save and accessible page names');
  console.log('ok  sample photo imports through the visible editor');
  await navigate('settings');
  await scrollControlTo('settings-experience', 'settings-scroll');
  await click('settings-experience');
  await page.press('End');
  await page.press('Enter');
  await settled("s.workspaceMode==='advanced'");
  await navigate('adjust');

  await click('auto-crop');
  const detected = await settled("s.tool==='crop' && Array.isArray(s.crop)");
  assert(
    detected.crop.length === 4 &&
      detected.crop.some(([x, y]) => x > 0.05 && x < 0.95 && y > 0.05 && y < 0.95),
    'Document detection did not find interior corners',
  );
  await click('crop-apply');
  await settled("s.tool==='select' && !s.crop");
  await scrollInspectorTo('preset-auto');
  await click('preset-auto');
  await settled("s.adjustments.preset==='auto'");
  console.log('ok  Wasm edge detection, perspective crop, and document processing');

  await navigate('pages');
  await click('page-options');
  await scrollControlTo('duplicate', 'page-actions-scroll');
  await click('duplicate');
  await settled('s.pages.length===2');
  await click('undo');
  await settled('s.pages.length===1 && s.canRedo');
  await click('redo');
  await settled('s.pages.length===2');
  await navigate('view');
  await scrollInspectorTo('view-compare');
  await accessibleState('view-compare', false);
  await page.evaluate(`document.querySelector('[data-ferroui-name="view-compare"]').click()`);
  await settled('s.compareOriginal');
  await scrollInspectorTo('view-compare');
  await click('view-compare');
  await settled('!s.compareOriginal');
  console.log('ok  page duplication, undo/redo, and original comparison');

  await navigate('annotate');
  await scrollInspectorTo('tool-rectangle');
  await click('tool-rectangle');
  await settled("s.tool==='rectangle'");
  assert(
    (await accessibleState('active-tool', false)).label?.includes('Rectangle'),
    'The current annotation tool is not identified in the document toolbar',
  );
  const image = await imageRect(),
    a = [image.x + image.width * 0.3, image.y + image.height * 0.3],
    b = [image.x + image.width * 0.65, image.y + image.height * 0.5];
  await drag(a, b);
  const drawn = await settled("s.annotations.some(a=>a.kind==='rectangle')"),
    rectangle = drawn.annotations.find((a) => a.kind === 'rectangle');
  await click('tool-select');
  const center = [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
  await drag(center, [center[0] + 24, center[1] + 16]);
  const moved = await settled(
    `s.annotations.find(a=>a.id==='${rectangle.id}').points[0][0]>${rectangle.points[0][0] + 0.01}`,
  );
  const movedX = moved.annotations.find((a) => a.id === rectangle.id).points[0][0];
  const movedRectangle = moved.annotations.find((a) => a.id === rectangle.id);
  for (let axis = 0; axis < 2; axis++)
    assert(
      Math.abs(
        movedRectangle.points[1][axis] -
          movedRectangle.points[0][axis] -
          (rectangle.points[1][axis] - rectangle.points[0][axis]),
      ) < 1e-8,
      'Dragging the rectangle resized it instead of translating both corners',
    );
  await click('undo');
  await settled(
    `Math.abs(s.annotations.find(a=>a.id==='${rectangle.id}').points[0][0]-${rectangle.points[0][0]})<1e-8`,
  );
  await click('redo');
  await settled(
    `Math.abs(s.annotations.find(a=>a.id==='${rectangle.id}').points[0][0]-${movedX})<1e-8`,
  );
  await scrollInspectorTo('tool-note');
  await click('tool-note');
  const noteRect = await imageRect();
  await page.click(noteRect.x + noteRect.width * 0.7, noteRect.y + noteRect.height * 0.65);
  const reviewed = await settled("s.annotations.some(a=>a.kind==='note')"),
    note = reviewed.annotations.find((a) => a.kind === 'note');
  await navigate('comments');
  await scrollInspectorTo('comment-reply');
  await click('comment-reply');
  await page.type('Reviewed in browser.');
  await scrollInspectorTo('comment-post-reply');
  await click('comment-post-reply');
  const replied = await settled(
    `s.comments.find(a=>a.id==='${note.id}').replies.some(r=>r.contents==='Reviewed in browser.')`,
  );
  const reply = replied.comments
    .find((annotation) => annotation.id === note.id)
    .replies.find((reply) => reply.contents === 'Reviewed in browser.');
  const replyExpression = `s.comments.find(a=>a.id===${JSON.stringify(note.id)}).replies.find(r=>r.id===${JSON.stringify(reply.id)})`;
  const replyControl = (action) => `comment-reply-${action}-${reply.id}`;
  const replyText = (text) =>
    page.waitFor(
      `${layoutExpression}.some(x=>x.name===${JSON.stringify(replyControl('editor'))} && x.text===${JSON.stringify(text)})`,
      15_000,
    );
  const replyEditorClosed = () =>
    page.waitFor(
      `!${layoutExpression}.some(x=>x.name===${JSON.stringify(replyControl('editor'))})`,
      15_000,
    );
  const savedReply = async () =>
    (await state()).comments
      .find((annotation) => annotation.id === note.id)
      .replies.find((entry) => entry.id === reply.id);

  // Real retained controls own a draft: typing and Cancel must not write history.
  await scrollInspectorTo(replyControl('edit'));
  await click(replyControl('edit'));
  await replyText(reply.contents);
  await accessibleState(replyControl('save'), true);
  await editText(replyControl('editor'), 'Discard this draft.');
  assert(JSON.stringify(await savedReply()) === JSON.stringify(reply), 'Typing changed the reply');
  await scrollInspectorTo(replyControl('cancel'));
  await click(replyControl('cancel'));
  await replyEditorClosed();
  assert(JSON.stringify(await savedReply()) === JSON.stringify(reply), 'Cancel changed the reply');

  await scrollInspectorTo(replyControl('edit'));
  await click(replyControl('edit'));
  await editText(replyControl('author'), 'Browser reviewer');
  await editText(replyControl('editor'), 'Edited reply in browser.');
  await scrollInspectorTo(replyControl('save'));
  await accessibleState(replyControl('save'), false);
  await click(replyControl('save'));
  await settled(
    `${replyExpression}.contents==='Edited reply in browser.' && ${replyExpression}.author==='Browser reviewer'`,
  );
  await replyEditorClosed();
  const editedReply = await savedReply();
  assert(
    editedReply.createdAt === reply.createdAt && editedReply.inReplyTo === reply.inReplyTo,
    'Saving a reply edit replaced its identity, creation time or ancestry',
  );
  await click('undo');
  await settled(`${replyExpression}.contents===${JSON.stringify(reply.contents)}`);
  assert(
    JSON.stringify(await savedReply()) === JSON.stringify(reply),
    'Reply author and contents were not saved as one undoable edit',
  );
  await click('redo');
  await settled(`${replyExpression}.contents===${JSON.stringify(editedReply.contents)}`);
  assert(JSON.stringify(await savedReply()) === JSON.stringify(editedReply), 'Redo lost the edit');

  // Undo changes the real source beneath an open draft, without injecting state.
  await scrollInspectorTo(replyControl('edit'));
  await click(replyControl('edit'));
  await editText(replyControl('editor'), 'Unsaved draft.');
  await click('undo');
  await settled(`${replyExpression}.contents===${JSON.stringify(reply.contents)}`);
  await replyText('Unsaved draft.');
  await page.waitFor(
    `${layoutExpression}.some(x=>x.text==='This reply changed while you were editing. Cancel to load its latest text.')`,
    15_000,
  );
  await scrollInspectorTo(replyControl('save'));
  await accessibleState(replyControl('save'), true);
  await click(replyControl('save'));
  assert(
    JSON.stringify(await savedReply()) === JSON.stringify(reply),
    'A stale draft overwrote Undo',
  );
  await scrollInspectorTo(replyControl('cancel'));
  await click(replyControl('cancel'));
  await replyEditorClosed();
  await scrollInspectorTo(replyControl('edit'));
  await click(replyControl('edit'));
  await replyText(reply.contents);
  await scrollInspectorTo(replyControl('editor'));
  await click(replyControl('editor'));
  await page.press('Escape');
  await replyEditorClosed();
  await expectPanel('comments');

  await editText('comment-reply', 'Temporary reply.');
  await scrollInspectorTo('comment-post-reply');
  await click('comment-post-reply');
  const withTemporaryReply = await settled(
    `s.comments.find(a=>a.id==='${note.id}').replies.some(r=>r.contents==='Temporary reply.')`,
  );
  const temporaryReply = withTemporaryReply.comments
    .find((annotation) => annotation.id === note.id)
    .replies.find((reply) => reply.contents === 'Temporary reply.');
  const temporaryReplyExists = `s.comments.find(a=>a.id==='${note.id}').replies.some(r=>r.id==='${temporaryReply.id}')`;
  await scrollInspectorTo(`comment-reply-delete-${temporaryReply.id}`);
  await click(`comment-reply-delete-${temporaryReply.id}`);
  await settled(`!${temporaryReplyExists}`);
  await click('undo');
  await settled(temporaryReplyExists);
  await click('redo');
  await settled(`!${temporaryReplyExists}`);
  assert(
    JSON.stringify(await savedReply()) === JSON.stringify(reply),
    'Deleting another reply changed its sibling',
  );
  console.log(
    'ok  rendered reply drafts, atomic save, undo/redo, stale protection, Escape and deletion',
  );

  await scrollInspectorTo('comment-resolve');
  await click('comment-resolve');
  await settled(`s.comments.find(a=>a.id==='${note.id}').resolved`);
  await captureSettled('tmp/review-editor.png');
  await scrollInspectorTo('comments-export');
  await click('comments-export');
  const commentsFile = await waitForDownload('.xfdf');
  const commentsXml = await readFile(join(downloads, commentsFile), 'utf8');
  assert(
    commentsXml.includes('Reviewed in browser.') && commentsXml.includes(note.id),
    'XFDF download lost comment identity or reply text',
  );
  await navigate('adjust');
  console.log(
    'ok  pointer-created annotations, reversible movement, threaded review and XFDF download',
  );

  // Hold the real font request so the actual export remains busy long enough to
  // observe its semantic state. No application state or processing result is mocked.
  const exportBeforeBusy = await accessibleState('export', false);
  let heldFontRequest;
  page.on('Fetch.requestPaused', (request) => {
    heldFontRequest = request.requestId;
  });
  const interception = await page.send('Fetch.enable', {
    patterns: [{ urlPattern: '*/vendor/DejaVuSans.ttf', requestStage: 'Request' }],
  });
  assert(
    !interception.error,
    `Could not hold export font request: ${JSON.stringify(interception)}`,
  );
  try {
    await click('export');
    await page.waitFor(`${stateExpression}.busy`, 15_000);
    const busyExport = await accessibleState('export', true);
    assert(busyExport.id === exportBeforeBusy.id, 'Busy state recreated the accessibility element');
    await accessibleState('auto-crop', true);
    assert(heldFontRequest, 'Export did not reach the held font request');
  } finally {
    if (heldFontRequest) await page.send('Fetch.continueRequest', { requestId: heldFontRequest });
    await page.send('Fetch.disable');
  }
  const exported = await waitForDownload('.pdf');
  const pdf = await PDFDocument.load(await readFile(join(downloads, exported)));
  assert(pdf.getPageCount() === 2, 'The actual downloaded PDF has the wrong page count');
  for (const page of pdf.getPages())
    assert(page.getWidth() > 100 && page.getHeight() > 100, 'Exported page has invalid dimensions');
  const exportedAnnotations = pdf.getPage(0).node.Annots();
  assert(
    exportedAnnotations?.size() >= 3,
    'PDF export flattened or lost editable annotations/replies',
  );
  const native = exportedAnnotations.asArray().map((ref) => pdf.context.lookup(ref, PDFDict));
  assert(
    native.some((a) => a.get(PDFName.of('Subtype'))?.toString() === '/Square'),
    'The rectangle did not export as a native PDF annotation',
  );
  assert(
    native.some((a) => a.has(PDFName.of('IRT'))),
    'PDF export lost the reply relationship',
  );
  await settled();
  const idleExport = await accessibleState('export', false);
  assert(idleExport.id === exportBeforeBusy.id, 'Idle state recreated the accessibility element');
  await accessibleState('auto-crop', false);
  console.log('ok  busy-to-idle accessibility state without replacing semantic controls');
  console.log('ok  actual PDF download parses independently and contains both pages');

  const beforeProject = await state();
  await navigate('export');
  await scrollInspectorTo('save-project');
  await click('save-project');
  const projectFile = await waitForDownload('.pdfstudio');
  await settled();
  await fileCommand('new');
  await settled('s.pages.length===0 && !s.selectedId');

  let chooser;
  page.on('Page.fileChooserOpened', (event) => {
    chooser = event;
  });
  const intercepted = await page.send('Page.setInterceptFileChooserDialog', { enabled: true });
  assert(
    !intercepted.error,
    `Could not intercept project file chooser: ${JSON.stringify(intercepted)}`,
  );
  try {
    await scrollControlTo('open-project', 'home-scroll');
    await click('open-project');
    const chooserDeadline = Date.now() + 15_000;
    while (!chooser && Date.now() < chooserDeadline) await sleep(50);
    assert(chooser?.backendNodeId, 'Open project did not open an HTML file chooser');
    const picked = await page.send('DOM.setFileInputFiles', {
      backendNodeId: chooser.backendNodeId,
      files: [join(downloads, projectFile)],
    });
    assert(!picked.error, `Could not select the downloaded project: ${JSON.stringify(picked)}`);
  } finally {
    await page.send('Page.setInterceptFileChooserDialog', { enabled: false });
  }
  const reopened = await settled(
    `s.pages.length===${beforeProject.pages.length} && !!s.selectedId`,
  );
  assert(
    JSON.stringify(
      reopened.pages.map(({ id, name, width, height }) => ({ id, name, width, height })),
    ) ===
      JSON.stringify(
        beforeProject.pages.map(({ id, name, width, height }) => ({ id, name, width, height })),
      ),
    'Project reopening changed page identities, order, names, or source dimensions',
  );
  assert(reopened.adjustments.preset === 'auto', 'Project reopening lost the document preset');
  assert(reopened.cropAspect === beforeProject.cropAspect, 'Project reopening lost crop aspect');
  assert(
    reopened.comments.some(
      (a) =>
        a.id === note.id &&
        a.resolved &&
        a.replies.some((r) => r.contents === 'Reviewed in browser.'),
    ),
    'Project reopening lost review threads',
  );
  await navigate('adjust');
  await click('tool-crop');
  const restoredCrop = await settled("s.tool==='crop' && Array.isArray(s.crop)");
  assert(
    restoredCrop.crop.every((point, i) =>
      point.every((value, axis) => Math.abs(value - detected.crop[i][axis]) < 1e-9),
    ),
    'Project reopening did not restore the applied perspective corners',
  );
  await click('crop-cancel');
  await settled("s.tool==='select' && !s.crop");
  console.log(
    'ok  actual project download, New document, file-chooser reopen, crop and preset roundtrip',
  );

  await navigate('files');
  await selectedStorageProvider();
  console.log('ok  native Files provider picker displays the active location');

  // Public application registrations are local settings. Exercise independent
  // provider drafts without connecting accounts or requesting remote files.
  const originalStorage = await page.evaluate(`(()=>{
    const storage=globalThis.pdfStudioHost.storage.snapshot();
    const persisted=JSON.parse(localStorage.getItem('pdf-studio-storage-public-config-v1')||'{}');
    const configuration=id=>{
      const provider=storage.providers.find(provider=>provider.id===id);
      return {...persisted[id],clientId:provider.clientId||'',tenant:provider.tenant||'common'};
    };
    return {activeProvider:storage.activeProvider,dropbox:configuration('dropbox'),onedrive:configuration('onedrive')};
  })()`);
  async function chooseStorageLocation(id) {
    const index = (await state()).storage.providers.findIndex((provider) => provider.id === id);
    assert(index >= 0, `Storage location ${id} is unavailable`);
    await scrollFilesTo('storage-provider');
    await click('storage-provider');
    await page.press('Home');
    for (let step = 0; step < index; step++) await page.press('ArrowDown');
    await page.press('Enter');
    await settled(`s.storage.activeProvider===${JSON.stringify(id)}`);
    await selectedStorageProvider();
  }
  async function connectionText(name, text) {
    await scrollFilesTo(name);
    await click(name);
    await page.press('a', ['ctrl']);
    await page.type(text);
  }
  async function connectionTextIs(name, text) {
    await scrollFilesTo(name);
    await page.waitFor(
      `${layoutExpression}.some(x=>x.name===${JSON.stringify(name)}&&x.text===${JSON.stringify(text)})`,
      15_000,
    );
  }
  try {
    await chooseStorageLocation('dropbox');
    await connectionText('storage-client-id', 'pdf-studio-ui-dropbox-fixture');
    await scrollFilesTo('storage-configure');
    await click('storage-configure');
    await settled(
      "s.storage.providers.find(p=>p.id==='dropbox').clientId==='pdf-studio-ui-dropbox-fixture'",
    );
    await chooseStorageLocation('onedrive');
    await connectionTextIs('storage-client-id', originalStorage.onedrive.clientId || '');
    await connectionText('storage-client-id', 'pdf-studio-ui-onedrive-fixture');
    await connectionText('storage-tenant', 'organizations');
    await scrollFilesTo('storage-configure');
    await click('storage-configure');
    await settled(
      "s.storage.providers.find(p=>p.id==='onedrive').clientId==='pdf-studio-ui-onedrive-fixture'",
    );
    await chooseStorageLocation('dropbox');
    await connectionTextIs('storage-client-id', 'pdf-studio-ui-dropbox-fixture');
    await chooseStorageLocation('onedrive');
    await connectionTextIs('storage-client-id', 'pdf-studio-ui-onedrive-fixture');
    await connectionTextIs('storage-tenant', 'organizations');
    assert(
      !(await state()).storage.providers.some(
        (provider) => ['dropbox', 'onedrive'].includes(provider.id) && provider.connected,
      ),
      'Editing local connection settings unexpectedly connected a provider',
    );
  } finally {
    await page.evaluate(`(async()=>{
      const host=globalThis.pdfStudioHost,original=${JSON.stringify(originalStorage)};
      host.storage.configure('dropbox',original.dropbox);
      host.storage.configure('onedrive',original.onedrive);
      await host.dispatch({type:'storage-select-provider',value:original.activeProvider});
    })()`);
    await settled(`s.storage.activeProvider===${JSON.stringify(originalStorage.activeProvider)}`);
  }
  assert(
    ![...requests.values()].some((url) =>
      /https:\/\/([^/]*\.)?(dropbox\.com|dropboxapi\.com|login\.microsoftonline\.com|graph\.microsoft\.com)\//i.test(
        url,
      ),
    ),
    'Local provider configuration unexpectedly contacted a remote account service',
  );
  console.log(
    'ok  independent native storage-provider configuration drafts without remote traffic',
  );

  await scrollFilesTo('storage-save-project');
  await click('storage-save-project');
  const savedWorkspace = await settled(
      "s.storage.items.some(item=>item.name.endsWith('.pdfstudio'))",
    ),
    workspaceItem = savedWorkspace.storage.items.find((item) => item.name.endsWith('.pdfstudio'));
  await fileCommand('new');
  await settled('s.pages.length===0');
  await scrollControlTo('home-files', 'home-scroll');
  await click('home-files');
  await scrollFilesTo(`storage-item-${workspaceItem.id}`);
  await click(`storage-item-${workspaceItem.id}`);
  await scrollFilesTo('storage-open-selected');
  await click('storage-open-selected');
  const workspaceRestored = await settled('s.pages.length===2 && !!s.selectedId');
  assert(
    workspaceRestored.comments.some((a) => a.id === note.id && a.resolved),
    'Browser workspace roundtrip lost annotations',
  );
  console.log('ok  browser Files workspace saves and reopens complete editable projects');

  const beforeSameProject = documentIdentity(await state());
  await navigate('files');
  await selectedStorageProvider();
  await scrollFilesTo(`storage-item-${workspaceItem.id}`);
  await click(`storage-item-${workspaceItem.id}`);
  await scrollFilesTo('storage-open-selected');
  await click('storage-open-selected');
  await settled(
    `s.pages.length===2 && s.selectedId===${JSON.stringify(workspaceRestored.selectedId)}`,
  );
  await page.waitFor(`${workspaceExpression}.destination==='document'`, 15_000);
  assert(
    documentIdentity(await state()) === beforeSameProject,
    'Reopening the currently loaded project changed document content or identities',
  );
  console.log('ok  opening the same saved project returns from Files to its unchanged document');

  await navigate('home');
  await page.evaluate('globalThis.pdfStudioHost.projects.flush()');
  const savedProjectAction = `home-project-${(await state()).projectLibrary.currentId}`;
  await scrollControlTo(savedProjectAction, 'home-scroll');
  await controlBounds(savedProjectAction);
  await click(savedProjectAction);
  await settled(
    `s.pages.length===2 && s.selectedId===${JSON.stringify(workspaceRestored.selectedId)}`,
  );
  await page.waitFor(`${workspaceExpression}.destination==='document'`, 15_000);
  assert(
    documentIdentity(await state()) === beforeSameProject,
    'Opening a genuine saved project from Home changed document content or identities',
  );
  console.log(
    'ok  Home opens a managed project independently of file locations and without changing content',
  );

  // Exercise real database-backed project management through native controls.
  const managedOriginal = (await state()).projectLibrary.currentId;
  async function projectsTab() {
    await navigate('files');
    await click('files-projects-tab');
    await page.waitFor(`${layoutExpression}.some(x=>x.name==='project-new')`, 15_000);
  }
  async function projectControl(name) {
    const details = await page.evaluate(
      `${layoutExpression}.some(x=>x.name==='projects-details-scroll')`,
    );
    const context = /^(project-(open|favorite|duplicate|trash|restore|rename|delete))/.test(name);
    await scrollControlTo(name, details && context ? 'projects-details-scroll' : 'projects-scroll');
  }
  async function projectView(index) {
    await projectControl('project-filter');
    await click('project-filter');
    await page.press('Home');
    for (let i = 0; i < index; i++) await page.press('ArrowDown');
    await page.press('Enter');
    await settled();
  }
  async function selectProject(id) {
    await projectControl(`project-item-${id}`);
    await click(`project-item-${id}`);
    await settled(`s.projectLibrary.selectedId===${JSON.stringify(id)}`);
  }
  await projectsTab();
  await selectProject(managedOriginal);
  await projectControl('project-favorite');
  await click('project-favorite');
  await settled(
    `s.projectLibrary.items.some(p=>p.id===${JSON.stringify(managedOriginal)}&&p.favorite)`,
  );
  const beforeDuplicate = (await state()).projectLibrary.items.map((p) => p.id);
  await projectControl('project-duplicate');
  await click('project-duplicate');
  const duplicated = await settled(
    `s.projectLibrary.items.some(p=>!${JSON.stringify(beforeDuplicate)}.includes(p.id))`,
  );
  const managedCopy = duplicated.projectLibrary.items.find(
    (p) => !beforeDuplicate.includes(p.id),
  ).id;
  await selectProject(managedCopy);
  await projectControl('project-rename-options');
  await click('project-rename-options');
  await projectControl('project-rename-name');
  await click('project-rename-name');
  await page.press('a', ['ctrl']);
  await page.type('Review copy');
  await projectControl('project-rename');
  await click('project-rename');
  await settled(
    `s.projectLibrary.items.some(p=>p.id===${JSON.stringify(managedCopy)}&&p.title==='Review copy')`,
  );
  await projectControl('project-open');
  await click('project-open');
  await settled(`s.projectLibrary.currentId===${JSON.stringify(managedCopy)}&&s.pages.length===2`);
  assert(
    documentIdentity({ ...(await state()), title: JSON.parse(beforeSameProject).title }) ===
      beforeSameProject,
    'Duplicating a managed project changed its pages or annotations',
  );
  await projectsTab();
  await captureSettled('tmp/desktop-projects-editor.png');
  await projectControl('project-new');
  await click('project-new');
  const created = await settled(
    `s.projectLibrary.currentId && s.projectLibrary.currentId!==${JSON.stringify(managedCopy)}&&s.pages.length===0`,
  );
  const emptyProject = created.projectLibrary.currentId;
  await projectsTab();
  await selectProject(managedOriginal);
  await projectControl('project-open');
  await click('project-open');
  await settled(
    `s.projectLibrary.currentId===${JSON.stringify(managedOriginal)}&&s.pages.length===2`,
  );
  await projectsTab();
  await selectProject(managedCopy);
  await projectControl('project-trash');
  await click('project-trash');
  await settled(`!s.projectLibrary.items.some(p=>p.id===${JSON.stringify(managedCopy)})`);
  await projectView(3);
  await settled(
    `s.projectLibrary.view==='trash'&&s.projectLibrary.items.some(p=>p.id===${JSON.stringify(managedCopy)})`,
  );
  await selectProject(managedCopy);
  await projectControl('project-restore');
  await click('project-restore');
  await settled(`!s.projectLibrary.items.some(p=>p.id===${JSON.stringify(managedCopy)})`);
  await projectView(0);
  await settled(
    `s.projectLibrary.view==='recent'&&s.projectLibrary.items.some(p=>p.id===${JSON.stringify(managedCopy)})`,
  );
  await selectProject(emptyProject);
  await projectControl('project-trash');
  await click('project-trash');
  await settled(`!s.projectLibrary.items.some(p=>p.id===${JSON.stringify(emptyProject)})`);
  await projectView(3);
  await settled(
    `s.projectLibrary.view==='trash'&&s.projectLibrary.items.some(p=>p.id===${JSON.stringify(emptyProject)})`,
  );
  await selectProject(emptyProject);
  await projectControl('project-delete-request');
  await click('project-delete-request');
  await projectControl('project-delete-confirm');
  await click('project-delete-confirm');
  await settled(`!s.projectLibrary.items.some(p=>p.id===${JSON.stringify(emptyProject)})`);
  await projectView(0);
  await settled(`s.projectLibrary.view==='recent'`);
  await page.resize(390, 844);
  await settled();
  await selectProject(managedOriginal);
  await projectControl('project-open');
  await captureSettled('tmp/mobile-projects-editor.png');
  await page.resize(1024, 768);
  await page.evaluate('globalThis.pdfStudioHost.projects.flush()');
  await page.navigate();
  await page.waitFor(
    `globalThis.pdfStudioHost&&globalThis.pdfStudio?.studioState&&(()=>{const s=${stateExpression};return s.projectLibrary?.currentId===${JSON.stringify(managedOriginal)}&&s.pages.length===2&&!s.busy})()`,
    180_000,
  );
  await page.waitFor(
    `(()=>{const splash=document.querySelector('.ferroui-splash');return splash?.classList.contains('splash-close')&&getComputedStyle(splash).display==='none';})()`,
    60_000,
  );
  assert(
    documentIdentity(await state()) === beforeSameProject,
    'Reload changed the managed project content',
  );
  await navigate('document');
  await writeFile(
    'tmp/project-storage.json',
    JSON.stringify(
      {
        database: 'IndexedDB',
        original: managedOriginal,
        duplicate: managedCopy,
        workflows: [
          'create',
          'autosave',
          'open',
          'rename',
          'duplicate',
          'favorite',
          'trash',
          'restore',
          'permanent-delete',
          'reload',
        ],
        recoveredPages: (await state()).pages.length,
        preservedDocument: true,
      },
      null,
      2,
    ),
  );
  console.log(
    'ok  native project catalog create, rename, duplicate, favorite, trash, restore, deletion and reload preserve complete editable documents',
  );

  // Multipage layouts reuse the retained editable canvas. Exercise the actual
  // controls, page hit testing, bounded preview bridge and reversible drawers.
  const multipageDocument = documentIdentity(await state());
  const originalSelection = (await state()).selectedId;
  const pageViewExpression = 'JSON.parse(globalThis.pdfStudio.studioPageView())';
  async function choosePageLayout(mode) {
    await closePanel();
    await click('document-view');
    await expectPanel('view');
    await scrollInspectorTo(`view-layout-${mode}`);
    await click(`view-layout-${mode}`);
    await settled(`s.pageLayout===${JSON.stringify(mode)}`);
    await closePanel();
    await page.waitFor(`${pageViewExpression}.mode===${JSON.stringify(mode)}`, 15_000);
  }
  async function selectPageNumber(number) {
    // Editing selection is explicit. The multipage footer navigates from the
    // visible range and can be at a boundary while another page is selected.
    await closePanel();
    await click('document-view');
    await expectPanel('view');
    await editText('view-page-number', String(number));
    await scrollInspectorTo('view-go-page');
    await click('view-go-page');
    await settled(`s.selectedId===s.pages[${number - 1}].id`);
    await page.waitFor(`!${workspaceExpression}.panelVisible`, 15_000);
  }
  await closePanel();
  await click('document-view');
  await expectPanel('view');
  const ordinaryDrawer = await controlBounds('inspector-pane');
  await click('expand-inspector');
  await page.waitFor(`${workspaceExpression}.expandedPanel`, 15_000);
  const expandedDrawer = await controlBounds('inspector-pane');
  assert(expandedDrawer.width > ordinaryDrawer.width, 'Expanded drawer did not gain usable space');
  assert(
    (await controlBounds('document-canvas')).width >= 359,
    'Expanded drawer crowded out the document',
  );
  await captureSettled('tmp/expanded-view-drawer-editor.png');
  await click('expand-inspector');
  await page.waitFor(`!${workspaceExpression}.expandedPanel`, 15_000);
  await closePanel();
  if ((await state()).selectedId !== (await state()).pages[0].id) await selectPageNumber(1);
  await choosePageLayout('grid');
  await page.waitFor(
    `${pageViewExpression}.visible.length===2 && ${pageViewExpression}.cachedPages>=1`,
    60_000,
  );
  let pageView = await page.evaluate(pageViewExpression);
  assert(pageView.cachedPages <= 12, 'Multipage canvas exceeded its bitmap bound');
  const gridCanvas = await controlBounds('document-canvas');
  const secondTile = pageView.visible.find((item) => item.index === 1);
  await page.click(
    gridCanvas.x + secondTile.x + secondTile.width / 2,
    gridCanvas.y + secondTile.y + secondTile.height / 2,
  );
  await settled('s.selectedId===s.pages[1].id');
  await captureSettled('tmp/multipage-grid-editor.png');
  await selectPageNumber(1);
  await settled('s.selectedId===s.pages[0].id');
  await choosePageLayout('facing');
  pageView = await page.evaluate(pageViewExpression);
  assert(
    pageView.visible.length === 2 && pageView.visible[0].y === pageView.visible[1].y,
    'Facing pages did not form one spread',
  );
  const spreadHeight = pageView.extentHeight;
  await click('document-view');
  await scrollInspectorTo('view-cover');
  await click('view-cover');
  await settled('s.showCover');
  await closePanel();
  await page.waitFor(`${pageViewExpression}.extentHeight>${spreadHeight}`, 15_000);
  await captureSettled('tmp/multipage-facing-cover-editor.png');
  await click('document-view');
  await scrollInspectorTo('view-cover');
  await click('view-cover');
  await settled('!s.showCover');
  await choosePageLayout('continuous');
  const continuousCanvas = await controlBounds('document-canvas');
  await page.wheel(
    continuousCanvas.x + continuousCanvas.width / 2,
    continuousCanvas.y + continuousCanvas.height / 2,
    0,
    520,
  );
  await page.waitFor(`${pageViewExpression}.scrollY>0`, 15_000);
  await selectPageNumber(2);
  await settled('s.selectedId===s.pages[1].id');
  await page.waitFor(`${pageViewExpression}.visible.some(item=>item.index===1)`, 15_000);
  await captureSettled('tmp/multipage-continuous-editor.png');
  if ((await state()).selectedId !== originalSelection) {
    const originalIndex = (await state()).pages.findIndex((item) => item.id === originalSelection);
    await selectPageNumber(originalIndex + 1);
  }
  await choosePageLayout('single');
  assert(
    documentIdentity(await state()) === multipageDocument,
    'View changes modified pages, annotations or document identity',
  );
  console.log(
    'ok  continuous, facing, cover and grid views, page hit testing, bounded previews and expanded drawers',
  );

  // Preserve the exported/reopened document while exercising the actual shell at
  // each width and height. Short height is an explicit viewport case, not a claim
  // that desktop Chromium reproduces a particular phone's virtual keyboard.
  const retainedDocument = documentIdentity(await state());
  async function documentIntact(label) {
    assert(
      documentIdentity(await state()) === retainedDocument,
      `${label}: navigating or resizing changed document identity, geometry, or review content`,
    );
  }
  const viewports = [
    {
      name: 'phone-small',
      width: 320,
      height: 568,
      sizeClass: 'phone',
      presentation: 'bottom-sheet',
    },
    { name: 'mobile', width: 390, height: 844, sizeClass: 'phone', presentation: 'bottom-sheet' },
    {
      name: 'phone-landscape',
      width: 844,
      height: 390,
      sizeClass: 'phone',
      presentation: 'side-sheet',
    },
    {
      name: 'short-height',
      width: 390,
      height: 300,
      sizeClass: 'phone',
      presentation: 'side-sheet',
    },
    { name: 'tablet', width: 768, height: 1024, sizeClass: 'tablet', presentation: 'right' },
    {
      name: 'compact-desktop',
      width: 1024,
      height: 768,
      sizeClass: 'desktop',
      presentation: 'right',
    },
    { name: 'desktop', width: 1280, height: 900, sizeClass: 'desktop', presentation: 'right' },
    { name: 'wide-desktop', width: 1600, height: 1000, sizeClass: 'wide', presentation: 'right' },
  ];
  await navigate('adjust');
  for (const viewport of viewports) {
    const intent = await workspace();
    const touch = viewport.sizeClass === 'phone';
    await page.resize(viewport.width, viewport.height);
    const touchMode = await page.send('Emulation.setTouchEmulationEnabled', {
      enabled: touch,
      maxTouchPoints: 1,
    });
    assert(
      !touchMode.error,
      `Could not configure isolated touch input: ${JSON.stringify(touchMode)}`,
    );
    await page.waitFor(
      `(()=>{const w=${workspaceExpression};return w.width===${viewport.width} && w.height===${viewport.height};})()`,
      15_000,
    );
    await sleep(180);
    const resized = await recordLayout(`${viewport.name}: scan pane after resize`);
    assert(
      resized.sizeClass === viewport.sizeClass &&
        resized.panelPresentation === viewport.presentation,
      `${viewport.name}: unexpected adaptive presentation: ${JSON.stringify(resized)}`,
    );
    assert(
      resized.task === intent.task &&
        resized.panel === intent.panel &&
        resized.focus === intent.focus,
      `${viewport.name}: resizing lost the selected task or pane intent`,
    );
    await documentIntact(viewport.name);
    await verifyActionRow('auto-crop', 'auto-enhance');
    if (!touch) await captureSettled(`tmp/${viewport.name}-editor.png`);
    await closePanel(touch);
    const canvas = await controlBounds('document-canvas');
    assert(
      canvas.width >= 200 && canvas.height >= 128,
      `${viewport.name}: closing the pane did not restore usable document space: ${JSON.stringify(canvas)}`,
    );
    const capture = await captureSettled(touch ? `tmp/${viewport.name}-editor.png` : undefined);
    assert(colours(capture) > 40, `${viewport.name}: the document workspace did not paint`);
    await recordLayout(`${viewport.name}: document`);

    if (touch) {
      for (const name of [
        'toggle-navigation',
        'export',
        'task-tools',
        'task-pages',
        'task-comments',
        'task-view',
      ]) {
        const target = await controlBounds(name);
        assert(
          target.width >= 44 && target.height >= 44,
          `${viewport.name}: ${name} is not a 44-pixel touch target: ${JSON.stringify(target)}`,
        );
      }

      await openTask('annotate', true);
      await verifyActionRow('annotation-quick-note', 'annotation-quick-highlight');
      await verifyActionRow('annotation-quick-ink', 'annotation-quick-select');
      for (const name of [
        'annotation-tool',
        'annotation-quick-note',
        'annotation-quick-highlight',
        'annotation-quick-ink',
      ]) {
        await scrollInspectorTo(name);
        const target = await controlBounds(name);
        assert(
          target.height >= 44,
          `${viewport.name}: annotation entry ${name} is not touch-sized`,
        );
      }
      await scrollInspectorTo('tool-rectangle');
      await tap('tool-rectangle');
      await settled("s.tool==='rectangle'");
      await page.waitFor(`!${workspaceExpression}.panelVisible`, 15_000);
      assert(
        (await accessibleState('active-tool', false)).label?.includes('Rectangle'),
        `${viewport.name}: active drawing mode is not exposed after the drawer closes`,
      );
      // Choosing the active tool a second time must also return to the canvas.
      await tap('active-tool');
      await expectPanel('annotate');
      await scrollInspectorTo('tool-rectangle');
      await tap('tool-rectangle');
      await page.waitFor(`!${workspaceExpression}.panelVisible`, 15_000);

      await openTask('adjust', true);
      await scrollInspectorTo('adjust-brightness');
      await controlBounds('adjust-brightness');
      await scrollInspectorTo('auto-crop');
      if (viewport.name === 'mobile') await captureSettled('tmp/mobile-tools-editor.png');
      await tap('auto-crop');
      await settled("s.tool==='crop' && Array.isArray(s.crop)");
      await page.waitFor(`!${workspaceExpression}.panelVisible`, 15_000);
      for (const name of ['crop-apply', 'crop-cancel']) {
        const target = await controlBounds(name);
        assert(target.width >= 44 && target.height >= 44, `${viewport.name}: ${name} is too small`);
      }
      await recordLayout(`${viewport.name}: crop operation`);
      if (viewport.name === 'phone-small' || viewport.name === 'phone-landscape')
        await captureSettled(`tmp/${viewport.name}-crop-editor.png`);
      await tap('crop-cancel');
      await settled("s.tool==='select' && !s.crop");

      await tap('task-pages');
      await expectPanel('pages');
      await controlBounds('select-all');
      await scrollControlTo(`page-${workspaceRestored.selectedId}`, 'pages-scroll');
      if (viewport.name === 'mobile') await captureSettled('tmp/mobile-pages-editor.png');
      await tap(`page-${workspaceRestored.selectedId}`);
      await page.waitFor(`!${workspaceExpression}.panelVisible`, 15_000);
      await documentIntact(`${viewport.name}: page selection`);

      await tap('task-view');
      await expectPanel('view');
      await verifyActionRow('view-layout-single', 'view-layout-continuous');
      await verifyActionRow('view-layout-facing', 'view-layout-grid');
      await closePanel(true);

      await tap('task-comments');
      await expectPanel('comments');
      await verifyActionRow('comments-import', 'comments-export');
      await scrollInspectorTo('comments-export');
      await controlBounds('comments-export');
      await recordLayout(`${viewport.name}: comments pane`);
      await tap('toggle-navigation');
      await page.waitFor(`${workspaceExpression}.navigationOverlayOpen`, 15_000);
      await selectedNavigation('comments');
      await recordLayout(`${viewport.name}: navigation replaces the task sheet`);
      assert(
        (await workspace()).panel === 'comments' && !(await workspace()).panelVisible,
        'Opening navigation lost the comment intent or left its sheet visible',
      );
      if (viewport.name === 'mobile') await captureSettled('tmp/mobile-navigation-editor.png');
      await page.press('Escape');
      await page.waitFor(`!${workspaceExpression}.navigationOverlayOpen`, 15_000);
      assert((await workspace()).panel === 'comments', 'Escape dismissed two presentation levels');
      await expectPanel('comments');
      await page.press('Escape');
      await page.waitFor(`!${workspaceExpression}.panelVisible`, 15_000);

      await navigate('export', true);
      await expectPanel('export');
      await verifyPanelButton('export-panel');
      await verifyActionRow('export-selected', 'export-png');
      await scrollInspectorTo('export-panel');
      await controlBounds('export-panel');
      await verifyActionRow('save-project', 'open-project');
      await closePanel(true);

      await tap('task-tools');
      await expectPanel('tools');
      await scrollInspectorTo('tools-search');
      if (viewport.name === 'mobile') await captureSettled('tmp/mobile-all-tools-editor.png');
      await tap('tools-search');
      await page.type('ocr');
      await page.waitFor(
        `${layoutExpression}.some(x=>x.name==='tool-ocr') && !${layoutExpression}.some(x=>x.name==='tool-scan')`,
        15_000,
      );
      await scrollInspectorTo('tool-ocr');
      await tap('tool-ocr');
      await expectPanel('ocr');
      await scrollInspectorTo('ocr-option-language');
      await controlBounds('ocr-option-language');
      await closePanel(true);

      await tap('focus-document');
      await page.waitFor(
        `${workspaceExpression}.focus && !${workspaceExpression}.panelVisible`,
        15_000,
      );
      await recordLayout(`${viewport.name}: focus mode`);
      const focusedCanvas = await controlBounds('document-canvas');
      assert(
        focusedCanvas.height > canvas.height,
        `${viewport.name}: focus did not recover document height`,
      );
      await controlBounds('exit-focus');
      await page.press('Escape');
      await page.waitFor(`!${workspaceExpression}.focus`, 15_000);
      assert(
        !(await workspace()).panelVisible,
        'Leaving focus unexpectedly reopened a closed pane',
      );
    } else {
      await navigate('pages');
      await expectPanel('pages');
      await scrollControlTo(`page-${workspaceRestored.selectedId}`, 'pages-scroll');
      await controlBounds(`page-${workspaceRestored.selectedId}`);
      assert((await workspace()).panelPresentation === 'right', 'Pages did not dock on the right');
      await recordLayout(`${viewport.name}: pages pane`);
      await navigate('annotate');
      await expectPanel('annotate');
      await scrollInspectorTo('tool-rectangle');
      await controlBounds('tool-rectangle');
      await recordLayout(`${viewport.name}: annotation pane`);
      await navigate('comments');
      await expectPanel('comments');
      await verifyActionRow('comments-import', 'comments-export');
      await scrollInspectorTo('comments-export');
      await controlBounds('comments-export');
      assert(
        (await workspace()).panelPresentation === 'right',
        'Comments did not dock on the right',
      );
      await recordLayout(`${viewport.name}: comments pane`);
      await click('focus-document');
      await page.waitFor(
        `${workspaceExpression}.focus && !${workspaceExpression}.panelVisible`,
        15_000,
      );
      await recordLayout(`${viewport.name}: focus mode`);
      await click('exit-focus');
      await expectPanel('comments');
      assert(!(await workspace()).focus, 'Leaving focus did not restore the prior workspace');
      await closePanel();
    }

    if (viewport.name === 'phone-small' || viewport.name === 'wide-desktop') {
      await navigate('home', touch);
      await page.waitFor(`${workspaceExpression}.destination==='home'`, 15_000);
      if (!touch) await selectedNavigation('home');
      for (const name of ['empty-import', 'empty-camera', 'open-project', 'home-files']) {
        await scrollControlTo(name, 'home-scroll');
        await controlBounds(name);
      }
      await scrollControlTo('empty-import', 'home-scroll');
      await captureSettled(`tmp/${viewport.name}-home-editor.png`);
      await recordLayout(`${viewport.name}: home`);
      await navigate('files', touch);
      await page.waitFor(`${workspaceExpression}.destination==='files'`, 15_000);
      if (!touch) await selectedNavigation('files');
      await selectedStorageProvider();
      await scrollFilesTo('storage-save-project');
      await controlBounds('storage-save-project');
      await captureSettled(`tmp/${viewport.name}-files-editor.png`);
      await recordLayout(`${viewport.name}: files`);
      if (!touch) {
        const browser = await controlBounds('files-scroll');
        const details = await controlBounds('files-details-scroll');
        assert(
          browser.x + browser.width <= details.x + 1,
          'Files browsing and contextual actions overlap on a wide viewport',
        );
      }
      await navigate('tools', touch);
      await page.waitFor(`${workspaceExpression}.destination==='tools'`, 15_000);
      if (!touch) await selectedNavigation('tools');
      await scrollControlTo('tools-search', 'tools-scroll');
      await controlBounds('tools-search');
      await captureSettled(`tmp/${viewport.name}-tools-editor.png`);
      await recordLayout(`${viewport.name}: all tools`);
      for (const tool of [
        'import',
        'camera',
        'blank',
        'project',
        'edit',
        'annotate',
        'comments',
        'forms',
        'scan',
        'ocr',
        'pages',
        'view',
        'export',
        'sign',
      ]) {
        await scrollControlTo(`tool-${tool}`, 'tools-scroll');
        const target = await controlBounds(`tool-${tool}`);
        assert(
          target.width >= 44 && target.height >= 44,
          `${viewport.name}: catalogue task ${tool} is not reachable at a usable size`,
        );
        await accessibleState(`tool-${tool}`, false);
      }
      await scrollControlTo('tool-export', 'tools-scroll');
      await (touch ? tap : click)('tool-export');
      await expectPanel('export');
      await closePanel(touch);
      await navigate('settings', touch);
      await scrollControlTo('settings-appearance', 'settings-scroll');
      await controlBounds('settings-appearance');
      await scrollControlTo('settings-experience', 'settings-scroll');
      await controlBounds('settings-experience');
      if (!touch) await selectedNavigation('settings');
      await captureSettled(`tmp/${viewport.name}-settings-editor.png`);
      await recordLayout(`${viewport.name}: settings`);
    }
    await documentIntact(`${viewport.name}: all routes`);
    await navigate('adjust', touch);
    await expectPanel('adjust');
    await writeFile('tmp/responsive-layout.json', `${JSON.stringify(viewportReport, null, 2)}\n`);
    console.log(
      `ok  ${viewport.width}×${viewport.height}: responsive geometry, task navigation, and retained document`,
    );
  }

  // Exercise the original-document path after the scan/recovery viewport matrix,
  // so neither workflow's fixture or assertions replace the other's coverage.
  await page.resize(1280, 900);
  await page.send('Emulation.setTouchEmulationEnabled', { enabled: false });
  await page.waitFor(
    `${workspaceExpression}.width===1280 && ${workspaceExpression}.height===900`,
    15_000,
  );
  await fileCommand('new');
  await settled('s.pages.length===0');
  const originalPdf = await PDFDocument.create();
  const originalPage = originalPdf.addPage([420, 600]);
  const originalFont = await originalPdf.embedFont(StandardFonts.Helvetica);
  originalPage.drawText('Original invoice text', { x: 40, y: 540, size: 18, font: originalFont });
  const originalField = originalPdf.getForm().createTextField('customer');
  originalField.setText('Original customer');
  originalField.addToPage(originalPage, { x: 40, y: 430, width: 260, height: 30 });
  originalPdf.catalog.set(
    PDFName.of('PdfStudioPreservationFixture'),
    PDFString.of('native catalog survives'),
  );
  await originalPdf.attach(new TextEncoder().encode('Keep this attachment'), 'evidence.txt');
  const originalPath = join(inputFiles, 'Native editing fixture.pdf');
  await writeFile(originalPath, await originalPdf.save());

  async function pickFile(control, file) {
    chooser = null;
    const interception = await page.send('Page.setInterceptFileChooserDialog', { enabled: true });
    assert(!interception.error, 'Could not intercept native PDF chooser');
    try {
      await click(control);
      const deadline = Date.now() + 15_000;
      while (!chooser && Date.now() < deadline) await sleep(50);
      assert(chooser?.backendNodeId, `${control} did not open a file chooser`);
      const selected = await page.send('DOM.setFileInputFiles', {
        backendNodeId: chooser.backendNodeId,
        files: [file],
      });
      assert(!selected.error, `Could not select native PDF fixture: ${JSON.stringify(selected)}`);
    } finally {
      await page.send('Page.setInterceptFileChooserDialog', { enabled: false });
    }
  }
  async function chooseFirst(control) {
    await scrollInspectorTo(control);
    await click(control);
    await page.press('Home');
    await page.press('Enter');
  }
  async function editText(control, value) {
    await scrollInspectorTo(control);
    await click(control);
    await page.press('a', ['ctrl']);
    await page.type(value);
  }
  await scrollControlTo('empty-import', 'home-scroll');
  await pickFile('empty-import', originalPath);
  const openedNative = await settled('s.pages.length===1 && s.pdfEditing.available');
  assert(
    openedNative.export.paper === 'original' && openedNative.export.margins === 0,
    'Existing PDF did not default to original document saving',
  );
  await navigate('edit');
  await expectPanel('edit');
  const nativeDetails = await settled('s.pdfEditing.loaded && s.pdfEditing.runs.length>0');
  assert(
    nativeDetails.pdfEditing.info.fields.some((field) => field.name === 'customer'),
    'Existing interactive field was not inspected',
  );
  await click('pdf-inspect-edit');
  await settled('s.pdfEditing.loaded && s.pdfEditing.runs.length>0');
  await scrollInspectorTo('pdf-text-segments-section');
  await click('pdf-text-segments-section');
  await page.waitFor(`${layoutExpression}.some(x=>x.name==='pdf-text-run')`, 15_000);
  await chooseFirst('pdf-text-run');
  await settled("s.pdfEditing.draft.selectedRun!==''");
  await editText('pdf-replacement', 'Reviewed invoice text');
  await settled("s.pdfEditing.draft.replacement==='Reviewed invoice text'");
  await scrollInspectorTo('pdf-replace-text');
  await click('pdf-replace-text');
  await settled(
    "s.pdfEditing.loaded && s.pdfEditing.runs.some(run=>run.text==='Reviewed invoice text')",
  );

  await navigate('forms');
  await expectPanel('forms');
  await chooseFirst('pdf-form-field');
  await settled("s.pdfEditing.draft.fieldName==='customer'");
  await editText('pdf-fieldValue', 'Ada Lovelace');
  await settled("s.pdfEditing.draft.fieldValue==='Ada Lovelace'");
  await scrollInspectorTo('pdf-set-field');
  await verifyPanelButton('pdf-set-field');
  await click('pdf-set-field');
  await settled(
    "s.pdfEditing.loaded && s.pdfEditing.info.fields.find(field=>field.name==='customer')?.value.value==='Ada Lovelace'",
  );
  await click('undo');
  await settled(
    "s.canRedo && s.pdfEditing.loaded && s.pdfEditing.info.fields.find(field=>field.name==='customer')?.value.value==='Original customer'",
  );
  await click('redo');
  await settled(
    "s.pdfEditing.loaded && s.pdfEditing.info.fields.find(field=>field.name==='customer')?.value.value==='Ada Lovelace'",
  );

  await navigate('annotate');
  await scrollInspectorTo('tool-note');
  await click('tool-note');
  const originalImage = await imageRect();
  await page.click(
    originalImage.x + originalImage.width * 0.8,
    originalImage.y + originalImage.height * 0.65,
  );
  await settled("s.annotations.some(annotation=>annotation.kind==='note')");
  await navigate('comments');
  await editText('comment-contents', 'Original PDF review');
  await settled("s.comments.some(annotation=>annotation.contents==='Original PDF review')");
  for (const name of await readdir(downloads))
    if (name.endsWith('.pdf')) await rm(join(downloads, name));
  await click('export');
  const nativeFile = await waitForDownload('.pdf');
  await settled();
  const nativeBytes = await readFile(join(downloads, nativeFile));
  const nativeSaved = await PDFDocument.load(nativeBytes);
  assert(nativeSaved.getPageCount() === 1, 'Native save changed page count');
  assert(
    nativeSaved.getPage(0).getWidth() === 420 && nativeSaved.getPage(0).getHeight() === 600,
    'Native save re-laid out the original page',
  );
  assert(
    nativeSaved.getForm().getTextField('customer').getText() === 'Ada Lovelace',
    'Native save flattened or lost the interactive field',
  );
  assert(
    nativeSaved.catalog.get(PDFName.of('PdfStudioPreservationFixture'))?.decodeText() ===
      'native catalog survives',
    'Native save lost unknown catalog data',
  );
  assert(nativeSaved.catalog.get(PDFName.of('Names')), 'Native save lost the attachment name tree');
  const nativeRecords = nativeSaved
    .getPage(0)
    .node.Annots()
    .asArray()
    .map((ref) => nativeSaved.context.lookup(ref, PDFDict));
  assert(
    nativeRecords.some(
      (record) => record.get(PDFName.of('Contents'))?.decodeText?.() === 'Original PDF review',
    ),
    'Native save lost the editable review note',
  );
  const pdfjs = await import('pdfjs-dist/legacy/build/pdf.mjs');
  const loadingNative = pdfjs.getDocument({
    data: new Uint8Array(nativeBytes),
    isEvalSupported: false,
    useSystemFonts: false,
  });
  try {
    const independentlyRead = await loadingNative.promise;
    const text = (await (await independentlyRead.getPage(1)).getTextContent()).items
      .map((item) => item.str || '')
      .join(' ');
    assert(
      text.includes('Reviewed invoice text') && !text.includes('Original invoice text'),
      'Native text edit did not survive independent PDF.js extraction',
    );
  } finally {
    await loadingNative.destroy();
  }
  await fileCommand('new');
  await settled('s.pages.length===0');
  await scrollControlTo('empty-import', 'home-scroll');
  await pickFile('empty-import', join(downloads, nativeFile));
  await settled(
    "s.pages.length===1 && s.comments.some(annotation=>annotation.contents==='Original PDF review')",
  );
  await navigate('edit');
  await settled(
    "s.pdfEditing.loaded && s.pdfEditing.runs.some(run=>run.text==='Reviewed invoice text') && s.pdfEditing.info.fields.find(field=>field.name==='customer')?.value.value==='Ada Lovelace'",
  );
  console.log(
    'ok  existing PDF native text/forms/review editing, undo/redo, save and independent reopen',
  );

  // Theme tests observe both browser chrome state and the actual native canvas.
  const appearanceExpression = 'JSON.parse(globalThis.pdfStudio.studioAppearance())';
  const nativeIdentity = documentIdentity(await state());
  await navigate('settings');
  await selectedNavigation('settings');
  await scrollControlTo('settings-appearance', 'settings-scroll');
  await click('settings-appearance');
  await page.press('Home');
  await page.press('ArrowDown');
  await page.press('Enter');
  await page.waitFor(
    `${appearanceExpression}.preference==='light' && document.documentElement.dataset.theme==='light'`,
    15_000,
  );
  await navigate('document');
  await closePanel();
  const canvasArea = await controlBounds('document-canvas');
  const backgroundPoint = [Math.floor(canvasArea.x + 8), Math.floor(canvasArea.y + 8)];
  const lightCapture = await captureSettled('tmp/native-light-editor.png');
  const lightBackground = lightCapture.pixel(...backgroundPoint).reduce((a, b) => a + b, 0);
  const emulatedDark = await page.send('Emulation.setEmulatedMedia', {
    features: [{ name: 'prefers-color-scheme', value: 'dark' }],
  });
  assert(!emulatedDark.error, 'Could not emulate the system dark preference');
  await page.waitFor(`${appearanceExpression}.systemDark`, 15_000);
  assert(
    (await page.evaluate(appearanceExpression)).effective === 'light',
    'System appearance overrode explicit Light',
  );
  await navigate('settings');
  await scrollControlTo('settings-appearance', 'settings-scroll');
  await click('settings-appearance');
  await page.press('Home');
  await page.press('Enter');
  await page.waitFor(
    `${appearanceExpression}.preference==='system' && ${appearanceExpression}.effective==='dark' && document.documentElement.dataset.theme==='dark'`,
    15_000,
  );
  await navigate('document');
  await closePanel();
  await sleep(180);
  const darkCapture = await captureSettled('tmp/native-dark-editor.png');
  const darkBackground = darkCapture.pixel(...backgroundPoint).reduce((a, b) => a + b, 0);
  assert(
    darkBackground < lightBackground - 150,
    `Native canvas did not repaint dark: ${lightBackground} → ${darkBackground}`,
  );
  const emulatedLight = await page.send('Emulation.setEmulatedMedia', {
    features: [{ name: 'prefers-color-scheme', value: 'light' }],
  });
  assert(!emulatedLight.error, 'Could not emulate the system light preference');
  await page.waitFor(
    `${appearanceExpression}.preference==='system' && ${appearanceExpression}.effective==='light'`,
    15_000,
  );
  assert(
    documentIdentity(await state()) === nativeIdentity,
    'Theme switching modified document content or history',
  );
  await navigate('settings');
  await scrollControlTo('settings-appearance', 'settings-scroll');
  await click('settings-appearance');
  await page.press('End');
  await page.press('Enter');
  await page.waitFor(`${appearanceExpression}.preference==='dark'`, 15_000);
  assert(
    await page.evaluate("localStorage.getItem('pdf-studio-appearance')==='dark'"),
    'Explicit appearance was not persisted',
  );
  await captureSettled('tmp/native-settings-editor.png');
  await navigate('document');
  await closePanel();
  const previousOrigin = await page.evaluate('performance.timeOrigin');
  const reloaded = await page.send('Page.reload', {});
  assert(!reloaded.error, 'Could not reload the isolated workspace');
  await page.waitFor(
    `performance.timeOrigin!==${previousOrigin} && globalThis.pdfStudioHost && globalThis.pdfStudio?.studioAppearance && ${appearanceExpression}.preference==='dark' && ${appearanceExpression}.effective==='dark'`,
    180_000,
  );
  await settled('s.pages.length===1');
  await page.waitFor(
    `(()=>{const splash=document.querySelector('.ferroui-splash');return splash?.classList.contains('splash-close') && getComputedStyle(splash).display==='none';})()`,
    60_000,
  );
  assert(
    documentIdentity(await state()) === nativeIdentity,
    'Appearance persistence reload lost the original PDF workspace',
  );
  console.log(
    'ok  native Light/Dark/System selection, live system changes, rendered colors and persisted reload',
  );

  await navigate('edit');
  await settled('s.pdfEditing.loaded');
  for (const viewport of [
    { name: 'native-phone', width: 320, height: 568, touch: true },
    { name: 'native-landscape', width: 844, height: 390, touch: true },
    { name: 'native-desktop', width: 1280, height: 900, touch: false },
  ]) {
    await page.resize(viewport.width, viewport.height);
    await page.send('Emulation.setTouchEmulationEnabled', {
      enabled: viewport.touch,
      maxTouchPoints: 1,
    });
    await page.waitFor(
      `${workspaceExpression}.width===${viewport.width} && ${workspaceExpression}.height===${viewport.height}`,
      15_000,
    );
    for (const [destination, target] of [
      ['edit', 'pdf-text-run'],
      ['forms', 'pdf-form-field'],
      ['sign', 'signing-clientId'],
    ]) {
      await navigate(destination, viewport.touch);
      await expectPanel(destination);
      if (
        destination === 'edit' &&
        !(await page.evaluate(`${layoutExpression}.some(x=>x.name==='pdf-text-run')`))
      ) {
        await scrollInspectorTo('pdf-text-segments-section');
        await (viewport.touch ? tap : click)('pdf-text-segments-section');
        await page.waitFor(`${layoutExpression}.some(x=>x.name==='pdf-text-run')`, 15_000);
      }
      await scrollInspectorTo(target);
      const control = await controlBounds(target),
        panel = await controlBounds('inspector-pane');
      assert(
        control.x >= panel.x - 1 && control.x + control.width <= panel.x + panel.width + 1,
        `${viewport.name}: ${target} overflows its task panel`,
      );
      assert(control.height >= 44, `${viewport.name}: ${target} is not a touch-sized control`);
      await recordLayout(`${viewport.name}: ${destination}`);
      await captureSettled(`tmp/${viewport.name}-${destination}-editor.png`);
      if (destination === 'edit') {
        await scrollInspectorTo('pdf-page-box-section');
        await (viewport.touch ? tap : click)('pdf-page-box-section');
        await verifyActionRow('pdf-crop-page', 'pdf-reset-crop');
      }
      if (destination === 'sign') {
        await scrollInspectorTo('signing-connect');
        await accessibleState('signing-connect', true);
        assert(!(await state()).signing.connected, 'Signing UI unexpectedly connected an account');
      }
      await closePanel(viewport.touch);
    }
    assert(
      documentIdentity(await state()) === nativeIdentity,
      `${viewport.name}: new task navigation changed the PDF`,
    );
  }
  // Show the native agreement composer through an isolated account-state fixture.
  // Only the snapshot is simulated; local commands, native controls and bindings
  // are real. Provider execution is blocked and no credentials are supplied.
  const signingFixture = await page.evaluate(`(()=>{
    const host=globalThis.pdfStudioHost,client=host.signing;
    const originalSnapshot=client.snapshot,originalInvoke=client.invoke;
    const originalDraft={...host.snapshot().signing.draft};
    client.snapshot=()=>({...originalSnapshot.call(client),configured:true,connected:true,connecting:false,accountId:'ui-fixture',accounts:[]});
    client.invoke=()=>{throw new Error('Signing UI fixture must not execute provider requests.');};
    globalThis.__restoreSigningUiFixture=()=>{
      client.snapshot=originalSnapshot;client.invoke=originalInvoke;
      for(const recipient of host.snapshot().signing.composer.recipients)
        for(const field of recipient.fields)host.dispatch({type:'signing-field-remove',recipientId:recipient.recipientId,id:field.id});
      for(const key of ['recipientName','recipientEmail','subject'])host.dispatch({type:'signing-option',key,value:originalDraft[key]});
      delete globalThis.__restoreSigningUiFixture;
    };
    host.dispatch({type:'signing-option',key:'recipientName',value:'UI fixture signer'});
    host.dispatch({type:'signing-option',key:'recipientEmail',value:'fixture@example.test'});
    host.dispatch({type:'signing-field-add'});
    const composer=host.snapshot().signing.composer,recipientId=composer.selectedRecipientId,id=composer.selectedFieldId;
    host.dispatch({type:'signing-field-option',recipientId,id,key:'kind',value:'text'});
    host.dispatch({type:'signing-field-option',recipientId,id,key:'value',value:'Prefilled agreement field'});
    return {recipientId,id};
  })()`);
  try {
    await navigate('sign');
    await expectPanel('sign');
    await verifyActionRow('signing-recipient-add', 'signing-recipient-remove');
    await scrollInspectorTo('signing-compose-fields');
    await click('signing-compose-fields');
    const valueControl = `signing-compose-field-${signingFixture.id}-value`;
    await scrollInspectorTo(valueControl);
    await sleep(200);
    assert(
      (await state()).signing.composer.recipients[0].fields[0].value ===
        'Prefilled agreement field',
      'Opening the native signing field editor cleared its initial text value',
    );
    await editText(valueControl, 'Reviewed initial value');
    await settled("s.signing.composer.recipients[0].fields[0].value==='Reviewed initial value'");
    await page.evaluate(`(()=>{
      const host=globalThis.pdfStudioHost;
      host.dispatch({type:'signing-field-add'});
      const composer=host.snapshot().signing.composer;
      host.dispatch({type:'signing-field-option',recipientId:composer.selectedRecipientId,id:composer.selectedFieldId,key:'kind',value:'checkbox'});
      host.dispatch({type:'signing-field-option',recipientId:composer.selectedRecipientId,id:composer.selectedFieldId,key:'value',value:'true'});
    })()`);
    await settled('s.signing.composer.recipients[0].fields.length===2');
    await sleep(150);
    await page.evaluate(`(()=>{
      const host=globalThis.pdfStudioHost;
      host.dispatch({type:'signing-field-select',id:${JSON.stringify(signingFixture.id)}});
      host.dispatch({type:'signing-field-option',recipientId:${JSON.stringify(signingFixture.recipientId)},id:${JSON.stringify(signingFixture.id)},key:'kind',value:'company'});
    })()`);
    await settled("s.signing.composer.recipients[0].fields[0].kind==='company'");
    await scrollInspectorTo(valueControl);
    await sleep(200);
    const fields = (await state()).signing.composer.recipients[0].fields;
    assert(
      fields[0].value === 'Reviewed initial value',
      'Field selection or rerender cleared the native text initial value',
    );
    assert(
      fields[1].value === 'true',
      'Editing another field changed the checkbox initial selection',
    );
    const valueEditors = await page.evaluate(
      `${layoutExpression}.filter(x=>x.name===${JSON.stringify(valueControl)})`,
    );
    assert(
      valueEditors.length === 1 &&
        valueEditors[0].type === 'TextBox' &&
        valueEditors[0].text === 'Reviewed initial value',
      `Native signing field must have one correct initial-value editor: ${JSON.stringify(valueEditors)}`,
    );
    assert(
      documentIdentity(await state()) === nativeIdentity,
      'Local signing preparation changed the PDF document',
    );
    console.log(
      'ok  native signing field values survive editor creation, typing, field switches and rerender without provider traffic',
    );
  } finally {
    await page.evaluate('globalThis.__restoreSigningUiFixture?.()');
    await closePanel();
  }
  assert(!(await state()).signing.connected, 'Signing fixture left a simulated account connected');
  assert(
    ![...requests.values()].some((url) => /https:\/\/[^/]*docusign\.(net|com)\//i.test(url)),
    'UI verification unexpectedly contacted DocuSign',
  );
  await writeFile('tmp/responsive-layout.json', `${JSON.stringify(viewportReport, null, 2)}\n`);
  console.log(
    'ok  native Edit PDF, Forms and E-sign task panels fit phone, landscape and desktop without provider traffic',
  );

  failures.push(...page.errors);
  assert(!failures.length, failures.join('\n'));
  console.log(`Pdf Studio browser workflow passed (${page.requests.length} requests)`);
} catch (error) {
  if (page) {
    console.error(await page.evaluate(stateExpression).catch(() => null));
    console.error(await page.evaluate(workspaceExpression).catch(() => null));
    for (const line of page.log.slice(-25)) console.error(line);
    await page.screenshot('tmp/browser-failure.png').catch(() => {});
    await writeFile(
      'tmp/browser-failure-layout.json',
      JSON.stringify(
        {
          workspace: await page.evaluate(workspaceExpression).catch(() => null),
          elements: await page.evaluate(layoutExpression).catch(() => []),
          completedViewports: viewportReport,
        },
        null,
        2,
      ),
    ).catch(() => {});
  }
  throw error;
} finally {
  if (page) await page.close();
  await rm(downloads, { recursive: true, force: true });
  await rm(inputFiles, { recursive: true, force: true });
}
