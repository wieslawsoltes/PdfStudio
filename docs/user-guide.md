# Using Pdf Studio

## Create a document

Choose **Import images or PDF**, drag files onto the workspace, paste an image, or choose **Use camera**. A normal import never overwrites the source file. Pages appear in the left page pane, and the selected page appears in the center. **Blank page** creates a white page for text, ink, or other annotations. **New** starts another document; the operation can be undone during the current session.

The browser file picker provides access to files and the photo gallery. On phones, its available sources may include the camera. Supported image types follow the browser's decoders; JPEG, PNG, and WebP are portable choices. PDFs are previewed using PDF.js while their original bytes are kept for vector-preserving assembly.

## Capture with a camera

Choose **Use camera**, grant camera access when the browser asks, and position the entire page in view. **Switch camera** changes between front and rear cameras where available. **Capture page** adds a page while leaving the camera open for the next capture. **Done** closes the stream and returns to review. The camera also stops when the application goes into the background.

Use a contrasting, uncluttered background and even lighting. Keep text in focus and avoid reflections. Processing can correct perspective and uneven illumination; it cannot reconstruct text clipped out of the photograph or completely obscured by glare.

## Correct geometry

Choose **Find edges** to run detection. The confidence readout is a heuristic score, not a calibrated probability. Review all four corners, especially on low-contrast, borderless, or cluttered scenes. If detection is uncertain, manual handles remain available.

Drag the handles to the page corners. A magnifier assists placement. Arrow keys nudge the active corner, Shift increases the step, Space advances to the next corner, and Enter applies the crop. Crossed or degenerate quadrilaterals are rejected.

Choose the known **Perspective aspect** for A4 or Letter paper. Without a known paper ratio or calibrated camera, four corners do not determine physical proportions uniquely; **Estimate** uses photographed edge lengths. **Apply crop** rectifies the quadrilateral. **Cancel** preserves the previous recipe. A crop can be revisited because the original remains available.

Use **Auto straighten text** for residual skew or adjust fine rotation manually. **Rotate** performs a quarter-turn. Manual lens correction is available in advanced controls; its range is constrained to avoid folding the image.

Lens correction changes the coordinate system used by crop handles and edge detection. Changing lens settings clears an existing crop so you can review its corners on the corrected image.

Finish crop, perspective aspect, fine rotation, and lens correction before adding annotations. Once overlays are present, changes to these geometric settings are blocked to keep their positions and redaction coverage aligned. **Remove annotations** allows geometry changes; undo can restore earlier states. Quarter-turn rotation remains available and rotates text, ink, and redactions with the page while preserving their font and stroke proportions.

## Improve image quality

| Preset | Use |
| --- | --- |
| Original | Retain source colors and tonal values. |
| Document | Normalize levels for a clean scan. |
| Photo | Preserve a color photograph. |
| Grayscale | Remove color while retaining continuous tones. |
| Black and white | Apply a local adaptive threshold for text-heavy pages. |

Adjust brightness, contrast, saturation, illumination correction, denoise, sharpening, and fine rotation. Advanced controls add exposure, gamma, temperature, tint, highlights, shadows, and radial correction. Pale rules, pencil marks, and faint colored text can disappear in black-and-white mode; use grayscale or color when those details matter.

**Compare** shows the original. **Reset** restores the image recipe and quarter-turn rotation. On pages with annotations, it retains crop, fine rotation, and lens settings so overlays stay aligned; remove annotations first for a complete geometry reset. **Apply settings** copies adjustments to a multi-selection, or to all pages when only one is selected. Crop corners remain individual to each page.

## Organize and annotate

Checkboxes support batch actions. Use **Move up/down**, **Duplicate**, **Rotate**, and **Delete** to assemble the order. Undo and redo retain source references rather than copying large photographs.

Choose text, ink, rectangle, or highlight tools and place them on the page. Text uses the current text, size, and color settings. Annotations remain editable as project operations and are flattened into exported PDF content. **Remove annotations** is undoable.

Redaction creates an opaque pixel mask in exported content. Redacted pages are regenerated as images; old PDF streams and OCR are omitted. The project retains its original source and reversible recipe. Share the final PDF, rather than the `.pdfstudio` archive, when the original must not be included.

## Recognize text

Choose an OCR language and **Recognize text**. Language data is downloaded on first use. Recognition runs locally in Tesseract's worker. Review the result in the inspector; accuracy depends on focus, resolution, script, and layout.

Small captures are enlarged by up to two times within the recognition pipeline to improve small lettering, without changing the source image or exported pixels. Stylized headings and decorative text can still be missed.

Export includes an invisible searchable text layer. Changing image geometry or processing invalidates earlier recognition. Redacted pages omit OCR. This is recognized text, not a reconstruction of the original document's editable paragraphs, fonts, or layout.

## Export

Choose paper, orientation, margins, resolution, and encoding. JPEG suits color scans and photographs; PNG preserves line art without lossy compression. Black-and-white scans use lossless encoding. Increasing DPI cannot create detail missing from the source.

Set the title, optional author/subject, watermark, and page numbering. **Export PDF** writes the document; **Export selected** writes the selection; **Export PNG** writes the current processed page with annotations.

Unmodified imported PDF content is retained as vectors. Edited or redacted pages are rendered from the original PDF at the requested resolution within memory limits. Form appearances are flattened for creation/export workflows; the app does not provide an interactive form editor.

## Save and recover

**Save project** produces a `.pdfstudio` archive containing sources, page order, recipes, annotations, and OCR. **Open project** restores it. Imported sources receive fresh immutable identities so they cannot replace another project's originals.

Automatic recovery uses IndexedDB. Browser quotas, private browsing, or clearing site data can affect it. The app reports storage failures; a downloaded project remains the portable copy.

## Feature boundaries

- Primary delivery is the browser application. The Rust engines compile natively; desktop/mobile installers and native scanner drivers are not included.
- Perspective correction assumes a planar page. The imaging crate has manual curved-surface mesh remapping, but automatic 3D book reconstruction is not exposed by the editor.
- Creation and page assembly are supported; arbitrary replacement of existing PDF text objects is not.
- OCR is optional and can contain errors. The PDF font covers common Latin, Greek, and Cyrillic text; the Rust writer does not provide complex-script shaping.
- Output is ordinary PDF. PDF/A/PDF/UA certification, encryption, digital signatures, certificate management, and prepress color management are not implemented.
- JPEG/PNG/WebP and other browser-supported images are accepted. Unsupported HEIC/TIFF/RAW codecs report an error rather than creating a damaged page.
- Analysis, preview, and full-resolution processing use bounded image dimensions to respect browser memory. Project originals remain retained.
