import {
  ROOT,
  capabilities,
  itemMetadata,
  validateName,
  validateBlob,
  requireReplacement,
  assertRevision,
  conflict,
  StorageError,
  checkSignal,
  progress,
} from './contracts.js';
import {
  browserStorageInfo,
  databaseTransaction,
  indexPage,
  requestBrowserPersistence,
  requestValue,
} from '../browser-database.js';
import {
  WORKSPACE_VERSION,
  indexedEntry,
  upgradeWorkspace,
  findEntry,
  requireParent,
  subtree,
  decodeCursor,
  encodeCursor,
} from './workspace-database.js';

const stamp = () => ({ revision: crypto.randomUUID(), modifiedTime: new Date().toISOString() });
/** Indexed metadata and transfer blobs commit together; browsing never reads blobs. */
export class WorkspaceProvider {
  constructor({
    indexedDBImpl = globalThis.indexedDB,
    name = 'pdf-studio-file-workspace-v1',
    navigatorImpl = globalThis.navigator,
  } = {}) {
    this.id = 'workspace';
    this.label = 'Browser workspace';
    this.mode = 'workspace';
    this.factory = indexedDBImpl;
    this.name = name;
    this.db = null;
    this.storage = navigatorImpl?.storage;
    this.capabilities = capabilities({
      list: true,
      search: true,
      read: true,
      write: true,
      createFolder: true,
      rename: true,
      move: true,
      delete: true,
      conditionalWrite: true,
      favorites: true,
      trash: true,
    });
    this.message =
      'Files are stored on this device. Organize folders, keep favorites, and restore deleted files from Trash.';
  }
  get connected() {
    return !!this.db;
  }
  root() {
    return { id: ROOT, name: 'Browser workspace' };
  }
  async connect() {
    if (this.db) return;
    if (!this.factory)
      throw new StorageError(
        'unsupported',
        'This browser does not provide persistent workspace storage.',
      );
    const database = await new Promise((resolve, reject) => {
      const request = this.factory.open(this.name, WORKSPACE_VERSION);
      let blocked = false;
      request.onupgradeneeded = () => upgradeWorkspace(request.result, request.transaction);
      request.onblocked = () => {
        blocked = true;
        reject(
          new StorageError(
            'storage_unavailable',
            'Close other Pdf Studio tabs, then reconnect to upgrade the file workspace.',
          ),
        );
      };
      request.onsuccess = () => {
        if (blocked) request.result.close();
        else resolve(request.result);
      };
      request.onerror = () =>
        reject(
          new StorageError(
            'storage_unavailable',
            'Browser workspace storage could not be opened.',
            { cause: request.error },
          ),
        );
    });
    if (this.db) {
      database.close();
      return;
    }
    this.db = database;
    database.onversionchange = () => {
      database.close();
      if (this.db === database) this.db = null;
    };
  }
  disconnect() {
    this.db?.close();
    this.db = null;
  }
  async transaction(mode, operation, { signal, blobs = false } = {}) {
    checkSignal(signal);
    if (!this.db) throw new StorageError('not_connected', 'Open the browser workspace first.');
    try {
      return await databaseTransaction(
        this.db,
        blobs ? ['entries', 'blobs'] : ['entries'],
        mode,
        (transaction) =>
          operation(
            transaction.objectStore('entries'),
            blobs ? transaction.objectStore('blobs') : null,
          ),
        { signal },
      );
    } catch (error) {
      if (error instanceof StorageError) throw error;
      throw new StorageError(
        signal?.aborted || error?.name === 'AbortError'
          ? 'cancelled'
          : error?.name === 'QuotaExceededError'
            ? 'quota'
            : error?.name === 'ConstraintError'
              ? 'conflict'
              : 'storage_unavailable',
        error?.name === 'QuotaExceededError'
          ? 'This device has insufficient browser storage. Export or remove files, then try again.'
          : error?.name === 'ConstraintError'
            ? 'A file or folder already has this name.'
            : signal?.aborted
              ? 'Storage operation cancelled.'
              : 'Browser workspace operation failed.',
        { cause: error },
      );
    }
  }
  async list({ parentId = ROOT, query = '', cursor = null, pageSize = 100, signal } = {}) {
    const term = String(query || '')
      .toLocaleLowerCase()
      .slice(0, 1000);
    const scope = JSON.stringify(['folder', parentId, term]),
      after = decodeCursor(cursor, scope);
    if (!Number.isInteger(pageSize) || pageSize < 1 || pageSize > 500)
      throw new StorageError('invalid', 'Invalid listing size.');
    return this.transaction(
      'readonly',
      async (entries) => {
        await requireParent(entries, parentId);
        const page = await indexPage(entries.index('parentSort'), {
          prefix: parentId,
          after,
          limit: pageSize,
          compare: (a, b) => this.factory.cmp(a, b),
          filter: (item) => !term || item.name.toLocaleLowerCase().includes(term),
        });
        return { items: page.items.map(itemMetadata), cursor: encodeCursor(page.lastKey, scope) };
      },
      { signal },
    );
  }
  async catalog({ view = 'recent', query = '', cursor = null, pageSize = 100, signal } = {}) {
    const configs = {
      recent: ['recent', 'prev'],
      favorites: ['favorite', 'next'],
      projects: ['category', 'next', 'project'],
      documents: ['category', 'next', 'pdf'],
      trash: ['trash', 'prev'],
    };
    if (!Object.hasOwn(configs, view)) throw new StorageError('invalid', 'Unknown workspace view.');
    if (!Number.isInteger(pageSize) || pageSize < 1 || pageSize > 500)
      throw new StorageError('invalid', 'Invalid listing size.');
    const [index, direction, prefix] = configs[view],
      term = String(query || '')
        .toLocaleLowerCase()
        .slice(0, 1000);
    const scope = JSON.stringify(['catalog', view, term]),
      after = decodeCursor(cursor, scope);
    return this.transaction(
      'readonly',
      async (entries) => {
        const page = await indexPage(entries.index(index), {
          prefix,
          direction,
          after,
          limit: pageSize,
          compare: (a, b) => this.factory.cmp(a, b),
          filter: (item) => !term || item.name.toLocaleLowerCase().includes(term),
        });
        return { items: page.items.map(itemMetadata), cursor: encodeCursor(page.lastKey, scope) };
      },
      { signal },
    );
  }
  metadata(id, options = {}) {
    if (id === ROOT)
      return Promise.resolve(
        itemMetadata({ id: ROOT, providerId: this.id, name: this.root().name, kind: 'folder' }),
      );
    return this.transaction(
      'readonly',
      async (entries) => itemMetadata(await findEntry(entries, id, options)),
      options,
    );
  }
  async read(id, options = {}) {
    const blob = await this.transaction(
      'readonly',
      async (entries, blobs) => {
        const item = await findEntry(entries, id);
        if (item.kind !== 'file') throw new StorageError('invalid', 'Choose a file.');
        assertRevision(item, options.expectedRevision);
        return requestValue(blobs.get(id));
      },
      { ...options, blobs: true },
    );
    if (!(blob instanceof Blob))
      throw new StorageError('not_found', 'The workspace file data is missing.');
    progress(options.onProgress, blob.size, blob.size);
    return blob;
  }
  async write(blob, options = {}) {
    validateBlob(blob);
    validateName(options.name);
    requireReplacement(options);
    const item = await this.transaction(
      'readwrite',
      async (entries, blobs) => {
        const parentId = options.parentId || ROOT;
        await requireParent(entries, parentId);
        const existing = options.existingId
          ? await findEntry(entries, options.existingId)
          : await requestValue(entries.index('name').get([parentId, options.name]));
        if (existing) {
          assertRevision(existing, options.expectedRevision);
          if (existing.kind === 'folder') throw conflict('A folder already has this name.');
          if (!options.existingId && options.conflictBehavior !== 'replace') throw conflict();
        }
        const value = indexedEntry({
          ...existing,
          id: existing?.id || crypto.randomUUID(),
          providerId: this.id,
          name: existing?.name || options.name,
          kind: 'file',
          parentId: existing?.parentId || parentId,
          mimeType: options.mimeType || blob.type || 'application/octet-stream',
          size: blob.size,
          ...stamp(),
        });
        entries.put(value);
        blobs.put(blob, value.id);
        return itemMetadata(value);
      },
      { ...options, blobs: true },
    );
    progress(options.onProgress, blob.size, blob.size);
    return item;
  }
  createFolder(name, { parentId = ROOT, signal } = {}) {
    validateName(name);
    return this.transaction(
      'readwrite',
      async (entries) => {
        await requireParent(entries, parentId);
        if ((await requestValue(entries.index('name').getKey([parentId, name]))) !== undefined)
          throw conflict();
        const item = indexedEntry({
          id: crypto.randomUUID(),
          providerId: this.id,
          name,
          kind: 'folder',
          parentId,
          size: 0,
          mimeType: '',
          ...stamp(),
        });
        entries.put(item);
        return itemMetadata(item);
      },
      { signal },
    );
  }
  rename(id, name, options = {}) {
    validateName(name);
    return this.transaction(
      'readwrite',
      async (entries) => {
        const item = await findEntry(entries, id);
        assertRevision(item, options.expectedRevision);
        const other = await requestValue(entries.index('name').getKey([item.parentId, name]));
        if (other !== undefined && other !== id) throw conflict();
        const changed = indexedEntry({ ...item, name, ...stamp() });
        entries.put(changed);
        return itemMetadata(changed);
      },
      options,
    );
  }
  move(id, parentId, options = {}) {
    return this.transaction(
      'readwrite',
      async (entries) => {
        const item = await findEntry(entries, id);
        assertRevision(item, options.expectedRevision);
        await requireParent(entries, parentId);
        const visited = new Set([id]);
        for (let current = parentId; current !== ROOT; ) {
          if (visited.has(current))
            throw new StorageError(
              'invalid',
              'A folder cannot be moved into itself or its descendants.',
            );
          visited.add(current);
          current = (await findEntry(entries, current)).parentId;
        }
        const other = await requestValue(entries.index('name').getKey([parentId, item.name]));
        if (other !== undefined && other !== id) throw conflict();
        const changed = indexedEntry({ ...item, parentId, ...stamp() });
        entries.put(changed);
        return itemMetadata(changed);
      },
      options,
    );
  }
  setFavorite(id, favorite, options = {}) {
    if (typeof favorite !== 'boolean')
      throw new StorageError('invalid', 'Favorite state must be true or false.');
    return this.transaction(
      'readwrite',
      async (entries) => {
        const item = await findEntry(entries, id),
          changed = indexedEntry({ ...item, favorite });
        entries.put(changed);
        return itemMetadata(changed);
      },
      options,
    );
  }
  markOpened(id, options = {}) {
    return this.transaction(
      'readwrite',
      async (entries) => {
        const item = await findEntry(entries, id),
          changed = indexedEntry({ ...item, openedTime: new Date().toISOString() });
        entries.put(changed);
        return itemMetadata(changed);
      },
      options,
    );
  }
  trash(id, options = {}) {
    return this.transaction(
      'readwrite',
      async (entries) => {
        const item = await findEntry(entries, id);
        assertRevision(item, options.expectedRevision);
        const time = new Date().toISOString();
        let root;
        for (const child of await subtree(entries, item)) {
          if (child.trashedAt) continue;
          const changed = indexedEntry({ ...child, trashedAt: time, trashRoot: id, ...stamp() });
          entries.put(changed);
          if (child.id === id) root = changed;
        }
        return itemMetadata(root);
      },
      options,
    );
  }
  restore(id, options = {}) {
    return this.transaction(
      'readwrite',
      async (entries) => {
        const item = await findEntry(entries, id, { allowTrash: true });
        assertRevision(item, options.expectedRevision);
        if (!item.trashedAt || item.trashRoot !== id)
          throw new StorageError('invalid', 'Choose a deleted item from Trash.');
        let parentId = options.parentId ?? item.parentId;
        if (options.parentId !== undefined) await requireParent(entries, parentId);
        else if (parentId !== ROOT) {
          const parent = await requestValue(entries.get(parentId));
          if (!parent || parent.trashedAt) parentId = ROOT;
        }
        if ((await requestValue(entries.index('name').getKey([parentId, item.name]))) !== undefined)
          throw conflict();
        let root;
        for (const child of await subtree(entries, item)) {
          if (child.trashRoot !== id) continue;
          const changed = indexedEntry({
            ...child,
            parentId: child.id === id ? parentId : child.parentId,
            trashedAt: null,
            trashRoot: null,
            ...stamp(),
          });
          entries.put(changed);
          if (child.id === id) root = changed;
        }
        return itemMetadata(root);
      },
      options,
    );
  }
  delete(id, options = {}) {
    return this.transaction(
      'readwrite',
      async (entries, blobs) => {
        const item = await findEntry(entries, id, { allowTrash: true });
        assertRevision(item, options.expectedRevision);
        if (options.requireTrash && !item.trashedAt)
          throw new StorageError(
            'invalid',
            'Move this item to Trash before deleting it permanently.',
          );
        for (const child of await subtree(entries, item)) {
          entries.delete(child.id);
          blobs.delete(child.id);
        }
      },
      { ...options, blobs: true },
    );
  }
  purge(id, options = {}) {
    return this.delete(id, { ...options, requireTrash: true });
  }
  async storageInfo() {
    const info = await browserStorageInfo(this.storage);
    if (!this.db) return { ...info, items: 0, trash: 0 };
    const counts = await this.transaction('readonly', async (entries) => {
      const [items, trash] = await Promise.all([
        requestValue(entries.index('parentSort').count()),
        requestValue(entries.index('trash').count()),
      ]);
      return { items, trash };
    });
    return { ...info, ...counts };
  }
  async requestPersistence() {
    await requestBrowserPersistence(this.storage);
    return this.storageInfo();
  }
}
