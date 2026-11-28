# Pdf Studio

**Scan, refine, organize, and create PDFs on your device.**

[Open Pdf Studio](https://wieslawsoltes.github.io/PdfStudio/) · [Build status](https://github.com/wieslawsoltes/PdfStudio/actions) · [User guide](docs/user-guide.md) · [Architecture](docs/architecture.md)

Pdf Studio is a document creation workspace built with **FerroUI**, its **WinUI theme**, and reusable **Rust imaging and PDF engines**. The actual editor is rendered by FerroUI; browser adapters provide files, camera capture, local persistence, PDF import, and OCR. Images and documents are processed locally.

## Create and capture

- Import multiple JPEG, PNG, WebP, and other images supported by your browser, or existing PDFs.
- Drag files into the workspace or paste an image from the clipboard.
- Capture pages with the front or rear camera. Full-resolution still capture is used where supported; video-frame capture provides a fallback.
- Create blank pages, add text and ink, and assemble mixed documents.
- Try the included sample photographed document without uploading a file.

## Scan and refine

- Automatic document boundary detection with confidence reporting and editable four-corner handles.
- Perspective rectification, explicit A4/Letter aspect constraints, fine rotation, and automatic text deskew.
- Original, document, photo, grayscale, and adaptive black-and-white presets.
- Brightness, contrast, saturation, exposure, gamma, white balance, highlights, shadows, illumination correction, denoise, and sharpening.
- Manual radial lens correction with invalid-transform protection.
- Original/processed comparison and reversible edits. The original source is retained.
- Batch processing settings for selected pages or the entire document.

## Organize and publish

- Page selection, multi-selection, reordering, duplication, rotation, deletion, and undo/redo.
- Text, ink, rectangles, highlights, and pixel redaction for exported documents.
- Optional OCR, including English, Polish, and combined English/Polish recognition, with a searchable text layer.
- A3, A4, A5, Letter, Legal, or image-size output; orientation, margins, DPI, JPEG quality, lossless PNG encoding, metadata, watermarks, and page numbering.
- Export the document, selected pages, or the current processed page as PNG.
- Preserve the vector content of imported PDF pages when image processing is not required.
- Save a `.pdfstudio` project with original sources and editable recipes; reopen it on another device.
- Automatic recovery through IndexedDB, with an explicit warning if local storage is unavailable or full.

The page workspace adapts to smaller screens with collapsible page and inspector panes. Keyboard shortcuts include `Ctrl/Cmd+O` to import, `Ctrl/Cmd+S` to save a project, `Ctrl/Cmd+E` to export, and standard undo/redo shortcuts.

## Reusable crates

| Package | Responsibility |
| --- | --- |
| `pdf-studio-imaging` | Validated RGBA processing, document detection, homography, deskew, filters, radial correction, and manual mesh warping. No UI dependency. |
| `pdf-studio-document` | Document model, atomic editing commands, undo/redo, page geometry, annotations, Unicode text, and PDF 1.7 generation. No UI dependency. |
| `pdf-studio-wasm` | Typed-buffer WebAssembly bridge to the engines, suitable for worker execution. |
| `pdf-studio-ui` | FerroUI controls, retained declarative views, page canvas, crop interaction, adaptive layout, and serializable view state. |
| `pdf-studio` | Browser application entry point and native capability bridge. |

See [scanning algorithms and research](docs/scanning.md), [PDF engine design](docs/pdf-engine.md), and the [browser host contract](apps/pdf-studio/HOST-CONTRACT.md).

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
cargo test --locked -p pdf-studio-imaging -p pdf-studio-document
npm ci
npm test
```

Actual WebAssembly boundary tests run when the generated engine is available; the browser CI job requires them after building. Tests cover homography and corner accuracy, threshold border cases, alpha handling, deskew, illumination, invalid input, history, Unicode extraction, image deduplication, PDF geometry, project persistence, and browser PDF assembly. See [validation](docs/validation.md) for tested configurations and remaining device checks.

GitHub Actions builds the real browser application, tests the engines and adapters, verifies that the editor renders, and deploys `dist` to GitHub Pages.

## Scope and data handling

This is a scanning and document creation application. It does not claim PDF/A or PDF/UA certification, cryptographic signing, arbitrary existing-text editing, or automatic neural reconstruction of curved books. The imaging crate provides a reusable manual curved-page mesh primitive; the editor exposes planar perspective and radial distortion controls. Image codec availability depends on the browser. See the [feature boundaries](docs/user-guide.md#feature-boundaries) for precise behavior.

No document-processing server is required. OCR downloads its selected language data on first use and processes pages in a worker on the device. Browser data can be cleared by browser settings, so save project files for portable copies. A project retains originals and undoable edits; distribute the exported PDF when redactions should be applied.

## License

MIT. Bundled dependencies retain their respective licenses; see [third-party notices](THIRD_PARTY_NOTICES.md).
