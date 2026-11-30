# Pdf Studio WebAssembly engine

The `wasm32-unknown-unknown` module exposes the same portable Rust imaging and
PDF engines used by native hosts. Build with the pinned browser environment,
then run `wasm-bindgen --target web`. The repository's `build:host` script does
both steps and places the generated module in `dist/engine`.

## Image processing

```js
import init, {detect, process_image} from './engine/pdf_studio_wasm.js';
await init();

const detection = JSON.parse(detect(rgba, width, height, '{}'));
const processed = process_image(rgba, width, height, JSON.stringify({
  quad: detection.quad,
  adjustments: {illumination: 0.8, sharpness: 0.35},
}));
try {
  const outputWidth = processed.width;
  const outputHeight = processed.height;
  const outputPixels = processed.take_pixels(); // Uint8Array, transfer once
  // Give these pixels to the host canvas, encoder, or PDF composer.
} finally {
  processed.free();
}
```

`detect` and `skew` return small JSON descriptions. `process_image` returns an
owned RGBA buffer and dimensions. Original pixels, result pixels, JPEG streams,
and PDF bytes are never expanded to JSON arrays. Invalid dimensions, byte
lengths, settings, and document data become JavaScript `Error` instances.

## Native PDF composer in the browser

The composer accepts the portable `pdf-studio-document::Document` schema. This
schema contains document metadata, ordered pages, layouts, annotations, OCR, and
immutable source references. Its page ids are numeric Rust `u64` identifiers,
passed as JavaScript **`bigint`** to the typed-array methods.

```js
import {PdfComposer} from './engine/pdf_studio_wasm.js';

const document = {
  version: 1,
  metadata: {title: 'Captured document', author: 'Pdf Studio'},
  pages: [{
    id: 1,
    source: {
      key: 'original-scan', name: 'Scan', width, height,
      mime_type: 'image/png',
    },
    label: 'Scan',
    rotation: 0,
    layout: {paper: {kind: 'a4'}, orientation: 'portrait'},
  }],
  next_id: 2,
};

const composer = PdfComposer.begin(
  JSON.stringify(document),
  JSON.stringify({page_numbers: true, searchable: true}),
);
try {
  composer.pushRgba(1n, processedRgba, processedWidth, processedHeight);
  // Alternatively: composer.pushJpeg(1n, jpegBytes, jpegWidth, jpegHeight).
  const pdfBytes = composer.finish();
  const pdfBlob = new Blob([pdfBytes], {type: 'application/pdf'});
} finally {
  composer.free();
}
```

`pushRgba` preserves transparency through a PDF soft mask. `pushJpeg` validates
the JPEG frame metadata and embeds the original grayscale/RGB JPEG stream
without recompression. Images may arrive in any order; matching uses page ids.
If pixels were already rotated by `process_image`, leave the document page's
`rotation` at zero to avoid applying the same rotation twice.

The composer rejects duplicate page images, unknown page ids, missing pages at
finish, malformed buffers, unsupported layouts, and invalid options. A failed
finish retains the session, so the host can provide a missing image and retry.
A successful finish releases all retained inputs and closes the session;
another export requires a new composer. Properties `totalPages`,
`suppliedPages`, and `retainedBytes` expose progress and memory use.

This image composer has separate limits of 500 pages, 16 MiB of document JSON, 64 KiB of export options,
and 256 MiB of retained processed image data. JPEG inputs often use less memory
than RGBA. This bridge currently retains all page inputs until final PDF
assembly; it does not claim disk-backed streaming export of unbounded jobs.
These image-composition limits do not cap the native PDF workspace, which can
open up to 10,000 source-backed pages using the original-PDF editor and assembly path.

## Worker protocol

`web/processing-worker.js` supports the existing `ready`, `detect`, `skew`, and
`process` operations plus these optional composition operations:

| Operation | Payload | Result |
| --- | --- | --- |
| `pdf-begin` | `document`, optional `options` | `composerId`, `totalPages` |
| `pdf-push-rgba` | `composerId`, `pageId`, `pixels`, `width`, `height` | `suppliedPages`, `retainedBytes` |
| `pdf-push-jpeg` | `composerId`, `pageId`, `bytes`, `width`, `height` | `suppliedPages`, `retainedBytes` |
| `pdf-finish` | `composerId` | `bytes`, transferred as an ArrayBuffer |
| `pdf-abort` | `composerId` | `true`; resources released |

Every request has an `id` echoed in its response. Failures return `{id, error}`.
Worker `pageId` accepts a positive safe integer, an integer string, or a bigint;
it checks the full `u64` range before calling Wasm. At most two export sessions
can coexist in one worker. The browser application's current PDF adapter can
continue using its own exporter; this is a separately reusable public engine
API, not an implicit change to that adapter's document schema.

## Existing-document checkpoints

`PdfEditorSession` accepts a `Uint8Array` and JSON open options. The binding copies
the input into one owned Wasm allocation; native parsing retains shared stream
slices of that allocation. The caller's JavaScript input is not detached by
construction. Registering fonts alone does not mutate the PDF.

`save()` and `saveCheckpoint()` return complete PDFs. The additive
`saveCheckpointDelta()` returns a `PdfCheckpointArtifact`:

```js
const checkpoint = editor.saveCheckpointDelta();
try {
  const kind = checkpoint.kind(); // append | replace | unchanged
  const baseLength = checkpoint.baseLength();
  const length = checkpoint.length();
  const bytes = checkpoint.takeBytes(); // Uint8Array, move once
  // Validate the predecessor before composing an append. For replace, bytes
  // already contains the complete file; unchanged carries an empty buffer.
  const source = kind === 'replace'
    ? new Blob([bytes], {type: 'application/pdf'})
    : new Blob([previousSource, bytes], {type: 'application/pdf'});
  if (previousSource.size !== baseLength || source.size !== length)
    throw new Error('Checkpoint source identity mismatch');
} finally {
  checkpoint.free();
}
```

`saveCompacted()` returns a complete PDF without changing the editor's working
checkpoint. Dirty or multi-section sources are rewritten to one reachable
revision; unchanged single-section sources retain their exact original bytes.
The app applies it to its own working revisions and uses native inspection to
preserve signed/encrypted sources, even when portable metadata requests
compaction. Raw imported incremental sources also retain their original export
path unless independently edited. See the
[native contract](../pdf-studio-pdf/README.md) for rewrite policies and limits.

## Cross-boundary validation

```sh
npm run build:host
PDF_STUDIO_REQUIRE_WASM=1 node --test tests/wasm.test.mjs
```

The tests load the **actual generated web bindings and Wasm binary** with
`initSync`, decode the authored photographic PNG, detect its known corners,
rectify to a known aspect, measure lighting improvement, and check black/white
output. They exercise buffer ownership and useful error propagation. PDF tests
parse the generated bytes independently with `pdf-lib` and PDF.js to check
page count, A4/Letter media sizes, metadata, Unicode text and OCR extraction,
alpha masks, byte-for-byte JPEG preservation, `u64` ids above JavaScript's safe
integer range, and export lifecycle behavior. The worker's actual source is
also exercised with a message sink to validate binary transfer lists and
session cleanup.

Core CI reports an explicit skip when the engine has not been built. Set
`PDF_STUDIO_REQUIRE_WASM=1` in the browser build job to make missing artifacts a
failure. `PDF_STUDIO_ENGINE_DIR` can point the tests at another generated engine
directory.
