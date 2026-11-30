# Original PDF editing and workspace integration

Pdf Studio has two coordinated output paths. Original PDFs can retain their native object graphs through edits, selection, duplication, and mixed-source assembly; scan composition produces a newly laid-out PDF. The app exposes the difference through original paper sizing, flattening, and explicit scan/export options.

## Original-document saves

When no pixel operations/redactions/OCR or output decorations are requested and original page size/zero margins are selected, `saveOriginalPdf` uses native graph preservation. A complete single-source document takes the direct path with metadata updates disabled; selected, duplicated, or mixed-source pages are assembled by `Command::SelectPages`/`PdfEditor::merge` in the processing worker before review edits are reconciled. It retains catalog extensions, form hierarchies, named destinations, attachments, unsupported annotations, text/vector content, and page dictionaries. Page reordering keeps the original page references and reindexes the page-label number tree so Roman, alphabetic, decimal and prefixed labels follow their original physical pages. Malformed label trees are rejected before the catalog is changed. Missing label trees remain absent; leading gaps in sparse label trees retain PDF.js's empty-label behavior.

Review edits are reconciled against the imported baseline. Unchanged annotations retain their original dictionaries and custom appearances. Edited annotations and replies keep their object references, private extension keys, popup relationships and flags that the editor does not control. Comment-only edits and page rotation preserve existing appearance streams; visual edits replace only the affected appearance. Deleting a thread removes its associated replies and popups without leaving orphaned references. Independent PDF `Marked` and `Review` states are retained separately. New text annotations receive a unique, page-local font resource without wrapping or altering existing page content streams.

Annotation coordinates are transformed back from the rotated PDF.js viewport to the original user-space crop box. The portable review model remains independent of the browser renderer, and saves use the source graph even while the user views pages in continuous, facing-page or grid mode.

A no-op returns original bytes exactly. Changed digitally signed content is rejected by the app instead of silently invalidating signatures. This is a full rewrite for changed review/content data, not an incremental signature-preserving edit. The reusable editor requires an explicit option to modify a signed document or save decrypted input without encryption.

Native assembly keeps page content and resource graphs, surviving AcroForm fields/widgets, calculation order, inherited default appearances, destinations, outlines, attachments, and physical page labels. Field and resource name collisions receive deterministic names. Copied fields are independent; copied self-links follow their duplicate, and links to retained other pages keep their targets. Imported annotation references and reply baselines are rebound before applying pending review edits, so duplicates can carry independent review changes. Destination rewriting is restricted to PDF-defined slots; unrelated private dictionaries remain opaque. Nonconflicting unknown catalog entries are retained. Field-renaming and tagged-content notices are available in **Save & export → Last export notices** after a successful save.

Source files stream through a worker-owned assembly session with an aggregate 256 MiB input budget. Failure aborts the session without changing project assets or history. XFA structural assembly is rejected; field-name references embedded in arbitrary JavaScript are not rewritten, and a combined tagged-document reading order is not reconstructed. Optional-content handling follows the supported configuration semantics described in the object editing guide.

The composition path remains responsible for image processing, OCR insertion, explicit flattening, changed paper layout, and raster redaction. Form widgets are flattened for that composed output; document-level bookmarks and attachments are not carried over. Save a project to retain editable originals and recipes.

## Reusable native editor

`pdf-studio-pdf` uses a bounded parser and edits a cloned graph per command batch. Every command succeeds before the new graph is committed. A failed command leaves the document unchanged. Object IDs serve as stable expected identities for annotation updates. Unknown keys are retained where an operation does not intentionally replace them.

Supported APIs include:

- Open/inspect/no-op save, bounded resources, password-aware native opening, explicit signed/decrypted-output policy.
- Page rotation, boxes, blank insertion, reorder/delete, selection/duplication and merge with inherited-resource materialization and catalog reconciliation.
- Metadata and outline trees.
- Native annotation creation, property updates, replacement, deletion, replies, and vector appearances.
- Hierarchical AcroForm inspection and text/checkbox/radio/choice filling, with new text, checkbox and choice fields.
- Existing text-run replacement with expected-text checks; styled text frames with wrapping, bidi/script shaping, font matching and embeddable TrueType programs; bounded embedded/named CMap and vertical metric support.
- Page image-resource inspection and JPEG insertion/replacement; page-local resource replacement preserves other pages sharing the original image.
- Occurrence-based text/image/path/Form inspection with revision fingerprints, native transforms, duplicate/delete/order, appearance, clipping, group/ungroup, editable path nodes, supported inline-image promotion, and portable cross-document copy/cut/paste. Nested Form edits isolate the selected occurrence; RGBA replacement preserves alpha and other placements of the same image.

`PdfEditorSession` exposes typed byte buffers to the worker. `pdf-inspect` and `pdf-edit` keep parsing and content changes off the UI thread. The browser `PdfEditingWorkspace` stores each result as an immutable asset, rasterizes affected source pages, and maps revised previews back onto existing project page identities. Untouched previews and unrelated review work remain intact. The project history therefore owns both native edits and review edits. See [PDF object editing](pdf-object-editing.md) for the occurrence model and complete command/coordinate contract.

```js
const inspection = await pdfStudioHost.pdf.inspect();
const firstEditable = inspection.runs.find(run => run.editable);
await pdfStudioHost.pdf.apply([{
  type: 'replace_text_run',
  page: 0,
  run: firstEditable.index,
  expected_text: firstEditable.text,
  text: 'Revised text'
}]);
const { blob, name } = await pdfStudioHost.pdf.save();
```

The host bridge applies content/form/property/annotation operations to existing project pages. Structural low-level APIs live on `PdfEditor`/`PdfEditorSession`; the app's Organize pages workspace owns project ordering and extraction.

## Workspace design

One retained NavigationView provides Home, Files, All tools, Document, and Settings. Document task groups, the document title and actions, editing commands, and page controls appear in the Document destination. The navigation expands on wide desktops, uses a compact icon rail in smaller windows, and opens as an overlay on phones. The searchable All tools catalog uses the same task destinations and groups them by workflow.

Edit PDF, Forms, E-sign, scan, review, organization, export, and viewing tools share one right-hand desktop drawer or bounded phone sheet. The phone task bar provides Tools, Pages, Comments, and View. Selecting a mark places its properties before the annotation creation tools. Advanced image, geometry, metadata, bookmark, and integration sections are collapsible. Explicit Apply buttons commit content changes; intermediate input values do not mutate the document. Text and image resources that cannot be edited safely remain visible with a reason.

The document title opens Document actions with explicit Open project, Save project, and Export PDF labels. Save & export separates PDF output from editable project storage, with detailed PDF options in a collapsed section. Files is a separate destination: wide layouts give browsing and contextual save/file details independent scroll areas; compact layouts place those actions in one scrollable workflow.

Settings owns System/Light/Dark appearance and the Essential/Detailed scan experience. Appearance is a separate application preference, not document state. The reusable adapter resolves System/Light/Dark, updates CSS and the native WinUI ThemeVariant, synchronizes tabs, handles BFCache restore, and disposes media/storage listeners. Native UI theme changes leave the white document page and image pixels intact. View settings contains page presentation and document navigation rather than application appearance.

The [Fluent workspace](fluent-workspace.md) describes the shared navigation and composition rules. The [multipage workspace](multipage-workspace.md) describes continuous and facing-page viewing, cover presentation, responsive page grids, viewport-limited previews and expandable contextual drawers.

## Precise capability boundaries

| Area | Implemented | Explicit interoperability boundary |
| --- | --- | --- |
| Existing text | Mixed styled frames, linked stories across pages, UTF-8 source ranges, overset preview, bidi/script shaping, CFF/CID font maps, collection-face import, mixed vertical orientation, reviewable paragraph/table/order analysis | Missing subset glyphs and arbitrary authoring intent cannot be recovered; geometric proposals require review; transformed WOFF2 cases outside the bounded decoder report normalization requirements |
| Images and paths | Per-occurrence editing, alpha replacement, filtered inline-image framing/promotion, Bézier editing, grouping and portable resource graphs | Unresolved graphics dependencies and unsupported codecs remain capability-gated; edits do not synthesize absent resource data |
| Layers and structure | OCG/OCMD visibility, usage, locks, configurations, occurrence/page membership, native tags, reading order, alternative text, ParentTree repair and tagged subset/duplicate/merge | Context-dependent usage needs its context; automatic tags and structural checks do not certify PDF/UA or semantic reading order |
| Forms | Field authoring/properties/rename/delete, choices/radio/signature widgets, validated declarative calculations, XFA packet/dataset exchange and explicit native fallback conversion | No arbitrary PDF JavaScript/FormCalc execution or dynamic XFA layout engine; other readers display calculated values but do not execute private declarative rules |
| Review and pages | Native annotations/appearances, threads/states, XFDF, graph-preserving assembly and remapped supported catalogs | Unsupported imported appearance types remain preserved; incompatible private extensions and opaque action scripts can block a conflicting transformation |
| Signing | Configured DocuSign workflows and complete pinned eSignature routes; PKCS12/PKCS8 identities, RSA/ECDSA CMS, supplied trust-chain validation, RFC3161, OCSP/CRL and incremental DSS evidence | No automatic OS trust-store access, Adobe/qualified-provider accreditation, complete policy processing or blanket PAdES/LTV certification; provider account entitlements remain external |
| Standards and conversion | Preflight findings, page boxes/labels, XMP, ICC output intent, sanitization, lossless optimization, attachments, comparison and editable DOCX/XLSX/PPTX exports | Prerequisite checks are not conformance certificates; output intent is not a color-conversion/separation engine; Office conversion reports layout substitutions and omitted artwork; proprietary Acrobat plug-in ABI compatibility is not supplied |
| Protected documents | Native password-opening workflow, explicit editable decrypted copies, randomized AES-256 R6 export and permission controls | Supporting readers enforce permission flags; passwords/keys remain transient; ordinary content edits do not silently invalidate signatures |

The [native document tools guide](document-tools.md) maps these capabilities to
app panels and reusable APIs. The [certificate guide](certificate-signing.md)
and [Office guide](office-export.md) state the exact cryptographic and conversion
scope. These implemented workflows do not establish exhaustive commercial
Acrobat or DocuSign product equivalence.

## Design references

- [Adobe Acrobat workspace](https://helpx.adobe.com/acrobat/desktop/get-started/learn-the-basics/workspace.html): Home, All tools, document task grouping, contextual panels.
- [Adobe editing existing text](https://helpx.adobe.com/acrobat/desktop/edit-documents/edit-text-in-pdfs/modify-text.html): distinction between native text editing, font availability and layout behavior.
- [PDF-lib document API](https://pdf-lib.js.org/docs/api/classes/pdfdocument): existing object graph loading and serialization in the review-save adapter.
- [lopdf](https://github.com/J-F-Liu/lopdf): reusable Rust PDF graph parser/editor dependency.
- [DocuSign browser CORS and PKCE](https://developers.docusign.com/docs/esign-rest-api/how-to/request-signature-in-cors-app-embedded/): public browser integration configuration and signing views.
