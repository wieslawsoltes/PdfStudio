/** Provider-neutral storage contracts. No credentials or upload URLs enter UI state. */
export class StorageError extends Error {
  constructor(kind, message, { status = 0, retryAfter = 0, cause, details } = {}) {
    super(message, { cause });
    this.name = 'StorageError';
    this.kind = kind;
    this.status = status;
    this.retryAfter = retryAfter;
    this.details = details;
  }
}
export const ROOT = 'root';
export const MAX_FILE_BYTES = 512 * 1024 * 1024;
export const CAPABILITIES = Object.freeze({
  list: false,
  search: false,
  read: false,
  write: false,
  createFolder: false,
  rename: false,
  move: false,
  delete: false,
  conditionalWrite: false,
  resumableUpload: false,
});
export function capabilities(value) {
  return { ...CAPABILITIES, ...value };
}
export function cancelled() {
  return new StorageError('cancelled', 'Storage operation cancelled.');
}
export function checkSignal(signal) {
  if (signal?.aborted) throw cancelled();
}
export function validateName(name) {
  if (
    typeof name !== 'string' ||
    !name.trim() ||
    name.length > 255 ||
    /[\\/\u0000-\u001f\u007f]/.test(name) ||
    ['.', '..'].includes(name)
  )
    throw new StorageError(
      'invalid',
      'Enter a file or folder name without path separators or control characters.',
    );
  return name;
}
export function validateBlob(blob) {
  if (!(blob instanceof Blob)) throw new StorageError('invalid', 'A file must contain Blob data.');
  if (blob.size > MAX_FILE_BYTES)
    throw new StorageError('too_large', 'Files are limited to 512 MB per transfer.');
}
export function validateMime(mime) {
  if (
    typeof mime !== 'string' ||
    !mime.includes('/') ||
    mime.length > 255 ||
    /[^\x20-\x7e]/.test(mime)
  )
    throw new StorageError('invalid', 'Invalid file content type.');
  return mime;
}
export function conflict(
  message = 'This file changed or another file already has this name. Refresh, then save a new copy or explicitly replace the current version.',
) {
  return new StorageError('conflict', message);
}
export function assertRevision(item, expected) {
  if (expected != null && String(item.revision) !== String(expected)) throw conflict();
}
export function requireReplacement(options) {
  if (
    options.existingId &&
    options.conflictBehavior !== 'replace' &&
    options.expectedRevision == null
  )
    throw conflict(
      'Replacing a file requires its expected revision or an explicit Replace action.',
    );
}
export function sortedItems(items) {
  return items.sort(
    (a, b) =>
      (a.kind === 'folder' ? 0 : 1) - (b.kind === 'folder' ? 0 : 1) ||
      a.name.localeCompare(b.name) ||
      a.id.localeCompare(b.id),
  );
}
export function paged(items, cursor, pageSize = 100) {
  const offset = cursor == null ? 0 : Number(cursor);
  if (!Number.isSafeInteger(offset) || offset < 0)
    throw new StorageError('invalid', 'Invalid listing cursor.');
  return {
    items: items.slice(offset, offset + pageSize),
    cursor: offset + pageSize < items.length ? String(offset + pageSize) : null,
  };
}
export function itemMetadata(value) {
  return {
    id: String(value.id),
    providerId: String(value.providerId),
    name: String(value.name),
    kind: value.kind === 'folder' ? 'folder' : 'file',
    parentId: value.parentId ?? ROOT,
    mimeType: value.mimeType || '',
    size: Number(value.size) || 0,
    modifiedTime: value.modifiedTime || '',
    revision: value.revision == null ? '' : String(value.revision),
    ...(value.webUrl ? { webUrl: value.webUrl } : {}),
    ...(value.path != null ? { path: value.path } : {}),
    ...(typeof value.favorite === 'boolean' ? { favorite: value.favorite } : {}),
    ...(value.createdTime ? { createdTime: value.createdTime } : {}),
    ...(value.openedTime ? { openedTime: value.openedTime } : {}),
    ...(value.trashedAt ? { trashedAt: value.trashedAt } : {}),
    ...(value.documentKind ? { documentKind: value.documentKind } : {}),
  };
}
export function progress(callback, loaded, total) {
  callback?.({ loaded, total, fraction: total ? Math.min(1, loaded / total) : 1 });
}
export async function delay(milliseconds, signal) {
  checkSignal(signal);
  await new Promise((resolve, reject) => {
    const timer = setTimeout(done, milliseconds);
    function done() {
      signal?.removeEventListener('abort', abort);
      resolve();
    }
    function abort() {
      clearTimeout(timer);
      reject(cancelled());
    }
    signal?.addEventListener('abort', abort, { once: true });
  });
}
