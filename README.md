# Pdf Studio

**Scan, refine, organize, and create PDFs on your device.**

[Open Pdf Studio](https://wieslawsoltes.github.io/PdfStudio/) · [Build status](https://github.com/wieslawsoltes/PdfStudio/actions) · [User guide](docs/user-guide.md) · [Adaptive workspace](docs/adaptive-workspace.md) · [Architecture](docs/architecture.md)

Pdf Studio is a document creation and review workspace built with **FerroUI**, its **WinUI theme**, and reusable **Rust imaging, document, review, and storage APIs**. The actual editor is rendered by FerroUI; browser adapters provide files, camera capture, persistence, cloud connections, PDF import, and OCR. Image processing and PDF assembly run on the device. Files transfer to cloud storage when you choose a connected provider.

## A guided start and an advanced workspace

The Home screen offers photo/PDF import, camera scanning, project restoration, Files, a sample document, and a blank page. Guided mode keeps advanced corrections collapsed; Advanced mode expands the additional scan controls. One native FerroUI NavigationView connects **Home, All tools, Files, and Document**, with task entries for scanning, annotation, OCR, pages, comments, and export. All tools has a searchable catalog of real actions.

The editor keeps its document canvas while navigation and panels adapt to the available width and height. Desktop layouts show one supporting panel at a time: scan/annotation/OCR tools on the left, or pages/comments/export on the right. Phones use **Scan, Annotate, Pages, Comments, and Tools** in a labeled bottom task bar, with bounded bottom or side sheets and 44-pixel command targets. Focus mode hides supporting chrome and restores the previous panel when closed. See the [adaptive workspace](docs/adaptive-workspace.md) for implemented layout rules and validation status.

## Create and capture

- Import multiple JPEG, PNG, WebP, and other images supported by your browser, or existing PDFs.
- Drag files into the workspace or paste an image from the clipboard.
- Capture pages with the front or rear camera. Full-resolution still capture is used where supported; video-frame capture provides a fallback.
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
- Notes, text, text boxes, callouts, ink, lines, arrows, rectangles, ellipses, polygons, polylines, highlights, underline, strikeout, squiggly markup, stamps, and pixel redaction.
- Select, move, resize, duplicate, delete, and lock annotations. Edit stroke/fill/opacity/text, add threaded replies, assign review states, resolve comments, and search/filter review records.
- Editable native PDF annotations with appearance streams and stable reply relationships; explicit flattened export and XFDF comment interchange. Supported imported annotations can be edited or deleted without leaving their previous appearances behind.
- Optional OCR, including English, Polish, and combined English/Polish recognition, with a searchable text layer.
- A3, A4, A5, Letter, Legal, or image-size output; orientation, margins, DPI, JPEG quality, lossless PNG encoding, metadata, watermarks, and page numbering.
- Export the document, selected pages, or the current processed page as PNG.
- Preserve the vector content of imported PDF pages when image processing is not required.
- Save a `.pdfstudio` project with original sources and editable recipes; reopen it on another device.
- Automatic recovery through IndexedDB, with an explicit warning if local storage is unavailable or full.

Closing a supporting panel returns its space to the document. Keyboard shortcuts include `Ctrl/Cmd+O` to import, `Ctrl/Cmd+S` to save a project, `Ctrl/Cmd+E` to export, and standard undo/redo shortcuts. Escape respects the focused native control before closing one workspace layer or canceling an active operation.

## Files and cloud storage

- Browser workspace: named projects/files and folders in IndexedDB, separate from automatic recovery.
- Device folders: browser File System Access where supported.
- Google Drive, Dropbox, and OneDrive: connect, browse/search, open, save, create folders, rename, move, delete, page through results, and cancel transfers. Large uploads use provider upload sessions.
- iCloud / Files: the operating system file picker exposes iCloud Drive and installed file providers; save uses a writable handle or browser download fallback. This does not present CloudKit as a generic iCloud Drive REST service.
- Known-location saves carry the last observed revision. Save a copy and explicit replacement are separate actions. Provider capabilities distinguish atomic revision conditions from best-effort checks.

Cloud connections require your own public OAuth application client IDs and provider consent. Tokens and PKCE state stay in memory; app configuration contains no client secrets. See [storage setup and reusable API](docs/storage.md), including exact GitHub Pages origin and callback configuration. The browser API is also exposed as `pdfStudioHost.storage` for embedding.

## Reusable crates

| Package               | Responsibility                                                                                                                                                                            |
| --------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `pdf-studio-imaging`  | Validated RGBA processing, document detection, homography, deskew, filters, radial correction, and manual mesh warping. No UI dependency.                                                 |
| `pdf-studio-document` | Document model, atomic editing commands, history, layout, Unicode text, PDF 1.7 generation, and a portable rich review layer with validated thread/geometry operations. No UI dependency. |
| `pdf-studio-storage`  | Provider-neutral metadata, capabilities, paging, conflicts, request planning, resumable transfers, cancellation, and an optional native HTTP transport. No UI dependency.                 |
| `pdf-studio-wasm`     | Typed-buffer WebAssembly bridge to the engines, suitable for worker execution.                                                                                                            |
| `pdf-studio-ui`       | FerroUI controls, retained declarative views, page canvas, crop interaction, adaptive layout, and serializable view state.                                                                |
| `pdf-studio`          | Browser application entry point and native capability bridge.                                                                                                                             |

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

### Verify

```sh
cargo test --locked -p pdf-studio-imaging -p pdf-studio-document -p pdf-studio-storage
cargo check --locked -p pdf-studio-storage --all-features
npm ci
npm test
```

Actual WebAssembly boundary tests run when the generated engine is available; the browser CI job requires them after building. Tests cover homography and corner accuracy, threshold border cases, alpha handling, deskew, illumination, invalid input, history, Unicode extraction, image deduplication, PDF geometry, project persistence, and browser PDF assembly. See [validation](docs/validation.md) for tested configurations and remaining device checks.

GitHub Actions builds the real browser application, tests the engines and adapters, verifies that the editor renders, and deploys `dist` to GitHub Pages.

## Scope and data handling

This is a scanning and document creation application. It does not claim PDF/A or PDF/UA certification, cryptographic signing, arbitrary existing-text editing, or automatic neural reconstruction of curved books. The imaging crate provides a reusable manual curved-page mesh primitive; the editor exposes planar perspective and radial distortion controls. Image codec availability depends on the browser. See the [feature boundaries](docs/user-guide.md#feature-boundaries) for precise behavior.

No document-processing server is required. OCR downloads its selected language data on first use and processes pages in a worker on the device. Cloud storage communicates directly with the provider you connect. Browser data can be cleared by browser settings, so save project files for portable copies. A project retains originals and undoable edits; distribute the exported PDF when redactions should be applied.

## License

MIT. Bundled dependencies retain their respective licenses; see [third-party notices](THIRD_PARTY_NOTICES.md).
