# Architecture

## Application boundary

`apps/pdf-studio` starts FerroUI's browser platform and installs the WinUI theme.
`pdf-studio-ui` composes one native application navigation, destination-scoped headers,
the document toolbar and canvas, and contextual task drawers. Home, Files, All tools,
Document and Settings share the layout and typography primitives in `design.rs` and
`widgets.rs`; `workspace.rs` owns adaptive presentation intent independently of document
history. A custom document canvas handles images, crop handles, magnification, pan/zoom,
and annotation gestures. Standard controls retain the framework's templates and theme
behavior. See [fluent-workspace.md](fluent-workspace.md) for the destination/workflow
contract and [adaptive-workspace.md](adaptive-workspace.md) for responsive policy.

The host installs one command dispatcher for UI commands, keyboard shortcuts, and file inputs. It sends small serializable view snapshots to the UI. Pixel buffers use typed arrays rather than JSON. Snapshot delivery is deferred to avoid reentrant mutations while FerroUI handles input.

The Emscripten UI and processing module are separate. The UI uses Skia through the framework's supported platform; `pdf-studio-wasm` targets `wasm32-unknown-unknown` and runs in a module worker. Image filters do not execute on the UI event loop. A serial processing queue bounds simultaneous full-resolution working images.

## Originals and recipes

The asset store holds immutable blobs, IndexedDB recovery, and a bounded durable-asset cache. Pages reference sources and store crop, aspect, rotation, adjustments, annotations, and OCR. History copies small document state instead of image bytes.

Imported PDFs use source-backed pages (`pdfLazyRaster: true`), with `sourceId` and
`pdfSourceId` pointing at the original PDF asset. Their normalized geometry is available
before rasterization. PDF.js document leases, a bounded pixel cache, and native viewport
requests produce only demanded previews. Existing projects with raster-backed PDF pages
remain readable. Native revision commits replace affected page records while sharing
unchanged annotation/OCR arrays; generic document edits keep the deep-copy history path.

Preview decodes a reduced image, converts normalized crop coordinates to that image's pixels, and executes the same Rust recipe used at export. Export starts from originals. Epoch checks prevent stale renders replacing a newly selected page. Geometry and processing changes invalidate old OCR coordinates.

Projects contain a versioned manifest and referenced source blobs. Compressed and expanded archive sizes are bounded. Import validates before replacing the project and gives imported assets new identities.

## Imaging

`pdf-studio-imaging` has Serde as its only runtime dependency and accepts validated RGBA buffers. It has no UI, codec, filesystem, graphics API, or worker dependency. Hosts own decode and encode.

Detection combines reduced-image edge and luminance candidates, scores quadrilaterals, refines boundary lines, and returns source coordinates. Perspective correction solves a normalized homography and inverse maps destination pixels. Adaptive thresholding uses rolling local statistics. Research, contracts, and numerical tests are documented in [scanning.md](scanning.md).

## PDF

`pdf-studio-document` provides document state, atomic edits, history, physical layout, annotations, OCR, and PDF 1.7 serialization through `pdf-writer`. It supports Unicode TrueType embedding and ToUnicode, JPEG passthrough, compressed pixels, alpha masks, bookmarks, and image deduplication. The WASM bridge avoids JSON pixel expansion.

The browser assembly adapter uses PDF-lib for combining original PDFs and images. PDF.js renders originals and supplies crop, rotation, and physical geometry. Unedited PDF pages retain vector content. Image edits and redactions use newly rendered images; source streams and old OCR are excluded from redacted output. Both PDF boundaries are documented in [pdf-engine.md](pdf-engine.md).

Tesseract.js supplies OCR in a separate worker. Engine assets are bundled; language data is downloaded on demand. There is no remote OCR or document-processing endpoint.

### Native PDF editing and document tools

`pdf-studio-pdf` edits the original PDF graph. Content occurrences retain resource
paths, paint-state provenance and fingerprints; nested Form XObjects can be
detached before a local edit so a shared resource does not change every use.
Page geometry uses source PDF coordinates with explicit CropBox, Rotate and
UserUnit mappings. A command batch operates on one candidate graph and font
registry, validates its result and commits atomically. Source assets remain
immutable and project history records new revision references.

The worker retains parsed editors under immutable source keys. An edit consumes its old
lease and retains a new source identity only after a successful save checkpoint and
inspection. Failed multi-stage requests discard the session. Undo can reopen the original
immutable blob; it never observes a partially edited cached graph. The host adopts the
returned inspection without another worker round trip. Exact-base preview invalidation
hints preserve unaffected pixels while old revisions and missed transitions invalidate
conservatively. See [PDF performance](pdf-performance.md) for ownership and byte budgets.

The same engine owns optional content, tagged structure, form workflows,
attachments, production metadata, protected output, text stories, source search
and document comparison. Reports are separate from mutation commands. Form
calculations use bounded typed expressions with dependency ordering; no document
JavaScript or FormCalc is evaluated. See [native document tools](document-tools.md)
for the task map and preservation rules.

`DocumentToolsWorkspace` adapts those capabilities to native task drawers. It
guards asynchronous results by document, page and source identity, invalidates
reports when their source changes, and keeps passwords and binary imports outside
serializable project state. The worker transfers binary outputs as typed arrays.
Its independent inspection sections keep unsupported content in one subsystem
from hiding unrelated tools.

`pdf-studio-office` writes editable DOCX, XLSX and PPTX packages from a bounded,
host-neutral document model. The PDF adapter proposes tables for explicit review,
binds accepted proposals to content and geometry fingerprints, and reports
unsupported or clipped source content. It does not infer invisible content into
the exported document. See [Office export](office-export.md).

### Certificates and electronic signatures

`pdf-studio-signing` implements incremental PDF signatures, CMS construction,
local identity import, certificate/path validation, timestamp verification and
revocation evidence processing. The host's transient signing workspace owns key
handles, trust and evidence selections. Imported private key buffers are cleared
on release and never become project assets. Certificate decisions expose their
evidence and validation time; an operating-system trust store is not implied by
the browser host. See [certificate signing](certificate-signing.md).

`pdf-studio-docusign` provides reusable OAuth, request planning and the pinned
eSignature operation/schema catalog. The usual recipient-and-envelope workflow
is supplemented by an opt-in native account/service panel with a concrete,
account-bound request preview and separate single-use execution. The UI exposes
metadata and bounded results; authentication remains in the provider client.
See [DocuSign service tools](docusign-service-tools.md).

## Review and interchange

Review records retain stable annotation and reply identities, normalized geometry in processed-page space, authors, timestamps, states, locking, and styles. Pure geometry helpers handle multi-stroke paths, markup quads, callouts, moves, resizes, and quarter turns. The native `pdf-studio-document::review` API provides portable records and transactional operations; browser modules implement Canvas previews, native PDF annotation dictionaries/appearance streams, and XFDF interchange.

The host paints annotations into the preview and thumbnails. FerroUI owns selection handles and a temporary manipulation outline, then commits one operation at the end of a gesture. `previewIncludesAnnotations` declares this ownership explicitly. PDF export retains editable annotation objects by default. Flattening is an explicit export setting; redaction always regenerates covered content and omits original source streams and OCR.

Import preserves original PDF bytes. Supported source annotations are decoded into editable records and stripped only from detached render/embed copies. Deleting an imported annotation therefore does not leave an old source appearance under the new overlay. Unsupported annotations remain visible through the source-rendering fallback. XFDF uses actual export page placement, including margins and fit, and records source PDF viewport transforms for rotated CropBox coordinates. See [annotations.md](annotations.md).

## File storage

`StorageManager` coordinates provider capabilities, folder navigation, paging, selection, transfers, and progress. The browser workspace, device directories, system Files, Google Drive, Dropbox, and OneDrive implement a shared contract. `pdf-studio-storage` mirrors provider-neutral HTTP planning and transfer concerns for native/Wasm consumers, with an optional native HTTP transport.

OAuth is an explicit Connect action. Google uses its browser token client; Dropbox and OneDrive use authorization code plus PKCE. The callback validates origin, popup identity, random state, lifetime, and single use. Tokens remain in memory and do not enter snapshots, projects, URLs, or recovery storage. Only public application configuration persists. File content goes directly to the selected provider.

The editor keeps location/revision bindings outside the project model. A normal known-location save supplies the observed revision; conflicts remain visible instead of being retried as unconditional replacement. Save a copy and confirmed Replace are explicit commands. Capabilities distinguish atomic provider conditions from local/Drive best-effort checks. File picker preparation starts before PDF construction so the original browser user activation is retained. Cancellation during construction prevents starting a later upload. See [storage.md](storage.md).

## Scan preparation

The worker exposes `analyze`, returning boundary evidence, quality measurements, skew/confidence, a bounded correction recipe, and review warnings. Analysis is separate from mutation. Batch auto-adjust preserves page geometry; batch preparation explicitly finds boundaries, applies reliable crops, then measures the actual oriented page before accepting a deskew estimate. All pages are measured before one undoable document change. Blank and strongly colored content avoid aggressive paper whitening.

## Build

FerroUI is a pinned submodule. Its synchronization script supplies dependency versions and build profiles. The app uses the official browser toolchain action and build script, with compiler-memory limits applied through environment settings rather than changing the submodule.

CI tests the engines and adapters, builds the real browser app and processing WASM, and verifies rendering before deployment. The site bundles PDF.js, OCR engine assets, fonts, the sample scan, and license notices. Deployment waits for both core and browser jobs.
