# Validation

This record describes the checks performed for the initial Pdf Studio implementation
on 28 November 2026. A passing algorithm test is not a claim that every photograph,
PDF producer, language, or physical camera has been tested.

## Reproducible commands

```sh
# Initialize the pinned framework and browser toolchain first; see the README.
cargo test --locked -p pdf-studio-imaging -p pdf-studio-document
npm ci
scripts/build-web.sh
PDF_STUDIO_REQUIRE_WASM=1 npm test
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
downloads a PDF, independently parses its page count and geometry, and checks the
page and inspector panes at a 390-pixel viewport. Unexpected request failures or
browser errors fail the check. It does not use the user's browser profile or camera.

## Engines and document correctness

| Area | Evidence |
| --- | --- |
| Native imaging | 20 Rust tests cover image validation, corner ordering/detection, homography, inverse sampling, alpha, resizing, rotations, deskew, lighting correction, adaptive thresholding, radial transforms, and mesh geometry. |
| Native PDF/document engine | 11 Rust tests cover document transactions and undo, page geometry, image encoding/deduplication, Unicode font/text output, searchable text, and annotation export. |
| Actual Wasm boundary | 10 integration checks execute generated Wasm, rather than a mock implementation: document detection, rectification, thresholding, transformed allocation budgets, transferred buffer ownership, useful JS errors, PDF composition, alpha/JPEG behavior, exact 64-bit page identities, and worker lifecycle. |
| Browser PDF backend | Tests independently inspect vector preservation, CropBox/native/user rotations, URI links, form appearance flattening, Unicode metadata, blank source pages, physical dimensions/DPI, invisible searchable OCR, and redaction. |
| Project persistence | Tests verify immutable original assets, bounded durable cache behavior, quota-failure retention, project/MIME roundtrips, shared assets, fresh identities on import, recovery validation, manifest failures, ZIP expansion limits, and portable filenames. |
| Asynchronous processing | Tests verify that failed or terminated processing workers reject active, queued, and future jobs instead of leaving unresolved work. |

The final adapter/worker suite passed **63 tests with zero failures and zero skips**
with `PDF_STUDIO_REQUIRE_WASM=1`. This includes the 10 actual Wasm checks above,
camera/OCR lifecycle regressions, stale-result suppression, annotation rotation
against independently rotated pixels, and physical page-size invariance under
the 24 MP and 12 MP raster budgets. The source formatting check also passed.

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

The framework submodule is pinned to
`6aabde8ef14de612dab53972105e933ff809cd64`. The browser toolchain uses Rust 1.99.0,
Emscripten 6.0.10, and wasm-bindgen 0.2.129 as selected by that framework revision.
The image/document worker is a separate `wasm32-unknown-unknown` module; the editor
uses FerroUI's `wasm32-unknown-emscripten` Skia renderer and WinUI templates.

The initial validation found and fixed an explicit browser `skia` feature requirement
and a changed `TextBox` placeholder API. The complete UI crate and the complete
Emscripten application then passed compilation checks with the Skia renderer enabled.
Full browser build and deployed interactive checks are recorded by the linked
[GitHub Actions runs](https://github.com/wieslawsoltes/PdfStudio/actions).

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

The exported PDF is not certified PDF/A or PDF/UA. Cryptographic signatures,
arbitrary existing-text editing, native scanner drivers, and installer packages
are outside this initial browser implementation.
