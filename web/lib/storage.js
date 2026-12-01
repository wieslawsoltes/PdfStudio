import { unzip, strToU8, strFromU8 } from 'fflate';
import { validateDocument, MAX_PAGES } from './model.js';
import { validateAnnotations } from './annotations.js';
import { ProjectDatabase, upgradeProjectLibrary } from './project-database.js';
import {
  browserStorageInfo,
  requestBrowserPersistence,
  databaseTransaction,
} from './browser-database.js';
import {
  ASSET_ID,
  ASSET_FRAGMENT_STORE,
  compactPieces,
  prefixPieces,
  readAssetRecord,
  readRevisionPieces,
  revisionRecord,
} from './asset-revisions.js';
import { packProjectArchive } from './project-archive.js';

const DB_NAME = 'pdf-studio-v1';
const MAX_ARCHIVE_BYTES = 512 * 1024 * 1024,
  MAX_MANIFEST_BYTES = 16 * 1024 * 1024;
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

function appendedRecord(record) {
  // Older piece records did not need an export provenance flag. More than
  // one piece proves an app append; a raw imported Blob never does.
  return !(record instanceof Blob) && (record.appended ?? record.parts.length > 1);
}

function archiveAppendedSources(bytes, ids) {
  if (!bytes) return new Set();
  let value;
  try {
    value = JSON.parse(strFromU8(bytes));
  } catch {
    throw new Error('Invalid asset revision metadata.');
  }
  if (
    !value ||
    typeof value !== 'object' ||
    Array.isArray(value) ||
    Object.keys(value).length !== 2 ||
    Object.keys(value).some((key) => !['version', 'appended'].includes(key)) ||
    value.version !== 1 ||
    !Array.isArray(value.appended) ||
    value.appended.length > ids.size ||
    value.appended.some((id) => typeof id !== 'string' || !ASSET_ID.test(id) || !ids.has(id)) ||
    new Set(value.appended).size !== value.appended.length
  )
    throw new Error('Invalid asset revision metadata.');
  return new Set(value.appended);
}

/** Originals are immutable blobs; history stores references instead of image copies. */
export class AssetStore {
  #memoryProvenance = new Map();

  constructor({
    memoryLimit = 96 * 1024 * 1024,
    indexedDBImpl = globalThis.indexedDB,
    name = DB_NAME,
    navigatorImpl = globalThis.navigator,
  } = {}) {
    this.memory = new Map();
    this.memoryRecords = new Map();
    this.memoryBytes = 0;
    this.memoryLimit = Math.max(0, memoryLimit);
    this.db = null;
    this.error = null;
    this.requiresReload = false;
    this.unsaved = new Set();
    this.factory = indexedDBImpl;
    this.name = name;
    this.storage = navigatorImpl?.storage;
    this.metrics = {
      blobWrites: 0,
      revisionWrites: 0,
      fragmentWrites: 0,
      persistedBlobBytes: 0,
      persistedMetadataBytes: 0,
      logicalBytesWritten: 0,
      reusedBytes: 0,
      volatileWrites: 0,
      compactedBytes: 0,
      compactions: 0,
      maxRevisionParts: 0,
    };
    this.library = new ProjectDatabase({
      database: () => this.db,
      validate: validateProject,
      assetIds,
      compare: (a, b) => this.factory.cmp(a, b),
    });
  }
  remember(id, blob, record = blob, appended = appendedRecord(record)) {
    const previous = this.memory.get(id);
    if (previous) {
      this.memoryBytes -= previous.size;
      this.memory.delete(id);
    }
    this.memory.set(id, blob);
    this.memoryRecords.set(id, record);
    this.#memoryProvenance.set(id, appended);
    this.memoryBytes += blob.size;
    // Only evict copies known to exist durably. Quota failures pin originals.
    for (const [key, value] of this.memory) {
      if (this.memoryBytes <= this.memoryLimit) break;
      if (this.unsaved.has(key)) continue;
      this.memory.delete(key);
      this.memoryRecords.delete(key);
      this.#memoryProvenance.delete(key);
      this.memoryBytes -= value.size;
    }
  }
  async open() {
    try {
      if (this.db) return this;
      if (!this.factory) throw new Error('Local browser storage is unavailable.');
      const request = this.factory.open(this.name, 3);
      request.onupgradeneeded = () =>
        upgradeProjectLibrary(request.result, request.transaction, validateProject);
      const database = await new Promise((resolve, reject) => {
        let blocked = false;
        request.onblocked = () => {
          blocked = true;
          this.requiresReload = true;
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
      this.requiresReload = false;
      database.onversionchange = () => {
        database.close();
        if (this.db === database) this.db = null;
        this.requiresReload = true;
        this.error = new Error('Browser storage changed in another tab. Reload before continuing.');
      };
    } catch (error) {
      if (error.name === 'VersionError') {
        this.requiresReload = true;
        this.error = new Error(
          'Project storage belongs to a newer version of Pdf Studio. Reload the updated application before continuing.',
          { cause: error },
        );
      } else this.error = error;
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
    return this.#put(blob, id, false);
  }
  async #put(blob, id, appended) {
    if (!(blob instanceof Blob) || typeof id !== 'string' || !ASSET_ID.test(id))
      throw new Error('An image source must have a valid asset identity and file data.');
    if (this.memory.has(id)) throw new Error('An original image cannot be overwritten.');
    const fragment = appended && blob.size ? crypto.randomUUID() : null,
      record = appended
        ? revisionRecord(
            blob.type,
            blob.size,
            fragment
              ? [{ store: ASSET_FRAGMENT_STORE, id: fragment, start: 0, end: blob.size }]
              : [],
            true,
          )
        : blob;
    let persisted = false;
    if (this.db) {
      try {
        if (appended)
          await databaseTransaction(
            this.db,
            ['assets', ASSET_FRAGMENT_STORE],
            'readwrite',
            (transaction) => {
              transaction.objectStore('assets').add(record, id);
              if (fragment) transaction.objectStore(ASSET_FRAGMENT_STORE).add(blob, fragment);
            },
          );
        else await this.transaction('assets', 'readwrite', (store) => store.add(blob, id));
        persisted = true;
      } catch (error) {
        if (error?.name === 'ConstraintError')
          throw new Error('An original image cannot be overwritten.');
        this.error = error;
        this.unsaved.add(id);
      }
    } else this.unsaved.add(id);
    this.remember(id, blob, persisted ? record : blob, appended);
    this.metrics.logicalBytesWritten += blob.size;
    if (persisted) {
      if (appended) {
        this.metrics.revisionWrites++;
        this.metrics.fragmentWrites += fragment ? 1 : 0;
        this.metrics.persistedMetadataBytes += strToU8(JSON.stringify(record)).byteLength;
        this.metrics.maxRevisionParts = Math.max(
          this.metrics.maxRevisionParts,
          record.parts.length,
        );
      } else this.metrics.blobWrites++;
      this.metrics.persistedBlobBytes += blob.size;
    } else this.metrics.volatileWrites++;
    return id;
  }
  /** Persist only the new suffix of an immutable revision. Prefix slicing also
   * supports a checked truncation without rewriting the unchanged source bytes. */
  async putRevision(
    baseId,
    append,
    { id = crypto.randomUUID(), baseSize, prefixLength = baseSize } = {},
  ) {
    if (
      typeof baseId !== 'string' ||
      !ASSET_ID.test(baseId) ||
      typeof id !== 'string' ||
      !ASSET_ID.test(id) ||
      !(append instanceof Blob) ||
      !Number.isSafeInteger(baseSize) ||
      baseSize < 0 ||
      !Number.isSafeInteger(prefixLength) ||
      prefixLength < 0 ||
      prefixLength > baseSize ||
      !Number.isSafeInteger(prefixLength + append.size)
    )
      throw new Error('The source revision must have valid identities, lengths, and file data.');
    if (id === baseId || this.memory.has(id))
      throw new Error('An original image cannot be overwritten.');
    const { blob: base, record: previous, appended: previousAppended } = await this.#load(baseId);
    if (base.size !== baseSize)
      throw new Error('The source revision changed before its checkpoint was stored.');
    const blob = new Blob([base.slice(0, prefixLength), append], {
        type: base.type || append.type,
      }),
      appended = prefixLength > 0 && (append.size > 0 || previousAppended);
    let record = blob,
      persisted = false;
    if (this.db && !this.unsaved.has(baseId)) {
      const fragments = new Map(),
        prefix = prefixPieces(baseId, previous, prefixLength);
      if (append.size) {
        const fragment = crypto.randomUUID();
        fragments.set(fragment, append);
        prefix.push({ store: ASSET_FRAGMENT_STORE, id: fragment, start: 0, end: append.size });
      }
      const { parts, compactedBytes } = compactPieces(prefix, blob, fragments);
      record = revisionRecord(blob.type, blob.size, parts, appended);
      try {
        await databaseTransaction(
          this.db,
          ['assets', ASSET_FRAGMENT_STORE],
          'readwrite',
          (transaction) => {
            // One transaction publishes the descriptor and every new fragment.
            // A failed write leaves neither an incomplete revision nor orphans.
            transaction.objectStore('assets').add(record, id);
            const store = transaction.objectStore(ASSET_FRAGMENT_STORE);
            for (const [key, value] of fragments) store.add(value, key);
          },
        );
        persisted = true;
        const bytes = [...fragments.values()].reduce((sum, value) => sum + value.size, 0);
        this.metrics.revisionWrites++;
        this.metrics.fragmentWrites += fragments.size;
        this.metrics.persistedBlobBytes += bytes;
        this.metrics.persistedMetadataBytes += strToU8(JSON.stringify(record)).byteLength;
        this.metrics.reusedBytes += blob.size - bytes;
        this.metrics.compactedBytes += compactedBytes;
        if (compactedBytes) this.metrics.compactions++;
        this.metrics.maxRevisionParts = Math.max(this.metrics.maxRevisionParts, parts.length);
      } catch (error) {
        if (error?.name === 'ConstraintError')
          throw new Error('An original image cannot be overwritten.');
        this.error = error;
      }
    }
    if (!persisted) {
      // The composed Blob owns all referenced data even when the durable
      // transaction fails. Descendants must stay volatile until exported.
      this.unsaved.add(id);
      record = blob;
      this.metrics.volatileWrites++;
    }
    this.metrics.logicalBytesWritten += blob.size;
    this.remember(id, blob, record, appended);
    return id;
  }
  async #load(id) {
    if (this.memory.has(id)) {
      const blob = this.memory.get(id);
      this.memory.delete(id);
      this.memory.set(id, blob);
      return {
        blob,
        record: this.memoryRecords.get(id) || blob,
        appended: this.#memoryProvenance.get(id) || false,
      };
    }
    if (!this.db) throw this.error || new Error('Local browser storage is unavailable.');
    const result = await databaseTransaction(
      this.db,
      ['assets', ASSET_FRAGMENT_STORE],
      'readonly',
      async (transaction) => {
        const cache = new Map(),
          record = await readAssetRecord(transaction, id, cache),
          blob =
            record instanceof Blob
              ? record
              : new Blob(await readRevisionPieces(transaction, record, cache), {
                  type: record.type,
                });
        return { record, blob, appended: appendedRecord(record) };
      },
    );
    this.remember(id, result.blob, result.record, result.appended);
    return result;
  }
  async get(id) {
    return (await this.#load(id)).blob;
  }
  /** App revision markers are scoped to asset identities. A portable project
   * can restore the marker, but it only requests compaction: the native export
   * reader independently preserves signed or protected originals unchanged. */
  async revisionInfo(id) {
    const { appended } = await this.#load(id);
    return Object.freeze({ appended });
  }
  performance() {
    return Object.freeze({
      ...this.metrics,
      memoryBytes: this.memoryBytes,
      memoryAssets: this.memory.size,
      unsavedAssets: this.unsaved.size,
    });
  }
  async save(document) {
    const snapshot = validateProject(structuredClone(document));
    if ([...assetIds(snapshot)].some((id) => this.unsaved.has(id)))
      throw new Error(
        'Some originals are only in memory. Save a project file before closing this tab.',
      );
    return this.library.save(snapshot);
  }
  async createProjectBatch(documents, options) {
    const snapshots = documents.map((document) => validateProject(structuredClone(document)));
    if (snapshots.some((document) => [...assetIds(document)].some((id) => this.unsaved.has(id))))
      throw new Error(
        'Some originals are only in memory. Save a project file before creating batch outputs.',
      );
    return this.library.createBatch(snapshots, options);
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
  readProject(id) {
    return this.library.read(id);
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
  async pack(value, options = {}) {
    const document = validateProject(structuredClone(value)),
      manifest = strToU8(JSON.stringify(document));
    if (manifest.length > MAX_MANIFEST_BYTES)
      throw new Error('Project metadata exceeds the 16 MB limit.');
    const files = [],
      appended = [],
      types = Object.create(null);
    files.push({ name: 'document.json', blob: new Blob([manifest], { type: 'application/json' }) });
    let total = manifest.length;
    for (const id of assetIds(document)) {
      const { blob, appended: isAppended } = await this.#load(id);
      total += blob.size;
      if (total > MAX_ARCHIVE_BYTES)
        throw new Error(
          'The project exceeds the 512 MB save limit. Split it into smaller projects.',
        );
      files.push({ name: `assets/${id}`, blob });
      types[id] = blob.type;
      if (isAppended) appended.push(id);
    }
    files.push({
      name: 'asset-types.json',
      blob: new Blob([JSON.stringify(types)], { type: 'application/json' }),
    });
    if (appended.length)
      files.push({
        name: 'asset-revisions.json',
        blob: new Blob([JSON.stringify({ version: 1, appended })], { type: 'application/json' }),
      });
    return packProjectArchive(files, { ...options, limit: MAX_ARCHIVE_BYTES });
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
              entries > MAX_PAGES * 2 + 3
            )
              problem = new Error('Project expands beyond its size or file-count limit.');
            if (sizes.has(entry.name))
              problem = new Error('Project archive contains duplicate entries.');
            sizes.set(entry.name, entry.originalSize);
            const metadata = ['document.json', 'asset-types.json', 'asset-revisions.json'].includes(
              entry.name,
            );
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
      ids = assetIds(document),
      appended = archiveAppendedSources(files['asset-revisions.json'], ids);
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
      remap.set(
        id,
        await this.#put(
          new Blob([files[`assets/${id}`]], { type: types[id] || '' }),
          crypto.randomUUID(),
          appended.has(id),
        ),
      );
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
