# Original PDF editing and workspace integration

Pdf Studio has two coordinated output paths. An existing, complete PDF can retain its original object graph; scan composition produces a newly laid-out PDF. The app exposes the difference through original paper sizing, flattening, and explicit scan/export options.

## Original-document saves

When all pages belong to the same source PDF, each original page appears exactly once, no pixel operations/redactions/OCR or output decorations are requested, and original page size/zero margins are selected, `saveOriginalPdf` loads the original graph with metadata updates disabled. It retains catalog extensions, form hierarchies, named destinations, attachments, unsupported annotations, text/vector content, and page dictionaries. Page reordering keeps the original page references and reindexes the page-label number tree so Roman, alphabetic, decimal and prefixed labels follow their original physical pages. Malformed label trees are rejected before the catalog is changed. Missing label trees remain absent; leading gaps in sparse label trees retain PDF.js's empty-label behavior.

Review edits are reconciled against the imported baseline. Unchanged annotations retain their original dictionaries and custom appearances. Edited annotations and replies keep their object references, private extension keys, popup relationships and flags that the editor does not control. Comment-only edits and page rotation preserve existing appearance streams; visual edits replace only the affected appearance. Deleting a thread removes its associated replies and popups without leaving orphaned references. Independent PDF `Marked` and `Review` states are retained separately. New text annotations receive a unique, page-local font resource without wrapping or altering existing page content streams.

Annotation coordinates are transformed back from the rotated PDF.js viewport to the original user-space crop box. The portable review model remains independent of the browser renderer, and saves use the source graph even while the user views pages in continuous, facing-page or grid mode.

A no-op returns original bytes exactly. Changed digitally signed content is rejected by the app instead of silently invalidating signatures. This is a full rewrite for changed review/content data, not an incremental signature-preserving edit. The reusable editor requires an explicit option to modify a signed document or save decrypted input without encryption.

The composition path remains responsible for mixed sources, page extraction/deletion/duplication, image processing, OCR insertion, explicit flattening, changed paper layout, and raster redaction. Form widgets are flattened for that composed output; document-level bookmarks and attachments are not carried over. Save a project to retain editable originals and recipes. The reusable native editor has separate structural page operations for callers that need to retain and explicitly manage the original catalog.

## Reusable native editor

`pdf-studio-pdf` uses a bounded parser and edits a cloned graph per command batch. Every command succeeds before the new graph is committed. A failed command leaves the document unchanged. Object IDs serve as stable expected identities for annotation updates. Unknown keys are retained where an operation does not intentionally replace them.

Supported APIs include:

- Open/inspect/no-op save, bounded resources, password-aware native opening, explicit signed/decrypted-output policy.
- Page rotation, boxes, blank insertion, reorder/delete and merge with inherited-resource materialization.
- Metadata and outline trees.
- Native annotation creation, property updates, replacement, deletion, replies, and vector appearances.
- Hierarchical AcroForm inspection and text/checkbox/radio/choice filling, with new text, checkbox and choice fields.
- Existing editable text-run replacement with expected-text checks; Unicode text insertion using a supplied embeddable TrueType font.
- Page image-resource inspection and JPEG insertion/replacement; page-local resource replacement preserves other pages sharing the original image.
- Occurrence-based text/image/path/Form inspection with revision fingerprints, native transforms, duplicate/delete/order, appearance, clipping, and same-PDF copy/cut/paste. Nested Form edits isolate the selected occurrence; RGBA replacement preserves alpha and other placements of the same image.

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

Settings owns System/Light/Dark appearance and the Guided/Advanced scan experience. Appearance is a separate application preference, not document state. The reusable adapter resolves System/Light/Dark, updates CSS and the native WinUI ThemeVariant, synchronizes tabs, handles BFCache restore, and disposes media/storage listeners. Native UI theme changes leave the white document page and image pixels intact. View settings contains page presentation and document navigation rather than application appearance.

The [Fluent workspace](fluent-workspace.md) describes the shared navigation and composition rules. The [multipage workspace](multipage-workspace.md) describes continuous and facing-page viewing, cover presentation, responsive page grids, viewport-limited previews and expandable contextual drawers.

## Precise capability boundaries

| Area | Implemented | Remaining boundary |
| --- | --- | --- |
| Existing text | Whole-object transforms and replacement with an explicit TrueType font; restricted native run replacement; new Unicode text | No arbitrary CMap/subset-font reconstruction, mixed-format paragraph reflow, complex-script shaping, or general layout reconstruction |
| Images | Per-occurrence transforms, clipping, duplication, ordering, JPEG/RGBA insertion and replacement; alpha soft masks and nested resource isolation | Inline image editing and arbitrary cross-document object paste are not exposed |
| Paths and Forms | Native vector transforms, path appearance, clipping, nested occurrence editing, stacking, alignment/distribution, same-PDF clipboard | No Bézier node editor; unsupported text-clip/state dependencies reject unsafe operations |
| Forms | Common AcroForm values and new fields with appearances | XFA, JavaScript calculations/actions and signature-widget form editing are not implemented |
| Review | Rich native annotations, replies/states, geometry/property editing, clipboard/layer ordering, XFDF | Unsupported imported appearance types remain intact in original saves |
| Page editing | Native boxes and reusable structural APIs; app organize/extract workflows | Scan perspective processing and composed export have separate raster/layout semantics |
| Signing | DocuSign configured workflows, complete pinned eSignature route catalog, incremental CMS preparation | Certificate trust, TSA/OCSP/CRL, PAdES/LTV, billing/entitlements and every provider-specific UI workflow are not supplied |
| Standards/conversion | Native PDF creation, review and original-graph editing | No PDF/A/PDF/UA conformance certification, Office reconstruction, or Acrobat plug-in compatibility |
| Encrypted files | Reusable Rust API accepts password and explicit decrypted-output policy | Browser import password UI is not yet exposed |

## Design references

- [Adobe Acrobat workspace](https://helpx.adobe.com/acrobat/desktop/get-started/learn-the-basics/workspace.html): Home, All tools, document task grouping, contextual panels.
- [Adobe editing existing text](https://helpx.adobe.com/acrobat/desktop/edit-documents/edit-text-in-pdfs/modify-text.html): distinction between native text editing, font availability and layout behavior.
- [PDF-lib document API](https://pdf-lib.js.org/docs/api/classes/pdfdocument): existing object graph loading and serialization in the review-save adapter.
- [lopdf](https://github.com/J-F-Liu/lopdf): reusable Rust PDF graph parser/editor dependency.
- [DocuSign browser CORS and PKCE](https://developers.docusign.com/docs/esign-rest-api/how-to/request-signature-in-cors-app-embedded/): public browser integration configuration and signing views.
