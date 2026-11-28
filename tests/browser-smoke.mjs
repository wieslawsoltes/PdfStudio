#!/usr/bin/env node
// Real FerroUI pointer input and actual exported PDF, using the pinned framework harness.
// The browser profile and downloaded documents are isolated from the user's browser.
import { mkdtemp, readdir, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { PDFDocument, PDFName, PDFDict } from 'pdf-lib';
import { open, sleep, assert, colours } from '../FerroUI/scripts/browser/harness.mjs';

const site = process.argv[2] || 'dist';
const downloads = await mkdtemp(join(tmpdir(), 'pdf-studio-exports-'));
let page;
const stateExpression = 'JSON.parse(globalThis.pdfStudio.studioState())';
const layoutExpression = 'JSON.parse(globalThis.pdfStudio.studioLayout())';
const failures = [];
const requests = new Map();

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
  async function settled(predicate = 'true', timeout = 60_000) {
    await page.waitFor(
      `(()=>{const s=${stateExpression};return !s.busy && (${predicate});})()`,
      timeout,
    );
    const snapshot = await state();
    assert(!snapshot.error, `Application error: ${snapshot.error}`);
    return snapshot;
  }
  async function click(name) {
    await page.waitFor(
      `${layoutExpression}.some(x=>x.name===${JSON.stringify(name)} && x.width>0 && x.height>0)`,
      15_000,
    );
    const rect = await page.evaluate(
      `(()=>{const r=${layoutExpression}.find(x=>x.name===${JSON.stringify(name)} && x.x>=0 && x.y>=0 && x.x+x.width/2<innerWidth && x.y+x.height/2<innerHeight);return r||null;})()`,
    );
    assert(rect, `Control ${name} is not reachable in the viewport`);
    await page.click(rect.x + rect.width / 2, rect.y + rect.height / 2);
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
  async function scrollInspectorTo(name) {
    for (let attempt = 0; attempt < 10; attempt++) {
      const position = await page.evaluate(
        `(()=>{const elements=${layoutExpression};const tab=elements.find(x=>x.name==='panel-export');const target=elements.find(x=>x.name===${JSON.stringify(name)});if(!tab||!target)return null;const top=tab.y+tab.height+16,bottom=innerHeight-42;return {ready:target.y>=top&&target.y+target.height<=bottom,x:tab.x+tab.width/2,y:(top+bottom)/2,delta:target.y<top?-400:400};})()`,
      );
      assert(position, `Inspector control ${name} was not found`);
      if (position.ready) return;
      await page.wheel(position.x, position.y, 0, position.delta);
    }
    throw new Error(`Inspector control ${name} was not reachable by scrolling`);
  }
  async function imageRect() {
    await page.waitFor(
      'globalThis.pdfStudio?.studioImageBounds && JSON.parse(globalThis.pdfStudio.studioImageBounds())?.width>100',
      15_000,
    );
    return page.evaluate('JSON.parse(globalThis.pdfStudio.studioImageBounds())');
  }
  async function scrollFilesTo(name) {
    for (let attempt = 0; attempt < 12; attempt++) {
      const target = await page.evaluate(
        `(()=>{const r=${layoutExpression}.find(x=>x.name===${JSON.stringify(name)} && x.width>0);if(!r)return null;return {ready:r.y>=160 && r.y+r.height<innerHeight-36,delta:r.y<160?-400:400,x:innerWidth*0.65,y:innerHeight*0.65};})()`,
      );
      assert(target, `Files control ${name} was not found`);
      if (target.ready) return;
      await page.wheel(target.x, target.y, 0, target.delta);
    }
    throw new Error(`Files control ${name} was not reachable by scrolling`);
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
  const emptyExport = await accessibleState('export', true);
  assert(
    (await accessibleState('document-title', false)).label === 'Document title',
    'Document title textbox has no accessible label',
  );
  const empty = await page.screenshot();
  assert(colours(empty) > 40, 'The application did not paint a usable interface');
  console.log('ok  FerroUI editor loads and paints');

  await click('sample');
  const imported = await settled('s.pages.length===1 && !!s.selectedId');
  assert(
    imported.pages[0].width === 1100 && imported.pages[0].height === 850,
    'Unexpected sample image dimensions',
  );
  const loadedExport = await accessibleState('export', false);
  assert(loadedExport.id === emptyExport.id, 'Import recreated the Export accessibility element');
  await accessibleState('auto-crop', false);
  assert(
    (await accessibleState('adjust-brightness', false)).label === 'Brightness',
    'Image adjustment slider has no accessible label',
  );
  const thumbnail = await accessibleState(`page-${imported.selectedId}`, false);
  assert(
    thumbnail.label?.startsWith('Page 1: ') && thumbnail.label.includes(imported.pages[0].name),
    `The page thumbnail has an unhelpful accessible name: ${thumbnail.label}`,
  );
  console.log('ok  empty-to-loaded accessibility state and page names');
  console.log('ok  sample photo imports through the visible editor');
  await click('workspace-mode');
  await settled("s.workspaceMode==='advanced'");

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

  await click('duplicate');
  await settled('s.pages.length===2');
  await click('undo');
  await settled('s.pages.length===1 && s.canRedo');
  await click('redo');
  await settled('s.pages.length===2');
  await accessibleState('compare', false);
  await page.evaluate(`document.querySelector('[data-ferroui-name="compare"]').click()`);
  await settled('s.compareOriginal');
  await click('compare');
  await settled('!s.compareOriginal');
  console.log('ok  page duplication, undo/redo, and original comparison');

  await click('panel-annotate');
  await scrollInspectorTo('tool-rectangle');
  await click('tool-rectangle');
  await settled("s.tool==='rectangle'");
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
  await click('tool-note');
  const noteRect = await imageRect();
  await page.click(noteRect.x + noteRect.width * 0.7, noteRect.y + noteRect.height * 0.65);
  const reviewed = await settled("s.annotations.some(a=>a.kind==='note')"),
    note = reviewed.annotations.find((a) => a.kind === 'note');
  await click('panel-comments');
  await scrollInspectorTo('comment-reply');
  await click('comment-reply');
  await page.type('Reviewed in browser.');
  await scrollInspectorTo('comment-post-reply');
  await click('comment-post-reply');
  await settled(
    `s.comments.find(a=>a.id==='${note.id}').replies.some(r=>r.contents==='Reviewed in browser.')`,
  );
  await scrollInspectorTo('comment-resolve');
  await click('comment-resolve');
  await settled(`s.comments.find(a=>a.id==='${note.id}').resolved`);
  await page.screenshot('tmp/review-editor.png');
  await scrollInspectorTo('comments-export');
  await click('comments-export');
  const commentsFile = await waitForDownload('.xfdf');
  const commentsXml = await readFile(join(downloads, commentsFile), 'utf8');
  assert(
    commentsXml.includes('Reviewed in browser.') && commentsXml.includes(note.id),
    'XFDF download lost comment identity or reply text',
  );
  await click('panel-adjust');
  console.log(
    'ok  pointer-created annotations, reversible movement, threaded review and XFDF download',
  );

  // Hold the real font request so the actual export remains busy long enough to
  // observe its semantic state. No application state or processing result is mocked.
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
    assert(busyExport.id === loadedExport.id, 'Busy state recreated the accessibility element');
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
  assert(idleExport.id === loadedExport.id, 'Idle state recreated the accessibility element');
  await accessibleState('auto-crop', false);
  console.log('ok  busy-to-idle accessibility state without replacing semantic controls');
  console.log('ok  actual PDF download parses independently and contains both pages');

  const beforeProject = await state();
  await click('panel-export');
  await scrollInspectorTo('save-project');
  await click('save-project');
  const projectFile = await waitForDownload('.pdfstudio');
  await settled();
  await click('new-document');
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

  await click('nav-files');
  await page.waitFor(
    `${layoutExpression}.some(x=>x.name==='storage-save-project' && x.width>0)`,
    15_000,
  );
  await scrollFilesTo('storage-save-project');
  await click('storage-save-project');
  const savedWorkspace = await settled(
      "s.storage.items.some(item=>item.name.endsWith('.pdfstudio'))",
    ),
    workspaceItem = savedWorkspace.storage.items.find((item) => item.name.endsWith('.pdfstudio'));
  await click('new-document');
  await settled('s.pages.length===0');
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

  await page.resize(390, 844);
  // The Export tab opened the inspector during the project roundtrip. Its open
  // state persists across resizing, so close it visibly before testing Tools.
  await page.waitFor(`${layoutExpression}.some(x=>x.name==='close-inspector')`, 15_000);
  await click('close-inspector');
  await page.waitFor(`!${layoutExpression}.some(x=>x.name==='close-inspector')`, 15_000);
  await click('toggle-inspector');
  await page.waitFor(`${layoutExpression}.some(x=>x.name==='close-inspector')`, 15_000);
  await click('panel-export');
  await click('close-inspector');
  await click('toggle-pages');
  await page.waitFor(`${layoutExpression}.some(x=>x.name==='select-all')`, 15_000);
  await click('toggle-pages');
  assert(colours(await page.screenshot()) > 40, 'Mobile workspace did not paint');
  await page.screenshot('tmp/mobile-editor.png');
  console.log('ok  390-pixel mobile inspector and page panes are reachable');

  failures.push(...page.errors);
  assert(!failures.length, failures.join('\n'));
  console.log(`Pdf Studio browser workflow passed (${page.requests.length} requests)`);
} catch (error) {
  if (page) {
    console.error(await page.evaluate(stateExpression).catch(() => null));
    for (const line of page.log.slice(-25)) console.error(line);
    await page.screenshot('tmp/browser-failure.png').catch(() => {});
  }
  throw error;
} finally {
  if (page) await page.close();
  await rm(downloads, { recursive: true, force: true });
}
