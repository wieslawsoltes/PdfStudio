import { databaseTransaction, requestValue } from './browser-database.js';

const MAX_RECORD_BYTES = 8 * 1024 * 1024;
const validId = (id) =>
  typeof id === 'string' && id.length > 0 && id.length <= 256 && !/[\u0000-\u001f]/.test(id);

/** Durable metadata only. Originals and resulting documents remain in AssetStore.
 * A revision lease prevents two tabs from advancing the same workflow journal. */
export class WorkflowStore {
  constructor({ indexedDB = globalThis.indexedDB, name = 'pdf-studio-workflows-v1' } = {}) {
    this.indexedDB = indexedDB;
    this.name = name;
    this.database = null;
    this.opening = null;
    this.leases = new Map();
  }
  async open() {
    if (this.database) return this.database;
    if (!this.indexedDB)
      throw new Error('Workflow recovery storage is unavailable in this browser.');
    if (!this.opening)
      this.opening = new Promise((resolve, reject) => {
        const request = this.indexedDB.open(this.name, 1);
        request.onupgradeneeded = () => {
          const runs = request.result.createObjectStore('runs', { keyPath: 'id' });
          runs.createIndex('modified', 'modified');
          request.result.createObjectStore('recipes', { keyPath: 'id' });
        };
        request.onerror = () => reject(request.error);
        request.onblocked = () =>
          reject(new Error('Close the other Pdf Studio tab to upgrade workflow storage.'));
        request.onsuccess = () => {
          this.database = request.result;
          this.database.onversionchange = () => {
            this.database?.close();
            this.database = null;
            this.opening = null;
          };
          resolve(this.database);
        };
      }).catch((error) => {
        this.opening = null;
        throw error;
      });
    return this.opening;
  }
  async load(id) {
    if (!validId(id)) throw new Error('Invalid workflow identity.');
    const database = await this.open();
    const record = await databaseTransaction(database, ['runs'], 'readonly', (tx) =>
      requestValue(tx.objectStore('runs').get(id)),
    );
    if (record) this.leases.set(id, record.revision);
    return record || null;
  }
  async save(value) {
    if (!validId(value?.id) || JSON.stringify(value).length > MAX_RECORD_BYTES)
      throw new Error('Workflow metadata is invalid or exceeds the recovery limit.');
    const database = await this.open(),
      expected = this.leases.get(value.id);
    const record = await databaseTransaction(database, ['runs'], 'readwrite', async (tx) => {
      const store = tx.objectStore('runs'),
        before = await requestValue(store.get(value.id));
      if (before ? before.revision !== expected : expected !== undefined)
        throw new Error(
          'This workflow changed in another tab. Reopen its saved state before continuing.',
        );
      const next = { ...value, modified: Date.now(), revision: crypto.randomUUID() };
      store.put(next);
      return next;
    });
    this.leases.set(record.id, record.revision);
    return record;
  }
  async list(limit = 40) {
    if (!Number.isInteger(limit) || limit < 1 || limit > 100)
      throw new Error('Invalid workflow history limit.');
    const database = await this.open();
    return databaseTransaction(
      database,
      ['runs'],
      'readonly',
      (tx) =>
        new Promise((resolve, reject) => {
          const result = [],
            request = tx.objectStore('runs').index('modified').openCursor(null, 'prev');
          request.onerror = () => reject(request.error);
          request.onsuccess = () => {
            const cursor = request.result;
            if (!cursor || result.length === limit) return resolve(result);
            const { id, title, templateId, documentId, status, modified, resultCount } =
              cursor.value;
            result.push({ id, title, templateId, documentId, status, modified, resultCount });
            cursor.continue();
          };
        }),
    );
  }
  async recipes() {
    const database = await this.open();
    return databaseTransaction(database, ['recipes'], 'readonly', (tx) =>
      requestValue(tx.objectStore('recipes').getAll(undefined, 100)),
    );
  }
  async saveRecipe(id, recipe) {
    if (!validId(id) || JSON.stringify(recipe).length > 64 * 1024)
      throw new Error('The saved workflow recipe is too large.');
    const database = await this.open();
    return databaseTransaction(database, ['recipes'], 'readwrite', async (tx) => {
      const store = tx.objectStore('recipes');
      if (!(await requestValue(store.get(id))) && (await requestValue(store.count())) >= 100)
        throw new Error(
          'This browser already contains 100 workflow recipes. Replace an existing recipe.',
        );
      store.put({ id, recipe, modified: Date.now() });
      return id;
    });
  }
  close() {
    this.database?.close();
    this.database = null;
    this.opening = null;
  }
}
