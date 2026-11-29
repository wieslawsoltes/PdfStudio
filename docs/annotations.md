# Review annotations and comment interchange

Pdf Studio keeps annotations as editable records in normalized processed-image coordinates. The browser preview, PDF appearances, native annotation dictionaries, project files and XFDF adapter all use this record model. Review data is separate from immutable source assets and image-processing recipes.

## Tools and record schema

The supported tools are sticky note, free text, text box, callout, multi-stroke ink, line, arrow, rectangle, ellipse, polygon, polyline, highlight, underline, strikeout, squiggly, stamp and redaction. Stamps use an authored text-and-border appearance. No Adobe product assets or preset artwork are bundled.

Each annotation has a stable string `id`, `kind`, `author`, `subject`, `contents`, ISO-8601 `createdAt` and `modifiedAt`, `status`, `resolved`, `locked`, and ordered `replies`. Status is one of `none`, `accepted`, `rejected`, `cancelled`, or `completed`. A reply has its own stable `id`, `author`, `contents`, timestamps, and `inReplyTo` pointing to the root annotation or an earlier reply. Duplicating an annotation regenerates the entire thread's identities and rewrites the parent references.

Coordinates have a top-left origin and range from zero to one:

| Field | Meaning |
| --- | --- |
| `point` | Text, note or stamp anchor |
| `points` | Rectangle corners, line endpoints, or the primary path |
| `paths` | Optional independent ink strokes; `points` is the first stroke |
| `quads` | Text-markup quadrilaterals in top-left, top-right, bottom-right, bottom-left order |
| `callout` | Two or three leader points, starting at the arrow tip |
| `size`, `width` | Font/icon size and stroke width, relative to `sizeAxis` |
| `sizeAxis` | `width` by default, or `height` after an odd page quarter-turn |
| `rotation` | Clockwise text/note/stamp rotation: 0, 90, 180 or 270 degrees |
| `color`, `fill` | `#rrggbb`; `fill: null` means no fill |
| `opacity` | Zero through one |
| `borderStyle` | `solid`, `dashed`, or `none` |
| `align` | `left`, `center`, or `right` for text |
| `startEnding`, `endEnding` | `none`, `open-arrow`, `closed-arrow`, `circle`, `square`, or `diamond` |

An annotation's `contents` is its review comment. For free-text tools, `text` is the visible page text and may differ from the comment. Full project files preserve both. Geometry edits update all paths, quads and leaders together. Quarter-turns rotate text local axes and switch the sizing axis so an 18-pixel glyph or 2-pixel stroke keeps its physical size when a portrait page becomes landscape.

`web/lib/annotation-model.js` provides validation, normalization, creation, immutable updates, duplication, deletion, reply insertion/editing/removal and resolution changes. `web/lib/annotation-geometry.js` provides derived bounds, shape-aware hit testing, translation, resizing and quarter-turns. `web/lib/annotations.js` re-exports these APIs and provides canvas appearances and redaction masks. Host commands commit the resulting record changes through document history, so selection gestures become one undoable edit.

Existing replies have inline Edit, Save, Cancel and Delete actions in the Comments drawer. Save commits a complete draft once, preserves creation time, thread ancestry and imported provenance, and rejects stale drafts. The reusable Rust `ReplyPatch`/`UpdateReply` and browser `updateReply` contracts are described in [Reply editing and PDF preservation](reply-editing.md).

Locked annotations cannot be moved, resized, deleted or have their body/style changed until unlocked. Replies and review status can still change. Shape hit testing follows paths and outlines; filled shapes include their interiors. Text bounds use the same bundled DejaVu Sans font as the canvas and PDF renderer.

## Editable PDF output and existing annotations

PDF output defaults to **editable annotations**. A separate explicit flatten option draws the same appearance into page content. Native output uses the interoperable PDF annotation subtypes Text, FreeText, Ink, Line, Square, Circle, Polygon, PolyLine, Highlight, Underline, StrikeOut, Squiggly and Stamp. It writes stable names, author, subject, contents, timestamps, colors, alpha, borders, fills, quads, callout leaders, line endings and annotation flags.

Each visible annotation has a vector Form XObject appearance stream. The shared DejaVu Sans font is fully embedded for editable text. Replies use `/IRT` and `/RT /R`; review states use separate Text annotations with `/State` and `/StateModel /Review`. Optional `PdfStudio*` metadata retains app geometry and the separate visible-text/comment values without replacing standard fields. Public XFDF style and path values remain authoritative when another reviewer changes them. Native border width/style, default-appearance font size/text color and rotation also take precedence over optional app metadata; borderless text exports a zero-width native border.

When importing a PDF, supported annotations become review records. Their source references are tracked. Pdf Studio removes only those managed appearances from an in-memory rendering/export copy, so editing or deleting an imported annotation does not leave the old appearance underneath it. The original asset is unchanged. An unedited vector page remains vector on export when its remaining source features support that path.

Unsupported annotations remain in the source. Custom stamp artwork is retained instead of replacing its appearance with a text approximation. Existing rich-text font runs, embedded files, action scripts, audio/video annotations, digital-signature validity, and arbitrary custom appearances are not editable in this review model. FreeText geometry and contents are supported, but appearance reconstruction uses the bundled font rather than reproducing every external font/style run. Original source features that require rendering may use the documented PDF raster fallback. URI links and form handling are covered separately in [the PDF engine notes](pdf-engine.md).

PDF.js integration tests reopen native output independently, inspect annotation types, appearance availability, Unicode comment contents, replies, review state and source-removal behavior. Pixel tests check quarter-turn appearance preservation, including note icons and rotated text.

## Secure redaction

Redaction is an opaque pixel operation at PDF export. It is never emitted merely as a black rectangle or an editable Redact annotation in the final PDF. A redacted source and all other pages sharing that source take the isolated raster path; source PDF streams/resources, OCR, editable comments and native appearances are excluded. All visible overlays are painted before the redaction masks are burned, and the final raster is lossless. Masks round outward to full pixels and ignore a redaction record's opacity/hidden flag.

XFDF may carry **redaction proposals** as editable review records. Importing such a proposal does not modify an original file. Export the PDF to apply the secure raster operation. XFDF is comment/geometry interchange and can contain full comment text; it is not itself a redacted PDF.

## XFDF API and coordinate contract

`web/lib/xfdf.js` exports:

```js
const layouts = xfdfPageGeometries(document);
const xml = exportXfdf(document, {
  filename: 'reviewed.pdf',
  // Optional: pageGeometries: layouts,
});
const imported = importXfdf(xml, document);
// { pages: [{ pageIndex, annotations }], warnings: [] }
const candidate = mergeXfdf(document, imported);
// Commit candidate through one history action only after this returns.
```

Browser parsing uses the native `DOMParser`. Tests or non-browser hosts can inject `{ DOMParser }` from a standards-compatible parser. The pinned XML parser in this repository is a development dependency; it is not shipped in the browser bundle.

Default page geometries use the **same current export layout** as PDF assembly: unbudgeted logical processed dimensions, selected paper/orientation, physical source PDF dimensions or image DPI, margins and contained-image fit. Raster memory budgets do not change physical geometry. An explicit override is an array, one entry per page:

```js
{
  left: 36, bottom: 72, width: 540, height: 648,
  pageWidth: 612, pageHeight: 792,
}
```

All six values are PDF points. `left`, `bottom`, `width` and `height` describe the placed processed image, measured from the PDF page's bottom-left. Annotation coordinates in XML are absolute PDF coordinates, not normalized image coordinates.

An optional namespaced extension preserves exact normalized anchors/boxes when importing an XFDF back into the same project and the public rectangle has not changed. Standard paths, quads, colors, widths and text remain authoritative. For external XFDF applied to an unedited imported PDF, the stored PDF.js viewport transform handles the source CropBox offset and built-in rotation. A caller supplying `pageGeometries` explicitly chooses mapping through those export placements. This supports both merging comments into the current image project and importing comments into a newly opened exported PDF without shifting them by its margins.

Merge replaces an annotation with the same identity, appends new identities to their declared page, preserves imported source references, supports incremental reply-only files, and validates the complete candidate before returning it. Thread parents must exist, cycles are rejected, and cross-page replies are rejected. Locked root geometry cannot be replaced by import, although incremental replies and status changes are permitted.

The parser rejects DTD/entity declarations, malformed XML, unsupported root namespaces, non-finite coordinates, invalid page indices, duplicate incoming identities, broken threads and data beyond the 16 MiB/20,000-record bounds. Linked PDF filenames are retained as informational metadata only; no external URL, file, entity, script or attachment is fetched.

## Reusable Rust review API

`pdf-studio-document::review` provides the complete portable review record contract independently of FerroUI, browser APIs, file storage and network services. `ReviewAnnotation` serializes to the browser record shape: style and geometry fields are flattened into the same JSON object, with camel-case field names and kebab-case tool values. `ReviewLayer` is a versioned sidecar containing pages with stable IDs and their review records. It can be attached to another document model without replacing the existing `Document`/`Annotation` serialization.

The public types include `ReviewKind`, `ReviewGeometry`, `ReviewStyle`, `ReviewReply`, `ReviewStatus`, validated `ReviewId`, `ReviewColor` and `ReviewTimestamp`, page dimensions, bounds, text layouts and explicit line-ending/border/alignment enums. Call `validate()` after deserializing untrusted JSON. Validation bounds record/path counts, coordinates, colors, scalar properties, RFC-3339 calendar dates, convex text quads, reply ancestry, and document-wide identity uniqueness. Multi-stroke ink requires the primary `points` array to equal `paths[0]`.

`ReviewAnnotation` supports translation, affine resizing, page quarter-turns, bounds, shape hit testing, text layout, reply insertion/editing/removal, resolution and duplication with host-supplied fresh identities. `ReviewLayer::apply` accepts serializable `ReviewCommand` operations and applies an entire batch to a detached candidate before validation and commit. Its commands cover create/update, remove, move, resize, page rotation, replies, resolution, review status, locking, duplication and stacking order. `ReplyPatch` and `ReviewCommand::UpdateReply` edit reply author/contents while preserving identity, creation time, parent links and opaque imported provenance. `ReviewEditor` adds bounded undo/redo; rejected operations, no-op reply edits and no-op translations do not consume history.

```rust
use pdf_studio_document::review::*;

fn review_example() -> ReviewResult<ReviewEditor> {
    let at = ReviewTimestamp::new("2026-11-28T12:00:00Z")?;
    let page = ReviewId::new("page:one")?;
    let annotation_id = ReviewId::new("note:one")?;
    let mut annotation = ReviewAnnotation::new(
        annotation_id.clone(),
        ReviewKind::Note,
        ReviewGeometry {
            point: Some([0.2, 0.3]),
            ..Default::default()
        },
        at.clone(),
    )?;
    annotation.author = "Reviewer".into();
    annotation.contents = "Check this dimension".into();

    let mut editor = ReviewEditor::new(ReviewLayer::new([page.clone()])?, 100)?;
    editor.execute(
        ReviewCommand::Upsert { page_id: page, annotation: Box::new(annotation) },
        at.clone(),
    )?;
    editor.execute(
        ReviewCommand::Reply {
            id: annotation_id.clone(),
            reply: ReviewReply::new(
                ReviewId::new("reply:one")?,
                annotation_id,
                "Verified against the source drawing",
                at.clone(),
            ),
        },
        at,
    )?;
    Ok(editor)
}
```

The core takes timestamps and fresh IDs from the host, making operations deterministic and testable. `ReviewTextMetrics` lets native integrations supply their own shaping/font advances. `DejaVuReviewMetrics` uses deterministic glyph advances from the bundled font and matches the legacy Rust exporter; it does not claim complex-script shaping. Width/height arguments may be pixels or PDF points as long as hit-test tolerances use the same unit.

Full native editable PDF appearances and XFDF encoding are currently implemented in the browser adapter described above. The reusable Rust sidecar retains every review field without silently feeding unsupported records into the older image-PDF exporter. `ReviewAnnotation::to_legacy_overlays` provides a checked, explicit flattened conversion for supported plain text, solid rectangles, axis-aligned highlights, multi-stroke ink, plain lines/polylines, underline and strikeout. It requires the processed image's actual physical placement dimensions. Unsupported appearance properties return `ReviewError::UnsupportedFlattening`; redaction always returns this error because it requires the isolated raster path. Comment bodies/thread state remain in the sidecar and are intentionally not encoded by this flattened bridge.

The browser-generated `tests/fixtures/review-records.json` inside the document crate is shared by Rust and JavaScript tests. It covers all 17 tool kinds, Unicode metadata, multiple strokes and nested replies. Rust tests exercise the same record contract, strict validation, atomic failure behavior, locking, duplication, thread deletion, rotation/physical-size invariants, shape hit testing, undo/redo and a converted PDF reopened by an independent parser. The crate is checked for both the native and `wasm32-unknown-unknown` targets.

## Primary references

- [PDF Association: ISO 32000-2 annotation clauses and corrections](https://pdf-issues.pdfa.org/32000-2-2020/clause12.html), including appearance requirements and review-state replies.
- [Adobe Acrobat SDK: JavaScript annotation API](https://opensource.adobe.com/dc-acrobat-sdk-docs/library/jsapiref/JS_API_AcroJS.html), for interoperable annotation properties, kinds, default PDF coordinates and comment threading.
- [Adobe Acrobat SDK: annotation plug-in guide](https://opensource.adobe.com/dc-acrobat-sdk-docs/library/plugin/Plugins_Annotations.html).
- [PDF Association: ISO 19444 XFDF](https://pdfa.org/resource/iso-19444-xfdf/), the XML interchange standard for forms and annotation data.
- [PDF.js API](https://mozilla.github.io/pdf.js/api/draft/module-pdfjsLib.html) and the installed PDF.js implementation, used for independent parsing and source coordinate transforms.
- [pdf-lib API](https://pdf-lib.js.org/docs/api/), used for native dictionaries, fonts, page content and appearance streams.
