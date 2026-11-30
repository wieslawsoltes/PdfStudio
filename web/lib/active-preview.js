const MAX_ACTIVE_PREVIEW = 1500;

/** Physical raster pixels for a native page rectangle expressed in CSS pixels. */
export function activePreviewResolution(cssMaxSide, devicePixelRatio = 1) {
  if (!Number.isFinite(cssMaxSide) || cssMaxSide <= 0) return MAX_ACTIVE_PREVIEW;
  const ratio = Number.isFinite(devicePixelRatio) && devicePixelRatio > 0 ? devicePixelRatio : 1;
  return Math.min(
    MAX_ACTIVE_PREVIEW,
    Math.max(128, Math.ceil((cssMaxSide * ratio * 1.25) / 128) * 128),
  );
}

function sameScope(a, b) {
  return (
    a &&
    b &&
    a.document === b.document &&
    a.page.id === b.page.id &&
    a.mode === b.mode &&
    a.epoch === b.epoch
  );
}

/** Metadata-only active bitmap ownership. Pixel retention stays in the existing
 * PDF renderer/native caches. Demand can sharpen a preview, never replace a
 * sharper delivered or pending preview with a lower-resolution result. */
export class ActivePreviewScheduler {
  constructor({ state, render, deliver }) {
    this.state = state;
    this.render = render;
    this.deliver = deliver;
    this.delivered = null;
    this.pending = null;
  }

  request(maxSide) {
    const scope = this.state();
    if (!scope) return Promise.resolve();
    if (sameScope(this.delivered?.scope, scope) && this.delivered.maxSide >= maxSide)
      return Promise.resolve();
    if (sameScope(this.pending?.scope, scope) && this.pending.maxSide >= maxSide)
      return this.pending.promise;
    this.pending?.controller.abort();
    const entry = { scope, maxSide, controller: new AbortController(), promise: null };
    this.pending = entry;
    const replacement = () => {
      const next = this.pending;
      return next !== entry && sameScope(next?.scope, scope) ? next.promise : undefined;
    };
    entry.promise = Promise.resolve()
      .then(() => this.render(scope, maxSide, { signal: entry.controller.signal }))
      .then((image) => {
        if (
          entry.controller.signal.aborted ||
          this.pending !== entry ||
          !sameScope(scope, this.state())
        )
          return replacement();
        this.deliver(scope, image);
        this.delivered = { scope, maxSide };
      })
      .catch((error) => {
        if (!entry.controller.signal.aborted) throw error;
        // A caller awaiting an edit's preview also waits for its replacement
        // when zoom/resize requested a sharper image of that same revision.
        return replacement();
      })
      .finally(() => {
        if (this.pending === entry) this.pending = null;
      });
    return entry.promise;
  }

  advance(before, after, invalidatedIds) {
    const scope = this.state();
    const previous = this.delivered;
    if (previous?.scope.document !== after) {
      const preserve =
        Array.isArray(invalidatedIds) &&
        previous?.scope.document === before &&
        scope &&
        previous.scope.page.id === scope.page.id &&
        previous.scope.mode === scope.mode &&
        previous.scope.epoch === scope.epoch &&
        !invalidatedIds.includes(scope.page.id);
      this.delivered = preserve ? { ...previous, scope } : null;
    }
    if (this.pending && this.pending.scope.document !== after) {
      this.pending.controller.abort();
      this.pending = null;
    }
  }

  invalidate() {
    this.delivered = null;
    this.pending?.controller.abort();
    this.pending = null;
  }
}
