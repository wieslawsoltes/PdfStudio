/**
 * Sequential, latest-viewport-wins preview scheduling. Only visible page IDs
 * cross the native bridge; neither PDFs nor undo state are modified. There is
 * no second RGBA cache in JavaScript: the retained view owns bounded bitmaps.
 */
export class PagePreviewScheduler {
  constructor({ state, render, deliver, onError = console.warn }) {
    this.state = state;
    this.render = render;
    this.deliver = deliver;
    this.onError = onError;
    this.wanted = [];
    this.sent = new Map();
    this.failed = new Set();
    this.running = null;
    this.generation = 0;
  }

  request({ revision, pages = [] } = {}) {
    const current = this.state();
    if (!Number.isSafeInteger(revision) || revision !== current.revision) return;
    const byId = new Map(current.document.pages.map((page) => [page.id, page]));
    const seen = new Set();
    this.wanted = (Array.isArray(pages) ? pages : []).slice(0, 12).flatMap((entry) => {
      if (!entry || !byId.has(entry.id) || seen.has(entry.id)) return [];
      seen.add(entry.id);
      const requested = Number(entry.maxSide);
      return [
        {
          id: entry.id,
          revision,
          maxSide: Number.isFinite(requested)
            ? Math.round(Math.max(256, Math.min(1200, requested)))
            : 900,
        },
      ];
    });
    this.generation++;
    this.failed.clear();
    for (const [id, item] of this.sent) {
      if (!seen.has(id) || item.revision !== revision) this.sent.delete(id);
    }
    return this.start();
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

  next() {
    const current = this.state();
    return this.wanted.find((item) => {
      const sent = this.sent.get(item.id);
      return (
        item.revision === current.revision &&
        !this.failed.has(item.id) &&
        (!sent || sent.revision !== item.revision || sent.maxSide < item.maxSide)
      );
    });
  }

  invalidate() {
    this.generation++;
    this.wanted = [];
    this.sent.clear();
    this.failed.clear();
  }

  async drain() {
    for (;;) {
      const current = this.state();
      const next = this.next();
      if (!next) return;
      const page = current.document.pages.find((item) => item.id === next.id);
      if (!page) {
        this.failed.add(next.id);
        continue;
      }
      const generation = this.generation;
      try {
        const image = await this.render(page, next.maxSide);
        const live = this.state();
        const wanted = this.wanted.find(
          (item) => item.id === next.id && item.revision === next.revision,
        );
        if (current.document !== live.document || next.revision !== live.revision || !wanted)
          continue;
        await this.deliver(next.id, next.revision, image);
        this.sent.set(next.id, { revision: next.revision, maxSide: next.maxSide });
      } catch (error) {
        if (generation === this.generation) this.failed.add(next.id);
        this.onError('Page preview could not be made', next.id, error);
      }
    }
  }
}
