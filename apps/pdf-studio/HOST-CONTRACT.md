# Browser adapter contract

The browser app is a genuine FerroUI retained control tree rendered through Skia. JavaScript
provides browser capabilities (file pickers, camera, persistence, OCR, and workers); it does not
render the application controls. Import `setupHost` and `setupViewport` from the bundled
`host.js`. Await `setupHost(runtime)` before `runMain`, then install
`setupViewport(runtime, document.getElementById('out'))` after the native tree exists.
Await the returned host's `ready()` callback before announcing `pdfstudio:ready`.
`wwwroot/main.js` is the reference startup sequence. Host changes should be queued to a
microtask instead of re-entering a control event synchronously. See the
[adaptive workspace](../../docs/adaptive-workspace.md) for navigation, layout policy,
viewport lifecycle, and validation scope.

## Exports

| Export                                                    | Purpose                                                                                                                                                                                                                                              |
| --------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `runMain(query)`                                          | Initialize the WinUI theme and browser lifetime in `#out`.                                                                                                                                                                                           |
| `studioSetState(json)`                                    | Apply the camelCase `UiSnapshot` from `crates/pdf-studio-ui/src/state.rs`. Missing fields take defaults.                                                                                                                                             |
| `studioSetPreview(rgba, width, height)`                   | Set the currently visible image, maximum 8192 × 8192; RGBA length must match.                                                                                                                                                                        |
| `studioClearPreview()`                                    | Release the current preview.                                                                                                                                                                                                                         |
| `studioSetThumbnail(id, rgba, width, height)`             | Update one current-page gallery thumbnail; removed page IDs are ignored. The reference host fits thumbnails within 130 × 195 pixels. Delivery refreshes mounted rows for that ID rather than the whole workspace. |
| `studioSetPagePreview(id, revision, rgba, width, height)` | Supply one visible-page preview, at most 1200 pixels per side. RGBA length must match. Results for an old revision or removed page are ignored.                                                                                                      |
| `studioPageView()`                                        | Read canvas diagnostics as a JSON string: effective mode, visible page bounds/range, native extent/viewport/offset, preview count/bytes, layout/render/request/delivery counters and gesture/inertia state. See the field contract below. |
| `studioPagesView()`                                       | Read native Pages ListBox diagnostics as a JSON string: realization, selected index, extent/viewport/offset, inertia/chaining configuration, and source/reveal/render counters. Returns `null` when the list is unmounted. |
| `studioSetViewport(width, height)`                        | Set the usable `#out.clientWidth` and `#out.clientHeight` in CSS pixels, after safe-area insets. This is the preferred adaptive-layout entry point.                                                                                                  |
| `studioResize(width)`                                     | Legacy width-only update that retains the current height; it does not infer a new height from the browser.                                                                                                                                           |
| `studioDismiss()`                                         | Return whether one visible presentation level consumed dismissal: navigation, supporting panel, or focus mode. It does not itself cancel a document operation.                                                                                       |
| `studioWorkspaceState()`                                  | Read workspace diagnostics as a JSON string: `width`, `height`, `sizeClass`, `phone`, `shortHeight`, `destination`, `task`, `panel`, `panelVisible`, `panelPresentation`, `navigationPresentation`, `navigationWidth`, `navigationOpen`, `navigationOverlayOpen`, `focus`, `expandedPanel`, `pageLayout`, and `showCover`. |
| `studioSetAppearance(preference, systemDark)` | Apply the native appearance state. `preference` is `system`, `light`, or `dark`; `systemDark` is the browser-resolved system preference. The host appearance adapter calls this before and after native initialization. |
| `studioAppearance()` | Read a JSON string containing `preference`, `effective` (`light` or `dark`), and `systemDark`. This is separate from document snapshots and history. |
| `studioState()`                                           | Read the current native UI snapshot as a JSON string.                                                                                                                                                                                                |
| `studioLayout()`                                          | Read a JSON array of retained-control records with `name`, `text`, `type`, `x`, `y`, `width`, and `height`. Records are effectively visible and have positive bounds; bounds are local to the native top level mounted in `#out`. Button records additionally expose `icons`, an array of arranged visible native PathIcon rectangles in the same coordinate system (null for other controls).                    |
| `studioImageBounds()`                                     | Read the displayed image's local `{x,y,width,height}` as a JSON string, including fit, pan, and zoom; the JSON value is `null` when hidden or empty.                                                                                                 |

The runtime is available as `globalThis.pdfStudio`. Parse the JSON-returning exports with
`JSON.parse`. Diagnostic reads do not change document selection, content, or view state.
The command receiver is `globalThis.pdfStudioHost.dispatch(command)`, accepting a command
object or serialized JSON. Native controls send serialized JSON. The host also exposes
`snapshot()`, returning the serializable view snapshot directly as an object, and the
provider-neutral `storage` API described in [storage.md](../../docs/storage.md).

### Workspace navigation and presentation

Navigation is native presentation state. `studioWorkspaceState()` describes it; these fields
are not writable document fields for `studioSetState`, and route names are not host commands.
The global destination keys are:

| Destination | Native navigation ID | Purpose |
| --- | --- | --- |
| `home` | `nav-home` | Open, create, scan, restore, or resume a document. |
| `files` | `nav-files` | Browse this browser or a connected storage location. |
| `tools` | `nav-tools` | Search the complete task catalog. Choosing a document task opens Document. |
| `document` | `nav-document` | The retained document canvas and contextual task drawer. |
| `settings` | `nav-settings` | Application appearance, scan-tool detail, and workspace guidance. Settings is a native navigation footer item. |

Document navigation groups are visible only in the Document destination. Their keys are
`edit`, `annotate`, `comments`, `forms`, `sign`, `adjust`, `ocr`, `pages`, `view`, and `export`;
the native IDs are `nav-` followed by the key. `task` retains the active editing task.
`panel` retains optional drawer intent, including `tools` and `document` for the task catalog
and document-actions drawer. It can remain non-null while the drawer is temporarily hidden.
Use `panelVisible` and `panelPresentation` to determine the current presentation. Docked
drawers use `right`; temporary drawers use `side-sheet` or `bottom-sheet`; a hidden drawer
reports `none`. All tasks share the same drawer side and one retained canvas.

| Navigation diagnostic | Meaning |
| --- | --- |
| `navigationPresentation` | `expanded` for pinned labeled navigation, `compact` for a compact rail, `overlay` for phone navigation, or `hidden` during focus mode. |
| `navigationWidth` | Space allocated beside the content: 224 CSS pixels when expanded, 56 when compact, and 0 for overlay/hidden. An open transient menu does not add to this value. |
| `navigationOpen` | Effective open state: true for either pinned expanded navigation or an open transient menu. |
| `navigationOverlayOpen` | True only while transient navigation covers the workspace. Use this field when checking modal input ownership. |

Wide windows (at least 1280 CSS pixels) initially use labeled navigation. The header toggle
switches the wide-desktop compact preference independently of transient menu state. Medium
windows use the compact rail. Phone layouts (width below 640 CSS pixels, or height below 500
with width below 1000) use an overlay. Resizing changes presentation without changing
document history, task intent, or the retained canvas.

Opening transient navigation temporarily hides the task drawer and mobile taskbar. Drawer
intent and the selected navigation item remain stable; dismissing the menu restores the
drawer. For example, these diagnostic fields can describe an open compact-rail menu over
an existing Comments task:

```json
{
  "destination": "document",
  "task": "edit",
  "panel": "comments",
  "panelVisible": false,
  "panelPresentation": "none",
  "navigationPresentation": "compact",
  "navigationWidth": 56,
  "navigationOpen": true,
  "navigationOverlayOpen": true
}
```

The mobile taskbar uses `task-tools`, `task-pages`, `task-comments`, and `task-view`.
The document header's `document-actions` button exposes rename (`document-name`),
`document-new`, `document-open`, `document-import`, `document-camera`, `document-save`, and
`document-export`. `document-title` is a read-only title element, not a TextBox. Native file-opening
actions and opening a project through Files return to the document canvas with the drawer
closed. Global destinations do not show document-header actions or the export command. While drawing,
`active-tool` exposes the current annotation tool through its accessible name and opens its
options; the selected tool remains authoritative in the host snapshot.

Settings owns `settings-appearance` and `settings-experience`. They send the existing
`appearance` and `ui-mode` host commands; the View drawer is limited to document display and
navigation. To change user appearance, dispatch `{type:"appearance", value:"dark"}` (or
`light`/`system`) through the host so the browser adapter updates persistence, CSS, and native
controls together. Calling `studioSetAppearance` directly updates the native runtime only.

Entering a visible Edit PDF or Forms drawer lazily requests `pdf-inspect` when an original
PDF source is available and the host is idle. The request is guarded by immutable source
identity and page index. A failed request does not repeat on render or merely reopening the
drawer; the visible Refresh action explicitly retries. A new source revision, page selection,
or history transition can initiate a new request. Hidden drawers and global destinations do
not initiate inspection, and late results remain subject to the host's source/epoch checks.

### Viewport and coordinate ownership

`setupViewport(runtime, stage)` measures the actual stage after CSS applies safe-area
padding. It coalesces window, visual viewport, and ResizeObserver changes and sends only
changed dimensions. Software-keyboard and browser-chrome changes can therefore alter both
layout dimensions. Browser pinch scale is normalized so page magnification does not also
shrink the responsive workspace. The returned `refresh()` schedules measurement;
`dispose()` removes listeners, disconnects observers, and cancels pending work.

Runtime layout and image rectangles use **local `#out` coordinates in CSS pixels**, not
document-global or browser-client coordinates. For a DOM pointer action, add
`document.getElementById('out').getBoundingClientRect().left` and `.top` to the local point.
Safe-area padding and visual viewport offsets make this translation necessary even when
the stage fills the usable browser area. Do not multiply viewport dimensions or diagnostic
rectangles by `devicePixelRatio`; FerroUI owns device-pixel rendering. A control record's
bounds do not establish that it is inside its scroll clip or unobscured by another control.

### Multipage view and preview ownership

The snapshot's `pageLayout` is `single`, `continuous`, `facing` or `grid`; `showCover`
positions the cover on a separate right-hand page in facing mode. `pages[].width` and
`pages[].height` describe processed display geometry, including rotation and crop. They
are independent of saved PDF page objects. Layout, cover choice and zoom remain view
preferences, outside document history.

The native `DocumentCanvas` is the **direct content** of `document-scroll`, a FerroUI
ScrollViewer. Keep this relationship when embedding: the presenter discovers the canvas's
`IScrollable`/`ILogicalScrollable` contract from its content. The physical canvas remains
viewport-sized while its logical extent describes the full document. Native scrollbars,
wheel/trackpad input, touch scrolling and inertia share that offset; scroll chaining is
disabled. Ctrl/Cmd-wheel and pinch retain page-anchored zoom, and annotation/crop captures
remain under canvas control. The browser does not supply a second document scroll surface
or a separate momentum loop.

With canvas keyboard focus, PageUp/PageDown move the viewport in Continuous, Facing and
Grid; Home/End move to the native scroll extent's beginning/end. They leave the selected
editing page unchanged. Single mode retains previous/next-page and first/last-page selection.
The page-navigation footer reports the current visible range in multipage views, independently
of the selected editing page, and its previous/next buttons navigate from that reading position.
Scrolling updates this small native footer without replacing the document snapshot.

`previewRevision` is a monotonically increasing JavaScript-safe integer. Increment it when
the document object changes, including undo/redo and opening another project; keep it stable
for selection, scrolling and view changes. The native canvas emits `view-pages` with the
current revision and at most twelve `{id, maxSide}` requests. An optional `cached` array carries
at most twelve page IDs currently resident in the native preview cache. That inventory is
authoritative when supplied: an evicted ID must invalidate its previous delivered-resolution
record. Omitting it preserves compatibility with the older viewport-only scheduling behavior.
The host processes requests sequentially, prioritizes the most recently requested viewport,
and delivers RGBA through `studioSetPagePreview`. The reference `PagePreviewScheduler` discards
late results from old documents and retains bounded resolution metadata, not a second RGBA
cache. Gallery thumbnails remain the immediate fallback while readable previews load.

Native multipage storage enforces **both** a twelve-bitmap limit and a **64 MiB decoded-pixel
limit** (`67,108,864` bytes), evicting least-recently-used entries until both hold. Each side is
limited to 1200 pixels. These limits exclude the active preview, gallery thumbnails and renderer
overhead. The reference controller separately bounds its active preview to 1500 pixels per
side and fits gallery thumbnails inside 130 × 195 pixels while preserving aspect ratio;
`studioSetPreview` retains its existing 8192-pixel API limit.

The host's `pixelBytes` helper preserves an existing typed array's exact buffer, byte offset
and byte length when creating the byte view passed to the runtime. This removes redundant
JavaScript typed-array copies; it does **not** make the Wasm/native bitmap boundary zero-copy.
Thumbnail delivery updates the shared cache and notifies mounted Pages rows for that ID.
It invalidates the canvas only when a visible page is using that thumbnail as its fallback.
Offscreen delivery does not rebuild geometry, repaint the document, replace the list source,
reveal selection or rebuild the shell.

`studioPageView().visible` bounds use local **DocumentCanvas** coordinates, while
`studioLayout()` and `studioImageBounds()` use the `#out` coordinate system. Add the canvas
origin from `studioLayout()` when translating a multipage rectangle to the stage. Continuous
scrolling may place the selected page outside the viewport. `studioImageBounds()` still
returns that selected page's rectangle; it does not imply the page is currently visible.

Clicking another page selects it before an annotation can be created or moved there. The
active page remains the annotation-editing target in all layouts. Grid double-click opens
single-page editing. Crop, camera and original comparison temporarily force single mode
without overwriting `pageLayout`. The drawer expansion control updates presentation only;
expanded docked drawers preserve at least 360 logical pixels for the document.

`studioPageView()` reports these read-only fields (indices are zero-based):

| Fields | Meaning |
| --- | --- |
| `backend`, `mode`, `totalPages`, `selectedIndex`, `revision` | Native backend `ferroui-logical-scroll`, effective mode and document identity/selection context. |
| `scrollX`, `scrollY`, `viewportWidth`, `viewportHeight`, `extentWidth`, `extentHeight` | Native logical scroll metrics in pixels. |
| `visible`, `firstVisibleIndex`, `lastVisibleIndex` | Visible page records and range; each record has ID, index and local canvas bounds. Single mode uses an empty `visible` array and the selected index for its range. |
| `cachedPages`, `cachedBytes`, `cacheLimit`, `cacheByteLimit` | Current readable-preview cache occupancy and both enforced limits. |
| `layoutBuilds`, `renderedPages`, `previewRequests`, `previewDeliveries`, `scrollUpdates` | Geometry-build counter, last rendered page count, emitted request counter, accepted native preview-delivery counter, and native offset-update counter. |
| `thumbnailInvalidations` | Canvas repaint requests caused by a thumbnail that is currently a visible fallback; offscreen and higher-resolution resident pages are excluded. |
| `gestureActive`, `inertiaActive`, `gesturesEnded` | Observed native scroll gesture/inertia state and completed-gesture counter. |

Counters belong to the retained canvas lifetime; they are not document-history entries or
performance guarantees. Reading diagnostics does not force layout, preview delivery or scrolling.

### Virtualized Pages list

`pages-scroll` is a native ListBox with a finite viewport, a VirtualizingStackPanel, and a
recycling data template. Its cache extends half a viewport above and below visible rows
(`cacheLength: 0.5`). Its internal ScrollViewer retains the standard theme's
`PART_ScrollViewer` name; `pages-scroll` identifies the finite ListBox for viewport-scoped
interaction. Do not wrap the list in another unbounded scroll surface. Row controls are created when realized, retaining
`page-{id}` for page selection and `select-{id}` for the separate batch checkbox.

The fixed header contains `select-all` and `page-options`. The latter toggles a compact
Page actions view in `page-actions-scroll`, containing the existing page-operation IDs and
`page-details`/`page-name`. Back to pages restores the retained list and scroll position.
Checkbox commands come from clicks, not recycled property assignment. Selected-page identity
changes request native reveal; metadata and thumbnail changes preserve the item source.

`studioPagesView()` reports `visible`, `count`, `virtualizing`, `cacheLength`, `realizedCount`,
`realizedIndices`, `firstRealizedIndex`, `lastRealizedIndex`, and `selectedIndex`, plus native
`offset: {x,y}`, `extent: {width,height}` and `viewport: {width,height}`. Indices are zero-based;
an empty realized range uses `null` first/last indices. `inertia` and `chaining` report native
configuration. `sourceRevision`, `selectionReveals` and `rowRenders` are counters for that mounted
list, useful for detecting source resets or unnecessary work during thumbnail delivery. Reading
this export does not realize offscreen controls or change selection.

See [multipage workspace](../../docs/multipage-workspace.md) for layout and input details.

### Keyboard dismissal

Escape is routed through native controls first. TextBox editing and an open ComboBox
dropdown retain their own handling. DocumentCanvas and the shell root handle an unconsumed
Escape outside text editing: dismiss one visible workspace level, then cancel camera,
crop, or shape creation, or clear selection when no workspace layer remains. A panel
hidden by an active operation or navigation overlay is not a dismissal target. Pinned expanded
navigation is not dismissible: `navigationOpen:true` alone does not mean Escape should close it.

The browser key listener returns when `event.defaultPrevented` is true to avoid repeating
native handling. For unprevented Escape outside editing, its fallback calls
`studioDismiss()` before existing camera/crop/annotation handling. Embedders should preserve
that native-first routing and use the boolean return when requesting presentation dismissal.

## Commands

All commands carry `type`. These have no additional fields: `new-document`, `import`, `camera`, `camera-capture`,
`camera-switch`, `camera-close`, `undo`, `redo`, `duplicate`, `delete`, `auto-crop`, `auto-enhance`,
`reset`, `add-blank`, `sample`, `auto-deskew`, `crop-cancel`, `select-all`, `apply-to-all`, `remove-annotations`, `ocr`,
`export`, `export-selected`, `export-png`, `save-project`, `open-project`, `auto-prepare`,
`scan-analyze`, `crop-reset`, `comments-import`, and `comments-export`.

| Type                                        | Additional fields                                                                                                                                                                                                                                                         |
| ------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `rename-document`, `rename-page`            | `value`: text                                                                                                                                                                                                                                                             |
| `select-page`                               | `id`: page ID                                                                                                                                                                                                                                                             |
| `select-page-toggle`                        | `id`: page ID; `value`: boolean                                                                                                                                                                                                                                           |
| `move-page`                                 | `direction`: -1 or +1                                                                                                                                                                                                                                                     |
| `rotate`                                    | `degrees`: 90                                                                                                                                                                                                                                                             |
| `tool`                                      | `tool`: `select`, `pan`, `crop`, or an annotation kind listed below                                                                                                                                                                                                       |
| `appearance` | `value`: `system`, `light`, or `dark`; a persistent application preference outside document history. |
| `ui-mode`                                   | `value`: `guided` or `advanced`                                                                                                                                                                                                                                           |
| `zoom`                                      | `value`: fit-relative factor, 0.25–8                                                                                                                                                                                                                                      |
| `page-layout`                               | `value`: `single`, `continuous`, `facing`, or `grid`; persisted separately from document history.                                                                                                                                                                         |
| `view-cover`                                | `value`: boolean; show the first page separately in facing mode.                                                                                                                                                                                                          |
| `view-pages`                                | `revision`: current safe integer; `pages`: up to twelve `{id, maxSide}` requests generated by the native visible-page canvas; optional `cached`: up to twelve currently resident native preview IDs. |
| `compare`                                   | `value`: show unprocessed original                                                                                                                                                                                                                                        |
| `crop-change`, `apply-crop`                 | `points`: four normalized clockwise points, TL/TR/BR/BL                                                                                                                                                                                                                   |
| `crop-aspect`                               | `value`: auto, a4, a4-landscape, letter, or letter-landscape                                                                                                                                                                                                              |
| `crop-margin`                               | `value`: normalized margin adjustment; the visible expand/inset actions use +0.02/-0.02                                                                                                                                                                                   |
| `preset`                                    | `value`: `original`, `auto`, `grayscale`, `bw`, or `color`                                                                                                                                                                                                                |
| `adjust`                                    | `key`, `value`: brightness/contrast/saturation/temperature/tint/highlights/shadows -100–100; shadow/denoise/sharpen/localContrast/whiteBalance 0–100; deskew -15–15 degrees; exposure -200–200 (hundredths of EV); gamma 50–200 (%); lens -10–10 (coefficient × 100)      |
| `export-option`                             | `key`, `value`: `paper` (A4, A3, A5, Letter, Legal, original), `orientation` (auto, portrait, landscape), `dpi` (72–600), `quality` (40–100), `margins` (0–30 mm), `pageNumbers`/`flattenAnnotations` (boolean), `format` (jpeg/png), `author`, `subject`, or `watermark` |
| `text-option`                               | `key`, `value`: `text`, `contents`, `author`, `stamp`, `color` (CSS hex), `fill` (CSS hex/null), `opacity` (0–1), `width` (points), or `size` (6–96 pt)                                                                                                                   |
| `ocr-option`                                | `key`: language; `value`: eng, pol, or eng+pol                                                                                                                                                                                                                            |
| `annotate`                                  | `kind`: note, text, or stamp; `point`: normalized position                                                                                                                                                                                                                |
| `annotate`                                  | `kind`: text-box, callout, line, arrow, rectangle, ellipse, highlight, underline, strikeout, squiggly, or redact; `points`: start/end                                                                                                                                     |
| `annotate`                                  | `kind`: ink, polygon, or polyline; `points`: normalized vertices                                                                                                                                                                                                          |
| `annotation-select`                         | `id`: annotation ID or null; optional `pageId` for cross-page comments                                                                                                                                                                                                    |
| `annotation-move`                           | `id`, `delta`: normalized `[dx,dy]`; one command at gesture end                                                                                                                                                                                                           |
| `annotation-resize`                         | `id`, `bounds`: normalized `[x,y,width,height]`; one command at gesture end                                                                                                                                                                                               |
| `annotation-update`                         | `id`, `patch`: explicit model fields; annotation `size` and `width` retain their normalized model units                                                                                                                                                                   |
| `annotation-delete`, `annotation-duplicate` | `id`                                                                                                                                                                                                                                                                      |
| `annotation-reply`                          | `id`, `contents`, `author`                                                                                                                                                                                                                                                |
| `annotation-resolve`                        | `id`, `value`: resolved boolean                                                                                                                                                                                                                                           |

`annotation-reply-update` accepts `id`, `replyId`, and a `patch` containing optional
`author`/`contents`, with optional `expected` values for optimistic conflict detection and
`coalesce` for explicitly continuous editing. `annotation-reply-delete` accepts `id` and
`replyId` and removes the selected reply and its descendants. Native reply drafts commit
one undoable update when Save is chosen. See the [reply editing contract](../../docs/reply-editing.md).

Crop gestures are validated for convexity locally; the processing core still validates geometry
at the trust boundary. Source originals stay in the host. Every image sent to the UI is a bounded
preview; exporting must render from the original at the requested DPI.

## Review and canvas ownership

`annotations` contains the selected page's model objects plus derived `bounds`.
`comments` contains document-wide review entries with `pageId`, `pageName`, and zero-based
`pageIndex`. `selectedAnnotationId` controls the native selection adorner. The model preserves
`point`, `points`, multi-stroke `paths`, markup `quads`, and `callout` vertices. Move and resize
commands must use the shared core helpers so all geometry and text sizing move together.
Creation/modification timestamps are ISO-8601 strings. Missing fields take the Rust defaults.

`previewIncludesAnnotations` is true: the host's Canvas2D/PDF appearance implementation owns
annotation rendering. The Rust canvas draws transient geometry during manipulation and commits
once at release; it never silently changes the source image. Two touch contacts pan and zoom;
one contact uses the selected tool. Crop edges move along their screen-space normal, and crop
translation/keyboard input retain convexity. Polygon/polyline completion is available through
visible Finish/Cancel controls, double click, Enter and Escape.

New-annotation drafts use `annotationText`, `annotationContents`, `annotationAuthor`,
`annotationStamp`, `annotationColor`, `annotationFill` (`none` for transparency),
`annotationOpacity`, `annotationWidth` (points), and `annotationSize` (points).
`workspaceMode` persists Guided/Advanced preference. `scanReport` can include `summary`,
`warnings`, `confidence`, `skewDegrees`, `shadowRange`, and `paperBrightness`.

## Storage workspace

`storage` is the provider-neutral manager snapshot: providers and boolean capabilities,
activeProvider, folder/breadcrumbs, items, selectedId, query, canLoadMore, busy, progress, status,
and error. OAuth provider `mode` is `oauth`; other modes are `workspace`, `directory`, or
`picker`. Provider modes and capabilities control visible operations. Tokens never enter the
Rust UI state.

| Type                                                                                                       | Additional fields                                                                                 |
| ---------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------- |
| `storage-select-provider`                                                                                  | `value`: provider ID                                                                              |
| `storage-configure`                                                                                        | `providerId`, public `clientId`, optional Microsoft `tenant`                                      |
| `storage-connect`, `storage-disconnect`, `storage-refresh`, `storage-up`, `storage-more`, `storage-cancel` | None                                                                                              |
| `storage-search`                                                                                           | `value`: query                                                                                    |
| `storage-open`, `storage-select`                                                                           | `id`: item/folder ID                                                                              |
| `storage-create-folder`                                                                                    | `name`                                                                                            |
| `storage-rename`                                                                                           | `id`, `name`                                                                                      |
| `storage-move`                                                                                             | `id`, `parentId`: destination selected through the folder browser                                 |
| `storage-delete`                                                                                           | `id`: sent after visible confirmation                                                             |
| `storage-save-pdf`, `storage-save-project`                                                                 | Optional `name`, `copy`; confirmed replacement additionally sends `existingId` and `replace:true` |

Ordinary Save retains the manager's optimistic revision checks. Save a copy explicitly keeps
the previous item, and Replace selected file requires a separate confirmation. Provider
connections and file operations remain host responsibilities.
