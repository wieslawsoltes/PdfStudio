import { FerroExports } from './ferroui.js';
import { loadModule } from './ferroui-loader.js';
import { setupHost, setupViewport } from './host.js';

let viewport;
try {
  const stage = document.getElementById('out');
  const loaded = await loadModule({
    script: './pdf-studio.js',
    element: stage,
  });
  if (loaded) {
    const runtime = await loaded.createRuntime();
    FerroExports.attach(runtime);
    globalThis.pdfStudio = runtime;
    const host = await setupHost(runtime);
    if (host && !globalThis.pdfStudioHost) globalThis.pdfStudioHost = host;
    runtime.runMain(globalThis.location.search);
    viewport = setupViewport(runtime, stage);
    if (typeof host?.ready === 'function') await host.ready();
    document.dispatchEvent(new Event('pdfstudio:ready'));
  }
} catch (error) {
  viewport?.dispose();
  console.error('Pdf Studio failed to start', error);
  const out = document.getElementById('out');
  out.replaceChildren();
  const pane = document.createElement('section');
  pane.className = 'startup error';
  const title = document.createElement('h1');
  title.textContent = 'The workspace could not start';
  const detail = document.createElement('p');
  detail.className = 'startup-detail';
  detail.textContent = error instanceof Error ? error.message : String(error);
  const retry = document.createElement('button');
  retry.textContent = 'Reload workspace';
  retry.onclick = () => location.reload();
  pane.append(title, detail, retry);
  out.append(pane);
}
