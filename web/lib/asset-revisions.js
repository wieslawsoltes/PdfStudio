import { requestValue } from './browser-database.js';

export const ASSET_ID = /^[a-zA-Z0-9-]{1,80}$/;
export const ASSET_FRAGMENT_STORE = 'assetFragments';
export const MAX_REVISION_PARTS = 128;
const REVISION_KIND = 'pdf-studio-asset-pieces';
const COMPACTION_BYTES = 4 * 1024 * 1024;
const COMPACTION_TARGET = MAX_REVISION_PARTS / 2;

export function missingAsset() {
  return new Error('An original image is missing. Open the saved project again.');
}

export function validateRevision(record) {
  if (
    !record ||
    record.kind !== REVISION_KIND ||
    record.version !== 1 ||
    !Number.isSafeInteger(record.size) ||
    record.size < 0 ||
    typeof record.type !== 'string' ||
    record.type.length > 200 ||
    (record.appended !== undefined && typeof record.appended !== 'boolean') ||
    !Array.isArray(record.parts) ||
    record.parts.length > MAX_REVISION_PARTS
  )
    throw new Error('The saved original has invalid revision metadata.');
  let size = 0;
  for (const part of record.parts) {
    if (
      !part ||
      !['assets', ASSET_FRAGMENT_STORE].includes(part.store) ||
      typeof part.id !== 'string' ||
      !ASSET_ID.test(part.id) ||
      !Number.isSafeInteger(part.start) ||
      !Number.isSafeInteger(part.end) ||
      part.start < 0 ||
      part.end <= part.start
    )
      throw new Error('The saved original has invalid revision pieces.');
    size += part.end - part.start;
    if (!Number.isSafeInteger(size))
      throw new Error('The saved original exceeds the supported file size.');
  }
  if (size !== record.size) throw new Error('The saved original has inconsistent revision size.');
  return record;
}

export function revisionRecord(type, size, parts, appended) {
  return validateRevision({
    kind: REVISION_KIND,
    version: 1,
    type,
    size,
    parts,
    ...(appended === undefined ? {} : { appended }),
  });
}

/** Prefix slicing operates on metadata only. Every leaf refers directly to an
 * immutable Blob, never another revision, so restoring history has no chain walk. */
export function prefixPieces(id, record, length) {
  if (record instanceof Blob) return length ? [{ store: 'assets', id, start: 0, end: length }] : [];
  validateRevision(record);
  const parts = [];
  for (const part of record.parts) {
    if (!length) break;
    const size = Math.min(length, part.end - part.start);
    parts.push({ ...part, end: part.start + size });
    length -= size;
  }
  if (length) throw new Error('The source revision is shorter than its declared prefix.');
  return parts;
}

/** Bound metadata growth by merging small adjacent appended fragments. The
 * large original prefix is retained; only selected tail bytes are rewritten. */
export function compactPieces(parts, complete, fragments) {
  if (parts.length <= MAX_REVISION_PARTS) return { parts, compactedBytes: 0 };
  const minimum = parts[0].store === 'assets' ? 1 : 0,
    wanted = parts.length - COMPACTION_TARGET + 1;
  let end = parts.length,
    start = end - 1,
    bytes = parts[start].end - parts[start].start;
  while (
    start > minimum &&
    end - start < wanted &&
    // Do not repeatedly fold a growing historical tail into tiny new edits.
    // Prefer similarly sized neighbors; this keeps compaction balanced.
    parts[start - 1].end - parts[start - 1].start <= bytes &&
    bytes + parts[start - 1].end - parts[start - 1].start <= COMPACTION_BYTES
  ) {
    start--;
    bytes += parts[start].end - parts[start].start;
  }
  if (end - start < 2) {
    // Large appends can fill the metadata budget too. Merge the smallest
    // adjacent pair rather than rewriting the entire accumulated PDF.
    let smallest = Infinity;
    for (let index = minimum; index + 1 < parts.length; index++) {
      const size =
        parts[index].end - parts[index].start + parts[index + 1].end - parts[index + 1].start;
      if (size < smallest) {
        smallest = size;
        start = index;
        end = index + 2;
      }
    }
    bytes = smallest;
  }
  const offset = parts.slice(0, start).reduce((size, part) => size + part.end - part.start, 0),
    id = crypto.randomUUID();
  let fresh = 0;
  for (const part of parts.slice(start, end)) {
    const blob = fragments.get(part.id);
    if (part.store === ASSET_FRAGMENT_STORE && blob) {
      fresh += blob.size;
      fragments.delete(part.id);
    }
  }
  fragments.set(id, complete.slice(offset, offset + bytes));
  return {
    parts: [
      ...parts.slice(0, start),
      { store: ASSET_FRAGMENT_STORE, id, start: 0, end: bytes },
      ...parts.slice(end),
    ],
    compactedBytes: bytes - fresh,
  };
}

export async function readAssetRecord(transaction, id, cache = new Map()) {
  if (typeof id !== 'string' || !ASSET_ID.test(id)) throw missingAsset();
  const key = `assets:${id}`;
  if (!cache.has(key)) cache.set(key, requestValue(transaction.objectStore('assets').get(id)));
  const record = await cache.get(key);
  if (record instanceof Blob) return record;
  if (record == null) throw missingAsset();
  return validateRevision(record);
}

/** IndexedDB returns Blob handles here; no original bytes are decoded or copied
 * into JavaScript buffers while validating or composing a stored revision. */
export async function readRevisionPieces(transaction, record, cache = new Map()) {
  validateRevision(record);
  const promises = record.parts.map((part) => {
    const key = `${part.store}:${part.id}`;
    if (!cache.has(key))
      cache.set(key, requestValue(transaction.objectStore(part.store).get(part.id)));
    return cache.get(key);
  });
  const originals = await Promise.all(promises);
  return originals.map((blob, index) => {
    const part = record.parts[index];
    if (!(blob instanceof Blob)) throw missingAsset();
    if (part.end > blob.size) throw new Error('The saved original contains a truncated piece.');
    return blob.slice(part.start, part.end);
  });
}

export async function validateStoredAssets(transaction, ids) {
  const cache = new Map();
  for (const id of ids) {
    const record = await readAssetRecord(transaction, id, cache);
    if (!(record instanceof Blob)) await readRevisionPieces(transaction, record, cache);
  }
}
