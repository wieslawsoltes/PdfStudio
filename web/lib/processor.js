/** Serial worker queue bounds peak memory while keeping the FerroUI thread responsive. */
export class Processor {
  constructor() {
    this.serial = Promise.resolve();
    this.sequence = 0;
    this.pending = new Map();
    this.worker = new Worker(new URL('processing-worker.js', document.baseURI), { type: 'module' });
    this.worker.onmessage = ({ data }) => {
      const item = this.pending.get(data.id);
      if (!item) return;
      this.pending.delete(data.id);
      if (data.error) {
        const error = new Error(data.error);
        if (typeof data.code === 'string') error.code = data.code;
        item.reject(error);
      } else item.resolve(data.result);
    };
    this.worker.onerror = (event) => {
      this.failure = new Error(
        event.message || 'The image engine could not load. Reload Pdf Studio.',
      );
      for (const item of this.pending.values()) item.reject(this.failure);
      this.pending.clear();
    };
  }
  call(operation, image = {}, settings = {}) {
    const run = () =>
      new Promise((resolve, reject) => {
        if (this.failure) {
          reject(this.failure);
          return;
        }
        const id = ++this.sequence;
        this.pending.set(id, { resolve, reject });
        const pixels = image.pixels?.slice().buffer;
        try {
          this.worker.postMessage(
            { id, operation, pixels, width: image.width, height: image.height, settings },
            pixels ? [pixels] : [],
          );
        } catch (error) {
          this.pending.delete(id);
          reject(error);
        }
      });
    const task = this.serial.then(run, run);
    this.serial = task.catch(() => {});
    return task;
  }
  ready() {
    return this.call('ready');
  }
  /** Typed binary request for reusable PDF editing services, serialized with imaging. */
  request(operation, payload = {}) {
    return this.enqueue(() => this.send(operation, payload));
  }
  /**
   * Immutable source identity avoids reading/copying an entire PDF for a resident
   * editor. Resolve bytes only after an authoritative cache miss. The retry is
   * inside the same queue item so another mutation cannot interleave with it.
   * The loader must return a fresh, exclusively owned buffer (Blob.arrayBuffer).
   */
  requestSource(operation, payload, sourceKey, loadBytes) {
    return this.enqueue(async () => {
      try {
        return await this.send(operation, { ...payload, sourceKey });
      } catch (error) {
        if (error.code !== 'PDF_SOURCE_CACHE_MISS') throw error;
        const bytes = await loadBytes();
        return this.send(operation, { ...payload, sourceKey, bytes }, new Set(['bytes']));
      }
    });
  }
  enqueue(run) {
    const task = this.serial.then(run, run);
    this.serial = task.catch(() => {});
    return task;
  }
  send(operation, payload, owned = new Set()) {
    return new Promise((resolve, reject) => {
      if (this.failure) return reject(this.failure);
      const id = ++this.sequence;
      this.pending.set(id, { resolve, reject });
      const data = { ...payload, id, operation };
      const transfer = [];
      for (const name of ['bytes', 'font', 'imageBytes', 'clipboardBytes', 'formDataBytes', 'cms'])
        if (data[name]) {
          data[name] = transferBuffer(data[name], owned.has(name));
          transfer.push(data[name]);
        }
      if (Array.isArray(data.fonts))
        data.fonts = data.fonts.map((font) => {
          const bytes = transferBuffer(font.bytes);
          transfer.push(bytes);
          return { name: font.name, faceIndex: font.faceIndex ?? 0, bytes };
        });
      try {
        this.worker.postMessage(data, transfer);
      } catch (error) {
        this.pending.delete(id);
        reject(error);
      }
    });
  }
  close() {
    this.failure = new Error('Processing cancelled.');
    this.worker.terminate();
    for (const item of this.pending.values()) item.reject(this.failure);
    this.pending.clear();
  }
}

function transferBuffer(value, owned = false) {
  const view = ArrayBuffer.isView(value)
    ? new Uint8Array(value.buffer, value.byteOffset, value.byteLength)
    : new Uint8Array(value);
  return owned && view.byteOffset === 0 && view.byteLength === view.buffer.byteLength
    ? view.buffer
    : view.slice().buffer;
}

/** Compatibility for embedding hosts implementing only the binary request API. */
export function requestPdfSource(processor, operation, payload, sourceKey, loadBytes) {
  return processor.requestSource
    ? processor.requestSource(operation, payload, sourceKey, loadBytes)
    : Promise.resolve(loadBytes()).then((bytes) =>
        processor.request(operation, { ...payload, sourceKey, bytes }),
      );
}
