/** Bounded immutable-document cache. A lease serializes work against a PDF.js
 * document so cleanup/eviction cannot race an active page render. */
export class PdfRenderCache {
  constructor({ maxDocuments = 3, maxSourceBytes = 192 * 1024 * 1024 } = {}) {
    this.maxDocuments = maxDocuments;
    this.maxSourceBytes = maxSourceBytes;
    this.entries = new Map();
    this.sourceBytes = 0;
    this.opens = 0;
    this.hits = 0;
    this.evictions = 0;
  }

  async with(key, open, action) {
    let entry = this.entries.get(key);
    if (!entry) {
      entry = { key, users: 0, bytes: 0, tail: Promise.resolve(), retired: false };
      this.entries.set(key, entry);
      this.opens++;
      entry.promise = Promise.resolve()
        .then(open)
        .then((value) => {
          entry.value = value;
          entry.bytes = value.bytes || 0;
          if (!entry.retired) this.sourceBytes += entry.bytes;
          return value;
        });
    } else {
      this.hits++;
      this.entries.delete(key);
      this.entries.set(key, entry);
    }
    entry.users++;
    const previous = entry.tail;
    let release;
    entry.tail = new Promise((resolve) => {
      release = resolve;
    });
    try {
      await previous;
      const value = await entry.promise;
      return await action(value);
    } catch (error) {
      // A failed range read can destroy an already-open PDF.js transport. It
      // must be reopened on retry, while an ordinary page-level error leaves a
      // healthy document reusable.
      if (!entry.value || entry.value.isUsable?.() === false) this.retire(entry);
      throw error;
    } finally {
      release();
      entry.users--;
      if (entry.retired && entry.users === 0) await this.destroy(entry);
      await this.trim();
    }
  }

  retire(entry) {
    if (entry.retired) return;
    entry.retired = true;
    if (this.entries.get(entry.key) === entry) {
      this.entries.delete(entry.key);
      this.sourceBytes -= entry.bytes;
    }
  }

  async destroy(entry) {
    if (entry.destroyed) return;
    entry.destroyed = true;
    try {
      await (await entry.promise).destroy?.();
    } catch {
      /* Failed opens own their cleanup. */
    }
  }

  async trim() {
    for (const entry of this.entries.values()) {
      // Retain one large active document, rather than reparsing it for every
      // page. All additional idle documents still respect the byte budget.
      if (
        this.entries.size <= this.maxDocuments &&
        (this.sourceBytes <= this.maxSourceBytes || this.entries.size === 1)
      )
        break;
      if (entry.users) continue;
      this.retire(entry);
      this.evictions++;
      await this.destroy(entry);
    }
  }

  async delete(key) {
    const entry = this.entries.get(key);
    if (!entry) return;
    this.retire(entry);
    if (!entry.users) await this.destroy(entry);
  }

  async clear() {
    const entries = [...this.entries.values()];
    for (const entry of entries) this.retire(entry);
    await Promise.all(entries.filter((entry) => !entry.users).map((entry) => this.destroy(entry)));
  }

  snapshot() {
    return {
      documents: this.entries.size,
      sourceBytes: this.sourceBytes,
      opens: this.opens,
      hits: this.hits,
      evictions: this.evictions,
    };
  }
}
