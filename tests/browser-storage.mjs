#!/usr/bin/env node
// Native FerroUI storage controls in an isolated Chromium profile. The picker
// simulation returns real OPFS handles; this does not test an OS consent dialog
// or a cloud account. IndexedDB serialization and reload use real browser APIs.
import { mkdir, writeFile } from 'node:fs/promises';
import { open, sleep, assert, colours } from '../FerroUI/scripts/browser/harness.mjs';

const site = process.argv[2] || 'dist';
const stateExpression = 'JSON.parse(globalThis.pdfStudio.studioState())';
const layoutExpression = 'JSON.parse(globalThis.pdfStudio.studioLayout())';
const workspaceExpression = 'JSON.parse(globalThis.pdfStudio.studioWorkspaceState())';
const fixtureName = 'pdf-studio-storage-browser-fixture';
const restoredFileName = 'restored-folder-file.txt';
const restoredContents =
  'A real OPFS file reached through the remembered IndexedDB directory handle.';
const report = {
  passed: false,
  fixture: {
    browser: 'Isolated temporary Chromium profile, removed after the test',
    configuration:
      'Only the storage-config.json response is replaced with an empty version 1 configuration',
    picker:
      'Simulated showDirectoryPicker/showOpenFilePicker return real, origin-private filesystem handles',
    permissions:
      'OPFS permission grants only; no OS consent dialog, cloud login, or user filesystem access',
    persistence: 'Real browser IndexedDB structured-clone storage and a full page reload',
  },
  stages: [],
};
const failures = [];
const requests = new Map();
let page;
let failure;

// Install before navigation, including on reload. Future public deployment IDs
// must not change this fixture's deliberately unconfigured sign-in state.
const initScript = `(() => {
  const fixture = globalThis.__storageAccessFixture = {
    configRequests: 0, directoryPickerCalls: [], filePickerCalls: [], popupCalls: 0
  };
  const originalFetch = globalThis.fetch.bind(globalThis);
  globalThis.fetch = (input, options) => {
    const url = new URL(typeof input === 'string' || input instanceof URL ? input : input.url, location.href);
    if (url.origin === location.origin && url.pathname.endsWith('/storage-config.json')) {
      fixture.configRequests++;
      return Promise.resolve(new Response(JSON.stringify({version: 1, providers: {}}), {
        status: 200, headers: {'content-type': 'application/json'}
      }));
    }
    return originalFetch(input, options);
  };
  let directory;
  fixture.directory = () => directory ||= navigator.storage.getDirectory()
    .then(root => root.getDirectoryHandle(${JSON.stringify(fixtureName)}, {create: true}));
  fixture.file = async () => {
    const handle = await (await fixture.directory()).getFileHandle('system-files-fixture.txt', {create: true});
    const writer = await handle.createWritable();
    await writer.write('System Files fixture: the editor only lists this file.');
    await writer.close();
    return handle;
  };
  globalThis.showDirectoryPicker = async options => {
    fixture.directoryPickerCalls.push({options, userActivation: navigator.userActivation.isActive});
    return fixture.directory();
  };
  globalThis.showOpenFilePicker = async options => {
    fixture.filePickerCalls.push({options, userActivation: navigator.userActivation.isActive});
    return [await fixture.file()];
  };
  globalThis.showSaveFilePicker = async () => { throw new Error('Unexpected save picker in storage test'); };
  globalThis.open = () => {
    fixture.popupCalls++;
    throw new Error('Unexpected authentication popup in unconfigured storage test');
  };
})();`;

async function ready() {
  await page.waitFor(
    `globalThis.pdfStudioHost && globalThis.pdfStudio?.studioLayout && ${layoutExpression}.some(x=>['nav-files','toggle-navigation'].includes(x.name))`,
    120_000,
  );
  await page.waitFor(
    `(()=>{const splash=document.querySelector('.ferroui-splash');return !splash || (splash.classList.contains('splash-close') && getComputedStyle(splash).display==='none');})()`,
    30_000,
  );
  // The native default snapshot is already idle. Require the host's real
  // IndexedDB-backed services before exercising the first Files navigation.
  await settled(
    "s.storage.providers.length > 0 && s.storage.providers.some(provider=>provider.id==='workspace'&&provider.connected) && s.projectLibrary?.available === true",
  );
  assert(
    await page.evaluate('globalThis.__storageAccessFixture.configRequests > 0'),
    'Deployment configuration fixture was not read',
  );
}

async function settled(predicate = 'true') {
  await page.waitFor(
    `(()=>{const s=${stateExpression};return !s.busy && !s.storage.busy && (${predicate});})()`,
    20_000,
  );
  const state = await page.evaluate(stateExpression);
  assert(!state.error, `Application error: ${state.error}`);
  assert(!state.storage.error, `Storage error: ${state.storage.error}`);
  return state;
}

function boundsExpression(name) {
  return `${layoutExpression}.find(x=>x.name===${JSON.stringify(name)}&&x.width>0&&x.height>0&&x.x>=-1&&x.y>=-1&&x.x+x.width<=innerWidth+1&&x.y+x.height<=innerHeight+1)||null`;
}

async function bounds(name) {
  const expression = boundsExpression(name);
  await page.waitFor(expression, 15_000);
  return page.evaluate(expression);
}

async function activationBounds(name) {
  // Arrangement can precede the composition hit tree's commit. Let two actual
  // animation frames render, then use freshly measured stable bounds. This is
  // a readiness gate for one input gesture, never a retry of the action itself.
  return page.evaluate(`new Promise((resolve,reject)=>{
    const measure=()=>${boundsExpression(name)};
    let previous=measure(),frame,finished=false;
    const finish=(error,rect)=>{
      if(finished)return;
      finished=true;
      clearTimeout(timeout);
      cancelAnimationFrame(frame);
      error?reject(error):resolve(rect);
    };
    const timeout=setTimeout(()=>finish(new Error(${JSON.stringify(`Control ${name} did not reach stable rendered bounds within 15 seconds`)})),15000);
    const sample=()=>{
      frame=requestAnimationFrame(()=>{
        frame=requestAnimationFrame(()=>{
          if(finished)return;
          try{
            const current=measure();
            if(current&&previous&&['x','y','width','height'].every(key=>Math.abs(current[key]-previous[key])<=0.01)){
              finish(null,current);
            }else{
              previous=current;
              sample();
            }
          }catch(error){finish(error);}
        });
      });
    };
    sample();
  })`);
}

async function activate(name, touch = false) {
  const rect = await activationBounds(name);
  assert(rect.width >= 44 && rect.height >= 44, `${name}: target is smaller than 44 CSS pixels`);
  const x = rect.x + rect.width / 2,
    // An expanded Expander's arranged bounds include its content. Activate its
    // 44-pixel header, not the centre of the expanded settings form.
    y = rect.y + (name === 'storage-application-settings' ? 22 : rect.height / 2);
  if (touch) {
    for (const [type, touchPoints] of [
      ['touchStart', [{ x, y }]],
      ['touchEnd', []],
    ]) {
      const result = await page.send('Input.dispatchTouchEvent', { type, touchPoints });
      assert(!result.error, `Touch input failed: ${JSON.stringify(result)}`);
    }
    await sleep(150);
  } else await page.click(x, y);
}

async function scrollTo(name) {
  for (let attempt = 0; attempt < 16; attempt++) {
    const position = await page.evaluate(`(()=>{
      const elements=${layoutExpression};
      const viewport=elements.find(x=>x.name==='files-scroll'&&x.width>0&&x.height>0);
      const target=elements.find(x=>x.name===${JSON.stringify(name)}&&x.width>0&&x.height>0);
      if(!viewport||!target)return null;
      const top=Math.max(0,viewport.y),bottom=Math.min(innerHeight,viewport.y+viewport.height);
      const left=Math.max(0,viewport.x),right=Math.min(innerWidth,viewport.x+viewport.width);
      const delta=target.y<top?target.y-top:target.y+target.height-bottom;
      return {ready:target.y>=top-1&&target.y+target.height<=bottom+1&&target.x>=left-1&&target.x+target.width<=right+1,
        x:(left+right)/2,y:(top+bottom)/2,
        delta:Math.sign(delta)*Math.min(Math.max(Math.abs(delta)+8,24),Math.max(48,(bottom-top)*0.75))};
    })()`);
    assert(position, `Control ${name} or the Files scroll viewport was not found`);
    if (position.ready) return;
    await page.wheel(position.x, position.y, 0, position.delta);
  }
  throw new Error(`Control ${name} cannot be reached in the Files scroll viewport`);
}

async function files(touch = false) {
  const workspace = await page.evaluate(workspaceExpression);
  if (workspace.phone && !workspace.navigationOpen) {
    await activate('toggle-navigation', touch);
    await page.waitFor(`${workspaceExpression}.navigationOverlayOpen`, 15_000);
  }
  await activate('nav-files', touch);
  await page.waitFor(
    `${workspaceExpression}.destination==='files' && !${workspaceExpression}.navigationOverlayOpen`,
    15_000,
  );
  if (!(await page.evaluate(`${layoutExpression}.some(x=>x.name==='storage-provider')`))) {
    await activate('files-locations-tab', touch);
    await page.waitFor(`${layoutExpression}.some(x=>x.name==='storage-provider')`, 15_000);
  }
  await settled();
}

async function chooseProvider(id, touch = false) {
  const state = await settled();
  const index = state.storage.providers.findIndex((provider) => provider.id === id);
  assert(index >= 0, `Missing storage provider ${id}`);
  await scrollTo('storage-provider');
  await activate('storage-provider', touch);
  await page.press('Home');
  for (let step = 0; step < index; step++) await page.press('ArrowDown');
  await page.press('Enter');
  return settled(`s.storage.activeProvider===${JSON.stringify(id)}`);
}

async function accessible(name, disabled) {
  const selector = JSON.stringify(`[data-ferroui-name="${name}"]`);
  await page.waitFor(
    `(()=>{
    const node=document.querySelector(${selector});
    return node && ${disabled ? "node.getAttribute('aria-disabled')==='true'" : '!node.closest(\'[aria-disabled="true"]\')'};
  })()`,
    15_000,
  );
  return page.evaluate(`(()=>{const node=document.querySelector(${selector});return {
    label:node.getAttribute('aria-label'),disabled:!!node.closest('[aria-disabled="true"]')
  };})()`);
}

async function verifyCloud(id, touch) {
  const state = await chooseProvider(id, touch);
  const provider = state.storage.providers.find((provider) => provider.id === id);
  assert(
    !provider.configured && !provider.connected,
    `${id}: fixture must be unconfigured and disconnected`,
  );
  const signIn = await accessible('storage-connect', true);
  const systemFiles = await accessible('storage-system-files', false);
  assert(signIn.label.includes('Sign in with'), `${id}: sign-in action lacks its provider label`);
  assert(
    systemFiles.label.includes('system Files'),
    `${id}: system fallback lacks its action label`,
  );
  assert(
    !(await page.evaluate(
      `${layoutExpression}.some(x=>['storage-client-id','storage-tenant','storage-configure'].includes(x.name))`,
    )),
    `${id}: application settings are not collapsed initially`,
  );
  await scrollTo('storage-application-settings');
  const controls = {};
  for (const name of [
    'storage-provider',
    'storage-connect',
    'storage-system-files',
    'storage-application-settings',
  ]) {
    const rect = await bounds(name);
    assert(rect.width >= 44 && rect.height >= 44, `${id}/${name}: cramped target`);
    if (name === 'storage-connect' || name === 'storage-system-files')
      assert(rect.icons?.length > 0, `${id}/${name}: missing native icon`);
    controls[name] = rect;
  }
  for (const [first, second] of [
    ['storage-connect', 'storage-system-files'],
    ['storage-system-files', 'storage-application-settings'],
  ]) {
    const a = controls[first],
      b = controls[second];
    assert(b.y >= a.y + a.height + 7, `${id}: ${first} overlaps or crowds ${second}`);
    assert(
      Math.abs(a.x - b.x) <= 1 && Math.abs(a.width - b.width) <= 1,
      `${id}: connection actions are not aligned`,
    );
  }
  const before = await page.evaluate(
    'JSON.stringify({directory:__storageAccessFixture.directoryPickerCalls.length,files:__storageAccessFixture.filePickerCalls.length,popups:__storageAccessFixture.popupCalls})',
  );
  await activate('storage-connect', touch);
  await settled(`s.storage.activeProvider===${JSON.stringify(id)}`);
  const after = await page.evaluate(
    'JSON.stringify({directory:__storageAccessFixture.directoryPickerCalls.length,files:__storageAccessFixture.filePickerCalls.length,popups:__storageAccessFixture.popupCalls})',
  );
  assert(before === after, `${id}: disabled sign-in launched authentication or a picker`);
  return { provider: id, signIn, systemFiles, controls };
}

async function toggleSettings(touch) {
  await scrollTo('storage-application-settings');
  await activate('storage-application-settings', touch);
  await page.waitFor(`${layoutExpression}.some(x=>x.name==='storage-client-id')`, 15_000);
  await scrollTo('storage-client-id');
  const field = await bounds('storage-client-id');
  assert(field.width >= 100 && field.height >= 44, 'Advanced client ID field is not usable');
  await scrollTo('storage-application-settings');
  await activate('storage-application-settings', touch);
  await page.waitFor(`!${layoutExpression}.some(x=>x.name==='storage-client-id')`, 15_000);
  await scrollTo('storage-provider');
}

async function systemFilesAction(touch) {
  await scrollTo('storage-system-files');
  const before = await page.evaluate('__storageAccessFixture.filePickerCalls.length');
  await activate('storage-system-files', touch);
  const state = await settled(
    "s.storage.activeProvider==='icloud' && s.storage.providers.find(p=>p.id==='icloud').connected && s.storage.items.some(item=>item.name==='system-files-fixture.txt')",
  );
  const calls = await page.evaluate('__storageAccessFixture.filePickerCalls');
  assert(
    calls.length === before + 1 && calls.at(-1).userActivation,
    'System Files must open its simulated picker directly from native user activation',
  );
  return {
    connected: true,
    listed: state.storage.items.map((item) => item.name),
    userActivation: calls.at(-1).userActivation,
  };
}

async function capture(file) {
  await sleep(700);
  await page.evaluate(
    'new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve(true))))',
  );
  const shot = await page.screenshot(file);
  assert(colours(shot) > 50, `Storage capture ${file} did not render`);
  return { file, width: shot.width, height: shot.height };
}

function diagnosticError(label, error) {
  (report.diagnosticErrors ||= []).push({ label, error: String(error.stack || error) });
}

async function captureFailure() {
  report.failure = {};
  for (const [name, expression] of [
    ['state', stateExpression],
    ['workspace', workspaceExpression],
    ['elements', layoutExpression],
  ]) {
    try {
      report.failure[name] = await page.evaluate(expression);
    } catch (error) {
      diagnosticError(`Read failure ${name}`, error);
    }
  }
  try {
    await mkdir('tmp', { recursive: true });
    await writeFile(
      'tmp/browser-failure-layout.json',
      `${JSON.stringify(report.failure, null, 2)}\n`,
    );
  } catch (error) {
    diagnosticError('Write failure layout', error);
  }
  try {
    await page.screenshot('tmp/browser-failure.png');
    report.failure.screenshot = 'tmp/browser-failure.png';
  } catch (error) {
    diagnosticError('Capture failure screenshot', error);
  }
}

try {
  page = await open(site, { width: 1280, height: 900, network: true, navigate: false, initScript });
  page.on('Network.requestWillBeSent', (p) => requests.set(p.requestId, p.request.url));
  page.on('Network.responseReceived', (p) => {
    if (p.response.status >= 400) failures.push(`HTTP ${p.response.status}: ${p.response.url}`);
  });
  page.on('Network.loadingFailed', (p) => {
    if (!p.canceled) failures.push(`${p.errorText}: ${requests.get(p.requestId) || p.requestId}`);
  });
  await page.navigate();
  await ready();
  report.browser = await page.browser();
  report.opfs = await page.evaluate(`(async()=>{
    const directory=await __storageAccessFixture.directory();
    return {kind:directory.kind,name:directory.name,
      queryPermission:typeof directory.queryPermission,requestPermission:typeof directory.requestPermission,
      permission:typeof directory.queryPermission==='function'?await directory.queryPermission({mode:'readwrite'}):null};
  })()`);
  assert(
    report.opfs.kind === 'directory',
    'Browser did not create the real OPFS directory fixture',
  );

  for (const { width, height, touch, label } of [
    { width: 1280, height: 900, touch: false, label: 'desktop' },
    { width: 390, height: 844, touch: true, label: 'mobile' },
  ]) {
    await page.resize(width, height);
    await page.waitFor(`${workspaceExpression}.phone===${touch}`, 15_000);
    await files(touch);
    const providers = [];
    for (const id of ['google-drive', 'dropbox', 'onedrive'])
      providers.push(await verifyCloud(id, touch));
    await toggleSettings(touch);
    // One actual native fallback activation per viewport proves the action is
    // enabled, while its picker is confined to this test's origin-private data.
    const systemFiles = await systemFilesAction(touch);
    await chooseProvider('onedrive', touch);
    await scrollTo('storage-provider');
    const screenshot = await capture(`tmp/${label}-storage-login-editor.png`);
    report.stages.push({
      label,
      width,
      height,
      providers,
      advancedSettings: 'expanded and collapsed through native input',
      systemFiles,
      screenshot,
    });
    console.log(
      `ok  ${label} unconfigured cloud sign-in, native System Files fallback, and collapsed settings`,
    );
  }

  if (report.opfs.queryPermission === 'function' && report.opfs.permission === 'granted') {
    await chooseProvider('local', true);
    await accessible('storage-connect', false);
    await scrollTo('storage-connect');
    await activate('storage-connect', true);
    await settled(
      "s.storage.activeProvider==='local' && s.storage.providers.find(p=>p.id==='local').connected",
    );
    const calls = await page.evaluate('__storageAccessFixture.directoryPickerCalls');
    assert(
      calls.length === 1 && calls[0].userActivation,
      'Directory picker must run directly from native user activation',
    );
    const written = await page.evaluate(
      `globalThis.pdfStudioHost.storage.write(new Blob([${JSON.stringify(restoredContents)}],{type:'text/plain'}),{name:${JSON.stringify(restoredFileName)}})`,
    );
    assert(
      written?.name === restoredFileName,
      'Device folder write did not return its committed file',
    );
    await settled(`s.storage.items.some(item=>item.name===${JSON.stringify(restoredFileName)})`);
    const serialized = await page.evaluate(`(async()=>{
      const handle=await new Promise((resolve,reject)=>{
        const request=indexedDB.open('pdf-studio-device-handles-v1',1);
        request.onerror=()=>reject(request.error);
        request.onsuccess=()=>{
          const db=request.result,tx=db.transaction('handles','readonly'),read=tx.objectStore('handles').get('directory');
          let value;
          read.onsuccess=()=>{value=read.result;};
          tx.oncomplete=()=>{db.close();resolve(value);};
          tx.onerror=tx.onabort=()=>{db.close();reject(tx.error||new Error('Handle read failed'));};
        };
      });
      return {kind:handle?.kind,name:handle?.name,
        sameEntry:!!handle&&await handle.isSameEntry(await __storageAccessFixture.directory()),
        permission:handle&&await handle.queryPermission({mode:'readwrite'})};
    })()`);
    assert(
      serialized.kind === 'directory' &&
        serialized.name === fixtureName &&
        serialized.sameEntry &&
        serialized.permission === 'granted',
      `IndexedDB did not restore the real directory handle: ${JSON.stringify(serialized)}`,
    );
    const reloaded = await page.send('Page.reload', {});
    assert(!reloaded.error, `Reload failed: ${JSON.stringify(reloaded)}`);
    await ready();
    await settled(
      `s.storage.providers.some(p=>p.id==='local'&&p.connected&&p.permission==='granted'&&p.rememberedName===${JSON.stringify(fixtureName)})`,
    );
    await files(true);
    const restored = await chooseProvider('local', true);
    assert(
      restored.storage.items.some((item) => item.name === restoredFileName),
      'Restored directory did not list its previously written file',
    );
    const read = await page.evaluate(
      `(async()=>{const result=await pdfStudioHost.storage.read(${JSON.stringify(restoredFileName)});return {name:result.item.name,text:await result.blob.text()};})()`,
    );
    assert(
      read.name === restoredFileName && read.text === restoredContents,
      'Read after reload did not match the file written through the directory provider',
    );
    const pickerCalls = await page.evaluate('__storageAccessFixture.directoryPickerCalls.length');
    assert(pickerCalls === 0, 'Already-granted directory restoration unexpectedly opened a picker');
    const provider = restored.storage.providers.find((item) => item.id === 'local');
    report.stages.push({
      label: 'real IndexedDB directory handle and reload',
      serialized,
      provider,
      read,
      pickerCallsAfterReload: pickerCalls,
    });
    console.log(
      'ok  real OPFS handle survives IndexedDB serialization and reload without reopening the picker',
    );
  } else {
    report.stages.push({
      label: 'real IndexedDB directory handle and reload',
      skipped: true,
      reason:
        'This Chromium exposes no granted OPFS queryPermission API; no OS permission behavior was mocked',
    });
  }

  assert(
    await page.evaluate('__storageAccessFixture.popupCalls===0'),
    'Unconfigured storage unexpectedly launched a popup',
  );
  assert(
    !page.requests.some((url) =>
      /^https:\/\/(accounts\.google\.com|www\.dropbox\.com|api\.dropboxapi\.com|login\.microsoftonline\.com|graph\.microsoft\.com)\//.test(
        url,
      ),
    ),
    'Storage verification contacted a live account provider',
  );
  assert(failures.length === 0, `Network failures: ${failures.join('\n')}`);
  assert(page.errors.length === 0, `Browser errors: ${page.errors.join('\n')}`);
  report.passed = true;
} catch (error) {
  failure = error;
  report.error = String(error.stack || error);
  if (page) await captureFailure();
} finally {
  if (page) {
    report.browserErrors = [...page.errors];
    report.networkFailures = failures;
    try {
      await page.close();
    } catch (error) {
      diagnosticError('Close isolated browser', error);
      failure ||= error;
    }
  }
  if (failure) {
    report.passed = false;
    report.error ||= String(failure.stack || failure);
  }
  try {
    await mkdir('tmp', { recursive: true });
    await writeFile('tmp/storage-access.json', `${JSON.stringify(report, null, 2)}\n`);
  } catch (error) {
    console.error('Could not write storage verification report:', error);
    failure ||= error;
  }
}
if (failure) throw failure;
