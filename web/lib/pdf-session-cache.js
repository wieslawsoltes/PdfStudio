import { PdfByteSnapshot } from './pdf-byte-snapshot.js';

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
      checkpointPayloadBytes: 0,
      checkpointDocumentBytes: 0,
      incrementalCheckpoints: 0,
      replacementCheckpoints: 0,
      unchangedCheckpoints: 0,
      sourceMaterializations: 0,
      sourceMaterializedBytes: 0,
      fontPayloadHits: 0,
      fontPayloadMisses: 0,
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
      sourceSegments: [...this.entries.values()].reduce(
        (sum, entry) => sum + entry.snapshot.segments,
        0,
      ),
      inspectionBytes: [...this.entries.values()].reduce(
        (sum, entry) => sum + entry.inspectionBytes,
        0,
      ),
      limits: { ...this.limits },
    };
  }
  acquire(data, { mutable = false, ownedInput = false, preserveFonts = false } = {}) {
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
    let input = bytes(data.bytes);
    const known = this.entries.get(sourceKey);
    let entry = reusable ? known : null;
    if (known && input && !known.snapshot.equals(input)) {
      this.counters.keyMismatches++;
      throw error(
        'PDF_SOURCE_KEY_MISMATCH',
        'PDF bytes do not match their immutable source identity.',
      );
    }
    let configurationKey = key(data.fontConfigurationKey, 'Font configuration key');
    let configuration;
    if (
      preserveFonts &&
      !mutable &&
      entry &&
      !('font' in data) &&
      !('fonts' in data) &&
      !configurationKey &&
      data.fontConfigurationOnly !== true
    ) {
      // Serialization-only reads need no fonts. Preserve the exact retained
      // editor configuration instead of reopening it with an empty one.
      configuration = entry.fonts;
      configurationKey = entry.fontConfigurationKey;
    } else if (data.fontConfigurationOnly === true) {
      if (!known && !input) {
        this.counters.misses++;
        throw error('PDF_SOURCE_CACHE_MISS', 'Reload the immutable PDF source and its fonts.');
      }
      if (!entry || !configurationKey || entry.fontConfigurationKey !== configurationKey) {
        this.counters.fontPayloadMisses++;
        throw error('PDF_FONT_CACHE_MISS', 'Reload the requested immutable font configuration.');
      }
      configuration = entry.fonts;
      this.counters.fontPayloadHits++;
    } else {
      configuration = fontConfiguration(data);
      if (
        known &&
        configurationKey &&
        known.fontConfigurationKey === configurationKey &&
        !equalFonts(known.fonts, configuration)
      )
        throw error(
          'PDF_FONT_KEY_MISMATCH',
          'Font bytes do not match their immutable configuration identity.',
        );
    }
    if (entry) {
      this.remove(sourceKey, false);
      if (!equalFonts(entry.fonts, configuration)) {
        this.counters.configurationChanges++;
        if (!input) {
          input = entry.snapshot.materialize();
          ownedInput = true;
          this.counters.sourceMaterializations++;
          this.counters.sourceMaterializedBytes += input.byteLength;
        }
        entry.editor.free();
        entry = null;
      } else {
        this.counters.hits++;
        entry.fontConfigurationKey = configurationKey;
      }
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
        snapshot: new PdfByteSnapshot(input, { owned: ownedInput }),
        fonts: retainable ? retainFonts(configuration) : configuration,
        fontConfigurationKey: configurationKey,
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
  checkpoint(lease, options) {
    const started = this.now();
    let output;
    try {
      output = lease.entry.editor.saveCheckpoint();
    } finally {
      this.counters.checkpointMs += this.now() - started;
    }
    this.acceptCheckpoint(
      lease,
      {
        kind: 'replace',
        baseLength: lease.entry.snapshot.byteLength,
        length: output.byteLength,
        bytes: output,
      },
      options,
    );
    return output;
  }
  checkpointDelta(lease, options) {
    if (typeof lease.entry.editor.saveCheckpointDelta !== 'function') {
      const baseLength = lease.entry.snapshot.byteLength,
        bytes = this.checkpoint(lease, options);
      return { kind: 'replace', baseLength, length: bytes.byteLength, bytes };
    }
    const started = this.now();
    let artifact;
    try {
      artifact = lease.entry.editor.saveCheckpointDelta();
      const revision = {
        kind: artifact.kind(),
        baseLength: artifact.baseLength(),
        length: artifact.length(),
        bytes: artifact.takeBytes(),
      };
      this.acceptCheckpoint(lease, revision, options);
      return revision;
    } finally {
      artifact?.free();
      this.counters.checkpointMs += this.now() - started;
    }
  }
  acceptCheckpoint(lease, revision, { preservePreparedCMaps = false } = {}) {
    const entry = lease.entry,
      { kind, baseLength, length, bytes: output } = revision;
    if (
      !['append', 'replace', 'unchanged'].includes(kind) ||
      !(output instanceof Uint8Array) ||
      baseLength !== entry.snapshot.byteLength ||
      !Number.isSafeInteger(length) ||
      length < 1 ||
      (kind === 'replace' && length !== output.byteLength) ||
      (kind !== 'replace' && length !== baseLength + output.byteLength) ||
      (kind === 'unchanged' && output.byteLength !== 0)
    )
      throw error('PDF_CHECKPOINT_INVALID', 'The PDF engine returned an invalid checkpoint.');
    this.invalidate(entry);
    entry.cmapsPrepared &&= preservePreparedCMaps;
    entry.byteLength = length + entry.fonts.byteLength;
    entry.retainable &&= entry.byteLength <= this.limits.maxEntryBytes;
    if (lease.resultKey && entry.retainable) {
      entry.snapshot =
        kind === 'replace'
          ? new PdfByteSnapshot(output)
          : entry.snapshot.append(output, { baseLength, length });
      lease.retainKey = lease.resultKey;
    }
    this.counters.checkpoints++;
    this.counters.checkpointPayloadBytes += output.byteLength;
    this.counters.checkpointDocumentBytes += length;
    this.counters[
      kind === 'append'
        ? 'incrementalCheckpoints'
        : kind === 'replace'
          ? 'replacementCheckpoints'
          : 'unchangedCheckpoints'
    ]++;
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
