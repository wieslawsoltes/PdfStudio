# Editable Office export

`pdf-studio-office` is a platform-independent, reusable Rust crate producing
standard editable DOCX, XLSX and PPTX packages from an explicit source model. It
has no PDF parser, browser dependency, font download, macro execution or network
access. The application adapter supplies actual PDF text occurrences, geometry,
reviewed table candidates and explicit omission records.

The browser and native Fluent **Convert** workflow analyze selected pages, show
candidate table previews and provenance, accept an explicit table selection,
and export the requested format with a conversion report. Existing PDF content
is not modified by an Office export. Format-specific choices stay in the Convert
panel rather than adding persistent document-toolbar controls.

## Public API

```rust
use pdf_studio_office::{
    export, OfficeDocument, OfficeExportOptions, OfficeFormat,
};

let model: OfficeDocument = serde_json::from_str(model_json)?;
let result = export(&model, OfficeFormat::Docx, &OfficeExportOptions::default())?;
std::fs::write("editable.docx", &result.bytes)?;
std::fs::write("conversion.json", serde_json::to_vec_pretty(&result.report)?)?;
```

`OfficeExport` includes binary `bytes`, the exact MIME type, filename `extension`,
and `OfficeConversionReport`. All source models are serializable and reject
unknown fields. Empty documents, malformed geometry, invalid XML characters,
ambiguous source ownership and resource-limit violations return typed errors
without generating a partial file.

| Model | Meaning |
| --- | --- |
| `OfficeDocument` | Title and ordered source pages. |
| `OfficePage` | Width/height, editable text occurrences, table candidates and omitted objects. |
| `OfficeText` | Unique page-local source ID, bounds, rotation, rich runs and alignment. |
| `OfficeRun` | Literal Unicode text, optional font-family name, size, RGB, bold, italic, underline and strike. |
| `OfficeTable` | Unique ID, bounds, rectangular rich-text cells, represented `source_ids`, and `reviewed`. |
| `OfficeOmittedObject` | Source ID, kind and concrete reason the object is not represented. |
| `OfficeExportOptions` | `allow_unreviewed_tables`, false by default. |

Input coordinates use PDF points with a bottom-left origin. Rotation is
counterclockwise in that basis. Source table IDs must refer to text occurrences
on the same page. Accepted tables suppress those original text occurrences to
avoid duplicating their content as separate paragraphs or shapes. Two accepted
tables cannot claim the same source ID. Empty cells must be represented explicitly;
ragged rows, inferred spanning cells and fabricated header semantics are not used.

The application adapter omits text clipped by an explicit region or the effective
page box, and excludes table candidates whose source text was omitted. It does
not reintroduce full hidden logical strings through a candidate-cell fallback.
Each omission has a concrete report finding.

The application adapter accounts for CropBox, `/Rotate`, `/UserUnit`, an authored
frame's affine basis and the first text-show basis of plain text. It reports
source glyph positioning or baseline/spacing effects that Office will recompute.
A bounding box plus rotation is an approximation for text with skew, clipping,
per-glyph placement, or several different text matrices.

## Output behavior

### Word documents

DOCX contains native WordprocessingML paragraphs, rich runs and tables. Text and
reviewed tables are ordered by top edge and left position. Paragraph breaks,
manual line breaks, tabs and literal whitespace remain editable. Font family,
size, color and the supported run styles are written as native properties.

Source page boundaries become document sections with page dimensions and small
margins. Word page dimensions are bounded to a practical 1–22 inch range and the
report records any change. Rotation becomes upright flowing paragraphs and gets a
source-specific finding. Original authoring paragraph styles, columns, text
threads, exact absolute placement and original visual pagination are not claimed.
Office may recompute line breaks and page count using its installed fonts.

### Excel workbooks

Each accepted table becomes a worksheet. Cells are native rich inline strings,
with editable text, styling and wrapping. Source strings beginning with `=`, `+`,
`-` or `@` remain strings; no spreadsheet formula is inferred or executed. Cell
numbers, dates, currency, formulas, merged regions and header roles are not guessed.

Unreviewed geometric candidates are excluded by default. An export with no
accepted tables returns `OfficeError::NoReviewedTables`. Callers may explicitly
set `allow_unreviewed_tables: true`; the report then identifies every such table
as a geometric candidate requiring review. Text outside accepted tables is counted
as omitted and reported per source page. Font sizes over Excel's 409.55-point
limit are reduced with a finding. Each cell is limited to 32,767 UTF-16 code units.

### PowerPoint presentations

Each source page becomes a slide with native editable text shapes and native
DrawingML tables. The package includes slide/master/layout/theme relationships,
not just a collection of loose slide XML parts. Source coordinates are converted
to a top-left EMU basis; text rotation is preserved with the corresponding sign
change. The first source page selects the common canvas, bounded to 1–56 inches.
Other page sizes are uniformly fitted and centered, with a report finding.

Text uses explicit font names and run styling. Table grids remain editable cells.
PDF clipping, skew, arbitrary glyph offsets, complex shading and original font
shaping are not reconstructed by DrawingML text. The report explicitly identifies
these limitations. Shape geometry outside the supported PowerPoint signed-32-bit
EMU range is rejected before serialization.

## Reports and provenance

Every report contains format, page count, exported text-object and table counts,
omitted-object count, and findings. A finding includes a stable `code`, severity,
optional zero-based source page, optional source ID, and a concrete explanation.

Reports always explain named-font substitution and Office's own text layout.
They distinguish declared omitted objects, excluded unreviewed candidates,
explicitly accepted geometric candidates, rotated text approximation, mixed page
sizes and format-specific omissions. The native conversion preview exposes the
geometric candidate's evidence and limitations before the user selects it.
The result does not claim that arbitrary PDF paint has been converted back to the
original authoring document.

Images, vector paths, annotations, attachments, interactive form behavior, source
scripts and signature semantics are outside this editable text/table model. The
PDF adapter reports visible paint that it omits. Adding a future representation
requires a new explicit model and serializer; exporting a page screenshot is not
a substitute for the current editable content contract.

## Resource and package bounds

Validation runs before serializers allocate their output:

- 1–512 pages, with finite dimensions from 1 to 10,000,000 points.
- 50,000 source objects, 50,000 table cells and 50,000 table-source references.
- 100,000 rich runs and 8 MiB of source text plus metadata.
- A conservative 64 MiB XML-expansion work budget, including escaped text,
  styled runs, cells, font names and newline-driven paragraph expansion.
- 1,024-byte source/table IDs, 256-byte font names, and bounded omission metadata.
- Rectangular table grids, at most 16,384 columns and 1,048,576 rows, additionally
  constrained by the global cell budget.
- At most 4,096 package parts, 64 MiB per part and 128 MiB total uncompressed XML.

The ZIP package uses deterministic part ordering, fixed timestamps, deflate and
standard content types. There are no external relationships, embedded macros,
remote templates or inferred executable formulas. XML text and attributes are
escaped, and invalid XML 1.0 control characters are rejected.

## Validation

Native tests validate every XML part, reject DTDs, resolve every internal
relationship, check unique relationship IDs and deterministic output bytes,
exercise Unicode/XML escaping, verify native table representation and literal
formula-like strings, and cover malformed and adversarial expansion inputs.

```bash
PDF_STUDIO_OFFICE_ARTIFACT_DIR=/tmp/pdfstudio-office-validation \
  cargo test -p pdf-studio-office
python crates/pdf-studio-office/tests/validate_with_python.py \
  /tmp/pdfstudio-office-validation
```

The independent Python checks use `python-docx`, `openpyxl`, `python-pptx` and
`lxml` to open each package, inspect actual editable paragraphs/tables/shapes,
verify source strings and rotation, save through each independent consumer and
reopen the result. These checks caught a DrawingML table URI mismatch that a
well-formed-XML check alone could not detect. They do not claim visual rendering
validation in Microsoft Office; application font availability and layout still
require review of the exported file.

## Primary references

- [Open Packaging Conventions package creation](https://learn.microsoft.com/en-us/office/open-xml/general/how-to-create-a-package).
- [WordprocessingML document structure](https://learn.microsoft.com/en-us/office/open-xml/word/structure-of-a-wordprocessingml-document).
- [SpreadsheetML structure](https://learn.microsoft.com/en-us/office/open-xml/spreadsheet/structure-of-a-spreadsheetml-document) and [inline string representation](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.spreadsheet.inlinestring).
- [PresentationML document structure](https://learn.microsoft.com/en-us/office/open-xml/presentation/structure-of-a-presentationml-document), [slide masters](https://learn.microsoft.com/en-us/office/open-xml/presentation/working-with-slide-masters), and [slide layouts](https://learn.microsoft.com/en-us/office/open-xml/presentation/working-with-slide-layouts).
- [Excel font-size implementation limits](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/347b28bd-dabc-4ef5-9fe7-4e57690fbbd4).
- [Office EMU coordinate implementation limits](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/afb7e140-b259-4901-8af4-d4a514f50db9).
