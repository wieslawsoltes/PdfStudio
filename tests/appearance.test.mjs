import test from 'node:test';
import assert from 'node:assert/strict';
import { APPEARANCE_STORAGE_KEY, setupAppearance } from '../web/lib/appearance.js';

class Events {
  listeners = new Map();
  addEventListener(type, listener) {
    if (!this.listeners.has(type)) this.listeners.set(type, new Set());
    this.listeners.get(type).add(listener);
  }
  removeEventListener(type, listener) {
    this.listeners.get(type)?.delete(listener);
  }
  emit(type, values = {}) {
    for (const listener of this.listeners.get(type) || []) listener({ type, ...values });
  }
  get count() {
    return [...this.listeners.values()].reduce((sum, listeners) => sum + listeners.size, 0);
  }
}

function fixture({ stored, dark = false, blocked = false, legacy = false, media = true } = {}) {
  const browser = new Events(),
    document = new Events(),
    query = new Events(),
    calls = [],
    writes = [],
    values = new Map(stored === undefined ? [] : [[APPEARANCE_STORAGE_KEY, stored]]),
    root = { dataset: {}, style: {} },
    meta = { content: '', setAttribute: (_name, value) => (meta.content = value) },
    storage = {
      getItem(key) {
        if (blocked) throw new Error('Storage unavailable');
        return values.get(key) ?? null;
      },
      setItem(key, value) {
        if (blocked) throw new Error('Storage unavailable');
        values.set(key, value);
        writes.push([key, value]);
      },
    };
  query.matches = dark;
  if (legacy) {
    query.addListener = (handler) =>
      Events.prototype.addEventListener.call(query, 'change', handler);
    query.removeListener = (handler) =>
      Events.prototype.removeEventListener.call(query, 'change', handler);
    query.addEventListener = query.removeEventListener = undefined;
  }
  browser.localStorage = storage;
  browser.matchMedia = media ? () => query : undefined;
  Object.assign(document, {
    documentElement: root,
    defaultView: browser,
    hidden: false,
    querySelector: () => meta,
  });
  browser.document = document;
  const runtime = { studioSetAppearance: (...args) => calls.push(args) };
  return {
    browser,
    document,
    query,
    root,
    meta,
    storage,
    calls,
    writes,
    values,
    runtime,
    start: (native = runtime) => setupAppearance(native, { window: browser }),
    system(dark) {
      query.matches = dark;
      query.emit('change', { matches: dark });
    },
  };
}

test('system appearance applies before the native runtime loads and delivers its initial state', () => {
  const f = fixture({ dark: true }),
    appearance = f.start(null);
  assert.deepEqual(appearance.snapshot(), {
    preference: 'system',
    effective: 'dark',
    systemDark: true,
  });
  assert.deepEqual(f.root.dataset, { appearance: 'system', theme: 'dark' });
  assert.equal(f.root.style.colorScheme, 'dark');
  assert.equal(f.meta.content, '#202020');
  assert.equal(f.calls.length, 0);
  appearance.attach(f.runtime);
  assert.deepEqual(f.calls, [['system', true]]);
  appearance.refresh();
  appearance.attach(f.runtime);
  assert.equal(f.calls.length, 1, 'repeated synchronization does not invalidate native controls');
  assert.deepEqual(f.writes, [], 'opening the application never overwrites a preference');
});

test('explicit preferences survive system changes, reloads and switching back to system', () => {
  const f = fixture({ stored: 'light', dark: true }),
    appearance = f.start();
  assert.equal(appearance.snapshot().effective, 'light');
  f.system(false);
  appearance.setPreference('dark');
  assert.equal(appearance.snapshot().effective, 'dark');
  assert.equal(f.values.get(APPEARANCE_STORAGE_KEY), 'dark');
  f.system(true);
  assert.equal(appearance.snapshot().effective, 'dark');
  appearance.setPreference('system');
  f.system(false);
  assert.deepEqual(appearance.snapshot(), {
    preference: 'system',
    effective: 'light',
    systemDark: false,
  });
  assert.equal(f.root.style.colorScheme, 'light');
  assert.equal(f.meta.content, '#f3f3f3');
  appearance.dispose();
  const reloaded = f.start();
  assert.equal(reloaded.snapshot().preference, 'system');
  f.system(true);
  assert.equal(reloaded.snapshot().effective, 'dark');
});

test('unavailable or corrupt storage preserves usable session appearance', () => {
  const corrupt = fixture({ stored: '{invalid}' });
  assert.equal(corrupt.start().snapshot().preference, 'system');
  const f = fixture({ blocked: true, dark: true }),
    appearance = f.start();
  appearance.setPreference('light');
  f.browser.emit('pageshow');
  assert.equal(appearance.snapshot().preference, 'light');
  assert.equal(f.root.dataset.theme, 'light');
  assert.throws(() => appearance.setPreference('auto'), RangeError);
  assert.equal(appearance.snapshot().preference, 'light');
  const noStorage = fixture();
  Object.defineProperty(noStorage.browser, 'localStorage', {
    get: () => {
      throw new Error('Denied');
    },
  });
  assert.equal(noStorage.start().setPreference('dark').effective, 'dark');
});

test('storage events synchronize other tabs without writing the value back', () => {
  const f = fixture({ dark: true }),
    appearance = f.start();
  f.browser.emit('storage', { key: 'another-setting', newValue: 'light', storageArea: f.storage });
  assert.equal(appearance.snapshot().preference, 'system');
  f.browser.emit('storage', { key: APPEARANCE_STORAGE_KEY, newValue: 'light', storageArea: {} });
  assert.equal(appearance.snapshot().preference, 'system');
  f.browser.emit('storage', {
    key: APPEARANCE_STORAGE_KEY,
    newValue: 'light',
    storageArea: f.storage,
  });
  assert.equal(appearance.snapshot().effective, 'light');
  f.browser.emit('storage', { key: null, newValue: null, storageArea: f.storage });
  assert.equal(appearance.snapshot().effective, 'dark');
  assert.deepEqual(f.writes, []);
});

test('BFCache suspends runtime updates and resynchronizes changed system and persisted preferences', () => {
  const f = fixture(),
    appearance = f.start();
  f.browser.emit('pagehide', { persisted: true });
  f.system(true);
  assert.equal(f.calls.length, 1);
  f.values.set(APPEARANCE_STORAGE_KEY, 'light');
  f.browser.emit('pageshow', { persisted: true });
  assert.deepEqual(appearance.snapshot(), {
    preference: 'light',
    effective: 'light',
    systemDark: true,
  });
  assert.deepEqual(f.calls.at(-1), ['light', true]);
  f.browser.emit('pagehide', { persisted: false });
  assert.equal(f.browser.count + f.document.count + f.query.count, 0);
  const count = f.calls.length;
  f.system(false);
  appearance.refresh();
  appearance.setPreference('dark');
  appearance.attach(f.runtime);
  appearance.dispose();
  assert.equal(f.calls.length, count);
});

test('legacy media listeners are live and disposed, absent matchMedia keeps explicit choices', () => {
  const f = fixture({ legacy: true }),
    appearance = f.start();
  f.system(true);
  assert.equal(appearance.snapshot().effective, 'dark');
  appearance.dispose();
  assert.equal(f.query.count, 0);
  const embedded = fixture({ media: false }),
    controller = embedded.start();
  assert.equal(controller.snapshot().effective, 'light');
  assert.equal(controller.setPreference('dark').effective, 'dark');
});

test('failed runtime setup cleans listeners and a detached runtime can be replaced', () => {
  const f = fixture();
  assert.throws(() => f.start({}), TypeError);
  assert.equal(f.browser.count + f.document.count + f.query.count, 0);
  assert.throws(
    () =>
      f.start({
        studioSetAppearance() {
          throw new Error('Native failure');
        },
      }),
    /Native failure/,
  );
  assert.equal(f.browser.count + f.document.count + f.query.count, 0);
  const appearance = f.start(),
    replacement = [];
  appearance.attach(null);
  appearance.setPreference('dark');
  assert.equal(f.calls.length, 1);
  appearance.attach({ studioSetAppearance: (...args) => replacement.push(args) });
  assert.deepEqual(replacement, [['dark', false]]);
  assert.equal(Object.isFrozen(appearance.snapshot()), true);
});
