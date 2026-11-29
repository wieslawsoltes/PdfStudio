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
| Selection | Select, extend/clear selection, select all, duplicate, delete |
| Position and size | Displayed X/Y/width/height, aspect lock, direct resize, quarter-turn and arbitrary rotation, horizontal/vertical flip |
| Text content | Whole text-object replacement, multiline content, font size, color, explicit TrueType replacement font |
| Appearance | Vector fill, stroke, stroke width; supported text/path opacity |
| Arrange and align | Front/back/one step, six edge/center alignments, equal-gap horizontal/vertical distribution |
| Crop object | Four inset values creating a PDF clipping path |
| Clipboard | Copy or cut and paste within the same original PDF, including another page |
| Image | Replace a selected occurrence; insert browser-decodable images with alpha |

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

## Content and resource preservation

The interpreter tracks graphics-state save/restore, matrices, text positioning,
font metrics, colors, opacity, paths, clipping, and nested Form invocations.
Standard 14 font advances, simple-font widths, and supported horizontal CID
widths provide text geometry. Text is exposed at the `BT`/`ET` object boundary;
it is not inferred to be a word-processing paragraph.

Transforms preserve the original paint operators and font/image resources.
Nested edits copy the selected Form occurrence's stream and resource dictionary
before rebinding it, so another invocation remains unchanged. Replacing an image
creates a new image resource for the selected occurrence. RGBA insertion and
replacement retain alpha through a PDF soft mask. The legacy page-resource
replacement API remains separate and retains its resource-level semantics.

Order changes isolate the original state needed by each paint occurrence. They
reject dependencies that cannot be reproduced safely, including unsupported
text clipping. Copy/paste uses self-contained Form resources to retain vectors,
fonts, and images. A paste operates within one source PDF revision; arbitrary
cross-document clipboard graph merging is not exposed.

Replacing text uses the explicitly selected embeddable TrueType font, or the
bundled DejaVu Sans default. It preserves the original first baseline transform
and inserts the supplied lines with 1.2-em leading. It does not claim to recover
the original font's missing subset glyphs, preserve mixed formatting within a
replaced text object, shape arbitrary complex scripts, or reflow adjacent
objects. Moving/resizing existing text preserves its original fonts and operators.
The older restricted text-segment replacement is available in a collapsed
section for documents supported by that API.

Cropping adds a clip; deletion removes the selected paint occurrence. Neither
operation is secure redaction. Referenced/shared resources and the project's
previous source revisions may still contain the original information. Existing
redaction/export workflows retain their separate semantics.

## Reusable Rust API

`PdfEditor::objects(page)` returns `PageObject` records. Each carries an
occurrence ID, fingerprint, kind, bounds, matrix, parent/depth, optional text and
resource name, appearance values, `visible`, capability flags, and an unsupported reason.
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
`ReplaceText`, `Clip`, and `CopyToPage`. Binary image APIs include
`add_rgba`, `replace_object_rgba`, and `replace_object_jpeg`. The Wasm session
exposes the equivalent `objects`, `addRgba`, `replaceObjectRgba`, and
`replaceObjectJpeg` methods using typed byte arrays.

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
source/page/revision, selection IDs, and expected fingerprints. The host rejects
a gesture if any of those identities changed while it was in flight.

After an edit, `revisePdf` stores the new original PDF once and rasterizes only
affected source pages. Project pages referencing untouched source pages retain
their preview assets while rebinding to the new immutable source. Duplicate
project references to one changed source page reuse its new preview. Existing
page IDs, project ordering, unrelated review edits, and unaffected OCR remain
intact. Content changes invalidate OCR for the affected source pages. Form value
edits refresh their widget pages; geometry edits retain the existing review
constraints.

An original-document save retains unrelated page streams, attachments, unknown
catalog extensions, and other supported original graph content. The complete
original PDF must still satisfy the [original-save conditions](editing-workspace.md#original-document-saves).
Mixed-source composition, explicit scan processing, and partial exports have
different output semantics.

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
and exact alpha retention during browser image decoding.

```sh
scripts/build-web.sh
PDF_STUDIO_REQUIRE_WASM=1 npm test
npm run test:browser:objects
```

The browser run writes desktop/mobile captures, `tmp/object-editing.json`, and
`tmp/object-edited.pdf`; CI retains these alongside the other editor evidence.
This implementation covers native object manipulation, not exhaustive Acrobat
product parity. Arbitrary CMaps/writing modes, inline-image editing, general
text reflow, Bézier node editing, cross-document object paste, and unsupported
graphics-state dependencies remain explicit boundaries. Font, accessibility,
prepress, signature-trust, and standards-conformance workflows have their own
requirements and are not implied by successful object editing.
