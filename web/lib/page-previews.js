const MAX_VISIBLE_PAGES = 12;

/**
 * Sequential, latest-viewport-wins preview scheduling. The immutable document
 * is indexed once per revision; each viewport request examines a bounded set
 * of IDs (12 canvas pages or 32 virtual-list thumbnails).
 * Native cache inventory allows backscroll reuse without keeping another RGBA
 * cache in JavaScript. Only bounded resolution metadata is retained here.
 */
export class PagePreviewScheduler {
  constructor({
    state,
    render,
    deliver,
    onError = console.warn,
    limit = MAX_VISIBLE_PAGES,
    residentLimit = limit,
    sentLimit = limit * 2,
    minSide = 256,
    maxSide = 1200,
  }) {
    this.state = state;
    this.render = render;
    this.deliver = deliver;
    this.onError = onError;
    this.limit = limit;
    this.residentLimit = residentLimit;
    this.sentLimit = sentLimit;
    this.minSide = minSide;
    this.maxSide = maxSide;
    this.wanted = [];
    this.wantedById = new Map();
    this.resident = new Set();
    this.sent = new Map();
    this.failed = new Set();
    this.pageIndex = new Map();
    this.indexDocument = null;
    this.indexPages = null;
    this.indexRevision = null;
    this.running = null;
    this.generation = 0;
    this.contentEpoch = 0;
  }

  request({ revision, pages = [], cached } = {}) {
    const current = this.state();
    if (!Number.isSafeInteger(revision) || revision !== current.revision) return;
    if (
      this.indexDocument !== current.document ||
      this.indexPages !== current.document.pages ||
      this.indexRevision !== revision
    ) {
      // A viewport request cannot establish continuity with an unseen edit.
      // Only the host's explicit advance call may retain unchanged previews.
      this.advance(current, null);
    }
    const seen = new Set();
    this.wanted = (Array.isArray(pages) ? pages : []).slice(0, this.limit).flatMap((entry) => {
      if (!entry || !this.pageIndex.has(entry.id) || seen.has(entry.id)) return [];
      seen.add(entry.id);
      const requested = Number(entry.maxSide);
      return [
        {
          id: entry.id,
          revision,
          maxSide: Number.isFinite(requested)
            ? Math.round(Math.max(this.minSide, Math.min(this.maxSide, requested)))
            : Math.min(900, this.maxSide),
        },
      ];
    });
    this.wantedById = new Map(this.wanted.map((item) => [item.id, item]));
    if (this.active && !this.wantedById.has(this.active.id)) this.active.controller.abort();
    this.generation++;
    this.failed.clear();
    // A supplied inventory is authoritative, even for a currently wanted ID:
    // native eviction must invalidate an old "sent" marker. Older native
    // hosts omit it and retain the previous viewport-only behavior.
    this.resident = Array.isArray(cached)
      ? new Set(cached.slice(0, this.residentLimit).filter((id) => this.pageIndex.has(id)))
      : seen;
    for (const [id, item] of this.sent) {
      if (!this.resident.has(id) || item.revision !== revision) this.sent.delete(id);
    }
    return this.start();
  }

  /**
   * Advance immediately before publishing an immutable document revision.
   * A targeted change describes exactly one adjacent revision. Retain only
   * delivery metadata; the native host independently validates the base
   * revision and reports its authoritative bitmap inventory on the next request.
   * No old viewport or in-flight delivery is promoted into the new revision.
   */
  advance({ document, revision }, invalidatedIds = null) {
    const preserve =
      this.indexDocument !== null &&
      Number.isSafeInteger(revision) &&
      revision === this.indexRevision + 1 &&
      Array.isArray(invalidatedIds);
    const previousSent = preserve ? new Map(this.sent) : null;
    const previousResident = preserve ? new Set(this.resident) : null;
    const changed = preserve ? new Set(invalidatedIds) : null;
    this.invalidate();
    this.indexDocument = document;
    this.indexPages = document.pages;
    this.indexRevision = revision;
    for (const page of document.pages) this.pageIndex.set(page.id, page);
    if (preserve) {
      for (const [id, item] of previousSent) {
        if (this.pageIndex.has(id) && !changed.has(id)) this.sent.set(id, { ...item, revision });
      }
      for (const id of previousResident) {
        if (this.pageIndex.has(id) && !changed.has(id)) this.resident.add(id);
      }
    }
  }

  start() {
    if (!this.running) {
      this.running = this.drain().finally(() => {
        this.running = null;
        if (this.next()) return this.start();
      });
    }
    return this.running;
  }

  next(current = this.state()) {
    if (
      this.indexDocument !== current.document ||
      this.indexPages !== current.document.pages ||
      this.indexRevision !== current.revision
    )
      return;
    return this.wanted.find((item) => {
      const sent = this.sent.get(item.id);
      return (
        !this.failed.has(item.id) &&
        (!sent || sent.revision !== item.revision || sent.maxSide < item.maxSide)
      );
    });
  }

  invalidate() {
    this.active?.controller.abort();
    this.generation++;
    this.contentEpoch++;
    this.wanted = [];
    this.wantedById.clear();
    this.resident.clear();
    this.sent.clear();
    this.failed.clear();
    this.pageIndex.clear();
    this.indexDocument = null;
    this.indexPages = null;
    this.indexRevision = null;
  }

  async drain() {
    for (;;) {
      const current = this.state();
      const next = this.next(current);
      if (!next) return;
      const page = this.pageIndex.get(next.id);
      if (!page) {
        this.failed.add(next.id);
        continue;
      }
      const generation = this.generation;
      const contentEpoch = this.contentEpoch;
      const controller = new AbortController();
      this.active = { id: next.id, controller };
      try {
        const image = await this.render(page, next.maxSide, { signal: controller.signal });
        const live = this.state();
        const wanted = this.wantedById.get(next.id);
        if (
          contentEpoch !== this.contentEpoch ||
          current.document !== live.document ||
          next.revision !== live.revision ||
          !wanted
        )
          continue;
        await this.deliver(next.id, next.revision, image);
        // The bridge is normally synchronous. An asynchronous embedding host
        // must not let a late acknowledgement repopulate invalidated metadata.
        if (
          contentEpoch !== this.contentEpoch ||
          (!this.wantedById.has(next.id) && !this.resident.has(next.id))
        )
          continue;
        this.sent.delete(next.id);
        this.sent.set(next.id, { revision: next.revision, maxSide: next.maxSide });
        // Retain only bounded delivery metadata, never another pixel cache.
        while (this.sent.size > this.sentLimit) this.sent.delete(this.sent.keys().next().value);
      } catch (error) {
        if (controller.signal.aborted) continue;
        if (generation === this.generation) this.failed.add(next.id);
        this.onError('Page preview could not be made', next.id, error);
      } finally {
        if (this.active?.controller === controller) this.active = null;
      }
    }
  }
}
