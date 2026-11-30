/** Immutable worker-side PDF bytes. Appending a checkpoint shares all preceding
 * segments; only an explicit materialization allocates a complete document. */
export class PdfByteSnapshot {
  #segments;
  #length;

  constructor(bytes, { owned = false } = {}) {
    if (!(bytes instanceof Uint8Array)) throw new TypeError('PDF bytes must be a Uint8Array.');
    // A dedicated worker owns transferred/structured-cloned ArrayBuffers. A
    // SharedArrayBuffer or a borrowed embedding-host view still needs a copy.
    const retained = owned && bytes.buffer instanceof ArrayBuffer ? bytes : bytes.slice();
    this.#segments = retained.byteLength ? [retained] : [];
    this.#length = retained.byteLength;
  }

  get byteLength() {
    return this.#length;
  }

  get segments() {
    return this.#segments.length;
  }

  append(bytes, { baseLength, length } = {}) {
    if (
      !(bytes instanceof Uint8Array) ||
      baseLength !== this.#length ||
      !Number.isSafeInteger(length) ||
      length !== baseLength + bytes.byteLength
    )
      throw new Error('The PDF checkpoint does not extend its immutable source.');
    if (!bytes.byteLength) return this;
    const next = new PdfByteSnapshot(new Uint8Array());
    // The response bytes are transferred out of this worker after checkpointing.
    // Retain only the new suffix independently; never copy the existing prefix.
    next.#segments = [...this.#segments, bytes.slice()];
    next.#length = length;
    return next;
  }

  equals(bytes) {
    if (!(bytes instanceof Uint8Array) || bytes.byteLength !== this.#length) return false;
    let offset = 0;
    for (const segment of this.#segments) {
      for (let index = 0; index < segment.byteLength; index++)
        if (bytes[offset + index] !== segment[index]) return false;
      offset += segment.byteLength;
    }
    return true;
  }

  materialize() {
    const result = new Uint8Array(this.#length);
    let offset = 0;
    for (const segment of this.#segments) {
      result.set(segment, offset);
      offset += segment.byteLength;
    }
    return result;
  }
}
