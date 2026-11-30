# Native document tools and workflows

The tools in this document operate on the existing PDF object graph. They share
Pdf Studio's native FerroUI navigation, inspector drawers, immutable source
revisions, undo/redo and project autosave. Search **All tools** to open a task;
new tools do not add permanent rows to the document rail. Desktop drawers can
expand. Phones use one bounded sheet with a persistent Close action and native
scrolling.

## Task map

| Task | Workflow | Reusable implementation |
| --- | --- | --- |
| Find & replace | Search source pages, review each occurrence, select it on the canvas or replace it in one transaction. Case-sensitive and whole-word searches are available. | `pdf-studio-pdf::SearchQuery`, `SearchReport`, native occurrence targets; `web/lib/text-tools.js` preserves rich styled ranges. |
| Linked text stories | Define styled source text, link ordered frames across pages, preview source ranges and overset text, then apply. Stored stories can be reopened and reflowed. | `TextStory`, `TextStoryLayout`, `StoredTextStory`; UTF-8 source ranges and per-occurrence frame identities. |
| Layers | Create/rename groups, assign pages or selected objects, control visibility/locks/usage, arrange layers and save presentations. | `layer_tools` and `LayerVisibility`; OCG/OCMD evaluation is shared with the object inspector. |
| Accessibility & tags | Set language, inspect issues, edit roles/alternative text/ActualText, reorder/reparent tags, tag untagged pages and rebuild reverse associations. | `accessibility`; tagged page selection, duplication and merge retain remapped structure references. |
| Fill & prepare forms | Fill and create fields; edit properties; rename/delete; create empty signature widgets and radio groups; maintain calculations and XFA datasets. | `form_workflows`, `FormWorkflowCommand`, `CalculationExpression`. |
| Print & document production | Run prerequisite checks; set Crop/Bleed/Trim/Art boxes, page labels, viewer/duplex preferences, XMP and ICC output intent; sanitize selected data and optimize streams. | `production`, `PreflightProfile`, `ProductionCommand`. |
| Attachments | Add, extract, rename and remove embedded files with description, MIME type and associated-file relationship. | `AttachmentOptions`, attachment name-tree and associated-file handling. |
| Compare documents | Choose another PDF; align inserted/removed pages; review text, resource and geometry differences; navigate to source pages and export the report. | Bounded page alignment and canonical resolved-resource comparison. |
| Protect & certificates | Open password-protected PDFs as editable copies; export AES-256 protected output; import an identity; sign, verify, timestamp and embed validation evidence. | `ProtectionOptions`, `pdf-studio-signing`, certificate worker and transient signing workspace. |
| Export to Office | Analyze source pages, review detected table cells, select tables, export DOCX/XLSX/PPTX and save a conversion report. | `pdf-studio-office` plus the native PDF-to-Office adapter. |

## Working on original PDF content

The current source PDF can contain pages that are not present in the assembled
project. Page-range inputs explicitly refer to **source PDF pages**. Empty ranges
mean the current source page; `all` and comma-separated one-based ranges are
accepted. Office export defaults to all source pages and states that scope in its
panel. Project PDF export continues to use project order and its selected output
settings.

A tool mutation is a command batch applied to a cloned PDF graph and font state.
Only a fully successful batch replaces the source. Invalid geometry, stale
occurrence fingerprints, cycles, unsupported resource dependencies or missing
font glyphs leave the original revision intact. Inspection has independent
sections: an unsupported XFA packet or malformed attachment inventory reports a
section warning without hiding unrelated layer, text or security tools.

Native edits preserve project page identities. Page appearances/OCR are
invalidated for the affected source pages. Layer changes affect every page using
the source; linked-story edits include old, new and target pages; form edits
include dependent widget pages. Metadata-only edits retain unrelated previews.
Changing page geometry is blocked when affected pages contain review overlays
whose coordinates would otherwise become ambiguous.

Reports and geometric proposals are transient and tied to a source revision.
Changing the source invalidates search, comparison, Office table acceptance,
preflight and layout analysis. In-flight work checks the active document and page
again before it can publish or commit a result.

## Text and font workflow

Search reports identify native text occurrences and UTF-8 byte ranges. It does
not silently concatenate unrelated painted objects into a paragraph. Replacement
of a rich frame preserves run styles; a linked-frame match updates its stored
story and reflows the linked frames as one transaction.

Text analysis produces reviewable paragraph, table and reading-order candidates.
Each candidate records source targets, bounds, algorithm, evidence and
limitations. A geometric score is not a calibrated semantic confidence score.
Reading-order proposals do not themselves certify an accessible document.

Font import first inspects the actual container. Choose the face from a
TrueType/OpenType collection, review availability, then import it into the
session. Supported WOFF containers are normalized to a bounded standalone font
program before use. The selected face is checked for shaping/embedding support;
an unavailable transformed container reports the reason. Original font bytes
and pending import files do not enter UI snapshots or project history. Embedded
subsets cannot provide glyphs that were never included. See
[text editing](pdf-text-editing.md) for CFF/CID, CMap and vertical-writing details.

## Form authoring and calculations

**Create a form field** offers text, multiline, checkbox, dropdown, list,
multiple-selection list, radio group and empty signature field. Choice lists
accept one value per line or `export value = displayed label`. Radio widgets are
stacked from the chosen source-page coordinates; visible labels can be added with
the text tool. A signature widget is an empty signing destination, not a signed
certificate or an electronic-signature service request.

Select an existing field to edit its tooltip/accessible name, mapping name,
required/read-only/export flags, text length, alignment, defaults, choice options
and supported appearance properties. **Clear stored values & default** removes
saved values before enabling password display. Rename updates declared calculation
references. Dependencies involving arbitrary PDF action scripts are not
rewritten speculatively. Deleting a widget also repairs its tagged object
association. Password-display fields do not expose a value-entry/save workflow. Their flags
remain editable and existing stored values can be cleared; secret text is excluded
from editable drafts and persisted field values.

Calculations are persisted as a non-executable typed expression tree. Available
operations are sum, product, minimum, maximum, average, arithmetic, negation and
rounding. The native editor validates fields, numeric values, precision, depth,
work limits and the complete dependency DAG. Cycles, division by zero and
nonfinite results roll back the transaction. Ordinary field changes recalculate
once at the end of the batch, permitting related inputs to change atomically.

For example:

```text
round([Unit price] * Quantity + Tax, 2)
```

Brackets delimit field names; doubled `]]` represents a literal `]`. The formula
editor compiles data and never evaluates JavaScript. Other PDF readers can read
the resulting values and native appearances, but do not automatically execute
Pdf Studio's private declarative rules. Existing JavaScript/FormCalc is preserved
or removed only through an explicit supported operation; it is never executed
by this calculation engine.

## Portable form data

**Form data & reset** imports and exports FDF or XFDF values, for all exportable fields or the selected hierarchy. It preserves hierarchical names, Unicode text, choices, checkbox/radio states and updates native appearances. Password values, signatures, pushbuttons and NoExport fields are omitted. Unknown names can be rejected (the default) or explicitly ignored. Input scripts/actions are never executed. Import and reset recalculate after staging all inputs; invalid, duplicate, read-only or incompatible values roll back together. Reset uses stored defaults; clearing a field removes both its value and default without changing sibling fields. See [native form workflows](native-form-workflows.md) for the Rust contracts.

## XFA exchange and conversion

The Forms drawer inventories XFA packets, reports dynamic/scripted content and
exports the original packet bytes or datasets XML. Import accepts bounded UTF-8
XML, rejects DTDs/external entities and malformed namespaces, and can synchronize
matching native AcroForm fields. Ambiguous mappings fail rather than guessing.

Conversion is explicit and applies to an existing native fallback. **Convert to
AcroForm** retains native fields and page content while removing the XFA binding.
**Flatten native appearances** paints available widget appearances into page
content and removes the interactive form relationship, retaining valid tagged
associations. Pure dynamic XFA has no equivalent native layout to flatten; its
data remains exportable, and the report states why conversion is unavailable.
This is not a dynamic XFA layout or FormCalc runtime.

## Production, protection and comparison

Preflight profiles report general, print, archival and accessibility
prerequisites. Findings include page boxes, fonts, Unicode mappings, selected
actions, tags/language, transparency and output-intent metadata. Reports always
carry `certification: false`: passing these checks does not certify PDF/A,
PDF/X, PDF/UA, WCAG or press suitability.

Embedding an ICC output intent records a supplied output profile. It does not
convert all source colors, simulate a press or provide separation/overprint
proofing. Optimization compresses supported unfiltered streams and prunes
unreachable objects without resampling image content. Sanitization lets the user
choose JavaScript/actions, external actions, files, metadata, comments,
thumbnails and private editing information. Exported PDFs are rewritten, while
undo and saved projects retain earlier sources. Sanitization, cropping and
object deletion are distinct from the redaction/export workflow.

AES-256 output uses the PDF R6 security handler and fresh random keys/IVs. Open
and owner passwords must remain valid and distinct after the handler's Unicode
normalization. Reader permission flags are advisory to cooperating readers;
accessibility extraction remains available. Passwords are transient private
workspace state and are cleared after completion/failure. Native masked controls
are redacted from `studioLayout()` diagnostics.

A protected import asks for its password and creates an editable decrypted copy
in the current project. A pending import cannot move into another project after
a delayed decryption completes. Use Protect to encrypt the eventual PDF output.
A signed source remains protected from ordinary content edits. **Create unsigned working copy** explicitly removes certificate signatures, their widget appearances, locks, permission references and validation containers from a new revision. Empty signature fields, page content and unrelated ink remain. The original signed source stays in undo and project history. Certificate operations are described separately in
[certificate signing](certificate-signing.md).

Comparison aligns unchanged pages before reporting inserted/removed/changed
regions. It compares content streams, resolved resources, annotations and page
geometry, with text and object bounds as evidence. Object renumbering alone is
ignored. This is neither a pixel comparison nor proof of semantic equivalence;
changes to raw image encodings can be reported even when decoded pixels appear
similar.

## Office conversion

The conversion panel exposes DOCX, XLSX and PPTX, page selection, table proposals,
explicit table acceptance and downloadable reports. DOCX and PPTX preserve
editable text objects. XLSX requires reviewed table identities; text that only
looks aligned is not silently promoted to data. All formats report limitations
and omitted source occurrences. The standalone crate accepts a host-neutral
transport model and has no dependency on FerroUI, a browser or a PDF parser.
See [Office export](office-export.md) for package structure, size limits and
independent reader verification.

## Verification

Focused native tests cover graph mutation/rollback, resource visibility,
structure associations, form calculations/XFA, source preservation and password
handling. Compiled-Wasm tests independently reopen output with PDF.js and inspect
OOXML packages; signing tests additionally use OpenSSL fixtures. Host tests cover
source guards, secret lifecycle, file chooser races and transient draft state.

```sh
cargo test --locked -p pdf-studio-pdf -p pdf-studio-signing -p pdf-studio-office
scripts/build-web.sh
PDF_STUDIO_REQUIRE_WASM=1 npm test
npm run test:browser:tools
```

The browser suite drives real native pointer/touch/keyboard controls, downloads
output, verifies an encrypted PDF independently, and records desktop/phone
captures plus `tmp/document-tools.json`. A configured test is not evidence of a
passed execution; release results are recorded with the actual CI run.
