import {
  StorageError,
  ROOT,
  checkSignal,
  cancelled,
  itemMetadata,
  validateName,
  validateBlob,
  requireReplacement,
  sortedItems,
} from './contracts.js';
import { OAuthBroker } from './oauth.js';
import { WorkspaceProvider } from './workspace.js';
import { LocalDirectoryProvider, SystemFilesProvider } from './local.js';
import { GoogleDriveProvider } from './google-drive.js';
import { DropboxProvider } from './dropbox.js';
import { OneDriveProvider } from './onedrive.js';
export { StorageError } from './contracts.js';
export { OAuthBroker, createPkce } from './oauth.js';
export { WorkspaceProvider } from './workspace.js';
export { LocalDirectoryProvider, SystemFilesProvider } from './local.js';
export { GoogleDriveProvider } from './google-drive.js';
export { DropboxProvider } from './dropbox.js';
export { OneDriveProvider } from './onedrive.js';
const CONFIG_KEY = 'pdf-studio-storage-public-config-v1';
const cloudIds = ['google-drive', 'dropbox', 'onedrive'];
function cleanConfig(value = {}) {
  if (
    !value ||
    typeof value !== 'object' ||
    Object.keys(value).some((key) => /secret|token|password/i.test(key))
  )
    throw new StorageError(
      'invalid',
      'Storage configuration accepts public client IDs only; never include a secret or token.',
    );
  return {
    clientId: String(value.clientId || '')
      .trim()
      .slice(0, 300),
    tenant: String(value.tenant || 'common')
      .trim()
      .slice(0, 254),
    ...(value.redirectUri ? { redirectUri: String(value.redirectUri) } : {}),
  };
}

/** UI-independent file browser and transfer coordinator. Construct once per tab. */
export class StorageManager {
  constructor({
    config = {},
    onChange = () => {},
    fetchImpl = globalThis.fetch,
    windowImpl = globalThis.window,
    documentImpl = globalThis.document,
    indexedDBImpl = globalThis.indexedDB,
    localStorageImpl,
    auth,
    providers,
  } = {}) {
    this.onChange = onChange;
    this.localStorage = localStorageImpl;
    try {
      this.localStorage ??= windowImpl?.localStorage;
    } catch {}
    let stored = {};
    try {
      stored = JSON.parse(this.localStorage?.getItem(CONFIG_KEY) || '{}');
    } catch {}
    this.config = {};
    for (const id of cloudIds) this.config[id] = cleanConfig(config[id] || stored[id] || {});
    this.auth =
      auth ||
      new OAuthBroker({ windowImpl, documentImpl, fetchImpl, onChange: () => this.publish() });
    const dependency = { auth: this.auth, fetchImpl };
    this.providers = new Map(
      (
        providers || [
          new WorkspaceProvider({ indexedDBImpl }),
          new LocalDirectoryProvider({ windowImpl }),
          new GoogleDriveProvider(dependency),
          new DropboxProvider(dependency),
          new OneDriveProvider(dependency),
          new SystemFilesProvider({ windowImpl, documentImpl }),
        ]
      ).map((provider) => [provider.id, provider]),
    );
    this.activeProvider = 'workspace';
    this.folder = this.providers.get('workspace')?.root() || { id: ROOT, name: 'Files' };
    this.breadcrumbs = [this.folder];
    this.items = [];
    this.selectedId = null;
    this.query = '';
    this.cursor = null;
    this.busy = false;
    this.progress = 0;
    this.status = 'Choose a storage location';
    this.error = null;
    this.operation = null;
    this.known = new Map();
    this.parentAliases = new Map();
  }
  snapshot() {
    return {
      providers: [...this.providers.values()].map((provider) => ({
        id: provider.id,
        label: provider.label,
        mode: provider.mode === 'cloud' ? 'oauth' : provider.mode,
        configured: provider.mode !== 'cloud' || !!this.config[provider.id]?.clientId,
        connected: !!provider.connected,
        capabilities: { ...provider.capabilities },
        message: provider.message || '',
        ...(provider.mode === 'cloud'
          ? {
              clientId: this.config[provider.id]?.clientId || '',
              tenant: this.config[provider.id]?.tenant || 'common',
            }
          : {}),
      })),
      activeProvider: this.activeProvider,
      folder: { ...this.folder },
      breadcrumbs: this.breadcrumbs.map((item) => ({ ...item })),
      items: this.items.map((item) => itemMetadata(item)),
      selectedId: this.selectedId,
      query: this.query,
      canLoadMore: !!this.cursor,
      busy: this.busy,
      progress: this.progress,
      status: this.status,
      error: this.error,
    };
  }
  publish() {
    this.onChange(this.snapshot());
  }
  provider(id = this.activeProvider) {
    const provider = this.providers.get(id);
    if (!provider) throw new StorageError('invalid', 'Unknown storage location.');
    return provider;
  }
  rememberItem(value, parentId) {
    const item = { ...value, ...itemMetadata(value) };
    const parentKey = `${this.activeProvider}:${item.parentId}`;
    if (parentId != null && item.parentId !== ROOT && item.parentId !== parentId) {
      this.parentAliases.set(parentKey, parentId);
    }
    if (item.kind === 'folder' && item.path)
      this.parentAliases.set(`${this.activeProvider}:${item.path}`, item.id);
    while (this.parentAliases.size > 5000)
      this.parentAliases.delete(this.parentAliases.keys().next().value);
    item.parentId = parentId ?? this.parentAliases.get(parentKey) ?? item.parentId;
    const key = `${this.activeProvider}:${item.id}`;
    this.known.delete(key);
    this.known.set(key, item);
    while (this.known.size > 5000) this.known.delete(this.known.keys().next().value);
    return item;
  }
  updateVisible(item) {
    this.items = this.items.filter((value) => value.id !== item.id);
    if (
      item.parentId === this.folder.id &&
      (!this.query || item.name.toLocaleLowerCase().includes(this.query.toLocaleLowerCase()))
    ) {
      this.items = sortedItems([...this.items, item]);
      this.selectedId = item.id;
    } else if (this.selectedId === item.id) this.selectedId = null;
  }
  async initialize() {
    try {
      await this.provider('workspace').connect();
      if (this.activeProvider === 'workspace') await this.refresh();
    } catch (error) {
      this.error = error.message;
      this.status = 'Browser workspace unavailable; choose another location';
      this.publish();
    }
    if (this.config['google-drive'].clientId)
      void this.auth
        .prepareGoogle()
        .then(() => this.publish())
        .catch((error) => {
          this.status = error.message;
          this.publish();
        });
  }
  configure(providerId, value) {
    if (!cloudIds.includes(providerId))
      throw new StorageError('invalid', 'This location does not require OAuth configuration.');
    if (this.busy)
      throw new StorageError('busy', 'Finish or cancel the current storage operation first.');
    this.config[providerId] = cleanConfig(value);
    this.auth.disconnect(providerId);
    try {
      this.localStorage?.setItem(CONFIG_KEY, JSON.stringify(this.config));
    } catch {}
    this.status = 'Public application settings saved';
    this.error = null;
    this.publish();
    if (providerId === 'google-drive' && this.config[providerId].clientId)
      void this.auth
        .prepareGoogle()
        .then(() => this.publish())
        .catch((error) => {
          this.error = error.message;
          this.publish();
        });
  }
  selectProvider(id) {
    if (this.busy)
      throw new StorageError('busy', 'Finish or cancel the current storage operation first.');
    const provider = this.provider(id);
    this.activeProvider = id;
    this.folder = provider.root();
    this.breadcrumbs = [this.folder];
    this.items = [];
    this.selectedId = null;
    this.cursor = null;
    this.query = '';
    this.error = null;
    this.status = provider.message || '';
    this.publish();
    return provider.connected ? this.refresh() : Promise.resolve();
  }
  connect(id = this.activeProvider) {
    if (id !== this.activeProvider) {
      if (this.busy) throw new StorageError('busy', 'Finish the current operation first.');
      this.activeProvider = id;
      this.folder = this.provider(id).root();
      this.breadcrumbs = [this.folder];
      this.items = [];
      this.selectedId = null;
      this.query = '';
      this.cursor = null;
    }
    const provider = this.provider(id);
    return this.run(`Connecting to ${provider.label}…`, async (options) => {
      // The first call stays synchronous through to window.open / requestAccessToken / file picker.
      if (provider.mode === 'cloud') await this.auth.connect(id, this.config[id], options);
      else await provider.connect(options);
      checkSignal(options.signal);
      this.folder = provider.root();
      this.breadcrumbs = [this.folder];
      await this.load(options);
      this.status = `Connected to ${provider.label}`;
    });
  }
  disconnect(id = this.activeProvider) {
    this.cancel();
    const provider = this.provider(id);
    if (provider.mode === 'cloud') this.auth.disconnect(id);
    else provider.disconnect?.();
    if (id === this.activeProvider) {
      this.items = [];
      this.selectedId = null;
      this.cursor = null;
      this.folder = provider.root();
      this.breadcrumbs = [this.folder];
    }
    this.status = `Disconnected from ${provider.label}`;
    this.publish();
  }
  refresh() {
    return this.run('Loading files…', (options) => this.load(options));
  }
  search(query) {
    if (this.busy) throw new StorageError('busy', 'Finish the current operation first.');
    this.query = String(query || '').slice(0, 1000);
    return this.refresh();
  }
  select(id) {
    if (id != null && !this.items.some((item) => item.id === id))
      throw new StorageError('not_found', 'This file is no longer in the listing.');
    this.selectedId = id;
    this.publish();
  }
  openFolder(value) {
    const id = typeof value === 'string' ? value : value?.id;
    return this.run('Opening folder…', async (options) => {
      const provider = this.provider(),
        item =
          id === ROOT
            ? { ...provider.root(), kind: 'folder' }
            : this.items.find((item) => item.id === id) || (await provider.metadata(id, options));
      if (item.kind !== 'folder') throw new StorageError('invalid', 'Choose a folder.');
      this.folder = { id: item.id, name: item.name };
      const previous = this.breadcrumbs.findIndex((crumb) => crumb.id === id);
      this.breadcrumbs =
        previous >= 0
          ? this.breadcrumbs.slice(0, previous + 1)
          : [...this.breadcrumbs, this.folder];
      this.query = '';
      this.selectedId = null;
      await this.load(options);
    });
  }
  up() {
    return this.breadcrumbs.length > 1
      ? this.openFolder(this.breadcrumbs.at(-2).id)
      : Promise.resolve();
  }
  loadMore() {
    if (!this.cursor) return Promise.resolve();
    return this.run('Loading more files…', (options) => this.load(options, true));
  }
  async load(options, append = false) {
    const provider = this.provider();
    if (!provider.connected)
      throw new StorageError(
        'not_connected',
        provider.mode === 'cloud'
          ? 'Connect to this storage provider first.'
          : 'Choose this location first.',
      );
    const page = await provider.list({
      parentId: this.folder.id,
      query: this.query,
      cursor: append ? this.cursor : null,
      ...options,
    });
    checkSignal(options.signal);
    // A direct folder listing proves parent identity, including Drive/Graph's
    // root alias and Dropbox's path metadata versus immutable folder IDs.
    const items = page.items.map((item) =>
      this.rememberItem(item, this.query ? undefined : this.folder.id),
    );
    this.items = append
      ? [
          ...this.items,
          ...items.filter((item) => !this.items.some((existing) => existing.id === item.id)),
        ]
      : items;
    this.cursor = page.cursor || null;
    if (!this.items.some((item) => item.id === this.selectedId)) this.selectedId = null;
    this.status = `${this.items.length} item${this.items.length === 1 ? '' : 's'}`;
    this.publish();
  }
  readSelected(options = {}) {
    if (!this.selectedId)
      return Promise.reject(new StorageError('invalid', 'Select a file to open.'));
    return this.read(this.selectedId, options);
  }
  read(id, options = {}) {
    return this.run(
      'Downloading file…',
      async (transfer) => {
        const provider = this.provider(),
          item = this.rememberItem(await provider.metadata(id, transfer));
        if (item.kind === 'folder')
          throw new StorageError('invalid', 'Open this folder to choose a file.');
        const blob = await provider.read(id, {
          ...transfer,
          expectedRevision: item.revision || undefined,
        });
        checkSignal(transfer.signal);
        this.status = `Opened ${item.name}`;
        return { blob, item };
      },
      options,
    );
  }
  prepareWrite(options = {}) {
    const provider = this.provider();
    if (!provider.prepareWrite) return Promise.resolve(null);
    return this.run(
      'Choose a save destination…',
      (transfer) => provider.prepareWrite({ ...options, ...transfer }),
      options,
    );
  }
  write(blob, options = {}) {
    validateBlob(blob);
    validateName(options.name);
    requireReplacement(options);
    return this.run(
      'Saving file…',
      async (transfer) => {
        const provider = this.provider();
        const result = await provider.write(blob, {
          parentId: this.folder.id,
          conflictBehavior: 'fail',
          ...options,
          ...transfer,
        });
        checkSignal(transfer.signal);
        // A confirmed commit is the save result. A subsequent listing failure
        // must not lose its new revision and invite an ambiguous retry.
        const item =
          result.delivery === 'download'
            ? result
            : this.rememberItem(
                result,
                options.existingId ? undefined : options.parentId || this.folder.id,
              );
        if (item.delivery !== 'download') this.updateVisible(item);
        this.status =
          item.delivery === 'download'
            ? 'Download started. Choose a Files destination in your browser.'
            : `Saved ${item.name}`;
        return item;
      },
      options,
    );
  }
  createFolder(name) {
    return this.run('Creating folder…', async (options) => {
      const provider = this.provider();
      if (!provider.capabilities.createFolder)
        throw new StorageError('unsupported', 'This location does not support creating folders.');
      const item = this.rememberItem(
        await provider.createFolder(name, { parentId: this.folder.id, ...options }),
        this.folder.id,
      );
      this.updateVisible(item);
      this.status = `Created ${item.name}`;
      return item;
    });
  }
  rename(id, name) {
    return this.mutate('Renaming file…', 'rename', id, [name]);
  }
  move(id, parentId) {
    return this.mutate('Moving file…', 'move', id, [parentId]);
  }
  delete(id) {
    return this.mutate('Deleting file…', 'delete', id, []);
  }
  mutate(label, method, id, args) {
    return this.run(label, async (options) => {
      const provider = this.provider();
      if (!provider.capabilities[method])
        throw new StorageError('unsupported', 'This operation is not supported in this location.');
      const known = this.known.get(`${this.activeProvider}:${id}`);
      const result = await provider[method](id, ...args, {
        ...options,
        expectedRevision: known?.revision || undefined,
      });
      checkSignal(options.signal);
      if (method === 'delete') {
        this.items = this.items.filter((item) => item.id !== id);
        this.known.delete(`${this.activeProvider}:${id}`);
        if (this.selectedId === id) this.selectedId = null;
        this.status = `Deleted ${known?.name || 'item'}`;
        return result;
      }
      const item = this.rememberItem(result, method === 'move' ? args[0] : undefined);
      this.updateVisible(item);
      this.status = `${method === 'move' ? 'Moved' : 'Renamed'} ${item.name}`;
      return item;
    });
  }
  cancel() {
    this.operation?.abort();
  }
  run(label, action, external = {}) {
    if (this.busy)
      return Promise.reject(
        new StorageError('busy', 'Finish or cancel the current storage operation first.'),
      );
    checkSignal(external.signal);
    const controller = new AbortController(),
      abort = () => controller.abort();
    external.signal?.addEventListener('abort', abort, { once: true });
    this.operation = controller;
    this.busy = true;
    this.error = null;
    this.progress = 0;
    this.status = label;
    this.publish();
    const transfer = {
      signal: controller.signal,
      onProgress: (value) => {
        if (controller.signal.aborted) return;
        this.progress = Math.max(0, Math.min(1, Number(value.fraction) || 0));
        external.onProgress?.(value);
        this.publish();
      },
    };
    return (async () => {
      try {
        const result = await action(transfer);
        checkSignal(controller.signal);
        return result;
      } catch (error) {
        const normalized =
          controller.signal.aborted || error?.name === 'AbortError'
            ? cancelled()
            : error instanceof StorageError
              ? error
              : new StorageError('request_failed', error?.message || String(error), {
                  cause: error,
                });
        this.error = normalized.kind === 'cancelled' ? null : normalized.message;
        this.status = normalized.message;
        throw normalized;
      } finally {
        external.signal?.removeEventListener('abort', abort);
        this.operation = null;
        this.busy = false;
        this.progress = 0;
        this.publish();
      }
    })();
  }
}
