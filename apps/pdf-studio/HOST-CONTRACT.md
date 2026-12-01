# Browser adapter contract

The browser app is a genuine FerroUI retained control tree rendered through Skia. JavaScript
provides browser capabilities (file pickers, camera, persistence, OCR, and workers); it does not
render the application controls. Import `setupHost` and `setupViewport` from the bundled
`host.js`. Await `setupHost(runtime)` before `runMain`, then install
`setupViewport(runtime, document.getElementById('out'))` after the native tree exists.
Await the returned host's `ready()` callback before announcing `pdfstudio:ready`.
Concurrent `ready()` calls await the same complete initialization. A processing-engine
startup failure is reported without skipping managed-project restoration or workflow
initialization. An unexpected rejected initialization can be retried.
`wwwroot/main.js` is the reference startup sequence. Host changes should be queued to a
microtask instead of re-entering a control event synchronously. See the
[adaptive workspace](../../docs/adaptive-workspace.md) for navigation, layout policy,
viewport lifecycle, and validation scope.

## Exports

| Export                                                    | Purpose                                                                                                                                                                                                                                                                                                                                                                                        |
| --------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `runMain(query)`                                          | Initialize the WinUI theme and browser lifetime in `#out`.                                                                                                                                                                                                                                                                                                                                     |
| `studioSetState(json)`                                    | Apply the camelCase `UiSnapshot` from `crates/pdf-studio-ui/src/state.rs`. Missing fields take defaults.                                                                                                                                                                                                                                                                                       |
| `studioSetPreview(rgba, width, height)`                   | Set the currently visible image, maximum 8192 × 8192; RGBA length must match.                                                                                                                                                                                                                                                                                                                  |
| `studioClearPreview()`                                    | Release the current preview.                                                                                                                                                                                                                                                                                                                                                                   |
| `studioSetThumbnail(id, rgba, width, height)`             | Update one current-page gallery thumbnail; removed page IDs are ignored. The reference host fits thumbnails within 130 × 195 pixels. Delivery refreshes mounted rows for that ID rather than the whole workspace.                                                                                                                                                                              |
| `studioSetPagePreview(id, revision, rgba, width, height)` | Supply one visible-page preview, at most 1200 pixels per side. RGBA length must match. Results for an old revision or removed page are ignored.                                                                                                                                                                                                                                                |
| `studioPageView()`                                        | Read canvas diagnostics as a JSON string: effective mode, visible page bounds/range, native extent/viewport/offset, preview count/bytes, layout/render/request/delivery counters and gesture/inertia state. See the field contract below.                                                                                                                                                      |
| `studioPagesView()`                                       | Read native Pages ListBox diagnostics as a JSON string: realization, selected index, extent/viewport/offset, inertia/chaining configuration, and source/reveal/render counters. Returns `null` when the list is unmounted.                                                                                                                                                                     |
| `studioSetViewport(width, height)`                        | Set the usable `#out.clientWidth` and `#out.clientHeight` in CSS pixels, after safe-area insets. This is the preferred adaptive-layout entry point.                                                                                                                                                                                                                                            |
| `studioResize(width)`                                     | Legacy width-only update that retains the current height; it does not infer a new height from the browser.                                                                                                                                                                                                                                                                                     |
| `studioDismiss()`                                         | Return whether one visible presentation level consumed dismissal: navigation, supporting panel, or focus mode. It does not itself cancel a document operation.                                                                                                                                                                                                                                 |
| `studioWorkspaceState()`                                  | Read workspace diagnostics as a JSON string: `width`, `height`, `sizeClass`, `phone`, `shortHeight`, `destination`, `task`, `panel`, `panelVisible`, `panelPresentation`, `navigationPresentation`, `navigationWidth`, `navigationOpen`, `navigationOverlayOpen`, `focus`, `expandedPanel`, `pageLayout`, and `showCover`.                                                                     |
| `studioSetAppearance(preference, systemDark)`             | Apply the native appearance state. `preference` is `system`, `light`, or `dark`; `systemDark` is the browser-resolved system preference. The host appearance adapter calls this before and after native initialization.                                                                                                                                                                        |
| `studioAppearance()`                                      | Read a JSON string containing `preference`, `effective` (`light` or `dark`), and `systemDark`. This is separate from document snapshots and history.                                                                                                                                                                                                                                           |
| `studioState()`                                           | Read the current native UI snapshot as a JSON string.                                                                                                                                                                                                                                                                                                                                          |
| `StudioWorkflowEngine` | Compiled `ferroui-workflow` facade. Construct with definition JSON, run ID, scope and input JSON; call `send(commandJson, environmentJson)`, `snapshot(environmentJson)`, `checkpoint()`, `report(environmentJson)` and `free()`. Static `restore(definitionJson, checkpointJson, scope)` validates and restores a run. |
| `studioWorkflowMatches(guideId, commandJson)` | Match a tool workflow to its catalog command/subcommand and current native focus guard. Does not execute a command. |
| `studioLayout()`                                          | Read a JSON array of retained-control records with `name`, `text`, `type`, `x`, `y`, `width`, and `height`. Records are effectively visible and have positive bounds; bounds are local to the native top level mounted in `#out`. Button records additionally expose `icons`, an array of arranged visible native PathIcon rectangles in the same coordinate system (null for other controls). |
| `studioImageBounds()`                                     | Read the displayed image's local `{x,y,width,height}` as a JSON string, including fit, pan, and zoom; the JSON value is `null` when hidden or empty.                                                                                                                                                                                                                                           |

The runtime is available as `globalThis.pdfStudio`. Parse the JSON-returning exports with
`JSON.parse`. Diagnostic reads do not change document selection, content, or view state.
The command receiver is `globalThis.pdfStudioHost.dispatch(command)`, accepting a command
object or serialized JSON. Native controls send serialized JSON. The host also exposes
`snapshot()`, returning the serializable view snapshot directly as an object, and the
provider-neutral `storage` API and managed `projects` facade described in [storage.md](../../docs/storage.md).
`projects` exposes `snapshot()`, `refresh()`, and `flush()`; project mutations use the typed
commands below so history, editor activation, and persistence remain coordinated.

### Workflow execution

`pdfStudioHost.workflows` exposes `snapshot()`, `dispatch(command)`, `history()`,
`recipes()` and `report()`. All execution state comes from the compiled
`ferroui-workflow` crate. The browser adapter persists metadata before dispatching
effects and executes them through the same workers and document commands as
manual editing. The public facade does not accept arbitrary executable scripts.

Send `{type:"workflow", action:"start", templateId:"scan-batch"}` through the
ordinary dispatcher to start a built-in task. Other actions include `open`
(library), `close` (current run), `configure` (`key`, `value`), `advance`,
`pause`, `resume`, `cancel`, `restore` (`runId`), `save-template`,
`export-recipe` and `import-recipe`. To run the current activity, send
`{type:"workflow", action:"execute", operationId:"run-step"}`. Other step
actions use the same `execute` action with their published `operationId`.
Native current-run controls include `runId`
and `stepId` bindings so stale clicks cannot complete another step. Changing
documents blocks document-scoped work until the original document is restored;
the final result review also accepts that run's created output projects.

Native navigation sends `background` when the library leaves the visible
destination. This releases its catalog payload without changing navigation or
pausing the active run; manual operations continue to report their real outcomes.

`UiSnapshot.workflow` contains availability, library templates/history, messages
and an optional active run. The active projection includes step statuses,
aggregate/per-page progress, current instructions, expected result, last result,
prerequisites, relevant fields/actions, bounded review/preview rows and output
projects. Page, document and result windows contain at most 24 rows and carry
offset/total/previous/next metadata. Use `page-window`, `document-window` or
`result-window` with a zero-based `page` to request another window. Library
search/filter and its card window are retained native state.

The engine's JSON commands use `type`; operations, predicates, outcomes and
effects use `kind`. A send returns `{snapshot,effects}`. The host supplies a
monotonic-clamped `now_ms`, current capability names and condition flags. Durable
checkpoints contain no live tickets or document bytes. Manual picker operations
keep the browser activation event while awaiting their journal gate before
committing imported data. Cancelled pickers do not complete an activity.

See [workflow behavior, recipes, recovery and bounds](../../docs/workflows.md),
[batch acquisition/output contracts](../../docs/batch-scanning.md) and the
[reusable Rust engine API](../../crates/ferroui-workflow/README.md).

### Workspace navigation and presentation

Navigation is native presentation state. `studioWorkspaceState()` describes it; these fields
are not writable document fields for `studioSetState`, and route names are not host commands.
The global destination keys are:

| Destination | Native navigation ID | Purpose                                                                                                        |
| ----------- | -------------------- | -------------------------------------------------------------------------------------------------------------- |
| `home`      | `nav-home`           | Open, create, scan, restore, or resume a document.                                                             |
| `files`     | `nav-files`          | Manage editable My projects or browse browser/device/cloud Locations.                                          |
| `tools`     | `nav-tools`          | Search the complete task catalog. Choosing a document task opens Document.                                     |
| `workflows` | `nav-workflows`      | Browse executable tasks, run or resume a workflow, review pages and outputs, and save reusable recipes. |
| `document`  | `nav-document`       | The retained document canvas and contextual task drawer.                                                       |
| `settings`  | `nav-settings`       | Application appearance, scan-tool detail, and workspace guidance. Settings is a native navigation footer item. |

Document navigation groups are visible only in the Document destination. Their keys are
`edit`, `annotate`, `comments`, `forms`, `sign`, `adjust`, `ocr`, `pages`, `view`, and `export`;
the native IDs are `nav-` followed by the key. `task` retains the active editing task.
`panel` retains optional drawer intent, including `tools` and `document` for the task catalog
and document-actions drawer. It can remain non-null while the drawer is temporarily hidden.
Use `panelVisible` and `panelPresentation` to determine the current presentation. Docked
drawers use `right`; temporary drawers use `side-sheet` or `bottom-sheet`; a hidden drawer
reports `none`. All tasks share the same drawer side and one retained canvas.

| Navigation diagnostic    | Meaning                                                                                                                                                         |
| ------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `navigationPresentation` | `expanded` for pinned labeled navigation, `compact` for a compact rail, `overlay` for phone navigation, or `hidden` during focus mode.                          |
| `navigationWidth`        | Space allocated beside the content: 224 CSS pixels when expanded, 56 when compact, and 0 for overlay/hidden. An open transient menu does not add to this value. |
| `navigationOpen`         | Effective open state: true for either pinned expanded navigation or an open transient menu.                                                                     |
| `navigationOverlayOpen`  | True only while transient navigation covers the workspace. Use this field when checking modal input ownership.                                                  |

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
or history transition can initiate a new request. Active original-object selection also
requests inspection when the phone properties sheet is closed. Global destinations do
not initiate inspection, and late results remain subject to the host's document/page/source/epoch checks.

PDF and document-tool inspection share one native coordinator because the host
has one document-operation slot. It observes both loaded states, both busy flags,
the inspectors' monotonic `inspectionEpoch` values and completion/error status,
and schedules one read at a time. Loaded-to-invalid
cache transitions rearm a read even when source IDs are unchanged. Failed reads
retain explicit retry behavior; a failed inspector does not consume the other
inspector's request. This prevents coalesced busy publications from leaving Forms
stale after undo or redo.

### Native document tools

`UiSnapshot.documentTools` is a transient inspection/workflow snapshot. It contains
`loaded`, `editable`, source/document/page identity, independently available
`data` sections (`document`, `layers`, `accessibility`, `production`, `forms`,
`stories`, `warnings`), the editable `draft`, and optional search, comparison,
preflight, text-analysis, story-layout and Office reports. Reports belong to one
immutable source revision. Page-local analysis additionally belongs to its page.
Passwords and pending binary imports are private host state; snapshots expose
file metadata and control-reset epochs. `studioLayout()` omits masked TextBox
contents.

The native task catalog opens `layers`, `accessibility`, `production`, `protect`,
`compare`, `find`, `stories`, `attachments` and `convert` in the existing adaptive
drawer. Forms also uses the document-tools inspection gate. Opening a tool only
requests inspection when visible, needed and idle; it does not automatically
mutate or export a document. Commands use `doc-*` and `cert-*` prefixes and the
shared host dispatcher. See [the task/workflow map](../../docs/document-tools.md)
for user-facing behavior.

The processing worker exposes `pdf-tools`, `pdf-preflight`, `pdf-search`,
`pdf-compare`, `pdf-story-layout`, `pdf-analysis`, `pdf-office-preview`,
`pdf-office-export`, `pdf-protect`, `pdf-unlock`, `pdf-attachment`,
`pdf-xfa-datasets`, `pdf-xfa-packet` and `pdf-form-data`. Mutations still pass
through `pdf-edit`: graph commands are JSON and attachment, ICC or form-data
imports use separate typed binary fields. Font-container inspection/extraction
uses `font-container-*`; certificate operations use `certificate-*`. Outputs are
bounded and binary buffers are transferred, not expanded into JSON arrays.

Successful graph mutations create one immutable source revision and update all
project page references to that source. They preserve page identity and use the
existing undo/autosave path. Page appearances and OCR are invalidated according
to affected content; reports are invalidated by revision. Ordinary field-value
batches recalculate dependent fields once after staging all input changes. An
explicit unsigned-copy command is the only document-tool path that opts into
removing certificate signatures from a new revision.

`signing.operations` is the transient catalog/request snapshot for the collapsed
**Account & service tools** section. `signing-ops-*` commands browse, prepare,
execute, cancel and download catalog operations. Preparation creates an immutable
account-bound single-use preview. Execution requires that exact preview ID;
changing the request or account invalidates it. Provider URLs and returned text
remain data. Complete uploads, transport bodies and responses stay private to
the helper; bounded views and file metadata enter the UI snapshot. See
[DocuSign service tools](../../docs/docusign-service-tools.md) for limits and
the reusable adapter contract.

### Original PDF object editing

`tool: "pdf-object"` selects original page content. `pdfEditing.objects` contains
engine occurrence records plus `viewBounds: [x, y, width, height]` normalized to
the displayed page. `selectedObjectIds`, `objectSelectionBounds`, `objectRevision`,
`sourceId`, and `pageIndex` identify the current selection. `documentId` and
`modelPageId` distinguish project references to the same original PDF page.
`fontName` describes
the replacement font; `canPaste`, `clipboardPage`, `clipboardCut`, `clipboardCount`,
`clipboardSourceDocument`, and `clipboardLabel` describe the portable object clipboard.
The clipboard owns a self-contained PDF resource graph, survives source revisions and
project switches, and is independent of asset lifetime. Cut exports successfully before
committing its immediate undoable deletion. Paste is a new destination-project revision;
paste-in-place omits the usual 12-point display-space offset. These values are ephemeral
UI state, not project history.

The native canvas emits a single `pdf-object-transform` on gesture completion:

```js
{
  type: "pdf-object-transform",
  sourceId, pageIndex, objectRevision, selectionRevision,
  ids: [object.id],
  expected: [{ id: object.id, fingerprint: object.fingerprint }],
  fromBounds: [x, y, width, height],
  bounds: [newX, newY, newWidth, newHeight]
}
```

The host checks identities, selection, fingerprints, and starting bounds before
mapping a displayed delta through CropBox, Rotate, UserUnit, and project rotation.
The engine `edit_objects` command accepts absolute unrotated PDF page-space deltas.
`transform_each` uses `transforms: [{id, matrix}]` matching all targets exactly;
alignment/distribution therefore commits atomically. Outcomes return `object_ids`
for exact post-edit selection, rather than guessing by bounds or resource name.

`pdf-object-select`, clear/select-all, mode, geometry, nudge, rotate, flip, style,
text, crop, duplicate, delete, arrange, align, distribute, copy/cut/paste, and font
actions are routed by `web/lib/pdf-objects.js`. Native capability checks and host
validation both remain required. The complete native snapshot supplies all
occurrences, while the object list mounts at most 128 records per list page.

#### Precision selection and retained geometry

Worker inspection returns `objects` from `PdfEditorSession.objectScene(page)` and
its pooled `objectClips`. Each object can expose raw `hit` metadata and projected
`viewHit`; the host also retains `viewPath` for native path manipulation.
`objectViewGeometryKey` identifies the projection. Legacy `objects(page)` remains
the lightweight API without hit allocations.

`objectSelectionRevision`, `objectIsolationId`, `objectHitStackIds`,
`objectHitStackIndex`, `objectHitApproximateIds`, and `objectHitApproximate` describe
transient selection state. `objectKeyId` identifies the last object added to a
selection. `objectSelectableCount` is the current filtered/isolated population.

```js
{
  type: "pdf-object-select-many",
  sourceId, pageIndex, objectRevision, selectionRevision,
  ids: [/* unique eligible occurrence IDs */],
  mode: "replace" // also add, toggle, subtract, intersect
}
```

All four identity/revision fields are required for batch selection. A native
query that reaches its work/result limit sends `limitReached: true`; the host
rejects the incomplete selection and preserves the previous state. Point
selection may include `candidates` (at most 256 unique, eligible IDs),
`approximateCandidates` (a validated subset), `approximate`, and
`preserveSelection`. `pdf-object-cycle` navigates the recorded stack without
editing the PDF. Filters, settings, isolation and inspection invalidate stale
stacks/captures. Parent and descendant IDs cannot be transformed together.

The native canvas maps these settings from `pdfEditing.draft`:
`objectSelectionFilter`, `objectSelectionDrag`, `objectMarqueeMode`,
`objectSelectThrough`, `objectSnap` and `objectSnapPage`. The latter three use
string booleans. `objectSelectThrough` controls individual group-content picking;
it is not a rendered-pixel occlusion option. Settings are changed through
`pdf-object-selection-options {key,value}` and the type filter through
`pdf-object-selection-filter {value}`. The inspector exposes hierarchy navigation,
similarity, inversion, selection/page/key alignment and gap/center distribution.

The private `studioSetState` transport may omit `pdfEditing.objects` and
`objectClips` after a successful full delivery, providing the same
`objectInventoryKey`. Native validation additionally matches the document, model
page, source, PDF page, object revision and projection before resolving that
reference. The native inventory and ID index use shared ownership across snapshot
clones. Unknown references return an error before changing state; the host retries
once with a complete snapshot. Direct full snapshots remain supported, and public
host `snapshot()` and native `studioState()` always return complete inventories.
`pdfStudioHost.pdf.performance().uiState` reports the latest successful delivery's
`reference`, `characters` and opaque `key` for read-only verification.

See [precision selection](../../docs/pdf-object-selection.md) for gestures,
algorithms, bounded approximations and the exact comparison scope.

Path objects additionally supply a native `path` and normalized `viewPath`. The draft's
`objectPathMode` switches object/node interaction. `pdf-object-node-select`, move, nudge,
insert, delete, and convert operate on anchors/control points; move commands carry the
original point and gesture identity/fingerprint guards. Anchor movement carries adjacent
controls, and insertion subdivides the cubic exactly. Control linkage is measured in PDF
space so rotation and non-square page viewports do not distort tangent lengths.
`pdf-object-group`, `pdf-object-ungroup`, and `pdf-object-promote-inline-image` route to native
transactional object edits, subject to per-occurrence capability flags.

`textFrame` exposes the staged rich-run frame; `textFonts` exposes reusable font identities
and labels. `pdf-object-run-select/add/delete/apply` changes only this draft.
`pdf-object-text-frame` commits it as one PDF revision. The reusable frame stores its local
rectangle/runs separately from `text_frame_matrix`; style-only changes preserve the exact
matrix, and changing frame width reflows text without scaling glyphs. The drawer uses
physical points from the displayed page's top-left anchor. Font IDs may be stable
`embedded:<sha256>` or `standard:<BaseFont>` identities and remain usable after copy/paste.
See [text editing](../../docs/pdf-text-editing.md) for the complete native data contract.

Worker operations `pdf-export-objects`, `pdf-layout-text`, and `pdf-edit` use typed binary
buffers for portable object graphs and registered fonts. Native page assembly uses
`pdf-native-begin`, `pdf-native-merge`, `pdf-native-finish`, and `pdf-native-abort`; the host
always aborts a failed session, limits cumulative input bytes, and never mutates project
assets while saving. The successful export returns `warnings`; the transient top-level
`exportNotices` array is scoped to the current document and shown by the native Save &
export drawer. It is not written into project history.

After `pdf-edit`, `revisePdf` installs source-backed metadata for affected pages without
encoding new PNG assets. The host adopts the returned inspection and rebinds project
references to the new immutable PDF; only demanded changed pages are rasterized.
Content edits invalidate affected OCR; unrelated pending review edits remain.
See [PDF object editing](../../docs/pdf-object-editing.md) for binary image APIs,
resource isolation, font behavior, save semantics, and unsupported cases.

Worker requests may carry `sourceKey` and omit `bytes` for a resident immutable revision.
`PDF_SOURCE_CACHE_MISS` means the host must retry with that source's original bytes.
`Processor.requestSource` owns this retry inside its serial queue. A mutation uses a new
`resultSourceKey`; an old key must never be rebound to changed bytes. Nondefault open
policies, including password options, use uncached leases. `pdf-cache-clear` releases
retained editors, and `pdf-cache-stats` reports counters and retention budgets.

An optional immutable `fontConfigurationKey` lets `Processor.requestSource` probe a
resident source without resending font bytes. `PDF_FONT_CACHE_MISS` requests that
configuration without rereading the source. Reusing a configuration key with different
supplied font bytes is rejected. Source and font retries remain one serialized job.

`pdf-edit` callers can opt into `checkpointFormat: 'delta-v1'`. The result then includes
`checkpoint: {kind, baseLength, length}`. `bytes` contains an append suffix for `append`,
a complete file for `replace`, or an empty buffer for `unchanged`. Validate the exact
immutable predecessor size before composing a Blob and persisting fragments. Legacy
requests continue receiving complete bytes. `pdf-save-compacted` returns a complete
PDF without changing the retained source. Dirty or multi-section sources are
rewritten; unchanged single-section sources retain their exact original bytes.
Native inspection of signed or
encrypted input instead returns `{unchanged: true}`, with no replacement bytes;
the caller retains the identical source Blob. Portable revision metadata cannot
grant permission to rewrite protected originals. Serialization-only requests preserve
resident fonts and do not fetch optional fonts or CMaps.

The public `pdfStudioHost.pdf.apply(commands, {includeBytes = true} = {})` retains its
complete `Uint8Array` response by default. Interactive integrations can pass
`{includeBytes: false}` and consume `result.sourceBlob` and `result.sourceId`, avoiding a
full-document allocation. A suffix is never exposed as a complete public `bytes` value.
The native UI uses the Blob-backed revision path.

`await pdfStudioHost.pdf.performance()` returns `{render, editor, transport, storage, ocr, lastEdit}` diagnostics for the
current host. Render counters include document/worker opens, rasterizations, metadata pages,
range/full source reads, PNG writes, and retained preview bytes; editor counters include parses, cache hits,
checkpoint payload/document bytes, source materializations, inspection work, and configured limits.
Transport counters track source/font bytes submitted to the worker. Storage counters track
persisted Blob payload bytes, descriptor metadata measured as UTF-8 JSON, and fragment
reuse, rather than filesystem allocation or IndexedDB structured-clone size.
OCR counters distinguish source loads, recognition calls, worker starts, language changes, and hits.
`lastEdit` is initially `null`
and then contains only the last successful native edit's millisecond stage durations;
it is separate from the outer operation's busy/idle publication and background thumbnail
completion. Counters describe observed work,
not a latency guarantee or total browser/Wasm heap usage. They expose no document text
or source bytes. Reading diagnostics does not increment request counters. See
[performance](../../docs/pdf-performance-incremental.md) for reproducible probes.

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

The same `view-pages` command may include `active: {id, cssMaxSide}`, or `null` when
no active page is visible. `cssMaxSide` describes the selected page's displayed long
edge in CSS pixels, including zoom. The host converts it to a bounded pixel request
using device pixel ratio, 1.25 oversampling, 128-pixel buckets, and the existing
1,500-pixel ceiling. The active page is excluded from auxiliary page requests.
Active requests and late deliveries are checked against the current source revision
and selected page. DPR changes also refresh active demand when CSS bounds stay equal.
Raw crop/compare previews and scan processing retain their existing size policy.

An optional `previewBaseRevision` and `previewInvalidatedPages` pair permits selective
reuse across a native PDF edit. Reuse is valid only when the base equals the native
current revision exactly; otherwise the whole cache is invalidated. An empty ID array
with a valid base represents a metadata-only edit. Every duplicate project view of a
changed source page must be included. `PagePreviewScheduler.advance` uses the same
contract, cancels old jobs, and preserves delivered-resolution records only for retained
pages. Undo, project replacement, and unannounced changes fall back to full invalidation.

The virtualized Pages list emits `view-thumbnails` with the same revision and a bounded
set of `{id, maxSide}` requests, plus an authoritative `cached` inventory. It prioritizes
rows intersecting the viewport before nearby realized cache rows. The host processes at
most 32 requested rows; the native thumbnail cache retains at most 128 images and 16 MiB.
There is no whole-document thumbnail sweep after import or editing.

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

| Fields                                                                                   | Meaning                                                                                                                                                            |
| ---------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `backend`, `mode`, `totalPages`, `selectedIndex`, `revision`                             | Native backend `ferroui-logical-scroll`, effective mode and document identity/selection context.                                                                   |
| `scrollX`, `scrollY`, `viewportWidth`, `viewportHeight`, `extentWidth`, `extentHeight`   | Native logical scroll metrics in pixels.                                                                                                                           |
| `visible`, `firstVisibleIndex`, `lastVisibleIndex`                                       | Visible page records and range; each record has ID, index and local canvas bounds. Single mode uses an empty `visible` array and the selected index for its range. |
| `cachedPages`, `cachedBytes`, `cacheLimit`, `cacheByteLimit`                             | Current readable-preview cache occupancy and both enforced limits.                                                                                                 |
| `layoutBuilds`, `renderedPages`, `previewRequests`, `previewDeliveries`, `scrollUpdates` | Geometry-build counter, last rendered page count, emitted request counter, accepted native preview-delivery counter, and native offset-update counter.             |
| `thumbnailInvalidations`                                                                 | Canvas repaint requests caused by a thumbnail that is currently a visible fallback; offscreen and higher-resolution resident pages are excluded.                   |
| `gestureActive`, `inertiaActive`, `gesturesEnded`                                        | Observed native scroll gesture/inertia state and completed-gesture counter.                                                                                        |
| `activePreviewCssMaxSide`, `activeImageWidth`, `activeImageHeight` | Active page's requested CSS edge and the currently delivered bitmap dimensions. |

`objectPicking` reports current indexed-object and geometry-cache counts,
`hoverId`, `hoverKind`, `hoverApproximate`, overlap count, broad/narrow-phase work,
`limitReached`, and snap search/guide diagnostics. These values observe the same
native queries used by pointer input; reading them does not perform a pick.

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
configuration. `cachedThumbnails` reports bounded thumbnail occupancy.
`sourceRevision`, `selectionReveals` and `rowRenders` are counters for that mounted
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
| `appearance`                                | `value`: `system`, `light`, or `dark`; a persistent application preference outside document history.                                                                                                                                                                      |
| `ui-mode`                                   | `value`: `guided` or `advanced`                                                                                                                                                                                                                                           |
| `zoom`                                      | `value`: fit-relative factor, 0.25–8                                                                                                                                                                                                                                      |
| `page-layout`                               | `value`: `single`, `continuous`, `facing`, or `grid`; persisted separately from document history.                                                                                                                                                                         |
| `view-cover`                                | `value`: boolean; show the first page separately in facing mode.                                                                                                                                                                                                          |
| `view-pages`                                | `revision`: current safe integer; `pages`: up to twelve `{id, maxSide}` requests generated by the native visible-page canvas; optional `cached`: up to twelve currently resident native preview IDs.                                                                      |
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
`workspaceMode` persists the Essential/Detailed scan preference using the existing `guided`/`advanced` wire values. Step-by-step guides have independent presentation state; see [guidance integration](../../docs/guidance.md). `scanReport` can include `summary`,
`warnings`, `confidence`, `skewDegrees`, `shadowRange`, and `paperBrightness`.

## Managed project library

The snapshot field `projectLibrary` uses `pdf_studio_storage::ProjectLibrarySnapshot`, reused
by the native UI. `ProjectSummary` and `ProjectView` are also exported from the reusable Rust
storage crate. The shipped IndexedDB implementation belongs to the JavaScript host:
`AssetStore` owns immutable originals and archives; `ProjectDatabase` owns indexed snapshots
and summaries; the application `ProjectLibrary` coordinates saves and editor transitions.
The native control tree receives metadata, never source Blobs, database handles, or tokens.

| Snapshot fields               | Meaning                                                                                                     |
| ----------------------------- | ----------------------------------------------------------------------------------------------------------- |
| `available`, `busy`           | Local database availability and managed-project operation state.                                            |
| `currentId`                   | Active managed project ID; empty for the untouched initial editor.                                          |
| `view`, `query`, `selectedId` | `recent`, `all`, `favorites`, or `trash`; search text and selected catalog identity.                        |
| `items`                       | At most 100 matching project summaries.                                                                     |
| `recentItems`                 | Up to four independent recent summaries for Home, unaffected by Files filters or selected storage provider. |
| `canLoadMore`                 | Another indexed catalog page is available through `project-more`.                                           |
| `status`, `error`             | Operation result and recoverable failure information.                                                       |
| `persisted`, `usage`, `quota` | Browser origin-wide persistence state and optional byte estimates; unknown estimates are `null`.            |

Each project summary contains `id`, `title`, `pageCount`, `createdAt`, `modifiedAt`,
`openedAt`, `favorite`, and nullable `trashedAt`. Timestamps are ISO-8601 strings. Summary
lists use metadata indexes without deserializing full editable documents or original assets.
The browser database retains multiple projects and a separate current recovery pointer.

Files has native `files-projects-tab` (**My projects**) and `files-locations-tab`
(**Locations**) controls. This presentation choice does not switch the editing document.
My projects exposes `project-new`, `project-import`, `project-filter`, `project-query`, and
`project-item-{id}`. Desktop uses adjacent catalog/details surfaces; compact widths stack
within a native scroll surface. Home opens the managed recent catalog, not the current
location's `.pdfstudio` listing.

| Command             | Additional fields and behavior                                                                                                                                         |
| ------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `project-new`       | Optional `title` (or `value`); create a managed or temporary empty project using the storage policy below.                                                             |
| `project-import`    | None; open the file picker directly from the gesture. Selected PDFs/images create a new managed project; portable projects and XFDF retain their own import semantics. |
| `project-open`      | `id`; flush current edits, validate/open the stored project, then replace editor history.                                                                              |
| `project-select`    | `id` or null; select a catalog row without opening it.                                                                                                                 |
| `project-filter`    | `value`: `recent`, `all`, `favorites`, or `trash`.                                                                                                                     |
| `project-search`    | `value`: search text.                                                                                                                                                  |
| `project-refresh`   | None; refresh catalog and origin storage estimates.                                                                                                                    |
| `project-more`      | None; append the next bounded metadata page using the current view/query cursor.                                                                                       |
| `project-rename`    | `id`, `title` (or `value`); renaming the active project is one undoable document change.                                                                               |
| `project-duplicate` | `id`; create/select an independent project identity sharing immutable originals; preserve the active editor.                                                           |
| `project-save-copy` | None; preserve the current in-memory document under a fresh ID, including after a concurrent-tab revision conflict.                                                    |
| `project-favorite`  | `id`, boolean `value`.                                                                                                                                                 |
| `project-trash`     | `id`; move the managed project to its Trash. Trashing the active project clears recovery and opens an untouched empty editor.                                          |
| `project-restore`   | `id`; restore the same identity without opening it.                                                                                                                    |
| `project-delete`    | `id`; permanently remove a project already in Trash after the UI's explicit confirmation.                                                                              |
| `project-persist`   | None; request browser persistence directly from the gesture, subject to availability and busy guards.                                                                  |

`new-document` and `project-new` share the controller's creation policy. They create a
managed project when local storage is available, or an undoable temporary project when
IndexedDB is unavailable. A database-version change still requires reload. `import` continues
to add pages to the active document; `project-import` is the explicit new-project import.
`open-project` opens a portable `.pdfstudio` picker; imported archives get fresh project and
asset identities. `save-project` exports a portable archive and remains separate from
managed autosaving. Opening PDF/image items through Locations always creates a separate
document, managed when storage is available and temporary otherwise. XFDF remains an import
into the matching current document. New-project imports stage content before activation;
an all-input failure preserves the current document and creates no empty catalog entry.

A password-pending PDF import returns a transient, branded result:
`{kind: 'deferred-document-import', completion, cancel}`. The promise resolves with
`{documentId, importedFiles}` only after the queued batch imports successfully.
The host run releases `busy` while the password controls are active; guidance and
workflow observers retain the original scoped receipt until completion. New/Open
intent survives retries, and subsequent locked files in that batch append to the
same new project. Ordinary Add retains its current-project destination. Cancellation
affects only that batch and cannot settle before an in-flight content import
finishes. A partially committed cancellation requires result review; a fully
committed batch reports its actual success. These handles, source files and
passwords never enter serialized UI snapshots or workflow journal arguments.

```js
const host = globalThis.pdfStudioHost;
await host.dispatch({ type: 'project-new', title: 'Invoices' });
await host.projects.flush();
const state = host.projects.snapshot();
await host.dispatch({ type: 'project-favorite', id: state.currentId, value: true });
await host.dispatch({ type: 'project-filter', value: 'favorites' });
```

Autosave captures immutable snapshots and serializes durable writes. Switching projects
flushes prior edits; a failed flush preserves the active document. Successful activation
resets selection, camera/crop state, and preview epochs. Managed switches replace history;
temporary switches retain the previous document through Undo. Preview failure
is reported as a display error after a valid open rather than misreported as an unsuccessful
project load. Unchanged saved snapshots are not rewritten; an untouched initial empty
editor is not added to the library. Background flush requests cannot overwrite the recovery
pointer during an in-progress project switch. A successful write remains successful if a
subsequent catalog refresh fails. An unrelated failed write cannot poison the serialization
barrier, and pending autosaves prevent a later Undo from being mistaken for an already
durable snapshot. Direct library operations also participate in the host/native busy gate.

The host requests a best-effort flush on `visibilitychange` when hidden. It does not promise
completion after abrupt process termination. Browser persistence permission and quota are
origin-wide, not per project. Projects remain local to this browser profile; explicit site-data
removal also removes them. Managed-project permanent deletion preserves potentially shared
original Blobs; it does not promise immediate reclamation of all image/PDF bytes. Browser
file Trash is a separate catalog with separate permanent-deletion behavior. See the
[storage persistence contract](../../docs/storage.md) for migration, reusable APIs, and backups.

## Storage workspace

`storage` is the provider-neutral manager snapshot: `providers`, `activeProvider`,
`folder`, `breadcrumbs`, `items`, `selectedId`, `query`, `view`, `canLoadMore`, `busy`,
`progress`, `status`, and `error`. OAuth provider `mode` is `oauth`; other modes are
`workspace`, `directory`, or `picker`. Capabilities govern available operations.
Provider records additionally expose `available`, `permission`, `rememberedName`,
`authStatus`, and `configuredByDeployment`; cloud providers expose public `clientId` and
`tenant`. Tokens and filesystem handles never enter the Rust UI snapshot.

Browser workspace `view` is `folder`, `recent`, `favorites`, `projects`, `documents`, or
`trash`. Its projects view lists portable `.pdfstudio` files, while My projects manages
editable snapshots in the project database. Catalogs span folders, retain true parent IDs,
and rebuild ancestor breadcrumbs when opening a folder. Folder creation requires Folder
view. Item metadata can include `favorite`, `createdTime`, `openedTime`, `trashedAt`, and
`documentKind`, in addition to the existing name/type/size/revision fields.

| Command                                                           | Additional fields                                                                                                                                                     |
| ----------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `storage-select-provider`                                         | `value` or `providerId`: provider ID.                                                                                                                                 |
| `storage-configure`                                               | `providerId`, public `clientId`, optional Microsoft `tenant` and same-origin `redirectUri`. Empty client ID resets the advanced override to deployment configuration. |
| `storage-connect`                                                 | Optional `providerId`, `chooseNew` for device folders, and `prompt` for an explicit account chooser.                                                                  |
| `storage-disconnect`                                              | Optional `providerId`; forgetting a device folder awaits removal of its remembered handle.                                                                            |
| `storage-auth-prepare`                                            | Optional `providerId`; retry Google SDK preparation before another sign-in gesture.                                                                                   |
| `storage-refresh`, `storage-up`, `storage-more`, `storage-cancel` | None.                                                                                                                                                                 |
| `storage-view`                                                    | `value`: one of the browser workspace views above.                                                                                                                    |
| `storage-search`                                                  | `value`: query.                                                                                                                                                       |
| `storage-open`, `storage-select`                                  | `id`: item/folder ID.                                                                                                                                                 |
| `storage-create-folder`                                           | `name`.                                                                                                                                                               |
| `storage-rename`                                                  | `id`, `name`.                                                                                                                                                         |
| `storage-move`                                                    | `id`, `parentId`: destination selected through the folder browser.                                                                                                    |
| `storage-favorite`                                                | `id`, boolean `value`; local browser file catalog.                                                                                                                    |
| `storage-trash`, `storage-restore`, `storage-purge`               | `id`; local recoverable deletion, restoration, or confirmed permanent deletion.                                                                                       |
| `storage-persist`                                                 | None; request persistence for browser storage.                                                                                                                        |
| `storage-delete`                                                  | `id`; provider-neutral permanent delete, sent after visible confirmation.                                                                                             |
| `storage-save-pdf`, `storage-save-project`                        | Optional `name`, `copy`; confirmed replacement additionally sends `existingId` and `replace:true`.                                                                    |

Ordinary Save retains optimistic revision checks. Save a copy keeps the previous item;
Replace selected file requires a separate confirmation. Local Trash does not delete cloud
copies. Browser workspace `purge()` removes the trashed file/folder subtree and transfer
Blobs. A confirmed mutation remains successful when a following list refresh fails; the
host reports a refresh error separately. Provider connections and transfers remain host
responsibilities.

### Deployment sign-in and OS access

The host loads same-origin `storage-config.json` before controller creation. Its schema is
`{version:1, providers:{...}}`, containing public registrations only. The build generates it
from repository/build variables `PDF_STUDIO_GOOGLE_CLIENT_ID`,
`PDF_STUDIO_DROPBOX_CLIENT_ID`, `PDF_STUDIO_ONEDRIVE_CLIENT_ID`, and optional
`PDF_STUDIO_ONEDRIVE_TENANT` (`common` by default). `globalThis.pdfStudioStorageConfig`
can override deployed providers before `setupHost()`; advanced per-browser overrides are
persisted separately and include tenant/callback differences. Missing optional configuration
keeps My projects and browser/device Locations usable. No registration IDs or account
credentials are invented; configured web sign-in still requires valid provider registration
and user consent. See [registration instructions](../../docs/storage.md).

`authStatus` is `ready`, `loading`, `connecting`, `connected`, `error`, or `unavailable`.
Google preparation has explicit readiness/retry handling; reconnects can reuse an existing
grant. Google/Microsoft Switch account requests their account chooser; Dropbox Reconnect
preserves its normal browser session. All popup/picker starts remain in the originating
user gesture. The system picker is displayed as **System Files** and retains provider ID
`icloud`; available iCloud/other provider locations and their sign-in are managed by the OS.

Remembered device directory handles live in their own IndexedDB store. Startup queries
permission without showing a prompt. Existing grants reconnect; expired grants expose
Allow folder access, which requests permission from a click. `chooseNew:true` opens a
replacement folder picker; disconnect forgets the bookmark. The snapshot's `permission`
is `granted`, `prompt`, `denied`, or `unavailable`; the handle itself stays inside the host.

PKCE callback window messages validate origin, source, expiry, and single-use state. A
state-specific same-origin BroadcastChannel supports COOP/opener loss. Authorization codes
are removed from callback URL history; access tokens and PKCE verifiers remain memory-only.
Explicit Cancel aborts an in-flight exchange and invalidates late responses. With channel
handoff available, a closed WindowProxy is not assumed to mean the sign-in tab closed;
Cancel and a five-minute timeout own that lifecycle. No full-tab redirect flow is used.

Automated validation uses mocked provider traffic, browser/IndexedDB fixtures, and callback
handoff tests. It does not claim live Google, Dropbox, or Microsoft account consent or
end-to-end cloud uploads without registered applications and deployment-specific validation.
