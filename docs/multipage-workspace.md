# Multipage workspace

Pdf Studio keeps one retained FerroUI `DocumentCanvas` for both document viewing and
annotation editing. The **View** button beside the page counter opens display settings;
the same drawer contains fit, zoom, pan, original comparison and focus controls. Application
appearance and the Essential/Detailed scan preference live in **Settings**.

## Document display

| Mode         | Behavior                                                                                                                                                      |
| ------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Single page  | Fits the selected page into the viewport, retaining the existing annotation and crop tools.                                                                   |
| Continuous   | Places pages in a vertical sequence with their processed aspect ratios and independent page labels.                                                           |
| Facing pages | Places two pages per row and scrolls between spreads. **Show cover separately** positions the first page on the right and starts the next spread with page 2. |
| Page grid    | Places bounded preview cards in responsive columns. Select a page, or double-click its card to return to single-page editing. Zoom changes card size.         |

The page bar provides previous/next actions, the visible page range and total, and the View
entry point. In multipage modes the range follows the reading viewport independently of the
selected editing page, and previous/next navigate from that range. In Single mode it shows the
selected page. Wider document surfaces also expose zoom controls directly. When the viewport
is shorter than 500 logical pixels, the extra page bar is hidden to preserve editing space;
View settings remain available through the document title's actions and document navigation,
and through **View** on the phone task bar. The View drawer provides **Go to page**, **Fit page**
and **Fit width**. With canvas focus, Page Up/Down move the viewport in Continuous, Facing and
Grid; Home/End move to the beginning/end of the native scroll extent. Single mode retains
previous/next-page and first/last-page selection. Explicit page navigation reveals the requested
page even when it is already the selected editing page. Navigation retains zoom; view choices
never write document history or change PDF objects.

Each page remains an independent editing target. Clicking another page first selects it;
a subsequent drawing or manipulation acts on that selected page. This prevents a pointer
press on one page from modifying annotations on another. Touch separates a page tap from
scrolling, while a second contact starts page-anchored pinch zoom. Crop, camera and original
comparison temporarily use the single-page surface and restore the chosen layout afterwards.

## Native document scrolling

The retained canvas is the content of the native `document-scroll` ScrollViewer. It implements
FerroUI's `IScrollable` and `ILogicalScrollable` contracts: document extent, viewport and offset
are reported to the native scroll presenter in logical pixels. The physical canvas remains
viewport-sized; a long document does not create a document-height drawing surface or a control
for every page. Continuous, facing and grid modes draw the intersecting page records, while
zoomed single-page mode reports the extent of its fitted-and-scaled page.

Wheel/trackpad input, Shift-wheel horizontal movement, scrollbar dragging and touch scrolling
share the native offset. FerroUI's scroll recognizer owns touch velocity and inertia, with
scroll chaining disabled at the document boundary. The app does not run a second momentum
animation. Ctrl/Cmd-wheel and two-finger pinch retain page-anchored zoom; mouse pan and deliberate
annotation/crop captures remain canvas interactions. An editing capture or modal surface
prevents native momentum from moving the page underneath that interaction.

Metric publication is guarded against synchronous presenter feedback. Resizing a drawer or
window preserves the page under the multipage viewport centre; explicit page navigation reveals
the selected page. Scrolling itself changes presentation offsets and preview requests, without
adding document-history entries or changing the selected editing page.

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

## Virtualized Pages drawer

**Pages** uses a native ListBox with a VirtualizingStackPanel and a finite viewport. Its
recycling data template creates thumbnail rows only as they enter the viewport or its cache;
it does not first build a control tree for every page. The panel keeps an additional half
viewport above and below the visible rows (`CacheLength = 0.5`). Native scrolling, scrollbars
and touch inertia operate on this list independently of the document canvas.

The compact header keeps the page/selection counts, **Select all pages** and **Page actions**
available. Page actions switches to a bounded action view for moving, duplicating, rotating,
deleting, adding and naming pages. **Back to pages** restores the retained thumbnail list and
its scroll position. This leaves a useful list viewport on phones and short windows instead
of placing the entire action block above the thumbnails.

The row's page button selects the editing page; its separate checkbox controls batch selection.
Checkbox commands are raised by clicks, so assigning data to a recycled row cannot toggle the
document selection. A selected-page identity change explicitly reveals that page in the list.
Names, dimensions and batch-selection state update without replacing the item source. Its
identity changes only when the page identities or ordering change.

Thumbnail delivery updates the shared image cache and notifies only mounted row hosts for that
page. A newly loaded row refreshes once after subscribing, covering delivery between its initial
render and attachment. Neither path rebuilds the workspace, replaces the ItemsSource, or scrolls
back to the selected page.

## Reusable layout and preview contract

`pdf_studio_ui::page_layout` contains renderer-independent page sizes, rectangle layout,
visible-row lookup, hit testing, scroll clamping and selection reveal. Geometry is cached
until viewport dimensions, zoom, mode, cover choice or page dimensions change. Each row has
a monotonic interval, allowing visible-page queries in O(log rows + visible pages).

The native canvas uses low-resolution gallery thumbnails as immediate placeholders and
requests readable previews only for visible pages plus a small overscan area. The
`PagePreviewScheduler` browser module runs processing sequentially and replaces queued
work when the viewport changes. Completed results from an old document revision are discarded.
There is no second JavaScript bitmap cache for these readable page previews. Native storage
retains at most twelve such previews and at most 64 MiB of their decoded pixels; each requested
side is clamped to 256–1200 pixels. The active-page preview is separate. These limits bound the
additional readable-preview cache independently of document length; project originals and
gallery thumbnails have their own lifetimes.

The host snapshot supplies:

- `pageLayout`: `single`, `continuous`, `facing` or `grid`.
- `showCover`: separate first-page presentation in facing mode.
- `previewRevision`: monotonically increasing safe integer when the document object changes.
- `pages[].width` and `pages[].height`: processed display dimensions, including crop and rotation.

Native callbacks and diagnostics:

- `view-pages`: command carrying `revision` and at most twelve `{id, maxSide}` requests.
- `studioSetPagePreview(id, revision, rgba, width, height)`: accepts a matching revision and a current page ID.
- `studioPageView()`: read-only mode, visible page bounds, native viewport/extent/offset,
  preview-cache count/bytes, layout builds, rendered-page count, preview requests, scroll updates
  and native gesture/inertia state.
- `studioPagesView()`: read-only Pages-list count, realized row indices/count, native
  viewport/extent/offset, selected index, cache length, inertia/chaining and source/reveal/render
  counters. It returns `null` before the Pages list is mounted.

The finite ListBox is named `pages-scroll`; its native internal ScrollViewer retains the
standard theme's `PART_ScrollViewer` name.
The fixed header's `select-all` and `page-options` actions are outside that scroll area.
Organization actions use `page-actions-scroll` while the action view is open. Row automation
names remain `page-{id}` and `select-{id}` when the corresponding row is realized; offscreen
items are reached through scrolling or native selection/reveal rather than hidden eager controls.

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

Native scrolling acceptance also requires real wheel/touch/scrollbar input, momentum after
touch release, pinch/edit capture isolation, resize anchoring, bounded realization in long
page lists, and correct actions after row recycling. Thumbnail delivery must leave list source
identity and selection-reveal counters unchanged. The diagnostics above expose those conditions;
their presence alone does not establish that the rendered acceptance checks have passed. The
recorded release results remain in [validation.md](validation.md).
