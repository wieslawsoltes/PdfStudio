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
  sortedItems,
  paged,
} from './contracts.js';
const stamp = () => ({ revision: crypto.randomUUID(), modifiedTime: new Date().toISOString() });
/** IndexedDB file workspace. Metadata and blobs commit in one atomic transaction. */
export class WorkspaceProvider {
  constructor({
    indexedDBImpl = globalThis.indexedDB,
    name = 'pdf-studio-file-workspace-v1',
  } = {}) {
    this.id = 'workspace';
    this.label = 'Browser workspace';
    this.mode = 'workspace';
    this.factory = indexedDBImpl;
    this.name = name;
    this.db = null;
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
    });
    this.message =
      'Files are stored in this browser’s IndexedDB. Export portable copies before clearing site data.';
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
    this.db = await new Promise((resolve, reject) => {
      const request = this.factory.open(this.name, 1);
      request.onupgradeneeded = () => {
        request.result.createObjectStore('entries', { keyPath: 'id' });
        request.result.createObjectStore('blobs');
      };
      request.onsuccess = () => resolve(request.result);
      request.onerror = () =>
        reject(
          new StorageError(
            'storage_unavailable',
            'Browser workspace storage could not be opened.',
            { cause: request.error },
          ),
        );
    });
    this.db.onversionchange = () => {
      this.db.close();
      this.db = null;
    };
  }
  disconnect() {
    this.db?.close();
    this.db = null;
  }
  transaction(mode, operation, { signal } = {}) {
    checkSignal(signal);
    if (!this.db) throw new StorageError('not_connected', 'Open the browser workspace first.');
    return new Promise((resolve, reject) => {
      const tx = this.db.transaction(['entries', 'blobs'], mode),
        entries = tx.objectStore('entries'),
        blobs = tx.objectStore('blobs');
      let result, failure;
      const abort = () => {
        try {
          tx.abort();
        } catch {}
      };
      signal?.addEventListener('abort', abort, { once: true });
      tx.oncomplete = () => {
        signal?.removeEventListener('abort', abort);
        resolve(result);
      };
      tx.onerror = tx.onabort = () => {
        signal?.removeEventListener('abort', abort);
        reject(
          failure ||
            (signal?.aborted
              ? new StorageError('cancelled', 'Storage operation cancelled.')
              : new StorageError(
                  tx.error?.name === 'QuotaExceededError' ? 'quota' : 'storage_unavailable',
                  'Browser workspace operation failed.',
                  { cause: tx.error },
                )),
        );
      };
      const request = entries.getAll();
      request.onsuccess = () => {
        try {
          const all = request.result,
            resultOrRequest = operation(all, entries, blobs);
          if (
            resultOrRequest &&
            typeof resultOrRequest === 'object' &&
            'onsuccess' in resultOrRequest
          ) {
            resultOrRequest.onsuccess = () => {
              result = resultOrRequest.result;
            };
          } else result = resultOrRequest;
        } catch (error) {
          failure = error;
          tx.abort();
        }
      };
    });
  }
  async list({ parentId = ROOT, query = '', cursor = null, signal } = {}) {
    return this.transaction(
      'readonly',
      (all) => {
        this.parent(all, parentId);
        const term = query.toLocaleLowerCase();
        return paged(
          sortedItems(
            all
              .filter(
                (item) =>
                  item.parentId === parentId &&
                  (!term || item.name.toLocaleLowerCase().includes(term)),
              )
              .map(itemMetadata),
          ),
          cursor,
        );
      },
      { signal },
    );
  }
  async metadata(id, options = {}) {
    if (id === ROOT)
      return itemMetadata({
        id: ROOT,
        providerId: this.id,
        name: 'Browser workspace',
        kind: 'folder',
      });
    return this.transaction('readonly', (all) => itemMetadata(this.entry(all, id)), options);
  }
  async read(id, options = {}) {
    const blob = await this.transaction(
      'readonly',
      (all, _, blobs) => {
        const item = this.entry(all, id);
        if (item.kind !== 'file') throw new StorageError('invalid', 'Choose a file.');
        assertRevision(item, options.expectedRevision);
        return blobs.get(id);
      },
      options,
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
      (all, entries, blobs) => {
        const parentId = options.parentId || ROOT;
        this.parent(all, parentId);
        let existing = options.existingId
          ? this.entry(all, options.existingId)
          : all.find((item) => item.parentId === parentId && item.name === options.name);
        if (existing) {
          assertRevision(existing, options.expectedRevision);
          if (existing.kind === 'folder') throw conflict('A folder already has this name.');
          if (!options.existingId && options.conflictBehavior !== 'replace') throw conflict();
        }
        const value = {
          id: existing?.id || crypto.randomUUID(),
          providerId: this.id,
          name: existing?.name || options.name,
          kind: 'file',
          parentId: existing?.parentId || parentId,
          mimeType: options.mimeType || blob.type || 'application/octet-stream',
          size: blob.size,
          ...stamp(),
        };
        entries.put(value);
        blobs.put(blob, value.id);
        return itemMetadata(value);
      },
      options,
    );
    progress(options.onProgress, blob.size, blob.size);
    return item;
  }
  async createFolder(name, { parentId = ROOT, signal } = {}) {
    validateName(name);
    return this.transaction(
      'readwrite',
      (all, entries) => {
        this.parent(all, parentId);
        if (all.some((item) => item.parentId === parentId && item.name === name)) throw conflict();
        const item = {
          id: crypto.randomUUID(),
          providerId: this.id,
          name,
          kind: 'folder',
          parentId,
          size: 0,
          mimeType: '',
          ...stamp(),
        };
        entries.put(item);
        return itemMetadata(item);
      },
      { signal },
    );
  }
  async rename(id, name, options = {}) {
    validateName(name);
    return this.transaction(
      'readwrite',
      (all, entries) => {
        const item = this.entry(all, id);
        assertRevision(item, options.expectedRevision);
        if (
          all.some(
            (other) => other.id !== id && other.parentId === item.parentId && other.name === name,
          )
        )
          throw conflict();
        const changed = { ...item, name, ...stamp() };
        entries.put(changed);
        return itemMetadata(changed);
      },
      options,
    );
  }
  async move(id, parentId, options = {}) {
    return this.transaction(
      'readwrite',
      (all, entries) => {
        const item = this.entry(all, id);
        assertRevision(item, options.expectedRevision);
        this.parent(all, parentId);
        let current = parentId;
        for (let count = 0; current !== ROOT && count <= all.length; count++) {
          if (current === id)
            throw new StorageError(
              'invalid',
              'A folder cannot be moved into itself or its descendants.',
            );
          current = this.entry(all, current).parentId;
        }
        if (current !== ROOT) throw new StorageError('invalid', 'Invalid folder hierarchy.');
        if (
          all.some(
            (other) => other.id !== id && other.parentId === parentId && other.name === item.name,
          )
        )
          throw conflict();
        const changed = { ...item, parentId, ...stamp() };
        entries.put(changed);
        return itemMetadata(changed);
      },
      options,
    );
  }
  async delete(id, options = {}) {
    return this.transaction(
      'readwrite',
      (all, entries, blobs) => {
        const item = this.entry(all, id);
        assertRevision(item, options.expectedRevision);
        const remove = new Set([id]);
        for (let changed = true; changed; ) {
          changed = false;
          for (const entry of all)
            if (remove.has(entry.parentId) && !remove.has(entry.id)) {
              remove.add(entry.id);
              changed = true;
            }
        }
        for (const key of remove) {
          entries.delete(key);
          blobs.delete(key);
        }
      },
      options,
    );
  }
  entry(all, id) {
    const item = all.find((value) => value.id === id);
    if (!item) throw new StorageError('not_found', 'The workspace item no longer exists.');
    return item;
  }
  parent(all, id) {
    if (id === ROOT) return;
    const item = this.entry(all, id);
    if (item.kind !== 'folder')
      throw new StorageError('invalid', 'The destination is not a folder.');
  }
}
