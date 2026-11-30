# Native PDF text editing

`pdf-studio-pdf` performs text layout and writes native PDF text operators. Text
frames do not rasterize the page or replace unrelated page resources. The browser
and native UI use the same serializable models and the same Rust implementation.

## Explicit frames and rich runs

`Command::AddTextFrame { page, frame }` creates a frame.
`ObjectEdit::ReplaceTextFrame { frame, matrix }` replaces a selected text occurrence
using its exact object ID and fingerprint. An omitted `matrix` uses page coordinates;
the inspector supplies the saved frame matrix when retaining an existing frame's
rotation, scale or skew. Existing transaction, history and source-revision rules
apply to these commands.

```json
{
  "rect": [72, 560, 440, 720],
  "runs": [
    {
      "text": "A styled paragraph ",
      "font": "registered:Report Sans",
      "size": 18,
      "color": [0.08, 0.12, 0.22],
      "weight": 400,
      "italic": false,
      "letter_spacing": 0,
      "word_spacing": 0,
      "baseline_shift": 0,
      "underline": false,
      "strike": false,
      "language": "en"
    },
    {
      "text": "continues in another color.",
      "size": 14,
      "color": [0.1, 0.3, 0.8],
      "underline": true
    }
  ],
  "alignment": "start",
  "direction": "auto",
  "writing_mode": "horizontal",
  "line_spacing": 1.2,
  "paragraph_spacing": 0,
  "overflow": "error"
}
```

Coordinates are unrotated PDF default user space, before page `/Rotate` and
`/UserUnit`. The frame rectangle is `[left, bottom, right, top]`. Font size is the
text-space size; page and object transforms can change the physical printed size.

Only `rect`, `runs` and each run's `text` are required. A run defaults to 12-point
black text, weight 400, no italic, zero spacing/shift, and no decorations. An omitted
font uses the registered default, or standard Helvetica when no default is present.
Font size is limited to 1–1000. Frame line spacing is a multiplier between 0.5 and
10; paragraph spacing is an additional distance in PDF units.

| Property | Values |
| --- | --- |
| `alignment` | `start`, `end`, `left`, `center`, `right`, `justify` |
| `direction` | `auto`, `ltr`, `rtl` |
| `writing_mode` | `horizontal`, `vertical_rl`, `vertical_lr` |
| `text_orientation` | `upright` (default), `mixed`, `sideways` |
| `overflow` | `error`, `clip` |

Wrapping crosses style boundaries, respects Unicode line-break opportunities,
and uses grapheme boundaries for an overlong word. Bidirectional paragraph levels
are resolved before shaping each visual run. Rustybuzz performs OpenType shaping
with the actual selected font, script and language. Final lines are reshaped after
wrapping so joining and ligatures are evaluated in their final context.

`layout_text_frame(&frame)` returns measured lines, positioned glyphs, logical
UTF-8 cluster ranges, actual advances, overflow and font-match warnings without
changing the document. `overflow: "error"` makes an overflowing edit fail atomically.
`overflow: "clip"` explicitly retains all logical text and clips its rendering to
the frame. Line bounds describe typographic line boxes; italic ink overhang can
extend beyond its advance. An explicit clip always limits visible paint.

Vertical modes use top-to-bottom advances and right-to-left or left-to-right
columns. `text_orientation: "upright"` keeps every glyph upright. `mixed` follows
the pinned Unicode 17 Vertical_Orientation data: Latin normally rotates clockwise,
while ideographs remain upright. `Tr` characters use an actual font-provided
vertical alternate when shaping supplies one, otherwise the glyph rotates;
`Tu` characters remain upright if no alternate exists. `sideways` shapes horizontal
runs and rotates them. Orientation is split at grapheme boundaries, and each
positioned glyph reports `rotation_degrees`. Embedded fonts carry `W2`/`DW2`
vertical metrics, with the glyph origin compensated in the rotated basis.

An authored frame is one logical selectable text object, including its underline
and strike paths. Its rich runs, frame settings and coordinate basis persist in
marked-content metadata through save/reopen, affine edits and portable copy.
`ActualText` carries the logical frame text, and per-glyph ToUnicode mappings carry
the shaped clusters. TrueType output includes an explicit CID-to-glyph map; CFF output uses an
explicit character-code-to-CID CMap and the real CFF charset. Glyph substitution
does not turn extracted logical text into glyph IDs.

## Fonts and portable reuse

The engine exposes:

```rust
let container = inspect_font_container(font_file_bytes)?;
// Display container.faces, including embeddable/reason, before selecting a face.
let selected = extract_font_face(font_file_bytes, face_index)?;
editor.set_default_font(&selected)?;
editor.register_font_face("Report Sans", font_file_bytes, face_index)?;
let available = editor.fonts()?;
let measured = editor.layout_text_frame(&frame)?;
```

The inventory reports `key`, `name`, `family`, `postscript_name`, `weight`, `italic`,
`embedded`, `registered`, `reusable` and an optional reason. Keys accepted by the
resolver include `default`, `registered:<name>`, `pdf:<number>:<generation>` and
`standard:<BaseFont>`. A family/name request selects the nearest available actual
weight and italic face. An exact font key retains that face; requesting a different
style with that exact face produces a warning if the actual face differs. The
renderer does not synthesize bold or italic outlines.

Newly saved frame metadata normalizes font references to
`embedded:<SHA-256 of the normalized standalone font program>` or `standard:<BaseFont>`.
The associated font resource stores the same identity. Reopening or copying a frame
to another document can therefore reflow with the exact embedded font even after
PDF object numbers change or a session registration disappears. The resolver
verifies the program bytes against the stored identity. FontFile2 and OpenType FontFile3 resources are reused by actual decoded program
bytes rather than by a potentially ambiguous font name.

Supported input containers and emitted PDF resources:

| Input | Registration and embedding |
| --- | --- |
| Standalone TrueType with `glyf` | Full FontFile2 program and CIDFontType2 with explicit CIDToGIDMap. |
| CFF1 OpenType, name-keyed | FontFile3 `/Subtype /OpenType`, CIDFontType0 and an explicit Encoding CMap; CID equals the glyph index as required by the PDF OpenType convention. |
| CFF1 OpenType, CID-keyed | CIDFontType0, actual CFF charset CIDs and the font's ROS collection identity; no CIDToGIDMap is written. |
| TTC / OTC | The selected actual face is extracted to a standalone sfnt. Shared collection tables remain referenced only during inspection, avoiding repeated full copies. |
| WOFF1 | Bounded zlib decompression, table extent/length/checksum checks, and standalone sfnt reconstruction. |
| WOFF2 without transformed tables | Bounded Brotli decompression and sfnt reconstruction, including CFF1 OpenType. Null-transform `glyf`/`loca` is supported. |

The browser stages a font file, displays actual face names, weight, italic state,
and any embedding restriction, and imports only after **Import selected face**.
Inspection and extraction run in the worker through `inspectFontContainer` and
`extractFontFace`; source bytes stay transient and are omitted from UI snapshots.
A changed document/selection invalidates the pending import. The existing named
font payload contains normalized standalone bytes, so later worker operations do
not silently choose face zero from a collection.

WOFF2 transformed `glyf`, `loca`, `hmtx`, and collection reconstruction are explicit
unsupported cases with the table/transform reason. Supply a static TTF/OTF or
WOFF1 for those files. CFF2 requires static CFF1 or `glyf` instantiation; raw Type 1,
raw CFF without a Unicode cmap, Type 3, and bitmap-only/color-only outline-less
programs cannot be registered for this text shaper. Existing PDF resources remain
preserved when unrelated content is edited. No missing glyph is fabricated, and
embedding flags that prohibit outline embedding are rejected. Variable font axis
selection and color-glyph paint reconstruction are not implemented; use a static
outline face for deterministic portable editing.

A subset font may lack newly entered characters. Missing glyphs produce an error
before committing an edit and require choosing a font containing those glyphs.
A font-family request selects an available actual face; bold/italic outlines are
not synthesized and no system or network font is silently downloaded.

Limits include 32 MiB per source container and expanded program, 256 collection
faces, 4,095 sfnt tables, 64 named registrations, and 128 MiB for registered/default
programs. Layout caps distinct fonts at 64 and combined programs at 128 MiB, with
1,024 runs, 1,000,000 source UTF-8 bytes, 200,000 glyphs, 4,096 lines and bounded
shaping work per frame. Font size is 1–1,000 PDF units.

## Linked text stories

`Command::ApplyTextStory { story }` creates or replaces a complete ordered frame
chain. `layout_text_story(&story)` previews the same layout without mutation;
`stories()` returns stored source, refreshed target fingerprints, missing frames,
ambiguous duplicated linkage and warnings.

```json
{
  "id": "article-1",
  "runs": [{"text": "Complete rich source text flows through these frames.", "size": 12}],
  "frames": [
    {"page": 0, "rect": [40, 60, 280, 740]},
    {"page": 1, "rect": [40, 60, 280, 740]}
  ],
  "alignment": "start",
  "direction": "auto",
  "writing_mode": "horizontal",
  "text_orientation": "upright",
  "line_spacing": 1.2,
  "paragraph_spacing": 0,
  "overflow": "error"
}
```

Each frame optionally names an existing `target: {id, fingerprint}` and a six-value
`matrix`. Omitted matrices retain the authored target's exact frame basis, or use
page coordinates for a new frame. `target_page` identifies the source page when a
target moves to a different destination `page`. The destination receives native
text with the requested basis, and the old occurrence is removed inside the same
transaction. Frames removed from the new chain are retired rather than leaving
stale duplicated text on their previous pages.

Preview records `source_start`/`source_end` UTF-8 byte offsets for every frame,
`overset_start`, `overset_text`, and `complete`. Complete measured lines consume
source whitespace and paragraph separators once. Continuations retain the original
paragraph's resolved base direction even when the next frame begins in another
script. Run styles are sliced on valid source boundaries. All targets, fingerprints,
geometry and layouts are validated before the editor commits any page change.

`overflow: "error"` rejects unplaced source atomically. `keep_overset` saves all
logical source, including text that is not painted. A versioned private catalog
manifest stores the source and frame ordering; per-frame marked-content metadata
stores its linkage. Content-addressed font resources needed only by overset source
remain reachable during save pruning. Reopening can therefore enlarge a frame and
shape previously unpainted text without requiring the original font registration.

Stories are bounded to 128 frames, 256 stored stories and 16 MiB of cumulative
source considered across frame layout attempts. Missing or copied/ambiguous frames
are reported for repair. Story linking is explicit authoring; it is not inferred
silently from unrelated PDF paint operations.

The native story composer separates source, frame/page layout and typography into
expanders, previews consumed ranges and overset source, and applies the chain as
one undoable source revision. Selecting an existing story preserves its rich runs
and affine geometry. Find/replace on a linked frame updates the corresponding
UTF-8 range of the complete story source and reflows the chain atomically; rich
ordinary frames retain their per-run styles and saved coordinate basis.

## Reviewable paragraph, table and reading-order analysis

`analyze_text(page)` returns source occurrence IDs/fingerprints, exact bounds,
visibility, clipping provenance, available Unicode, authored-frame presence, and transform provenance.
`PageObject.text_basis` records the first text-show basis including CTM, Tm,
horizontal scale and rise; `matrix` alone is the graphics CTM. An authored
`text_frame_matrix` takes precedence. The first-show basis is not evidence that
all glyphs in an arbitrary BT/ET sequence share one transform.

The analysis proposes horizontal paragraph groups from nearby visual lines,
rectangular tables from repeated nonoverlapping column starts, and separate
geometric versus original paint-order candidates. Every candidate includes the
algorithm/version, geometric evidence, explicit limitations and an uncalibrated
heuristic score. Rotated/skewed text remains in source provenance and is excluded
from horizontal paragraph/table grouping. Hidden optional-content paint and clipped logical text are not included in
visible structure proposals. `PageObject.clipped` includes truncated paint bounds,
text clipping, conservative nonrectangular clip uncertainty, and clipped children
inside authored frames. This prevents overset logical text from becoming inferred
paragraph/table content during conversion.

Parallel columns can resemble tables; headers, spanning cells, numeric data types,
footnote relations and accessibility roles are not guessed. Preview separators are
clearly identified as inserted spaces/newlines. Selecting a candidate selects its
actual source objects; assigning semantics or exporting it as a table requires
review. Analysis does not modify the PDF and caps visible text occurrences at
10,000 per page. Editable Office conversion uses these explicit source models;
see [Office export](office-export.md).

## Filtered inline images

Native content inspection recognizes deterministic inline-image boundaries for
Flate, ASCIIHex, ASCII85, RunLength, LZW and JPEG/DCT first filters. LZW handles
`EarlyChange` 0/1; JPEG framing skips metadata segments and entropy stuffing.
Filter chains and DecodeParms are preserved. An embedded ` EI ` byte sequence
inside actual encoded samples cannot prematurely end the image.

Promotion writes an Image XObject with the original encoded samples and filter
pipeline, retaining the occurrence's transform and neighboring content. Raw images
with known color-space/component counts use exact sample lengths. Unknown raw
color-space lengths and unsupported framing fail closed; inline CCITT requires a
fax bitstream decoder and reports that exact reason. The helper does not claim to
re-encode arbitrary image codecs. Existing XObject image replacement APIs remain
independent from this inline-image boundary handling.

## Character maps from existing PDFs

Source inspection segments character bytes using the declared codespaces before
mapping codes to CIDs or Unicode. It supports `bfchar`, `bfrange`, `cidchar`,
`cidrange`, notdef ranges, UTF-16 surrogate pairs, multi-scalar destinations,
embedded `/UseCMap`, named `usecmap`, horizontal widths and vertical `W2`/`DW2`.
CIDs are not assumed to be Unicode values.

Native applications provide named resources explicitly:

```rust
for name in editor.required_cmaps()? {
    // Fetch from the application's trusted resource bundle or provider.
    editor.register_cmap(&name, resource_bytes_for(&name))?;
}
// Requery: a registered map can reveal a missing inherited parent.
let remaining = editor.required_cmaps()?;
```

`CMapRegistry` is independently reusable and accepts both raw Adobe CMaps and
PDF.js packed `.bcmap` resources. `get(name)` resolves inheritance and returns a
`PdfCMap`; `required(document)` lists missing exact names; and
`embed_into_document(document)` materializes self-contained standard PDF CMap
streams for a portable resource graph. When ToUnicode is absent, known Adobe GB1,
CNS1, Japan1 and Korea1 collections use the explicitly supplied corresponding
`Adobe-<collection>-UCS2` map. Unknown collections remain undecoded until an exact
mapping is available.

The browser lazily loads the required files from its pinned PDF.js CMap bundle.
The Rust engine has no network dependency. Resolution rejects cycles and malformed
or oversized resources. Limits include 256 registered maps, 32 MiB per resource,
64 MiB total encoded resources, 128 MiB decoded mapping allocations, 2 million
registered mapping records, 100,000 mappings in one resolved chain, and 16 levels
of inheritance. Character lookup uses indexed, precedence-aware ranges rather
than scanning all entries for every glyph.

## Verification

Native regression tests cover shaped Arabic/Latin ligatures, Hebrew/Latin bidi,
combining sequences, style-preserving wrapping, grapheme emergency wrapping,
vertical mixed orientation, actual CFF and deliberately nonidentity CID-keyed
resources, TTC face extraction, WOFF1/WOFF2 normalization, font permission failures,
registry-free save/reopen, UTF-8 source continuation, retained overset-only fonts,
frame relocation/retirement, stale-target rollback, geometric candidate provenance,
and filtered inline-image sample preservation.

```bash
cargo test -p pdf-studio-pdf --test text_interop --test text_layout --test objects
node --test tests/text-tools.test.mjs tests/font-import.test.mjs tests/pdf-text-frame-host.test.mjs
```

`PDF_STUDIO_TEXT_ARTIFACT_DIR` retains interoperability PDFs when running the native
text tests. Independent Poppler text extraction and rasterization were exercised
for the CFF/CID/WOFF/TTC, mixed vertical, linked-story and filtered-inline fixtures;
CFF/CID glyph paint and logical Unicode extraction were both checked. Synthetic
font outlines are test geometry, not application fallback fonts.

To verify every CMap in the pinned PDF.js bundle:

```bash
PDF_STUDIO_ALL_CMAPS="$PWD/node_modules/pdfjs-dist/cmaps" \
  cargo test --locked -p pdf-studio-pdf --test text_cmaps
```

## Primary format references

- [ISO 32000-1 PDF specification](https://opensource.adobe.com/dc-acrobat-sdk-docs/pdfstandards/PDF32000_2008.pdf), particularly composite fonts, CMaps, FontFile3/OpenType and inline images.
- [Microsoft OpenType CFF specification](https://learn.microsoft.com/en-us/typography/opentype/spec/cff), CFF1 outlines and charset identity.
- [ttf-parser CFF table API](https://docs.rs/ttf-parser/0.25.1/ttf_parser/cff/struct.Table.html), actual glyph-to-CID lookup.
- [W3C WOFF1 specification](https://www.w3.org/TR/WOFF/) and [WOFF2 specification](https://www.w3.org/TR/WOFF2/), wrapper tables, transforms and sfnt reconstruction.
- [Unicode UAX #50](https://www.unicode.org/reports/tr50/) and the pinned [Unicode 17 VerticalOrientation data](https://www.unicode.org/Public/17.0.0/ucd/VerticalOrientation.txt). The source license is in `crates/pdf-studio-pdf/UNICODE-LICENSE.txt`.
