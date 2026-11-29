# Multipage workspace

Pdf Studio keeps one retained FerroUI `DocumentCanvas` for both document viewing and
annotation editing. The **View** button beside the page counter opens display settings;
the same drawer contains fit, zoom, pan, original comparison and focus controls. Application
appearance and the Guided/Advanced scan preference live in **Settings**.

## Document display

| Mode         | Behavior                                                                                                                                                      |
| ------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Single page  | Fits the selected page into the viewport, retaining the existing annotation and crop tools.                                                                   |
| Continuous   | Places pages in a vertical sequence with their processed aspect ratios and independent page labels.                                                           |
| Facing pages | Places two pages per row and scrolls between spreads. **Show cover separately** positions the first page on the right and starts the next spread with page 2. |
| Page grid    | Places bounded preview cards in responsive columns. Select a page, or double-click its card to return to single-page editing. Zoom changes card size.         |

The page bar provides previous/next actions, the current page and total, and the View
entry point. Wider document surfaces also expose zoom controls directly. When the viewport
is shorter than 500 logical pixels, the extra page bar is hidden to preserve editing space;
View settings remain available through the document title's actions and document navigation,
and through **View** on the phone task bar. The View drawer provides **Go to page**, **Fit page**
and **Fit width**. Page Up/Down and
Home/End navigate pages while the canvas owns keyboard focus. Navigation retains zoom;
view choices never write document history or change PDF objects.

Each page remains an independent editing target. Clicking another page first selects it;
a subsequent drawing or manipulation acts on that selected page. This prevents a pointer
press on one page from modifying annotations on another. Touch separates a page tap from
scrolling, while a second contact starts page-anchored pinch zoom. Crop, camera and original
comparison temporarily use the single-page surface and restore the chosen layout afterwards.

## Contextual drawers

One supporting panel remains visible at a time. All document tasks share the right-hand
desktop drawer: scan, annotation, native editing, forms, signing, page organization, comments,
export and View. **Expand drawer** provides additional form and review space without adding
another permanent panel. A docked expanded drawer retains at least 360 logical pixels for
the document. Compact layouts use a bounded bottom or side sheet; expansion uses the available
sheet height. Close, Escape and focus mode retain the existing one-layer dismissal rules.

The application navigation contains Home, Files, All tools, Document and Settings. Document
task groups and editing/page controls are shown in Document; the other destinations have
their own page layouts. On phones, **Tools, Pages, Comments and View** provide the document's
four bottom shortcuts. There is no separate desktop utility rail. The [Fluent workspace](fluent-workspace.md)
describes how these destinations and drawers fit together.

The page counter, navigation, view choices and drawer controls use standard WinUI templates.
The document background and selection border follow theme resources. The paper and PDF
pixels retain their original colors when the workspace changes to dark mode.

## Reusable layout and preview contract

`pdf_studio_ui::page_layout` contains renderer-independent page sizes, rectangle layout,
visible-row lookup, hit testing, scroll clamping and selection reveal. Geometry is cached
until viewport dimensions, zoom, mode, cover choice or page dimensions change. Each row has
a monotonic interval, allowing visible-page queries in O(log rows + visible pages).

The native canvas uses low-resolution gallery thumbnails as immediate placeholders and
requests readable previews only for visible pages plus a small overscan area. The
`PagePreviewScheduler` browser module runs processing sequentially and replaces queued
work when the viewport changes. Completed results from an old document revision are discarded.
There is no second JavaScript bitmap cache. Native storage retains at most twelve page
previews; each requested side is clamped to 256–1200 pixels, in addition to the active-page
preview. This bounds memory independently of the document's page count.

The host snapshot supplies:

- `pageLayout`: `single`, `continuous`, `facing` or `grid`.
- `showCover`: separate first-page presentation in facing mode.
- `previewRevision`: monotonically increasing safe integer when the document object changes.
- `pages[].width` and `pages[].height`: processed display dimensions, including crop and rotation.

Native callbacks and diagnostics:

- `view-pages`: command carrying `revision` and at most twelve `{id, maxSide}` requests.
- `studioSetPagePreview(id, revision, rgba, width, height)`: accepts a matching revision and a current page ID.
- `studioPageView()`: read-only mode, visible page bounds, extent, scroll offsets and cache count.

Page images are presentation data. Opening, annotating, reordering or saving an existing PDF
continues through the original-document engine; changing a viewing mode never rasterizes PDF
content for export.

## Verification

Pure Rust geometry tests cover 500-page viewport lookup, cover placement, odd final spreads,
mixed page aspect ratios, scroll limits, invalid dimensions and selected-page reveal. Adaptive
policy tests cover expanded drawers without removing usable document space.

JavaScript tests cover bounded preview work, stale revisions, scrolling while work is pending,
render failures, layout settings without history changes, zoom persistence and processed page
geometry. The browser smoke suite adds real control input for all four views, grid selection,
continuous scrolling, spread/cover geometry and expanded drawers, then verifies that annotation
records and document identity are unchanged. These browser checks must pass against the actual
compiled application before a release is described as visually verified.
