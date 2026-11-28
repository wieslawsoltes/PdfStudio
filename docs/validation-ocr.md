# OCR integration validation

The optional verification script executes **Tesseract.js 7.0.0 and its actual
Wasm OCR core**, with the English LSTM model. It does not mock recognition or
preload expected text into results. The ordinary unit-test command excludes
this check because the first run downloads language data and OCR uses a
substantial worker heap.

```sh
npm ci
npm run build:host
node scripts/verify-ocr.mjs
```

To test OCR without first building Pdf Studio's image engine:

```sh
node scripts/verify-ocr.mjs --reference-only
```

The full check loads the authored photographic PNG, detects its four corners
with the **actual Pdf Studio Wasm engine**, rectifies it, normalizes lighting,
and recognizes the resulting pixels. The known reference dimensions supply the
rectification aspect; this check does not claim to recover the physical aspect
from an uncalibrated photo. It also recognizes the original reference PNG.

## Observed results

Measured on the development host on **28 November 2026**, using one reused OCR
worker and the default English model:

| Input | Recognition dimensions | Words | Tesseract confidence | Known phrases found | Invalid normalized word boxes | Recognition time |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Authored reference, original size | 600 × 780 | 91 | 89 | 2 / 4 | 0 | 674 ms |
| Rectified camera scan, original size | 600 × 780 | 94 | 88 | 2 / 4 | 0 | 545 ms |
| Authored reference, OCR-only 2× resize | 1200 × 1560 | 108 | 93 | 3 / 4 | 0 | 1,200 ms |
| Rectified camera scan, OCR-only 2× resize | 1200 × 1560 | 112 | 91 | 3 / 4 | 0 | 1,041 ms |

The first model-loading and worker-initialization step took approximately
6.8 seconds in the cold run. Later runs reused the cached model. These are
single-host measurements, not browser/mobile benchmarks. Tesseract's confidence
value is an engine score, **not an independently measured word-accuracy rate**.

The four check phrases are recorded in `scan-photo.expected.json`: the logo
heading, document title, reference identifier, and a table row. At original
size, the engine omitted the logo and made small-text substitutions such as
`Perspective comection`. Upscaling recovered the reference identifier, table
wording, and more fine print. The stylized `PDF STUDIO` heading remained omitted
by the tested segmentation. An explicit single-block mode (PSM 6) gave the same
phrase counts and confidence values; this fixture gives no basis for forcing a
different global segmentation mode.

The smoke-check gate requires at least 80 word objects, valid normalized word
boxes, and at least three of the four known English phrases. This validates a
working recognition pipeline without misrepresenting the remaining logo
omission as perfect OCR. It is not a general benchmark corpus.

## OCR-only preprocessing

The existing image import path downsizes large photographs but does not upscale
small pages. OCR benefits from a separate, bounded enlargement of small text.
The measured recommendation is:

`scale = max(1, min(2, 1600 / max(width, height), sqrt(8,000,000 / pixels)))`

Only the recognition canvas changes size. Original assets, processing recipes,
PDF export pixels, and page geometry remain unchanged. Word coordinates must
be divided by the **recognition canvas dimensions**, returning the same
normalized page coordinates regardless of OCR scaling. The verification script
defaults to 2× for its two small 600 × 780 fixtures, matching this recommendation.

This recommendation follows Tesseract.js's own [recognition API
documentation](https://github.com/naptha/tesseract.js/blob/v7.0.0/docs/api.md),
which notes that image enlargement can improve recognition. The [performance
guidance](https://github.com/naptha/tesseract.js/blob/v7.0.0/docs/performance.md)
recommends worker reuse and warns against creating unbounded workers. Pdf
Studio reuses one language worker; no additional parallel OCR pool is needed
for this improvement.

The review also identified a lifecycle issue during failed language changes:
after terminating the old worker, a failed new initialization could leave its
terminated reference available for reuse. The browser adapter must clear its
worker/language state before replacement and serialize recognition/lifecycle
operations. Progress handlers should be optional, and word boxes should be
validated before they become searchable PDF text. These fixes are maintained
in `web/lib/ocr.js`; the validation script does not replace that adapter.

## Tesseract 7 output contract

Non-text outputs must be requested explicitly. The tested call is:

```js
const {data} = await worker.recognize(image, {}, {text: true, blocks: true});
const words = (data.blocks || []).flatMap(block =>
  (block.paragraphs || []).flatMap(paragraph =>
    (paragraph.lines || []).flatMap(line => line.words || [])));
```

The actual returned hierarchy supplied 108 and 112 word objects after bounded
resize. All confidence values and bounding boxes were finite, boxes had positive
area, and their normalized extents lay within the image. The script checks the
same hierarchy used by the browser. It does not assume the removed flat
`data.words` output from older versions. The [official type
declarations](https://github.com/naptha/tesseract.js/blob/v7.0.0/src/index.d.ts)
define the current structures.

## Model loading, privacy, and Polish setup

The browser build serves the Tesseract worker and all scalar, SIMD, and relaxed
SIMD core variants locally. Its `corePath` points to a directory, allowing
Tesseract to choose a compatible variant. Recognition executes locally. Input
image pixels are not sent to an OCR service.

Unless already cached or a custom model path is supplied, language models are
downloaded from Tesseract's default CDN. For English LSTM-only mode, the tested
source is:

<https://cdn.jsdelivr.net/npm/@tesseract.js-data/eng/4.0.0_best_int/eng.traineddata.gz>

The downloaded English cache occupied approximately 5 MiB after decompression.
The script records the cached model's SHA-256 in its JSON report, making the
actual model contents traceable even if a remote package changes later.
The tested cache hash was
`5dc5d8d640a212c9d6184921ba103b186f50e0fed9ee716c53e6b312b400d747`;
the verification used Node.js 24.22.3.

The application-supported Polish code is `pol`. Its corresponding default URL
returned **HTTP 200**, `application/gzip`, and **2,642,356 compressed bytes** in a
HEAD request during this validation:

<https://cdn.jsdelivr.net/npm/@tesseract.js-data/pol/4.0.0_best_int/pol.traineddata.gz>

This confirms the model URL and setup path, **not Polish recognition accuracy**.
Only the English model was downloaded and used for recognition in this round.
The first use of an uncached language requires a working model download;
“local recognition” does not mean every language is bundled for first-use
offline operation.

## Reproduction options and artifacts

```sh
# Reproduce the small-input baseline.
node scripts/verify-ocr.mjs --scale 1 --output tmp/ocr-baseline.json

# Test the measured OCR-only enlargement.
node scripts/verify-ocr.mjs --scale 2 --output tmp/ocr-upscaled.json

# Compare an explicit segmentation setting without changing the application.
node scripts/verify-ocr.mjs --scale 2 --psm 6 --output tmp/ocr-block.json

# Reuse a local language-model directory or an approved mirror.
node scripts/verify-ocr.mjs --lang-path /path/to/tessdata --cache-dir /path/to/cache
```

The baseline is expected to fail the three-phrase gate on this fixture; retaining
that failure makes the improvement measurable. The default run writes
`tmp/ocr-validation.json`, including the recognized text, word boxes, known
phrase checks, dimensions, version, model source/checksum, timings, and any
failures. The first run has a 120-second deadline, adjustable from 1 to 600
seconds. Reports and downloaded model caches stay outside source control.

The synthetic fixture is useful for integration regression and reproducible
quality checks. It does not cover handwriting, arbitrary table semantics,
multiple columns, severely curved books, motion blur, occlusion, or glare that
destroyed image detail. OCR text must remain reviewable before being relied on.
