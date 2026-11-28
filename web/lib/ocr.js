import { createWorker } from 'tesseract.js';
import { imageDataCanvas, makeCanvas } from './images.js';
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
  return { promise, reject };
}

/** A single serial worker prevents language changes from racing recognition. */
export class OcrEngine {
  constructor(onProgress, workerFactory = createWorker) {
    this.worker = null;
    this.language = null;
    this.onProgress = onProgress;
    this.workerFactory = workerFactory;
    this.serial = Promise.resolve();
    this.epoch = 0;
    this.cancellation = cancellation();
  }
  recognize(image, language = 'eng') {
    if (!validOcrLanguage(language)) return Promise.reject(new Error('Unsupported OCR language.'));
    const epoch = this.epoch,
      token = this.cancellation;
    const task = Promise.race([
      this.serial.then(() => this.recognizeOne(image, language, epoch, token)),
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
    if (!this.worker || this.language !== language) {
      const previous = this.worker;
      this.worker = null;
      this.language = null;
      await previous?.terminate();
      check();
      const worker = await this.workerFactory(language, 1, {
        workerPath: new URL('vendor/tesseract-worker.min.js', document.baseURI).href,
        corePath: new URL('vendor/tesseract-core/', document.baseURI).href,
        logger: (status) => {
          if (epoch === this.epoch)
            this.onProgress?.(
              status.status,
              Math.max(0, Math.min(1, Number(status.progress) || 0)),
            );
        },
      });
      if (epoch !== this.epoch) {
        await worker.terminate();
        check();
      }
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
    this.cancellation.reject(cancelled());
    this.cancellation = cancellation();
    const worker = this.worker;
    this.worker = null;
    this.language = null;
    await worker?.terminate();
  }
}
