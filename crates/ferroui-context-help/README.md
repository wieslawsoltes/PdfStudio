# FerroUI contextual help

Reusable native contextual help, with a small UI-independent core. The catalog,
search, history and placement engine depend only on `serde`. Enable the `ui`
feature for native FerroUI controls using the application's installed theme.

```toml
ferroui-context-help = { path = "../ferroui-context-help", features = ["ui"] }
```

## Catalog and session

Keep feature metadata in the host and use it to create both help topics and
guided workflows. A topic can name multiple existing native controls. An anchor
belongs to exactly one topic. The host passes control names from the child toward
its ancestors to `resolve_anchor_path` to find the nearest owning feature.
Catalog construction validates IDs, anchor ownership,
related links and a bounded total text budget before publishing its indexes.

```rust
use ferroui_context_help::{HelpCatalog, HelpSession, HelpTopic};

let catalog = HelpCatalog::new(vec![
    HelpTopic::new("export", "Export", "Save a copy in the format you need.")
        .category("Files")
        .anchor("export-button")
        .keywords(["save", "download", "format"])
        .section("Choose a format", "Review the format and destination before saving.")
        .shortcut("Ctrl+Shift+S", "Save a copy"),
])?;

let mut session = HelpSession::default();
session.open(&catalog, "export");
assert_eq!(session.current_id(), Some("export"));
assert_eq!(catalog.search("download", 10)[0].topic.id, "export");
# Ok::<(), ferroui_context_help::CatalogError>(())
```

Search uses a cached Unicode-lowercased index, requires every query term, ranks
exact titles above keyword/body matches, and retains catalog order for ties.
Queries, results, catalog size and navigation history are bounded. The help
library participates in back/forward history. `HelpSession::snapshot` serializes
only identities and presentation state. `restore` rejects unsupported schema
versions, removes missing topics and retains at most 64 items per history stack.

## Native overlay

```rust,ignore
use ferroui_context_help::{Rect, ui::{help_overlay, HelpActions, HelpOverlayProps}};
use std::rc::Rc;

let mut props = HelpOverlayProps::new(
    catalog.get("export").unwrap().clone(),
    Rect::new(0.0, 0.0, root_width, root_height),
);
props.target = visible_native_anchor_bounds;
props.can_go_back = session.can_go_back();
props.can_go_forward = session.can_go_forward();

let overlay = help_overlay(props, HelpActions {
    close: Rc::new(close_help_and_restore_focus),
    show_target: Some(Rc::new(reveal_export_control)),
    start_guide: Some(Rc::new(open_export_guide)),
    ..Default::default()
});
```

The host mounts this element in its native overlay layer. `viewport` and `target`
share a coordinate space; the returned Canvas positions its children relative to
the viewport origin. `help_card` is also available for an embedded help pane.

The card uses a fixed native navigation/close header, a vertically scrollable
reading area and explicit Show tool / Guide me buttons. It uses standard theme
resources for surfaces, borders, secondary text, dimming and the accent ring.
Buttons retain the native theme's focus and interaction visuals. Icons are
cached vector geometries and work without a Windows symbol font. Controls have
stable names and accessible labels. While keyboard focus is inside the card,
Escape invokes close and Alt+Left/Right invoke the supplied history callbacks.
Normal arrows and Tab retain native navigation behavior. Cards shorter than
220 pixels place actions inside the scrollable area so they remain reachable.

## Host responsibilities and interaction contract

- Resolve anchors from existing native controls. Intersect their transformed
  bounds with every scroll/clip ancestor and the visible host surface. Pass
  `None` when the target is unmounted or completely hidden by its parent clip.
- Refresh bounds on layout, navigation and scroll changes. No anchor registry,
  document clone, duplicate DOM or background document processing is needed.
- Capture the invoking control, set initial keyboard focus to the help card or
  close button, and restore focus to a visible invoker when help closes.
- Route help shortcuts at the host root if they should remain active after
  Show tool moves keyboard focus outside the card. The card's own routed key
  handlers only receive events from its descendants.
- Show tool reveals or focuses the existing control; Guide me opens a workflow.
  Neither callback should execute the feature's apply/destructive action.
- Help is modeless by default. Dim strips and the spotlight ring are hit-test
  transparent, so the existing control keeps its normal pointer behavior.
  `block_outside = true` intercepts the dimmed area, without dismissing or
  triggering the underlying feature. Explicit inspect mode should intercept
  input in the host before normal command dispatch, resolve the nearest named
  ancestor, and call `HelpSession::inspect_anchor`.
- Populate `related_titles` with catalog titles for localized related-topic
  labels. Topic titles, descriptions, sections and shortcut descriptions are
  host-owned and can be localized; the supplied native chrome uses English
  labels such as Help, Show tool and Guide me.

## Placement behavior

`place_callout` first chooses a side that accommodates the desired card size. If
none fits, it uses the largest side that meets readable minimum dimensions. A
bounded fallback minimizes target overlap when a phone viewport cannot fit both
the tool and its help. The result explicitly identifies this case. Missing and
offscreen anchors get a centered fallback without a misleading spotlight.

All placements stay within the supplied viewport. A partially visible anchor is
clipped before adding spotlight padding. Up to four disjoint dim rectangles
cover the space around the hole, avoiding darker seams. Non-finite/negative
resize input is sanitized before native layout. Tests cover a 320×568 phone,
landscape sizes, viewport edges, clipped/missing anchors, full-surface targets,
degenerate input, search ranking, navigation and snapshot reconciliation.

```sh
cargo test -p ferroui-context-help
cargo check -p ferroui-context-help --features ui
```
