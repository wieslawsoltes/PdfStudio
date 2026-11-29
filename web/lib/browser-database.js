/** Small IndexedDB primitives shared by the document library and file workspace. */
export function requestValue(request) {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}

/** The callback may await IndexedDB requests, never unrelated asynchronous work. */
export function databaseTransaction(database, names, mode, operation, { signal } = {}) {
  if (signal?.aborted)
    return Promise.reject(new DOMException('Storage operation cancelled.', 'AbortError'));
  return new Promise((resolve, reject) => {
    let transaction;
    try {
      transaction = database.transaction(names, mode);
    } catch (error) {
      reject(error);
      return;
    }
    let result, failure;
    const abort = () => {
      try {
        transaction.abort();
      } catch {}
    };
    signal?.addEventListener('abort', abort, { once: true });
    const finish = (error) => {
      signal?.removeEventListener('abort', abort);
      if (error) reject(error);
      else resolve(result);
    };
    transaction.oncomplete = () => finish();
    transaction.onabort = () =>
      finish(
        failure ||
          (signal?.aborted
            ? new DOMException('Storage operation cancelled.', 'AbortError')
            : transaction.error || new Error('Browser storage transaction was aborted.')),
      );
    // Individual request failures abort the transaction; onabort owns settlement.
    transaction.onerror = () => {};
    try {
      Promise.resolve(operation(transaction)).then(
        (value) => {
          result = value;
        },
        (error) => {
          failure = error;
          abort();
        },
      );
    } catch (error) {
      failure = error;
      abort();
    }
  });
}

/** Read a bounded metadata index without materializing its complete object store. */
export function indexPage(
  index,
  {
    direction = 'next',
    prefix,
    after,
    limit = 100,
    filter = () => true,
    compare = (a, b) => globalThis.indexedDB.cmp(a, b),
  } = {},
) {
  return new Promise((resolve, reject) => {
    const items = [],
      request = index.openCursor(null, direction);
    let lastKey = null;
    request.onerror = () => reject(request.error);
    request.onsuccess = () => {
      const cursor = request.result;
      if (!cursor) return resolve({ items, lastKey: null });
      const key = cursor.key;
      if (prefix !== undefined && key[0] !== prefix) {
        if (direction === 'next' && compare(key, [prefix]) < 0) {
          cursor.continue([prefix]);
          return;
        }
        return resolve({ items, lastKey: null });
      }
      if (after != null) {
        const order = compare(key, after);
        if ((direction === 'next' && order < 0) || (direction === 'prev' && order > 0)) {
          cursor.continue(after);
          return;
        }
        if (order === 0) {
          cursor.continue();
          return;
        }
      }
      if (filter(cursor.value)) {
        if (items.length === limit) return resolve({ items, lastKey });
        items.push(cursor.value);
        lastKey = key;
      }
      cursor.continue();
    };
  });
}

export async function browserStorageInfo(storage = globalThis.navigator?.storage) {
  const [estimate, persisted] = await Promise.allSettled([
    Promise.resolve().then(() => storage?.estimate?.() || {}),
    Promise.resolve().then(() => storage?.persisted?.() || false),
  ]);
  const value = estimate.status === 'fulfilled' ? estimate.value || {} : {};
  return {
    usage: Number.isFinite(value.usage) ? value.usage : null,
    quota: Number.isFinite(value.quota) ? value.quota : null,
    persisted: persisted.status === 'fulfilled' && persisted.value === true,
    canPersist: typeof storage?.persist === 'function',
  };
}

export async function requestBrowserPersistence(storage = globalThis.navigator?.storage) {
  if (typeof storage?.persist === 'function') await storage.persist();
  return browserStorageInfo(storage);
}
