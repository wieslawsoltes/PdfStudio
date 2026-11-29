# Document and PDF engine

## Responsibilities

`pdf-studio-document` is independent of FerroUI, browser APIs, the camera, and image decoders. It compiles to native Rust and `wasm32-unknown-unknown`. The application stores original assets separately and supplies processed image pixels at export time. This keeps undo/redo metadata-only and allows browser IndexedDB, native files, or an external asset store to use the same editing model.

The engine implements ordered pages, duplicate/reorder/move/delete, clockwise page rotation, individual layouts, metadata, text/rectangle/highlight/ink/line annotations, OCR word boxes, bounded undo/redo, atomic command batches, and PDF 1.7 generation. A rejected transaction does not partially change the document or its history. Replacing image processing invalidates the OCR words derived from the previous raster.

## Library selection and research

The generator uses [Typst's pdf-writer](https://github.com/typst/pdf-writer), a small, typed PDF object and content writer rather than hand-written cross-reference tables. Its [image example](https://github.com/typst/pdf-writer/blob/main/examples/image.rs) documents DCT/JPEG embedding, Flate-encoded raster samples, and separate image soft masks. [`pdf-writer` 0.15 documentation](https://docs.rs/pdf-writer/0.15.0/pdf_writer/) was reviewed for the page tree, font descriptors, content transforms, graphics states, and outline APIs.

[`ttf-parser`](https://github.com/harfbuzz/ttf-parser) reads the bundled DejaVu Sans metrics and glyph map. The font remains unmodified and is included with its redistribution license in the crate's `assets` directory. PDF text uses a Type 0 font with an embedded CIDFontType2 descendant, a CID-to-glyph mapping, and a Type-2 ToUnicode CMap. CIDs are assigned to Unicode characters rather than blindly equating Unicode values and glyph IDs. This preserves Polish characters and also keeps extraction correct when different characters map to the same glyph. ToUnicode maps follow the minimal dictionary structure used in [Tesseract's PDF renderer](https://github.com/tesseract-ocr/tesseract/blob/main/src/api/pdfrenderer.cpp), including UTF-16BE mapping values and a two-byte codespace.

[`miniz_oxide`](https://github.com/Frommi/miniz_oxide) provides portable zlib compression. The runtime engine does not need a native zlib dependency. [`lopdf`](https://github.com/J-F-Liu/lopdf) is used only by tests as an independent parser, including Unicode extraction, media-box inspection, and soft-mask decoding.

Existing PDF interpretation and rendering belongs in a host adapter, for which [Mozilla PDF.js](https://mozilla.github.io/pdf.js/) is appropriate in the browser. Preserving existing PDF vector objects and page content during assembly is a different task from raster scan creation; [pdf-lib](https://pdf-lib.js.org/) supports a browser host's page-copying path. OCR recognition belongs in a worker using [Tesseract.js](https://github.com/naptha/tesseract.js); this crate accepts normalized recognized words and writes the search layer. These boundaries avoid making rendering, OCR recognition, or PDF parsing mandatory dependencies for a simple image-to-PDF export.

## Data and coordinate contract

`Document` serializes to JSON with schema version 1. A `SourceImage.key` addresses immutable original bytes. A `Page` contains the source metadata, processing settings, layout, rotation, overlays, and recognized words. The `processing` field is an opaque JSON value owned by the image-processing adapter. It never modifies the source asset.

`PageImage` is supplied separately at export:

```rust
use pdf_studio_document::{export_pdf, Document, ExportOptions, ImageData, PageImage};

fn export(document: &Document, page_id: u64, width: u32, height: u32, rgba: Vec<u8>)
    -> pdf_studio_document::Result<Vec<u8>>
{
    let image = PageImage { page_id, width, height, data: ImageData::Rgba(rgba) };
    export_pdf(document, &[image], &ExportOptions::default())
}
```

The image is the result of source orientation, crop, perspective correction, deskew and adjustments, **before** `Page.rotation`. The PDF writer applies the clockwise quarter turns to image pixels, overlay positions, and OCR baselines together. Hosts must not apply the page rotation twice. Image coordinates are normalized `[0,1]` from the top-left; physical page coordinates are PDF points from the bottom-left. `PageGeometry::point` is the shared mapping.

Paper choices are A3/A4/A5, Letter, Legal, Tabloid, original image size, and custom millimeters. Orientation supports portrait/landscape/automatic. Margins are independent on all four sides. Contain preserves the entire image, cover fills the usable region and clips excess content, and stretch deliberately changes the image aspect ratio. Original-image paper uses `pixels × 72 / DPI` plus margins. Changing DPI does not silently resample an image.

Text size and stroke width are PDF points. Annotation coordinates are relative to the processed image; a host that changes the crop after adding annotations should explicitly reproject their positions or let the user reposition them. The project model retains editable annotations. The exported PDF paints these overlays into page content, so they remain visually reliable across readers; it does not create interactive annotation objects or form fields.

## Export behavior and performance

- RGB, RGBA and grayscale raster data are losslessly compressed with Flate. RGBA transparency produces an 8-bit DeviceGray soft mask only when alpha actually differs from 255.
- Validated 8-bit RGB/grayscale JPEG containers are copied directly into DCT image streams without another lossy encode. The host must decode untrusted imports before accepting them; container inspection in the writer is not a full JPEG entropy decoder.
- Identical prepared images share an image XObject across duplicated pages. Hash matches are confirmed by byte comparison, so a collision cannot substitute another image.
- JPEG buffers are borrowed while their stream is written. Image-only documents do not carry an unused font. Fonts and glyph maps are shared across all pages.
- Content, fonts, Unicode maps and raw rasters use a selectable Deflate level. JPEG quality and downsampling are explicit preprocessing choices in the host; the PDF writer does not reinterpret them.
- Document info, language, per-page outline bookmarks, optional page numbers, and an invisible OCR text layer are supported.
- Output is deterministic for the same inputs; timestamps are not injected implicitly.
- Inputs reject missing/duplicate page images, duplicate page ids, inconsistent pixel lengths, zero dimensions, images over 100 megapixels, nonfinite positions, invalid margins and unsupported page dimensions.

## Validation

Run the crate's native tests and check the browser target:

```sh
cargo test -p pdf-studio-document
cargo check -p pdf-studio-document --target wasm32-unknown-unknown
cargo run -p pdf-studio-document --example validation -- /tmp/pdf-studio-validation.pdf
pdfinfo /tmp/pdf-studio-validation.pdf
pdftotext /tmp/pdf-studio-validation.pdf -
pdftoppm -scale-to 1200 -png /tmp/pdf-studio-validation.pdf /tmp/pdf-studio-validation
```

Tests reopen exported files using an independent parser, verify page sizes and Unicode metadata, extract Polish and OCR text, decode alpha masks, verify image deduplication, check all four rotation mappings, reject malformed inputs, and exercise transactional undo/redo. The example produces four rotations of the same page for visual review of text, shapes, highlighter blending, strokes and page numbers.

## Defined limits

The current output profile is ordinary PDF 1.7. It is not certified PDF/A, PDF/UA, a press-ready CMYK/ICC workflow, a digital-signature engine, a redaction engine, or a full PDF content editor. Highlighting or drawing an opaque rectangle is **not secure redaction**; it must never be described as removing underlying content. DeviceRGB/DeviceGray are used, with no archival color-profile claims.

The bundled font supports its own glyph repertoire. The simple `pdf-studio-document` generator described here maps Unicode for extraction, but does not shape complex scripts, resolve bidirectional paragraphs, or provide font fallback. The separate original-PDF editor now provides shaped rich text frames through `pdf-studio-pdf`; see [native text editing](pdf-text-editing.md). Unsupported visible glyphs use the font's missing-glyph shape; invisible OCR still preserves the Unicode mapping. A future text-layout adapter can provide shaped glyph runs and per-run fonts without changing document raster processing.

PDF output and prepared images are assembled in memory; browser adapters should impose a memory budget, process preview images separately from export images, and release temporary bitmaps after each stage. Very large documents ultimately need a streaming sink and a source-backed export queue. Image dimensional caps do not guarantee that a specific phone has sufficient memory for the maximum supported page size.

## Browser assembly and project storage

The current browser application uses `web/lib/pdf.js` with PDF-lib for final assembly, alongside the reusable Rust writer described above. This path keeps unedited imported PDF page content as vectors. It honors the intersection of MediaBox and CropBox, their origins, source `/Rotate`, additional studio rotation, and PDF UserUnit when determining physical size. Match-image pages retain their original PDF size independently of the resolution used for preview thumbnails. URI hyperlink rectangles are mapped through the same page transform.

Before embedding, AcroForm widget appearances are flattened on an in-memory source copy. Missing supported widget appearances are regenerated with the bundled font. The original file remains immutable. Other live annotation appearances use the rendered PDF.js path so their visible content is not silently dropped. Pure XFA documents are explicitly rejected on import; internal/named PDF navigation, attachments, digital signatures and interactive form behavior are not carried into the assembled document.

Edited imported PDF pages are rendered again from the original PDF at the selected export resolution before processing; they are not enlarged from the 200-DPI import thumbnail. Raster export downsamples to the image's placed physical dimensions and target DPI, with a 24-megapixel output ceiling and no invented upsampling. Original-image paper computes physical image size before adding the requested margins. Decoder limits do not silently shrink the physical size of large photographs.

Browser redaction is a distinct raster operation. The exporter paints text, ink and highlights, then replaces all covered pixels with fully opaque black, rounding fractional boundaries outward. It reapplies the mask after resizing and uses lossless PNG. A redacted page contributes no original PDF objects, OCR text, text overlays, or source filename label. When one page of an original PDF is redacted, all exported pages from that original are rasterized, preventing an otherwise untouched page's shared resource dictionary from importing hidden objects from the redacted source. Selected-page exports use the full project’s source-redaction set before filtering: omitting the redacted page does not bypass this isolation. Unrelated original sources can still retain their vector content. User-supplied document metadata and visible content on other pages are still retained. The editable `.pdfstudio` project intentionally retains original, unredacted assets; applied redactions belong to the exported PDF or PNG.

OCR words are emitted as individual invisible text runs with horizontal scaling to the recognized bounding box. They are not passed to a wrapping paragraph API. This preserves the visual raster while allowing text extraction/search. Fonts are embedded when text is needed, and Unicode metadata uses PDF-lib's text encoding.

Browser annotation coordinates refer to the processed image. Optional `sizeAxis` (`width` by default) selects the image dimension used by normalized font sizes and stroke widths. An odd quarter-turn swaps this axis, preserving lengths on non-square pages without estimating the cropped image's aspect ratio. Text also has an optional clockwise `rotation` of 0, 90, 180, or 270 degrees. Rotation moves anchors and paths and rotates text's local frame, including multiline advance. Canvas preview and PDF text use the same alphabetic baseline one em below the local anchor; PDF converts the frame to upward-positive coordinates. Redacted raster export uses the same Canvas annotation renderer before burning masks. Version-1 projects without these optional properties retain their default interpretation, and project validation rejects unsupported axes or angles.

`AssetStore` uses immutable IndexedDB records and a 96-MB in-memory LRU cache. Durable blobs can be evicted from RAM; the only copy of a blob is pinned when browser storage is unavailable or a quota write fails. Automatic recovery refuses to record a document whose originals exist only in memory, and verifies that saved source keys still exist before reporting a restored project. Portable project archives preserve original MIME types, assign fresh asset identities on import, validate all required entries before writing, reject duplicate ZIP entries and oversized expansion, and cap metadata at 16 MB and archive content at 512 MB.

`tests/pdf.test.mjs` exercises actual PDF.js import, independently renders native vector rotations/crops, checks flattened form values, URI links, Unicode metadata, embedded raster dimensions, invisible OCR operators, and redaction isolation. It also checks the numeric text matrices and stroke widths of rotated overlays and exact preview/raster-export pixels. `tests/annotations.test.mjs` compares painted quarter-turns with independently rotated pixels, verifies four-turn identity, and validates legacy and transformed project records. `tests/storage.test.mjs` exercises IndexedDB immutability, cache eviction, quota retention, source validation, and portable-project round trips. Run these through `npm test`.
