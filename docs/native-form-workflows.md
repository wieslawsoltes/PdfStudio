# Native form workflows

The reusable `pdf-studio-pdf::form_workflows` module adds native field authoring,
declarative calculations, bounded XFA dataset exchange, and explicit conversion
of an existing XFA form's native PDF fallback. `PdfEditor` exposes the report,
packet bytes, dataset bytes, and transactional commands. The app routes these
through its native Forms workspace and the same undo/redo document pipeline.

## Public API

```rust
pub fn inspect(
    document: &lopdf::Document,
    max_stream_bytes: usize,
    max_pages: usize,
) -> Result<FormWorkflowReport>;

pub fn export_xfa_packets(
    document: &lopdf::Document,
    max_stream_bytes: usize,
) -> Result<Vec<XfaPacketData>>;

pub fn export_xfa_datasets(
    document: &lopdf::Document,
    max_stream_bytes: usize,
) -> Result<Option<Vec<u8>>>;

pub fn export_form_data(
    document: &lopdf::Document,
    format: FormDataFormat,
    fields: &[String],
    max_bytes: usize,
    max_pages: usize,
) -> Result<Vec<u8>>;

pub fn apply(
    document: &mut lopdf::Document,
    command: &FormWorkflowCommand,
    max_stream_bytes: usize,
    max_pages: usize,
) -> Result<EditOutcome>;
```

Use `PdfEditor::apply(&[Command::FormWorkflow { command }])` in an application
that registers fonts. It carries the editor's font state through the transaction
and checks the editor's object/page/stream limits. The standalone `apply` helper
uses its own default font state. Public mutation APIs stage a candidate document
and font state; a failure publishes neither. `PdfEditor::apply` stages one
candidate per atomic multi-command batch, avoiding a full document copy for
each form operation inside that batch.

The report contains `fields`, `calculations`, `calculation_order`, and `xfa`.
Packet inventories contain names, sizes, and bounded XML diagnostics. Raw XML
packet bytes are exported separately so they are not duplicated into routine UI
snapshots.

## Field editing and authoring

`PatchField` changes read-only, required, no-export, tooltip, mapping name,
default value, multiline/password flags, maximum text length, alignment, font
size, text color, and choice options. Explicit `clear` keys remove optional
properties. Default values are validated against the resulting field settings;
they do not overwrite the current value. Visual changes regenerate native
normal appearance streams. Choice export values must be unique.

`RenameField` renames a terminal field's partial name, retaining its hierarchy
and updating declarative calculation references. Existing foreign scripts are
preserved, and a warning explains that their text has not been rewritten.
`DeleteField` removes its widgets from page annotation arrays, trims empty field
ancestors and calculation-order references, and removes tagged OBJR ownership
without deleting unrelated content. Deletion refuses signed signatures and
inputs still used by another declarative calculation.

`AddSignatureField` creates an empty `/FT /Sig` field with a native normal
appearance, page association, tooltip, and `/SigFlags`. It does not manufacture
a cryptographic signature. Certificate signing is a separate workflow.

`AddRadioGroup` accepts a page, partial name, two to 256 `RadioWidget` options
(`value`, `rect`), an optional selected export value, and tooltip. It creates a
separate `/FT /Btn` group with the Radio flag and child widgets. Each widget has
vector circular `Off` and export-state appearances; parent `/V`, initial `/DV`,
and widget `/AS` agree. Export states are unique, bounded, nonempty, and cannot
be `Off`. Ordinary `SetFieldValue(Name(...))` changes the exclusive selection.
The rectangles define the radio controls; page content supplies any surrounding
question and choice labels.

Password fields require special treatment: ISO 32000-1 Table 228 describes
masked transient input and recommends never writing its value into the PDF.
The engine therefore refuses nonempty password values/defaults and calculation
inputs/targets. Empty password fields can be authored and cleared. Inspections
do not expose password values already present in malformed external files.
Changing password properties requires clearing stored values first. Clearing a
field removes `/V`, `/DV`, and `/RV` and rebuilds the empty appearance. The
`ClearFieldValues` command localizes inherited values/defaults to unaffected
siblings before clearing the selected branch, preserving the siblings' data.
This authoring API does not provide a transient submit-password runtime.

## Standard form-data exchange and reset

`FormDataFormat` selects `Fdf` or `Xfdf` (`fdf`/`xfdf` in JSON).
`export_form_data` exports all native fields when its selection is empty;
selected parent names include their descendants. It preserves hierarchical
names and actual choice/button export values. The exporter includes empty
values, and always excludes NoExport, password, signature, and pushbutton
fields. FDF uses a real `%FDF-1.2` object graph, text/name/array values, nested
field dictionaries, and a cross-reference table. XFDF uses its standard
namespace, nested `<field>` elements, escaped Unicode text, and repeated
`<value>` elements for multiple selections.

`ImportValues { format, data, ignore_unknown }` accepts raw bytes and matches
fully qualified names exactly. Nested and flat qualified XFDF field names are
supported, as are direct/indirect FDF field dictionaries and legal xref-less
FDF. A missing field rejects the whole import unless `ignore_unknown` is
explicitly enabled. Duplicate names, invalid field values, changed read-only
fields, excessive input, unsupported rich text, and unsafe XML reject the
operation atomically. Equal read-only values are retained without regenerating
their appearances. Imported derived fields are recalculated from their saved
rules after all inputs have been applied.

This is a field-value exchange API. It does not import FDF/XFDF scripts,
actions, annotations, appearance overrides, field flags, document links,
embedded files, or encrypted FDF payloads. Existing document actions remain
unchanged and are not executed. Signatures continue to use the signing
workflow. The ordinary signed-document edit guard applies to these commands.

`ResetValues { fields }` restores defaults for the selected fields/subtrees,
or all fields when empty, then recalculates once. Missing defaults clear the
field; password fields are explicitly cleared, including stored defaults.
Empty signatures and pushbuttons have no scalar value to reset. Signed
signature fields are never reset.

`ClearFieldValues { name }` clears both current and default values in one
transaction and generates the correct empty/off widget appearance. It also
removes stale rich-text/choice indices and recalculates dependent fields.
Remove a calculation before clearing its own target. A failed dependent
calculation rolls back the clear/reset/import, keeping the document consistent.

## Declarative calculations

`FieldCalculation` contains a target `field`, a typed `CalculationExpression`,
output `precision` (zero to 12), and `empty_as_zero`. Expressions provide:

- Numeric constants and field references.
- Addition, subtraction, multiplication, division, negation, and rounding.
- Sum, product, minimum, maximum, and average over explicit operands.

```json
{
  "type": "form_workflow",
  "command": {
    "type": "set_calculation",
    "calculation": {
      "field": "Total",
      "expression": {
        "op": "product",
        "values": [
          { "op": "field", "name": "Quantity" },
          { "op": "field", "name": "UnitPrice" }
        ]
      },
      "precision": 2,
      "empty_as_zero": true
    }
  }
}
```

The evaluator topologically orders dependencies, rejects cycles, duplicate or
missing names, division by zero, and nonfinite values/results. Input numbers use
an invariant decimal representation; the UI should explain this when accepting
free text. Multi-selection fields cannot serve as scalar numeric inputs.
Read-only derived fields retain their read-only flag while the engine updates
their values and normal appearances.

Rules are persisted as non-executable JSON in the AcroForm private
`PdfStudioCalculations` entry, with their field identities in `/CO`. Existing
foreign calculation-order entries and actions are preserved. No PDF JavaScript
or FormCalc executes. Other viewers display the saved field values and
appearances; automatic recalculation of this private declarative format requires
PdfStudio or a consumer of this crate. These rules are not advertised as an
Acrobat JavaScript compatibility layer.

The engine recalculates once after a `PdfEditor` batch containing ordinary field
value changes. Several inputs may therefore be updated together without
rejecting a temporary intermediate value. A calculation failure rolls back the
whole batch. Explicit rule edits recalculate immediately. Limits cover rule
count, expression depth/node count, numeric precision, document objects, and
regenerated appearances.

## XFA packet and dataset exchange

XFA may be one XDP stream or an alternating packet-name/stream array. Raw packet
exports preserve original bytes. The dataset exporter produces a complete
standalone `<xfa:datasets>` element, materializing namespace declarations that
were inherited from an XDP root or array preamble.

`ImportXfaDatasets` requires the XFA data namespace and replaces only the
datasets packet or its span in the combined XDP stream. Imported XML
declarations stay outside the nested packet. A missing packet is inserted
before the array postamble or XDP closing tag; empty XDP roots are supported.
Template, configuration, vendor, and other packet bytes retain their values.
The importer validates the cumulative packet budget before publishing.

Optional `synchronize_acroform` maps dataset leaves to existing native fields by
normalized SOM path, then by an unambiguous leaf-name fallback. It regenerates
their native values and appearances. Ambiguous and unmatched paths remain
dataset values; checkbox conversions require an unambiguous boolean. The
warning reports the synchronized field count. This does not execute template
calculations, scripts, validation events, dynamic pagination, or data binding
with arbitrary repeat-instance semantics.

XML editing is UTF-8 only. Original non-UTF-8 packets remain raw-exportable. The
parser rejects DTDs, external/general entities, malformed namespace bindings,
illegal XML characters, and excessive bytes, depth, nodes, attributes, events,
or decoded text. It accepts predefined/numeric entities, text, and CDATA, and
does not resolve network/file resources. The maximum XML budget is the lower of
the caller's stream limit and 16 MiB; at most 256 packets are accepted.

## Explicit native fallback conversion

`ConvertXfa(KeepAcroform)` removes XFA presentation data while retaining the
existing native AcroForm fields and PDF pages. `FlattenAppearances` places each
selected normal widget appearance into page content and removes the
interactive/XFA fields. Appearance `/Matrix` and `/BBox` determine the placement
inside the widget rectangle. Optional-content membership is retained, and
tagged widget OBJRs become MCID content references with a rebuilt ParentTree.

Flattening requires every widget to belong to exactly one retained page and
have a representable normal appearance. It refuses signed fields, unresolved
appearance states, print-only widgets, orphan widgets, and stream-limit
violations. Hidden/invisible widgets do not become visible paint.

A pure XFA template without a native widget fallback is deliberately not
converted into invented page content. Its packet inventory and dataset
exchange still work. Flowed/repeating XFA templates need a layout and event
runtime to materialize new pages. The report exposes this as a concrete
limitation and disables unsupported conversion choices. Existing fallback
conversion is not a full dynamic XFA implementation.

## Verification

Authored native fixtures exercise calculation order/roundtrip/atomic failures,
properties and defaults, tagged deletion, signature widgets, radio exclusivity,
password persistence, XFA packet preservation and namespace context, unsafe XML,
dataset synchronization, orphan refusal, and tagged appearance flattening.

```sh
cargo test -p pdf-studio-pdf --test form_workflows --offline
```

Specification references:

- [ISO 32000-1:2008](https://opensource.adobe.com/dc-acrobat-sdk-docs/standards/pdfstandards/pdf/PDF32000_2008.pdf), clauses 12.5 (annotations), 12.7 (forms), 12.7.8 (XFA), and 14.7 (logical structure), particularly Tables 220, 227, and 228.
- [XFA 3.3 specification](https://www.pdfa.org/norm-refs/XFA-3_3.pdf), XDP packaging, datasets, template layout, and scripting models.
- [Adobe Acrobat SDK form guide](https://opensource.adobe.com/dc-acrobat-sdk-docs/library/jsdevguide/JS_Dev_AcrobatForms.html), the difference between static/native forms and dynamic XFA behavior.
- [PDF Association ISO 32000-2 logical-structure clarifications](https://pdf-issues.pdfa.org/32000-2-2020/clause14.html), structural ownership and parent-tree associations.
