# Adaptive workspace

Pdf Studio renders navigation, commands, property editors, and document panels with
FerroUI's standard controls and WinUI 3 theme. Browser HTML hosts the rendered workspace
and platform integrations. Application controls remain native FerroUI controls.

The implementation is divided between `workspace.rs` (presentation policy), `shell.rs`
(the retained control tree), `home.rs`, `catalog.rs`, `toolbars.rs`, and the task panels
in `crates/pdf-studio-ui/src`. The host owns document contents, history, processing, and storage.

## Reference patterns

The organization follows current Adobe Acrobat workspace patterns. These primary sources
were reviewed on 2026-11-29. Pdf Studio's dimensions and breakpoints below are its own
implementation choices, not measurements specified by Adobe.

| Reference                                                                                                                                                                                        | Pattern used                                                                                                                                         |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------- |
| [Desktop workspace](https://helpx.adobe.com/acrobat/desktop/get-started/learn-the-basics/workspace.html)                                                                                         | Separate Home, All tools, and Document destinations; grouped task tools; a central document; global file actions and supporting document navigation. |
| [Mobile text editing](https://helpx.adobe.com/ca/acrobat/mobile/edit-text-images/add-text.html) and [image editing](https://helpx.adobe.com/acrobat/mobile/edit-text-images/add-images.html)     | Bottom task entry points, contextual editing controls, and explicit completion actions.                                                              |
| [Mobile review](https://helpx.adobe.com/acrobat/mobile/review-files/review-documents.html) and [comment management](https://helpx.adobe.com/ca/acrobat/mobile/review-files/manage-comments.html) | Compact markup tools and a dedicated comment surface with filtering, navigation, and replies.                                                        |
| [Mobile cropping](https://helpx.adobe.com/uk/acrobat/mobile/organize-pdfs/crop-pages.html)                                                                                                       | A focused crop mode with direct handles and explicit completion/reset actions.                                                                       |
| [Viewing modes](https://www.adobe.com/devnet-docs/acrobat/ios/en/MV-view-pdfs.html)                                                                                                              | Document focus and a separate view-settings surface. The official iOS illustration shows an icon-and-text bottom sheet.                              |
| [Side-panel visibility](https://helpx.adobe.com/acrobat/desktop/get-started/preferences-and-settings/customize-side-panels.html)                                                                 | User control over whether supporting panels are shown.                                                                                               |

Older Adobe mobile `workingwithpdf.html` pages describe the classic interface. The newer
mobile sources above informed this implementation's task bar and contextual surfaces.

## Navigation and retained document state

The shell contains **one NavigationView**, named `workspace-navigation`. It exposes Home,
All tools, Files, and Document, followed by Scan & clean, Annotate, Recognize text,
Organize pages, Comments, and Save & export. The global header provides its toggle.
Phone layouts use `LeftMinimal`; other layouts use `LeftCompact` with a 56-pixel rail.
The open pane is configured to 244 pixels and the native control bounds it to its
available width. Focus mode hides navigation.

Application destinations and document tasks are separate state. Opening Pages or Comments
does not replace the last Scan, Annotate, or OCR task. Requested panel, open/closed intent,
destination, and focus state are independent of responsive presentation. Resizing changes
presentation without changing pages, selected tools, document selection, or undo history.
A closed panel stays closed after resizing.

`DocumentCanvas` remains at the same named position in the retained tree across destinations
and width changes. The shell hides destinations through visibility rather than reconstructing
the canvas. Preview bitmap, pan/zoom state, and interactive state therefore belong to the
same control instance. Hidden destinations do not reserve layout space. NavigationView's
mount-time invocation handler reads current viewport values when invoked instead of
retaining the initial layout policy.

The pinned FerroUI revision also synchronizes its compact navigation-list state when a
closed phone drawer becomes a compact rail. This keeps the native item bounds inside
the 56-pixel rail and hides its pane title, without remounting the control or synthesizing
pane-open events. Control and WinUI theme regressions cover this transition; the browser
matrix checks rail bounds before activating the actual center of each navigation item.

## Exact adaptive policy

All dimensions are logical CSS pixels measured after browser safe-area padding.
`AdaptiveLayout::new` in `workspace.rs` applies these conditions:

| Property                 | Implemented condition                                    |
| ------------------------ | -------------------------------------------------------- |
| Short height             | `height < 500`                                           |
| Phone presentation       | `width < 640`, or both `height < 500` and `width < 1000` |
| Tablet size-class label  | Not phone, and `width < 1024`                            |
| Desktop size-class label | Not phone, and `1024 <= width < 1440`                    |
| Wide size-class label    | Not phone, and `width >= 1440`                           |
| Docked inspector         | Not phone, `width >= 760`, and `height >= 560`           |
| Temporary inspector      | Any layout that does not meet the docking condition      |

The size-class label alone does not imply docking. A tablet-width window shorter than
560 pixels uses a temporary sheet. Invalid/nonpositive policy inputs fall back to
1280 × 900; positive dimensions are capped at 16384. The public viewport setter rejects
invalid/nonpositive measurements before updating the UI.

### Chrome allocation

| Area                  | Allocation                                                                                                |
| --------------------- | --------------------------------------------------------------------------------------------------------- |
| Global header         | 56 pixels normally; 48 in focus or short-height layouts                                                   |
| Global command row    | 48 pixels outside phone/focus layouts; otherwise hidden                                                   |
| Navigation rail       | 56 pixels outside phone/focus layouts; otherwise no reserved rail                                         |
| Document utility rail | 48 pixels outside phone/focus layouts while editing                                                       |
| Status row            | 26 pixels on desktop/tablet, 20 on phones; hidden in focus or short height                                |
| Mobile task row       | 60 reserved pixels while editing outside focus and active operation modes; its buttons are 56 pixels high |

The mobile task bar contains **Scan, Annotate, Pages, Comments, and Tools**, with icons and
labels. Shared compact commands are 44 × 44 pixels; labeled commands have a minimum height
of 44 pixels. Catalog cards have an 84-pixel minimum height. The desktop command row exposes
New, Import, Camera, Open, Save, Undo/Redo, and the workspace-mode switch. Compact desktop
widths use icon commands where full labels would crowd the row.

`with_panel(visible)` gives an open sheet more room when `phone && short_height && visible`:
it hides the background task bar. When usable height is also below 240 pixels, it hides
the global header. The sheet's own Close control remains the dismissal route; closing it
restores ordinary chrome. A policy test covers the 140-pixel landscape keyboard case.

### One supporting panel

The editor presents **one task/supporting panel at a time**:

| Panel                                                                    | Docked side           |
| ------------------------------------------------------------------------ | --------------------- |
| All tools, Scan & clean, Annotate, Recognize text                        | Left of the document  |
| Organize pages, Comments, Save & export, Document actions, View settings | Right of the document |

Docked width is 34% of the area remaining after navigation and utility rails, clamped to
292–360 pixels and limited by that remaining area. The unused docked column has zero width;
closing the panel returns its space to the canvas.

Temporary panels have a backdrop and Close command. A normal-height phone uses a bottom
sheet as wide as the available document surface. Short-height phones and other undocked
windows use a right-side sheet at most 380 pixels wide. Normal-height sheet height is 78%
of the body, clamped to 240–620 pixels and then limited by body height. Short-height sheets
use the full body height.

The policy body height subtracts header, command, task, and status rows. The shell also
measures the native `workspace-surface` after NavigationView's template lays it out.
Inspector `MaxWidth` and `MaxHeight` use those actual inner bounds, including the space
consumed by native theme borders, rather than assuming the outer viewport is its size.

Most contents use the shell's single `inspector-scroll`. Pages owns its bounded
`pages-scroll`, so the shell does not add another scroller. Mobile catalog contents add
neither another ScrollViewer nor outer padding.

### Operations, dismissal, and focus

Camera, crop, polygon, and polyline operations use an operation command strip. Phone
layouts suppress the supporting panel and task bar while those operations are active.
Choosing a document tool closes a temporary pane before returning to the canvas, including
choosing the already-selected tool. Selecting a page closes a temporary Pages pane.

Focus mode remembers the current panel, hides supporting chrome, and retains an Exit focus
action in the compact header. Exiting focus restores that panel. Navigating to another
destination clears the temporary focus restoration state.

Entering a supporting panel or comment thread moves keyboard focus to its native Close
control. Closing a panel or entering canvas focus mode restores focus to the retained
DocumentCanvas. The focus effect follows presentation/thread transitions, not viewport
measurements or text-field updates, so a keyboard resize does not steal an active
TextBox's focus.

Escape follows native routed key handling. Focused controls get the first opportunity to
consume it: TextBox retains its editing behavior, and an open ComboBox closes its dropdown
before a workspace layer is dismissed. DocumentCanvas and the shell root then handle an
unconsumed Escape outside text editing. They close navigation, a visible document panel,
or focus mode one level at a time; when no such layer remains, they cancel the camera,
crop, or shape operation, or clear the annotation selection. A pane retained as intent
but hidden by an operation does not consume Escape.

The browser key listener returns immediately when `event.defaultPrevented` is true, so a
native action is not repeated by the host. This matters because FerroUI can prevent browser
defaults even for keys not consumed by a particular control; workspace dismissal therefore
has a native route rather than depending only on the browser listener. For an unprevented
Escape outside editing, the browser fallback still calls `studioDismiss()` before its
existing camera/crop/annotation handling.

## Home, tools, and property organization

Home provides concrete starting actions: Import files, Scan a page, Open a project, and
Browse files. A loaded project has a Continue current document action. Sample scan,
blank-page creation, and All tools entry points are also available. Capture-to-save
guidance and Guided/Advanced selection form the starting workflow; these are working
actions rather than a separate sequence of Next/Back wizard screens.

Guided mode keeps common settings prominent. Advanced mode expands additional scan
cleanup and light/color groups. Both modes use the same document model and commands.

The reusable catalog presents Scan & clean, Annotate, Recognize text, Organize pages,
Review comments, Save & export, Import files, and Scan with camera. `tools-search` filters
titles, descriptions, and synonyms such as OCR or perspective. All whitespace-separated
query terms must match, ignoring case. Matching counts and Clear search work through a
catalog-owned signal. Document task cards require pages; capture actions remain available
when idle, with an import/scan hint.

The catalog uses one column below 560 pixels of supplied content width, two from 560 to
below 840, and three at 840 or above. Capture actions use at most two columns. Cards
stretch and text wraps, including at a 320-pixel viewport. The full destination has
`tools-scroll`; its content is capped at 1120 pixels and padded by 16 pixels at narrow
widths or 24 otherwise. The mobile Tools panel reuses the same content component.

| Surface          | Organization                                                                                                                                                                                               |
| ---------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Scan & clean     | Preparation and edge finding, appearance presets, brightness/contrast, then expandable Crop & straighten, Paper cleanup & detail, Light & color, Lens correction, Scan quality, and Recognize text groups. |
| Annotate         | Text & notes, Text markup, Drawing, and Stamps & redaction tool groups; selected-object properties expose applicable appearance and comment fields.                                                        |
| Recognize text   | OCR language selection, recognition, a read-only text result, and Copy recognized text.                                                                                                                    |
| Organize pages   | Thumbnails, selection and page actions, with a Selected page details expander.                                                                                                                             |
| Comments         | Search and open/resolved filtering, comment navigation, replies and thread actions, plus XFDF import/export.                                                                                               |
| Save & export    | Primary PDF actions and page setup, then Margins & page numbers, Image quality & file size, Annotations & comments, Metadata & watermark, and editable project actions.                                    |
| Document actions | Document name, New/Open/Import/Camera/Save, Files navigation, View settings, and workspace mode.                                                                                                           |
| View settings    | Zoom/fit, pan, original comparison, focus, and input guidance.                                                                                                                                             |

Files remains a destination with existing device, browser, and remote storage workflows;
see [storage.md](storage.md).

## Browser viewport integration

`web/lib/viewport.js` exports `setupViewport(runtime, stage)`, also re-exported from the
bundled `host.js`. Startup installs it after `runMain` and before `pdfstudio:ready`.

The helper measures the browser frame, writes four CSS variables consumed by `app.css`,
then reads `#out.clientWidth` and `#out.clientHeight`. CSS applies `env(safe-area-inset-*)`
once as body padding before measurement. The helper passes actual stage dimensions to
`studioSetViewport(width, height)`; `studioResize(width)` is the older-runtime fallback.
Device-pixel scaling belongs to FerroUI's renderer: these dimensions are not multiplied
by devicePixelRatio.

Window resize, orientation changes, visual viewport resize/scroll, and stage ResizeObserver
deliveries coalesce into one animation frame. Unchanged stage dimensions do not notify
Rust again. At normal scale, visual viewport offsets and height follow browser chrome
and keyboard geometry. Pinch dimensions are normalized by pinch scale, while pinch
panning stays with the browser, preventing magnification from additionally shrinking
native responsive layout.

The body is fixed and viewport-bounded; document scrolling happens inside FerroUI. CSS
uses `100dvh` before JavaScript where supported, with `100vh` as fallback. The adapter uses
reported geometry rather than device-name or user-agent guesses. Primary references:
[VisualViewport](https://developer.mozilla.org/en-US/docs/Web/API/VisualViewport),
[pinch scale](https://developer.mozilla.org/en-US/docs/Web/API/VisualViewport/scale), and
[keyboard resize behavior](https://developer.chrome.com/blog/viewport-resize-behavior).

The returned `refresh()` schedules measurement. `dispose()` disconnects observers, removes
listeners, and cancels queued work. Hidden pages suspend pending work; back-forward-cache
restoration measures the current frame. Real page exit and startup failure dispose the bridge.

## Embedding, commands, and diagnostic exports

The native `pdf-studio-ui` API exposes `create_view`, `install_command_handler`, `set_state`,
`set_viewport`, legacy `resize`, `dismiss`, `workspace_state`, `image_bounds`, and pixel-buffer
preview/thumbnail setters. Native dispatch updates presentation intent before calling the
installed host handler; it does not duplicate document state.

The browser runtime is `globalThis.pdfStudio`, and the adapter is `globalThis.pdfStudioHost`:

| API                                                                    | Contract                                                                                                                                                                                                       |
| ---------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `pdfStudioHost.dispatch(command)`                                      | Accepts a command object or JSON command string. Commands include `export`, `export-selected`, `export-png`, `save-project`, `import`, and `camera`. File pickers retain browser user-activation requirements. |
| `pdfStudioHost.snapshot()`                                             | Returns the host's serializable view snapshot as an object.                                                                                                                                                    |
| `pdfStudioHost.storage`                                                | Reusable storage API documented in [storage.md](storage.md).                                                                                                                                                   |
| `runtime.studioSetState(json)`                                         | Applies a complete serialized UI snapshot; pixels use separate exports.                                                                                                                                        |
| `runtime.studioSetViewport(width, height)`                             | Updates usable CSS dimensions for the native policy.                                                                                                                                                           |
| `runtime.studioResize(width)`                                          | Compatibility width update retaining current height.                                                                                                                                                           |
| `runtime.studioDismiss()`                                              | Returns whether one visible native presentation level consumed dismissal.                                                                                                                                      |
| `runtime.studioWorkspaceState()`                                       | JSON with width/height, size class, phone/short-height flags, destination, task, panel intent/visibility/presentation, navigation-open state, and focus.                                                       |
| `runtime.studioState()`                                                | Native UI snapshot as a JSON string.                                                                                                                                                                           |
| `runtime.studioLayout()`                                               | JSON records for visible positive-sized retained controls: name, text where applicable, type, and bounds.                                                                                                      |
| `runtime.studioImageBounds()`                                          | Displayed document image rectangle as JSON, or `null` when no visible image is available.                                                                                                                      |
| `runtime.studioSetPreview`, `studioClearPreview`, `studioSetThumbnail` | Transfer or clear image pixels separately from JSON state.                                                                                                                                                     |

Diagnostic reads do not modify the document. Bounds use native top-level CSS coordinates,
whose browser origin is the mounted `#out` element. Integrations translating them to
browser pointer coordinates should include `#out.getBoundingClientRect()` offsets,
particularly with safe-area padding or visual viewport panning. JSON-returning runtime
exports require `JSON.parse`; the host's `snapshot()` already returns an object.

## Verification

`workspace.rs` contains eight isolated policy tests:

1. Bounded panels and usable document area across supported dimensions.
2. Landscape/keyboard classification based on height as well as width.
3. Hidden pane intent does not consume operation dismissal.
4. A 844 × 140 landscape keyboard viewport leaves room for sheet Close and an input.
5. Resizing preserves task and open/closed panel intent.
6. Choosing the same tool returns to the canvas; Escape closes one level.
7. Focus restores the previous panel and navigation preserves document intent.
8. Invalid viewport inputs produce finite dimensions.

CI runs these as standalone Rust tests in the core verification job. The ten deterministic
`tests/viewport.test.mjs` tests cover keyboard/offset calculations, pinch normalization,
invalid/missing geometry, measured stage sizes after insets, event coalescing, duplicate
suppression, legacy fallback, visibility/BFCache lifecycle, cancellation, and startup-failure
cleanup. The viewport adapter tests passed locally during implementation.

`tests/browser-smoke.mjs` runs this matrix against the compiled application. The
[publication workflow](../.github/workflows/pages.yml) deploys only when both core
verification and rendered browser checks succeed. The deployed `build-info.json`
identifies the exact application and FerroUI commits used by that release.

| Viewport    | Expected size class | Open Scan panel presentation |
| ----------- | ------------------- | ---------------------------- |
| 320 × 568   | Phone               | Bottom sheet                 |
| 390 × 844   | Phone               | Bottom sheet                 |
| 844 × 390   | Phone               | Side sheet                   |
| 390 × 300   | Phone               | Side sheet                   |
| 768 × 1024  | Tablet              | Left docked panel            |
| 1024 × 768  | Desktop             | Left docked panel            |
| 1280 × 900  | Desktop             | Left docked panel            |
| 1600 × 1000 | Wide                | Left docked panel            |

The browser checks exercise native navigation, tool selection, crop completion/cancellation,
page and comment panes, catalog search, focus, Home/Files routes, retained document state,
touch targets, and host overflow. They produce screenshots and `tmp/responsive-layout.json`
for review. Short-height emulation and policy tests are not physical iOS/Android keyboard
validation.

## Multipage document space and expanded drawers

The retained document surface now supports single-page, continuous, facing-page and grid
layouts. Its bounded page bar keeps navigation and the View drawer reachable without opening
the full task catalog. View preferences and book-cover presentation persist separately from
the document, and page navigation retains magnification. Crop, camera and original comparison
use a focused single-page view while they are active.

The panel header includes **Expand drawer**. On docked layouts the larger panel remains
bounded by a 360-pixel document allowance; compact sheets can use the available body height.
The same close and Escape behavior applies to both panel sizes. The default size is restored
by activating the same control again. See [multipage workspace](multipage-workspace.md) for
layout geometry, preview caching, touch behavior and the host contract.
