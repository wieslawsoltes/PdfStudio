# Browser adapter contract

The browser app is a genuine FerroUI retained control tree rendered through Skia. JavaScript
provides browser capabilities (file pickers, camera, persistence, OCR, and workers); it does not
render the application controls. Import `setupHost(runtime)` from `host.js` before `runMain`.
The returned `ready()` callback runs once the control tree exists. Host changes should be queued
to a microtask instead of re-entering a control event synchronously.

## Exports

| Export | Purpose |
| --- | --- |
| `runMain(query)` | Initialize the WinUI theme and browser lifetime in `#out`. |
| `studioSetState(json)` | Apply the camelCase `UiSnapshot` from `crates/pdf-studio-ui/src/state.rs`. Missing fields take defaults. |
| `studioSetPreview(rgba, width, height)` | Set the currently visible image, maximum 8192 × 8192; RGBA length must match. |
| `studioClearPreview()` | Release the current preview. |
| `studioSetThumbnail(id, rgba, width, height)` | Update one gallery preview. |
| `studioResize(width)` | Select adaptive layout from CSS viewport width. |
| `studioState()` | Read the current snapshot for diagnostics. |
| `studioLayout()` | Read real control names, text, and viewport bounds for end-to-end tests. |

The command receiver is `globalThis.pdfStudioHost.dispatch(serializedJson)`.

## Commands

All commands carry `type`. These have no additional fields: `new-document`, `import`, `camera`, `camera-capture`,
`camera-switch`, `camera-close`, `undo`, `redo`, `duplicate`, `delete`, `auto-crop`, `auto-enhance`,
`reset`, `add-blank`, `sample`, `auto-deskew`, `crop-cancel`, `select-all`, `apply-to-all`, `remove-annotations`, `ocr`,
`export`, `export-selected`, `export-png`, `save-project`, and `open-project`.

| Type | Additional fields |
| --- | --- |
| `rename-document`, `rename-page` | `value`: text |
| `select-page` | `id`: page ID |
| `select-page-toggle` | `id`: page ID; `value`: boolean |
| `move-page` | `direction`: -1 or +1 |
| `rotate` | `degrees`: 90 |
| `tool` | `tool`: `select`, `crop`, `text`, `ink`, `highlight`, or `redact` |
| `zoom` | `value`: fit-relative factor, 0.25–8 |
| `compare` | `value`: show unprocessed original |
| `crop-change`, `apply-crop` | `points`: four normalized clockwise points, TL/TR/BR/BL |
| `crop-aspect` | `value`: auto, a4, a4-landscape, letter, or letter-landscape |
| `preset` | `value`: `original`, `auto`, `grayscale`, `bw`, or `color` |
| `adjust` | `key`, `value`: brightness/contrast/saturation/temperature/tint/highlights/shadows -100–100; shadow/denoise/sharpen 0–100; deskew -15–15 degrees; exposure -200–200 (hundredths of EV); gamma 50–200 (%); lens -10–10 (coefficient × 100) |
| `export-option` | `key`, `value`: `paper` (A4, A3, A5, Letter, Legal, original), `orientation` (auto, portrait, landscape), `dpi` (72–600), `quality` (40–100), `margins` (0–30 mm), `pageNumbers` (boolean), `format` (jpeg/png), `author`, `subject`, or `watermark` |
| `text-option` | `key`, `value`: `text`, `color` (CSS hex), or `size` (6–72 pt) |
| `ocr-option` | `key`: language; `value`: eng, pol, or eng+pol |
| `annotate` | `kind`: text; `point`: normalized position |
| `annotate` | `kind`: ink, highlight, or redact; `points`: normalized stroke points or rectangle start/end |

Crop gestures are validated for convexity locally; the processing core still validates geometry
at the trust boundary. Source originals stay in the host. Every image sent to the UI is a bounded
preview; exporting must render from the original at the requested DPI.
