import { createWorker } from 'tesseract.js';
import { imageDataCanvas, makeCanvas } from './images.js';
import { OcrResultCache, copyOcrResult } from './ocr-result-cache.js';
export const validOcrLanguage = (language) =>
  typeof language === 'string' &&
  /^(eng|pol|deu|fra|spa|ita|por|nld)(\+(eng|pol|deu|fra|spa|ita|por|nld))*$/.test(language);
const cancelled = () => new DOMException('Text recognition cancelled.', 'AbortError');
function cancellation() {
  let reject;
  const promise = new Promise((_, r) => {
    reject = r;
  });
  promise.catch(() => {});
  return { promise, reject, controller: new AbortController() };
}
function waitForResult(promise, signal) {
  if (!signal) return promise;
  if (signal.aborted) return Promise.reject(cancelled());
  return new Promise((resolve, reject) => {
    const abort = () => reject(cancelled());
    signal.addEventListener('abort', abort, { once: true });
    promise.then(
      (result) => {
        signal.removeEventListener('abort', abort);
        resolve(result);
      },
      (error) => {
        signal.removeEventListener('abort', abort);
        reject(error);
      },
    );
    if (signal.aborted) abort();
  });
}

/** A single serial worker prevents language changes from racing recognition. */
export class OcrEngine {
  constructor(onProgress, workerFactory = createWorker, cacheOptions = {}) {
    this.worker = null;
    this.language = null;
    this.onProgress = onProgress;
    this.workerFactory = workerFactory;
    this.serial = Promise.resolve();
    this.epoch = 0;
    this.cancellation = cancellation();
    this.results = new OcrResultCache(cacheOptions);
    this.pending = new Map();
    this.statistics = {
      workerStarts: 0,
      languageReinitializations: 0,
      recognitions: 0,
      sourceLoads: 0,
      cacheHits: 0,
      coalescedRequests: 0,
    };
  }
  recognize(image, language = 'eng') {
    if (!validOcrLanguage(language)) return Promise.reject(new Error('Unsupported OCR language.'));
    return this.enqueue(() => image, language);
  }

  /** The source key must describe immutable pixels and their processing recipe.
   * A cache hit skips image loading, PDF rendering and recognition entirely.
   * Cancelling one waiter leaves shared work available to other callers. */
  recognizeSource(key, loadImage, language = 'eng', { signal } = {}) {
    if (typeof key !== 'string' || !key || typeof loadImage !== 'function')
      return Promise.reject(new Error('OCR requires an immutable source key and an image loader.'));
    if (!validOcrLanguage(language)) return Promise.reject(new Error('Unsupported OCR language.'));
    if (signal?.aborted) return Promise.reject(cancelled());
    const identity = JSON.stringify([language, key]),
      cached = this.results.get(identity);
    if (cached) {
      this.statistics.cacheHits++;
      return Promise.resolve(copyOcrResult(cached));
    }
    let job = this.pending.get(identity);
    if (job) this.statistics.coalescedRequests++;
    else {
      const epoch = this.epoch;
      job = {};
      job.promise = this.enqueue(async (options) => {
        this.statistics.sourceLoads++;
        return loadImage(options);
      }, language)
        .then((result) => {
          if (epoch === this.epoch) this.results.put(identity, result);
          return result;
        })
        .finally(() => {
          if (this.pending.get(identity) === job) this.pending.delete(identity);
        });
      this.pending.set(identity, job);
    }
    return waitForResult(job.promise, signal).then(copyOcrResult);
  }

  enqueue(loadImage, language) {
    const epoch = this.epoch,
      token = this.cancellation;
    const task = Promise.race([
      this.serial.then(async () => {
        if (epoch !== this.epoch) throw cancelled();
        const image = await Promise.race([
          Promise.resolve().then(() => loadImage({ signal: token.controller.signal })),
          token.promise,
        ]);
        if (epoch !== this.epoch) throw cancelled();
        return this.recognizeOne(image, language, epoch, token);
      }),
      token.promise,
    ]);
    this.serial = task.catch(() => {});
    return task;
  }
  async recognizeOne(image, language, epoch, token) {
    const check = () => {
      if (epoch !== this.epoch) throw cancelled();
    };
    check();
    if (
      this.worker &&
      this.language !== language &&
      typeof this.worker.reinitialize === 'function'
    ) {
      const worker = this.worker;
      try {
        await Promise.race([worker.reinitialize(language, 1), token.promise]);
        check();
        this.language = language;
        this.statistics.languageReinitializations++;
      } catch (error) {
        if (this.worker === worker) {
          this.worker = null;
          this.language = null;
          await worker.terminate();
        }
        throw error;
      }
    }
    if (!this.worker || this.language !== language) {
      const previous = this.worker;
      this.worker = null;
      this.language = null;
      await previous?.terminate();
      check();
      this.statistics.workerStarts++;
      const creating = Promise.resolve()
        .then(() =>
          this.workerFactory(language, 1, {
            workerPath: new URL('vendor/tesseract-worker.min.js', document.baseURI).href,
            corePath: new URL('vendor/tesseract-core/', document.baseURI).href,
            logger: (status) => {
              if (epoch === this.epoch)
                this.onProgress?.(
                  status.status,
                  Math.max(0, Math.min(1, Number(status.progress) || 0)),
                );
            },
          }),
        )
        .then(async (worker) => {
          if (epoch !== this.epoch) {
            await worker.terminate();
            check();
          }
          return worker;
        });
      const worker = await Promise.race([creating, token.promise]);
      check();
      this.worker = worker;
      this.language = language;
    }
    const source = imageDataCanvas(image),
      worker = this.worker;
    // Recognition-only enlargement improves small lettering; source pixels and export remain unchanged.
    const scale = Math.max(
      1,
      Math.min(
        2,
        1600 / Math.max(image.width, image.height),
        Math.sqrt(8_000_000 / (image.width * image.height)),
      ),
    );
    let canvas = source;
    try {
      if (scale > 1) {
        canvas = makeCanvas(Math.round(image.width * scale), Math.round(image.height * scale));
        const context = canvas.getContext('2d');
        context.imageSmoothingEnabled = true;
        context.imageSmoothingQuality = 'high';
        context.drawImage(source, 0, 0, canvas.width, canvas.height);
        source.width = source.height = 1;
      }
      // Tesseract terminate() does not settle its outstanding recognition promises.
      this.statistics.recognitions++;
      const result = await Promise.race([
        worker.recognize(canvas, {}, { text: true, blocks: true }),
        token.promise,
      ]);
      check();
      const words = (result.data.blocks || []).flatMap((block) =>
        (block.paragraphs || []).flatMap((paragraph) =>
          (paragraph.lines || []).flatMap((line) => line.words || []),
        ),
      );
      return {
        text: result.data.text || '',
        words: words.flatMap((word) => {
          const box = word.bbox;
          if (
            !box ||
            [box.x0, box.y0, box.x1, box.y1].some((v) => !Number.isFinite(v)) ||
            typeof word.text !== 'string' ||
            !word.text.trim()
          )
            return [];
          const x = Math.max(0, Math.min(1, box.x0 / canvas.width)),
            y = Math.max(0, Math.min(1, box.y0 / canvas.height));
          const right = Math.max(0, Math.min(1, box.x1 / canvas.width)),
            bottom = Math.max(0, Math.min(1, box.y1 / canvas.height));
          if (right <= x || bottom <= y) return [];
          return [
            {
              text: word.text,
              confidence: Math.max(0, Math.min(100, Number(word.confidence) || 0)),
              x,
              y,
              width: right - x,
              height: bottom - y,
            },
          ];
        }),
      };
    } catch (error) {
      if (this.worker === worker) {
        this.worker = null;
        this.language = null;
        await worker.terminate();
      }
      throw error;
    } finally {
      source.width = source.height = canvas.width = canvas.height = 1;
    }
  }
  async close() {
    this.epoch++;
    this.cancellation.controller.abort(cancelled());
    this.cancellation.reject(cancelled());
    this.cancellation = cancellation();
    this.results.clear();
    this.pending.clear();
    const worker = this.worker;
    this.worker = null;
    this.language = null;
    await worker?.terminate();
  }

  snapshot() {
    return {
      ...this.statistics,
      ...this.results.snapshot(),
      pendingSources: this.pending.size,
      workerReady: !!this.worker,
    };
  }
}
