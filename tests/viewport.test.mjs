import test from 'node:test';
import assert from 'node:assert/strict';
import { setupViewport, viewportFrame } from '../web/lib/viewport.js';

class Events {
  listeners = new Map();
  addEventListener(type, listener) {
    if (!this.listeners.has(type)) this.listeners.set(type, new Set());
    this.listeners.get(type).add(listener);
  }
  removeEventListener(type, listener) {
    this.listeners.get(type)?.delete(listener);
  }
  emit(type, properties = {}) {
    for (const listener of this.listeners.get(type) || []) listener({ type, ...properties });
  }
  get listenerCount() {
    return [...this.listeners.values()].reduce((count, listeners) => count + listeners.size, 0);
  }
}

function fixture({ visual = true, observe = true, insets = {}, runtime } = {}) {
  const browser = new Events(),
    document = new Events(),
    visualViewport = new Events(),
    styles = new Map(),
    pending = new Map(),
    calls = [];
  let nextFrame = 0,
    observer;
  const root = {
    clientWidth: 390,
    clientHeight: 844,
    style: {
      getPropertyValue: (name) => styles.get(name) || '',
      setProperty: (name, value) => styles.set(name, value),
    },
  };
  Object.assign(visualViewport, { width: 390, height: 844, scale: 1, offsetLeft: 0, offsetTop: 0 });
  Object.assign(browser, {
    innerWidth: 390,
    innerHeight: 844,
    visualViewport: visual ? visualViewport : undefined,
    requestAnimationFrame: (callback) => {
      pending.set(++nextFrame, callback);
      return nextFrame;
    },
    cancelAnimationFrame: (id) => pending.delete(id),
  });
  if (observe)
    browser.ResizeObserver = class {
      constructor(callback) {
        this.notify = callback;
        this.disconnected = false;
        observer = this;
      }
      observe(target) {
        this.target = target;
      }
      disconnect() {
        this.disconnected = true;
      }
    };
  Object.assign(document, { documentElement: root, defaultView: browser, hidden: false });
  const stage = {
    ownerDocument: document,
    get clientWidth() {
      return (
        Math.round(parseFloat(styles.get('--studio-viewport-width')) || root.clientWidth) -
        (insets.left || 0) -
        (insets.right || 0)
      );
    },
    get clientHeight() {
      return (
        Math.round(parseFloat(styles.get('--studio-viewport-height')) || root.clientHeight) -
        (insets.top || 0) -
        (insets.bottom || 0)
      );
    },
  };
  return {
    browser,
    document,
    visual: visualViewport,
    root,
    stage,
    styles,
    pending,
    calls,
    get observer() {
      return observer;
    },
    start: () =>
      setupViewport(runtime || { studioSetViewport: (...size) => calls.push(size) }, stage),
    flush() {
      const callbacks = [...pending.values()];
      pending.clear();
      for (const callback of callbacks) callback();
    },
  };
}

test('the usable frame follows keyboard/chrome height and clamps browser panning to layout bounds', () => {
  assert.deepEqual(
    viewportFrame({
      width: 390,
      height: 844,
      visualViewport: { width: 390, height: 420, scale: 1, offsetTop: 96, offsetLeft: -20 },
    }),
    { width: 390, height: 420, left: 0, top: 96 },
  );
  assert.deepEqual(
    viewportFrame({
      width: 844,
      height: 390,
      visualViewport: { width: 1000, height: 280, offsetTop: 500, offsetLeft: 20 },
    }),
    { width: 844, height: 280, left: 0, top: 110 },
  );
});

test('pinch magnification does not shrink the application or make it chase browser panning', () => {
  for (const scale of [1.25, 2, 3]) {
    assert.deepEqual(
      viewportFrame({
        width: 390,
        height: 844,
        visualViewport: {
          width: 390 / scale,
          height: 780 / scale,
          scale,
          offsetTop: 200,
          offsetLeft: 80,
        },
      }),
      { width: 390, height: 780, left: 0, top: 0 },
    );
  }
});

test('missing, inactive, and invalid viewport data preserve a valid layout fallback', () => {
  for (const visualViewport of [
    undefined,
    { width: 0, height: 0, scale: 0 },
    { width: NaN, height: 10 },
  ])
    assert.deepEqual(viewportFrame({ width: 1024, height: 768, visualViewport }), {
      width: 1024,
      height: 768,
      left: 0,
      top: 0,
    });
  assert.equal(viewportFrame({ width: 0, height: 768 }), null);
  assert.equal(viewportFrame({ width: 1024, height: Infinity }), null);
});

test('Rust receives the measured stage after safe-area insets, including subsequent container changes', () => {
  const insets = { top: 47, bottom: 34, left: 0, right: 0 },
    f = fixture({ insets }),
    tracker = f.start();
  assert.deepEqual(f.calls, [[390, 763]]);
  assert.equal(f.observer.target, f.stage);
  Object.assign(insets, { left: 12, right: 12, bottom: 0 });
  f.observer.notify();
  f.flush();
  assert.deepEqual(f.calls.at(-1), [366, 797]);
  tracker.dispose();
});

test('event bursts and observer deliveries report one final size without a resize feedback loop', () => {
  const f = fixture(),
    tracker = f.start();
  f.visual.height = 500;
  f.visual.emit('resize');
  f.visual.height = 420;
  f.visual.offsetTop = 80;
  f.visual.emit('resize');
  f.visual.emit('scroll');
  f.browser.emit('resize');
  f.observer.notify();
  assert.equal(f.pending.size, 1);
  f.flush();
  assert.deepEqual(f.calls, [
    [390, 844],
    [390, 420],
  ]);
  assert.equal(f.styles.get('--studio-viewport-top'), '80px');
  f.observer.notify();
  f.flush();
  assert.equal(f.calls.length, 2);
  assert.equal(f.pending.size, 0);
  tracker.dispose();
});

test('window events still support older runtimes and browsers without visualViewport or ResizeObserver', () => {
  const calls = [],
    f = fixture({
      visual: false,
      observe: false,
      runtime: { studioResize: (width) => calls.push(width) },
    }),
    tracker = f.start();
  f.root.clientHeight = 500;
  f.browser.emit('resize');
  f.flush();
  assert.deepEqual(calls, [390]);
  f.root.clientWidth = 844;
  f.browser.emit('orientationchange');
  f.flush();
  assert.deepEqual(calls, [390, 844]);
  tracker.dispose();
});

test('hidden pages cancel queued work and resume from the current viewport', () => {
  const f = fixture(),
    tracker = f.start();
  f.visual.height = 420;
  f.visual.emit('resize');
  f.document.hidden = true;
  f.document.emit('visibilitychange');
  assert.equal(f.pending.size, 0);
  f.visual.height = 700;
  f.visual.emit('resize');
  assert.equal(f.pending.size, 0);
  f.document.hidden = false;
  f.document.emit('visibilitychange');
  f.flush();
  assert.deepEqual(f.calls, [
    [390, 844],
    [390, 700],
  ]);
  tracker.dispose();
});

test('back-forward cache suspension resumes while a real page exit disposes listeners and observation', () => {
  const f = fixture(),
    tracker = f.start();
  tracker.refresh();
  f.browser.emit('pagehide', { persisted: true });
  assert.equal(f.pending.size, 0);
  assert.equal(f.observer.disconnected, false);
  f.visual.height = 600;
  f.visual.emit('resize');
  assert.equal(f.pending.size, 0);
  f.browser.emit('pageshow', { persisted: true });
  f.flush();
  assert.deepEqual(f.calls.at(-1), [390, 600]);
  f.browser.emit('pagehide', { persisted: false });
  assert.equal(f.observer.disconnected, true);
  assert.equal(f.browser.listenerCount + f.visual.listenerCount + f.document.listenerCount, 0);
  tracker.refresh();
  assert.equal(f.pending.size, 0);
});

test('dispose cancels queued and already-delivered work and is safe to call repeatedly', () => {
  const f = fixture(),
    tracker = f.start();
  f.visual.height = 420;
  tracker.refresh();
  const delivered = [...f.pending.values()][0];
  tracker.dispose();
  tracker.dispose();
  assert.equal(f.pending.size, 0);
  delivered();
  f.observer.notify();
  assert.deepEqual(f.calls, [[390, 844]]);
  assert.equal(f.pending.size, 0);
});

test('an initialization failure cleans up rather than leaving a live viewport bridge', () => {
  const f = fixture({
    runtime: {
      studioSetViewport() {
        throw new Error('Runtime unavailable');
      },
    },
  });
  assert.throws(() => f.start(), /Runtime unavailable/);
  assert.equal(f.observer.disconnected, true);
  assert.equal(f.browser.listenerCount + f.visual.listenerCount + f.document.listenerCount, 0);
  assert.equal(f.pending.size, 0);
});
