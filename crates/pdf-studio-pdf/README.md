# pdf-studio-pdf

A reusable, platform-neutral Rust engine for editing an **existing PDF object graph**. This is separate from `pdf-studio-document`, which composes new scanned/image documents, and from `pdf-studio-signing`, which prepares incremental digital-signature revisions.

The engine uses `lopdf 0.47` without native-thread or clock defaults. Its `wasm_js` feature supports `wasm32-unknown-unknown`. Rust 1.88 or later is required. `ttf-parser` reads caller-provided TrueType metrics; there is no network or installed-font dependency.

## Contract

```rust,no_run
use pdf_studio_pdf::{Command, MetadataPatch, OpenOptions, PdfEditor};

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let original = std::fs::read("input.pdf")?;
let mut editor = PdfEditor::open(&original, OpenOptions::default())?;

// Optional. Needed for text outside WinAnsi and used by regenerated appearances.
// Registration itself does not modify or embed anything in the PDF.
editor.set_default_font(&std::fs::read("licensed-font.ttf")?)?;

let before = editor.inspect()?;
let changes = editor.apply(&[
    Command::SetRotation { page: 0, degrees: 90 },
    Command::SetMetadata {
        metadata: MetadataPatch {
            title: Some("Reviewed document".into()),
            ..Default::default()
        },
    },
])?;
for change in changes {
    for warning in change.warnings { eprintln!("{warning}"); }
}
std::fs::write("reviewed.pdf", editor.save()?)?;
# let _ = before;
# Ok(())
# }
```

`apply` commits the complete batch only after every command succeeds. A failed command leaves the document, resource dictionaries, fonts, metadata, and dirty state unchanged. Resource and content mutations use copy-on-write: editing a stream or a resource on one page does not inadvertently change another page sharing that object.

`save` returns **exactly the original bytes** until a mutation commits. An edited save is a full rewrite, preserving unknown dictionaries, original object identities, and unchanged stream contents. Edited output declares at least PDF 1.7 for the generated font/transparency/annotation features; a newer source version is retained. It is not a byte-preserving incremental save. Registering a font or inspecting text does not make the document dirty.

All page indices are **zero based**. Rectangle values are `[left, bottom, right, top]` in the page's **unrotated PDF default user space**. `/UserUnit`, `/Rotate`, the media-box origin, and crop-box origin are reported separately. Hosts must invert their renderer's viewport transform when translating a pointer position; viewport pixels are not valid PDF coordinates.

The public Rust types in `src/model.rs` are also the versioned JSON API. Commands use a `type` discriminant and snake_case property names. Unknown command properties are rejected to catch integration errors.

```json
[
  { "type": "set_rotation", "page": 0, "degrees": 90 },
  { "type": "set_crop_box", "page": 0, "rect": [20, 30, 580, 790] },
  {
    "type": "set_field_value",
    "name": "Customer.Name",
    "value": { "kind": "text", "value": "Łukasz" }
  },
  {
    "type": "add_annotation",
    "page": 0,
    "annotation": {
      "kind": "note",
      "rect": [50, 60, 74, 84],
      "contents": "Please review this paragraph",
      "author": "Reviewer"
    }
  }
]
```

## Implemented operations

| Area | Behavior |
| --- | --- |
| Open and inspect | Memory input, optional password, strict parsing by default, page-tree validation, metadata, page boxes and rotation, native annotations, hierarchical AcroForms, and outlines. |
| Page organization | Rotation, crop/reset, permutation, deletion, blank-page insertion, selected-page merging. Inherited page resources/boxes/rotation are materialized before changing the page tree. |
| Native annotations | Notes, FreeText, ink, lines/arrows, rectangles/ellipses, polygons/polylines, highlight/underline/strikeout/squiggly markup, and safe URI links. New annotations include real appearance streams. |
| Comments | Author, contents, subject, flags, review states, `/IRT` replies and thread deletion. Patches retain unknown vendor keys and existing appearance objects. Replacements retain the indirect identity, flags, popup relationships and thread references. Reply ancestry is checked for cycles; thread deletion handles direct and indirect replies/popups in linear time. |
| Forms | Inspect inherited field properties; fill text, checkbox, radio, and choice values; create text, checkbox and choice widgets; regenerate text/checkbox appearances; preserve editable AcroForms. Choice export values, read-only flags, maximum length and button appearance states are validated. |
| Content objects | Inspect text blocks, image invocations, vector paths, shading paints, and recursively nested Form occurrences. Move, resize, rotate, flip, duplicate, delete, crop, arrange within their owning content stream, or copy/cut to another page in the same PDF. Per-operation capability flags and optimistic fingerprints guard every selected occurrence. |
| Text | Inspect complete `BT`…`ET` text objects, including `TJ` advances and inherited text state. Replace a whole block using an explicitly registered Unicode TrueType font or the Helvetica fallback; preserve unrelated blocks and their inherited state. The existing direct-run WinAnsi API remains available. |
| Images | Insert validated JPEG bytes or decoded RGBA pixels with an alpha soft mask; replace one selected paint occurrence without changing other uses of a shared image, including occurrences inside nested Forms. Existing resource-level JPEG and direct-placement APIs remain available. |
| Appearance | Change path fill/stroke/width, text paint colors and supported object opacity while preserving unrelated graphics state. Selected-object clipping remains attached during later transforms and replacements. |
| Bookmarks | Inspect outlines, append a top-level bookmark/subtree without rebuilding existing items, or explicitly replace the hierarchy. Appending preserves original destinations, actions, styles, collapse states and extension keys. New destinations continue to point to the same page after reordering. |
| Metadata | Patch the document information dictionary while retaining custom information keys. Existing XMP is retained and the mismatch risk is returned as a warning. |

`PdfEditor::add_jpeg` and `replace_jpeg` take byte slices separately from JSON. The Wasm bridge likewise accepts typed arrays and exposes `images`, `imagePlacements`, `addJpeg`, `replaceJpeg`, `merge`, `textRuns`, `inspect`, `apply`, and `save`. Binary buffers are never serialized into JSON integer arrays. Image placement matrices map the image unit square into unrotated page user space. `SetImageTransform` computes a relative transformation at the selected paint operator and isolates it with graphics-state save/restore; `DeleteImage` removes only that paint operator.

`AddBookmark { bookmark }` is the preservation-oriented addition API. It validates the existing outline's parent/sibling links before linking the new item, rejects cycles/shared items and malformed links atomically, and updates the root's visible-item count. It does not convert existing named destinations, remote actions or XYZ views into page-fit destinations. `SetBookmarks` remains an explicit replacement operation.

`ReplaceAnnotation` changes geometry/style while keeping the original annotation identity, `/F` flags (including the default when absent), popup relationship and review state. Omitted reply targets keep the existing parent; explicitly supplied parents cannot refer to the same annotation or a descendant. Use `UpdateAnnotation` to intentionally change flags. Deleting a review thread also removes its replies and popups from the page, including direct dictionaries, without repeatedly scanning the whole page for each reply.

### Occurrence-based object editing

`PdfEditor::objects(page)` returns the ordered paint inventory. Each entry has `id`, `fingerprint`, `kind`, `bounds`, `matrix`, `depth`, `parent_id`, `visible`, `editable`, `capabilities`, and an optional `unsupported_reason`. Text, font size, paint colors, stroke width, opacity and resource name are included where available. A Form appears both as a selectable group and as the parent of its recursively inspected children. Select the group or its descendants, not both.

The identifier names a **paint occurrence**, not a shared PDF resource. IDs are opaque and may change after an edit. A target must contain the exact `id` and `fingerprint` from the current inventory. After editing, use `EditOutcome.object_ids` and a fresh inventory to retain the precise resulting selection; do not identify objects by matching their bounds or text. These IDs survive save/reopen, while stale fingerprints reject edits against changed content/resources.

```rust,no_run
use pdf_studio_pdf::{Command, ObjectEdit, ObjectTarget, OpenOptions, PdfEditor};

# fn main() -> Result<(), Box<dyn std::error::Error>> {
let input = std::fs::read("input.pdf")?;
let mut editor = PdfEditor::open(&input, OpenOptions::default())?;
let objects = editor.objects(0)?;
let targets = objects.iter()
    .filter(|object| object.depth == 0 && object.capabilities.transform)
    .map(|object| ObjectTarget {
        id: object.id.clone(),
        fingerprint: object.fingerprint.clone(),
    })
    .collect::<Vec<_>>();
if !targets.is_empty() {
    let result = editor.apply(&[Command::EditObjects {
        page: 0,
        targets,
        edit: ObjectEdit::Transform { matrix: [1., 0., 0., 1., 24., -12.] },
    }])?;
    let selected_ids = &result[0].object_ids;
    let selected = editor.objects(0)?.into_iter()
        .filter(|object| selected_ids.contains(&object.id))
        .collect::<Vec<_>>();
    std::fs::write("moved.pdf", editor.save()?)?;
    # let _ = selected;
}
# Ok(())
# }
```

The JSON equivalent is a command array containing `{ "type": "edit_objects", "page": 0, "targets": [{ "id": "…", "fingerprint": "…" }], "edit": { … } }`. Supported `edit` payloads are:

| Operation | Payload |
| --- | --- |
| Move/resize/rotate/flip | `{ "type": "transform", "matrix": [a,b,c,d,e,f] }` |
| Atomic alignment/distribution | `{ "type": "transform_each", "transforms": [{ "id": "…", "matrix": [a,b,c,d,e,f] }] }`; exactly one entry per target. |
| Duplicate | `{ "type": "duplicate", "matrix": [a,b,c,d,e,f] }` |
| Delete | `{ "type": "delete" }` |
| Stacking | `{ "type": "arrange", "position": "front" }`; also `back`, `forward`, `backward`. |
| Appearance | `{ "type": "style", "fill": [r,g,b], "stroke": [r,g,b], "stroke_width": 2, "opacity": 0.8 }`; omit unchanged properties. |
| Whole text block | `{ "type": "replace_text", "text": "New text", "size": 18, "color": [0,0,0] }` |
| Clip to a rectangle | `{ "type": "clip", "rect": [left,bottom,right,top] }` |
| Copy/cut to another page | `{ "type": "copy_to_page", "page": 1, "matrix": [a,b,c,d,e,f], "remove_original": false }`; use `true` for cut. |

Matrices are **page-space deltas**, with `x′ = ax + cy + e` and `y′ = bx + dy + f`. They are not replacements for the object's local CTM. For a renderer viewport matrix `V`, convert a displayed delta `D` using `V⁻¹ × D × V`. Font size is the PDF `Tf` value; the text matrix, CTM and `/UserUnit` also affect its physical size. It is not necessarily a point measurement. Selection bounds are conservative axis-aligned envelopes of painted geometry and explicit clipping bounds; original curves and clipping operators remain vector content. Ordinary objects retain their full editing geometry outside CropBox. Unbounded page shading uses the MediaBox/CropBox intersection as its fallback selection extent.

Edits isolate paint while replaying original nonpainting state. Removing or moving a text block therefore retains inherited font/spacing state used by later text without leaving invisible copies of the original strings. Nested edits clone and rebind only the selected Form invocation's resource chain. Form selection bounds use the visible child-paint union when fully inspected, with the original `/BBox` as a conservative fallback for uncertain or unexpanded content. This inspection refinement never tightens the saved clipping box. Existing ancestor Form `/BBox` clips remain in force; moving a child beyond its parent bounds can clip it. App-created object crops travel with the selected content on later moves, resizes and rotations.

Binary occurrence APIs are `add_rgba(page, rect, width, height, rgba)`, `replace_object_rgba(page, target, width, height, rgba)`, and `replace_object_jpeg(page, target, jpeg)`. The Wasm session exposes `objects`, `addRgba`, `replaceObjectRgba`, and `replaceObjectJpeg`; rectangle and target arguments are JSON strings, pixels/JPEGs are typed arrays. RGBA input must contain exactly `width × height × 4` bytes; nonopaque alpha becomes a PDF soft mask. The host decodes PNG or other raster formats before calling the RGBA API.

### Font fidelity

A supplied TrueType program is embedded in full only on first use. The engine creates a CID font with explicit Unicode → CID → glyph mapping, advances from `hmtx`, a CIDToGIDMap and a ToUnicode CMap. Every requested character must exist; missing glyphs fail the operation instead of disappearing. Font embedding restrictions declared by `OS/2.fsType` are honored. Restricted or bitmap-only embedding is rejected.

When a browser session reopens an edited document, an existing PdfStudio font descriptor is reused only after comparing the decoded font-program bytes. Repeated edits therefore do not add another copy of the full font. Separate small CID maps are created for new text objects. The engine does not provide OpenType shaping, bidi layout or font subsetting; hosts needing shaped complex-script text should supply a shaped-run implementation before advertising that capability.

### Resource limits and failure behavior

`OpenOptions` limits input bytes, object count, page count, command count and decompressed stream bytes. The parser bounds eagerly decoded xref/object streams. Content editing applies one cumulative decoded-byte budget across all inspected streams on a page, requires strict content parsing, and refuses to rewrite a scope if an inline image cannot be round-tripped. It does not substitute compressed bytes for failed decompression. Object inspection allows at most 20,000 paints, 24 levels of nested Forms and 1,000 targets per operation. Resource fingerprints memoize shared indirect objects and have a separate bounded work budget. Page/form/outline/reference traversal has cycle/depth guards.

These are workload limits, not a process-memory sandbox. Parsing still allocates its object graph before the post-load object-count check, and cloning a document for an atomic edit needs memory proportional to that graph. Hosts should use a worker and may add independent memory/time/process limits for untrusted documents.

## Explicit limits and preservation policy

This crate is an implemented editing foundation, **not a declaration of complete Acrobat parity**. Capability failures are returned as errors or warnings rather than silently rasterizing a page.

- An edited save invalidates existing digital signatures. By default signed-document mutation is rejected. `allow_invalidate_signatures` is a deliberate host policy choice; signature preparation and incremental signing belong to `pdf-studio-signing`.
- Encrypted inputs can be opened with a supported password. A no-op save preserves the encrypted original. Edited output is unencrypted and requires `allow_decrypted_output`; the crate does not silently remove encryption.
- XFA data synchronization, signature-field value editing, push-button action editing, comb-text layout and rotated-widget appearance regeneration are rejected. Existing XFA and unsupported field objects are retained when unrelated operations are performed.
- The engine does not execute document JavaScript, validation actions, calculations, or external actions. Form calculations/actions are retained, and affected edits report this limitation. Regenerated text appearances honor inherited left/center/right alignment, explicit or automatic font size, text color, widget background/transparency, border color/width and dashed borders. Rich formatting, comb layout, beveled/inset borders and list-box scroll/selection highlighting are not maintained.
- FreeText contents affect their visible appearance. `UpdateAnnotation` intentionally refuses a FreeText-content patch; use `ReplaceAnnotation` to regenerate both contents and appearance together.
- Whole-object replacement supports text whose original geometry can be located safely, including horizontal Identity-H text with usable metrics. Replacement uses the registered font or explicit Helvetica fallback rather than pretending arbitrary existing subset fonts can encode new glyphs. Vertical writing, Type3 text, unsupported encodings/metrics, text clipping and interleaved paint spans are rejected where they prevent safe independent edits. Paragraph reflow, OCR, automatic font matching and glyph-level text-range editing are not provided. The legacy `ReplaceTextRun` API still has its narrower WinAnsi restrictions and can change advances within the original text block.
- Object ordering is confined to each owning content stream. Existing Form groups and their descendants are editable; arbitrary group/ungroup commands and copying objects between unrelated source PDFs are not provided. Fully clipped paint occurrences are noninteractive. Unsupported or malformed content fails with an explicit reason rather than an approximate destructive rewrite.
- Page deletion, annotation removal and image replacement are **not secure redaction**. Orphaned objects, prior data or other references can remain. Use an explicitly destructive redaction pipeline for confidential material.
- Page-label number-tree ranges are removed with a warning after page organization. Tagged reading order is retained but is not reauthored. Outlines whose target page is deleted may retain a reference to that non-visible object.
- Merge copies page objects/resources/annotations, not the source document's catalog features. Source interactive forms/XFA are rejected because merging them requires field-name and calculation-order conflict resolution. Source outlines, named destinations, structure tags, JavaScript, attachment catalogs and other catalog-level features are not imported; a warning accompanies the operation.
- Outline inspection resolves direct page-object destinations. Named or action-specific destinations remain preserved but have `page: null` in the inspection result. `AddBookmark` preserves those entries; `SetBookmarks` deliberately replaces the entire outline tree.
- JPEG insertion/replacement supports 8-bit grayscale/RGB baseline or progressive JPEG. CMYK and lossless JPEG decoding are not provided. Use the RGBA APIs for alpha and host-decoded PNG input. Per-occurrence replacement supports nested images; the existing resource-level `replace_jpeg` API retains its broader replacement semantics. Replacing a masked image with an opaque JPEG does not transfer its original mask.
- This crate does not certify PDF/A, PDF/UA, accessibility, document security policies, or the validity of existing signatures. It preserves unknown objects where possible but does not assert that every document-level conformance claim survives arbitrary editing.

## Validation

`cargo test -p pdf-studio-pdf` checks actual generated and reparsed PDFs, including exact no-op bytes; rollback of a partially executed batch; preservation of unknown catalog objects and original content bytes; inherited boxes/resources/rotation across page-tree changes; shared-stream isolation; Unicode extraction and font-program reuse after reopening; native annotation appearances, flags, popups and comment replies; rejection of cyclic reply ancestry; deletion of a reverse-ordered 1,025-item thread; hierarchical field inheritance and widget values; pruning calculation-order entries when a field loses its last widget; read-only/choice validation; stable bookmark destinations; preservation of rich existing outline dictionaries during append; invalid-outline rollback; merge fidelity; and explicit signature-policy handling. The engine suite contains **63 integration tests**.

The 33 object-specific regressions cover per-occurrence fingerprints and save/reopen selection; simultaneous transforms; text advancement and inherited font state; Unicode replacement; shared/nested Form isolation; RGBA alpha and repeated image resources; duplicate/transform/delete sequences; ordering without duplicate invisible text; clips that travel with content; replacement of cropped content; same-document copy/cut; atomic invalid/stale targets; unsupported clipping and inline images; real Standard 14 widths; inherited fonts across shadowing Form resources; ExtGState font selection; opacity/line-width changes despite intervening graphics-state operators; content-sized Form selection bounds with preserved clipping, uncertain/deep fallbacks and noninteractive empty Forms; live text/line matrices across `q`/`Q`; bounded shading without shrinking off-CropBox objects; and integer-only text rendering mode operands after state replay. Standard-font metric tables are attributed in `assets/standard-fonts-LICENSE.md`.

The `appearance_validation` example creates a deterministic one-page PDF containing original vector text, Unicode AcroForms, FreeText and markup appearances, ink, shapes and an original JPEG. Use this fixture for independent renderer checks:

```sh
cargo run -p pdf-studio-pdf --example appearance_validation -- /tmp/native-editor.pdf /tmp/native-original.pdf
pdftoppm -png -r 120 -singlefile /tmp/native-editor.pdf /tmp/native-editor
```

The optional second output path contains the exact original input, making independent before/after renderer comparison possible. The initial validation run passed all 20 Rust tests and the `wasm32-unknown-unknown` bridge check. Poppler and MuPDF rendered the fixture without diagnostics; an independent pypdf inspection confirmed all four canonical field values, all four interactive widgets, and their appearance dictionaries. The original-text region was pixel-identical in Poppler before and after editing. MuPDF showed only one-channel-level antialias differences; the original text stream bytes were identical in both files. This comparison specifically catches unintended changes to original page content while verifying newly created native appearances separately.

## Primary references

- [ISO 32000-1:2008, published by Adobe](https://opensource.adobe.com/dc-acrobat-sdk-docs/standards/pdfstandards/pdf/PDF32000_2008.pdf): page inheritance (§7.7.3.4), resource dictionaries (§7.8.3), coordinate transformations (§8.3), image/Form XObjects (§8.9–8.10), annotations/appearances (§12.5), interactive forms and inherited fields (§12.7).
- [lopdf Document API](https://docs.rs/lopdf/0.47.0/lopdf/struct.Document.html) and [source](https://docs.rs/crate/lopdf/0.47.0/source/src/document.rs).
- [lopdf bounded load options](https://docs.rs/crate/lopdf/0.47.0/source/src/load_options.rs) and [bounded stream decoding](https://docs.rs/crate/lopdf/0.47.0/source/src/object.rs).
- [ttf-parser](https://docs.rs/ttf-parser/0.25.1/ttf_parser/): font metrics and glyph lookup.

