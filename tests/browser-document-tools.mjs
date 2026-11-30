#!/usr/bin/env node
// Native FerroUI controls, real pointer/touch/keyboard input and independent PDF
// readback. Inputs and downloads live in an isolated test browser profile.
import { mkdtemp, mkdir, writeFile, readFile, readdir, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { PDFDocument, StandardFonts } from 'pdf-lib';
import { unzipSync, strFromU8 } from 'fflate';
import { open, sleep, assert } from '../FerroUI/scripts/browser/harness.mjs';
const stateExpression = 'JSON.parse(globalThis.pdfStudio.studioState())';
const layoutExpression = 'JSON.parse(globalThis.pdfStudio.studioLayout())';
const workspaceExpression = 'JSON.parse(globalThis.pdfStudio.studioWorkspaceState())';
const temporary = await mkdtemp(join(tmpdir(), 'pdf-studio-tools-'));
const downloads = join(temporary, 'downloads');
await mkdir(downloads);
const report = { stages: [] };
let page, chooser;
const consumedDownloads = new Set();
const state = () => page.evaluate(stateExpression);
async function settled(predicate = 'true') {
  await page.waitFor(
    `(()=>{const s=${stateExpression};return !s.busy&&(s.error||(${predicate}));})()`,
    90000,
  );
  const snapshot = await state();
  assert(!snapshot.error, `Application error: ${snapshot.error}`);
  return snapshot;
}
function rectExpression(name) {
  return `(()=>{const r=${layoutExpression}.find(x=>x.name===${JSON.stringify(name)}&&x.width>0&&x.height>0);return r?{...r,height:r.type==='Expander'?Math.min(r.height,44):r.height}:null;})()`;
}
async function rect(name) {
  let previous;
  const end = Date.now() + 20000;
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
  assert(r.width >= 44 && r.height >= 44, `${name} is smaller than a 44-pixel target`);
  if (touch) {
    await page.send('Input.dispatchTouchEvent', {
      type: 'touchStart',
      touchPoints: [{ x: r.x + r.width / 2, y: r.y + r.height / 2 }],
    });
    await page.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
    await sleep(150);
  } else await page.click(r.x + r.width / 2, r.y + r.height / 2);
}
async function scrollTo(name, owner = 'inspector-scroll', touch = false) {
  let previous,
    pixelsPerWheelPixel = 1,
    maxStep = 300;
  for (let i = 0; i < 40; i++) {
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
      Math.min(maxStep, Math.max(touch ? 8 : 0.5, Math.abs(p.delta) / pixelsPerWheelPixel));
    previous = { itemY: p.itemY, delta: p.delta, wheel };
    if (touch) {
      const viewport = await page.evaluate('({height:innerHeight})');
      const travel =
        Math.sign(wheel) *
        Math.min(
          Math.abs(wheel),
          180,
          Math.max(0, Math.min(p.y - 24, viewport.height - p.y - 24) * 2),
        );
      assert(Math.abs(travel) >= 1, `${owner} has no safe touch gesture region`);
      previous.wheel = travel;
      await page.send('Input.dispatchTouchEvent', {
        type: 'touchStart',
        touchPoints: [{ x: p.x, y: p.y + travel / 2 }],
      });
      for (let step = 1; step <= 10; step++) {
        await page.send('Input.dispatchTouchEvent', {
          type: 'touchMove',
          touchPoints: [{ x: p.x, y: p.y + travel / 2 - (travel * step) / 10 }],
        });
        await sleep(20);
      }
      await page.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
      await sleep(180);
    } else await page.wheel(p.x, p.y, 0, wheel);
  }
  throw new Error(`${name} cannot be reached by native scrolling`);
}
async function action(name, touch = false) {
  await scrollTo(name, 'inspector-scroll', touch);
  await activate(name, touch);
}
async function input(name, value, touch = false) {
  await action(name, touch);
  await page.press('a', ['ctrl']);
  await page.type(value);
}
async function choice(name, index) {
  await action(name);
  await page.press('Home');
  for (let i = 0; i < index; i++) await page.press('ArrowDown');
  await page.press('Enter');
}
async function expand(name, target) {
  if (
    await page.evaluate(
      `${layoutExpression}.some(x=>x.name===${JSON.stringify(target)}&&x.width>0&&x.height>0)`,
    )
  )
    return;
  await action(name);
  await page.waitFor(
    `${layoutExpression}.some(x=>x.name===${JSON.stringify(target)}&&x.width>0&&x.height>0)`,
    20000,
  );
}
async function tool(search, card, pane, touch = false) {
  const workspace = await page.evaluate(workspaceExpression);
  if (workspace.phone && !workspace.navigationOpen) {
    await activate('toggle-navigation', touch);
    await page.waitFor(`${workspaceExpression}.navigationOverlayOpen`, 15000);
  }
  await activate('nav-tools', touch);
  await page.waitFor(`${workspaceExpression}.destination==='tools'`, 15000);
  await scrollTo('tools-search', 'tools-scroll', touch);
  await activate('tools-search', touch);
  await page.press('a', ['ctrl']);
  await page.type(search);
  await page.waitFor(
    `${layoutExpression}.some(x=>x.name===${JSON.stringify(card)}&&x.width>0&&x.height>0)`,
    15000,
  );
  await scrollTo(card, 'tools-scroll', touch);
  await activate(card, touch);
  await page.waitFor(
    `${workspaceExpression}.panel===${JSON.stringify(pane)}&&${workspaceExpression}.panelVisible`,
    20000,
  );
  return settled('s.documentTools.loaded');
}
async function pickFile(control, file) {
  chooser = null;
  await page.send('Page.setInterceptFileChooserDialog', { enabled: true });
  try {
    await activate(control);
    const end = Date.now() + 15000;
    while (!chooser && Date.now() < end) await sleep(50);
    assert(chooser?.backendNodeId, `${control} did not open a file chooser`);
    await page.send('DOM.setFileInputFiles', {
      backendNodeId: chooser.backendNodeId,
      files: [file],
    });
  } finally {
    await page.send('Page.setInterceptFileChooserDialog', { enabled: false });
  }
}
async function downloaded(extension) {
  const end = Date.now() + 90000;
  while (Date.now() < end) {
    const files = (await readdir(downloads)).filter(
      (file) => file.endsWith(extension) && !consumedDownloads.has(file),
    );
    if (files.length) {
      const file = files[0];
      const bytes = await readFile(join(downloads, file));
      if (bytes.length) {
        consumedDownloads.add(file);
        return bytes;
      }
    }
    await sleep(100);
  }
  throw new Error(`No new ${extension} file downloaded`);
}
async function capture(name) {
  await sleep(700);
  const image = await page.screenshot(`tmp/tools-${name}-editor.png`);
  report.stages.push({
    name,
    viewport: [image.width, image.height],
    workspace: await page.evaluate(workspaceExpression),
  });
}
try {
  const pdf = await PDFDocument.create();
  const font = await pdf.embedFont(StandardFonts.Helvetica);
  const first = pdf.addPage([420, 600]);
  first.drawText('Original invoice', { x: 30, y: 550, size: 18, font });
  for (const [text, x, y] of [
    ['Item', 30, 490],
    ['Amount', 230, 490],
    ['Service', 30, 465],
    ['120', 230, 465],
  ])
    first.drawText(text, { x, y, size: 12, font });
  for (const [name, value, y] of [
    ['price', '12', 380],
    ['quantity', '3', 330],
    ['total', '0', 280],
  ]) {
    const field = pdf.getForm().createTextField(name);
    field.setText(value);
    field.addToPage(first, { x: 30, y, width: 180, height: 25 });
  }
  pdf.addPage([420, 600]).drawText('Second source page', { x: 30, y: 550, size: 18, font });
  const source = join(temporary, 'Document-tools.pdf');
  await writeFile(source, await pdf.save());
  const attachment = join(temporary, 'evidence.txt');
  await writeFile(attachment, 'Retained attachment evidence');
  page = await open(process.argv[2] || 'dist', { width: 1280, height: 900, navigate: false });
  page.on('Page.fileChooserOpened', (value) => {
    chooser = value;
  });
  await page.browserSend('Browser.setDownloadBehavior', {
    behavior: 'allow',
    downloadPath: downloads,
  });
  await page.navigate();
  await page.waitFor(
    `globalThis.pdfStudioHost&&globalThis.pdfStudio?.studioLayout&&${stateExpression}.projectLibrary.available`,
    180000,
  );
  await page.waitFor(
    `(()=>{const s=document.querySelector('.ferroui-splash');return !s||(s.classList.contains('splash-close')&&getComputedStyle(s).display==='none');})()`,
    60000,
  );
  await pickFile('empty-import', source);
  await settled('s.pages.length===2');
  console.log('ok  native file import opened the original two-page PDF');

  await tool('Layers', 'tool-layers', 'layers');
  await input('doc-layerName', 'Review overlay');
  await action('layer-create-apply');
  await settled('s.documentTools.loaded&&s.documentTools.data.layers.layers.length===1');
  await capture('layers-desktop');
  console.log('ok  native layer creation enters the document source revision');

  await tool('Accessibility', 'tool-accessibility', 'accessibility');
  await action('tag-current-page');
  await settled('s.documentTools.loaded&&s.documentTools.data.accessibility.tagged');
  await capture('tags-desktop');
  console.log('ok  native automatic tagging preserves the editable document');

  await tool('Print', 'tool-production', 'production');
  await action('doc-preflight');
  await settled('!!s.documentTools.preflight');
  assert(
    (await state()).documentTools.preflight.certification === false,
    'Prerequisite checks must not claim certification',
  );
  await capture('production-desktop');

  await tool('Find', 'tool-find', 'find-text');
  await input('doc-searchText', 'Original');
  await action('doc-search');
  await settled('s.documentTools.search?.matches.length===1');
  await expand('text-section-replace-matching-text', 'doc-searchReplacement');
  await input('doc-searchReplacement', 'Updated');
  const beforeReplace = (await state()).documentTools.sourceId;
  await action('doc-search-replace-0');
  await settled(
    `s.documentTools.loaded&&s.documentTools.sourceId!==${JSON.stringify(beforeReplace)}`,
  );
  console.log('ok  native search and replacement commit one new source revision');

  await tool('Forms', 'tool-forms', 'forms');
  await settled('s.pdfEditing.loaded');
  const fieldIndex = (await state()).pdfEditing.info.fields.findIndex(
    (field) => field.name === 'total',
  );
  assert(fieldIndex >= 0, 'Total form field is missing');
  await choice('pdf-form-field', fieldIndex);
  await settled("s.documentTools.draft.formField==='total'");
  await expand('doc-section-field-calculation', 'doc-formCalculationKind');
  await choice('doc-formCalculationKind', 5);
  await input('doc-formExpression', '[price] * [quantity]');
  await action('doc-form-calculation');
  await settled(
    "s.pdfEditing.loaded&&s.pdfEditing.info.fields.some(f=>f.name==='total'&&f.value.value==='36.00')",
  );
  await capture('forms-desktop');
  console.log('ok  native form expression compiles and updates the saved field appearance');

  await tool('Office', 'tool-convert', 'convert');
  await action('doc-office-preview');
  await settled('!!s.documentTools.officePreview');
  assert(
    (await state()).documentTools.officePreview.tables.length > 0,
    'Authored table was not proposed',
  );
  await action('doc-office-table-0');
  await action('doc-office-export');
  await settled('!!s.documentTools.officeReport');
  const docx = unzipSync(await downloaded('.docx'));
  const word = strFromU8(docx['word/document.xml']);
  assert(word.includes('Updated'), 'DOCX did not retain edited text');
  assert(word.includes('<w:tbl>'), 'Reviewed table was not exported as an editable Word table');
  await choice('doc-officeFormat', 1);
  await action('doc-office-export');
  await settled('s.documentTools.officeReport?.format==="xlsx"');
  const xlsx = unzipSync(await downloaded('.xlsx'));
  assert(
    Object.keys(xlsx).some((key) => key.startsWith('xl/worksheets/')),
    'XLSX contains no worksheet',
  );
  assert(
    Object.entries(xlsx)
      .filter(([name]) => name.startsWith('xl/worksheets/'))
      .some(([, bytes]) => strFromU8(bytes).includes('Service')),
    'XLSX did not preserve reviewed cell text',
  );
  await choice('doc-officeFormat', 2);
  await action('doc-office-export');
  await settled('s.documentTools.officeReport?.format==="pptx"');
  const pptx = unzipSync(await downloaded('.pptx'));
  assert(
    Object.entries(pptx).some(
      ([name, bytes]) =>
        /^ppt\/slides\/slide\d+\.xml$/.test(name) && strFromU8(bytes).includes('<a:tbl>'),
    ),
    'PPTX did not contain an editable reviewed table',
  );
  await capture('conversion-desktop');
  console.log(
    'ok  reviewed tables and editable Office exports are available through native controls',
  );

  await tool('Attachments', 'tool-attachments', 'attachments');
  await scrollTo('doc-attachment-add');
  await pickFile('doc-attachment-add', attachment);
  await settled('s.documentTools.loaded&&s.documentTools.data.production.attachments.length===1');
  const file = (await state()).documentTools.data.production.attachments[0];
  await action(`doc-attachment-get-${file.id}`);
  assert(
    (await downloaded('.txt')).toString() === 'Retained attachment evidence',
    'Attachment download changed its bytes',
  );

  await tool('Compare', 'tool-compare-pdf', 'compare-pdf');
  await scrollTo('doc-compare-open');
  await pickFile('doc-compare-open', source);
  await settled('!!s.documentTools.comparison');
  assert(
    (await state()).documentTools.comparison.changes.length > 0,
    'Comparison missed native edits',
  );
  await capture('comparison-desktop');

  await tool('Protect', 'tool-protect', 'protect');
  await input('doc-password-open', 'reader-test-secret');
  await input('doc-password-owner', 'owner-test-secret');
  const exposed = await page.evaluate(
    `JSON.stringify({state:${stateExpression},layout:${layoutExpression},host:globalThis.pdfStudioHost.snapshot()})`,
  );
  assert(
    !exposed.includes('reader-test-secret') && !exposed.includes('owner-test-secret'),
    'Password escaped through diagnostic state',
  );
  await action('doc-protect');
  await settled('s.documentTools.secretEpoch>0');
  const encrypted = new Uint8Array(await downloaded('-protected.pdf'));
  const pdfjs = await import('pdfjs-dist/legacy/build/pdf.mjs');
  const loading = pdfjs.getDocument({
    data: encrypted,
    password: 'reader-test-secret',
    isEvalSupported: false,
  });
  try {
    const opened = await loading.promise;
    assert(opened.numPages === 2, 'Protected PDF page count changed');
    const text = (await (await opened.getPage(1)).getTextContent()).items
      .map((item) => item.str || '')
      .join(' ');
    assert(text.includes('Updated'), 'Protected output lost native text edits');
  } finally {
    await loading.destroy();
  }
  await capture('protection-desktop');
  console.log('ok  passwords remain private and independent PDF.js reopens the encrypted output');

  // The native catalog is useful before connecting an account. Observe and block
  // provider traffic so this reachability gate cannot call a real signing service.
  const serviceRequests = [];
  await page.send('Network.enable');
  await page.send('Network.setBlockedURLs', {
    urls: [
      'https://*.docusign.com/*',
      'https://*.docusign.net/*',
      'https://docusign.com/*',
      'https://docusign.net/*',
    ],
  });
  page.on('Network.requestWillBeSent', ({ request }) => {
    if (/(^|\.)docusign\.(com|net)$/i.test(new URL(request.url).hostname))
      serviceRequests.push({ method: request.method, url: request.url });
  });
  await tool('E-sign', 'tool-sign', 'sign');
  assert(!(await state()).signing.connected, 'The isolated signing account must be disconnected');
  await expand('signing-service-tools', 'signing-ops-search');
  await input('signing-ops-search', 'Envelopes_GetEnvelope');
  await settled(
    "s.signing.operations.draft.search==='Envelopes_GetEnvelope'&&s.signing.operations.operations.some(o=>o.id==='Envelopes_GetEnvelope')",
  );
  await action('signing-ops-operation-Envelopes_GetEnvelope');
  let serviceState = (await settled("s.signing.operations.selected?.id==='Envelopes_GetEnvelope'"))
    .signing.operations;
  assert(serviceState.catalogCount === 414, 'The complete pinned service catalog is missing');
  assert(
    serviceState.selected.method === 'GET' &&
      serviceState.selected.path === '/v2.1/accounts/{accountId}/envelopes/{envelopeId}',
    'The selected operation does not retain its declared method and route',
  );
  assert(
    serviceState.selected.parameters.some(
      (parameter) =>
        parameter.name === 'envelopeId' && parameter.in === 'path' && parameter.required,
    ),
    'The selected operation has lost its required envelope parameter',
  );
  await input('signing-ops-path-envelopeId', 'offline-envelope');
  await expand('signing-ops-query', 'signing-ops-query-include');
  await input('signing-ops-query-include', 'recipients,tabs');
  serviceState = (
    await settled(
      "s.signing.operations.draft.path.envelopeId==='offline-envelope'&&s.signing.operations.draft.query.include==='recipients,tabs'",
    )
  ).signing.operations;
  const serviceLayout = await page.evaluate(layoutExpression);
  assert(
    serviceLayout.some(
      (element) => element.text === 'GET /v2.1/accounts/{accountId}/envelopes/{envelopeId}',
    ),
    'The native operation detail does not show its method and declared route',
  );
  assert(
    !serviceLayout.some((element) => element.name === 'signing-ops-path-accountId'),
    'The account identity must not be editable in the operation draft',
  );
  assert(
    !serviceState.connected &&
      !serviceState.busy &&
      !serviceState.preview &&
      !serviceState.result &&
      !serviceLayout.some((element) => element.name === 'signing-ops-execute'),
    'Disconnected catalog browsing exposed an executable or completed request',
  );
  await scrollTo('signing-ops-path-envelopeId');
  await capture('docusign-catalog-desktop');
  assert(serviceRequests.length === 0, 'Catalog browsing attempted a real DocuSign request');
  await page.send('Network.setBlockedURLs', { urls: [] });
  console.log(
    'ok  native DocuSign catalog and declared parameters are reachable without an account or request',
  );

  await page.send('Emulation.setDeviceMetricsOverride', {
    width: 390,
    height: 844,
    deviceScaleFactor: 1,
    mobile: true,
  });
  await page.send('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 5 });
  await page.waitFor(`${workspaceExpression}.phone`, 20000);
  for (const [search, card, pane, control] of [
    ['Layers', 'tool-layers', 'layers', 'layer-create'],
    ['Accessibility', 'tool-accessibility', 'accessibility', 'tag-automatic'],
    ['Print', 'tool-production', 'production', 'doc-preflight'],
    ['Office', 'tool-convert', 'convert', 'doc-office-preview'],
    ['Attachments', 'tool-attachments', 'attachments', 'doc-attachment-add'],
    ['Protect', 'tool-protect', 'protect', 'doc-password-owner'],
    ['Stories', 'tool-stories', 'text-stories', 'doc-story-preview'],
  ]) {
    await tool(search, card, pane, true);
    await scrollTo(control, 'inspector-scroll', true);
    const target = await rect(control);
    assert(
      target.x >= 0 && target.x + target.width <= 390.5,
      `${pane} overflows the phone viewport`,
    );
    await capture(`${pane}-phone`);
    await activate('close-inspector', true);
    await page.waitFor(`!${workspaceExpression}.panelVisible`, 15000);
  }
  console.log('ok  all new task drawers remain scrollable, reachable and dismissible at 390px');
  await writeFile('tmp/document-tools.json', JSON.stringify(report, null, 2));
} catch (error) {
  if (page) {
    await page.screenshot('tmp/document-tools-failure.png').catch(() => {});
    await writeFile(
      'tmp/document-tools-failure.json',
      JSON.stringify(
        {
          report,
          state: await state().catch(() => null),
          layout: await page.evaluate(layoutExpression).catch(() => null),
        },
        null,
        2,
      ),
    );
  }
  throw error;
} finally {
  if (page) await page.close();
  await rm(temporary, { recursive: true, force: true });
}
