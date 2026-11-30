# PDF loading and editing performance

This report records the first optimization pass, deployed at `56cad0a`. The
[follow-up performance report](pdf-performance-incremental.md) describes the
subsequent range loading, shared native stream storage, incremental checkpoints,
fragment persistence, compact export, and OCR reuse. Historical measurements
below remain unchanged so their baselines and scope remain explicit.

## What changed

PDF opening now stores one immutable PDF asset and its page metadata. It renders
the selected page and pages demanded by the native viewport or virtualized Pages
list. The previous import path rendered every page at 200 dpi, encoded each as a
PNG, and stored those PNGs before opening the document.

Native editing now keeps a parsed Rust editor in the processing worker. The host
sends an immutable source identity; it transfers the source bytes only when that
session is absent. After applying commands, the worker saves a checkpoint and
returns the authoritative inspection for that exact saved revision. The host
installs it directly instead of reopening, re-inspecting, encoding page PNGs,
and sweeping all thumbnails.

These changes apply to the existing FerroUI application, original PDF editing,
page previews, project restoration, and browser processing adapter. They retain
the original PDF as the export source and the existing undo/redo model.

## Measured loading work

The reference is commit `cf0d1ad234cb2f7d2c0b86594ddf66b5dfec797d`.
Measurements below were taken on 2026-11-30 with Node 24.22.3, PDF.js 6.5.438,
and `@napi-rs/canvas` on Linux x64. Each workload runs in a fresh process after
a one-page warmup. Paired runs receive identical PDF bytes.

The fixture contains US Letter vector pages with five colored rectangles on
each page. This deliberately isolates the cost of eagerly processing pages;
it does not represent scanned documents, embedded-font workloads, OCR, or
interactive browser latency. Asset writes use the in-memory AssetStore backend,
so these timings exclude IndexedDB persistence.

| Pages | Previous import and first preview | New import and first preview |
| ---: | ---: | ---: |
| 100 | 16,101.03 ms | 23.99 ms |
| 500 | 75,640.69 ms | 83.04 ms |
| 2,000 | Not measured | 461.63 ms |

The more portable result is the work count. On the 500-page fixture, import
rasterizations fell from **500 to zero**. Showing the first page requires one
rasterization. Persisted assets fell from **501 to one**, with **zero page PNGs**.
Initial rendering therefore depends on demanded pages instead of total pages.
Geometry and annotation metadata still require document-wide enumeration.

Raw results, fixture details, work counts, and environment:
[loading-2026-11-30.json](performance/loading-2026-11-30.json).

## Native repeated-edit probe

The release-mode Rust example compares reopening between edits with retaining
the same current editor and calling `save_checkpoint`. Its workload contains
3,000 pages, a 16 MiB reachable binary payload, and ten Unicode text edits.
The input is 17,006,688 bytes. Average edit/save time was **87.25 ms** with
reopening and **27.28 ms** with a retained checkpoint, approximately **3.20×**
faster. Both paths assert byte-identical final output.

This isolates parser/session behavior within the current Rust engine; it is
not a historical-main comparison and excludes browser rendering, worker
message transfer, IndexedDB, and native UI updates.

Raw results: [native-edits-2026-11-30.json](performance/native-edits-2026-11-30.json).

A second run rebuilt the example from the exact final Rust source and increased
the reachable payload to **128 MiB**, producing a **134,447,202-byte** PDF with
3,000 pages. Across three Unicode edits, reopening/editing/saving averaged
**709.99 ms** and retained editing/checkpointing averaged **330.57 ms**, a **2.15×**
ratio. Final output was again byte-identical. This measures a large retained
binary payload, not scanned-image decoding. Absolute timings varied while the
application build was active; these are diagnostic samples, not latency promises.

Raw results with exact source/executable hashes:
[native-large-bytes-2026-11-30.json](performance/native-large-bytes-2026-11-30.json).

## Actual Wasm worker comparison

The worker benchmark runs the historical and current compiled engines with
seven successive text edits per document. Every page contains 17 text runs and
one vector rectangle. The 3,000-page source is 2,068,697 bytes. The timed interval
includes the worker edit and the old host's redundant inspection refresh;
source loading, browser painting, persistence, and independent readback are
excluded.

| Pages | Previous median | New median | Ratio |
| ---: | ---: | ---: | ---: |
| 1 | 5.05 ms | 4.24 ms | 1.19× |
| 100 | 11.89 ms | 6.33 ms | 1.88× |
| 500 | 34.17 ms | 13.89 ms | 2.46× |
| 3,000 | 221.17 ms | 74.99 ms | 2.95× |

Across seven edits, parser opens fell from **14 to zero** at every size, after
the initial inspection. All 56 saved checkpoints were independently reopened
and checked, including unchanged first/last-page text. The modest single-page
engine improvement should not be confused with the separate removal of page
PNG encoding, preview decoding, redundant host work, and thumbnail sweeps.

Raw samples, stage counts, engine hashes, and methodology:
[worker-edits-2026-11-30.json](performance/worker-edits-2026-11-30.json).

## Compiled browser regression coverage

`tests/browser-pdf-performance.mjs` exercises the compiled FerroUI application,
the real import chooser, IndexedDB, PDF.js, and the Wasm processing worker. It
uses isolated profiles for a single-page document and a 2,000-page document.
The fixture contains two text runs and a rectangle on each page.

The suite checks that importing stores one source PDF and no page PNGs, repeated
text edits reuse the parsed editor, unchanged visible sibling previews survive
an edit, and metadata changes produce no rasterizations. It mounts the actual
Pages drawer, checks cache budgets, exercises undo/redo, and independently
reopens the saved PDF with both PDF-lib and PDF.js. Timing samples are diagnostic;
the regression assertions concern correctness and avoided work rather than
machine-specific latency thresholds.

The recorded local run used Chromium Headless Shell 156.0.8078.108 and the optimized
FerroUI browser build. These are complete application observations, measured from
file selection to the first native preview and around the public edit call:

| Pages | Source bytes | First native preview | Three successive edits |
| ---: | ---: | ---: | --- |
| 1 | 985 | 575.8 ms | 241.1 / 125.0 / 214.9 ms |
| 2,000 | 661,049 | 1,348.3 ms | 420.6 / 455.9 / 362.1 ms |

There is no historical full-application browser timing baseline. These lightweight
vector PDFs measure page-count behavior; the large-byte probe above measures a
different workload. Three samples show substantial timing variability, so the
work-count assertions are the stronger regression guarantees.

The active single-page preview contained **620,032 pixels** instead of the previous
fixed-size **1,738,500 pixels**, a **2.80×** reduction in pixel work. The selected
facing-page preview used **202,240 pixels**, an **8.60×** reduction. The suite
verified sharpening from 896 to 1,024 pixels after zooming, 1,280 after increasing
window height, and 1,500 at DPR 2 while the displayed CSS edge remained 923 pixels.
A real wheel-pan at 200% zoom retained both offsets through a native text edit.
It also checked actual blue fixture pixels in every fully visible thumbnail,
and observed exactly one native PDF.js worker across all source revisions.

Raw results, stage timings, bitmap dimensions, pan coordinates, and correctness
checks: [browser-2026-11-30.json](performance/browser-2026-11-30.json).

After a complete browser build, run the suite with:

```sh
node tests/browser-pdf-performance.mjs dist
```

It writes `tmp/pdf-browser-performance.json` and fixture screenshots. The normal
`npm run test:browser` gate includes this suite alongside document tools, layout,
scrolling, storage, and object-editing verification. GitHub Pages deployment
requires both the core and browser jobs to succeed.

## Ownership and correctness

### Immutable source revisions

`Processor.requestSource` asks the worker to reuse `sourceKey`. Only an explicit
`PDF_SOURCE_CACHE_MISS` triggers a source read and retry, inside the same serial
queue entry. Fresh `Blob.arrayBuffer()` storage is transferred directly; borrowed
buffers and font data are copied before transfer so callers retain ownership.

The worker leases an editor out of its cache while a request runs. Editing
consumes the old identity. A new `resultSourceKey` becomes reusable only after
the checkpoint and all requested result processing succeed. A partially failed
image, clipboard, or command transaction discards that editor. Reusing a source
key with different supplied bytes is rejected. Undo restores the old immutable
asset and reparses it on demand if its session is absent.

Native `apply` still commits atomically. Ordinary page-local commands reuse a
validated page index; structural commands rebuild it before a subsequent command
can use it. An exhaustive command classification makes new command variants
explicitly select their page-index behavior. Font programs use shared immutable
data, and repeated font lookup/shaping avoids rescanning unrelated document
resources. `save_checkpoint` retains the saved graph and font/CMap registration
without parsing its own output. The existing nonmutating `save` API remains.

### Preview revisions

Every published document transition has a monotonic `previewRevision`. A native
edit can also provide its exact `previewBaseRevision` and all model-page IDs whose
pixels changed. Both JavaScript and native caches retain unaffected images only
when that base matches their current revision. All duplicate views of an edited
source page are invalidated. Metadata-only revisions use an empty affected set.

The controller combines adjacent unpublished native transitions. A missed
publication, undo/redo, project replacement, or mutation without an explicit
dependency set falls back to full invalidation. Old jobs are cancelled and late
results are rejected. Cache eviction remains authoritative even when an old
delivered-resolution marker exists.

The Pages list requests mounted rows, prioritizing the visible viewport over its
nearby virtualization cache. It does not pick rows by random page identity or
start an all-document sweep. Native edit results already contain text, forms,
images, fonts, and object inspection, so editing does not issue a second
`pdf-inspect` request.

The active page requests pixels from its actual displayed bounds. The host
accounts for device pixel ratio, oversampling, zoom, and the existing 1,500-pixel
ceiling. Higher-resolution demand replaces a smaller preview without allowing a
late smaller result to overwrite it. Selected-page geometry remains available
while replacement pixels are pending, preserving the zoomed viewport and pan.

### Rendering and project changes

PDF.js document leases serialize page work against a shared document and defer
destruction until its active leases finish. Duplicate pixel requests share work
but receive independently owned buffers; transferring one result cannot detach
another caller's image. Cancellation of a waiting caller does not cancel the
owner's render. Clearing a project advances a cache generation so old waiters
cannot recreate that project's caches after activation of another project.

The renderer explicitly supplies one shared PDF.js worker to each document load.
Destroying a loading task releases its own document transport and caches without
terminating that worker. Concurrent initialization is shared, failed startup can
retry, and cancelling one load does not stop another document. This avoids
starting another renderer worker for each immutable source revision.

Imported review annotations are removed from one shared rendering derivative
before the editable overlay is painted. Restoration registers persisted imported
annotation identities for all pages of each source, avoiding a separate
PDF-lib parse/save per restored page. Newly created unsaved overlays never become
native-removal identities.

Direct annotation dictionaries have no PDF object number. Their project identities
are compact and scoped to an immutable source and page. When checkpointing such
a source, a rare fallback compares the original and saved annotation dictionaries
before remapping those identities; it never assumes that array positions remain
unchanged across revisions. This preserves pending comments, replies, and separate
duplicate-page overlays when the native writer changes numeric formatting.
Ambiguous matches fail before changing project history. Legacy serialized-dictionary
identities remain readable. Ordinary indirect-reference annotations keep the
revision path that avoids reparsing in the host.

## Retention budgets

| Layer | Retention policy |
| --- | --- |
| Parsed editor sessions | At most two entries and normally 128 MiB of retained serialized source/font bytes; one larger entry may use up to 256 MiB after other entries are evicted. Larger entries use uncached leases. |
| Editor inspection JSON | At most 32 sections and 8 MiB per retained session. |
| PDF.js documents | At most three idle retained documents and normally 192 MiB of source bytes; one larger document may stay reusable. Active leases defer eviction. |
| JavaScript preview pixels | At most eight entries and 32 MiB. Oversized renders are shared transiently without entering this cache. |
| Native canvas previews | At most twelve images and 64 MiB, at most 1,200 pixels per side. |
| Native thumbnails | At most 128 images and 16 MiB; at most 32 demanded rows per request. |
| Active-page preview | Requested at at most 1,500 pixels per side, separately from the multipage cache. |

These budgets describe the named retained inputs and pixels. They are **not**
limits on the total browser heap, PDF.js internal object graphs, Wasm linear
memory, renderer allocations, or temporary export buffers. The workspace accepts
10,000 pages; native editor defaults also limit source input to 256 MiB,
objects to one million, and an individual decoded content stream to 32 MiB.

## Reproducing the measurements

Build the actual processing module first:

```sh
npm ci
npm run build:host
PDF_STUDIO_REQUIRE_WASM=1 npm test
```

Compare loading with the historical tree. The script extracts its browser
adapter sources into a temporary directory and removes it when finished:

```sh
node scripts/benchmark-pdf-loading.mjs \
  --baseline-ref=cf0d1ad234cb2f7d2c0b86594ddf66b5dfec797d \
  --pages=100,500 --large-pages=2000 \
  --output=tmp/performance/loading-benchmark.json
```

Measure the actual worker and compiled Wasm editor. For a paired historical
comparison, build the baseline worker engine separately and supply its engine
directory. `--cached-only` measures the current tree independently:

```sh
node scripts/benchmark-pdf-edits.mjs --cached-only --iterations 7 --pages 1,100,500,3000
node scripts/benchmark-pdf-edits.mjs --iterations 7 --pages 1,100,500,3000 \
  --baseline-engine /path/to/baseline/dist/engine
```

Each saved checkpoint is independently reopened outside the timed interval.
The harness checks the edited text and untouched boundary pages. Reports record
worker and engine hashes; measurements are observations rather than machine-speed
test thresholds.

The native probe is independent of the browser toolchain:

```sh
cargo run --release -p pdf-studio-pdf --example editing_performance -- \
  3000 500 10 16
```

Its positional arguments are pages, page/font reads, edits, and retained payload MiB.

In a running application, inspect current work and retention through:

```js
const metrics = await pdfStudioHost.pdf.performance();
console.table(metrics.render);
console.table(metrics.editor);
console.table(metrics.lastEdit);
```

`lastEdit` reports the last successful edit's validation, worker request, revision
preparation, asset write/revision import, model commit, selected-page preview,
and final publication durations. It contains no source or review content. The
outer public operation's busy/idle publication and background thumbnail completion
are outside that inner `apply` timing; the browser suite also measures the complete
public call separately.

## Costs identified for the follow-up pass

At the end of this first pass, the source was still read and parsed in full on a cold open. There was no HTTP
range-backed file reader or disk-backed object graph. Geometry/annotation
enumeration and some document-level inspection remain proportional to document
size. Scanned page decoding and complex page painting still depend on that
page's content.

Each committed native edit still produced a complete serialized PDF and stored
a new immutable asset. Transactional graph cloning, serialization, persistence,
and source-history storage therefore remain significant for large binary-heavy
files. This change does not implement general incremental PDF object updates,
unbounded streaming exports, or change signature/redaction rules. Those require
separate format- and history-preservation work rather than relaxing the existing
correctness boundaries. These costs are addressed by the
[follow-up implementation](pdf-performance-incremental.md); that report also
distinguishes bounded retained work from costs inherent to the requested page
content and final output.
