const positive = (value) => Number.isFinite(value) && value > 0;
const nonnegative = (value) => (Number.isFinite(value) ? Math.max(0, value) : 0);

/**
 * The browser frame in layout CSS pixels, before safe-area padding.
 * Pinch zoom changes the visual viewport's scale as well as its dimensions. Normalize
 * that scale so zooming the browser does not also reflow and shrink the application.
 * At scale 1, offsets follow the browser's panning around the software keyboard.
 */
export function viewportFrame({ width, height, visualViewport }) {
  if (!positive(width) || !positive(height)) return null;
  let left = 0,
    top = 0;
  const scale = visualViewport?.scale ?? 1;
  if (
    visualViewport &&
    positive(scale) &&
    positive(visualViewport.width) &&
    positive(visualViewport.height)
  ) {
    const visibleWidth = Math.min(width, visualViewport.width * scale),
      visibleHeight = Math.min(height, visualViewport.height * scale);
    // Do not chase pinch-zoom panning: the browser already translates the magnified page.
    if (Math.abs(scale - 1) < 0.01) {
      left = Math.min(nonnegative(visualViewport.offsetLeft), width - visibleWidth);
      top = Math.min(nonnegative(visualViewport.offsetTop), height - visibleHeight);
    }
    width = visibleWidth;
    height = visibleHeight;
  }
  return { width, height, left, top };
}

/**
 * Keep the CSS host and the native adaptive policy on the same measured surface.
 * app.css consumes the frame variables and applies safe-area padding to the body.
 * Only #out's resulting client size is sent to Rust; DPR belongs to FerroUI's renderer.
 * Returns refresh/dispose hooks for embedders and cancels pending work on page exit.
 */
export function setupViewport(runtime, stage, options = {}) {
  const document = stage?.ownerDocument,
    browser = options.window ?? document?.defaultView,
    Observer = options.ResizeObserver ?? browser?.ResizeObserver;
  if (!stage || !document || !browser)
    throw new TypeError('A mounted document workspace is required for viewport tracking.');
  if (
    typeof runtime?.studioSetViewport !== 'function' &&
    typeof runtime?.studioResize !== 'function'
  )
    throw new TypeError('The workspace runtime does not expose viewport sizing.');

  const root = document.documentElement,
    visual = browser.visualViewport,
    subscriptions = [];
  let frameId = null,
    disposed = false,
    suspended = false,
    lastSize = null;

  function update() {
    frameId = null;
    if (disposed || suspended || document.hidden) return;
    const frame = viewportFrame({
      width: root.clientWidth || browser.innerWidth,
      height: browser.innerHeight || root.clientHeight,
      visualViewport: visual,
    });
    if (!frame) return;
    for (const [name, value] of Object.entries(frame)) {
      const property = `--studio-viewport-${name}`,
        css = `${value}px`;
      if (root.style.getPropertyValue(property) !== css) root.style.setProperty(property, css);
    }

    // Read after applying the frame. CSS has already subtracted safe-area insets, and
    // a container/stylesheet change can make this differ from the window dimensions.
    const width = stage.clientWidth,
      height = stage.clientHeight;
    if (!positive(width) || !positive(height)) return;
    if (lastSize?.width === width && lastSize?.height === height) return;
    if (typeof runtime.studioSetViewport === 'function') runtime.studioSetViewport(width, height);
    else if (lastSize?.width !== width) runtime.studioResize(width);
    lastSize = { width, height };
  }

  function refresh() {
    if (disposed || suspended || document.hidden || frameId !== null) return;
    frameId = browser.requestAnimationFrame(update);
  }

  function cancelFrame() {
    if (frameId !== null) browser.cancelAnimationFrame(frameId);
    frameId = null;
  }

  function listen(target, type, listener) {
    if (!target?.addEventListener) return;
    target.addEventListener(type, listener, { passive: true });
    subscriptions.push(() => target.removeEventListener(type, listener));
  }

  const observer = Observer ? new Observer(refresh) : null;
  observer?.observe(stage);
  listen(browser, 'resize', refresh);
  listen(browser, 'orientationchange', refresh);
  listen(visual, 'resize', refresh);
  listen(visual, 'scroll', refresh);
  listen(document, 'visibilitychange', () => {
    if (document.hidden) cancelFrame();
    else refresh();
  });
  listen(browser, 'pagehide', (event) => {
    if (!event.persisted) dispose();
    else {
      suspended = true;
      cancelFrame();
    }
  });
  listen(browser, 'pageshow', () => {
    suspended = false;
    refresh();
  });

  function dispose() {
    if (disposed) return;
    disposed = true;
    cancelFrame();
    observer?.disconnect();
    for (const unsubscribe of subscriptions) unsubscribe();
  }

  try {
    update();
  } catch (error) {
    dispose();
    throw error;
  }
  return { refresh, dispose };
}
