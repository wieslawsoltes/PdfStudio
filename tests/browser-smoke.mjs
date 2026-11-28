#!/usr/bin/env node
// Real FerroUI pointer input and actual exported PDF, using the pinned framework harness.
// The browser profile and downloaded documents are isolated from the user's browser.
import { mkdtemp, readdir, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { PDFDocument } from 'pdf-lib';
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

  await settled('s.pages.length===0');
  const empty = await page.screenshot();
  assert(colours(empty) > 40, 'The application did not paint a usable interface');
  console.log('ok  FerroUI editor loads and paints');

  await click('sample');
  const imported = await settled('s.pages.length===1 && !!s.selectedId');
  assert(
    imported.pages[0].width === 1100 && imported.pages[0].height === 850,
    'Unexpected sample image dimensions',
  );
  console.log('ok  sample photo imports through the visible editor');

  await click('auto-crop');
  const detected = await settled("s.tool==='crop' && Array.isArray(s.crop)");
  assert(
    detected.crop.length === 4 &&
      detected.crop.some(([x, y]) => x > 0.05 && x < 0.95 && y > 0.05 && y < 0.95),
    'Document detection did not find interior corners',
  );
  await click('crop-apply');
  await settled("s.tool==='select' && !s.crop");
  await click('preset-auto');
  await settled("s.adjustments.preset==='auto'");
  console.log('ok  Wasm edge detection, perspective crop, and document processing');

  await click('duplicate');
  await settled('s.pages.length===2');
  await click('undo');
  await settled('s.pages.length===1 && s.canRedo');
  await click('redo');
  await settled('s.pages.length===2');
  await click('compare');
  await settled('s.compareOriginal');
  await click('compare');
  await settled('!s.compareOriginal');
  console.log('ok  page duplication, undo/redo, and original comparison');

  await click('export');
  let exported;
  const deadline = Date.now() + 90_000;
  while (Date.now() < deadline) {
    const names = await readdir(downloads);
    exported = names.find((name) => name.toLowerCase().endsWith('.pdf'));
    if (exported && !names.some((name) => name.endsWith('.crdownload'))) break;
    await sleep(150);
  }
  assert(exported, 'The editor did not download a PDF');
  const pdf = await PDFDocument.load(await readFile(join(downloads, exported)));
  assert(pdf.getPageCount() === 2, 'The actual downloaded PDF has the wrong page count');
  for (const page of pdf.getPages())
    assert(page.getWidth() > 100 && page.getHeight() > 100, 'Exported page has invalid dimensions');
  await settled();
  console.log('ok  actual PDF download parses independently and contains both pages');

  await page.resize(390, 844);
  await click('toggle-inspector');
  await page.waitFor(`${layoutExpression}.some(x=>x.name==='close-inspector')`, 15_000);
  await click('panel-export');
  await click('close-inspector');
  await click('toggle-pages');
  await page.waitFor(`${layoutExpression}.some(x=>x.name==='select-all')`, 15_000);
  await click('toggle-pages');
  assert(colours(await page.screenshot()) > 40, 'Mobile workspace did not paint');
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
