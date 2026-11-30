# pdf-studio-pdf

A reusable, platform-neutral Rust engine for editing an **existing PDF object graph**. This is separate from `pdf-studio-document`, which composes new scanned/image documents, and from `pdf-studio-signing`, which prepares incremental digital-signature revisions.

The engine uses a pinned, MIT-licensed [local `lopdf 0.47` fork](../../vendor/lopdf/PDF-STUDIO-PATCHES.md) with shared stream storage, without native-thread or clock defaults. Its `wasm_js` feature supports `wasm32-unknown-unknown`. Rust 1.88 or later is required. `ttf-parser` reads TrueType metrics, Rustybuzz shapes OpenType glyphs, and Unicode bidi/line-breaking algorithms lay out explicit rich text frames. The engine has no network or installed-font dependency.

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

`save` returns **exactly the current source bytes** until a mutation commits. A dirty nonmutating save is a full rewrite, preserving reachable unknown dictionaries, original object identities, and unchanged stream contents. Unreachable objects are pruned on the output clone, leaving the live editor and its font cache intact. Edited output declares at least PDF 1.7 for the generated font/transparency/annotation features; a newer source version is retained. Registering a font or inspecting text does not make the document dirty.

For repeated editing, `save_checkpoint(&mut self)` serializes and rebases the same
editor on its committed output. Subsequent inspection and commands reuse that parsed
graph, validated page index, and registered font data. The checkpoint preserves live
object identities and reconciles pruned font resources before continuing. `save()`
retains its existing nonmutating contract. Ordinary page-local edits reuse the index;
structural page commands rebuild it before subsequent commands run. The browser bridge
exposes this as `PdfEditorSession.saveCheckpoint()`. See the repository's
[performance guide](../../docs/pdf-performance-incremental.md) for measurements and lifetime rules.

For an owned input buffer, `open_owned(Vec<u8>, options)` retains validated stream
ranges of that allocation. Transactional graph clones share immutable image,
font, attachment, and content bytes; mutable access detaches only the affected
stream. The logical graph is still cloned for atomicity.

`save_checkpoint_delta(&mut self)` returns `CheckpointDelta { kind, base_length,
bytes, length, changed_objects }`. `Append` contains only a suffix, `Replace`
contains a complete PDF, and `Unchanged` contains no bytes. The caller must
validate `base_length` against its immutable current source before composing
`prefix + bytes`; `length` is the complete resulting size. This rebases the live
editor without reparsing. Both `save()` and legacy `save_checkpoint()` continue
to return complete PDFs.

Append chains are bounded to 64 xref sections and an accumulated append budget
of `clamp(compact_length / 4, 256 KiB, 16 MiB)`, based on the most recent complete
checkpoint (the imported size until the first compaction). The configured
input-byte limit also bounds delta-checkpoint output; legacy complete-save APIs
retain their prior output behavior.
Deletion, explicit clearing, sanitization, removed object identities, protected
or repaired inputs, and other unsupported cases use a clean rewrite. Ordinary
nonempty replacements may retain prior working bytes until compaction.
`save_compacted()` returns a complete PDF without changing the working source.
Dirty or multi-section inputs are rewritten as one reachable revision; an
unchanged single-section source returns its exact original bytes without
pruning. Existing signature and modification-permission checks still apply.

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
| Page organization | Rotation, crop/reset, permutation, deletion, blank-page insertion, extraction and duplication through `SelectPages`, and selected-page merging. Inherited page resources/boxes/rotation are materialized. AcroForms, named destinations, outlines, labels, attachment names and supported optional-content catalogs are reconciled. |
| Native annotations | Notes, FreeText, ink, lines/arrows, rectangles/ellipses, polygons/polylines, highlight/underline/strikeout/squiggly markup, and safe URI links. New annotations include real appearance streams. |
| Comments | Author, contents, subject, flags, review states, `/IRT` replies and thread deletion. Patches retain unknown vendor keys and existing appearance objects. Replacements retain the indirect identity, flags, popup relationships and thread references. Reply ancestry is checked for cycles; thread deletion handles direct and indirect replies/popups in linear time. |
| Forms | Inspect inherited field properties; fill text, checkbox, radio, and choice values; create text, checkbox and choice widgets; regenerate text/checkbox appearances; preserve editable AcroForms. Choice export values, read-only flags, maximum length and button appearance states are validated. |
| Content objects | Inspect text blocks, image invocations, vector paths, shading paints, and nested Form occurrences. Transform, duplicate, delete, crop, arrange, group/ungroup, and copy/cut across pages. Portable export/import transfers selected paint and resource graphs between unrelated documents. Capability flags and fingerprints guard each occurrence. |
| Text | Decode source character maps, horizontal and vertical metrics, `TJ` advances and inherited text state. Replace blocks or add/reflow explicit frames with styled runs, Unicode shaping, bidi, wrapping, alignment, spacing and decorations. Embedded font identities survive reopen and portable copy. The direct-run WinAnsi API remains available. |
| Images | Insert validated JPEG bytes or decoded RGBA pixels with an alpha soft mask; replace one selected occurrence, including nested images, without changing shared uses. Promote supported raw inline images to editable XObjects without changing their samples or transforms. |
| Vector paths | Inspect page-space move/line/cubic/close nodes, including normalized rectangles and shorthand curves. Replace validated geometry while retaining the selected occurrence's graphics state and owned clipping. |
| Layers | Preserve copied OCG/OCMD graphs and default layer state, hierarchy, radio groups, locked groups and scoped usage applications. Page duplicates reuse original layer identities. Unsupported alternative configuration composition fails explicitly. |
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
| Rich frame reflow | `{ "type": "replace_text_frame", "frame": { "rect": [l,b,r,t], "runs": [{ "text": "Paragraph", "size": 18 }] }, "matrix": [a,b,c,d,e,f] }`; omitted matrix is identity. |
| Clip to a rectangle | `{ "type": "clip", "rect": [left,bottom,right,top] }` |
| Copy/cut to another page | `{ "type": "copy_to_page", "page": 1, "matrix": [a,b,c,d,e,f], "remove_original": false }`; use `true` for cut. |
| Group / ungroup | `{ "type": "group" }` / `{ "type": "ungroup" }` |
| Replace path nodes | `{ "type": "replace_path", "path": { "segments": […], "paint": "fill_stroke" } }` |
| Promote inline image | `{ "type": "promote_inline_image" }` |

Matrices are **page-space deltas**, with `x′ = ax + cy + e` and `y′ = bx + dy + f`. They are not replacements for the object's local CTM. For a renderer viewport matrix `V`, convert a displayed delta `D` using `V⁻¹ × D × V`. Font size is the PDF `Tf` value; the text matrix, CTM and `/UserUnit` also affect its physical size. It is not necessarily a point measurement. Selection bounds are conservative axis-aligned envelopes of painted geometry and explicit clipping bounds; original curves and clipping operators remain vector content. Ordinary objects retain their full editing geometry outside CropBox. Unbounded page shading uses the MediaBox/CropBox intersection as its fallback selection extent.

Edits isolate paint while replaying original nonpainting state. Removing or moving a text block therefore retains inherited font/spacing state used by later text without leaving invisible copies of the original strings. Nested edits clone and rebind only the selected Form invocation's resource chain. Form selection bounds use the visible child-paint union when fully inspected, with the original `/BBox` as a conservative fallback for uncertain or unexpanded content. This inspection refinement never tightens the saved clipping box. Existing ancestor Form `/BBox` clips remain in force; moving a child beyond its parent bounds can clip it. App-created object crops travel with the selected content on later moves, resizes and rotations.

Binary occurrence APIs are `add_rgba(page, rect, width, height, rgba)`, `replace_object_rgba(page, target, width, height, rgba)`, and `replace_object_jpeg(page, target, jpeg)`. The Wasm session exposes `objects`, `addRgba`, `replaceObjectRgba`, and `replaceObjectJpeg`; rectangle and target arguments are JSON strings, pixels/JPEGs are typed arrays. RGBA input must contain exactly `width × height × 4` bytes; nonopaque alpha becomes a PDF soft mask. The host decodes PNG or other raster formats before calling the RGBA API.

`PageObject.path` exposes segments `{ "type": "move"|"line", "to": [x,y] }`, `{ "type": "cubic", "control1": [x,y], "control2": [x,y], "to": [x,y] }`, and `{ "type": "close" }`. Coordinates are page space. `paint` accepts `stroke`, `fill`, `fill_even_odd`, `fill_stroke` and `fill_stroke_even_odd`. Replacement validates ordering, finite coordinates and the 10,000-segment limit before rewriting only the selected path construction and paint operators.

Grouping creates a real Form. For objects in one owning stream the new group occupies the frontmost selected stack position; intervening unrelated objects retain their relative order. Grouping across owners uses page-front placement and reports that change. Ungrouping expands direct paints, renames colliding resource names, and retains the Form matrix and bounding-box clip. Transparency-group, optional-content Form and reference-XObject semantics are not flattened.

Color-space bindings retain their original names, including reserved `DefaultGray`, `DefaultRGB` and `DefaultCMYK`. Per-occurrence Form resources materialize inherited defaults before comparison or copying. Identical, inherited and device-identity defaults remain compatible with ungroup; incompatible explicit defaults or named bindings keep their Form boundary and return a specific capability reason before mutation. This prevents device operators, images and shading paints from changing color when resources move between scopes.

`export_objects(page, targets)` returns a self-contained one-page clipboard PDF without modifying the source. `import_objects(page, bytes, matrix)` imports its native resource graph and returns exact selected wrapper IDs. The payload retains original source-page coordinates; the import matrix is a delta from that basis. Imported Forms contain editable descendants. The graph copier remaps indirect references, retains images/fonts/soft masks/OCMD expressions, and rejects closures reaching page catalogs, actions or attachments. Font programs and registered CMaps become independently reusable after import.

Layer transfer materializes the copied source groups' default `ON`/`OFF` state and filters `Order`, `RBGroups`, `Locked` and `AS` to those groups. Usage applications that implicitly covered every original group receive explicit scopes before combining documents. Source/destination alternate `Configs`, incompatible configuration intents, and unresolved `BaseState Unchanged` are rejected rather than guessing a viewer's prior state. Inspection's `visible` flag describes clipping visibility; it does not evaluate a viewer's interactive layer toggles.

### Font fidelity

A supplied TrueType program is embedded in full only on first use. The engine creates a CID font with explicit Unicode → CID → glyph mapping, advances from `hmtx`, a CIDToGIDMap and a ToUnicode CMap. Every requested character must exist; missing glyphs fail the operation instead of disappearing. Font embedding restrictions declared by `OS/2.fsType` are honored. Restricted or bitmap-only embedding is rejected.

When an edited document reopens, an existing PdfStudio font descriptor is reused only after comparing the decoded font-program bytes. Separate CID maps can be created for new text objects while reusing the font program. Rich frames use OpenType shaping and Unicode bidi/line wrapping; their saved font keys identify actual embedded bytes, so renamed resources and imported object numbers do not change the chosen face. Full font programs are embedded, without subsetting.

`register_font`, `fonts` and `layout_text_frame` expose named font registration, reusable font inventory and read-only layout. `register_cmap` and `required_cmaps` support bounded Adobe text CMaps and PDF.js packed `.bcmap` resources, including inherited maps and CID collection Unicode fallbacks. Source vertical text uses `W2`/`DW2` origins and advances. See [Native PDF text editing](../../docs/pdf-text-editing.md) for rich-frame JSON, portable font resolution, writing modes and exact limits.

### Resource limits and failure behavior

`OpenOptions` limits input bytes, object count, page count, command count and decompressed stream bytes. The input-byte limit also caps cumulative accepted original/merge/clipboard PDF bytes per editor; the budget is checked before parsing another source or cloning the transaction and advances only on success. Nonmutating `save()` does not reset it; successful `save_checkpoint()` and `save_checkpoint_delta()` rebase it to the committed source length. The parser bounds eagerly decoded xref/object streams. Content editing applies one cumulative decoded-byte budget across all inspected streams on a page, requires strict content parsing, and refuses to rewrite a scope if an inline image cannot be round-tripped. It does not substitute compressed bytes for failed decompression. Object inspection allows at most 20,000 paints, 24 levels of nested Forms and 1,000 targets per operation. Resource fingerprints memoize shared indirect objects and have a separate bounded work budget. Page/form/outline/reference traversal has cycle/depth guards.

These are workload limits, not a process-memory sandbox. Parsing still allocates its object graph before the post-load object-count check, and cloning a document for an atomic edit needs memory proportional to that graph. Hosts should use a worker and may add independent memory/time/process limits for untrusted documents.

## Explicit limits and preservation policy

This crate is an implemented editing foundation, **not a declaration of complete Acrobat parity**. Capability failures are returned as errors or warnings rather than silently rasterizing a page.

- An edited save invalidates existing digital signatures. By default signed-document mutation is rejected. `allow_invalidate_signatures` is a deliberate host policy choice; signature preparation and incremental signing belong to `pdf-studio-signing`.
- Encrypted inputs can be opened with a supported password. A no-op save preserves the encrypted original. Edited output is unencrypted and requires `allow_decrypted_output`; the crate does not silently remove encryption.
- XFA data synchronization, signature-field value editing, push-button action editing, comb-text layout and rotated-widget appearance regeneration are rejected. Existing XFA and unsupported field objects are retained when unrelated operations are performed.
- The engine does not execute document JavaScript, validation actions, calculations, or external actions. Form calculations/actions are retained, and affected edits report this limitation. Regenerated text appearances honor inherited left/center/right alignment, explicit or automatic font size, text color, widget background/transparency, border color/width and dashed borders. Rich formatting, comb layout, beveled/inset borders and list-box scroll/selection highlighting are not maintained.
- FreeText contents affect their visible appearance. `UpdateAnnotation` intentionally refuses a FreeText-content patch; use `ReplaceAnnotation` to regenerate both contents and appearance together.
- Text replacement requires safely located source geometry and an actual encodable output font. Rich frames reflow their explicit logical runs; arbitrary paragraph threads, tables or linked frames are not inferred from unrelated paints. TrueType shaping, bidi and upright vertical columns are supported; automatic sideways orientation within vertical writing is not inferred. Type3, unsupported encodings/metrics, text clipping and interleaved paint spans fail where they prevent safe independent edits. The legacy `ReplaceTextRun` API keeps its narrower WinAnsi restrictions.
- Ordering is confined to each owning content stream. Group/ungroup and portable copy respect per-operation capability flags. Form transparency groups, Form `/OC` and `/Ref` are not ungrouped. Filtered or ambiguously parsed inline images are not rewritten; supported unfiltered inline images can be promoted losslessly. Fully clipped paints are noninteractive.
- Page deletion, annotation removal and image replacement are **not secure redaction**. Output pruning removes unreachable graph objects but shared resources, prior source files or history can retain the data. Use an explicitly destructive redaction pipeline for confidential material.
- Page labels and supported destination/action references are updated during page organization. Tagged reading order is retained but is not reauthored, and combined accessibility order requires review.
- Merge reconciles supported AcroForms, field/resource name conflicts, named destinations, outlines, attachment/name trees, page labels and default optional-content state. XFA assembly remains rejected because its packet hierarchy needs synchronization. Catalog extension conflicts and imported tags can require review; preserved scripts/actions are never executed by the engine.
- Outline inspection resolves direct page-object destinations. Named or action-specific destinations remain preserved but have `page: null` in the inspection result. `AddBookmark` preserves those entries; `SetBookmarks` deliberately replaces the entire outline tree.
- JPEG insertion/replacement supports 8-bit grayscale/RGB baseline or progressive JPEG. CMYK and lossless JPEG decoding are not provided. Use the RGBA APIs for alpha and host-decoded PNG input. Per-occurrence replacement supports nested images; the existing resource-level `replace_jpeg` API retains its broader replacement semantics. Replacing a masked image with an opaque JPEG does not transfer its original mask.
- This crate does not certify PDF/A, PDF/UA, accessibility, document security policies, or the validity of existing signatures. It preserves unknown objects where possible but does not assert that every document-level conformance claim survives arbitrary editing.

## Validation

`cargo test -p pdf-studio-pdf` checks actual generated and reparsed PDFs, including exact no-op bytes; rollback of a partially executed batch; preservation of reachable unknown catalog objects and original content bytes; inherited boxes/resources/rotation across page-tree changes; shared-stream isolation; Unicode extraction and font-program reuse after reopening; native annotation appearances, flags, popups and comment replies; rejection of cyclic reply ancestry; deletion of a reverse-ordered 1,025-item thread; hierarchical field inheritance and widget values; pruning calculation-order entries when a field loses its last widget; read-only/choice validation; stable bookmark destinations; preservation of rich existing outline dictionaries during append; invalid-outline rollback; merge fidelity; and explicit signature-policy handling.

Object regressions cover per-occurrence fingerprints and save/reopen selection; simultaneous transforms; text advancement and inherited font state; Unicode replacement; shared/nested Form isolation; RGBA alpha; duplicate/transform/delete sequences; ordering without ghost text; traveling clips; grouped stacking and ungroup resource collisions; editable Bézier nodes; raw inline promotion; portable resource copying and active-graph rejection; transformed rich-frame reflow after reopen/import; and source vertical `W2` arrays/ranges with leading `TJ` adjustments. Layer tests verify OCMD expression remapping, default visibility, both documents' usage scopes, duplicate identity, unsupported configuration rollback and cumulative source limits. Standard-font metrics are attributed in `assets/standard-fonts-LICENSE.md`; packed CMap fixtures retain PDF.js/Adobe notices.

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

