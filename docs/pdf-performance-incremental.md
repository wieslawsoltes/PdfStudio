# Incremental editing and large-file performance

This pass builds on `56cad0a5e4da2e2a3e0f2fac328097d79205b253`, the first
performance deployment. It targets the remaining repeated copies of unchanged
PDF bytes in transactions, checkpoint writing, worker messages, IndexedDB,
rendering, and export. The earlier
[performance report](pdf-performance.md) retains the first-pass measurements.

## Current data path

1. Import retains the immutable source Blob. PDF.js reads files larger than
   1 MiB through its public range transport, using 64 KiB range granularity, at most four
   concurrent reads, and disabled background auto-fetch/streaming.
2. The editing worker reads a complete source only when its parsed session is
   absent. Its Wasm constructor takes ownership of one input allocation; parsed
   streams retain validated shared slices of that allocation.
3. Commands run atomically against a cloned logical graph. Unchanged stream
   payloads share immutable `Arc` storage and detach on mutation.
4. Checkpoint comparison identifies changed objects. Supported changes append
   only those objects and a new xref/trailer. The native source and worker source
   remain segmented; checkpointing does not flatten the complete document.
5. The host validates the immutable predecessor and result length, then composes
   a new Blob. IndexedDB atomically stores appended fragments and a flat revision
   descriptor. Undo keeps its prior immutable source identity.
6. A normal exported PDF can compact an application revision identified by its
   stored revision marker. Native inspection preserves signed/encrypted sources
   regardless of that marker. An unchanged imported source can return its exact
   original Blob after validating its complete page view.

## Completed-preview latency

Native and worker improvements alone did not resolve single-page UI latency.
The intermediate browser run still spent most of its time reading rendered
pixels and publishing state. An isolated probe therefore measures the actual
application, with the Pages drawer open, through the public edit call and its
awaited preview completion. It uses the same compiled native application,
612 × 792-point authored page, 692 × 896 preview, and five successive edits per
variant. The source baseline is `16ffe8e5`, after the incremental core/storage
changes and before the preview patch.

| Measurement | Before preview patch | After preview patch |
| --- | ---: | ---: |
| Completed-preview edit median, forward order | 186.0 ms | 101.8 ms |
| Completed-preview edit median, reversed order | 190.2 ms | 112.4 ms |
| Preview stage median, forward order | 115.4 ms | 54.9 ms |
| Full-page RGBA readback median | 28.9 ms | 1.6 ms |
| Downsample RGBA readback median | 28.4 ms | 2.7 ms |
| Native state publications per edit | 4 | 3 |

The final change reduces this completed-preview median by **41–45%** in the two
orders. The rendering, intermediate image, downsampling, and thumbnail canvases
request `willReadFrequently` at their first context acquisition. This keeps the
required RGBA path on CPU-backed canvases and avoids repeated GPU readback.
The edit workspace also defers its terminal publication to the enclosing
operation's existing `finally`; standalone consumers still publish normally.
The API continues to await the selected preview. Resolution, render intent,
saved PDF content, and the Pages drawer remain unchanged.

Separate variants isolate both effects: readback hints alone measure 132.0 ms,
and publication suppression alone 174.7 ms. Native bitmap upload itself is only
0.6–0.8 ms in this probe. These are Chromium/SwiftShader measurements, not a
hardware-independent latency promise.

CPU and GPU rasterization are not pixel-identical. The paired 692 × 896 previews
differ in 1,304 of 2,480,128 RGBA bytes, covering 452 antialiased rectangle-edge
pixels and one text-edge pixel. Mean absolute channel difference is 0.0041/255;
the maximum difference of 27 occurs on the rectangle boundary. Solid fill,
geometry, and dimensions are unchanged. Independent PDF.js/PDF-lib checks
verify the saved edits. Raw samples, instrumentation, and the exact comparison:
[preview-readback-2026-11-30.json](performance/preview-readback-2026-11-30.json).

The complete browser regression run also compares the deployed first-pass
baseline with the final application. It includes three successive edits per
size, including the first edit, and preserves zoom/pan, undo/redo, independent
saved-file readback, and preview dimensions.

| Pages | Baseline first preview | Current first preview | Baseline edit median | Current edit median |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 482.5 ms | 392.2 ms | 158.6 ms | 129.4 ms |
| 2,000 | 1,144.6 ms | 796.8 ms | 432.3 ms | 344.5 ms |

These are one complete regression run per version, with separately generated
fixtures having the same authored content. They are useful application-level
observations, not repeated population estimates. The focused experiment above
isolates the last preview patch against the immediately preceding code; this
table measures the entire pass against `56cad0a`. Raw reports:
[baseline](performance/browser-baseline-56cad0a-2026-11-30.json) and
[current](performance/browser-incremental-2026-11-30.json).

## Native measurements

The release benchmark compares the exact previous core with the new core in
fresh processes, alternating old/new order. Each profile has three process
samples. The table uses the median of each process's average operation time.
Checkpoint reconstruction and independent reopening happen outside edit timing.

| Workload | Previous retained complete checkpoint | New retained delta checkpoint |
| --- | ---: | ---: |
| One page, seven Unicode edits | 7.16 ms | 7.18 ms |
| 3,000 pages, seven Unicode edits | 11.44 ms | 9.80 ms |
| 3,000 pages plus 128 MiB reachable payload, three Unicode edits | 169.98 ms | 17.80 ms |

The large-payload case improves by **9.55×**. Its cold borrowed-input open falls
from **123.98 ms to 61.78 ms**, and its graph-only command batch from **54.86 ms
to 1.21 ms**. Three working revisions emit **390,918 bytes** in total, replacing
three complete outputs of approximately 135 MB each. Small-page timings include
initial Unicode font creation and show no meaningful native speedup; they do
not represent full UI latency.

These are synthetic vector documents with a reachable binary payload. They do
not measure scanned-image decoding, OCR, browser rendering, or persistence.
Every delta is independently composed and reopened, including checks of edited
Unicode text, page count, and untouched boundary-page text. Legacy complete-save
paths still produce byte-identical final results.

Raw samples, executable/source hashes, exact arguments, and environment:
[native-checkpoints-2026-11-30.json](performance/native-checkpoints-2026-11-30.json).

The compatibility complete-save API still serializes the complete reachable
graph. Its exact-capacity counting pass adds metadata work: on the small
3,000-page profile, retained complete checkpoints changed from 11.44 to 13.99 ms.
On the 128 MiB profile they improved to 153.40 ms. Interactive callers obtain the
larger benefit by using the delta API; the implementation does not claim that
every existing operation is faster.

## Actual Wasm worker measurements

Both sides retain parsed sessions. The historical worker and all its local
JavaScript dependencies are extracted from `56cad0a`; it does not use current
cache code. Each mode receives identical PDF bytes and performs seven successive
text edits, with 17 text runs and one rectangle per page. Complete-byte
reconstruction and independent PDF.js readback occur outside the timed interval.

| Pages | Previous median | Current median | Previous emitted bytes, seven edits | Current emitted bytes, seven edits |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 3.88 ms | 2.96 ms | 34,836 | 30,008 |
| 100 | 7.56 ms | 4.23 ms | 840,735 | 30,100 |
| 500 | 15.40 ms | 12.72 ms | 4,106,354 | 30,184 |
| 3,000 | 87.44 ms | 39.09 ms | 24,601,584 | 30,170 |

All **56 checkpoints** were reopened independently and checked for current text,
unchanged boundary-page content, and page count. Both sides perform zero parser
opens after initialization. Current edit requests send no font payload after
initial registration. Successful CMap preparation is retained across approved
edits: seven whole-graph discovery calls become zero during the edit phase.
Foreign clipboard imports, inline-image promotion, unknown command/payload
fields, and unsuccessful prior preparation remain conservative invalidations.

On the 3,000-page fixture, the worker median improves by **2.24×**, and emitted
checkpoint bytes fall by **99.88%**. These results exclude browser painting,
native UI publication, and IndexedDB. Small-file working PDFs can grow between
bounded compactions even though each transferred suffix is small.

Raw samples, byte accounting, reconstruction timings, and source/engine hashes:
[worker-checkpoints-2026-11-30.json](performance/worker-checkpoints-2026-11-30.json).

## Loading and persistence measurements

The range benchmark measures complete metadata/review import and the first
900-pixel preview in Node/PDF.js, using three fresh-process samples per mode and
identical inputs. These are reachable uncompressed payload fixtures, with a
separate small-file page-count fixture.

| Fixture | Previous median | Current median | Actual source bytes read, previous → current |
| --- | ---: | ---: | ---: |
| 128 MiB retained payload | 728.54 ms | 13.65 ms | 134,218,573 → 131,917 |
| 128 MiB payload with link | 767.18 ms | 15.40 ms | 268,437,302 → 131,995 |
| 32 MiB payload with editable review | 276.18 ms | 72.68 ms | 134,221,335–134,221,336 → 33,687,304 |
| 3,000-page metadata | 728.31 ms | 781.08 ms | 475,563 → 475,563 |

The first two current cases perform two range reads and no full-source read.
The editable-review case performs one complete PDF-lib import read and 131,972
PDF.js range bytes. Its review parses fall from two to one and its rendering
derivative count falls from one to zero. The small page-count fixture remains
below the range threshold. All 24 process samples pass pixel assertions.

Historical 128 MiB timings vary substantially: 178.66–763.26 ms for the plain
payload and 455.68–876.35 ms with a link. Source-read counts are stable and are
the stronger regression evidence. The 3,000-page metadata timings overlap
broadly (baseline 689.17–911.44 ms; current 640.71–786.09 ms), so this fixture
shows no reliable latency gain. The results do not measure decoding 128 MiB of
scanned image pixels or complete application latency. Raw samples:
[pdf-ranges-2026-11-30.json](performance/pdf-ranges-2026-11-30.json).

Actual Chromium IndexedDB persistence was measured with one 16 MiB opaque
source and eight 4 KiB revisions, using no retained Blob cache. Full snapshots
store **151,142,400 bytes**; fragment revisions store **16,809,984 bytes** plus
**4,768 bytes** of descriptor metadata measured as UTF-8 JSON. Median persistence time is **127.20 ms
versus 3.45 ms**, excluding checkpoint construction. Cold reload, prefix-boundary
reads, previous history, project restoration, and portable ZIP roundtrip all
preserve exact hashes. These are actual stored Blob payloads, not a measurement
of filesystem allocation, IndexedDB structured-clone size, or browser-internal
compression. Raw results:
[asset-revisions-2026-11-30.json](performance/asset-revisions-2026-11-30.json).

An unchanged incremental source with signature objects and a 2 MiB retained
payload is also tested through the export fast path: **66,950 cold range bytes**,
zero additional warm bytes, zero complete reads or rasterization, and the exact
same source Blob returned. This is a source-preservation test, not a claim of
cryptographic validity for the synthetic signature fixture.

## OCR measurements

A real Tesseract English → English → Polish → English sequence preserves exact
text, confidence, and normalized word boxes. Repeating the identical source
changes from **169.26 ms to 0.02 ms** by returning its prior result before pixel
loading. Worker starts fall from three to one, and actual recognitions/source
loads fall from four to three. Two language reinitializations reuse the worker.
This is one validated sequence, not a median of repeated OCR sequences.

The input-encoding experiment measured PNG total OCR at **608.28 ms** median and
BMP at **10,668.28 ms** despite BMP's faster encoding. Production retains PNG
and the same quality-oriented `best_int` models/OEM1 settings. No accuracy or
resolution reduction is used for the speedup. Raw results and model hashes:
[ocr-2026-11-30.json](performance/ocr-2026-11-30.json).

## Transaction and checkpoint invariants

The local lopdf fork uses immutable shared stream ranges with copy-on-write
mutation. Equality first compares backing allocation and range identity, so an
unchanged 128 MiB stream is not byte-scanned during checkpoint comparison. The
previous logical graph becomes the checkpoint baseline after successful command
application; it is released after checkpoint publication. Failed command batches
retain the original graph and policy state.

The append writer supports previous xref tables and xref streams through `/Prev`.
It preserves object numbers and updates the catalog version when required.
Removed object identities require a rewrite. Appended history is bounded to 64
xref sections and a growth budget of `clamp(compact_length / 4, 256 KiB, 16 MiB)`.
`compact_length` is the most recent complete checkpoint's size, initially the
imported source size. The configured input-byte limit also bounds committed
delta-checkpoint output. Legacy complete-save APIs retain their prior output
behavior. Oversized append serialization stops at its budget;
full rewrite measures and reserves its output before committing a new source.
Compaction rebinds emitted stream ranges to the new shared allocation without
reparsing, allowing the old large source to be released.

Explicit text/form/metadata/accessibility clears, removal, sanitization, XFA
dataset replacement, and unsupported protected/repaired cases take the rewrite
path. Password field clears also remove old default/rich values. Annotation
replacement checks the actual previous annotation, so an ordinary geometry
change with empty default author/subject values remains eligible for append.
Existing permission and signature rules continue to gate modifications.

An ordinary nonempty replacement can retain earlier bytes in its working PDF.
Export compacts application-created append revisions, including before PDF-lib
performs metadata, review, or rotation changes. The application retains undo
sources separately; compaction does not erase undo history or unrelated browser
storage. Imported incremental or signed PDFs are not classified as application
revisions merely because their bytes contain `/Prev`.

## Storage and worker ownership

The additive worker checkpoint protocol returns a binary `bytes` field plus
`checkpoint: {kind, baseLength, length}`. `append` is only a suffix; `replace` is
a complete file; `unchanged` is empty. Legacy worker callers continue receiving
complete bytes. Native artifacts expose a single-consumption `takeBytes()` and
are freed even on failure. JavaScript copies the small new suffix into its
retained snapshot before transferring the response buffer.

`Processor.requestSource` probes immutable source and font configuration keys.
A resident session needs neither another source transfer nor another font
transfer. Explicit source/font misses retry within the same serialized job.
Supplying different bytes under a retained immutable key is rejected. A failed
edit or result construction cannot publish a reusable result identity.

IndexedDB schema 3 retains ordinary source Blobs in `assets` and raw revision
fragments in `assetFragments`, including complete working revisions restored
from portable archives. Each revision contains at most 128 flat pieces pointing
directly to raw Blob records, with bounded metadata and balanced tail compaction.
Restoration does not recursively walk an edit chain. A transaction publishes the
descriptor and new fragments together. Quota failure retains the complete lazy
Blob in memory and marks it and descendants unsaved. Shared sources are retained
for open tabs, other projects, and history; no speculative deletion is added.

Portable archives preserve an optional, strictly validated
`asset-revisions.json` sidecar with `{version: 1, appended: [assetId, ...]}`.
The marker is scoped to an asset identity, not a reused Blob object, and remains
a compaction hint. Signature/encryption decisions come from native inspection.
Malformed sidecars are rejected before asset writes; legacy archives without a
sidecar retain raw-source provenance. A signed/protected compaction request
returns `{unchanged: true}` and the controller retains the identical Blob.

Project ZIP export reads bounded chunks and immediately stores output as Blob
parts. PDF compression is selected using at most four stratified 16 KiB probes
and a 5% estimated-savings threshold. Probe buffers are reused in the streaming
pass, so each source byte is read once. Already compressed image/ZIP formats use
pass-through. This is a bounded-memory archive writer; final output still has
to exist as a Blob.

## Rendering, import, and OCR

Range loading limits physical source reads to data PDF.js needs for requested
metadata and pages. It does not promise that every PDF can open without reading
all bytes: object-stream organization, repair, encryption, or demanded resources
can require more. A failed range read destroys its cached document transport,
and a later request can retry. Project changes and cancellation prevent late
reads from republishing stale documents.

Import batches page metadata with concurrency eight. It avoids PDF-lib review
parsing when a source contains only unmanaged links/widgets. Managed indirect
annotations use public PDF.js annotation storage to suppress their native
appearances while the editable overlay is drawn. The renderer restores the exact
previous annotation-storage values after each serialized lease. Widgets, foreign
annotations, and duplicate project views remain independent. Direct or legacy
annotation identities use the existing full-derivative fallback.

OCR caches the result by immutable source, PDF page, geometry, pixel-processing
recipe, resolution, and language. A hit occurs before loading/rendering pixels.
Concurrent identical requests share work and receive independent result objects.
The cache holds at most 32 results and an estimated 4 MiB. Language changes
reinitialize one Tesseract worker; failed initialization discards it for retry.
Closing a project aborts loading/queued processing, terminates the worker, and
prevents a late result from repopulating the cache.

The quality-oriented OCR model, scaling, PNG input, and recognition parameters
are unchanged. A BMP input experiment was rejected because the pinned worker's
decode/re-encode path made it substantially slower. OCR result text, confidence,
and normalized word boxes are checked against the previous implementation.

## Costs that still scale with requested work

Cold native editing still loads the complete input into Wasm and parses its
logical object graph. The transactional graph and changed-object comparison
still scale with object metadata count; unchanged binary payloads are shared.
Document-wide page/annotation metadata still requires enumeration. A newly
requested scanned page must decode its pixels, and complex vector content must
be interpreted and painted. Uncached OCR still runs recognition. Clean PDF
export, archive export, and full-file public API requests must emit their complete
output. Bounded compaction deliberately performs occasional full rewrites.

Existing admission and retention limits remain: 10,000 workspace pages, a default
256 MiB native input-admission and delta-checkpoint output limit, at most two
retained native sessions, and
separate bounded renderer/preview caches. These limits do not bound the complete
browser heap or the Wasm linear-memory high-water mark. This implementation does
not introduce an unbounded disk-backed object graph or an HTTP origin reader;
range access is over imported immutable Blobs.

## Diagnostics and reproduction

```js
const metrics = await pdfStudioHost.pdf.performance();
console.table(metrics.editor);
console.table(metrics.transport);
console.table(metrics.storage);
console.table(metrics.render);
console.table(metrics.ocr);
console.table(metrics.lastEdit);

// Interactive integrations can consume a complete Blob without flattening it.
const result = await pdfStudioHost.pdf.apply(commands, {includeBytes: false});
const sourceBlob = result.sourceBlob;
// The default public call still supplies a complete Uint8Array in result.bytes.
```

```sh
npm ci
npm run build:host
PDF_STUDIO_REQUIRE_WASM=1 npm test
npm run test:browser
cargo run --release -p pdf-studio-pdf --example editing_performance -- 3000 50 3 128

# Compare import plus preview against the deployed first pass.
npm run benchmark:pdf:ranges -- --baseline-ref=56cad0a \
  --iterations=3 --payload-mib=128 --pages=3000 \
  --output=tmp/performance/pdf-ranges.json

# Reuse locally downloaded best_int eng/pol .traineddata.gz files.
npm run benchmark:ocr -- --languages=/path/to/best-int-models \
  --output=tmp/performance/ocr.json

# Requires the compiled dist/ artifacts and the fixed baseline Git commit.
CHROME=/path/to/chromium-headless-shell npm run benchmark:pdf:preview -- \
  --site dist --output tmp/performance/preview.json
```

The normal browser gate exercises actual IndexedDB fragment persistence, cold
reload, undo/redo, portable ZIP roundtrip, real response transfer, and independent
PDF readback. Timing samples are diagnostic; correctness and avoided-work
assertions are the regression gates.

The release sources were published with the exact measured Git trees. Local
measurement commit identifiers and their equivalent published commits are:

| Source stage | Local commit | Published commit | Git tree |
| --- | --- | --- | --- |
| Shared streams and native deltas | `a67b5acf6d571ee1ea2293ccb51ac65a3ee01b19` | `9e3effd417a76b8aa5d7f1a19395bc1ad21be574` | `d6a8aad24f50b7bf72f73036dd92d4cdc221c0c6` |
| Worker, storage, range loading, OCR | `25279439ebf05e4949c67a8e3227ca2c7a62ec4a` | `16ffe8e5bae2da7af4d052b4d6efe73fe6be5c0d` | `2bcf7260d3f892ba644bb2c5f671836885fbfab2` |
| CPU canvas and final publication | `7d9e9e562ee06a7f5fb7c425cca13b0fced37809` | `4d38243e43b6764df44e0006f9cd87b8d6b5784e` | `ae8abc72530f0e61a41628125b71725315d71d4a` |

Later evidence/documentation commits do not change these production sources.
