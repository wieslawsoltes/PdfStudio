// PDF.js' public range transport takes ownership of every supplied Uint8Array.
// Read fresh Blob slices so immutable source assets never become detached, and
// a first-page preview need not materialize an unrelated large image/attachment.
export const PDF_RANGE_CHUNK_BYTES = 64 * 1024;
export const PDF_RANGE_THRESHOLD_BYTES = 1024 * 1024;

function aborted(reason) {
  return reason instanceof Error
    ? reason
    : new DOMException('PDF source reading was cancelled.', 'AbortError');
}

class BlobRangeReader {
  #blob;
  #queue = [];
  #active = new Set();
  #limit;
  #error = null;
  #failed = Promise.withResolvers();
  #onRead;
  #onFailure;

  constructor(blob, { concurrency = 4, onRead = () => {}, onFailure = () => {} } = {}) {
    this.#blob = blob;
    this.#limit = concurrency;
    this.#onRead = onRead;
    this.#onFailure = onFailure;
    this.failure = this.#failed.promise;
    // Failure may occur during an already-open document's later page request.
    // The loading task is destroyed separately to reject its outstanding work.
    void this.failure.catch(() => {});
  }

  read(begin, end, kind) {
    if (this.#error) return Promise.reject(this.#error);
    if (
      !Number.isSafeInteger(begin) ||
      !Number.isSafeInteger(end) ||
      begin < 0 ||
      end <= begin ||
      end > this.#blob.size
    ) {
      const error = new Error('The PDF renderer requested an invalid source byte range.');
      this.fail(error);
      return Promise.reject(error);
    }
    const request = { begin, end, kind, ...Promise.withResolvers() };
    this.#queue.push(request);
    this.#drain();
    return request.promise;
  }

  get closed() {
    return this.#error !== null;
  }

  #drain() {
    while (!this.#error && this.#active.size < this.#limit && this.#queue.length) {
      const request = this.#queue.shift();
      this.#active.add(request);
      // Keep only this physical slice alive while a read is in flight. Closing
      // a project drops the original Blob and every queued request immediately.
      const blob = this.#blob;
      Promise.resolve()
        .then(() => blob.slice(request.begin, request.end).arrayBuffer())
        .then((buffer) => {
          if (this.#error) return;
          if (buffer.byteLength !== request.end - request.begin)
            throw new Error('The original PDF source returned an incomplete byte range.');
          this.#onRead({
            begin: request.begin,
            end: request.end,
            bytes: buffer.byteLength,
            kind: request.kind,
          });
          request.resolve(new Uint8Array(buffer));
        })
        .catch((error) => this.fail(error))
        .finally(() => {
          this.#active.delete(request);
          this.#drain();
        });
    }
  }

  fail(error, notify = true) {
    if (this.#error) return;
    this.#error = error instanceof Error ? error : new Error(String(error));
    this.#blob = null;
    for (const request of [...this.#active, ...this.#queue]) request.reject(this.#error);
    this.#queue.length = 0;
    this.#failed.reject(this.#error);
    if (notify) this.#onFailure(this.#error);
  }

  abort(reason) {
    this.fail(aborted(reason), false);
  }
}

/** Construct a public PDF.js DocumentInitParameters source from immutable data.
 * Small files use one fresh buffer. Large files use true on-demand Blob slices;
 * disabling both streaming and auto-fetch prevents background full-file reads.
 * The returned abort must be called when its loading task is destroyed. */
export async function pdfBlobSource(
  pdfjs,
  blob,
  {
    signal,
    onRead,
    onFailure,
    rangeThreshold = PDF_RANGE_THRESHOLD_BYTES,
    chunkSize = PDF_RANGE_CHUNK_BYTES,
    concurrency = 4,
  } = {},
) {
  if (!(blob instanceof Blob) || !Number.isSafeInteger(blob.size) || blob.size <= 0)
    throw new Error('The original PDF source is empty or invalid.');
  if (
    !Number.isSafeInteger(rangeThreshold) ||
    rangeThreshold < 0 ||
    !Number.isSafeInteger(chunkSize) ||
    chunkSize < 1 ||
    !Number.isSafeInteger(concurrency) ||
    concurrency < 1 ||
    concurrency > 16
  )
    throw new Error('Invalid PDF source range configuration.');
  if (signal?.aborted) throw aborted(signal.reason);
  const reader = new BlobRangeReader(blob, { concurrency, onRead, onFailure });
  const cancel = () => reader.abort(signal.reason);
  signal?.addEventListener('abort', cancel, { once: true });
  const range = blob.size > rangeThreshold;
  try {
    const initial = await reader.read(
      0,
      range ? Math.min(chunkSize, blob.size) : blob.size,
      range ? 'initial' : 'full',
    );
    if (signal?.aborted) throw aborted(signal.reason);
    if (!range)
      return {
        parameters: { data: initial },
        failure: reader.failure,
        abort: (reason) => reader.abort(reason),
      };
    const length = blob.size,
      name = blob.name || null;
    const transport = new (class extends pdfjs.PDFDataRangeTransport {
      constructor() {
        super(length, initial, true, name);
      }

      requestDataRange(begin, end) {
        void reader
          .read(begin, end, 'range')
          .then((bytes) => {
            if (!reader.closed) this.onDataRange(begin, bytes);
          })
          .catch((error) => reader.fail(error));
      }

      abort() {
        reader.abort();
      }
    })();
    return {
      parameters: {
        range: transport,
        rangeChunkSize: chunkSize,
        disableAutoFetch: true,
        disableStream: true,
      },
      failure: reader.failure,
      abort: (reason) => reader.abort(reason),
    };
  } catch (error) {
    reader.abort(error);
    throw error;
  } finally {
    // The caller's signal controls opening only. Cached documents outlive that
    // caller; subsequent range reads belong to the loading-task lifetime.
    signal?.removeEventListener('abort', cancel);
  }
}
