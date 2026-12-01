# Batch scanning, quality review and document organization

Pdf Studio's batch adapter powers workflow activities and ordinary page-organizing
commands with the same model. It accepts pages from camera capture, imported
images and imported PDFs. It does not imply that a browser can directly drive a
TWAIN, WIA or SANE scanner: those acquisition backends need a separately installed
platform adapter. Scanner-produced PDF/image files can already enter the batch
through import.

## Capture and review

A capture batch records a stable batch identity, acquisition kind, original
source identity and source name without changing page identities or copying
original blobs. Editing an imported PDF revision does not change its acquisition
source group. A camera
session can capture many pages before review. A file import can contain several
images and PDFs. Every page remains in the source project while the workflow
prepares independently named output projects.

Quality analysis processes one preview at a time, at a maximum requested side of
700 pixels. Its statistics sample at most 65,536 pixels per page. Blank-page
evidence includes the luminance threshold, measured ink coverage, brightness and
the exact source/processing binding. A compact image signature identifies
possible visual duplicates for review. Dark scans, uncertain detected boundaries
and existing scan warnings are also surfaced.

These are inspection suggestions. A light pencil mark, a page border, a sparse
form or two similarly formatted invoices can produce misleading statistics.
Nothing is deleted by analysis. A page with annotations is never proposed as
blank. Changing a source, crop, rotation, crop aspect, adjustments or annotations
invalidates its measured evidence. OCR and clean-up retain their existing engine
capability and correctness checks.

## Ordering and separation

| Setting                 | Meaning                                                                                                                                                                              |
| ----------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| All / selection / range | Process the whole document, the current stable page selection, or one-based page numbers. Ranges support `1-3, 5, last`, `odd` and `even`.                                           |
| Original                | Retain the source order.                                                                                                                                                             |
| Reverse                 | Reverse the chosen pages. Applying this order changes only their original positions; unrelated pages stay in place.                                                                  |
| Name                    | Stable natural sorting, so Page 2 precedes Page 10.                                                                                                                                  |
| Manual duplex           | Interleave a first pass of fronts with a second pass of backs. Reverse backs when the feeder returns them in reverse order. Equal counts or one unmatched final front are supported. |
| One document            | Keep the ordered batch together.                                                                                                                                                     |
| Fixed page count        | Start an output after each configured number of pages, retaining a shorter final group.                                                                                              |
| Manual boundaries       | Enter the first page number of each new document in the **ordered preview**.                                                                                                         |
| Original source         | Separate contiguous runs of pages backed by different original PDFs/images.                                                                                                          |
| Capture batch           | Separate contiguous acquisition batches; old untagged pages fall back to source identities.                                                                                          |
| Blank separators        | Split after measured or explicitly chosen separator pages. Keep separators by default; excluding them requires explicit confirmation of every separator.                             |

Automatic blank candidates and manually marked separators are combined.
An explicit **Keep as content** decision (`contentPageIds`) suppresses the
automatic blank candidate for that page; marking it as a separator removes that
content decision. A page cannot be explicitly marked as both. These decisions
are associated with stable page identities in the current document and are not
portable recipe settings.

A kept separator is the final page of the preceding output. A leading separator
forms a one-page output, and consecutive kept separators each end their own
nonempty group. When confirmed separators are omitted, leading, trailing and
consecutive separators never produce empty outputs. Excluding every chosen page
is blocked. Separators omitted from outputs remain in the source document.

The plan records output page identities and boundaries. The workflow shows
output names, page counts and unresolved issues before saving. Applying page
order is a single undoable revision and preserves the original page objects and
assets.

Names support `{title}`, `{n}`, `{nnn}`, `{date}` and `{source}`. Patterns cannot
contain path characters or unknown tokens; case-insensitive normalized duplicate
output names are rejected. A batch supports at most 10,000 pages and 1,000 output
projects. Preview and review rows are exposed through bounded windows so the
native UI does not need to mount every output at once.

## Atomic output and recovery

`ScanBatchWorkspace.createProjects()` derives new project snapshots using
immutable source references. `AssetStore.createProjectBatch()` commits all
project records, catalog rows and the operation receipt in one IndexedDB
transaction. It checks every original, rejects existing output identities and
does not change the open project or recovery pointer. Cancellation, a missing
original or a transaction error leaves no partial set of output projects.

The durable receipt binds an opaque workflow operation key to the complete
output payload. Retrying the same operation returns the saved outputs; it does
not create duplicates. Reusing the key for different content is rejected. This
is storage-backed reconciliation, not a claim that arbitrary external effects
execute exactly once.

The asynchronous `checkpoint()` captures recipes, plan/output identities,
compact analysis evidence and the receipt key. SHA-256 binds this data to the
exact page inventory and processing inputs without repeating every page recipe
in every evidence row. Restore recomputes the binding and invalidates a preview
when its source has changed. Checkpoints contain no original image/PDF bytes and
are capped at 8 MB; oversized analysis evidence can be recomputed. The host
workflow journal owns when checkpoints are durably persisted.

`AssetStore.readProject()` supports exports without activating an output or
acquiring an edit lease. Batch ZIP export reads one saved project at a time and
streams each PDF blob into a stored ZIP entry. It retains the current editor
document, normalizes conflicting archive names and enforces a 512 MB output
limit. Cancellation does not request a partial archive download.

## Batch OCR persistence and cost

OCR uses an indexed page inventory and one recognition operation at a time.
Completed results are committed in chunks of eight pages for ordinary jobs;
large batches adapt up to 64 pages per chunk, with a 32,000-word staging threshold
for dense pages. The workflow saves the actual document before publishing its
per-page completion receipts. A cooperative pause callback can flush a partial
chunk before waiting.

Each receipt contains SHA-256 digests of the language/source recipe and the
actual persisted text layer. Resume verifies both. A cleared text layer, changed
crop/aspect/source or changed language cannot be skipped solely because an old
task says it completed. Source revision guards surround asynchronous work.
Cancellation or a worker error discards the in-flight page and saves earlier
completed results only while their source revision remains current. Redacted
pages are skipped and reported. All receipts refer to metadata; no decoded image
is placed into a workflow checkpoint.

## Reusable host interface

```js
const batch = new ScanBatchWorkspace(studio);
await batch.analyze({ signal, beforePage, onProgress });
batch.preview(
  {
    scope: 'all',
    order: 'duplex',
    reverseBacks: true,
    split: 'fixed',
    pagesPerDocument: 3,
    nameTemplate: '{title}-{nnn}',
  },
  { id: stablePlanId },
);

// Persist the host workflow and batch checkpoint before starting an effect.
const checkpoint = await batch.checkpoint();
await journal.save(checkpoint);
const result = await batch.createProjects({ operationId: stableEffectKey, signal });
```

The pure planner is `web/lib/scan-batch.js`; the adapter is
`web/lib/scan-batch-workspace.js`. Workflow activities, including chunked OCR and
output ZIP export, live in `web/lib/workflow-activities.js`. The browser does not
execute scripts supplied by a workflow recipe.

## Research references

NAPS2's documented batch scan flow distinguishes repeated acquisition passes,
editable loaded pages and single/multiple output files. Its manual duplex flow
previews the interleaving and lets the user reverse the backs. Those distinctions
informed the acquisition provenance, order preview and separate output stage:

- [NAPS2 batch scanning](https://www.naps2.com/doc/batch-scan)
- [NAPS2 page editing and manual duplex](https://www.naps2.com/doc/editing)

Acrobat's documented scanning flow distinguishes creating a new PDF, appending,
multiple output files, adding further pages/reverse sides, and OCR. Pdf Studio
keeps acquisition, review, organization and searchable output as explicit stages:

- [Acrobat: Scan documents to PDF](https://helpx.adobe.com/acrobat/desktop/create-documents/scan-documents-to-pdfs/scan.html)

## Verification

```sh
node --test tests/scan-batch.test.mjs tests/scan-batch-storage.test.mjs
node --test tests/workflow-activities.test.mjs tests/ocr-source-key.test.mjs
```

Tests cover odd duplex counts, stable subsets, 10,000-page partitions, explicit
separator review, naming collisions, source invalidation, atomic output rollback,
durable retry after reload, stale/corrupt checkpoints, chunked sequential OCR,
language/crop/text-layer changes, redacted pages, cancellation and streaming ZIP
export. `tests/fixtures/workflow-fixture.mjs` provides an eight-page authored PDF
with two documents, blank separators and an optional manual-duplex acquisition
order for native browser tests.
