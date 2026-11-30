import test from 'node:test';
import assert from 'node:assert/strict';
import { createCanvas, ImageData } from '@napi-rs/canvas';
import { OcrEngine } from '../web/lib/ocr.js';

Object.assign(globalThis, {
  ImageData,
  document: { baseURI: 'https://example.com/', createElement: () => createCanvas(1, 1) },
});
const pixels = (red = 12) => {
  const value = new Uint8ClampedArray(10 * 20 * 4);
  for (let index = 0; index < value.length; index += 4) {
    value[index] = red;
    value[index + 3] = 255;
  }
  return { width: 10, height: 20, pixels: value };
};
const recognized = (text = 'READ') => ({
  data: {
    text,
    blocks: [
      {
        paragraphs: [
          { lines: [{ words: [{ text, confidence: 95, bbox: { x0: 2, y0: 4, x1: 8, y1: 12 } }] }] },
        ],
      },
    ],
  },
});
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

test('immutable OCR hits skip source rendering and recognition and return owned word arrays', async () => {
  let loads = 0,
    runs = 0;
  const engine = new OcrEngine(null, async () => ({
    recognize: async () => {
      runs++;
      return recognized();
    },
    terminate: async () => {},
  }));
  const load = async () => {
    loads++;
    return pixels();
  };
  const first = await engine.recognizeSource('source/page/recipe', load);
  first.words[0].text = 'Changed by caller';
  first.words.push({ text: 'Only in caller' });
  const second = await engine.recognizeSource('source/page/recipe', load);
  assert.equal(second.words.length, 1);
  assert.equal(second.words[0].text, 'READ');
  assert.equal(second.words[0].x, 0.1);
  assert.equal(second.words[0].y, 0.1);
  assert.equal(loads, 1);
  assert.equal(runs, 1);
  assert.equal(engine.snapshot().cacheHits, 1);
  await engine.close();
});

test('language changes reinitialize one worker and language identity remains part of the OCR key', async () => {
  const languages = [],
    changes = [];
  let stops = 0,
    current;
  const engine = new OcrEngine(null, async (language) => {
    languages.push(language);
    current = language;
    return {
      reinitialize: async (language, mode) => {
        assert.equal(mode, 1);
        changes.push(language);
        current = language;
      },
      recognize: async () => recognized(current),
      terminate: async () => {
        stops++;
      },
    };
  });
  assert.equal((await engine.recognizeSource('same-source', pixels, 'eng')).text, 'eng');
  assert.equal((await engine.recognizeSource('same-source', pixels, 'pol')).text, 'pol');
  assert.equal((await engine.recognizeSource('other-source', pixels, 'eng')).text, 'eng');
  assert.deepEqual(languages, ['eng']);
  assert.deepEqual(changes, ['pol', 'eng']);
  assert.equal(stops, 0);
  assert.equal(engine.snapshot().languageReinitializations, 2);
  await engine.close();
  assert.equal(stops, 1);
});

test('failed language initialization discards the worker and the next source can retry', async () => {
  let starts = 0,
    stops = 0;
  const engine = new OcrEngine(null, async () => {
    starts++;
    return {
      reinitialize: async () => {
        throw new Error('Language download failed');
      },
      recognize: async () => recognized(),
      terminate: async () => {
        stops++;
      },
    };
  });
  await engine.recognizeSource('a', pixels);
  await assert.rejects(engine.recognizeSource('b', pixels, 'pol'), /Language download failed/);
  await engine.recognizeSource('c', pixels);
  assert.equal(starts, 2);
  assert.equal(stops, 1);
  assert.equal(engine.snapshot().pendingSources, 0);
  await engine.close();
});

test('concurrent OCR requests share preprocessing and recognition without sharing caller cancellation', async () => {
  const loaded = Promise.withResolvers(),
    controller = new AbortController();
  let loads = 0,
    runs = 0;
  const engine = new OcrEngine(null, async () => ({
    recognize: async () => {
      runs++;
      return recognized();
    },
    terminate: async () => {},
  }));
  const load = async () => {
    loads++;
    return loaded.promise;
  };
  const cancelled = engine.recognizeSource('source', load, 'eng', { signal: controller.signal });
  const cancelledResult = assert.rejects(cancelled, { name: 'AbortError' });
  const visible = engine.recognizeSource('source', load);
  controller.abort();
  await cancelledResult;
  loaded.resolve(pixels());
  assert.equal((await visible).text, 'READ');
  assert.equal(loads, 1);
  assert.equal(runs, 1);
  assert.equal(engine.snapshot().coalescedRequests, 1);
  await engine.close();
});

test('closing a project aborts image loading and prevents late cache resurrection', async () => {
  const loaded = Promise.withResolvers(),
    started = Promise.withResolvers();
  let signal,
    starts = 0;
  const engine = new OcrEngine(null, async () => {
    starts++;
    return { recognize: async () => recognized('NEW'), terminate: async () => {} };
  });
  const old = engine.recognizeSource('same-key', async (options) => {
    signal = options.signal;
    started.resolve();
    return loaded.promise;
  });
  const oldRejected = assert.rejects(old, { name: 'AbortError' });
  await started.promise;
  await engine.close();
  await oldRejected;
  assert.equal(signal.aborted, true);
  const current = await engine.recognizeSource('same-key', pixels);
  loaded.resolve(pixels(90));
  await tick();
  assert.equal(current.text, 'NEW');
  assert.equal(starts, 1);
  assert.equal(engine.snapshot().cachedResults, 1);
  assert.equal(engine.snapshot().pendingSources, 0);
  assert.equal(
    (
      await engine.recognizeSource('same-key', () => {
        throw new Error('Unexpected old-key reload');
      })
    ).text,
    'NEW',
  );
  await engine.close();
});

test('close during worker startup terminates the late worker and leaves a fresh worker usable', async () => {
  const creating = Promise.withResolvers(),
    started = Promise.withResolvers();
  let starts = 0,
    oldStops = 0;
  const engine = new OcrEngine(null, async () => {
    if (++starts === 1) {
      started.resolve();
      return creating.promise;
    }
    return { recognize: async () => recognized('CURRENT'), terminate: async () => {} };
  });
  const old = engine.recognizeSource('old', pixels),
    rejected = assert.rejects(old, { name: 'AbortError' });
  await started.promise;
  await engine.close();
  await rejected;
  assert.equal((await engine.recognizeSource('new', pixels)).text, 'CURRENT');
  creating.resolve({
    recognize: async () => {
      throw new Error('Old worker must not run');
    },
    terminate: async () => {
      oldStops++;
    },
  });
  await tick();
  assert.equal(oldStops, 1);
  assert.equal(engine.snapshot().workerReady, true);
  assert.equal(engine.snapshot().cachedResults, 1);
  await engine.close();
});

test('OCR results obey count and byte budgets and failed sources are retryable', async () => {
  let loads = 0;
  const engine = new OcrEngine(
    null,
    async () => ({
      recognize: async () => recognized(),
      terminate: async () => {},
    }),
    { maxEntries: 2, maxBytes: 1000 },
  );
  const load = async () => {
    loads++;
    return pixels();
  };
  for (const key of ['a', 'b', 'c', 'b', 'a']) await engine.recognizeSource(key, load);
  assert.equal(loads, 4);
  assert.equal(engine.snapshot().cachedResults, 2);
  assert.ok(engine.snapshot().cachedResultBytes <= 1000);
  await assert.rejects(
    engine.recognizeSource('failed', async () => {
      throw new Error('No image');
    }),
    /No image/,
  );
  assert.equal((await engine.recognizeSource('failed', load)).text, 'READ');
  await engine.close();
  assert.equal(engine.snapshot().cachedResults, 0);
  assert.equal(engine.snapshot().cachedResultBytes, 0);
  const oversized = new OcrEngine(
    null,
    async () => ({ recognize: async () => recognized('X'.repeat(200)), terminate: async () => {} }),
    { maxEntries: 2, maxBytes: 100 },
  );
  await oversized.recognizeSource('large', pixels);
  assert.equal(oversized.snapshot().cachedResults, 0);
  await oversized.close();
});

test('legacy mutable image recognition remains uncached and invalid requests do no work', async () => {
  let runs = 0;
  const engine = new OcrEngine(null, async () => ({
    recognize: async (canvas) => {
      runs++;
      return recognized(String(canvas.getContext('2d').getImageData(0, 0, 1, 1).data[0]));
    },
    terminate: async () => {},
  }));
  const image = pixels(10);
  assert.equal((await engine.recognize(image)).text, '10');
  for (let index = 0; index < image.pixels.length; index += 4) image.pixels[index] = 50;
  assert.equal((await engine.recognize(image)).text, '50');
  assert.equal(runs, 2);
  await assert.rejects(
    engine.recognizeSource(
      'a',
      () => {
        throw new Error('Should not load');
      },
      'invalid',
    ),
    /Unsupported OCR language/,
  );
  await assert.rejects(
    engine.recognizeSource(
      'a',
      () => {
        throw new Error('Should not load');
      },
      'eng',
      { signal: AbortSignal.abort() },
    ),
    { name: 'AbortError' },
  );
  assert.equal(engine.snapshot().sourceLoads, 0);
  await engine.close();
});
