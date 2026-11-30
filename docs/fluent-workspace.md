# Fluent workspace design

Pdf Studio uses one native FerroUI NavigationView and the built-in WinUI theme.
Application composition is shared across pages; control templates, interaction states,
colors, focus visuals, and popup behavior remain native framework responsibilities.

## Navigation and destinations

| Destination | Primary workflow                                                                                   |
| ----------- | -------------------------------------------------------------------------------------------------- |
| Home        | Resume the current document, open files, scan, create blank pages, or open a project.              |
| Files       | Browse a location, open a saved file/project, or save the current document to that location.       |
| All tools   | Find a task by purpose or search, including editing, review, page preparation, signing and output. |
| Document    | View and work on the current document through one contextual task drawer.                          |
| Settings    | Choose appearance and scan-tool detail, and find save/keyboard guidance.                           |

Global navigation is always distinct from document tasks. Task groups appear only in
Document. Home, Files, All tools and Settings have a destination header and do not keep
the current document's title/actions or toolbar above unrelated page content.

The default navigation presentation is labeled and 224 pixels wide at window widths of
at least 1280 pixels. Intermediate widths use a 56-pixel rail; phones and short landscape
windows use a transient overlay. A user-collapsed wide navigation pane stays collapsed
across destination changes and resizes in the current session. Appearance persists across
reloads; navigation expansion is session presentation state.

Document actions are reached through the document title. File creation/import, project
opening/saving and document naming are grouped there. The permanent second file-command
row and duplicated right utility rail have been removed. One contextual toolbar owns
selection, the active drawing tool or pan, history, task options and focus mode. The current
annotation tool remains identifiable after its drawer closes.

The status footer follows the active destination, retaining errors and in-progress feedback.
In the document page bar, multipage reading shows the currently visible range independently
of the editing selection; previous/next navigation starts from that range.

See [adaptive-workspace.md](adaptive-workspace.md) for the exact breakpoint, geometry,
focus and diagnostic contracts.

## Document launcher

Home puts the two common entry actions, **Open files** and **Scan page**, in one
equal-width row. Open is the primary action. Opening a project, browsing files,
creating a blank page and trying the sample use compact secondary rows, so the
main entry points fit in the first viewport of a 320 × 568 phone. A current
document appears as a separate resume row with its name and page count; adding
files continues to append pages, while opening a project switches projects.

Wide windows place the start/resume area beside Saved projects. Compact windows
stack these sections under one scroll owner. Saved projects uses only real
`.pdfstudio` entries from the current Browser workspace folder, ordered by their
available modification metadata. It is explicitly a folder listing, not a global
recent-history or autosave claim. If the current snapshot is from another provider,
the launcher offers access to Browser workspace without relabelling cloud files.

The hierarchy follows the document-entry and file-browsing patterns described in
[Apple's file-management guidance](https://developer.apple.com/design/human-interface-guidelines/file-management).
Related commands use stable groups, with primary actions distinct from secondary
commands, following [Apple's toolbar guidance](https://developer.apple.com/design/human-interface-guidelines/toolbars)
and [Microsoft's command-bar guidance](https://learn.microsoft.com/en-us/windows/apps/design/controls/command-bar).
The application retains FerroUI's built-in WinUI controls and appearance across
platforms; these references inform workflow and composition.

The document-focused organization was also compared with
[PDF Expert's Home on iOS and Mac](https://support.readdle.com/pdfexpert/en_US/tips-and-tricks/use-and-customize-your-home-tab)
and [Acrobat's workspace](https://helpx.adobe.com/acrobat/desktop/get-started/learn-the-basics/workspace.html):
common tasks, files and the active editor have distinct roles. Pdf Studio presents
the file data it actually owns, without placeholder recents or favorites.

## Document tasks and progressive disclosure

Opening content presents the document canvas with no task drawer. Choosing a task opens
one supporting drawer on the right; the same content becomes a bounded sheet on smaller
windows. Drawers have one consistent title, expand action, close action and scroll owner.
The document canvas remains mounted while destinations and layouts change.

On phones, Tools, Pages, Comments and View form the four bottom shortcuts. Tools contains
the same searchable task catalog as the full All tools destination. There is no separate
mobile feature set. When the navigation overlay opens, the sheet and task shortcuts are
hidden while their intent is retained; dismissing navigation restores that intent.

Each editing workflow puts its immediate action before optional controls:

- **Edit PDF / Forms:** details load automatically for the visible source/page. Loading is
  guarded while busy and deduplicated by source identity. Failed reads require an explicit
  Refresh retry. Apply actions remain explicit and undoable.
- **Annotate:** a native tool selector and Note/Highlight/Ink shortcuts precede the full
  expandable catalog. When an object is selected, its properties come first. Clipboard,
  arrangement and page-wide actions remain available in focused groups.
- **Comments:** list/search/filter and thread detail share the task drawer. Reply editing
  retains local Save/Cancel drafts and existing conflict protection.
- **Pages:** a finite native ListBox virtualizes and recycles compact thumbnail rows, with
  an additional half-viewport cache on each side. Page preview and batch selection are
  separate input targets. Counts, Select all and Page actions stay in the compact header;
  a bounded action subview contains organization, import and naming controls. Back to pages
  restores the retained list and scroll position.
- **Scan / OCR:** the main preparation or recognition action is followed by language,
  crop/paper/color details and optional advanced adjustments. Settings controls the default
  Essential/Detailed expansion policy.
- **E-sign:** account setup is expanded while disconnected and collapses once connected.
  Agreement preparation, field review and sending keep their existing explicit stages.
- **Save & export:** PDF output and editable-project output are presented together near the
  top; page layout, quality, annotation flattening and metadata live in PDF export options.

## Reading and scrolling

The retained canvas is the direct content of the native `document-scroll` ScrollViewer.
Its logical-scroll contract exposes the full document extent while the physical canvas stays
viewport-sized. FerroUI owns wheel/trackpad movement, scrollbars and touch inertia; the app
owns page-anchored zoom and deliberate editing captures. Scroll chaining is disabled at the
document and Pages-list boundaries.

With canvas focus, PageUp/PageDown move the reading viewport in Continuous, Facing and Grid,
and Home/End move to the beginning/end. Single mode retains page-selection navigation.
Window/drawer reflow preserves the document anchor, and modal surfaces prevent background
scrolling. These view operations do not create document-history entries.

Readable previews are limited to twelve cached bitmaps and 64 MiB of decoded pixels, with
at most 1200 pixels per side. Gallery thumbnails fit within 130 × 195 pixels. Their delivery
refreshes the canvas and mounted row hosts for that page, without replacing the list source
or scrolling back to the selected page. `studioPageView()` and `studioPagesView()` expose
the native scrolling and realization diagnostics described in the [host contract](../apps/pdf-studio/HOST-CONTRACT.md).

## Clear file operations

| Label                    | Behavior                                                              |
| ------------------------ | --------------------------------------------------------------------- |
| Open files / Add files   | Import PDFs or images; existing documents receive additional pages.   |
| Scan a page / Add a scan | Capture an additional page.                                           |
| Open project             | Restore a `.pdfstudio` project, switching the current project.        |
| Export PDF               | Produce the PDF for sharing or printing.                              |
| Save project             | Preserve original assets and editable recipes in a `.pdfstudio` file. |
| New document             | Start a new document through the existing undoable command.           |

The Files destination presents browsing first. When usable content width reaches 900
pixels, the list and the current-document/selected-file context have independent scroll
areas. Narrow windows keep a single scroll owner, put selected-file actions beside the
selection, and collapse document-saving controls until requested.

Provider capabilities continue to govern actions. Public application-registration drafts
are initialized from the selected provider, including initial and programmatic provider
updates; values are not carried from one provider's configuration into another's. Delete
and replacement confirmations are mutually exclusive. This refactor does not change
provider protocols or turn navigation into a remote write operation.

## Shared composition primitives

`crates/pdf-studio-ui/src/design.rs` defines application layout and typography values.
`widgets.rs` provides wrapping page/section headers, fields, actions, captions and themed
surfaces. Panel commands use `panel_button`: a native Button with a fixed vector-icon
column and a wrapping label, stretching to the available cell while retaining the
native interaction template. Toolbar buttons keep their existing alignment policy.

`action_grid` uses equal star-sized native Grid columns, Auto rows and eight-pixel
gaps. Every action in a row has the same width and height; text wraps inside the
button rather than pushing an unrelated action to a new row. Compact panels normally
use two columns, while long primary actions occupy the full width. A final lone action
fills its row. `panel_action_rows` shares this composition. Related
numeric fields use the same aligned columns. This keeps the action language consistent
across Scan, OCR, Edit, Forms, Annotate, Comments, Pages, View, Signing, Files and output.

| Shared value                 | Logical pixels |
| ---------------------------- | -------------: |
| Page gutter                  |             24 |
| Compact page gutter          |             16 |
| Section spacing              |             24 |
| Item spacing                 |             12 |
| Action row / column gap      |              8 |
| Panel command icon           |             18 |
| Common control minimum       |             44 |
| Maximum page-content width   |           1120 |
| Maximum Settings page width  |            800 |
| Maximum Settings field width |            360 |
| Page title                   |             28 |
| Section title                |             16 |
| Body                         |             14 |
| Caption / field label        |             13 |

These values describe layout and hierarchy rather than replacement control styles.
Wrapping and bounded width take precedence over fixed text heights. Application pages use
centered bounded content; document drawers use their available width. PDF page colors and
pixels are unaffected by app appearance changes.

## Ownership and verification

The browser host owns document data, processing, provider integration, persistence and
undo history. `workspace.rs` owns presentation intent and pure adaptive policy. `shell.rs`
connects that policy to the retained native tree; individual page modules own their task
content. `settings.rs` keeps application preferences outside document history.

The standalone workspace suite covers navigation expansion, overlay restoration,
reading-first opening, right-side drawer bounds, short-height space and inspection gating.
The rendered browser workflow retains native PDF/form/review/export/project/signing tests
and adds destination-scoped chrome, navigation selection, Settings, active-tool feedback,
Files layout and public provider-draft isolation checks. It uses an isolated Chromium
profile and blocks signing-provider traffic in its account-state fixture.

The panel checks inspect actual arranged native Button and PathIcon geometry: icons
remain inside their controls, actions stay inside the scroll viewport, touch targets
are at least 44 pixels, and related commands share row height, width and eight-pixel
spacing. Empty Home is captured at 320 × 568, 390 × 844 and 1280 × 900 before scrolling.

CI requires the core and compiled-browser jobs before deployment. The live
[build metadata](https://wieslawsoltes.github.io/PdfStudio/build-info.json) identifies the
published source revision. Physical mobile camera, keyboard and file-provider integration
remain separate from browser viewport emulation.

## Design references

- [Microsoft NavigationView guidance](https://learn.microsoft.com/en-us/windows/apps/design/controls/navigationview)
- [Microsoft command-bar guidance](https://learn.microsoft.com/en-us/windows/apps/design/controls/command-bar)
- [Microsoft responsive-design techniques](https://learn.microsoft.com/en-us/windows/apps/design/layout/responsive-design)
