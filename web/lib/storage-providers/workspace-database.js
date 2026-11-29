import { ROOT, StorageError } from './contracts.js';
import { requestValue } from '../browser-database.js';

export const WORKSPACE_VERSION = 2;
export const documentKind = (item) => {
  if (item.kind === 'folder') return 'folder';
  if (item.name.toLowerCase().endsWith('.pdfstudio')) return 'project';
  if (item.mimeType === 'application/pdf' || item.name.toLowerCase().endsWith('.pdf')) return 'pdf';
  if (item.mimeType?.startsWith('image/')) return 'image';
  return 'file';
};
export function indexedEntry(item) {
  const active = !item.trashedAt,
    nameKey = item.name.toLocaleLowerCase(),
    rank = item.kind === 'folder' ? 0 : 1;
  const sortKey = [rank, nameKey, item.name, item.id],
    category = documentKind(item);
  return {
    ...item,
    createdTime: item.createdTime || item.modifiedTime || new Date().toISOString(),
    openedTime: item.openedTime || '',
    favorite: item.favorite === true,
    trashedAt: item.trashedAt || null,
    trashRoot: item.trashRoot || null,
    documentKind: category,
    _activeName: active ? [item.parentId || ROOT, item.name] : undefined,
    _parentSort: active ? [item.parentId || ROOT, ...sortKey] : undefined,
    _recent:
      active && item.kind === 'file'
        ? [item.openedTime > item.modifiedTime ? item.openedTime : item.modifiedTime, item.id]
        : undefined,
    _favorite: active && item.favorite ? sortKey : undefined,
    _category: active && item.kind === 'file' ? [category, ...sortKey] : undefined,
    _trash: item.trashRoot === item.id ? [item.trashedAt, item.id] : undefined,
  };
}
export function upgradeWorkspace(database, transaction) {
  const entries = database.objectStoreNames.contains('entries')
    ? transaction.objectStore('entries')
    : database.createObjectStore('entries', { keyPath: 'id' });
  if (!database.objectStoreNames.contains('blobs')) database.createObjectStore('blobs');
  entries.createIndex('parent', 'parentId');
  entries.createIndex('name', '_activeName', { unique: true });
  for (const [name, field] of Object.entries({
    parentSort: '_parentSort',
    recent: '_recent',
    favorite: '_favorite',
    category: '_category',
    trash: '_trash',
  }))
    entries.createIndex(name, field);
  const request = entries.openCursor();
  request.onsuccess = () => {
    const cursor = request.result;
    if (!cursor) return;
    cursor.update(indexedEntry(cursor.value));
    cursor.continue();
  };
}
export async function findEntry(entries, id, { allowTrash = false } = {}) {
  if (typeof id !== 'string' || !id)
    throw new StorageError('invalid', 'Invalid workspace item identity.');
  const item = await requestValue(entries.get(id));
  if (!item || (item.trashedAt && !allowTrash))
    throw new StorageError('not_found', 'The workspace item no longer exists or is in Trash.');
  return item;
}
export async function requireParent(entries, id) {
  if (id === ROOT) return;
  const item = await findEntry(entries, id);
  if (item.kind !== 'folder') throw new StorageError('invalid', 'The destination is not a folder.');
}
export async function subtree(entries, root) {
  const result = [root],
    seen = new Set([root.id]);
  for (let position = 0; position < result.length; position++) {
    if (result[position].kind !== 'folder') continue;
    for (const child of await requestValue(entries.index('parent').getAll(result[position].id))) {
      if (seen.has(child.id)) throw new StorageError('invalid', 'Invalid folder hierarchy.');
      seen.add(child.id);
      result.push(child);
    }
  }
  return result;
}
export function decodeCursor(cursor, scope) {
  if (cursor == null) return null;
  try {
    if (typeof cursor !== 'string' || cursor.length > 8192) throw new Error();
    const value = JSON.parse(cursor);
    if (
      value.version !== 1 ||
      value.scope !== scope ||
      !Array.isArray(value.key) ||
      !value.key.length ||
      value.key.length > 6 ||
      value.key.some((key) => !['number', 'string'].includes(typeof key))
    )
      throw new Error();
    return value.key;
  } catch {
    throw new StorageError('invalid', 'Invalid listing cursor. Refresh the folder.');
  }
}
export function encodeCursor(key, scope) {
  return key ? JSON.stringify({ version: 1, scope, key }) : null;
}
