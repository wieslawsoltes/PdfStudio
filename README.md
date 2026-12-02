# Pdf Studio

**Scan, edit, annotate, prepare forms, and sign PDFs in a native FerroUI workspace.**

[Open Pdf Studio](https://wieslawsoltes.github.io/PdfStudio/) · [Build status](https://github.com/wieslawsoltes/PdfStudio/actions) · [User guide](docs/user-guide.md) · [Fluent workspace](docs/fluent-workspace.md) · [Architecture](docs/architecture.md)

Pdf Studio is a document creation and review workspace built with **FerroUI**, its **WinUI theme**, and reusable **Rust imaging, document, review, and storage APIs**. The actual editor is rendered by FerroUI; browser adapters provide files, camera capture, persistence, cloud connections, PDF import, and OCR. Image processing and PDF assembly run on the device. Files transfer to cloud storage when you choose a connected provider.

## One Fluent workspace across desktop and mobile

One native FerroUI NavigationView connects **Home, Files, All tools, Workflows, Document, and Settings**. Wide desktops start with labeled navigation; smaller windows use a compact rail, and phones use an overlay menu. Document tasks are grouped within the Document destination. Home offers a clear open/create/resume workflow, Files puts browsing first, and All tools groups searchable actions into editing/review, page preparation, sharing/signing, and adding/opening content.

Opening a document starts on its canvas. One contextual toolbar contains selection, the active tool, undo/redo, task options, and focus. Every task drawer uses the right side on desktop; compact windows use bounded sheets. Phones have four labeled shortcuts: **Tools, Pages, Comments, and View**. Opening navigation hides an existing sheet until navigation closes, preserving its intent. Home, Files, All tools, and Settings have their own destination headers without document commands. See the [adaptive workspace](docs/adaptive-workspace.md) for exact sizing, focus, and dismissal behavior.

The document-title button opens **Document actions**. **Export PDF** creates a shareable PDF; **Save project** preserves editable sources in a `.pdfstudio` file. Those names are consistent in document actions, Files, and Save & export. **Settings** owns Light/Dark/System appearance and Essential/Detailed scan detail. Control templates, focus visuals, interaction states, and colors come from the built-in WinUI theme; shared layout and typography helpers keep pages and drawers consistent. Home, Files and Pages action groups retain 8-pixel gaps when they wrap, and the status footer follows the active destination.

## Guided tasks and contextual help

Open **Workflows** to scan a stack, organize documents, clean up or recognize many pages, edit and review a PDF, or compose a reusable sequence of tools. The native workspace shows prerequisites, real operations, quality findings, document previews and saved results. Pause/resume, cancellation, recovery history and portable recipes support long sessions. A companion strip returns to the current step while you use the ordinary editor. See [executable workflows](docs/workflows.md) and [batch scanning](docs/batch-scanning.md).

**Guide me** from task drawers or **Help & guides** opens the corresponding tool workflow. Each workflow reuses the real editing controls and follows preparation, execution and review. During the action step, Continue remains unavailable until its required operation succeeds; failed or cancelled actions can be retried. Leaving a workflow preserves the document and form inputs and does not cancel an already-running operation.

**F1** explains the focused control. **Shift+F1** lets you choose a control to explain without activating it. Help provides a clipped spotlight, searchable task library, related actions, Show tool and Guide me. Escape closes the help layer and restores focus. The same native help and wizard controls adapt to desktop, phone and short landscape layouts.

The application catalog contains **32 feature areas and 310 named action workflows**, with **343 help topics** including workflow orchestration. Nine complete-task/builder entries bring the workflow library to **319 built-in entries**. It covers PDF objects, forms, scan cleanup, document structure, production, exports, certificates, e-signing, files, projects and settings. Action workflows include document operations, preparatory steps, selections and view changes; some commands appear in more than one area. The generic engines and native presentation are reusable independently of Pdf Studio: see [guidance architecture and integration](docs/guidance.md).

## Document views and contextual drawers

Switch between **Single page**, **Continuous**, **Facing pages**, and **Page grid** from the View button beside the page counter. Facing mode can show the cover separately. Previous/next, Go to page, fit-page/fit-width, wheel scrolling, touch panning and page-anchored pinch zoom share the retained document canvas. Selecting a different page first changes the editing target; annotation manipulation applies to the active page. Double-clicking a grid page returns to single-page editing, while crop, camera and original comparison use a focused single-page surface.

The canvas is the direct content of a native FerroUI **ScrollViewer**, implementing logical extent, viewport and offset while remaining physically viewport-sized. FerroUI owns scrollbars, wheel/trackpad input and touch inertia. Continuous, Facing and Grid use viewport-based PageUp/PageDown and native Home/End; Single retains page-selection navigation. The page footer tracks the visible range independently of the editing selection. Scrolling and thumbnail arrival update the relevant native components without rebuilding the whole workspace.

The **Pages** drawer uses a finite native ListBox with a VirtualizingStackPanel and a recycling row template. A half-viewport cache on each side keeps row realization bounded by the viewport. Its compact header provides selection counts, Select all and **Page actions**; **Back to pages** restores the retained list after organizing, adding or naming pages. Page buttons and batch checkboxes remain separate input targets.

Supporting panels have an **Expand drawer** control for forms, signing and review work. Expanded desktop drawers retain usable document space; compact layouts use bounded sheets. The workspace keeps one supporting panel visible at a time. Light, dark and system appearance use WinUI resources while PDF paper colors stay unchanged.

The renderer requests visible-page previews and enforces both a **twelve-bitmap** limit and a **64 MiB decoded-pixel** limit, with each side limited to 1200 pixels. The native cache inventory allows preview reuse when scrolling back. Gallery thumbnails fit inside 130 × 195 pixels and refresh only mounted rows for that page. Exact byte views avoid extra JavaScript typed-array copies; the Wasm/native bitmap boundary still has its own ownership and copying. Display choices do not change undo history, PDF contents or save behavior. See [multipage workspace](docs/multipage-workspace.md) for layout/cache details and the [host contract](apps/pdf-studio/HOST-CONTRACT.md) for `studioPageView()` and `studioPagesView()` diagnostics; measured release evidence remains in [validation](docs/validation.md).

PDF import stores the original source and page metadata, then renders pages on demand. Large PDF previews read bounded source ranges. The workspace accepts up to **10,000 pages**; actual capacity also depends on source complexity and device memory. Native edits share unchanged stream data, reuse a parsed worker session, and transfer bounded incremental checkpoints. IndexedDB persists appended fragments instead of another complete source per edit. Successful page edits preserve unrelated previews and thumbnails; metadata-only edits need no rasterization. OCR reuses identical source results and its language worker. See [PDF performance](docs/pdf-performance.md) for the original measurements and [incremental editing and large-file performance](docs/pdf-performance-incremental.md) for the current implementation, measurements, and limits.

## Create and capture

- Import multiple JPEG, PNG, WebP, and other images supported by your browser, or existing PDFs.
- Drag files into the workspace or paste an image from the clipboard.
- Capture pages with the front or rear camera. Full-resolution still capture is used where supported; video-frame capture provides a fallback.
- Capture several documents in one session, retain acquisition groups, and retake an unannotated raster page without replacing its page identity.
- Create blank pages, add text and ink, and assemble mixed documents.
- Try the included sample photographed document without uploading a file.

## Scan and refine

- Automatic document boundary detection with confidence reporting and editable four-corner handles.
- Drag corners, edges, or the whole crop; use pixel nudging, a magnifier, margin expansion/inset, and pinch/pan on touch screens.
- Perspective rectification, explicit A4/Letter aspect constraints, fine rotation, and automatic text deskew.
- Original, document, photo, grayscale, and adaptive black-and-white presets.
- Brightness, contrast, saturation, exposure, gamma, white balance, highlights, shadows, illumination correction, denoise, and sharpening.
- Manual radial lens correction with invalid-transform protection.
- Original/processed comparison and reversible edits. The original source is retained.
- Batch processing settings for selected pages or the entire document.
- Measured scan diagnostics and batch preparation choose paper white balance, illumination correction, bounded luminance CLAHE, and sharpening. Low-confidence alignment is retained for manual review.

## Organize and publish

- Page selection, multi-selection, reordering, duplication, rotation, deletion, and undo/redo.
- Preview manual duplex, reversed backs and natural-name ordering; split by page count, explicit boundaries, original source, acquisition batch or reviewed separators. Create named output projects atomically and export the finished documents together as a ZIP.
- Notes, text, text boxes, callouts, ink, lines, arrows, rectangles, ellipses, polygons, polylines, highlights, underline, strikeout, squiggly markup, stamps, and pixel redaction.
- Select, move, resize, copy, cut, paste between pages, duplicate, arrange layers, delete, and lock annotations. Edit stroke/fill/opacity/text, add threaded replies, assign review states, resolve comments, and search/filter review records.
- Editable native PDF annotations with appearance streams and stable reply relationships; explicit flattened export and XFDF comment interchange. Supported imported annotations can be edited or deleted without leaving their previous appearances behind.
- Optional OCR, including English, Polish, and combined English/Polish recognition, with a searchable text layer.
- A3, A4, A5, Letter, Legal, or image-size output; orientation, margins, DPI, JPEG quality, lossless PNG encoding, metadata, watermarks, and page numbering.
- Export the document, selected pages, or the current processed page as PNG.
- Preserve the vector content of imported PDF pages when image processing is not required.
- Save a `.pdfstudio` project with original sources and editable recipes; reopen it on another device.
- Automatic recovery through IndexedDB, with an explicit warning if local storage is unavailable or full.

Closing a supporting panel returns its space to the document. Keyboard shortcuts include `Ctrl/Cmd+O` to import, `Ctrl/Cmd+S` to save a project, `Ctrl/Cmd+E` to export, and standard undo/redo shortcuts. Escape closes an active help layer first. Otherwise, it respects the focused native control before closing one workspace layer or canceling an active editing interaction.

## Edit existing PDFs and forms

Open a PDF through **Open files** on Home. Importing while a document is open adds pages; opening a project switches to that project. A standalone PDF starts with original page size and zero margins, enabling an original-document save path that retains text/vector streams, interactive forms, attachments, bookmarks, unsupported annotations, and unknown catalog data. An unchanged save returns the original bytes. Native assembly also preserves selected, duplicated, and mixed-source PDF pages, reconciling form fields, links, labels, outlines, and attachments. Scan effects, raster redaction, and explicit output layout use the separate composition path.

**Edit PDF** and **Fill & prepare forms** load available PDF details automatically when opened. **Select objects** selects original text, image, vector-path, and supported nested Form occurrences directly on the page. Move and resize with mouse or touch; use the contextual drawer for precise geometry, rotation, flipping, text/font/color replacement, vector appearance, Bézier anchors and handles, grouping, clipping, stacking, alignment, distribution, and portable copy/cut/paste between PDFs and projects. Replacing one image placement preserves other uses of its shared resource; RGBA replacement retains transparency. The phone sheet closes for selection and reopens through Object properties.

Object selection uses painted geometry, device-space tolerance, overlapping-target cycling, typed filters, group isolation, directional marquees and indexed smart alignment guides. Selection-only snapshots share immutable page geometry across the host/native boundary. See [precision picking, performance and exact feature boundaries](docs/pdf-object-selection.md).

Text frames provide styled runs, wrapping, alignment, leading, bidirectional/script shaping, and font matching; changes preserve the frame’s affine placement. Supported inline images can be promoted to editable image resources. Edit PDF also adds Unicode text/images, changes page crop boxes, edits document properties, and adds bookmarks. Forms fills and creates text, multiline, checkbox, dropdown, list, radio and empty signature fields. Field properties, declarative calculations and XFA dataset/native-fallback workflows share the same drawer. Native content edits become immutable source revisions inside the same project undo history, refreshing only affected page previews. Capability flags and explicit reasons guard unsupported content; failed inspection remains visible for an explicit retry. See [PDF object editing](docs/pdf-object-editing.md) for the reusable APIs, coordinate model, tested workflows, and precise boundaries.

Light, Dark, and System appearance are available in **Settings**. The preference persists; System follows operating-system changes while the app is open. Native controls, workspace surfaces, the document canvas surround, and the loading screen follow the same theme.

## Native document tools

**All tools** now exposes Find & replace, Linked text stories, Layers, Accessibility & tags, Print & document production, Attachments, Compare documents, Protect & certificates, and Export to Office. Each uses a focused native drawer with icon-aligned actions and bounded lists. Existing PDF text, forms and graph structure remain editable; drafts commit only through explicit actions.

Open protected PDFs with a transient password, export randomized AES-256 protected copies, review layer configurations and reading order, run prerequisite checks, set page boxes/labels/XMP/output intent, manage embedded files, and compare PDF revisions. DOCX, XLSX and PPTX exports have reviewable table selection and conversion reports. See [the workflow and reusable API map](docs/document-tools.md).

## Signing and DocuSign

The **E-sign** task connects a configured DocuSign account using browser PKCE. Create a draft from the current PDF, prepare signing fields in the official sender view, review the actual remote subject and recipients, and send explicitly. Recent envelopes expose status, combined-PDF and certificate download, resend, and reason-bearing void operations. Send rechecks the server's current subject and recipients before transmission.

The reusable DocuSign client includes all **414 operations** and **619 schema definitions** from its pinned official eSignature v2.1 specification, alongside typed common workflows, templates, tabs, embedded views, audit/form data, reminders, and an optional Rust native HTTP transport. API availability still depends on account entitlements and provider configuration. This routing coverage is not a claim that every DocuSign product or account feature has a dedicated app screen.

**Protect & certificates** imports PKCS12 or supported PEM identities into the processing worker, signs with RSA/ECDSA, verifies signatures against explicitly supplied trust roots, checks supplied OCSP/CRL evidence, requests RFC3161 timestamps and appends DSS validation evidence. Keys and passwords are transient and excluded from UI snapshots/history. The reusable signing crate also retains the external-signer ByteRange/CMS API. Exact algorithms, trust-policy limits and verification evidence are documented in [certificate signing](docs/certificate-signing.md); this is not a blanket PAdES/LTV or qualified-signature certification.

See [editing and integration boundaries](docs/editing-workspace.md) and [DocuSign/signing setup](docs/signing.md).

## Files and cloud storage

- **My projects:** automatically saved editable documents with Recent, All projects, Favorites, search, rename, duplicate, Trash, restore, and complete paged browsing. Home shows recent projects independently of the selected storage location.
- Project metadata and document snapshots use separate IndexedDB stores; originals remain immutable and shared by managed duplicates. Existing recovery data migrates in place. Concurrent-tab revision checks preserve newer work, with **Save current copy** and portable export for conflicting edits.
- **Locations:** browser files and folders in IndexedDB with recent/favorite/project/PDF views, restorable Trash, and explicit permanent deletion.
- Device folders: remembered browser File System Access handles where supported, with explicit permission renewal and Forget folder. Browser storage usage and persistent-storage requests are available in My projects.
- Google Drive, Dropbox, and OneDrive: connect, browse/search, open, save, create folders, rename, move, delete, page through results, and cancel transfers. Large uploads use provider upload sessions.
- System Files: the operating system file picker exposes iCloud Drive and installed file providers using the OS-managed connection; save uses a writable handle or browser download fallback.
- Known-location saves carry the last observed revision. Save a copy and explicit replacement are separate actions. Provider capabilities distinguish atomic revision conditions from best-effort checks.

Cloud sign-in uses public OAuth application registrations configured once for the deployment. The build reads `PDF_STUDIO_GOOGLE_CLIENT_ID`, `PDF_STUDIO_DROPBOX_CLIENT_ID`, `PDF_STUDIO_ONEDRIVE_CLIENT_ID`, and optional `PDF_STUDIO_ONEDRIVE_TENANT` repository variables and emits public `storage-config.json`. Users can then choose provider-specific Sign in actions; individual public app overrides remain under Application settings. Tokens and PKCE state stay in memory. See [storage setup and reusable API](docs/storage.md) for origin/callback registration and OS integration. Embedding APIs are exposed as `pdfStudioHost.storage` and `pdfStudioHost.projects`.

## Reusable crates

| Package               | Responsibility                                                                                                                                                                                         |
| --------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `pdf-studio-imaging`  | Validated RGBA processing, document detection, homography, deskew, filters, radial correction, and manual mesh warping. No UI dependency.                                                              |
| `pdf-studio-document` | Document model, atomic editing commands, history, layout, Unicode text, PDF 1.7 generation, and a portable rich review layer with validated thread/geometry operations. No UI dependency.              |
| `pdf-studio-storage`  | Provider-neutral metadata, project catalog projections, capabilities, paging, conflicts, request planning, resumable transfers, cancellation, and an optional native HTTP transport. No UI dependency. |
| `pdf-studio-selection` | Paint-aware BVH picking, clipping/fill/stroke geometry, rectangular selection, bounded caches and indexed alignment snapping. No parser or UI dependency. |
| `pdf-studio-pdf`      | Transactional existing-PDF editing: occurrence-based text/image/path/Form manipulation, nested resource isolation, annotations, forms, page trees, outlines, and metadata.                               |
| `pdf-studio-signing`  | Certificate identity import, CMS signing/verification, supplied trust-chain and revocation evaluation, RFC3161, incremental PDF signatures and DSS evidence.                                                                                                              |
| `pdf-studio-docusign` | Official eSignature operation catalog, typed request builders, PKCE planning, transport abstraction, and native HTTP adapter.                                                                          |
| `pdf-studio-office` | Bounded host-neutral editable DOCX/XLSX/PPTX package generation, table acceptance and conversion reports. |
| `pdf-studio-wasm`     | Typed-buffer WebAssembly bridge to the engines, suitable for worker execution.                                                                                                                         |
| `ferroui-controls-wizard` (FerroUI) | Host-independent workflow engine, scoped action receipts, validated checkpoints, and the native `Wizard` controls; moved to FerroUI (docs/wizard.md there). |
| `ferroui-workflow` | Deterministic DAG execution, manual/automatic activities, predicates, resource scheduling, durable receipts, retry/recovery, pause/cancel and presentation snapshots. |
| `ferroui-controls-context-help` (FerroUI) | Validated help catalog, search/history, clipped callout placement and the native `HelpCard` and `HelpOverlay` controls; moved to FerroUI (docs/context-help.md there). |
| `pdf-studio-ui`       | FerroUI controls, retained declarative views, page canvas, crop interaction, adaptive layout, and serializable view state.                                                                             |
| `pdf-studio`          | Browser application entry point and native capability bridge.                                                                                                                                          |

See [scanning algorithms and research](docs/scanning.md), [PDF engine design](docs/pdf-engine.md), [review and XFDF](docs/annotations.md), [storage APIs](docs/storage.md), and the [browser host contract](apps/pdf-studio/HOST-CONTRACT.md).

## Build and run

Install Git, Rust, Node.js, Python 3, and the C/C++ build tools appropriate to your platform. The framework's setup script installs the pinned Emscripten toolchain and matching `wasm-bindgen` CLI.

```sh
git clone https://github.com/wieslawsoltes/PdfStudio.git
cd PdfStudio
git submodule update --init
bash FerroUI/scripts/browser/setup.sh .tools
source .tools/env.sh
rustup target add wasm32-unknown-unknown
scripts/build-web.sh
python3 -m http.server 8080 --directory dist
```

Open `http://localhost:8080`. Camera access requires HTTPS or localhost. The application uses FerroUI's `wasm32-unknown-emscripten` renderer and a separate `wasm32-unknown-unknown` processing worker. The build script uses bounded compiler parallelism to avoid excessive memory use.

The published site is built with `scripts/build-web.sh --brotli`: GitHub Pages compresses with gzip only, so the module is published as `pdf_studio.wasm.br` and the loader of the page decodes it while it downloads. Leave the option out for a server that negotiates compression itself, such as the one above.

### Verify

```sh
cargo test --locked -p ferroui-workflow -p pdf-studio-imaging -p pdf-studio-document -p pdf-studio-storage -p pdf-studio-pdf -p pdf-studio-signing -p pdf-studio-docusign -p pdf-studio-office
cargo check --locked -p pdf-studio-storage -p pdf-studio-docusign --all-features
npm ci
npm test
```

Actual WebAssembly boundary tests run when the generated engine is available; the browser CI job requires them after building. Tests cover homography and corner accuracy, threshold border cases, alpha handling, deskew, illumination, invalid input, history, Unicode extraction, image deduplication, PDF geometry, project persistence, and browser PDF assembly. See [validation](docs/validation.md) for tested configurations and remaining device checks.

GitHub Actions builds the real browser application, tests the engines and adapters, verifies that the editor renders, and deploys `dist` to GitHub Pages.

## Scope and data handling

Pdf Studio provides document creation, review, supported native editing, form filling, and signing integrations. It does not claim exhaustive Adobe Acrobat or DocuSign product parity, automatic reconstruction of unavailable font glyphs or arbitrary document layouts, PDF/A or PDF/UA certification, qualified-signature accreditation, or automatic neural reconstruction of curved books. The imaging crate provides a reusable manual curved-page mesh primitive; the editor exposes planar perspective and radial distortion controls. Image codec availability depends on the browser. See the [feature boundaries](docs/user-guide.md#feature-boundaries) for precise behavior.

No document-processing server is required. OCR downloads its selected language data on first use and processes pages in a worker on the device. Cloud storage communicates directly with the provider you connect. Browser data can be cleared by browser settings, so save project files for portable copies. A project retains originals and undoable edits; distribute the exported PDF when redactions should be applied.

## License

MIT. Bundled dependencies retain their respective licenses; see [third-party notices](THIRD_PARTY_NOTICES.md).
