import { zip, unzip, strToU8, strFromU8 } from 'fflate';
import { validateDocument } from './model.js';
import { validateAnnotations } from './annotations.js';
import { ProjectDatabase, upgradeProjectLibrary } from './project-database.js';
import { browserStorageInfo, requestBrowserPersistence } from './browser-database.js';

const DB_NAME = 'pdf-studio-v1';
const MAX_ARCHIVE_BYTES = 512 * 1024 * 1024,
  MAX_MANIFEST_BYTES = 16 * 1024 * 1024;
const ASSET_ID = /^[a-zA-Z0-9-]{1,80}$/;
function validateProject(value) {
  const document = validateDocument(value);
  if (
    typeof document.id !== 'string' ||
    !document.id ||
    document.id.length > 200 ||
    /[\u0000-\u001f\u007f]/.test(document.id)
  )
    throw new Error('Invalid project identity.');
  for (const page of document.pages) {
    if (!ASSET_ID.test(page.sourceId) || (page.pdfSourceId && !ASSET_ID.test(page.pdfSourceId)))
      throw new Error('Invalid original asset identity.');
    if (page.pdfSourceId && (!Number.isInteger(page.pdfPage) || page.pdfPage < 0))
      throw new Error('Invalid original PDF page.');
    validateAnnotations(page.annotations);
    if (page.ocr.length > 100000) throw new Error('Too many recognized words in project.');
  }
  return document;
}
const assetIds = (document) =>
  new Set(document.pages.flatMap((page) => [page.sourceId, page.pdfSourceId].filter(Boolean)));

/** Originals are immutable blobs; history stores references instead of image copies. */
export class AssetStore {
  constructor({
    memoryLimit = 96 * 1024 * 1024,
    indexedDBImpl = globalThis.indexedDB,
    name = DB_NAME,
    navigatorImpl = globalThis.navigator,
  } = {}) {
    this.memory = new Map();
    this.memoryBytes = 0;
    this.memoryLimit = Math.max(0, memoryLimit);
    this.db = null;
    this.error = null;
    this.unsaved = new Set();
    this.factory = indexedDBImpl;
    this.name = name;
    this.storage = navigatorImpl?.storage;
    this.library = new ProjectDatabase({
      database: () => this.db,
      validate: validateProject,
      assetIds,
      compare: (a, b) => this.factory.cmp(a, b),
    });
  }
  remember(id, blob) {
    const previous = this.memory.get(id);
    if (previous) {
      this.memoryBytes -= previous.size;
      this.memory.delete(id);
    }
    this.memory.set(id, blob);
    this.memoryBytes += blob.size;
    // Only evict copies known to exist durably. Quota failures pin originals.
    for (const [key, value] of this.memory) {
      if (this.memoryBytes <= this.memoryLimit) break;
      if (this.unsaved.has(key)) continue;
      this.memory.delete(key);
      this.memoryBytes -= value.size;
    }
  }
  async open() {
    try {
      if (this.db) return this;
      if (!this.factory) throw new Error('Local browser storage is unavailable.');
      const request = this.factory.open(this.name, 2);
      request.onupgradeneeded = () =>
        upgradeProjectLibrary(request.result, request.transaction, validateProject);
      const database = await new Promise((resolve, reject) => {
        let blocked = false;
        request.onblocked = () => {
          blocked = true;
          reject(
            new Error('Close other Pdf Studio tabs, then reload to upgrade your project library.'),
          );
        };
        request.onsuccess = () => {
          if (blocked) request.result.close();
          else resolve(request.result);
        };
        request.onerror = () => reject(request.error);
      });
      if (this.db) {
        database.close();
        return this;
      }
      this.db = database;
      this.error = null;
      database.onversionchange = () => {
        database.close();
        if (this.db === database) this.db = null;
        this.error = new Error('Browser storage changed in another tab. Reload before continuing.');
      };
    } catch (error) {
      this.error = error;
    }
    return this;
  }
  async transaction(store, mode, operation) {
    if (!this.db) throw this.error || new Error('Local browser storage is unavailable.');
    return new Promise((resolve, reject) => {
      const tx = this.db.transaction(store, mode);
      let value, request;
      try {
        request = operation(tx.objectStore(store));
      } catch (error) {
        tx.abort();
        reject(error);
        return;
      }
      request.onsuccess = () => {
        value = request.result;
      };
      tx.oncomplete = () => resolve(value);
      tx.onerror = () => reject(tx.error || request.error);
      tx.onabort = () =>
        reject(tx.error || request.error || new Error('Storage transaction aborted.'));
    });
  }
  async put(blob, id = crypto.randomUUID()) {
    if (!(blob instanceof Blob) || !ASSET_ID.test(id))
      throw new Error('An image source must have a valid asset identity and file data.');
    if (this.memory.has(id)) throw new Error('An original image cannot be overwritten.');
    if (this.db) {
      try {
        await this.transaction('assets', 'readwrite', (store) => store.add(blob, id));
      } catch (error) {
        if (error?.name === 'ConstraintError')
          throw new Error('An original image cannot be overwritten.');
        this.error = error;
        this.unsaved.add(id);
      }
    } else this.unsaved.add(id);
    this.remember(id, blob);
    return id;
  }
  async get(id) {
    if (this.memory.has(id)) {
      const blob = this.memory.get(id);
      this.memory.delete(id);
      this.memory.set(id, blob);
      return blob;
    }
    const blob = await this.transaction('assets', 'readonly', (store) => store.get(id));
    if (!(blob instanceof Blob))
      throw new Error('An original image is missing. Open the saved project again.');
    this.remember(id, blob);
    return blob;
  }
  async save(document) {
    const snapshot = validateProject(structuredClone(document));
    if ([...assetIds(snapshot)].some((id) => this.unsaved.has(id)))
      throw new Error(
        'Some originals are only in memory. Save a project file before closing this tab.',
      );
    return this.library.save(snapshot);
  }
  async restore() {
    if (!this.db) return null;
    return this.library.restoreCurrent();
  }
  listProjects(options) {
    return this.library.list(options);
  }
  listProjectPage(options) {
    return this.library.page(options);
  }
  openProject(id) {
    return this.library.open(id);
  }
  renameProject(id, title) {
    return this.library.rename(id, title);
  }
  duplicateProject(id, title) {
    return this.library.duplicate(id, title);
  }
  favoriteProject(id, favorite) {
    return this.library.favorite(id, favorite);
  }
  trashProject(id) {
    return this.library.trash(id);
  }
  restoreProject(id) {
    return this.library.restore(id);
  }
  deleteProject(id) {
    return this.library.delete(id);
  }
  async storageInfo() {
    const info = await browserStorageInfo(this.storage);
    return { ...info, ...(this.db ? await this.library.summary() : { projects: 0, trash: 0 }) };
  }
  async requestPersistence() {
    await requestBrowserPersistence(this.storage);
    return this.storageInfo();
  }
  async pack(value) {
    const document = validateProject(structuredClone(value)),
      manifest = strToU8(JSON.stringify(document));
    if (manifest.length > MAX_MANIFEST_BYTES)
      throw new Error('Project metadata exceeds the 16 MB limit.');
    const files = Object.create(null),
      types = Object.create(null);
    files['document.json'] = manifest;
    let total = manifest.length;
    for (const id of assetIds(document)) {
      const blob = await this.get(id);
      total += blob.size;
      if (total > MAX_ARCHIVE_BYTES)
        throw new Error(
          'The project exceeds the 512 MB save limit. Split it into smaller projects.',
        );
      files[`assets/${id}`] = new Uint8Array(await blob.arrayBuffer());
      types[id] = blob.type;
    }
    files['asset-types.json'] = strToU8(JSON.stringify(types));
    return new Promise((resolve, reject) =>
      zip(files, { level: 1 }, (error, data) =>
        error ? reject(error) : resolve(new Blob([data], { type: 'application/zip' })),
      ),
    );
  }
  async unpack(file) {
    if (file.size > MAX_ARCHIVE_BYTES) throw new Error('Project exceeds the 512 MB import limit.');
    const bytes = new Uint8Array(await file.arrayBuffer()),
      sizes = new Map();
    let total = 0,
      entries = 0,
      problem;
    const files = await new Promise((resolve, reject) => {
      unzip(
        bytes,
        {
          filter: (entry) => {
            entries++;
            total += entry.originalSize;
            if (
              !Number.isSafeInteger(entry.originalSize) ||
              entry.originalSize < 0 ||
              total > MAX_ARCHIVE_BYTES ||
              entries > 1002
            )
              problem = new Error('Project expands beyond its size or file-count limit.');
            if (sizes.has(entry.name))
              problem = new Error('Project archive contains duplicate entries.');
            sizes.set(entry.name, entry.originalSize);
            const metadata = entry.name === 'document.json' || entry.name === 'asset-types.json';
            if (metadata && entry.originalSize > MAX_MANIFEST_BYTES)
              problem = new Error('Project metadata exceeds the 16 MB limit.');
            return !problem && (metadata || /^assets\/[a-zA-Z0-9-]{1,80}$/.test(entry.name));
          },
        },
        (error, data) => (error || problem ? reject(error || problem) : resolve(data)),
      );
    });
    for (const [name, data] of Object.entries(files))
      if (data.length !== sizes.get(name))
        throw new Error('Project archive contains a truncated entry.');
    if (!files['document.json']) throw new Error('This file is not a Pdf Studio project.');
    const document = validateProject(JSON.parse(strFromU8(files['document.json']))),
      ids = assetIds(document);
    let types = Object.create(null);
    if (files['asset-types.json']) {
      types = JSON.parse(strFromU8(files['asset-types.json']));
      if (!types || typeof types !== 'object' || Array.isArray(types))
        throw new Error('Invalid asset type metadata.');
    }
    for (const id of ids) {
      if (!files[`assets/${id}`]) throw new Error('The project is missing an original image.');
      if (types[id] != null && (typeof types[id] !== 'string' || types[id].length > 200))
        throw new Error('Invalid original image type.');
    }
    // Validate every entry before storing anything. Fresh keys cannot overwrite
    // another document's originals or the sources referenced by its undo history.
    const remap = new Map();
    for (const id of ids)
      remap.set(id, await this.put(new Blob([files[`assets/${id}`]], { type: types[id] || '' })));
    for (const page of document.pages) {
      page.sourceId = remap.get(page.sourceId);
      if (page.pdfSourceId) page.pdfSourceId = remap.get(page.pdfSourceId);
    }
    document.id = crypto.randomUUID();
    return document;
  }
}
export function download(blob, name) {
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement('a');
  anchor.href = url;
  anchor.download = name;
  anchor.hidden = true;
  document.body.append(anchor);
  anchor.click();
  anchor.remove();
  setTimeout(() => URL.revokeObjectURL(url), 60000);
}
export function safeFilename(title) {
  return (
    String(title || 'document')
      .replace(/[<>:"/\\|?*\u0000-\u001F]/g, '-')
      .replace(/[. ]+$/, '')
      .slice(0, 160) || 'document'
  );
}
