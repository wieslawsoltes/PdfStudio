import { StorageError } from './contracts.js';

/** Stores only user-selected filesystem handles; permissions stay owned by the browser. */
export class DirectoryHandleStore {
  constructor({
    indexedDBImpl = globalThis.indexedDB,
    name = 'pdf-studio-device-handles-v1',
  } = {}) {
    this.factory = indexedDBImpl;
    this.name = name;
    this.db = null;
    this.opening = null;
  }
  open() {
    if (this.db) return Promise.resolve(this.db);
    if (this.opening) return this.opening;
    if (!this.factory)
      return Promise.reject(new StorageError('unsupported', 'Remembering folders is unavailable.'));
    this.opening = new Promise((resolve, reject) => {
      let settled = false;
      const request = this.factory.open(this.name, 1);
      request.onupgradeneeded = () => request.result.createObjectStore('handles');
      request.onblocked = request.onerror = () => {
        settled = true;
        reject(
          new StorageError('storage_unavailable', 'The folder connection could not be remembered.'),
        );
      };
      request.onsuccess = () => {
        if (settled) {
          request.result.close();
          return;
        }
        this.db = request.result;
        this.db.onversionchange = () => {
          this.db?.close();
          this.db = null;
        };
        resolve(this.db);
      };
    }).finally(() => {
      this.opening = null;
    });
    return this.opening;
  }
  async operation(mode, action) {
    const db = await this.open();
    return new Promise((resolve, reject) => {
      const transaction = db.transaction('handles', mode);
      let result;
      const request = action(transaction.objectStore('handles'));
      request.onsuccess = () => {
        result = request.result;
      };
      transaction.oncomplete = () => resolve(result);
      transaction.onabort = transaction.onerror = () =>
        reject(
          new StorageError('storage_unavailable', 'The folder connection could not be remembered.'),
        );
    });
  }
  get() {
    return this.operation('readonly', (store) => store.get('directory'));
  }
  put(handle) {
    return this.operation('readwrite', (store) => store.put(handle, 'directory'));
  }
  clear() {
    return this.operation('readwrite', (store) => store.delete('directory'));
  }
  close() {
    this.db?.close();
    this.db = null;
  }
}
