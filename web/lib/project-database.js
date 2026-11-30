import { databaseTransaction, indexPage, requestValue } from './browser-database.js';
import { ASSET_FRAGMENT_STORE, validateStoredAssets } from './asset-revisions.js';

const CATALOG = 'projectMetadata';
const projectKey = (id) => `project:${id}`;
const now = () => new Date().toISOString();
function validTitle(title) {
  if (
    typeof title !== 'string' ||
    !title.trim() ||
    title.trim().length > 250 ||
    /[\u0000-\u001f\u007f]/.test(title)
  )
    throw new Error(
      'Enter a project name between 1 and 250 characters without control characters.',
    );
  return title.trim();
}
function publicMetadata(value) {
  const { id, title, pageCount, createdAt, modifiedAt, openedAt, favorite, trashedAt } = value;
  return {
    id,
    title,
    pageCount,
    createdAt,
    modifiedAt,
    openedAt,
    favorite,
    trashedAt,
    revision: value.revision || 'legacy',
  };
}
function concurrentEdit() {
  const error = new Error(
    'This project changed or was deleted in another tab. Your current edits are still open. Save a project file to keep them, then reopen the latest saved project.',
  );
  error.name = 'ProjectConflictError';
  error.kind = 'conflict';
  return error;
}
function indexedMetadata(value) {
  const active = !value.trashedAt;
  return {
    ...publicMetadata(value),
    ...(active
      ? {
          _recent: [
            value.openedAt > value.modifiedAt ? value.openedAt : value.modifiedAt,
            value.id,
          ],
          _title: [value.title.toLocaleLowerCase(), value.id],
          ...(value.favorite ? { _favorite: [value.title.toLocaleLowerCase(), value.id] } : {}),
        }
      : { _trash: [value.trashedAt, value.id] }),
  };
}
function metadataFor(document, previous, time = now()) {
  return indexedMetadata({
    id: document.id,
    title: document.title,
    pageCount: document.pages.length,
    createdAt: previous?.createdAt || time,
    modifiedAt: time,
    openedAt: previous?.openedAt || time,
    favorite: previous?.favorite === true,
    trashedAt: previous?.trashedAt || null,
    revision: crypto.randomUUID(),
  });
}

/** Upgrade in the same versionchange transaction as the existing immutable asset store. */
export function upgradeProjectLibrary(database, transaction, validate) {
  if (!database.objectStoreNames.contains('assets')) database.createObjectStore('assets');
  if (!database.objectStoreNames.contains('documents')) database.createObjectStore('documents');
  if (!database.objectStoreNames.contains(ASSET_FRAGMENT_STORE))
    database.createObjectStore(ASSET_FRAGMENT_STORE);
  if (database.objectStoreNames.contains(CATALOG)) return;
  const catalog = database.createObjectStore(CATALOG, { keyPath: 'id' });
  for (const name of ['recent', 'title', 'favorite', 'trash'])
    catalog.createIndex(name, `_${name}`);
  const documents = transaction.objectStore('documents'),
    request = documents.get('current');
  request.onsuccess = () => {
    const legacy = request.result;
    if (!legacy || legacy.projectId) return;
    // Keep raw recovery even when validation fails and a later save replaces `current`.
    documents.put(legacy, 'legacy-current-v1');
    let document;
    try {
      document = validate(structuredClone(legacy));
    } catch {
      // Preserve damaged legacy recovery for manual export; restore() reports validation errors.
      return;
    }
    const date = new Date(document.modified),
      time = Number.isFinite(date.getTime()) ? date.toISOString() : now();
    documents.put(document, projectKey(document.id));
    catalog.put(metadataFor(document, null, time));
    documents.put({ projectId: document.id }, 'current');
  };
}

/** Indexed catalog operations never deserialize original image or PDF blobs. */
export class ProjectDatabase {
  constructor({ database, validate, assetIds, compare }) {
    this.database = database;
    this.validate = validate;
    this.assetIds = assetIds;
    this.compare = compare;
    // Only opening or saving a document advances its known content revision.
    // Catalog refreshes cannot make a stale in-memory document current again.
    this.revisions = new Map();
  }
  rememberRevision(transaction, metadata) {
    transaction.addEventListener(
      'complete',
      () => {
        this.revisions.set(metadata.id, metadata.revision || 'legacy');
      },
      { once: true },
    );
  }
  transaction(names, mode, operation) {
    const database = this.database();
    if (!database) return Promise.reject(new Error('Local browser storage is unavailable.'));
    return databaseTransaction(database, names, mode, operation);
  }
  async metadata(transaction, id, { allowTrash = false } = {}) {
    const metadata = await requestValue(transaction.objectStore(CATALOG).get(id));
    if (!metadata) throw new Error('This project no longer exists in this browser.');
    if (metadata.trashedAt && !allowTrash)
      throw new Error('This project is in Trash. Restore it before editing.');
    return metadata;
  }
  async validateOriginals(transaction, document) {
    try {
      await validateStoredAssets(transaction, this.assetIds(document));
    } catch (error) {
      if (/missing|truncated/.test(error.message))
        throw new Error(
          'A recovered project is missing an original image or revision piece. Open a saved project file.',
          { cause: error },
        );
      throw error;
    }
    return document;
  }
  save(document) {
    return this.transaction(['documents', CATALOG], 'readwrite', async (transaction) => {
      const documents = transaction.objectStore('documents'),
        catalog = transaction.objectStore(CATALOG);
      const previous = await requestValue(catalog.get(document.id));
      if (previous?.trashedAt)
        throw new Error('This project is in Trash. Restore it before saving.');
      const expected = this.revisions.get(document.id);
      if (previous ? expected !== (previous.revision || 'legacy') : expected !== undefined)
        throw concurrentEdit();
      const metadata = metadataFor(document, previous);
      documents.put(document, projectKey(document.id));
      documents.put({ projectId: document.id }, 'current');
      catalog.put(metadata);
      this.rememberRevision(transaction, metadata);
      return publicMetadata(metadata);
    });
  }
  list({ view = 'recent', query = '', limit = 100 } = {}) {
    return this.page({ view, query, pageSize: limit }).then(({ items }) => items);
  }
  page({ view = 'recent', query = '', cursor = null, pageSize = 100 } = {}) {
    if (!['recent', 'all', 'favorites', 'trash'].includes(view))
      throw new Error('Unknown project library view.');
    if (!Number.isInteger(pageSize) || pageSize < 1 || pageSize > 500)
      throw new Error('Project listing limit must be between 1 and 500.');
    const term = String(query || '')
      .trim()
      .toLocaleLowerCase()
      .slice(0, 1000);
    const scope = JSON.stringify([view, term]);
    let after = null;
    if (cursor != null) {
      try {
        if (typeof cursor !== 'string' || cursor.length > 8192) throw new Error();
        const value = JSON.parse(cursor);
        if (
          value.version !== 1 ||
          value.scope !== scope ||
          !Array.isArray(value.key) ||
          value.key.length !== 2 ||
          value.key.some((part) => typeof part !== 'string')
        )
          throw new Error();
        after = value.key;
      } catch {
        throw new Error('Invalid project listing cursor. Refresh Projects and try again.');
      }
    }
    return this.transaction([CATALOG], 'readonly', async (transaction) => {
      const index = view === 'all' ? 'title' : view === 'favorites' ? 'favorite' : view;
      const { items, lastKey } = await indexPage(transaction.objectStore(CATALOG).index(index), {
        limit: pageSize,
        after,
        direction: view === 'recent' || view === 'trash' ? 'prev' : 'next',
        compare: this.compare,
        filter: (item) => !term || item.title.toLocaleLowerCase().includes(term),
      });
      return {
        items: items.map(publicMetadata),
        cursor: lastKey ? JSON.stringify({ version: 1, scope, key: lastKey }) : null,
      };
    });
  }
  restoreCurrent() {
    return this.transaction(
      ['documents', CATALOG, 'assets', ASSET_FRAGMENT_STORE],
      'readonly',
      async (transaction) => {
        const documents = transaction.objectStore('documents'),
          current = await requestValue(documents.get('current'));
        if (!current) return null;
        if (!current.projectId) return this.validateOriginals(transaction, this.validate(current));
        const metadata = await requestValue(
          transaction.objectStore(CATALOG).get(current.projectId),
        );
        if (!metadata || metadata.trashedAt) return null;
        const snapshot = await requestValue(documents.get(projectKey(current.projectId)));
        if (!snapshot)
          throw new Error('The saved project snapshot is missing. Open a saved project file.');
        const document = await this.validateOriginals(transaction, this.validate(snapshot));
        this.rememberRevision(transaction, metadata);
        return document;
      },
    );
  }
  open(id) {
    return this.transaction(
      ['documents', CATALOG, 'assets', ASSET_FRAGMENT_STORE],
      'readwrite',
      async (transaction) => {
        const metadata = await this.metadata(transaction, id),
          documents = transaction.objectStore('documents');
        const snapshot = await requestValue(documents.get(projectKey(id)));
        if (!snapshot)
          throw new Error('The saved project snapshot is missing. Open a saved project file.');
        const document = await this.validateOriginals(transaction, this.validate(snapshot));
        transaction.objectStore(CATALOG).put(indexedMetadata({ ...metadata, openedAt: now() }));
        documents.put({ projectId: id }, 'current');
        this.rememberRevision(transaction, metadata);
        return document;
      },
    );
  }
  rename(id, title) {
    title = validTitle(title);
    return this.transaction(['documents', CATALOG], 'readwrite', async (transaction) => {
      const previous = await this.metadata(transaction, id),
        documents = transaction.objectStore('documents');
      const snapshot = await requestValue(documents.get(projectKey(id)));
      if (!snapshot) throw new Error('The saved project snapshot is missing.');
      const document = this.validate({ ...snapshot, title, modified: Date.now() });
      const metadata = metadataFor(document, previous);
      documents.put(document, projectKey(id));
      transaction.objectStore(CATALOG).put(metadata);
      return publicMetadata(metadata);
    });
  }
  duplicate(id, title) {
    if (title !== undefined) title = validTitle(title);
    return this.transaction(
      ['documents', CATALOG, 'assets', ASSET_FRAGMENT_STORE],
      'readwrite',
      async (transaction) => {
        await this.metadata(transaction, id);
        const documents = transaction.objectStore('documents'),
          snapshot = await requestValue(documents.get(projectKey(id)));
        if (!snapshot) throw new Error('The saved project snapshot is missing.');
        const document = this.validate({
          ...snapshot,
          id: crypto.randomUUID(),
          title: title || `${snapshot.title.slice(0, 245)} copy`,
          modified: Date.now(),
        });
        await this.validateOriginals(transaction, document);
        documents.put(document, projectKey(document.id));
        const metadata = metadataFor(document);
        transaction.objectStore(CATALOG).put(metadata);
        this.rememberRevision(transaction, metadata);
        return document;
      },
    );
  }
  favorite(id, favorite) {
    if (typeof favorite !== 'boolean') throw new Error('Favorite state must be true or false.');
    return this.transaction([CATALOG], 'readwrite', async (transaction) => {
      const previous = await this.metadata(transaction, id),
        metadata = indexedMetadata({ ...previous, favorite });
      transaction.objectStore(CATALOG).put(metadata);
      return publicMetadata(metadata);
    });
  }
  trash(id) {
    return this.transaction(['documents', CATALOG], 'readwrite', async (transaction) => {
      const previous = await this.metadata(transaction, id),
        metadata = indexedMetadata({
          ...previous,
          trashedAt: now(),
          revision: crypto.randomUUID(),
        });
      transaction.objectStore(CATALOG).put(metadata);
      const documents = transaction.objectStore('documents'),
        current = await requestValue(documents.get('current'));
      if (current?.projectId === id) documents.delete('current');
      return publicMetadata(metadata);
    });
  }
  restore(id) {
    return this.transaction([CATALOG], 'readwrite', async (transaction) => {
      const previous = await this.metadata(transaction, id, { allowTrash: true }),
        metadata = indexedMetadata({ ...previous, trashedAt: null, revision: crypto.randomUUID() });
      transaction.objectStore(CATALOG).put(metadata);
      return publicMetadata(metadata);
    });
  }
  delete(id) {
    return this.transaction(['documents', CATALOG], 'readwrite', async (transaction) => {
      const previous = await this.metadata(transaction, id, { allowTrash: true });
      if (!previous.trashedAt)
        throw new Error('Move this project to Trash before deleting it permanently.');
      transaction.objectStore(CATALOG).delete(id);
      const documents = transaction.objectStore('documents');
      documents.delete(projectKey(id));
      const legacy = await requestValue(documents.get('legacy-current-v1'));
      if (legacy?.id === id) documents.delete('legacy-current-v1');
      // Originals and revision fragments may be shared by another project's
      // history or another tab. Deletion never guesses their ownership.
    });
  }
  summary() {
    return this.transaction([CATALOG], 'readonly', async (transaction) => {
      const catalog = transaction.objectStore(CATALOG);
      const [projects, trash] = await Promise.all([
        requestValue(catalog.index('title').count()),
        requestValue(catalog.index('trash').count()),
      ]);
      return { projects, trash };
    });
  }
}
