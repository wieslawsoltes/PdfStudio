# Editing original PDF objects

**Edit PDF → Select objects** edits existing page content through the reusable
`pdf-studio-pdf` engine. The selection represents a particular paint occurrence:
two placements of one image or Form resource are distinct objects. Text, images,
vector paths, and supported Form groups retain their native PDF representation.
The canvas preview is not used as the saved content.

## Workspace workflow

Open an existing PDF, choose **Edit PDF**, and activate **Select objects**. Click
or tap an object on the page, drag its body to move it, or use its resize handles.
The object list provides access to overlapping content and nested Form children.
Ctrl/Cmd-click or **Select multiple** extends the selection. Selecting a Form
replaces selected descendants; selecting a child replaces its selected ancestor.
**Select all** chooses the highest eligible objects in each hierarchy.

Desktop keeps the contextual drawer beside the page. On a phone, activating
selection closes the sheet to expose the page; **Object properties** reopens the
selected object's controls. The drawer uses the existing native scrolling owner,
aligned icon buttons, and collapsible sections. The object list is paged in
groups of 128 so a complex page does not create an unbounded control tree.

| Section | Operations |
| --- | --- |
| Selection | Precise painted hits, hover, overlap cycling, filters, directional marquee algebra, similarity, inversion, group isolation, select all, duplicate, delete |
| Position and size | Displayed X/Y/width/height, aspect lock, direct resize, quarter-turn and arbitrary rotation, horizontal/vertical flip |
| Text and paragraph | Explicit rich text frames, styled runs, wrapping, alignment, leading, paragraph spacing, bidirectional text, font registration and reuse |
| Appearance | Vector fill, stroke, stroke width; supported text/path opacity |
| Arrange and align | Front/back/one step; align to selection/page/key object; equal-gap or equal-center distribution; indexed move guides |
| Groups | Group selected paints into a Form; ungroup eligible Form occurrences while retaining child resources |
| Vector nodes | Move anchors and Bézier handles, insert a midpoint, delete a node, convert a line to/from a cubic segment |
| Crop object | Four inset values creating a PDF clipping path |
| Clipboard | Copy or cut and paste on another page or into another PDF; paste at the normal offset or in place |
| Image | Replace a selected occurrence; insert browser-decodable images with alpha; promote a parsed inline image to an editable image XObject |

Capability flags determine enabled actions. Unsupported content remains visible
with a reason. Applying a property or releasing a gesture creates one immutable
PDF revision in the project history. Undo/redo and automatic project recovery
use that same history; intermediate drag positions do not write PDF files.
Native text input retains normal editing shortcuts. With object selection
focused, standard copy/cut/paste, duplicate, delete, select-all and arrow-key
nudging operate on the selected content.

Positions and sizes in the drawer are **points measured from the displayed
page's top-left corner**. The host maps them through CropBox, intrinsic Rotate,
UserUnit, and the project's quarter-turn rotation. The reusable Rust API instead
uses unrotated default PDF user space. Do not pass viewport pixels to that API.

For precise hit geometry, overlap and marquee shortcuts, smart guides, snapshot transport, and an explicit Acrobat comparison, see [precision object selection](pdf-object-selection.md).

## Content and resource preservation

The interpreter tracks graphics-state save/restore, matrices, text positioning,
font metrics, colors, opacity, paths, clipping, and nested Form invocations.
Standard 14 advances, simple-font widths, CID character maps, horizontal widths
and vertical `W2`/`DW2` metrics provide text geometry. Existing text is generally
exposed at the `BT`/`ET` boundary, with decoded runs and available source style
information. Authored rich frames are exposed as one logical object, including
their decorations. Adjacent original text objects are not automatically inferred
to be one paragraph.

Transforms preserve the original paint operators and font/image resources.
Nested edits copy the selected Form occurrence's stream and resource dictionary
before rebinding it, so another invocation remains unchanged. Replacing an image
creates a new image resource for the selected occurrence. RGBA insertion and
replacement retain alpha through a PDF soft mask. The legacy page-resource
replacement API remains separate and retains its resource-level semantics.

Order changes isolate the original state needed by each paint occurrence. They
reject dependencies that cannot be reproduced safely, including unsupported text
clipping. Grouping stores the selected paint/resource occurrences in a native Form
while preserving their relative paint order. Grouping across different enclosing
scopes places the resulting group at the front of the page and reports that change.
Reserved device-default and named color-space bindings retain their names and scopes.
Inherited defaults are materialized before copying occurrences. Ungrouping accepts
compatible defaults and rejects conflicting color-space scopes before modifying the PDF.
This protects device-color operators as well as image and shading dependencies.

Ungrouping refuses transparency groups, optional-content Form wrappers and reference
Forms whose semantics cannot be reproduced by simply expanding their children.

### Rich text and fonts

The paragraph inspector edits explicit runs with separate font, size, color,
weight/italic selection, character/word spacing, baseline shift and decorations.
Frame settings control width, height, alignment, paragraph direction, horizontal
or upright vertical flow, line spacing and paragraph spacing. A read-only layout
preview reports line count, overflow and font-match warnings before applying the
transaction. Overflow either rejects the edit or uses an explicit frame clip.

Unicode bidirectional analysis, script itemization and OpenType shaping use
maintained Rust libraries. Ligatures and combining clusters are mapped to actual
font glyphs, with CID-to-glyph and ToUnicode resources saved into the PDF. Font
family matching selects real available faces; an unavailable weight or italic
variant produces a warning instead of synthesizing a style. Embedded subset fonts
are checked for the newly entered characters. The user can register a suitable
TrueType face when the original glyph program or required glyphs are absent.

Saved frame runs use a portable identity based on the actual embedded program.
Reopening the PDF or pasting the frame into another document does not depend on
the original session's font name or the old indirect-object numbers. The explicit
frame matrix preserves rotation, scale and skew during a style-only reflow.
Moving or resizing original text without reflow continues to preserve its existing
operators and fonts. Basic whole-object and restricted text-segment replacement
remain available for their original use cases.

The complete data model, defaults, font/resource API, CMap resolution and exact
limits are documented in [native PDF text editing](pdf-text-editing.md).

### Paths and images

`PageObject.path` exposes `move`, `line`, `cubic` and `close` segments in page
coordinates, with an explicit fill/stroke rule. The native canvas displays anchors
and cubic handles only while node editing is active. The inspector provides exact
coordinates and structural edits. Inserting a cubic midpoint subdivides the curve;
moving an anchor can retain its adjacent handle offsets. A committed path edit
replaces the selected path's geometry and keeps its surrounding graphics state.
Paths whose clipping dependencies cannot be isolated remain capability-gated.

Parsed raw, unfiltered `BI`/`ID`/`EI` inline images can be promoted to normal image
XObjects. The current parser supports Gray/RGB/CMYK, indexed color and masks in
this path; filtered or ambiguous inline syntax remains an explicit error.
Promotion expands abbreviated dictionary keys and resolves the applicable color
space while retaining the original image bytes and decode parameters. It does not
decode and recompress the image just to make it selectable.

### Portable object clipboard

The in-memory application clipboard owns a self-contained PDF payload containing
the selected paints and their resource closure. It survives later source revisions
and a switch to another document. Import remaps indirect references and resource
names, retaining native fonts, images, soft masks and vector paints. Registered
named CMaps required by the copied fonts are resolved into standard embedded CMap
streams before the payload is delivered. The copied payload contains no source
document catalog, attachments, annotations or executable action graph.

Paste maps the source page basis to the destination's displayed basis so physical
size is retained across differing CropBox, Rotate and UserUnit values. Normal paste
adds an offset; **Paste in place** retains the corresponding displayed position.
Cut creates the portable payload before committing deletion. Undo restores the
source objects. Imported Form wrappers can be expanded when their `ungroup`
capability permits; the nested text/path/image objects remain inspectable.

Portable import accepts the application's versioned clipboard format rather than
an arbitrary PDF as a selection payload. Whole-document/page import uses the page
assembly APIs. Tagged-content parents, private editing structures and active
document actions are not smuggled into the destination through a paint resource.

Optional-content resources retain their OCG/OCMD identities and the default layer
configuration needed to render the copied selection. Default ON/OFF state, layer
order, locked groups, radio-button groups and View/Print/Export usage applications
are remapped to the copied groups. Membership policies and visibility-expression
resource graphs remain part of the copied content. Existing destination groups
retain their identities and default state. Usage applications that originally
applied to all source or destination groups are scoped to those original groups
before merging, so their meaning does not silently expand. Duplicating a page
within one document retains its original layer identities.

Merging alternate configurations in either source or destination, incompatible
configuration intents, or
`BaseState: Unchanged` entries that depend on prior viewer state fails explicitly.
The object inspector's `visible` field describes explicit geometric clipping;
hidden optional-content paints can still be inspected and selected. Preserving
the saved layer configuration does not imply a complete layer-management UI or
viewer-state-aware canvas hit testing.

Cropping adds a clip; deletion removes the selected paint occurrence. Neither
operation is secure redaction. Referenced/shared resources and the project's
previous source revisions may still contain the original information. Existing
redaction/export workflows retain their separate semantics.

## Reusable Rust API

`PdfEditor::objects(page)` returns `PageObject` records. Each carries an
occurrence ID, fingerprint, kind, bounds, matrix, parent/depth, optional text and
resource name, appearance values, `visible`, capability flags, and an unsupported reason.
Eligible objects also expose `path`, `text_runs`, `text_frame` and
`text_frame_matrix`. New capabilities include `group`, `ungroup`, `edit_path`,
`promote_inline_image` and `reflow_text` alongside the original transform/style/
copy/image operations.
Fully clipped paints remain inspectable but have no interactive canvas target.
Bounds are `[left, bottom, right, top]` in unrotated PDF user space. Bounds for
curves, strokes, text, and clipping are conservative selection geometry rather
than a promise of exact per-pixel painted coverage.

```rust
use pdf_studio_pdf::{Command, ObjectEdit, ObjectTarget, OpenOptions, PdfEditor};

fn move_first_image(bytes: &[u8]) -> pdf_studio_pdf::Result<Vec<u8>> {
    let mut editor = PdfEditor::open(bytes, OpenOptions::default())?;
    let objects = editor.objects(0)?;
    if let Some(image) = objects.iter().find(|o| o.kind == "image" && o.capabilities.transform) {
        editor.apply(&[Command::EditObjects {
            page: 0,
            targets: vec![ObjectTarget {
                id: image.id.clone(),
                fingerprint: image.fingerprint.clone(),
            }],
            edit: ObjectEdit::Transform {
                matrix: [1.0, 0.0, 0.0, 1.0, 24.0, 12.0],
            },
        }])?;
    }
    editor.save()
}
```

The affine matrix is a **delta in absolute page space**, not a replacement for
the object's local CTM. The engine conjugates it into the selected object's
scope. `TransformEach` applies a distinct matrix to each exact selected ID in
one transaction, avoiding the stale-index problem of sequential alignment edits.

`ObjectEdit` also exposes `Delete`, `Duplicate`, `Arrange`, `Style`,
`ReplaceText`, `ReplaceTextFrame`, `ReplacePath`, `Group`, `Ungroup`,
`PromoteInlineImage`, `Clip`, and `CopyToPage`. `Command::AddTextFrame` inserts a
new measured text frame. Binary image APIs include
`add_rgba`, `replace_object_rgba`, and `replace_object_jpeg`. The Wasm session
exposes the equivalent `objects`, `addRgba`, `replaceObjectRgba`, and
`replaceObjectJpeg` methods using typed byte arrays.

`PdfEditor::export_objects(page, targets)` returns the portable selection bytes.
`PdfEditor::import_objects(page, bytes, matrix)` imports them transactionally.
`register_font`, `fonts`, `layout_text_frame`, `register_cmap` and
`required_cmaps` are public reusable APIs with equivalent Wasm bindings. The engine
does not depend on browser image APIs, a system font directory or a network.

Every target must carry the fingerprint obtained from the current inspection.
The batch is applied to a cloned document graph and committed only if every
operation succeeds. Invalid geometry, missing resources, stale fingerprints,
overlapping ancestor/descendant targets, and unsupported content fail without
committing a partial edit. `EditOutcome.object_ids` identifies the actual
post-edit occurrences for selection restoration. IDs are revision-scoped;
reinspect after a mutation instead of storing them as permanent document IDs.

## Host integration and performance

`web/lib/pdf-objects.js` owns ephemeral selection, the object clipboard, drafts,
and high-level commands. `web/lib/pdf-objects-geometry.js` owns the reversible
PDF/display mapping. The processing worker performs inspection and graph edits.
The FerroUI modules own selection visuals, pointer/touch gestures, resize
geometry, keyboard routing, and native controls.

The `pdfEditing` snapshot includes `objects`, `selectedObjectIds`,
`objectSelectionBounds`, `objectRevision`, `documentId`, `modelPageId`,
`sourceId`, `pageIndex`, `fontName`,
and `canPaste`. Objects add `viewBounds: [x, y, width, height]` normalized to the
displayed page. A native gesture submits both its original and desired bounds,
source/page/revision, selection IDs, and expected fingerprints. Path gestures also
carry the selected segment/handle and its original point. The host rejects
a gesture if any of those identities changed while it was in flight.

After an edit, `revisePdf` stores the new original PDF once and rasterizes only
affected source pages. Project pages referencing untouched source pages retain
their preview assets while rebinding to the new immutable source. Duplicate
project references to one changed source page reuse its new preview. Existing
page IDs, project ordering, unrelated review edits, and unaffected OCR remain
intact. Content changes invalidate OCR for the affected source pages. Form value
edits refresh their widget pages; geometry edits retain the existing review
constraints.

## Native page assembly and saves

The original-PDF save path can select a subset, reorder pages, duplicate pages and
combine pages from multiple original sources using the reusable native engine.
The application groups source references, imports each needed source once, then
applies the final page order. Unchanged original documents can still be returned
byte-for-byte; an edited native save rewrites the preserved object graph.

Page assembly reconciles supported AcroForm trees and resource dictionaries,
renames colliding field names so values remain independent, remaps local and named
destinations, prunes links to omitted pages, and maintains labels and outlines for
the selected order. Duplicated self-links can follow the duplicate while links to
other retained pages keep their destinations. Attachment name trees and their
reachable file graphs are preserved. Known PDF destination/action slots are
rewritten deliberately; vendor dictionaries with coincidentally similar keys stay
opaque. Unknown catalog extensions are retained where the merge can do so without
overwriting destination semantics. This is not a claim that every conflicting
catalog extension has an application-specific reconciliation rule.

XFA page selection/assembly is rejected because the XFA packet hierarchy would need
to be synchronized. Tagged-content structures can remain in the graph, but the
combined document's accessibility reading order still requires review. A page copy
does not imply PDF/UA or PDF/A conformance.

Native merge/import sessions enforce a cumulative accepted-source byte budget,
in addition to per-file, stream, object and page limits. A rejected import does not
consume that budget or commit a partial graph. The browser preflights source Blob
sizes before allocating/transferring their bytes and frees its assembly session
when saving finishes or fails.

The native path remains conditional on the project's content and requested output.
Scan processing, raster redaction, and output modes that intentionally flatten
content retain their separate export semantics. See
[original-document saves](editing-workspace.md#original-document-saves) for the
application's current eligibility rules. These commands neither preserve an
existing digital signature after a content rewrite nor replace the separate signing
and trust-validation workflows.

## Verification and boundaries

The authored fixture includes standard and embedded Unicode text, two placements
of one image, filled/stroked paths, Bézier geometry, clipping, repeated nested
Forms, an attachment, an unknown catalog entry, and a rotated/cropped page with
a negative origin and non-default UserUnit.

The actual Wasm tests independently reopen saved files with PDF.js and PDF-lib.
The browser suite drives the real FerroUI canvas and controls with mouse and
touch, checks immutable undo/redo, and saves a PDF for independent reopening.
Native and adapter tests cover geometry, stale gestures, nested selection,
resource isolation, transaction rollback, and affected-page refresh behavior.
They also cover object-mode preservation across undo/redo and page navigation,
exact alpha retention during browser image decoding, rich-frame save/reopen,
portable resource identities, path changes, grouping, named CMap inheritance,
source-font coverage and subset/mixed/duplicate page assembly. The focused text
tests can generate native fixtures for independent Poppler rendering and extraction.

```sh
scripts/build-web.sh
PDF_STUDIO_REQUIRE_WASM=1 npm test
npm run test:browser:objects
```

The browser run writes desktop/mobile captures, `tmp/object-editing.json`, and
`tmp/object-edited.pdf`, and `tmp/object-cross-document.pdf`; CI retains these alongside the other editor evidence.
Native object manipulation is now integrated with [document tools](document-tools.md),
including linked text stories, mixed vertical orientation, layer/configuration
editing, tag authoring and tagged assembly, preflight/output-intent controls,
certificate validation and Office conversion. Missing font programs, unresolved
graphics-state dependencies, pure dynamic XFA layout, conflicting opaque private
extensions and independently certified standards/product coverage remain explicit
interoperability limits. See the [capability matrix](editing-workspace.md#precise-capability-boundaries).
