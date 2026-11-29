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

Vertical modes use upright glyphs with top-to-bottom advances and right-to-left or
left-to-right columns. The output uses `Identity-V` and explicit `W2`/`DW2` metrics
for embedded TrueType fonts. Automatic sideways orientation of Latin within a
vertical paragraph is not currently inferred.

An authored frame is one logical selectable text object, including its underline
and strike paths. Its rich runs, frame settings and coordinate basis persist in
marked-content metadata through save/reopen, affine edits and portable copy.
`ActualText` carries the logical frame text, and per-glyph ToUnicode mappings carry
the shaped clusters. The output includes an explicit CID-to-glyph map, so glyph
substitution does not change text extraction into glyph IDs.

## Fonts and portable reuse

The engine exposes:

```rust
editor.set_default_font(ttf_bytes)?;
editor.register_font("Report Sans", ttf_bytes)?;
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
`embedded:<SHA-256 of the actual TrueType program>` or `standard:<BaseFont>`.
The associated font resource stores the same identity. Reopening or copying a frame
to another document can therefore reflow with the exact embedded font even after
PDF object numbers change or a session registration disappears. The resolver
verifies the program bytes against the stored identity. FontFile2 resources are
reused by actual decoded bytes rather than by a potentially ambiguous font name.

Registered programs must be standalone TrueType fonts with `glyf` outlines. CFF,
Type 1, Type 3, TTC and WOFF programs already in a PDF remain preserved, but this
new-text renderer requires an available TrueType program or a supported standard
Latin face. A subset font may lack the newly entered characters; missing glyphs
produce an explicit error and require choosing a suitable font. The engine neither
downloads fonts nor invents substitute glyphs.

Limits include 32 MiB per registered program, 64 named registrations and 128 MiB
for named programs plus the default. Frame layout also caps distinct fonts and
their combined program bytes, caches repeated resolution, and bounds shaping work,
glyph count, text size, run count and line count.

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

The native text tests exercise Arabic and Latin ligatures, Hebrew mixed with Latin,
combining sequences, Polish/Greek/Cyrillic text, style-preserving wrapping,
grapheme-safe emergency wrapping, alignment, justification, paragraph spacing,
upright vertical columns, actual saved font resources, registry-free font reuse,
transactional overflow and total font memory limits. CMap tests include packed
Japanese resources, inherited vertical maps, exact collection Unicode, malformed
input, missing resources and portable registry-free reopen.

To additionally verify every CMap shipped with the application's pinned PDF.js:

```bash
PDF_STUDIO_ALL_CMAPS="$PWD/node_modules/pdfjs-dist/cmaps" \
  cargo test --locked -p pdf-studio-pdf --test text_cmaps
```

`PDF_STUDIO_TEXT_ARTIFACT_DIR` can be set while running `--test text_layout` to
retain rich and vertical PDF fixtures for independent rendering/extraction.

Frames remain explicit editing units. This implementation does not infer arbitrary
document-wide paragraph threads, table cells or linked text boxes from unrelated
paint operations. Reflow affects the selected frame's logical runs; existing
surrounding page content remains native and untouched.
