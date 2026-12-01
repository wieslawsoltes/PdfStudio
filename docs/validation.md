# Validation

This record describes checks performed for the initial implementation, the expanded
review/storage workspace, and the native editing/signing work on 28–29 November 2026. A passing algorithm test is not a claim that every photograph,
PDF producer, language, or physical camera has been tested.

## Project creation and opening regressions — 1 December 2026

The follow-up review reproduced failures outside the earlier happy-path editor
journeys. The fixes cover a failed copy poisoning later create/open operations,
Undo during pending autosave, live database-version changes, invalid imports
activating empty projects, file opening without IndexedDB, and same-file chooser
retry after workflow rejection. Controller activation also separates old-resource
cleanup from document switching and serializes persistent replacements against
background visibility flushes.

The compiled-engine JavaScript suite passes **813 tests, zero failures and zero
skips**. New focused tests use the actual controller, project coordinator and
IndexedDB implementation to verify recovery pointers, preserved prior edits,
temporary-document Undo, startup readiness, and resource-disposal failures.
The actual Rust engine again validates all **320 workflow definitions**.

`npm run test:browser:projects` adds an eleventh native browser gate. It begins
with an empty workspace and exercises native project creation, reload, empty
and nonempty reopening, same-project opening, PDF import, project archive
download/reopen, invalid-file recovery, and retrying the same filename. It also
checks project/file workflow routing and receipts, the manual-workflow companion
outside the document canvas, mobile scroll reset after switching projects, and
temporary project creation/export/open with IndexedDB unavailable.

The pre-fix browser run reproduced both the invalid-import replacement and the
mobile view retaining a scroll offset below the new project controls. The
project-tool routing probe also reproduced the wrong Files tab hiding the
required command. The new gate is included in `npm run test:browser` and the
Pages deployment pipeline, with `project-lifecycle-browser-report.json` and
`project-lifecycle-*.png` published alongside the existing editor evidence.

Protected-PDF imports also retain their original New/Open or Add intent through
password entry. Eight integration tests use the actual Wasm encryption engine,
controller, project coordinator and IndexedDB store to cover fully locked and mixed
batches, wrong passwords, quota failure and retry, preview failure after commit,
ordinary parse failures alongside locked files, cancellation during commitment,
and temporary-document Undo. Deferred guide/workflow receipts remain pending
until the batch finishes; pausing, cancellation, disposal and stale document
bindings have dedicated regressions. The rendered document-tools gate additionally
exercises a guided protected-project import with a failed-password retry and a
fresh phone-sized workspace opening the password controls without any pages.

## Executable workflow release — 1 December 2026

The workflow implementation adds a separately tested orchestration engine,
real host activity receipts, durable batch outputs and a native workflow
destination. The release validation includes:

| Gate | Evidence |
| --- | --- |
| Reusable workflow engine | 42 Rust tests pass for graph validation, resource scheduling, manual/automatic activities, predicates, recovery, scoped tickets, cancellation, retry policy and bounded state. |
| Cross-language definitions | The actual Rust parser/engine validates all 319 built-in definitions plus a maximal 64-step custom recipe. `npm run test:workflow-catalog` runs this in CI. |
| Compiled processing engine and adapters | `PDF_STUDIO_REQUIRE_WASM=1 npm test`: 749 tests pass, zero failures and zero skips. |
| Host workflow ordering | 35 dedicated tests exercise deferred journal writes, pause/cancel ordering, failed storage, manual chooser readiness, late receipts, deliberate document rebinding, output retention and preview costs after completion. |
| Native workflow journey | Real native controls import a six-page PDF, configure three two-page outputs, create/open projects, save a named recipe, pause/resume, and prove manual commands complete the correct workflow step. |
| Scan review | Actual image analysis identifies an authored blank page. Exclusion remains blocked until confirmation; the created output omits it while the source retains all pages. |
| Camera workflow | Chromium's simulated camera captures separate acquisition batches without restarting the stream and retakes a selected page while preserving page identities/count. This does not certify physical camera or scanner hardware. |
| Compact native layouts | Workflow controls and camera controls remain reachable at 320 × 844 and 390 × 360, with at least 44-pixel action targets. Help/guide tests also cover light/dark desktop, phone and short landscape layouts. |
| Existing editor behavior | Object editing, precision selection, document tools, application smoke, storage access, 500-page scrolling, large-PDF performance and durable asset-revision browser suites pass. |

The final browser build uses the pinned FerroUI revision
`af5c50180f3faf36da92274501b02ceba2550183`. Local native verification used
Headless Chromium 158.0.8127.0 in isolated test profiles. CI runs its installed
Chromium through the same harness. The fixture camera is explicit and no user
browser profile is used.

`tmp/workflows-browser-report.json` and `tmp/guidance-browser-report.json`
record the native journey and layout evidence. Workflow captures are
`tmp/workflows-*.png`. The browser CI job publishes these alongside the existing
editor reports and screenshots.

The 10,000-page batch tests verify bounded presentation windows, correct source
bindings, complete partitioning and linear separator confirmation. Host tests
also ensure completed runs do not rebuild plans after later manual edits.
These are algorithm/allocation-shape checks, not claims about OCR accuracy,
scanner throughput or wall-clock performance on every device. Exact supported
behavior and limits are in [workflows](workflows.md) and
[batch scanning](batch-scanning.md).

## Reproducible commands

```sh
# Initialize the pinned framework and browser toolchain first; see the README.
cargo test --locked -p pdf-studio-imaging -p pdf-studio-document -p pdf-studio-storage -p pdf-studio-pdf -p pdf-studio-signing -p pdf-studio-docusign
cargo test --locked -p ferroui-workflow
cargo check --locked -p pdf-studio-storage -p pdf-studio-docusign --all-features
rustc --edition 2021 --test crates/pdf-studio-ui/src/interaction_geometry.rs -o /tmp/pdf-studio-interaction-tests
/tmp/pdf-studio-interaction-tests
rustc --edition 2021 --test crates/pdf-studio-ui/src/page_layout.rs -o /tmp/pdf-studio-page-layout-tests
/tmp/pdf-studio-page-layout-tests
rustc --edition 2021 --test crates/pdf-studio-ui/src/workspace.rs -o /tmp/pdf-studio-workspace-tests
/tmp/pdf-studio-workspace-tests
cargo test --locked -p ferroui-base --lib scroll_inertia_ -- --test-threads=1
cargo test --manifest-path FerroUI/Cargo.toml --locked --target-dir target -p ferroui-controls --lib primitives::track_tests:: -- --test-threads=1
node scripts/verify-reading-footer.mjs
npm ci
scripts/build-web.sh
PDF_STUDIO_REQUIRE_WASM=1 npm test
npm run test:workflow-catalog
npm run test:browser

# Optional: downloads a real OCR model on the first run.
node scripts/verify-ocr.mjs
```

`npm test` exercises adapters with independent PDF readers, a real canvas
implementation, IndexedDB emulation, and the generated Wasm engine when it exists.
`PDF_STUDIO_REQUIRE_WASM=1` turns a missing engine into a failure. The native-only
CI job deliberately runs without a generated browser bundle; the browser CI job
requires the Wasm checks after building it.

`npm run test:browser` launches an isolated Chromium profile through the pinned
FerroUI harness. It uses real pointer input against the retained controls' actual
bounds. It imports the authored photograph, detects and applies a perspective crop,
applies the document preset, duplicates a page, exercises undo/redo and comparison,
downloads a PDF, independently parses its page count and geometry, saves and reopens
an actual editable project through its file chooser, and checks the page and inspector
panes at a 390-pixel viewport. The expanded workflow also creates and moves native
annotations with actual pointer input, verifies translation separately from resizing,
adds and resolves a reply thread, downloads XFDF, inspects native PDF annotation/reply
dictionaries, and saves/reopens a complete project from the browser Files workspace.
The project check compares page identities, dimensions,
the Document preset, crop aspect, and all four crop coordinates. Unexpected request failures or
browser errors fail the check. It does not use the user's browser profile or camera.

The browser command also runs `tests/browser-scroll.mjs`. That gate imports a separate
authored 500-page editable project through Open project, then exercises native document
scrollbars, wheel input, viewport keys, touch inertia and page-list virtualization. It records
actual native extent/offset, realized rows, cache occupancy and work counters in
`tmp/scroll-performance.json`, with desktop and phone captures. The fixture shares one
small source image, so its purpose is to expose work proportional to page count and input
regressions; it is not a PDF-decoding throughput benchmark.

The footer lifecycle script compiles the actual registration functions and tests against
FerroUI's actual signal/owner runtime using native thread-local storage and an absent render
owner. It verifies deduplication, disposal and replacement without compiling the renderer.
Native mounting, layout and input are covered separately by the rendered browser workflows.

Visibility regressions cover page captions touching a viewport with zero area, including
floating-point drift after revealing a distant page. The rendered gate goes to page 397
through the View drawer, waits for its viewport to settle, and verifies that Previous
selects page 396. Page-edge hit testing remains inclusive.

## Engines and document correctness

| Area | Evidence |
| --- | --- |
| Native imaging | 25 Rust tests cover image validation, corner ordering/detection, homography, inverse sampling, alpha, resizing, rotations, deskew, lighting correction, adaptive thresholding, radial transforms, mesh geometry, measured scan analysis, paper white balance, and bounded CLAHE. |
| Native PDF/document engine | 18 Rust tests cover document transactions/history, physical layout, encoding/deduplication, Unicode font/text output, searchable text, legacy annotation output, and rich portable review validation/editing/geometry. The review fixture is also validated by JavaScript. |
| Native storage | 12 Rust tests cover real provider request shapes, capabilities, conflict conditions, resumable offsets, cancellation, and validation. Optional native HTTPS and default Wasm builds are checked. |
| Touch/editor geometry | 7 framework-independent Rust regressions cover crop convexity, edges, annotation frames, path/polygon hits, stale gesture cancellation and appearance bounds outside a page. |
| Actual Wasm boundary | 11 integration checks execute generated Wasm: document detection, measured scan analysis, rectification, thresholding, transformed allocation budgets, transferred buffer ownership, useful JS errors, PDF composition, alpha/JPEG behavior, exact 64-bit page identities, and worker lifecycle. |
| Browser PDF backend | Tests independently inspect vector preservation, CropBox/native/user rotations, URI links, form appearance flattening, Unicode metadata, blank source pages, physical dimensions/DPI, invisible searchable OCR, and redaction. |
| Project persistence | Tests verify immutable original assets, bounded durable cache behavior, quota-failure retention, project/MIME roundtrips, shared assets, fresh identities on import, recovery validation, manifest failures, ZIP expansion limits, and portable filenames. |
| Asynchronous processing | Tests verify that failed or terminated processing workers reject active, queued, and future jobs instead of leaving unresolved work. |

The initial adapter/worker suite passed **64 tests with zero failures and zero skips**
with `PDF_STUDIO_REQUIRE_WASM=1`. This includes the 10 actual Wasm checks above,
camera/OCR lifecycle regressions, stale-result suppression, annotation rotation
against independently rotated pixels, and physical page-size invariance under
the 24 MP and 12 MP raster budgets. The source formatting check also passed.

The expanded suite adds native annotation appearances and reply roundtrips, editable
source-appearance removal, external annotation style precedence, layout-aware XFDF,
malformed/entity/thread-cycle rejection, global identity migration, locked-record
guards, OAuth origin/state/source/replay checks, stream cancellation, actual provider
HTTP contracts, storage revisions/parent identities, and complete browser workspace
save/open semantics. Its exact current count and rendered acceptance outcome are
reported by the [GitHub Actions run](https://github.com/wieslawsoltes/PdfStudio/actions).
The three native core suites passed **55 tests**, and the interaction helper passed
**7 tests**. `npm audit` reported **zero known vulnerabilities** with the pinned XML
parser and archive dependency installed.

Cloud protocol tests use deterministic transports and authored data. They do not
claim a live sign-in or upload through a personal Google, Microsoft, or Dropbox
account. Register client IDs and perform account-consent validation for a deployment.
System Files behavior and camera/touch characteristics still require physical-device
coverage. See [storage.md](storage.md) for provider-specific write-condition limits.

The project archive dependency is pinned to `fflate` 0.8.3, which fixes
[GHSA-px8p-9vwx-vf98](https://github.com/advisories/GHSA-px8p-9vwx-vf98).
The former ZIP64 parser could loop before the application's archive filters ran.
A focused regression now passes malformed ZIP64 input through the actual
`AssetStore.unpack()` boundary, verifies rejection without storing assets, and
executes in a subprocess with a three-second kill timeout. The storage suite and
this regression passed 8/8 checks. `npm audit --json` reported zero known
vulnerabilities after the patch update.

The imaging fixture is authored and reproducible. Its original reference, camera-like
perspective photograph, known corners, and generator are under `tests/fixtures`.
Measured corner error before the optional one-analysis-pixel detection inset was
below 1.4 source pixels in the native fixture check. This single synthetic fixture
is a regression target, not an accuracy benchmark for arbitrary documents.

PDF validation uses readers independent of the writers: `pdf-lib`, PDF.js, and
Poppler where appropriate. Raster redaction checks decode embedded image pixels
and inspect PDF operators/resources. This matters because merely searching a PDF
file's compressed byte stream cannot demonstrate that covered content is absent.

When a source PDF contains a redacted page, export rasterizes every exported page
from that source. Tests include a shared-resource case so another page cannot
carry the removed page's original content through a copied resource dictionary.
Redaction masks round outward to integer pixels and remain opaque; redacted pages
do not receive old OCR text or source labels. Editable projects intentionally keep
originals and must not be treated as redacted distribution copies.

## Real OCR

The real English Tesseract 7 model was downloaded and executed on both the reference
page and the photograph after actual Wasm perspective/lighting correction. Bounded
OCR-only enlargement improved the small reference from 91 to 108 detected words and
the corrected photograph from 94 to 112. Both enlarged inputs passed three of four
known phrase checks, with no invalid normalized word boxes. The stylized logo
heading remained unrecognized. Tesseract confidence is an engine score, not a
measured word-accuracy percentage.

See [the OCR validation report](validation-ocr.md) for model provenance, hashes,
reproduction options, exact measurements, and the limitations of this fixture.
Polish model availability was checked; Polish recognition accuracy was not measured.

## Build and deployment record

The initial framework submodule revision was
`6aabde8ef14de612dab53972105e933ff809cd64`. The browser toolchain uses Rust 1.99.0,
Emscripten 6.0.10, and wasm-bindgen 0.2.129 as selected by that framework revision.
The image/document worker is a separate `wasm32-unknown-unknown` module; the editor
uses FerroUI's `wasm32-unknown-emscripten` Skia renderer and WinUI templates.

The initial validation found and fixed an explicit browser `skia` feature requirement
and a changed `TextBox` placeholder API. The complete UI crate and the complete
Emscripten application then passed compilation checks with the Skia renderer enabled.
Full browser build and deployed interactive checks are recorded by the linked
[GitHub Actions runs](https://github.com/wieslawsoltes/PdfStudio/actions).

The first public release was deployed successfully by
[run 46155089487](https://github.com/wieslawsoltes/PdfStudio/actions/runs/46155089487).
Its clean optimized browser build completed in 13 minutes 26 seconds. All three
jobs passed, including the actual scan/edit/download/mobile workflow. The browser
test made 15 requests without a reported load failure or browser error.

The published site was then inspected in the connected Chrome browser. The actual
FerroUI interface loaded, imported the sample photograph, found its page with a
94% boundary confidence, accepted a portrait paper constraint, applied perspective
correction and the Document preset, and completed English OCR. That live OCR run
reported 116 word boxes; the text remained imperfect and reviewable. Saving an
editable project reported completion. No camera was opened during this inspection.

At a 390 × 844 viewport, the corrected page remained readable with the side panels
closed. The Pages button opened the thumbnail pane, and Tools opened a full-width
inspector with the export and project controls accessible by scrolling. The panels
closed correctly, the desktop viewport was restored, and Chrome reported no errors.

The visual check also identified stale accessibility enabled-state attributes in
the pinned framework. The application bridges effective-enabled notifications
through its public automation property API so existing semantic nodes update
without rebuilding the accessibility tree. CI now checks disabled/enabled
transitions and stable node identities, and page thumbnails have explicit names.

The full accessibility and project-restoration release passed
[run 46164092268](https://github.com/wieslawsoltes/PdfStudio/actions/runs/46164092268)
and deployed successfully. Its rendered browser workflow made 16 requests and
verified both enabled-state transitions, stable semantic nodes, actual PDF
download, project-file save/reopen with restored crop and preset, and mobile
panel access. The public site then showed the new form labels and enabled
actions, with no Chrome errors. The subsequent ZIP64 patch is covered by the
64-test suite described above.

### Published editor captures

![Detected document boundary with editable crop handles](screenshots/perspective-crop.jpg)

![Perspective-corrected document in the FerroUI editor](screenshots/scan-editor.jpg)

![The corrected document at a 390-pixel mobile viewport](screenshots/mobile-editor.jpg)

## Adaptive workspace validation — 2026-11-29

The responsive workspace revision `b97f53e2909de08e1ccc24ae992ebf1d9229456e`
passed [run 46224666077](https://github.com/wieslawsoltes/PdfStudio/actions/runs/46224666077)
and was published to GitHub Pages. Core verification, the optimized Emscripten build,
all 121 compiled-engine/JavaScript tests (zero skips), rendered acceptance, and deployment
passed. The browser workflow completed 17 requests without a reported load failure or
browser error. This run used an isolated Chromium profile and authored document fixtures.

The rendered matrix covered 320 × 568, 390 × 844, 844 × 390, 390 × 300, 768 × 1024,
1024 × 768, 1280 × 900, and 1600 × 1000. It recorded 48 layout checkpoints covering
native navigation, docked panels and sheets, tool selection, crop commands, page selection,
comments, search, focus, Home, Files, and retained document contents. Phone actions used
touch events. Scrolling and actual control-center clicks established reachability; a
compact navigation item's bounds must fit inside the native pane clipping region.

The same workflow retained the PDF, annotation, XFDF, editable-project download/reopen,
browser-workspace save/load, and accessibility checks. It also verified that opening the
same saved project returns from Files to its unchanged document and that the active
storage-provider label appears inside the native ComboBox, not just in a separate caption.

Rendered review found and fixed a focus-mode Escape failure, a stale compact-list state
when FerroUI switched a closed phone drawer to a tablet rail, and an unselected provider
picker initialized before its items arrived. The dependency fix is maintained on
[FerroUI's adaptive-navigation branch](https://github.com/wieslawsoltes/FerroUI/tree/pdfstudio/adaptive-navigation-rail)
and pinned by the submodule. Both focused native regressions passed locally:

- `closed_mode_changes_update_list_size_without_opening_or_closing_the_pane`
- `a_closed_navigation_pane_resizes_its_items_when_switching_from_minimal_to_compact`

The latter checks the real WinUI template's 56-pixel item bounds, hidden compact title,
244-pixel expanded pane, repeated reverse transitions, and retained content. Its title
lookup follows the native presenter's reparented content. Neither regression synthesizes
pane-open events to repair the state.

Desktop, tablet, compact desktop, phone, landscape, short-height, Home, Files, and tool
captures were visually reviewed. Current release artifacts are available under
[screenshots/desktop-editor.png](https://wieslawsoltes.github.io/PdfStudio/screenshots/desktop-editor.png),
[screenshots/mobile-tools-editor.png](https://wieslawsoltes.github.io/PdfStudio/screenshots/mobile-tools-editor.png),
and [screenshots/responsive-layout.json](https://wieslawsoltes.github.io/PdfStudio/screenshots/responsive-layout.json).
The deployed [build-info.json](https://wieslawsoltes.github.io/PdfStudio/build-info.json)
identifies its exact application and FerroUI revisions. See
[adaptive-workspace.md](adaptive-workspace.md) for the implementation policy and API contract.

Short-height emulation and viewport-adapter tests do not replace physical iOS/Android
keyboard and browser-chrome validation.

## Native editing, signing and multipage release checks

### Original PDF object editing

`crates/pdf-studio-pdf/tests/objects.rs` exercises occurrence inspection, graphics
and text-state preservation, per-occurrence shared-resource replacement, nested
Form isolation, clipping, ordering, duplication after earlier edits, copy/cut,
style changes, Unicode replacement, rich-frame reflow, grouping/ungrouping, raw inline-image
promotion, portable clipboard graphs, and atomic failures. Layer fixtures exercise OCG/OCMD
identity, default visibility, automatic usage rules, duplicate identity reuse, and specific
rejection of unpreservable configurations. The object interpreter
rejects unsupported state dependencies without committing partial changes.

`tests/pdf-objects-roundtrip.test.mjs` requires the compiled Wasm engine in browser
CI. Its authored fixture combines embedded and standard fonts, repeated images,
paths, Bézier curves, clipping, shared nested Forms, a rotated/cropped page with
UserUnit, an attachment, and an unknown catalog marker. PDF.js independently
checks extracted text and paint transforms; PDF-lib checks graph preservation
and every RGBA soft-mask sample. Inspection-only saves are byte exact.

`tests/pdf-object-host.test.mjs`, `tests/pdf-object-history.test.mjs`, and
`tests/pdf-editing-workspace.test.mjs` cover PDF/display transforms, ancestor
selection, source/selection/revision guards, atomic alignment/distribution,
history-mode preservation, actual PNG alpha decoding, and affected-page refresh.
The native object geometry and workspace gate also run as standalone Rust tests.

`tests/browser-objects.mjs` drives the actual FerroUI UI with mouse and touch:
open, inspect, select, drag, resize, undo/redo, rotate, flip, replace a transparent
image, replace text, duplicate/delete, and copy to the rotated second page. It also groups
and ungroups objects, moves cubic control handles, inserts/converts/deletes nodes, wraps two
styled text runs, manipulates a path with phone touch, and pastes a rotated frame/path into
a separate project/PDF. A style-only reflow must preserve that frame’s matrix, bounds, and
portable embedded-font identity. It
reopens the saved PDF independently and asserts preserved catalog/attachment
data and image transparency. Controls must reach stable rendered bounds before
input; properties are reached through the native inspector ScrollViewer.

CI publishes these authored-fixture artifacts:

- [Object workflow report](https://wieslawsoltes.github.io/PdfStudio/screenshots/object-editing.json)
- [Desktop object selection](https://wieslawsoltes.github.io/PdfStudio/screenshots/desktop-pdf-objects-editor.png)
- [Desktop text properties](https://wieslawsoltes.github.io/PdfStudio/screenshots/desktop-pdf-text-editor.png)
- [Phone object properties](https://wieslawsoltes.github.io/PdfStudio/screenshots/mobile-pdf-objects-editor.png)
- [Phone cross-page paste](https://wieslawsoltes.github.io/PdfStudio/screenshots/mobile-pdf-object-paste-editor.png)
- [Saved edited PDF](https://wieslawsoltes.github.io/PdfStudio/screenshots/object-edited.pdf)
- [Desktop text frame](https://wieslawsoltes.github.io/PdfStudio/screenshots/desktop-pdf-text-frame-editor.png)
- [Desktop Bézier nodes](https://wieslawsoltes.github.io/PdfStudio/screenshots/desktop-pdf-path-nodes-editor.png)
- [Phone Bézier nodes](https://wieslawsoltes.github.io/PdfStudio/screenshots/mobile-pdf-path-nodes-editor.png)
- [Reflow after cross-document paste](https://wieslawsoltes.github.io/PdfStudio/screenshots/desktop-pdf-imported-text-reflow-editor.png)
- [Cross-document edited PDF](https://wieslawsoltes.github.io/PdfStudio/screenshots/object-cross-document.pdf)

These checks establish the listed behavior on the authored fixtures, not
exhaustive Acrobat compatibility or physical-device coverage. See the
[object editing boundaries](pdf-object-editing.md#verification-and-boundaries).

### Text layout, CMaps and native assembly

`crates/pdf-studio-pdf/tests/text_layout.rs` exercises mixed-style wrapping, measured
alignment/leading/paragraph spacing, bidi and ligatures, vertical columns and metrics,
missing-font/overflow transactions, save/reopen, portable font identities and font budgets.
`text_cmaps.rs` covers embedded and registered maps, inherited vertical maps, collection
Unicode fallback, portable map embedding, malformed/cyclic resources, and opaque vendor
metadata. With `PDF_STUDIO_ALL_CMAPS` set, it decodes and resolves every `.bcmap` in the pinned
PDF.js distribution; CI runs this corpus after installing the browser dependencies.

`page_assembly.rs` and `page_catalog_preservation.rs` cover subset/duplicate/mixed-page
assembly with forms, indirect default appearances, resource/destination collisions,
attachments, labels, outlines, explicit/named self-links and retained cross-page links.
Private dictionary payloads and unknown name categories must stay unchanged. The compiled
Wasm fixture in `tests/pdf-native-assembly.test.mjs` independently reopens output through
PDF-lib and verifies independent form values and pending review edits on copied pages;
its host tests also check failed-session cleanup and allocation-before-budget guards.

Selected-page redaction regressions in `tests/pdf.test.mjs` exercise the actual controller
with a shared Form containing a secret sentinel. Both original-size and composed exports
must omit the sentinel from every decoded output stream even when the redacted page is
not selected. The selected sibling is rasterized once, unrelated-source text stays vector,
and project/selection state remains unchanged.

`tests/pdf-paths.test.mjs` checks exact de Casteljau subdivision and linked-handle geometry.
`tests/pdf-text-frame-host.test.mjs` checks exact style-only frame placement through every
page/source rotation combination and width reflow without glyph scaling. The native
`pdf_path_geometry.rs` tests cover display-space hit testing and gesture capture identity.

### Related engine and integration checks

The reusable PDF editor adds transactional tests for native text, images, forms,
annotations, outlines and structural page changes. Independent PDF.js/pdf-lib readers
verify original-source saves, Unicode reply edits, retained annotation appearances and
private dictionary keys, popup/thread relationships, independent review states, and
page-label preservation during reordering. Malformed outline, thread and page-label
graphs are rejected without partially committing changes.

The signing tests verify provider-neutral routing stages and page bounds, emitted
DocuSign tab properties, remote draft review acknowledgements, stale-result handling,
and the pinned 414-operation routing catalog. Actual Wasm signature tests prepare and
complete an incremental CMS revision and use OpenSSL with an ephemeral test certificate
to verify its cryptographic integrity. These checks do not establish certificate trust,
revocation or timestamp validity, nor do they exercise a live authenticated DocuSign
account or send an agreement.

The rendered browser suite exercises reply draft isolation, Save/Cancel, atomic
Undo/Redo, stale-source conflicts, Escape and deletion. It also covers all four page
views, facing-page cover placement, grid selection, continuous scrolling, expanded
drawers, and persistent Light/Dark/System appearance. Framework-independent layout
tests cover large mixed-size documents and minimum canvas space on short viewports.
Visible preview work is bounded and tested against superseded document revisions.

The release gates require both the native/core job and the compiled browser job before
GitHub Pages deploys. The latter rebuilds the processing Wasm, requires its integration
tests, runs the retained-control interactions, and publishes screenshots. Consult the
[workflow results](https://github.com/wieslawsoltes/PdfStudio/actions) and deployed
[build metadata](https://wieslawsoltes.github.io/PdfStudio/build-info.json) for the exact
revision verified and published.

## Coherent Fluent workspace verification — 2026-11-29

The unified workspace keeps the built-in FerroUI/WinUI control templates and theme.
Its application-level regression coverage checks the relationship between navigation,
document state and presentation, including transitions between wide, compact and
phone layouts. The standalone workspace suite now has **14 passing tests**, and the
compiled processing-engine/JavaScript suite passes **217 tests with zero failures
and zero skips**.

The complete isolated Chromium workflow records **66 layout checkpoints** across
320 × 568, 390 × 844, 844 × 390, 390 × 300, 768 × 1024, 1024 × 768,
1280 × 900 and 1600 × 1000. All 14 task-catalogue actions are checked for reachability,
enabled accessibility state and touch-sized bounds on the narrowest phone and widest
desktop. Successful visual captures wait for the native selection animation to finish;
failure captures remain immediate for diagnosis.

The rendered acceptance workflow verifies destination-specific headers, a single
selected native navigation item, the 224-pixel labeled navigation and 56-pixel compact
preference, right-hand task drawers, and the phone Tools/Pages/Comments/View shortcuts.
It exercises opening navigation over a task sheet, restoration with Escape, explicit
document actions, current annotation-tool feedback, and reading-first imports. Files
coverage follows the independent desktop list/details scroll areas and the collapsed
phone save section. Public provider-registration drafts are checked for isolation
without connecting an account or issuing provider requests.

Appearance verification now goes through Settings, exercises Light/Dark/System and
Guided/Advanced choices, and returns to the actual rendered document to check its
unchanged pixels and identities. Native PDF text and form inspection follows the
visible source/page automatically, including Undo/Redo; explicit Refresh remains
covered. Existing annotation/reply, project, PDF, page-view, native form and local
signing-composer checks remain part of the same browser workflow.

See [fluent-workspace.md](fluent-workspace.md) for the destination and workflow design,
[adaptive-workspace.md](adaptive-workspace.md) for exact presentation contracts, and
the [workflow results](https://github.com/wieslawsoltes/PdfStudio/actions) for the
production build and rendered acceptance outcome of each published revision.

## Native scrolling acceptance — 2026-11-29

The local rendered `tests/browser-scroll.mjs` run completed **17 recorded stages**
without a failure, using the final native Track implementation. Evidence is recorded
in `tmp/scroll-performance.json`; the gate checks native work counts, bounded resource
occupancy and input behavior rather than elapsed-time thresholds.

| Check | Observed result |
| --- | --- |
| Virtualized Pages list | The desktop checkpoint realized **15 of 500 rows** in a **681-pixel-high** native viewport. Far scrolling, recycling, separate batch checkboxes and targeted thumbnail refresh passed without replacing the item source or revealing the selected page again. |
| Document geometry reuse | `layoutBuilds` remained **1** across wheel scrolling and cached backscroll. Returning to resident previews required no additional preview delivery. |
| Readable-preview cache | Peak fixture occupancy was **12 pages / 10,867,200 raw pixel bytes**. The implementation enforces both the **12-page** and **64 MiB** limits; rendered checks assert both bounds. This small fixture does not independently exhaust the byte budget. |
| Native scrollbar accuracy | The largest recorded middle-of-track error was **0.75 track pixels**, below the **2-pixel** acceptance threshold. Dragging to the minimum reached an exact zero offset in both phone sizes. |
| Mobile Pages workflow | At **390 × 844** and **390 × 300**, touch scrolling preserved page and batch selection, checked controls retained **44 × 44 pixel** minimum targets, and Page actions retained the list source and scroll position on return. |

At 390 × 844, native document inertia coasted and stopped naturally, a new contact
cancelled momentum, and opening a sheet interrupted both held native dragging and
drawing. Two-finger pinch navigation while a drawing tool was selected changed zoom
without creating an annotation or leaving inertia active. These checks also preserved
the underlying document contents.

The fixture contains 500 pages sharing **one 400 × 566 source image**. These results
establish bounded realized controls, cache occupancy and interaction behavior for
that authored workload; they make no FPS, physical-device or PDF-decoding throughput
claim. The separate native Controls regression command uses
`--manifest-path FerroUI/Cargo.toml` so that FerroUI owns its development dependencies;
this local browser result does not claim a successful CI execution of that native gate.

## Device and format coverage still required

Automated camera lifecycle checks do not verify exposure, focus, lens behavior,
permission prompts, or full-resolution still capture on physical phones. Real-device
validation remains necessary for iOS Safari, Android cameras, and desktop camera
drivers. The app has a video-frame fallback where `ImageCapture.takePhoto()` is not
available. Browsers decide which camera and still-image capabilities they expose.

Image codec support follows the browser decoder. The app does not bundle HEIC or
every TIFF variant. OCR has not been benchmarked for handwriting, arbitrary table
structure, dense multilingual documents, severe blur, or destroyed highlight detail.
The detector and manual crop tools cannot reconstruct information absent from the
capture. Curved-page mesh processing is a reusable engine primitive; automatic
neural book reconstruction is not exposed as a finished editor feature.

The exported PDF is not certified PDF/A or PDF/UA. Incremental detached-CMS preparation
and supported native object/text editing are implemented; certificate-trust/PAdES/LTV
validation and arbitrary font/layout reconstruction are not. Native scanner drivers
and installer packages remain outside this browser implementation. See
[editing-workspace.md](editing-workspace.md#precise-capability-boundaries) for the
original-save, composed-extraction and encrypted-import boundaries.
