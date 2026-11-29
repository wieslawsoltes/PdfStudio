# Adaptive workspace

Pdf Studio uses FerroUI's standard controls and WinUI theme for application navigation,
commands, property editors, and document panels. Browser HTML only hosts the rendered
workspace and platform integrations. It does not provide a second set of application controls.

## Reference patterns

The design follows the organization of Adobe Acrobat without depending on proprietary
components or copying its branding. These primary references were reviewed on 2026-11-29:

| Reference                                                                                                                                                                                                                                     | Relevant pattern                                                                                                                                            |
| --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [Desktop workspace](https://helpx.adobe.com/acrobat/desktop/get-started/learn-the-basics/workspace.html)                                                                                                                                      | Distinct Home, All tools, and Document views; categorized task tools; a central document; global file actions; separate supporting navigation and comments. |
| [Mobile text editing](https://helpx.adobe.com/ca/acrobat/mobile/edit-text-images/add-text.html) and [image editing](https://helpx.adobe.com/acrobat/mobile/edit-text-images/add-images.html)                                                  | Bottom-menu entry points, contextual editing controls, top-level Undo/Redo, and a clear Done/checkmark exit.                                                |
| [Mobile review](https://helpx.adobe.com/acrobat/mobile/review-files/review-documents.html) and [comment management](https://helpx.adobe.com/ca/acrobat/mobile/review-files/manage-comments.html)                                              | Compact markup tools around a visible document; a dedicated comment list with navigation, filtering, and thread actions.                                    |
| [Mobile cropping](https://helpx.adobe.com/uk/acrobat/mobile/organize-pdfs/crop-pages.html)                                                                                                                                                    | A focused crop mode with direct handles, Reset, optional application to all pages, and an explicit completion action.                                       |
| [Viewing modes](https://www.adobe.com/devnet-docs/acrobat/ios/en/MV-view-pdfs.html)                                                                                                                                                           | Full-screen reading and a separate view-settings surface. The official iOS illustration shows an icon-and-text bottom sheet.                                |
| [Side panels](https://helpx.adobe.com/acrobat/desktop/get-started/preferences-and-settings/customize-side-panels.html) and [quick tools](https://helpx.adobe.com/acrobat/desktop/get-started/preferences-and-settings/customize-toolbar.html) | User-controlled panel visibility and grouped, customizable frequent actions.                                                                                |

Older mobile `workingwithpdf.html` pages describe Acrobat's classic interface. The newer
mobile references above informed the bottom-menu and contextual-tool recommendations.

## Native layout design contract

The native shell owns the exact thresholds and presentations. The following are design
targets, rather than claims that Adobe publishes these dimensions or that every target
has been validated on every device:

- **Phone:** minimal/drawer NavigationView; a short document header; a small set of labeled
  task actions; one temporary task/property surface; a visible canvas while cropping or drawing.
- **Tablet or a narrow desktop window:** compact navigation; one optional supporting panel;
  task properties collapse when the document would otherwise lose usable space.
- **Wide desktop:** stable navigation and tool categories; a central canvas; independently
  dismissible page, review, or property panels; secondary actions in overflow menus.
- **Short landscape windows:** adapt vertical command density as well as horizontal layout.
- **Across sizes:** preserve the active tool, document position, selection, and requested
  panel separately from temporary responsive visibility. Use standard theme templates and
  iconography, with generous touch targets and explicit selected states.

The native shell implementation and its layout tests are authoritative for the final
breakpoints, command groups, and dismissal order.

## Browser viewport contract

`web/lib/viewport.js` exports `setupViewport(runtime, stage)`, also re-exported from the bundled
`host.js`. Startup installs it after `runMain` and before publishing `pdfstudio:ready`.

The helper measures a bounded browser frame, writes four CSS custom properties consumed by
`app.css`, and then reads the mounted stage's actual `clientWidth` and `clientHeight`. CSS
applies `env(safe-area-inset-*)` once, as body padding, before these measurements. It calls:

```js
runtime.studioSetViewport(stage.clientWidth, stage.clientHeight);
```

For older runtimes, `studioResize(width)` remains supported. Measurements are CSS pixels;
FerroUI's renderer independently owns device-pixel scaling. The viewport bridge never
multiplies the reported stage size by devicePixelRatio.

Window resizing, orientation changes, visual viewport resizing/panning, and stage
ResizeObserver deliveries are coalesced into an animation frame. Unchanged stage sizes do
not notify the runtime again. This allows safe-area or container changes to be observed
without a native-layout/DOM-resize notification loop.

At normal browser scale the frame follows the visual viewport, including a software
keyboard's reduced height and browser panning. Visual viewport dimensions are normalized
by its pinch scale; pinch panning is left to the browser, so browser magnification does not
also shrink the native application's responsive layout. The body remains fixed and bounded;
document scrolling belongs to FerroUI. Before JavaScript starts, `100dvh` supplies a dynamic
height where supported, with `100vh` as the fallback.

The implementation follows the browser's reported geometry; it does not infer keyboard
visibility from device names or user-agent strings. See the primary browser references for
[visual versus layout viewports](https://developer.mozilla.org/en-US/docs/Web/API/VisualViewport),
[pinch scale](https://developer.mozilla.org/en-US/docs/Web/API/VisualViewport/scale), and
[keyboard resize behavior](https://developer.chrome.com/blog/viewport-resize-behavior).

`dispose()` disconnects observers, removes listeners, and cancels queued work. Hidden pages
suspend queued work; a page restored from the back-forward cache measures its current frame.
A real page exit disposes the bridge. Startup failures dispose it before showing an error.

Escape outside text editing first asks `studioDismiss()` to close one native workspace
surface. If no native surface consumes it, the existing camera/crop/annotation dismissal
logic runs. Editing controls retain their own Escape behavior.

## Verification scope

`tests/viewport.test.mjs` covers keyboard-height and offset calculations, pinch-scale
normalization, invalid/missing browser data, measured stage sizes after safe-area changes,
event coalescing, duplicate suppression, older runtime/browser fallback, visibility and
back-forward-cache lifecycle, cancellation, and cleanup after an initialization failure.
These are deterministic adapter tests, not evidence of physical iOS/Android device testing.

Visual and interaction verification should include narrow portrait phones, short landscape
phones, tablet split-screen, and wide desktop windows. Check that navigation, overflow,
Apply/Cancel/Done, and save/export actions remain reachable, and that selecting an editing
tool leaves enough document area to use it. Browser smoke tests and native layout tests
complement the viewport adapter tests.
