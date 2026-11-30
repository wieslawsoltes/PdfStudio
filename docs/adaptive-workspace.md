# Adaptive Fluent workspace

Pdf Studio uses one native FerroUI NavigationView, the standard WinUI 3 control templates,
and shared application spacing and typography. The browser hosts the renderer and platform
adapters; application navigation, forms, menus and task drawers remain FerroUI controls.
The [Fluent workspace design](fluent-workspace.md) describes the shared visual and workflow
principles. This document records the implemented presentation policy and embedding contract.

## Navigation and retained document state

The shell has five application destinations:

| Destination | Purpose                                                                                |
| ----------- | -------------------------------------------------------------------------------------- |
| Home        | Open or create a document, continue the current document, or try an authored sample.   |
| Files       | Browse a storage location and save/open editable projects or PDF copies.               |
| All tools   | Search grouped document tasks and choose the next action.                              |
| Document    | Read, edit, annotate, organize and export the current document.                        |
| Settings    | Set application appearance and scan-tool detail; inspect saving and keyboard guidance. |

Document tasks appear in grouped navigation only while Document is active. A single selected
navigation item identifies the current destination or task. Settings occupies the navigation
footer. Home, Files, All tools and Settings have a destination header; they do not retain the
document title editor, Export PDF action, document toolbar or mobile task shortcuts.

On a wide desktop, the navigation pane shows labels by default. It can be collapsed to the
compact rail. That choice remains presentation state for the current application session and
survives destination changes and resizing; it is not a browser-persisted preference. Narrower
desktops use a compact rail and a temporary expanded navigation surface. Phones use an overlay.

Opening navigation temporarily hides a task sheet and the mobile taskbar while retaining their
intent. Dismissing navigation restores the task sheet. The document canvas is disabled while a
navigation overlay or temporary task sheet owns input. Two modal surfaces are not presented
simultaneously.

The host remains the sole owner of document contents, history, processing and storage.
`workspace.rs` owns presentation intent; `shell.rs` maps that intent to the retained tree.
Resizing never changes pages, annotations, the selected editing tool or undo history. Closed
drawers stay closed. The named `DocumentCanvas` stays at one stable position in the tree across
destinations and sizes inside the native `document-scroll` ScrollViewer, retaining its preview
buffers, pan/zoom state and pointer interaction. Its physical control is viewport-sized; native
logical-scroll metrics represent the full document extent.

## Document workflow

Importing a PDF, image, project or blank page starts on the reading canvas with no task drawer.
Selecting a document task opens one drawer on the right on a sufficiently large viewport.
Smaller viewports use the same controls in a bounded bottom or side sheet. Closing the drawer
returns its space to the document and preserves the selected task/tool.

Edit PDF and Forms inspect an available source automatically when their drawer becomes visible.
Inspection follows source/page changes, including undo/redo, and is gated while loading, after
an error, or when details are already current. Explicit Refresh remains available. Hidden task
intent and other application destinations do not start inspection work.

The title button opens **Document actions** for naming the document, importing pages, opening
a project, camera capture, creating a new document and saving a copy. Labels distinguish
**Export PDF** from **Save project** throughout the app. Export PDF creates the shareable PDF;
Save project retains editable source assets and recipes in a `.pdfstudio` file. Files provides
provider-aware save destinations. See [editing-workspace.md](editing-workspace.md) for the
original-document save and composed-output boundaries.

The document toolbar contains selection, the current tool or pan, undo/redo, the task drawer
toggle and focus mode. Crop is shown with the Scan task. When an annotation tool is active,
its icon and accessible name remain in the toolbar and reopen its options. There is no
second global command row or duplicated right-side utility rail.

Annotation tools begin with a native tool selector and Note, Highlight and Ink shortcuts.
The full drawing/markup catalogue is in **All drawing and markup tools**. Selecting a tool on
a phone dismisses its sheet so the next pointer gesture can act on the page. Selecting the
already-active tool also returns to the canvas. Tool choices do not add document-history entries.

On phones, the four bottom shortcuts are **Tools**, **Pages**, **Comments** and **View**. Tools
opens the same task catalogue used elsewhere, including Edit PDF, Forms, E-sign, Scan, Annotate
and OCR. Page selection closes the Pages sheet. View opens page layout, zoom and navigation.
Application appearance and Essential/Detailed scan detail belong to Settings, independent of the
current document and its history.

The Pages drawer reserves its body for a virtualized thumbnail list. A fixed compact header
contains counts, Select all and **Page actions**. Page actions opens a bounded action view;
**Back to pages** returns to the retained list. Batch checkboxes remain separate from page
selection, and selecting a different editing page requests native selection reveal. The list
does not jump back to the current page as thumbnails arrive.

## Exact adaptive policy

All dimensions are logical CSS pixels after safe-area padding. `AdaptiveLayout` derives the
presentation from the measured viewport, not a device name or user-agent string.

| Property                   | Implemented condition                                                            |
| -------------------------- | -------------------------------------------------------------------------------- |
| Short height               | `height < 500`                                                                   |
| Phone presentation         | `width < 640`, or `height < 500` and `width < 1000`                              |
| Default labeled navigation | Not phone/focus, `width >= 1280`; 224 pixels reserved                            |
| Compact navigation         | Other non-phone/focus windows, or a user-collapsed wide pane; 56 pixels reserved |
| Overlay navigation         | Phone; no permanently reserved navigation width                                  |
| Hidden navigation          | Focus mode                                                                       |
| Docked task drawer         | Not phone, `width >= 760`, and `height >= 560`                                   |
| Temporary task sheet       | Any layout that does not meet the docking condition                              |
| Size-class labels          | Phone; otherwise tablet below 1024, desktop below 1440, wide at 1440 or above    |

Size-class labels do not imply docking. For example, a tablet-width window shorter than
560 pixels uses a temporary sheet. Invalid/nonpositive dimensions fall back to 1280 × 900;
positive values are capped at 16384. The public viewport setter rejects invalid/nonpositive
measurements before updating native state.

### Chrome allocation

| Area                     | Allocation                                                                             |
| ------------------------ | -------------------------------------------------------------------------------------- |
| Header                   | 56 pixels; 48 in focus or short-height layouts                                         |
| Document toolbar         | 48 pixels outside focus or an active crop/drawing operation                            |
| Page navigation          | 44 pixels; suppressed below 500 pixels viewport height                                 |
| Status                   | 24 pixels on desktop/tablet, 20 on phones; hidden in focus and short-height layouts    |
| Mobile task row          | 60 reserved pixels while editing outside focus and active operations; 56-pixel buttons |
| Operation completion row | 56 pixels for crop, camera or multi-point drawing completion                           |

The mobile task row is hidden behind an open navigation overlay. A short-height task sheet
also uses that space; below 240 pixels height it additionally hides the application header so
its own close button and input remain reachable. Closing the sheet restores the ordinary chrome.
View remains reachable from navigation, the document menu and the mobile View shortcut when
the secondary page bar is hidden.

The status footer follows the active destination while retaining global errors and in-progress
feedback. Document page counts appear in Document, so a prior scan result or page count does not
remain beneath unrelated Home, Files or Settings content.

### One supporting panel

Every docked task drawer uses the right side. Its normal width is 34% of the space remaining
after navigation, clamped to 292–360 pixels. Expanded drawers use a bounded 54% share, up to
680 pixels, while reserving at least 360 pixels for the document. Temporary desktop drawers
expand to at most 640 pixels; phone sheets remain bounded by the usable surface.

Portrait phone sheets use the full available width. Short-height or non-phone temporary sheets
use up to 380 pixels. Normal sheet height is 78% of the workspace body, clamped to 240–620 pixels
and bounded by available height; short-height sheets use the available body. Native ScrollViewers
own content scrolling. There is one visible inspector and one close/expand header.

Most task content uses the drawer's `inspector-scroll`. Pages owns its bounded `pages-scroll`
ListBox instead of nesting that list inside another ScrollViewer. The standard native template
keeps its internal `PART_ScrollViewer` name. The list uses a VirtualizingStackPanel, recycling data template, half-viewport
cache on each side, inertia enabled and scroll chaining disabled. Only realized rows have
controls and thumbnail subscriptions. Metadata changes reuse the item source; page identity or
order changes replace it. The alternate `page-actions-scroll` shares the same bounded body and
keeps all page operations reachable in short-height layouts.

The Files destination adapts independently: when its usable content is at least 900 pixels wide,
browsing and contextual actions have separate columns and scroll owners. The file list uses
`files-scroll`; the current-document and selected-file actions use `files-details-scroll`.
Narrow layouts use one `files-scroll`, put selected-file actions beside the selection, and keep
current-document save actions in the **Save current document** expander. Selecting a storage
provider loads that provider's configuration draft rather than carrying another provider's values.

### Operations, dismissal, and focus

Crop, camera and polygon/polyline operations provide explicit completion/cancel actions and a
focused document surface. Escape first respects the native control owning keyboard focus. A
reply editor cancels its local draft before the containing Comments drawer closes. Otherwise,
dismissal unwinds one presentation level: temporary navigation, visible task sheet/drawer, focus
mode, then an active host operation. Hidden pane intent cannot consume Escape.

Focus mode hides navigation, drawers and secondary chrome. Exiting focus restores the prior
pane intent. Opening/closing a temporary surface moves keyboard focus to its visible close
button or back to the retained canvas. Navigation handlers read the current viewport at invocation
time rather than capturing the layout that existed when the control was first mounted.

### Document scroll ownership

`document-scroll` owns scrollbars, wheel/trackpad movement and native touch inertia. The canvas
implements `IScrollable`/`ILogicalScrollable` with pixel-based extent, viewport and offset,
while retaining a viewport-sized drawing surface and drawing only visible page records.
It publishes complete metric updates under a feedback guard, so native offset coercion does
not overwrite a newly anchored view. Drawer/window reflow preserves the multipage viewport's
document anchor.

Ctrl/Cmd-wheel and pinch zoom keep their page anchor. Annotation drawing/manipulation, crop
handles and mouse pan explicitly own their captures. A temporary task sheet or navigation
overlay disables the document scroll host and canvas; captured editing gestures also reject
native scroll updates. Ordinary touch scrolling uses FerroUI's recognizer and momentum rather
than a separate application timer. Scroll chaining is disabled, so reaching a document/list edge
does not scroll the surrounding application page.

With canvas focus, PageUp/PageDown move the viewport in Continuous, Facing and Grid, and
Home/End use the native scroll beginning/end. Single mode retains page-selection navigation.
The document page bar subscribes to the visible reading range without updating the host snapshot
or rerendering the full shell. Its previous/next actions navigate from that range and explicitly
reveal the destination, including an already-selected editing page that has scrolled out of view.

Thumbnail arrival is a targeted presentation update: the cache changes, the canvas is
invalidated, and any mounted Pages row for that identity refreshes. It does not replace the
workspace snapshot or ItemsSource and does not request selection reveal.

## Browser viewport integration

`web/lib/viewport.js` exports `setupViewport(runtime, stage)`, also exported from the bundled
host. Startup installs it after `runMain` and before `pdfstudio:ready`.

The adapter measures the browser frame, writes the CSS viewport variables, and reads
`#out.clientWidth/clientHeight`. CSS applies `env(safe-area-inset-*)` once before measurement.
The adapter passes usable dimensions to `studioSetViewport(width, height)`; `studioResize(width)`
is the older-runtime fallback. FerroUI owns device-pixel scaling, so the adapter does not multiply
logical dimensions by `devicePixelRatio`.

Window/visual-viewport resize and scroll, orientation changes and stage ResizeObserver events
coalesce into one animation frame. Unchanged dimensions do not notify Rust again. At normal scale,
visual viewport offsets and height follow browser chrome and software-keyboard geometry. Pinch
measurements are normalized by pinch scale; browser pinch panning does not additionally shrink
the native layout. The body is fixed and bounded, with document scrolling inside FerroUI.

`refresh()` schedules measurement. `dispose()` removes listeners, disconnects observers and
cancels queued work. Hidden pages suspend pending work; BFCache restoration measures the current
frame. Real page exit and startup failure dispose the bridge. Emulation does not replace physical
iOS/Android verification of browser chrome, keyboards, camera permissions or file pickers.

## Embedding, commands, and diagnostic exports

The native `pdf-studio-ui` API exposes `create_view`, `install_command_handler`, `set_state`,
`set_viewport`, legacy `resize`, `dismiss`, `workspace_state`, `image_bounds`, `page_view_state`,
`pages_view_state`, and separate pixel-buffer preview/thumbnail setters. Native command dispatch
updates presentation intent before calling the host handler; it does not create another document model.

| API                                        | Contract                                                                                                                                                     |
| ------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `pdfStudioHost.dispatch(command)`          | Accept a command object/JSON string; existing file, PDF, review, signing and storage actions retain their command contracts.                                 |
| `pdfStudioHost.snapshot()`                 | Return the host snapshot as an object.                                                                                                                       |
| `runtime.studioSetState(json)`             | Apply a complete UI snapshot; pixel buffers use separate exports.                                                                                            |
| `runtime.studioSetViewport(width, height)` | Update usable logical viewport dimensions.                                                                                                                   |
| `runtime.studioResize(width)`              | Compatibility width update retaining current height.                                                                                                         |
| `runtime.studioDismiss()`                  | Report whether one visible presentation level consumed dismissal.                                                                                            |
| `runtime.studioWorkspaceState()`           | JSON presentation diagnostics: viewport/size class, destination/task, pane intent/visibility/presentation, focus, expanded-panel state and navigation state. |
| `runtime.studioState()`                    | Native UI snapshot as JSON.                                                                                                                                  |
| `runtime.studioLayout()`                   | Visible positive-sized retained controls: name, text where available, type and bounds.                                                                       |
| `runtime.studioImageBounds()`              | Displayed document image bounds as JSON, or `null`.                                                                                                          |
| `runtime.studioPageView()`                 | Canvas mode, visible bounds, native extent/viewport/offset, preview count/bytes and layout/render/request/gesture diagnostics.                                  |
| `runtime.studioPagesView()`                | Pages ListBox realization, native extent/viewport/offset, selected index, inertia/chaining, source revision and row/reveal counters; `null` before mounting. |

Navigation diagnostics distinguish `navigationPresentation` (`expanded`, `compact`, `overlay`,
`hidden`), reserved `navigationWidth`, effective `navigationOpen`, and transient
`navigationOverlayOpen`. A pinned desktop navigation pane is open without being a modal overlay.
`panel` describes intent; `panelVisible` describes what is actually presented. These distinctions
let embedding hosts and tests observe responsive presentation without changing document state.

Pages-list diagnostics expose `count`, `realizedCount`, `realizedIndices`, first/last realized
indices, `selectedIndex`, `cacheLength`, `offset`, `extent`, `viewport`, `inertia`, `chaining`,
`sourceRevision`, `selectionReveals` and `rowRenders`. These describe the native list itself;
they do not create missing rows or change selection. Document diagnostics identify the backend
as `ferroui-logical-scroll` and distinguish preview-cache size, actual rendered page count and
active native gesture/inertia state.

Diagnostic bounds use native top-level logical coordinates. Browser consumers should account
for `#out.getBoundingClientRect()` and any safe-area/visual-viewport offset. Runtime JSON exports
need `JSON.parse`; the host snapshot is already an object. File pickers still require browser
user activation. See [HOST-CONTRACT.md](../apps/pdf-studio/HOST-CONTRACT.md) for command details.

## Verification and pending rendered checks

The isolated Rust policy tests cover bounded drawers, navigation defaults and collapse intent,
height-aware phone behavior, reading-first document opening, one visible surface, focus restoration,
and invalid viewport data. The page-layout tests separately cover large/mixed-size documents,
visible-row lookup, cover spreads, scrolling and selection reveal.

`tests/browser-smoke.mjs` drives actual retained controls in an isolated Chromium profile. It
checks destination-scoped chrome, native navigation selection, collapse across routes/resizing,
explicit project saving, document-menu file actions, all four mobile shortcuts, one modal surface,
right-side docking, searchable task routes, Files columns, and Settings appearance/detail controls.
An isolated Files scenario edits distinct public Dropbox/OneDrive registration drafts through
native controls, verifies each provider retains its own values, and restores the local fixture
without connecting an account or contacting a provider.
It preserves the PDF import/edit/form/review/export, project round-trip, reply conflict, multipage,
keyboard/touch, and provider-blocked signing checks from the preceding release.

The viewport matrix covers 320×568, 390×844, 844×390, 390×300, 768×1024, 1024×768, 1280×900 and
1600×1000. It checks minimum canvas space, 44-pixel touch targets, reachable controls, retained
document identity and actual painting. Light/Dark/System tests observe real native pixels and
persisted preference reloads. Successful screenshot captures wait for the native 600-millisecond
navigation selection animation to finish; semantic selection is checked separately. Browser
checks must pass against the newly compiled application
before a release is described as rendered-verified; adding a test does not establish its outcome.

The native scrolling refactor additionally needs acceptance evidence for bounded 200–1000-page
list realization, native wheel and scrollbar movement, touch momentum after release, capture
and modal isolation, resize anchoring, and correct batch/page actions after recycling. Targeted
thumbnail updates must preserve source/reveal counters and current scroll position. These are
acceptance requirements, not claims that the new build has already passed them.

[GitHub Actions](https://github.com/wieslawsoltes/PdfStudio/actions) records the exact verified
revision and publishes the screenshots. The deployed
[build-info.json](https://wieslawsoltes.github.io/PdfStudio/build-info.json) identifies the live
application and pinned FerroUI revisions. Refer to [validation.md](validation.md) for release
evidence and remaining real-device/format coverage.

## Multipage document space and expanded drawers

Single, Continuous, Facing and Grid views share the retained canvas. Viewing choices do not
change document history or PDF output. Bitmap previews are bounded and tied to document revision.
See [multipage-workspace.md](multipage-workspace.md) for the reusable page-layout and preview
contract. The adaptive shell supplies that canvas with the space remaining after the single
navigation surface and optional right-side task drawer.
