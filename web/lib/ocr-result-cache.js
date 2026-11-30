export function copyOcrResult(result) {
  return { text: result.text, words: result.words.map((word) => ({ ...word })) };
}

/** Bounded text-only retention. Pixel buffers and source documents are never
 * retained here. Cache results remain private; each caller receives owned words. */
export class OcrResultCache {
  constructor({ maxEntries = 32, maxBytes = 4 * 1024 * 1024 } = {}) {
    if (![maxEntries, maxBytes].every((value) => Number.isSafeInteger(value) && value >= 0))
      throw new Error('Invalid OCR result cache budget.');
    this.maxEntries = maxEntries;
    this.maxBytes = maxBytes;
    this.entries = new Map();
    this.bytes = 0;
  }

  get(key) {
    const entry = this.entries.get(key);
    if (!entry) return null;
    this.entries.delete(key);
    this.entries.set(key, entry);
    return entry.result;
  }

  put(key, result) {
    const bytes =
      2 * (key.length + result.text.length) +
      result.words.reduce((total, word) => total + 2 * word.text.length + 112, 0);
    if (!this.maxEntries || bytes > this.maxBytes) return;
    const previous = this.entries.get(key);
    if (previous) this.bytes -= previous.bytes;
    this.entries.delete(key);
    this.entries.set(key, { bytes, result });
    this.bytes += bytes;
    while (this.entries.size > this.maxEntries || this.bytes > this.maxBytes) {
      const oldest = this.entries.keys().next().value;
      this.bytes -= this.entries.get(oldest).bytes;
      this.entries.delete(oldest);
    }
  }

  clear() {
    this.entries.clear();
    this.bytes = 0;
  }

  snapshot() {
    return { cachedResults: this.entries.size, cachedResultBytes: this.bytes };
  }
}
