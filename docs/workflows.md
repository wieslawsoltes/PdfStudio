# Executable workflows and manual editing

**Workflows** is a native FerroUI destination for complete document tasks. It is
available from navigation, Home and All tools. **Guide me** in contextual help
opens the corresponding executable tool workflow. The ordinary document canvas,
drawers, keyboard shortcuts and commands remain available throughout a run.

A workflow shows the current objective, prerequisites, relevant settings,
operation progress, a reviewable result and the next available action. An
activity completes from the real operation receipt. A review step requires an
explicit acknowledgement. Opening a drawer, dismissing a picker or reading an
instruction does not count as a successful document edit.

## Built-in tasks

| Workflow | Stages |
| --- | --- |
| Scan a stack into documents | Acquire pages → measure quality → review → optional cleanup → optional OCR → preview organization → create projects → inspect results. |
| Organize and separate documents | Choose pages → preview order and boundaries → create projects → inspect results. |
| Create a searchable document archive | Acquire → measure → review → cleanup → OCR → organize → create projects → inspect results. |
| Clean up many scanned pages | Choose pages → measure → review → apply cleanup → compare the result. |
| Recognize text on many pages | Choose pages and language → recognize with per-page recovery → inspect the text layer. |
| Edit, review, and save a PDF | Open a document → make a real content edit using the ordinary tools → inspect changes → export → verify the result. |
| Annotate and review a document | Open a document → place or edit review markup → inspect comments → export → verify the result. |
| Prepare a document for delivery | Choose the document → check its content and organization → export → verify the result. |
| Build a reusable workflow | Choose and order supported operations, name the workflow, save or start it. |

The same library contains **310 action workflows** generated from the existing
32-area tool catalog, for **319 built-in entries** including the builder. These
cover objects, text, forms, scan controls, annotations, document structure,
production, exports, files, projects, settings, certificates and e-signing.
Search and category filtering keep the library usable without mounting every
card. Each tool workflow retains its actual prerequisite, command/subcommand
identity, native target and preparation/action/review guidance.

Tool coverage means a guided path through the existing supported operation. It
does not imply unattended execution of arbitrary commands, transmission of
documents without a user action, or new capabilities in the underlying tool.

## Scanning several documents

1. Open **Scan a stack into documents**. Import several PDFs/images, or open the
   camera and capture successive pages. **Start next document** begins a new
   acquisition group while keeping the camera available. A retake replaces the
   selected unannotated raster page through an undoable edit.
2. Choose all pages, selected pages or a range. Run the quality measurement, then
   inspect flagged pages. Findings include possible blanks, similar pages,
   unusual darkness and uncertain scan boundaries. The analysis retains every
   original. **Keep selected page as content** explicitly overrides a blank
   suggestion; marking a separator reverses that decision.
3. Make crop, rotation and image corrections in the normal editor. The workflow
   companion provides a route back to the current step. Enable cleanup and OCR
   only when needed; choose the recognition language before starting OCR.
4. Preview the page order and output names. Manual duplex interleaves front and
   back passes and can reverse the back-side stack. Separation supports one
   output, fixed page counts, explicit boundaries, original source, acquisition
   batch or reviewed separators. Names support `{title}`, `{n}`, `{nnn}`,
   `{date}` and `{source}`.
5. Confirm any separator exclusions, then create the previewed projects. Output
   creation is atomic and shares immutable source assets. The source project
   retains all pages. Open individual results, continue editing, export a PDF or
   download all finished documents as a ZIP.

See [batch scanning](batch-scanning.md) for precise ordering, exclusion, quality,
OCR, storage and export contracts. Browser acquisition uses camera and file
import; TWAIN/WIA/SANE device drivers and Patch-T recognition are not implemented.

## Reusable recipes

Use **Build a reusable workflow** to compose up to 64 supported steps. Available
batch operations are quality measurement, scan cleanup, OCR, rotation, page
ordering, organized project creation and PDF export. Any catalog action can be
included as a manual tool step. Such a step opens its normal UI and waits for
the corresponding successful action.

The current workflow can also be saved with its settings under a chosen name.
Recipes appear in **Your workflows**, and can be exported/imported as
`.pdfworkflow.json` files. They contain a versioned template identity, a name,
validated settings and known operation IDs. They contain no document bytes,
page-specific separator decisions, passwords, certificate keys, provider tokens
or executable scripts. Unknown settings are stripped and invalid operation IDs,
types, ranges, names and oversized recipes are rejected.

Example portable recipe:

```json
{
  "schema": "pdf-studio-workflow",
  "version": 1,
  "name": "Three-page invoice packets",
  "templateId": "organize-pages",
  "config": {
    "scope": "all",
    "order": "original",
    "split": "fixed",
    "pagesPerDocument": 3,
    "nameTemplate": "Invoice-{nnn}"
  }
}
```

## Engine and host architecture

`crates/ferroui-workflow` is a reusable Rust orchestration crate with only
`serde`/`serde_json` dependencies. It owns validated dependency graphs,
predicates, input bindings, exclusive activity resources, bounded concurrency,
manual/automatic activities, review/wait steps, scoped receipts, progress,
retry/backoff, pause/resume/cancel, reconciliation, checkpoints and reports.
Its pure transitions make scheduling and recovery independently testable.

`ferroui-controls-wizard` (FerroUI) remains the reusable presentation/legacy guided-task component;
`ferroui-controls-context-help` (FerroUI) remains the help catalog, lookup and overlay component.
The workflow engine is independent of those components and of the PDF model,
browser, storage implementation and async runtime.

| Layer | Responsibility |
| --- | --- |
| `ferroui-workflow` | Deterministic execution state and validated durable checkpoint contract. |
| `apps/pdf-studio/src/workflow_engine.rs` | Thin compiled runtime JSON facade; no second scheduler. |
| `web/lib/workflow-catalog.js` | Complete-task definitions, catalog-derived tool workflows and recipe validation. |
| `web/lib/workflow-workspace.js` | Host orchestration, run scope, journal ordering, activity dispatch, command receipts and recovery. |
| `web/lib/workflow-storage.js` | IndexedDB run/recipe metadata and optimistic revision leases. |
| `web/lib/workflow-activities.js` | Real imaging/OCR/order/create/export operations, using the existing editor and worker. |
| `web/lib/scan-batch*.js` | Pure batch plans, quality evidence, source bindings, atomic outputs and compact checkpoints. |
| `web/lib/workflow-presentation.js` | Bounded serializable projection for native controls. |
| `crates/pdf-studio-ui/src/workflows.rs` | WinUI-themed library, current step, review rows, results, history and manual-editor companion. |

The app runs one active document operation at a time. The reusable engine can
schedule independent DAG activities concurrently, while resource keys prevent
conflicting edits within a run. Native manual actions and workflow activities
share the same command adapters, worker operations and document revision guards.

## Durable execution and recovery

The host applies a transition, saves its checkpoint, and only then dispatches
new effects. It serializes this short transition/save/dispatch sequence without
holding the queue for the lifetime of a worker operation. Completion, progress,
pause and cancellation use the same ordering boundary. A failed journal write
blocks new effects and exposes an explicit save-retry action.

Each activity has a stable operation key and a live attempt ticket. The output
store deduplicates project creation using a durable receipt committed in the
same transaction as the projects. The engine rejects receipts from obsolete
attempts or another run. A revision lease prevents two tabs from advancing the
same saved run concurrently.

Pause is cooperative: a running page finishes, completed staged OCR is flushed,
and the next page waits. Cancellation requests worker abortion and prevents new
effects; already committed document changes remain available. An interrupted
non-idempotent operation requires reconciliation before replay. Restored active
runs start paused, and a changed source project requires review. Output previews
and quality evidence are invalidated when their exact source binding changes.

An external side effect can finish just before a process stops or a receipt
save fails. The engine therefore distinguishes known failure from uncertain
completion. It does not claim exactly-once arbitrary external I/O. Downloads
are reported as prepared/requested; the browser cannot prove that the user kept
the file on disk. Existing signing, provider and file permissions still apply.

## Performance and bounds

- The native page-review, output-preview and result lists receive windows of
  24 rows. Library cards and history are also paged.
- Quality analysis uses one bounded preview at a time and at most 65,536 sampled
  pixels per page. Cached findings and source bindings avoid rescanning the
  entire inventory for every progress update.
- OCR indexes page identities once, processes sequentially, and persists
  adaptive chunks of 8–64 completed pages with a 32,000-word staging threshold.
- Project outputs share immutable originals. ZIP export reads one saved project
  at a time and streams PDF blob chunks into the archive, with a 512 MB limit.
- Batch limits are 10,000 pages and 1,000 output projects. Portable recipes allow
  64 steps and browser storage allows 100 saved recipes.
- The reusable engine allows 1,024 definition steps and 32 concurrent activities,
  with bounded payloads, outputs, checkpoints and event history. The browser
  journal accepts at most 8 MB of metadata and never stores decoded page images.

## Embedding and verification

`pdfStudioHost.workflows` exposes `snapshot()`, `dispatch(command)`, `history()`,
`recipes()` and `report()`. Use `{type: "workflow", action: ...}` through the
ordinary host dispatcher for native-compatible commands. Runtime and snapshot
details are in the [host contract](../apps/pdf-studio/HOST-CONTRACT.md). Public
Rust API, examples and invariants are in the
[crate README](../crates/ferroui-workflow/README.md).

```sh
cargo test --locked -p ferroui-workflow
node --test tests/workflow-*.test.mjs tests/scan-batch*.test.mjs
npm run test:browser:workflows
```

The browser suite uses the compiled Rust engine, native controls, real imported
PDF fixtures and the project database. Reports and captures are written under
`tmp/workflows-*` and published with the existing CI browser artifacts.

## Research informing the implementation

- [Acrobat guided actions](https://helpx.adobe.com/acrobat/using/action-wizard-acrobat-pro.html):
  ordered reusable operations, manual prompts, multiple documents, reporting and
  import/export informed the separation between definitions, activities and recipes.
- [NAPS2 batch scanning](https://www.naps2.com/doc/batch-scan) and
  [manual duplex/page editing](https://www.naps2.com/doc/editing): acquisition
  passes, review before output, reversed backs and multiple files informed the
  batch provenance and organization model.
- [Microsoft wizard guidance](https://learn.microsoft.com/en-us/windows/win32/uxguide/win-wizards):
  one task per flow, explicit commit actions and meaningful progress informed
  the modeless workflow destination. This is older conceptual guidance; visual
  presentation follows the existing FerroUI WinUI theme.
- [Temporal activity definitions](https://docs.temporal.io/activity-definition):
  retry/idempotence and the gap between a side effect and its completion receipt
  informed conservative recovery and storage-backed operation receipts.

These are design references, not claims of complete product parity.
