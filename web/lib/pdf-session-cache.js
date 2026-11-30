/** Worker-local parsed PDF revisions. Keys identify immutable source assets;
 * changing a key's bytes is an error, never a cache invalidation strategy.
 *
 * A lease removes its entry from the LRU for the duration of a request. Editing
 * consumes that source lease and can retain only a distinct checkpointed result
 * identity. A failed request frees the lease, including partially applied
 * multi-stage binary edits. Undo reloads the immutable original asset.
 *
 * Limits cover retained serialized source/font bytes and inspection JSON. The
 * ordinary aggregate budget is 128 MiB. One larger revision may use up to
 * 256 MiB after evicting all other revisions, so large documents still benefit
 * from reuse. Entries above that hard limit are never retained.
 * Parsed Wasm graphs have their own parser object/stream limits; these budgets
 * are not claims about the total Wasm heap. Oversized sources still work through
 * an uncached lease instead of accumulating resident document copies.
 */
export const PDF_SESSION_LIMITS = Object.freeze({
  entries: 2,
  sourceBytes: 128 * 1024 * 1024,
  maxEntryBytes: 256 * 1024 * 1024,
  inspectionBytes: 8 * 1024 * 1024,
  inspectionEntries: 32,
});

function error(code, message) {
  return Object.assign(new Error(message), { code });
}
function key(value, label) {
  if (value == null) return null;
  if (typeof value !== 'string' || !/^[A-Za-z0-9][A-Za-z0-9._:-]{0,255}$/.test(value))
    throw error('PDF_SOURCE_KEY_INVALID', `${label} must be an immutable source identity.`);
  return value;
}
function bytes(value) {
  if (value == null) return null;
  if (value instanceof Uint8Array) return value;
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  throw new Error('PDF and font inputs must be byte arrays.');
}
function equal(left, right) {
  if (left === right) return true;
  if (!left || !right || left.byteLength !== right.byteLength) return false;
  for (let i = 0; i < left.byteLength; i++) if (left[i] !== right[i]) return false;
  return true;
}
function fontConfiguration(data) {
  const defaultFont = bytes(data.font);
  const faces = (data.fonts || []).map((face) => ({
    name: face.name,
    index: face.faceIndex || 0,
    bytes: bytes(face.bytes),
  }));
  return {
    defaultFont,
    faces,
    byteLength:
      (defaultFont?.byteLength || 0) +
      faces.reduce((sum, face) => sum + (face.bytes?.byteLength || 0), 0),
  };
}
function equalFonts(left, right) {
  return (
    equal(left.defaultFont, right.defaultFont) &&
    left.faces.length === right.faces.length &&
    left.faces.every(
      (face, index) =>
        face.name === right.faces[index].name &&
        face.index === right.faces[index].index &&
        equal(face.bytes, right.faces[index].bytes),
    )
  );
}
function retainFonts(configuration) {
  return {
    defaultFont: configuration.defaultFont?.slice() || null,
    faces: configuration.faces.map((face) => ({ ...face, bytes: face.bytes?.slice() || null })),
    byteLength: configuration.byteLength,
  };
}

export class PdfSessionCache {
  constructor({ create, limits = PDF_SESSION_LIMITS, now = () => performance.now() }) {
    this.create = create;
    this.limits = { ...PDF_SESSION_LIMITS, ...limits };
    for (const value of Object.values(this.limits))
      if (!Number.isSafeInteger(value) || value < 1) throw new Error('Invalid PDF cache limit.');
    this.now = now;
    this.entries = new Map();
    this.sourceBytes = 0;
    this.counters = {
      opens: 0,
      hits: 0,
      misses: 0,
      keyMismatches: 0,
      configurationChanges: 0,
      evictions: 0,
      bypasses: 0,
      checkpoints: 0,
      inspections: 0,
      inspectionHits: 0,
      cmapPasses: 0,
      fontRegistrations: 0,
      openMs: 0,
      inspectionMs: 0,
      checkpointMs: 0,
    };
  }
  remove(sourceKey, dispose = true) {
    const entry = this.entries.get(sourceKey);
    if (!entry) return null;
    this.entries.delete(sourceKey);
    this.sourceBytes -= entry.byteLength;
    if (dispose) entry.editor.free();
    return entry;
  }
  clear(sourceKey = null) {
    if (sourceKey != null) this.remove(key(sourceKey, 'Source key'));
    else for (const sourceKey of [...this.entries.keys()]) this.remove(sourceKey);
  }
  stats() {
    return {
      ...this.counters,
      entries: this.entries.size,
      sourceBytes: this.sourceBytes,
      inspectionBytes: [...this.entries.values()].reduce(
        (sum, entry) => sum + entry.inspectionBytes,
        0,
      ),
      limits: { ...this.limits },
    };
  }
  acquire(data, { mutable = false } = {}) {
    const sourceKey = key(data.sourceKey, 'Source key');
    const resultKey = key(data.resultSourceKey, 'Result source key');
    if (resultKey && (!mutable || resultKey === sourceKey || this.entries.has(resultKey)))
      throw error(
        'PDF_SOURCE_KEY_INVALID',
        'An edit requires a new, unused result source identity.',
      );
    const options =
      typeof data.options === 'string' ? JSON.parse(data.options) : data.options || {};
    if (!options || typeof options !== 'object' || Array.isArray(options))
      throw new Error('PDF open options must be an object.');
    // Even an explicitly supplied password:null policy is handled by an
    // isolated lease. No credential or nondefault permission option is retained.
    const reusable = sourceKey != null && options && Object.keys(options).length === 0;
    const configuration = fontConfiguration(data);
    let input = bytes(data.bytes);
    const known = this.entries.get(sourceKey);
    let entry = reusable ? known : null;
    if (known && input && !equal(known.bytes, input)) {
      this.counters.keyMismatches++;
      throw error(
        'PDF_SOURCE_KEY_MISMATCH',
        'PDF bytes do not match their immutable source identity.',
      );
    }
    if (entry) {
      this.remove(sourceKey, false);
      if (!equalFonts(entry.fonts, configuration)) {
        this.counters.configurationChanges++;
        input ||= entry.bytes;
        entry.editor.free();
        entry = null;
      } else this.counters.hits++;
    }
    if (!entry) {
      if (!input) {
        this.counters.misses++;
        throw error(
          'PDF_SOURCE_CACHE_MISS',
          'The parsed PDF revision was evicted. Reload its source bytes.',
        );
      }
      const incomingBytes = input.byteLength + configuration.byteLength;
      // Reserve room before parsing. An uncached large input must not coexist
      // with an otherwise full cache of parsed document graphs.
      while (
        this.entries.size &&
        (this.entries.size >= this.limits.entries ||
          this.sourceBytes + incomingBytes > this.limits.sourceBytes)
      ) {
        this.remove(this.entries.keys().next().value);
        this.counters.evictions++;
      }
      this.counters.opens++;
      const started = this.now();
      let editor;
      try {
        editor = this.create(input, JSON.stringify(options));
        if (configuration.defaultFont) {
          editor.setFont(configuration.defaultFont);
          this.counters.fontRegistrations++;
        }
        for (const face of configuration.faces) {
          editor.registerFontFace(face.name, face.bytes, face.index);
          this.counters.fontRegistrations++;
        }
      } catch (error) {
        editor?.free();
        throw error;
      } finally {
        this.counters.openMs += this.now() - started;
      }
      const byteLength = input.byteLength + configuration.byteLength;
      const retainable = reusable && byteLength <= this.limits.maxEntryBytes;
      entry = {
        editor,
        bytes: retainable ? input.slice() : input,
        fonts: retainable ? retainFonts(configuration) : configuration,
        byteLength,
        retainable,
        inspections: new Map(),
        inspectionBytes: 0,
        cmapWarnings: [],
        cmapsPrepared: false,
      };
      if (!retainable) this.counters.bypasses++;
    }
    if (mutable) this.invalidate(entry);
    return { entry, sourceKey, resultKey, retainKey: mutable ? null : sourceKey, released: false };
  }
  invalidate(entry) {
    entry.inspections.clear();
    entry.inspectionBytes = 0;
  }
  json(entry, name, inspect) {
    let encoded = entry.inspections.get(name);
    if (encoded !== undefined) {
      this.counters.inspectionHits++;
      entry.inspections.delete(name);
      entry.inspections.set(name, encoded);
      return JSON.parse(encoded);
    }
    this.counters.inspections++;
    const started = this.now();
    try {
      encoded = inspect();
    } finally {
      this.counters.inspectionMs += this.now() - started;
    }
    const value = JSON.parse(encoded);
    const size = encoded.length * 2;
    if (entry.retainable && size <= this.limits.inspectionBytes) {
      while (
        entry.inspections.size &&
        (entry.inspectionBytes + size > this.limits.inspectionBytes ||
          entry.inspections.size >= this.limits.inspectionEntries)
      ) {
        const oldest = entry.inspections.keys().next().value;
        entry.inspectionBytes -= entry.inspections.get(oldest).length * 2;
        entry.inspections.delete(oldest);
      }
      entry.inspections.set(name, encoded);
      entry.inspectionBytes += size;
    }
    return value;
  }
  checkpoint(lease) {
    const started = this.now();
    let output;
    try {
      output = lease.entry.editor.saveCheckpoint();
      this.counters.checkpoints++;
    } finally {
      this.counters.checkpointMs += this.now() - started;
    }
    const entry = lease.entry;
    this.invalidate(entry);
    entry.cmapsPrepared = false;
    entry.byteLength = output.byteLength + entry.fonts.byteLength;
    entry.retainable &&= entry.byteLength <= this.limits.maxEntryBytes;
    if (lease.resultKey && entry.retainable) {
      // The response buffer is transferred to the host; keep an independent
      // immutable byte snapshot for collision checks and configuration changes.
      entry.bytes = output.slice();
      lease.retainKey = lease.resultKey;
    }
    return output;
  }
  release(lease, success) {
    if (lease.released) throw new Error('The PDF source lease has already finished.');
    lease.released = true;
    const entry = lease.entry;
    if (!success || !entry.retainable || !lease.retainKey) {
      entry.editor.free();
      return;
    }
    while (
      this.entries.size &&
      (this.entries.size >= this.limits.entries ||
        this.sourceBytes + entry.byteLength > this.limits.sourceBytes)
    ) {
      this.remove(this.entries.keys().next().value);
      this.counters.evictions++;
    }
    // The worker serializes requests, so a live lease cannot race another
    // completion with the same identity.
    if (this.entries.has(lease.retainKey)) {
      entry.editor.free();
      throw error('PDF_SOURCE_KEY_MISMATCH', 'A PDF revision identity was already retained.');
    }
    this.entries.set(lease.retainKey, entry);
    this.sourceBytes += entry.byteLength;
  }
}
