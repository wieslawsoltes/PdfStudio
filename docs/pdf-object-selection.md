# Precision object selection and alignment

Pdf Studio's **Edit PDF → Select objects** uses the reusable, dependency-free
[`pdf-studio-selection`](../crates/pdf-studio-selection/README.md) crate for
paint-aware picking, rectangular selection and alignment guides. PDF inspection
supplies the geometry; the native canvas owns transient interaction; the existing
PDF transaction engine commits original-content edits once on pointer release.

## User interaction

| Action | Behavior |
| --- | --- |
| Hover | Preview the target's path or transformed quadrilaterals, clipped to known clipping geometry. Complex adorners use bounded outline preparation. |
| Click or tap | Choose the frontmost painted target, with device-space proximity for thin or small content. |
| Alt-click | Cycle forwards through the available overlapping targets. |
| Shift+Alt-click | Cycle backwards through the same overlap stack. |
| Alt+Page Down / Alt+Page Up | Next / previous recorded overlap; equivalent controls and a list are available in Selection tools. |
| Shift-click or Ctrl/Command-click | Add/remove membership. Dragging an already selected member preserves the multi-object selection. |
| Empty mouse drag | Draw a selection box in Automatic mode. Empty touch drag pans. |
| Explicit Marquee mode | Draw selection boxes from any point, including touch and points above painted objects. |
| Left-to-right box | Containment: select completely enclosed visible geometry. |
| Right-to-left box | Crossing: select objects whose painted geometry intersects the box. |
| Shift + box | Add the results to the selection. |
| Ctrl/Command + box | Toggle the results. |
| Alt + box | Subtract results. |
| Shift+Ctrl/Command + box | Keep the intersection with the current selection. |
| Type filter | Restrict picking, marquee, similarity and selection scope to text, images, paths, groups or gradients. |
| Individual objects inside groups | Pick leaf content when enabled; pick the outer eligible group when disabled. This controls hierarchy, not bitmap occlusion sampling. |
| Enter or double-click a selected group | Isolate its contents. Nested isolation is supported. |
| Alt+Up / Alt+Down | Select the parent group / group contents within the active scope. |
| Escape | Cancel an active gesture without changing content or selection; otherwise leave node mode, clear selection, then exit an empty isolation scope. |
| Same type / Same style / Invert | Operate within the current page, type filter and isolation scope, preserving a valid group/descendant selection. |
| Move with smart guides | Snap moving selection edges and centers to other visible objects and optional page edges/centers. Hold Alt during the drag to bypass snapping. |
| Shift-drag | Constrain movement to one axis, or preserve resize proportions. Snapping respects the movement constraint. |
| Arrange reference | Align to selection bounds, the displayed page or the last object added to the selection. The key object stays fixed. |
| Distribute | Equal edge gaps or equal center distances, horizontally or vertically. |

Selection tools use the existing native inspector, keyboard focus, 44-pixel
minimum action targets and shared icon system. Every new command has a named
guide, help topic and stable control anchor in `guidance_catalog.json`.
Selecting, filtering, cycling, isolating and changing settings do not create PDF
history entries. Committed transforms and arrange operations remain atomic,
undoable original-content edits.

## What the picker evaluates

The broad phase is an immutable bounding-volume hierarchy. Its bounds are
conservative: they include painted stroke reach, transformed geometry and known
clipping bounds. Broad-phase candidates then undergo geometry-specific tests.
Dynamic filters run before detailed work and result truncation.

| Content | Narrow phase |
| --- | --- |
| Filled paths | Nonzero or even-odd winding, including holes, multiple subpaths and self-intersection boundaries. |
| Cubic curves | Adaptive device-space subdivision, with explicit flatness, subdivision and work limits. |
| Strokes | Width, butt/round/square caps, miter/round/bevel joins, miter limit, dash pattern/phase and one-pixel hairlines. |
| Affine strokes | Stroke geometry is constructed in paint-time local coordinates, then transformed; a single scalar line-width approximation is not substituted for shear or nonuniform scale. |
| Images | Transformed unit-square quadrilaterals; empty corners of a rotated/sheared image's axis-aligned bounds do not take exact hits. |
| Ordinary text | Individual glyph metric quadrilaterals; whitespace, character-spacing gaps and TJ-positioning gaps are excluded. |
| Authored text frames | Semantic frame geometry, because blank portions of an editable text frame remain useful editing targets. |
| Clipping | Persistent shared `W`/`W*` paths, transformed Form BBox clips, and the displayed page boundary. |
| Groups | Real painted descendants determine the hit. A fully expanded group's empty bounding-box area is not manufactured into a paint target. |
| Unexpanded/uncertain content | Explicit conservative fallback with approximation metadata. |

Known painted interiors are ranked before proximity and bounds fallbacks.
Interiors use front-to-back paint order; proximity resolves nearest geometry
before paint-order ties. A glyph metric quad or masked image remains in its real
paint order while its approximation flag remains separate. It does not lose to
an unrelated filled background merely because its coverage is estimated.

Mouse proximity is 4 CSS pixels, touch proximity is 9 pixels, and move snapping
uses a 5-pixel threshold. The host passes displayed page dimensions as the
metric, so zoom and aspect ratio do not change the intended physical tolerance.

Group containment requires all surviving painted descendants to fit. Descendants
removed by empty/outside clipping do not make a visible group impossible to
select. Group and child membership is normalized before a batch selection or
transform can reach the editing engine.

## Coordinate and inspection contract

`PdfEditor::object_scene(page)` returns `ObjectScene { objects, clips }` in
unrotated PDF page coordinates. The existing `objects(page)` method remains a
lightweight inventory without extended hit metadata for whole-document analysis
and internal editing scans.

`ObjectHitGeometry` includes glyph/image quads, fill coverage, paint-time stroke
metrics, a clip ID, and separate `approximate` and `truncated` flags. A missing or
oversized editable path is explicitly marked incomplete. The host never turns
an absent path into an empty precise shape.

The JavaScript bridge projects quads and pooled clipping paths through the actual
PDF.js viewport, preserving CropBox offsets, intrinsic Rotate, UserUnit and the
project's displayed quarter-turn. For stroked paths, it inverts the paint-time
CTM to recover local coordinates and retains the composed local-to-view matrix.
The selection crate therefore receives both correct geometry and correct stroke
metrics. Source paint operators and resource bytes remain unchanged until an
explicit edit transaction.

Extended metadata is bounded per scene: 200,000 glyph quads, 65,536 clip segments,
16,384 clip records and 128 clip ancestors. These limits prevent malformed or
unusually complex PDF content from allocating unbounded inspection metadata.
Image masks and soft masks are not decoded just to collect hit metadata.

## Costs removed from interaction

1. **Page-wide hit scans.** Pointer queries traverse the BVH and test nearby
   candidates instead of scanning every object in reverse paint order.
2. **Repeated path preparation.** A bounded, host-owned query cache retains
   candidate paths and clips at the current display metric. Cached winding and
   boundary structures accelerate repeated queries within a complex object.
3. **Deep native scene clones.** Geometry, the hit index and snap index are shared
   across selection snapshots. Selected indices and bounded per-epoch hierarchy
   targets are cached. Drawing iterates borrowed selected objects.
4. **Geometry serialization on every selection.** The private host/native state
   bridge sends full object and clip arrays once per inventory. Selection,
   settings and progress updates carry a validated reference. Native snapshots
   share the immutable inventory and its ID index through `Rc`; public host
   snapshots and `studioState()` still serialize a complete inspectable state.
5. **Whole-page alignment scans.** `SnapIndex` sorts edge and center anchors once.
   Each drag uses binary searches and bounded nearest-anchor traversal. Visible
   clipped bounds feed object anchors; surviving descendant bounds feed groups.
   Prospective targets receive direct keyed paint-visibility checks. A bounded
   per-scene/display-metric memo prevents repeated checks, and fully clipped
   objects cannot create invisible alignment guides.
6. **Intermediate PDF writes.** Hover, marquee and drag frames stay native. A
   changed transform is committed only on release.

The query cache is bounded at 512 prepared entries and 262,144 cached vertices.
A hover adorner compiles at most 8,192 path/clip segments; larger targets retain a
bounded bounds outline. An inventory reference is valid only for the exact
document, model page, source, PDF page, object revision and projection. A missing
reference is repaired once with a complete snapshot; failed sends never become
reference bases.

Selection captures include source/page/object/selection revisions. Source changes,
undo/redo, filters, scope changes, projection changes, capture loss and pinch
cancel a stale gesture instead of applying it to replacement content. A marquee
that reaches its work or result budget preserves the previous selection and
explains how to narrow the request. Point-budget fallbacks remain explicitly
approximate and rank below verified painted targets.

Paged inspector callbacks also retain their inventory and selection generation.
During native control reconciliation, a new selected index can arrive before its
replacement item list and callback. An old callback cannot reinterpret that index
against another object page, overlap stack, or path-node page. This is covered by
the dense-page browser case as well as native binding regression tests.

Snap visibility shares a 262,144-segment budget and a 4,096-key traversal quota
across the entire drag. Unknown targets are skipped; known targets remain usable
from the bounded memo. Visibility is checked without collecting or sorting the
page's other objects. Group anchors remain conservative unions of descendant
bounds; this check establishes the presence of paint, not exact clipped extrema.
Changing a selection filter or scope clears an obsolete hover outline immediately
while retaining prepared geometry for the next eligible target.

## Comparison scope and remaining boundaries

Adobe's documented object tools include flip, quarter-turn rotation, crop,
replacement, alignment and stacking. Its text-box documentation describes
constrained movement, proportional resizing, reflow and a rotation handle. This
work retains Pdf Studio's existing corresponding editing operations and improves
selection, hierarchy navigation, guide behavior and performance. It does not
certify every Acrobat product feature or claim that Acrobat lacks undocumented
selection algorithms.

| Area | Pdf Studio behavior and boundary |
| --- | --- |
| Move/resize, arbitrary/quarter-turn rotate, flip, stacking, crop and replacement | Existing original-content editing remains available through its capability checks. |
| Text reflow | Explicit rich-text frames support reflow; arbitrary neighboring `BT`/`ET` objects are not automatically reconstructed as a paragraph. |
| Rotation interaction | Rotation values and quarter-turn buttons are available; a freehand rotation handle is not added by this change. |
| Glyph interiors | Font metric quads are used, not raster alpha or exact font-outline hit regions. Counters inside an `O` remain part of its estimated glyph target. |
| Image alpha | Transformed placement and geometric clipping are tested; pixel alpha, arbitrary masks and soft-mask samples are not decoded for picking. |
| Rendering semantics | Text clipping, uncertain Forms, shadings, patterns and mask-dependent coverage can be approximate. Exact blend/overprint visibility is not inferred from page compositing. |
| Rectangle selection | Tests geometric painted coverage and hierarchy, not per-pixel final occlusion by later objects. |
| Affine handles | Object bounds use axis-aligned resize handles. The precision picker does not introduce a full skew/perspective transform gizmo. |
| External/AI editors | Adobe Express integration, generative image workflows and external application round-trips are separate product features and are not implemented here. |

Official reference pages, reviewed 30 November 2026:

- [Acrobat desktop: Modify images](https://helpx.adobe.com/acrobat/desktop/edit-documents/edit-images-or-objects/modify-image.html)
- [Acrobat desktop: Adjust text boxes](https://helpx.adobe.com/acrobat/desktop/edit-documents/edit-text-in-pdfs/adjust-text-boxes.html)
- [Acrobat on the web: Edit images](https://helpx.adobe.com/acrobat/web/edit-pdfs/edit-text-images-and-objects/edit-images.html)

## Verification

The pure selection tests cover winding holes, self-intersections, clipping holes,
rotated quads, text gaps, cubic cusps, affine strokes, caps/joins/dashes/hairlines,
filtering, zoom-aware caches, bounded fallbacks, containment/crossing and snapping.
Deterministic operation-count gates include:

- 20,000 separated objects: a point query tests at most four objects and visits
  fewer than 100 broad-phase nodes.
- 20,000 quads with a redundant page clip: a full marquee stays within its
  262,144-work budget, with 160,000 counted operations and no clip preparation.
- 100,000 snap targets: the authored near-match query inspects two anchor
  candidates and fewer than 650 binary-search comparisons.
- A cached 10,000-glyph object: a boundary hover examines fewer than 32 segments.
- A direct visibility check in a 20,000-object scene tests one object and visits
  no scene BVH nodes, including when a candidate is excluded by a clipping hole.

These are fixture-specific structural regression bounds, not a promise that
arbitrary overlapping content has constant query time.

The authored native browser suite uses real mouse/keyboard input against the
compiled UI, worker and PDF engine. It covers precision misses/hits, overlap
cycling, filters, sparse/nested groups, marquee algebra and cancellation, snapped
moves, revision invalidation, 8,192-object selection/cache/transport behavior and
rotated CropBox/UserUnit projection. Its outputs are `tmp/object-selection.json`
and `tmp/object-selection-*.png`. Existing native object editing, touch, clipboard,
text/path editing and large-PDF performance suites remain regression gates.

```sh
cargo test --locked -p pdf-studio-selection
cargo test --locked -p pdf-studio-pdf --test object_hit_geometry
cargo test --locked -p pdf-studio-storage --test ui_snapshot_transport
PDF_STUDIO_REQUIRE_WASM=1 npm test
npm run test:browser:object-selection -- dist
npm run test:browser:objects -- dist
npm run test:browser:pdf-performance -- dist
```
