import test from 'node:test';
import assert from 'node:assert/strict';
import { indexedDB } from 'fake-indexeddb';
import { LocalDirectoryProvider, SystemFilesProvider } from '../web/lib/storage-providers/local.js';
import { DirectoryHandleStore } from '../web/lib/storage-providers/handle-store.js';

function savedFolder(initialPermission = 'prompt') {
  let permission = initialPermission;
  const calls = [];
  const handle = {
    name: 'Synced documents',
    kind: 'directory',
    async queryPermission(options) {
      calls.push(['query', options]);
      return permission;
    },
    async requestPermission(options) {
      calls.push(['request', options]);
      return permission;
    },
    async *entries() {},
  };
  const store = {
    value: handle,
    async get() {
      return this.value;
    },
    async put(value) {
      calls.push(['put']);
      this.value = value;
    },
    async clear() {
      calls.push(['clear']);
      this.value = null;
    },
  };
  return {
    handle,
    calls,
    store,
    permission: (value) => {
      permission = value;
    },
  };
}

test('device folder bookmarks reload without prompting and require an explicit permission gesture', async () => {
  const saved = savedFolder(),
    provider = new LocalDirectoryProvider({
      handleStore: saved.store,
      windowImpl: {
        showDirectoryPicker() {
          throw new Error('Remembered folder should not need a picker');
        },
      },
    });
  await provider.initialize();
  assert.equal(provider.rememberedName, 'Synced documents');
  assert.equal(provider.permission, 'prompt');
  assert.equal(provider.connected, false);
  assert.deepEqual(
    saved.calls.map(([action]) => action),
    ['query'],
  );
  saved.permission('granted');
  const connect = provider.connect();
  assert.equal(saved.calls.at(-1)[0], 'request'); // Happens synchronously, before an await.
  await connect;
  assert.equal(provider.connected, true);
  assert.equal(provider.root().name, 'Synced documents');
  await provider.disconnect();
  assert.equal(provider.connected, false);
  assert.equal(provider.rememberedName, '');
  assert.equal(saved.store.value, null);
});

test('persistently granted device folders restore immediately and revoked access disconnects safely', async () => {
  const saved = savedFolder('granted'),
    provider = new LocalDirectoryProvider({
      handleStore: saved.store,
      windowImpl: { showDirectoryPicker() {} },
    });
  await provider.initialize();
  assert.equal(provider.connected, true);
  assert.ok(!saved.calls.some(([action]) => action === 'request'));
  saved.permission('denied');
  await assert.rejects(provider.list(), { kind: 'permission' });
  assert.equal(provider.connected, false);
  assert.equal(provider.permission, 'denied');
  assert.equal(provider.rememberedName, 'Synced documents');
});

test('denied remembered-folder permission does not silently open another picker', async () => {
  const saved = savedFolder('denied');
  let picks = 0;
  const provider = new LocalDirectoryProvider({
    handleStore: saved.store,
    windowImpl: {
      showDirectoryPicker() {
        picks++;
      },
    },
  });
  await provider.initialize();
  await assert.rejects(provider.connect(), { kind: 'permission' });
  assert.equal(picks, 0);
  assert.equal(provider.connected, false);
});

test('choosing a different device folder opens its picker in the original click and remembers the replacement', async () => {
  const saved = savedFolder('granted'),
    replacement = { ...saved.handle, name: 'Other drive' };
  let picks = 0;
  const provider = new LocalDirectoryProvider({
    handleStore: saved.store,
    windowImpl: {
      showDirectoryPicker(options) {
        picks++;
        assert.equal(options.mode, 'readwrite');
        assert.equal(options.startIn, saved.handle);
        return Promise.resolve(replacement);
      },
    },
  });
  await provider.initialize();
  const connect = provider.connect({ chooseNew: true });
  assert.equal(picks, 1);
  await connect;
  assert.equal(provider.root().name, 'Other drive');
  assert.equal(saved.store.value, replacement);
});

test('cancelling a new folder picker preserves the current connection', async () => {
  const saved = savedFolder('granted');
  const provider = new LocalDirectoryProvider({
    handleStore: saved.store,
    windowImpl: {
      showDirectoryPicker: async () => {
        throw new DOMException('Cancelled', 'AbortError');
      },
    },
  });
  await provider.initialize();
  await assert.rejects(provider.connect({ chooseNew: true }), { kind: 'cancelled' });
  assert.equal(provider.connected, true);
  assert.equal(provider.root().name, 'Synced documents');
});

test('disconnect wins over an in-flight remembered-handle write', async () => {
  const saved = savedFolder('granted');
  let release;
  const gate = new Promise((resolve) => {
    release = resolve;
  });
  saved.store.put = async function (value) {
    await gate;
    this.value = value;
  };
  const provider = new LocalDirectoryProvider({
    handleStore: saved.store,
    windowImpl: { showDirectoryPicker: async () => saved.handle },
  });
  const connected = provider.connect();
  const rejected = assert.rejects(connected, { kind: 'cancelled' });
  await Promise.resolve();
  const forgotten = provider.disconnect();
  release();
  await rejected;
  await forgotten;
  assert.equal(provider.connected, false);
  assert.equal(saved.store.value, null);
});

test('unavailable handle persistence does not prevent a usable OS folder connection', async () => {
  const saved = savedFolder('granted');
  const provider = new LocalDirectoryProvider({
    handleStore: {
      get: async () => {
        throw new Error('storage blocked');
      },
      put: async () => {
        throw new Error('storage blocked');
      },
      clear: async () => {},
    },
    windowImpl: { showDirectoryPicker: async () => saved.handle },
  });
  await provider.initialize();
  await provider.connect();
  assert.equal(provider.connected, true);
});

test('device handles use a separate IndexedDB store and explicit forgetting survives reopen', async () => {
  const options = { indexedDBImpl: indexedDB, name: `device-test-${crypto.randomUUID()}` };
  const store = new DirectoryHandleStore(options);
  // fake-indexeddb preserves cloneable descriptors; browsers additionally clone actual FileSystemHandles.
  const descriptor = { kind: 'directory', name: 'Documents' };
  await store.put(descriptor);
  store.close();
  const reopened = new DirectoryHandleStore(options);
  assert.deepEqual(await reopened.get(), descriptor);
  await reopened.clear();
  reopened.close();
  const forgotten = new DirectoryHandleStore(options);
  assert.equal(await forgotten.get(), undefined);
  forgotten.close();
});

test('unsupported directory APIs expose OS Files and pre-cancelled picks never open UI', async () => {
  const provider = new LocalDirectoryProvider({ windowImpl: {} });
  assert.equal(provider.available, false);
  assert.equal(provider.permission, 'unavailable');
  await provider.initialize();
  await assert.rejects(
    provider.connect(),
    (error) => error.kind === 'unsupported' && error.message.includes('System Files'),
  );
  const system = new SystemFilesProvider({
    windowImpl: {
      showSaveFilePicker() {
        throw new Error('Should not open');
      },
    },
  });
  assert.equal(system.label, 'System Files');
  const abort = new AbortController();
  abort.abort();
  await assert.rejects(system.prepareWrite({ signal: abort.signal }), { kind: 'cancelled' });
});
