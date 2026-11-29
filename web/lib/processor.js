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
      data.error ? item.reject(new Error(data.error)) : item.resolve(data.result);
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
    const run = () =>
      new Promise((resolve, reject) => {
        if (this.failure) return reject(this.failure);
        const id = ++this.sequence;
        this.pending.set(id, { resolve, reject });
        const data = { ...payload, id, operation };
        const transfer = [];
        for (const name of ['bytes', 'font', 'imageBytes', 'clipboardBytes', 'cms'])
          if (data[name]) {
            data[name] = new Uint8Array(data[name]).slice().buffer;
            transfer.push(data[name]);
          }
        if (Array.isArray(data.fonts))
          data.fonts = data.fonts.map((font) => {
            const bytes = new Uint8Array(font.bytes).slice().buffer;
            transfer.push(bytes);
            return { name: font.name, bytes };
          });
        try {
          this.worker.postMessage(data, transfer);
        } catch (error) {
          this.pending.delete(id);
          reject(error);
        }
      });
    const task = this.serial.then(run, run);
    this.serial = task.catch(() => {});
    return task;
  }
  close() {
    this.failure = new Error('Processing cancelled.');
    this.worker.terminate();
    for (const item of this.pending.values()) item.reject(this.failure);
    this.pending.clear();
  }
}
