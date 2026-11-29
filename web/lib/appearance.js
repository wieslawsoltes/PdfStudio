/** Device appearance is a user preference, not part of a PDF or its undo history. */
export const APPEARANCE_STORAGE_KEY = 'pdf-studio-appearance';
export const APPEARANCE_PREFERENCES = Object.freeze(['system', 'light', 'dark']);

const validPreference = (value) => APPEARANCE_PREFERENCES.includes(value);
const themeColor = (effective) => (effective === 'dark' ? '#202020' : '#f3f3f3');

/**
 * Share one appearance preference between a browser host and a native UI runtime.
 * Create before loading Wasm to theme the splash immediately; attach the runtime
 * before runMain so its first native frame uses the same resolved appearance.
 * A runtime must expose studioSetAppearance(preference, systemDark). It may store
 * this state before its application exists, then apply it during initialization.
 *
 * Browser, document and storage injection keep this adapter reusable by embedders
 * and testable without a DOM. No network or document content is involved.
 */
export function setupAppearance(runtime = null, options = {}) {
  const document = options.document ?? options.window?.document ?? globalThis.document,
    browser = options.window ?? document?.defaultView ?? globalThis.window,
    root = document?.documentElement,
    storageKey = options.storageKey ?? APPEARANCE_STORAGE_KEY;
  if (!root || !browser)
    throw new TypeError('A document and browser are required for appearance tracking.');

  let storage;
  try {
    storage = Object.hasOwn(options, 'storage') ? options.storage : browser.localStorage;
  } catch {
    // Disabled storage must not stop the application or prevent a session override.
  }
  let media;
  try {
    media = browser.matchMedia?.('(prefers-color-scheme: dark)');
  } catch {
    // Older embedded browsers can still use the explicit Light and Dark choices.
  }

  const subscriptions = [];
  let preference = readPreference('system'),
    systemDark = Boolean(media?.matches),
    nativeRuntime = null,
    lastSent = null,
    disposed = false,
    suspended = false;

  function readPreference(fallback) {
    try {
      if (!storage) return fallback;
      const value = storage.getItem(storageKey);
      return validPreference(value) ? value : 'system';
    } catch {
      return fallback;
    }
  }

  function snapshot() {
    return Object.freeze({
      preference,
      effective: preference === 'system' ? (systemDark ? 'dark' : 'light') : preference,
      systemDark,
    });
  }

  function apply() {
    const state = snapshot();
    if (disposed || suspended) return state;
    root.dataset.appearance = state.preference;
    root.dataset.theme = state.effective;
    root.style.colorScheme = state.effective;
    const color = document.querySelector?.('meta[name="theme-color"]');
    if (color) color.setAttribute('content', themeColor(state.effective));

    const signature = `${state.preference}:${state.systemDark}`;
    if (nativeRuntime && lastSent !== signature) {
      nativeRuntime.studioSetAppearance(state.preference, state.systemDark);
      // Only cache a successfully delivered update, so refresh can retry failures.
      lastSent = signature;
    }
    return state;
  }

  function attach(nextRuntime) {
    if (disposed) return snapshot();
    if (nextRuntime != null && typeof nextRuntime.studioSetAppearance !== 'function')
      throw new TypeError('The workspace runtime does not expose appearance settings.');
    if (nativeRuntime !== nextRuntime) {
      nativeRuntime = nextRuntime;
      lastSent = null;
    }
    return apply();
  }

  function setPreference(value) {
    if (!validPreference(value)) throw new RangeError('Appearance must be system, light, or dark.');
    if (disposed) return snapshot();
    preference = value;
    try {
      storage?.setItem(storageKey, value);
    } catch {
      // The in-memory selection still applies in private/limited-storage sessions.
    }
    systemDark = Boolean(media?.matches);
    return apply();
  }

  function refresh() {
    if (disposed) return snapshot();
    systemDark = Boolean(media?.matches);
    return apply();
  }

  function listen(target, type, handler) {
    if (!target?.addEventListener) return;
    target.addEventListener(type, handler);
    subscriptions.push(() => target.removeEventListener(type, handler));
  }

  function dispose() {
    if (disposed) return;
    disposed = true;
    nativeRuntime = null;
    for (const unsubscribe of subscriptions.splice(0)) unsubscribe();
  }

  try {
    if (media?.addEventListener) listen(media, 'change', refresh);
    else if (media?.addListener) {
      media.addListener(refresh);
      subscriptions.push(() => media.removeListener(refresh));
    }
    listen(browser, 'storage', (event) => {
      if (event.key !== null && event.key !== storageKey) return;
      if (event.storageArea && storage && event.storageArea !== storage) return;
      preference = validPreference(event.newValue) ? event.newValue : 'system';
      refresh();
    });
    listen(browser, 'pagehide', (event) => {
      if (event.persisted) suspended = true;
      else dispose();
    });
    listen(browser, 'pageshow', () => {
      suspended = false;
      preference = readPreference(preference);
      refresh();
    });
    listen(document, 'visibilitychange', () => {
      if (!document.hidden) refresh();
    });
    attach(runtime);
  } catch (error) {
    dispose();
    throw error;
  }

  return Object.freeze({ attach, setPreference, snapshot, refresh, dispose });
}
