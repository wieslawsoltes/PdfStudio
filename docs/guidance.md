# Guided tasks, contextual help and coherent native UI

Pdf Studio's guidance uses the same native controls, drafts and command handlers as ordinary editing. Opening a guide or help article does not create an alternate editor. The retained document canvas stays in the same visual-tree position when guidance opens, closes or changes steps.

## Entry points and interaction

- **Home / All tools / application navigation → Workflows** opens the searchable workflow library. Category filters and bounded result pages cover capture, scan review, batch cleanup/OCR, organization, editing, export, reusable recipes and every catalog tool.
- **Guided tasks** opens contextual discovery. Choose an area, inspect its related actions and use **Guide me** to start its executable workflow.
- Each task drawer has a guide button and a help button beside its title.
- The workspace header's **Help & guides** button is available from Home, Files, Tools, Document and Settings.
- **F1** explains the focused control. **Shift+F1** enters inspection mode: the next control press shows help and consumes both press and release. Keyboard inspection consumes the activation key's release as well.
- Help offers **Show tool**, **Guide me**, related actions, back/forward history and close. **Alt+Left / Alt+Right** navigate help history while help is open. **Escape** closes the current help layer and returns focus.

Visible **Guide me** actions now start the reusable workflow engine. A tool workflow chooses its input, waits for the matching real operation, and asks the user to check its result. Multi-step workflows compose capture, measured analysis, quality review, cleanup, recognition, ordering, document creation and output review. The current step exposes live requirements, the actual settings, explicit operation buttons and an output preview. **Continue does not stand for successful execution.** A cancelled picker or failed operation does not complete a step.

**Open manual tool** reveals the existing editor. A compact return strip keeps the workflow reachable while editing; the retained document canvas never moves to a replacement tree. Returning keeps the same run and step. Pause, Resume, Retry and Stop act on workflow execution; stopping leaves completed changes in place, and the document’s ordinary Undo remains available. Recent workflows and saved recipes are available in the library.

The original `guide-start` presentation API remains available for embedding hosts and instructional tours. It uses the smaller `ferroui-controls-wizard` (FerroUI) session model described below. Its Next/Back/Exit behavior and operation-receipt checks remain covered independently of the new default workflow entry points.

The preparation step checks that the workspace is idle and, for tasks that require one, that a page or original PDF is available. The tool's normal capability checks and validation remain authoritative for selections, field values, provider connections and operation-specific prerequisites. Help remains available when a prerequisite is missing and explains what to open or select.

## Reusable crates

### `ferroui-controls-wizard` (FerroUI)

The crate lives in FerroUI (`src/FerroUI.Controls.Wizard`, docs/wizard.md there); Pdf Studio wrote it and moved it into the framework. Its engine is independent of the UI. A `WizardDefinition` contains stable step identities, a revision, instructions, requirements and one of three completion rules:

| Rule             | Evidence                                                          |
| ---------------- | ----------------------------------------------------------------- |
| `Acknowledge`    | The user explicitly acknowledges an instructional or review step. |
| `Condition(key)` | The host supplies a current condition, such as a selected page.   |
| `Action(key)`    | An actual operation returns a successful scoped receipt.          |

`WizardSession::begin_action` issues an opaque `WizardActionTicket`. `resolve_action` accepts success, failure or cancellation only for the current session, scope, step and attempt. Changing scope, restarting, explicitly invalidating proof or closing the session invalidates outstanding tickets. Back, Next and another action attempt are blocked while an action is pending; changing a workspace pane alone does not invalidate its receipt. Consumed prerequisites do not retroactively invalidate a successful deletion or other action that changes its own selection. Checkpoint restore keeps instructional acknowledgements and rewinds to the first live condition or operation requiring re-verification; it never restores an operation's success receipt.

The crate has the `Wizard` control and its parts `WizardHeader`, `WizardStepView` and `WizardFooter`, with the declarative elements of its `view` feature. Pdf Studio uses the parts in stable shell rows and handles their bubbling `BackRequested`, `NextRequested`, `CloseRequested` and `HelpRequested` events.

Pdf Studio uses the composable pieces in stable shell rows. The header and instructions share a bounded scroll area above the canvas; the separate footer remains reachable on a short viewport. Short landscape layouts show the current step's instruction directly, with help and step position beside it. The guide temporarily replaces the ordinary workspace header and drawers use smaller vertical insets so the real tool retains room for a complete action target. There is no copied form state.

See docs/wizard.md and the tests of the crate in FerroUI for host-independent examples.

### `ferroui-controls-context-help` (FerroUI)

The crate lives in FerroUI (`src/FerroUI.Controls.ContextHelp`, docs/context-help.md there). It supplies:

- A validated catalog with unique topics and anchor ownership, checked related links, indexed bounded search and deterministic results.
- A bounded history/session model that includes the library as a navigation destination and validates restored identities.
- Pure callout geometry with viewport clamping, partially visible/offscreen/missing anchor states, spotlight geometry and dimming rectangles.

It has the `HelpCard` and `HelpOverlay` controls; their routed events separate revealing a tool from starting a guide. The help body scrolls below fixed navigation. Workflow controls resolve F1 and inspection to their workflow-specific topic, rather than unrelated import instructions. Action controls remain fixed when space permits and join the scrollable body in cards shorter than 220 pixels. By default dimming rectangles and the spotlight ring do not intercept input.

The application resolves native control names and transforms their bounds into the top-level coordinate system. It intersects those bounds with clipping ancestors and the current viewport. A hidden or missing target produces an explicit fallback card with Show tool. Opening an expander and bringing its target into view happen on separate dispatcher passes. Anchor updates are coalesced after layout; an attached weak control reference avoids repeatedly traversing the visual tree while scrolling.

## Application catalog and coverage

`crates/pdf-studio-ui/src/guidance_catalog.json` is the PDF-specific source of truth. It supplies area descriptions, preparation instructions, result checks, destinations, stable control anchors and action bindings. The current catalog contains **32 feature areas and 310 named action guides**. Each area also has an overview guide that uses its primary action, and every area and named action has a help topic, giving **342 tool help topics**, plus a dedicated workflow overview with capture, duplex, review, manual editing and recovery instructions (**343 topics** in total). These entries include document operations, selections, view changes and preparatory actions; a command can appear in several areas. The Rust adapter builds the instructional guide and contextual help definitions from this content. The workflow adapter uses the same action identities and command bindings; it does not maintain a second catalog. Fifty-nine common and previously ambiguous actions now provide action-specific input and result checks, including explicit layer and structure-tree operation names.

The catalog covers capture/import, scan cleanup, OCR, pages, original PDF editing, object transforms and path nodes, text frames and fonts, annotations, comments, forms and form data, search, linked text, layers, accessibility, production, attachments, protection, certificates, comparison, Office conversion, exports, signing and provider operations, files, projects, view settings, document history and appearance.

Task definitions bind to real command identifiers. Nested PDF operations additionally match their operation kind; named sibling actions with the same transport shape require the intended focused native control. Annotation guides match actual annotation placement and kind, rather than merely selecting a drawing tool. Source-level coverage tests compare the catalog with native emitters and host handlers, and explicitly account for internal demand messages, draft setters and cancellation controls documented by their parent task.

Adding a feature requires its real UI/command implementation, catalog content and an appropriate success boundary. A guide's action must not be changed into an acknowledgement merely to bypass an unavailable operation.

## Completion boundary and stale work

`web/lib/guidance.js` observes only commands carrying a native action ticket. The native dispatcher attaches the ticket for a matching action step. While a guide is active, keyboard commands use the same matcher; an expected-command filter avoids serialization and Wasm crossings for unrelated input and page-preview demands.

Ordinary commands still pass through the bridge's routing checks. With no guide active, it delegates to the existing dispatcher without creating action receipts or making an additional Wasm ticket-matching call. Readiness uses snapshots the application already publishes; guidance adds no document scan, source-byte copy or extra snapshot publication for an ordinary edit. Help search uses its cached text index, and visible help adds coalesced anchor/layout work. These descriptions follow the command and layout paths; measured edit timings are documented in [incremental editing performance](pdf-performance-incremental.md).

The existing command dispatcher parses and validates input, applies its busy gates and invokes the real operation. `StudioController.run` captures the operation context before awaiting. Async handlers that intentionally catch an error pass the captured context to `fail`, so a repeated error is still a failure even when its text is unchanged. Unrelated background errors cannot become another operation's receipt.

File pickers retain their ticket until the selected file's handler completes. Cancelling, replacing the picker request, or selecting while another operation is busy rejects that attempt. Opening the chooser alone is not success. The bridge sends only an opaque token, status and failure message back to the native wizard; it stores no command payload, source bytes, credentials or form contents.

Page-specific guides include the document and page identity in their scope. Document-wide tasks use document identity. Import, project and workspace tasks can intentionally cross a document boundary. Operations that deliberately consume or change page selection use document scope so their own successful result does not invalidate their ticket. Restarting or changing the relevant scope clears completion evidence.

The reusable engines expose checkpoint/snapshot APIs for embedding hosts. Durable workflows save progress and recipes separately from document data. Instructional `ferroui-controls-wizard` (FerroUI) tours and contextual help history remain in memory; they are not the durable execution record.

## Focus and presentation

Guides and help have separate weak return-focus slots so help opened within a guide returns to that guide. Missing or hidden invoking controls fall back to the pinned guide exit or workspace Help button. Initial focus is queued after native rendering, and stable overlay keys retain the callout's identity while its spotlight resolves. Inspection focuses its own close control, intercepts input before the explained control can execute and suppresses gesture recognition. Help navigation shortcuts are handled at the root even when Show tool has moved focus to a target.

Shared UI helpers now compose native icon/text headings, labels, value rows, inspector groups and action content consistently. Long text wraps within constrained grid columns; fields allow shrinking in narrow panes. Section and action icons convey their operation, while the native WinUI theme continues to own colors, templates, focus visuals and interaction states. Essential/Detailed remains a scan-control density preference, independent of guides.

## Validation

The reusable crate tests cover workflow state, stale action receipts, scope changes, checkpoints, catalog validation, search/history, invalid geometry and clipped callout placement. JavaScript tests cover ordinary-command fast paths, async success/failure/cancellation, repeated identical errors, busy rejection, picker replacement and keyboard matching. Catalog tests check command and native-anchor coverage independently of guide rendering.

`npm run test:browser:guidance` exercises the compiled native application with real pointer, touch and keyboard input. It verifies runtime metadata for every catalog area/action and opens each area's help and guide. Representative operation tests cover blank-page creation, blocked Next, retry after invalid rotation and page-scope invalidation. It also checks inspection without activation, help keyboard routing, entry points, and layouts at desktop, 320-pixel phone and short landscape sizes in light and dark themes. This suite does not execute all 310 actions. It writes `tmp/guidance-browser-report.json` and `tmp/guidance-*.png`. The full browser gate also retains the existing editing, storage, scrolling and PDF performance suites.

## Native host entry points

The browser runtime exposes JSON-based presentation commands and diagnostics:

| Export                         | Purpose                                                                |
| ------------------------------ | ---------------------------------------------------------------------- |
| `studioGuidanceCommand(json)`  | Open/navigate/close help or a guide.                                   |
| `studioGuidanceState()`        | Read the catalog and current guidance state.                           |
| `studioGuidanceDispatch(json)` | Enter the exact native editor-command path, including ticket matching. |
| `studioGuidanceTicket(json)`   | Match an active guide action for a host keyboard command.              |
| `studioGuidanceReceipt(json)`  | Resolve a host operation's opaque ticket.                              |

Presentation commands include `guide-start` with a catalog ID, `guide-next`, `guide-back`, `guide-restart`, `guide-cancel`, `guide-show`, `guide-help`, `help-library`, `guide-library`, `help-open`, `help-context`, `help-inspect`, `help-show`, `help-back`, `help-forward` and `help-close`. Catalog action IDs are qualified by area, for example `pages/rotate` or `open/add-blank`.

## Workflow presentation and scale

The native workflow view is constructed only while its destination is visible. The library renders 24 matching templates per page, recent runs render four at a time, and document/page previews are bounded. Host page windows expose `totalPages`, `pageOffset`, `hasPrevious` and `hasNext`; native next/previous commands request the next window rather than transferring every page’s metadata. Preview documents and completed outputs use separate 24-document windows with their own offsets, totals and previous/next commands. Page-review thumbnails share the ordinary bounded thumbnail cache and targeted row notifications. Thumbnail arrival does not republish document state or rebuild the workspace.

Every field and action callback retains the run and step identity. Native reconciliation cannot send a stale field value into a replacement step, and identical property echoes are suppressed. The host repeats identity checks before accepting changes. Keyboard focus moves to the first relevant control when a workflow or step opens and remains stable while field values change. Buttons retain 44-pixel targets and all long step content uses a native bounded scroll viewport.

Run checks and field updates briefly borrow the workflow fields of the native snapshot. They do not clone document pages or PDF object data. The library's local search state retains a shared workflow-only presentation value, so a keystroke does not copy the full document or catalog tree.

During guided camera collection, the native camera footer includes **Start next document** while retaining the live stream. During quality review, its capture action becomes **Retake**, bound to the selected page and current workflow step. Narrow windows put the additional collection action on its own row, retaining 44-pixel touch targets and a reachable Done button.

`tests/browser-workflows.mjs` exercises real file-picker import, a six-page organization into three independent projects, preview settings, named reusable recipes, pause/resume, a manual rotate receipt, and phone/short-phone reachability. It also analyzes scan quality, reviews a detected blank page, requires confirmation before omitting a separator, and checks that every original source page remains intact. Chromium's simulated capture device covers multiple capture batches, stream retention, stable page identity after retake, and camera controls on narrow screens; this does not establish physical-device compatibility. Existing guidance tests verify that visible Guide me enters the workflow workspace, then explicitly exercise the retained legacy guide API.
