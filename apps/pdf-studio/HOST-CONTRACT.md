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

| Export                                        | Purpose                                                                                                                                                                                                                           |
| --------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `runMain(query)`                              | Initialize the WinUI theme and browser lifetime in `#out`.                                                                                                                                                                        |
| `studioSetState(json)`                        | Apply the camelCase `UiSnapshot` from `crates/pdf-studio-ui/src/state.rs`. Missing fields take defaults.                                                                                                                          |
| `studioSetPreview(rgba, width, height)`       | Set the currently visible image, maximum 8192 × 8192; RGBA length must match.                                                                                                                                                     |
| `studioClearPreview()`                        | Release the current preview.                                                                                                                                                                                                      |
| `studioSetThumbnail(id, rgba, width, height)` | Update one gallery preview.                                                                                                                                                                                                       |
| `studioSetViewport(width, height)`            | Set the usable `#out.clientWidth` and `#out.clientHeight` in CSS pixels, after safe-area insets. This is the preferred adaptive-layout entry point.                                                                               |
| `studioResize(width)`                         | Legacy width-only update that retains the current height; it does not infer a new height from the browser.                                                                                                                        |
| `studioDismiss()`                             | Return whether one visible presentation level consumed dismissal: navigation, supporting panel, or focus mode. It does not itself cancel a document operation.                                                                    |
| `studioWorkspaceState()`                      | Read workspace diagnostics as a JSON string: `width`, `height`, `sizeClass`, `phone`, `shortHeight`, `destination`, `task`, `panel`, `panelVisible`, `panelPresentation`, `navigationOpen`, and `focus`.                          |
| `studioState()`                               | Read the current native UI snapshot as a JSON string.                                                                                                                                                                             |
| `studioLayout()`                              | Read a JSON array of retained-control records with `name`, `text`, `type`, `x`, `y`, `width`, and `height`. Records are effectively visible and have positive bounds; bounds are local to the native top level mounted in `#out`. |
| `studioImageBounds()`                         | Read the displayed image's local `{x,y,width,height}` as a JSON string, including fit, pan, and zoom; the JSON value is `null` when hidden or empty.                                                                              |

The runtime is available as `globalThis.pdfStudio`. Parse the JSON-returning exports with
`JSON.parse`. Diagnostic reads do not change document selection, content, or view state.
The command receiver is `globalThis.pdfStudioHost.dispatch(command)`, accepting a command
object or serialized JSON. Native controls send serialized JSON. The host also exposes
`snapshot()`, returning the serializable view snapshot directly as an object, and the
provider-neutral `storage` API described in [storage.md](../../docs/storage.md).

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

### Keyboard dismissal

Escape is routed through native controls first. TextBox editing and an open ComboBox
dropdown retain their own handling. DocumentCanvas and the shell root handle an unconsumed
Escape outside text editing: dismiss one visible workspace level, then cancel camera,
crop, or shape creation, or clear selection when no workspace layer remains. A panel
hidden by an active operation is not a dismissal target.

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
| `ui-mode`                                   | `value`: `guided` or `advanced`                                                                                                                                                                                                                                           |
| `zoom`                                      | `value`: fit-relative factor, 0.25–8                                                                                                                                                                                                                                      |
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
