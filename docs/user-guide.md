# Using Pdf Studio

## Choose a workspace

Home offers **Open files**, **Scan with camera**, **Open project**, and **Browse files**, plus **Try sample scan** and **Add blank page**. When a document is already open, its resume card returns to your pages and **Add files** adds PDFs or images to that document. Opening a project switches to the saved project.

One application navigation contains **Home**, **Files**, **All tools**, **Document**, and **Settings**. It expands on a wide desktop, becomes an icon rail in smaller desktop windows, and opens from the top-left navigation button on a phone. Document task groups appear while you are in **Document**; the document title, editing commands, and page controls also stay with that destination. Home, Files, All tools, and Settings each have their own page layout.

**All tools** groups editing and review, page preparation, sharing and signing, and opening or adding pages. Search by a task or action, such as crop, OCR, or comments. Open or add pages before choosing a document task. Within Document, the navigation provides the same task destinations, including **Edit PDF**, **Annotate**, **Forms**, **E-sign**, **Scan & clean**, **Recognize text**, **Organize pages**, **Comments**, and **Save & export**.

On a phone, the document's bottom task bar offers **Tools, Pages, Comments, and View**. Tools opens the searchable task catalog. One supporting panel opens at a time: a bottom sheet in normal portrait layouts or a side sheet in landscape and short windows. **Close panel** returns to the document. On larger desktops, every task drawer opens on the right of the canvas. **Expand drawer** gives detailed properties and forms more room. Resizing preserves the current task and whether the panel was open.

Tap or click the **document title** to open Document actions. Its **Open & add** group starts a new document, opens a project, imports files, or opens the camera. **Save a copy** separates **Export PDF** from **Save project** and links to **PDF export options**. **View settings** opens page display, zoom, **Fit page**, **Pan document**, **Compare original**, and focus controls. View is also available beside the page counter, in document navigation, and on the phone task bar. Pinch to zoom on touch screens; choose Pan to move around enlarged content.

### Appearance and workspace preferences

Open **Settings** for **System**, **Light**, or **Dark** appearance. System follows the device's current appearance and changes with it. The workspace colors change while document paper and image pixels retain their own colors. Settings also contains the scan experience: **Essential** keeps additional correction controls collapsed; **Detailed** expands the scan cleanup and light/color groups. These preferences are remembered on this device and do not change document history.

### Focus and keyboard dismissal

Choose **Focus on document** to hide supporting chrome. **Exit focus mode** restores the previously open panel. The navigation button returns after focus closes.

Escape first belongs to the focused control: for example, it closes an open dropdown before affecting the workspace, and text fields retain their editing behavior. Outside text editing, it closes one level at a time—navigation, a visible supporting panel, or focus mode—then cancels a camera/crop/shape operation or clears an annotation selection when no workspace layer remains. A hidden panel does not intercept cancellation.

## Guided tasks and help

Choose **Guided tasks** on Home or in All tools to find a task. Each tool drawer also has a guide button beside its title. A guide prepares the tool, waits for your actual action to finish, and asks you to review the result. Next never performs the edit for you. Exit guide leaves your document and entered values in place.

Use the header **Help & guides** button for searchable explanations and related actions. **F1** explains the focused control; **Shift+F1** lets you choose a control to explain without activating it. Help can highlight its control, reveal the relevant tool, or start a guide. Escape closes help and returns focus.

## Create a document

Choose **Open files** on Home, **Add files** when a document is already open, or **Import files** in Document actions. You can also drag files onto the workspace, paste an image, or choose **Scan with camera**. A normal import never overwrites the source file. Imports and camera captures append pages to the current document. The selected page appears in the canvas. Open **Pages** to browse thumbnails; its panel is on the right when docked and uses a sheet on smaller layouts. **Add blank page** on Home creates a white page for text, ink, or other annotations. **New document** starts another document; the operation can be undone during the current session.

The browser file picker provides access to files and the photo gallery. On phones, its available sources may include the camera. Supported image types follow the browser's decoders; JPEG, PNG, and WebP are portable choices. PDFs are previewed using PDF.js while their original bytes are kept for vector-preserving assembly.

Use **View** for Single page, Continuous, Facing pages or Page grid. In multipage views, the page bar shows the visible page range and its previous/next buttons continue from that reading position. With the document focused, Page Up/Down move the viewport and Home/End go to the beginning/end; Single page uses those keys to select previous/next or first/last pages. Scrolling does not change the page selected for editing. Choosing a page or **Go to page** brings that page back into view, including when it is already selected.

## Capture with a camera

Choose **Scan with camera** on Home or **Camera scan** in Document actions. Grant camera access when the browser asks and position the entire page in view. **Switch** changes between front and rear cameras where available. **Capture** adds a page while leaving the camera open for the next capture. **Done** closes the stream and returns to review. The camera also stops when the application goes into the background.

Use a contrasting, uncluttered background and even lighting. Keep text in focus and avoid reflections. Processing can correct perspective and uneven illumination; it cannot reconstruct text clipped out of the photograph or completely obscured by glare.

## Correct geometry

Choose **Find edges** in Scan & clean, or the **Find page edges** icon in crop mode, to run detection. The confidence readout is a heuristic score, not a calibrated probability. Review all four corners, especially on low-contrast, borderless, or cluttered scenes. If detection is uncertain, manual handles remain available.

Drag the handles to the page corners. You can also drag an edge to adjust a side or the center to move the complete outline. A magnifier assists placement. Arrow keys nudge the active handle, Shift increases the step, Space advances to the next handle, and Enter applies the crop. The crop toolbar's **Reset to full image** icon restores the complete image boundary. **Expand 2%** and **Inset 2%** are available in Crop & straighten settings when the crop controls are open. Crossed or degenerate quadrilaterals are rejected.

Before cropping, choose known **Paper proportions** under **Scan & clean → Crop & straighten** for A4 or Letter paper. Without a known paper ratio or calibrated camera, four corners do not determine physical proportions uniquely; **Estimate from corners** uses photographed edge lengths. **Apply** on a phone, or **Apply crop** on a larger screen, rectifies the quadrilateral. **Cancel** preserves the previous recipe. A crop can be revisited because the original remains available.

Use **Auto straighten text** for residual skew or adjust fine rotation manually. **Rotate** performs a quarter-turn. Manual lens correction is available in advanced controls; its range is constrained to avoid folding the image.

Lens correction changes the coordinate system used by crop handles and edge detection. Changing lens settings clears an existing crop so you can review its corners on the corrected image.

Finish crop, perspective aspect, fine rotation, and lens correction before adding annotations. Once overlays are present, changes to these geometric settings are blocked to keep their positions and redaction coverage aligned. **Remove annotations** allows geometry changes; undo can restore earlier states. Quarter-turn rotation remains available and rotates text, ink, and redactions with the page while preserving their font and stroke proportions.

## Improve image quality

| Preset        | Use                                                    |
| ------------- | ------------------------------------------------------ |
| Original      | Retain source colors and tonal values.                 |
| Document      | Normalize levels for a clean scan.                     |
| Photo         | Preserve a color photograph.                           |
| Grayscale     | Remove color while retaining continuous tones.         |
| Black & white | Apply a local adaptive threshold for text-heavy pages. |

Adjust brightness, contrast, saturation, illumination correction, denoise, sharpening, and fine rotation. Advanced controls add exposure, gamma, temperature, tint, highlights, shadows, and radial correction. Pale rules, pencil marks, and faint colored text can disappear in black-and-white mode; use grayscale or color when those details matter.

**Check scan quality** measures the selected pages without modifying them. **Auto clean** chooses adjustments from measured paper brightness, lighting variation, detail, and color characteristics while retaining your existing geometry. **Prepare this page / selected pages** additionally detects a crop and applies an accepted text-alignment measurement; ambiguous geometry retains the existing settings. Review the resulting page and diagnostics before exporting. These actions form one undoable batch.

**Local contrast** uses bounded luminance CLAHE to improve faint local differences. **Paper white balance** estimates neutral paper from bright, low-chroma samples. The automatic recipe uses gentler adjustments for photographs and colored content, and leaves constant blank images neutral. Quality scores are heuristics rather than a guarantee that every mark has survived enhancement.

**Compare original** in View settings shows the original. **Reset this page** restores the image recipe and quarter-turn rotation. On pages with annotations, it retains crop, fine rotation, and lens settings so overlays stay aligned; remove annotations first for a complete geometry reset. **Apply adjustments to pages** copies adjustments to a multi-selection, or to all pages when only one is selected. Crop corners remain individual to each page.

## Organize and annotate

Open **Pages** from the phone task bar or **Organize pages** from navigation to browse thumbnails. The list uses native scrolling and touch momentum, loading visible rows as you move through long documents. Tap a page to edit it; use its separate checkbox or **Select all pages** for batch selection. **Page actions** in the list header opens **Move up/down**, **Duplicate**, **Rotate**, **Delete**, adding pages, and **Selected page** naming controls. **Back to pages** restores the list and its scroll position. Undo and redo retain source references rather than copying large photographs.

The Annotate drawer provides quick **Note**, **Highlight**, and **Ink** actions, a tool selector, and a collapsible catalog of all drawing and markup tools. The catalog includes notes, text, text boxes, callouts, ink, lines, arrows, rectangles, ellipses, polygons, polylines, highlights, underline, strikeout, squiggly markup, stamps, and redaction. Click to place notes/text/stamps; drag for lines, boxes, and ink. Polygon/polyline tools collect vertices and expose **Finish** and **Cancel** in the operation strip. Selecting a tool on a phone closes its sheet so you can work on the page.

Use **Select** to pick an annotation, drag it, or resize its selection frame. Its properties appear first in the Annotate drawer, above the tools for creating another mark. Properties include text, stroke/fill color, opacity, line endings, author, comment, and locking. You can duplicate or delete a selected object. Delete/Backspace deletes a selected annotation; Ctrl/Cmd+D duplicates it. Locked objects must be unlocked before content or geometry changes. Undo/redo includes review edits and completed manipulation gestures.

The **Comments** panel searches review records across the document, filters open/resolved comments, opens the corresponding page, displays reply threads, and allows replies, review states, and resolve/reopen actions. **Import comments** and **Export comments** exchange XFDF with other PDF workflows. Open the matching document first; XFDF contains review records rather than page content. See [annotation and interchange details](annotations.md).

PDF export keeps supported annotations editable by default, including appearance streams and reply relationships. Turn on **Flatten annotations** under **Save & export → PDF export options → Annotations & comments** when you want the visible marks incorporated into final page content. Supported annotations imported from PDFs can be edited or removed without retaining their old painted appearance. The project always preserves the editable records.

Redaction creates an opaque pixel mask in exported content. Redacted pages are regenerated as images; old PDF streams and OCR are omitted. The project retains its original source and reversible recipe. Share the final PDF, rather than the `.pdfstudio` archive, when the original must not be included.

## Recognize text

Open **Recognize text** from navigation or All tools, choose an OCR language, and select **Recognize text**. Language data is downloaded on first use. Recognition runs locally in Tesseract's worker. Review the result in the inspector; accuracy depends on focus, resolution, script, and layout. **Copy recognized text** copies the result.

Small captures are enlarged by up to two times within the recognition pipeline to improve small lettering, without changing the source image or exported pixels. Stylized headings and decorative text can still be missed.

Export includes an invisible searchable text layer. Changing image geometry or processing invalidates earlier recognition. Redacted pages omit OCR. This is recognized text, not a reconstruction of the original document's editable paragraphs, fonts, or layout.

## Export

Open **Save & export** from document navigation or All tools. The PDF output actions appear first: **Export PDF** writes the document, **Selected pages** writes the selection, and **Page as PNG** writes the current processed page with annotations. The separate **Editable project** group provides **Save project** and **Open project**. On a phone, the header's export icon provides the direct PDF action.

Expand **PDF export options** to choose paper, orientation, margins, resolution, encoding, annotation flattening, metadata, watermarks, and page numbering. JPEG suits color scans and photographs; PNG preserves line art without lossy compression. Black-and-white scans use lossless encoding. Increasing DPI cannot create detail missing from the source.

Original PDFs can retain source object graphs, vector content, native edits, interactive form fields, and reviews when the original-document save conditions are met. Selected-page exports, duplicates, and mixed-source PDFs now use native assembly with independent fields and review identities. After saving, **Last export notices** explains any field renames or reading-order advisories. Image processing, OCR, changed paper layout, and explicit flattening use the composition path; form appearances are flattened in that output. Redacted pages are rendered without their original streams or OCR. See [original-document saving and exact boundaries](editing-workspace.md#original-document-saves) before choosing an output workflow.

## Edit PDF objects and forms

Open **Edit PDF → Select objects** to select original text, images, vector paths, and supported Form groups on the page. Drag the selection to move it and use its handles to resize. The contextual drawer provides precise position/size, rotation, flip, text/font/color editing, vector appearance, crop, stacking, alignment, distribution, duplicate/delete, group/ungroup, and portable copy/cut/paste between PDF documents and projects. Paste in place retains physical placement without the normal paste offset. The object list can select overlapping objects and nested Form children. On a phone, selecting objects closes the sheet; use **Object properties** to reopen it.

Image replacement affects the selected placement and preserves transparency; supported inline images can be promoted into editable image resources. **Edit path nodes** exposes Bézier anchors and control handles on the canvas, with insert/delete and line/curve controls in the drawer. **Text frame** stages mixed-style runs, font choices, paragraph alignment, direction, wrapping width and leading. Apply run changes to the draft, then **Apply text frame** to commit one undoable revision. Font coverage is checked before saving; unavailable subset glyphs cannot be reconstructed, and adjacent text objects are not automatically joined into a paragraph. Apply each change explicitly; an incomplete property draft does not mutate PDF content. Unsupported operations remain disabled with a reason. All committed edits share the project's undo/redo and autosave history. The [object editing guide](pdf-object-editing.md) explains supported content and coordinate behavior.

Additional Edit PDF sections add text/images, change page boundaries, edit document properties, and manage bookmarks. Cropping objects and deleting their paint are not secure redaction; use the separate redaction/export workflow for that purpose.

Open **Forms** to fill supported AcroForm text, checkbox, radio, and choice fields, or create supported new fields. Choose **Apply field value** before moving to another field. Export through the original-document path to retain interactive fields; save a project to retain the complete workspace. Create text, multiline, checkbox, dropdown/list, radio and empty signature fields. Field properties and calculations appear after selecting a field. Calculations accept named inputs or safe arithmetic such as `round([Unit price] * Quantity, 2)` and update at the end of an applied field batch. The XFA section exports/imports datasets and converts existing native fallback appearances explicitly; a dynamic XFA layout engine and embedded JavaScript execution are not included. [Editing workspace details](editing-workspace.md) describe the supported operations and save conditions.

## Request signatures

Open **E-sign** to configure and connect a DocuSign account. The account section starts open until connected, then collapses so the agreement workflow is prominent. Prepare an agreement, choose its recipients, review signing fields, and explicitly send the selected draft. The Agreements section provides envelope review, delivery management, and completed-document downloads where available. A registered integration and account permission are required; provider entitlements remain external. Local certificate identities, explicit trust roots, verification, timestamps and validation evidence are available separately in **Protect & certificates**. See [the signing capability boundary](editing-workspace.md#precise-capability-boundaries).

## Additional document tools

Search **All tools** for **Find & replace**, **Linked text stories**, **Layers**, **Accessibility & tags**, **Print & document production**, **Attachments**, **Compare documents**, **Protect & certificates**, or **Export to Office**. These open the same native desktop drawer or phone sheet. Long inventories are virtualized or paged, and advanced settings stay inside expandable sections. See [the document tools guide](document-tools.md) for each workflow and its source-page scope.

To open an encrypted PDF, choose the file and enter its password in Protect. The app creates an editable decrypted copy. To share protected output, enter a distinct owner password and optional open password, choose permissions, and use **Save protected PDF**. Passwords are cleared after the operation.

For Office output, analyze the selected source pages and review detected table cells before choosing **Use as table**. Word and PowerPoint keep editable text; Excel exports selected tables. The conversion report records substitutions and omitted artwork.

## Save and recover

**Save project** produces a `.pdfstudio` archive containing sources, page order, recipes, annotations, and OCR. **Open project** restores it. Imported sources receive fresh immutable identities so they cannot replace another project's originals.

Automatic recovery uses IndexedDB. Browser quotas, private browsing, or clearing site data can affect it. The app reports storage failures; a downloaded project remains the portable copy.

## Browser workspace and connected files

Open **Files** to choose a location. **Browser workspace** stores named files/folders in this site's IndexedDB and works without a cloud account. **Device folder** uses a browser-supported directory picker. **iCloud / Files** opens the operating system picker, where iCloud Drive and installed providers may be available. A save may use the system save picker or download fallback depending on the browser; select the desired destination in that UI.

Wide Files layouts place location and browsing on the left and current-document saves and selected-file details on the right. The two columns scroll independently. Compact layouts use one scrollable page: expand **Save current document** for project/PDF output, and select a file to see its actions directly below that row. Save controls distinguish **Save project** from **Save PDF**.

Google Drive, Dropbox, and OneDrive connections require a public application client ID configured for this deployment. Enter it in connection settings and choose **Connect** to select your account and grant permission. Reconnect if the short-lived session expires or the page is reloaded. No client secret belongs in these fields. [Provider registration instructions](storage.md) give the exact origins, callback, and scopes.

Use folders/breadcrumbs, search, and **Load more** to locate files. **Open in Pdf Studio** imports an image/PDF, restores a project, or imports XFDF into the open document. Save an editable project to continue working later, or save a PDF to deliver the assembled document. Rename, move, create folder, and delete actions appear according to the provider's capabilities; deletion has a confirmation.

A known-location save checks the file revision last opened/saved by this tab. If another writer changes it, the app reports a conflict. Refresh and save under another name, select **Save a copy**, or explicitly confirm **Replace selected file**. Revision checks are best effort for some providers; their capability details are documented in [storage.md](storage.md). Cancelling a transfer requests cancellation; a write already committed by a remote provider cannot be recalled by cancelling its response.

## Feature boundaries

- Primary delivery is the browser application. The Rust engines compile natively; desktop/mobile installers and native scanner drivers are not included.
- Responsive phone, tablet, and desktop layouts are implemented. Automated viewport emulation does not replace physical iOS/Android checks for camera capture, touch, software keyboards, and system file pickers. See [adaptive workspace validation](adaptive-workspace.md#verification-and-pending-rendered-checks) and [validation](validation.md) for the recorded scope; a configured CI case does not by itself establish a passed run.
- Cloud APIs are implemented, but each deployment must supply registered public client IDs and obtain the account owner's consent. iCloud Drive access follows system Files capabilities; CloudKit app containers are not substituted for the user's iCloud Drive.
- Perspective correction assumes a planar page. The imaging crate has manual curved-surface mesh remapping, but automatic 3D book reconstruction is not exposed by the editor.
- Creation, native page assembly, object manipulation, styled text-frame reflow and shaping, Bézier node editing, grouping, portable object clipboard, registered CMaps and common AcroForm editing are supported. Linked stories, mixed vertical typography, geometric layout proposals and tagged assembly are implemented. Missing font glyphs, arbitrary inferred authoring intent, unsupported graphics-state dependencies and dynamic XFA layout remain explicit boundaries. See the [precise editing boundaries](editing-workspace.md#precise-capability-boundaries).
- OCR is optional and can contain errors. The bundled font covers common Latin, Greek, and Cyrillic text. The native text-frame editor shapes scripts using available fonts; supply an embeddable font with the required glyphs when coverage is missing. Scan/OCR output remains a separate layout path.
- Production tools provide prerequisite reports, print boxes, numbering, XMP and ICC output intent; these do not certify PDF/A/PDF/X/PDF/UA or provide full color conversion/separation proofing. Password entry, AES-256 output, certificate identity import, explicit-root verification, RFC3161, OCSP/CRL and DSS evidence are implemented. Qualified trust-provider accreditation and blanket PAdES/LTV certification are not claimed. See [certificate signing](certificate-signing.md) for the precise supported policy.
- JPEG/PNG/WebP and other browser-supported images are accepted. Unsupported HEIC/TIFF/RAW codecs report an error rather than creating a damaged page.
- Analysis, preview, and full-resolution processing use bounded image dimensions to respect browser memory. Project originals remain retained.
