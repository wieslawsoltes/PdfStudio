# Architecture

## Application boundary

`apps/pdf-studio` starts FerroUI's browser platform and installs the WinUI theme. `pdf-studio-ui` renders the toolbar, page rail, viewport, inspector, and adaptive panes using FerroUI controls. A custom document canvas handles images, crop handles, magnification, pan/zoom, and annotation gestures. Standard controls retain the framework's templates and theme behavior.

The host installs one command dispatcher for UI commands, keyboard shortcuts, and file inputs. It sends small serializable view snapshots to the UI. Pixel buffers use typed arrays rather than JSON. Snapshot delivery is deferred to avoid reentrant mutations while FerroUI handles input.

The Emscripten UI and processing module are separate. The UI uses Skia through the framework's supported platform; `pdf-studio-wasm` targets `wasm32-unknown-unknown` and runs in a module worker. Image filters do not execute on the UI event loop. A serial processing queue bounds simultaneous full-resolution working images.

## Originals and recipes

The asset store holds immutable blobs, IndexedDB recovery, and a bounded durable-asset cache. Pages reference sources and store crop, aspect, rotation, adjustments, annotations, and OCR. History copies small document state instead of image bytes.

Preview decodes a reduced image, converts normalized crop coordinates to that image's pixels, and executes the same Rust recipe used at export. Export starts from originals. Epoch checks prevent stale renders replacing a newly selected page. Geometry and processing changes invalidate old OCR coordinates.

Projects contain a versioned manifest and referenced source blobs. Compressed and expanded archive sizes are bounded. Import validates before replacing the project and gives imported assets new identities.

## Imaging

`pdf-studio-imaging` has Serde as its only runtime dependency and accepts validated RGBA buffers. It has no UI, codec, filesystem, graphics API, or worker dependency. Hosts own decode and encode.

Detection combines reduced-image edge and luminance candidates, scores quadrilaterals, refines boundary lines, and returns source coordinates. Perspective correction solves a normalized homography and inverse maps destination pixels. Adaptive thresholding uses rolling local statistics. Research, contracts, and numerical tests are documented in [scanning.md](scanning.md).

## PDF

`pdf-studio-document` provides document state, atomic edits, history, physical layout, annotations, OCR, and PDF 1.7 serialization through `pdf-writer`. It supports Unicode TrueType embedding and ToUnicode, JPEG passthrough, compressed pixels, alpha masks, bookmarks, and image deduplication. The WASM bridge avoids JSON pixel expansion.

The browser assembly adapter uses PDF-lib for combining original PDFs and images. PDF.js renders originals and supplies crop, rotation, and physical geometry. Unedited PDF pages retain vector content. Image edits and redactions use newly rendered images; source streams and old OCR are excluded from redacted output. Both PDF boundaries are documented in [pdf-engine.md](pdf-engine.md).

Tesseract.js supplies OCR in a separate worker. Engine assets are bundled; language data is downloaded on demand. There is no remote OCR or document-processing endpoint.

## Build

FerroUI is a pinned submodule. Its synchronization script supplies dependency versions and build profiles. The app uses the official browser toolchain action and build script, with compiler-memory limits applied through environment settings rather than changing the submodule.

CI tests the engines and adapters, builds the real browser app and processing WASM, and verifies rendering before deployment. The site bundles PDF.js, OCR engine assets, fonts, the sample scan, and license notices. Deployment waits for both core and browser jobs.
