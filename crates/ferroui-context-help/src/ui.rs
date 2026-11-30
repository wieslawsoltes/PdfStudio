//! Optional native FerroUI presentation. The host owns focus restoration, anchor
//! resolution and feature navigation. These controls only emit explicit callbacks;
//! displaying help never dispatches the explained feature's application command.

use crate::{place_callout, AnchorVisibility, HelpTopic, PlacementOptions, Rect, Size};
use ferroui_base::input::{Key, KeyModifiers, KeyboardNavigationMode};
use ferroui_base::layout::{HorizontalAlignment, VerticalAlignment};
use ferroui_base::media::{FontWeight, Geometry, TextWrapping};
use ferroui_base::{BoxedValue, Ref};
use ferroui_controls::primitives::ScrollBarVisibility;
use ferroui_controls::{Border, TextBlock};
use ferroui_view::prelude::*;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

/// Callbacks deliberately distinguish revealing a control from starting a guide.
/// Neither operation should execute a feature's destructive/apply action.
#[derive(Clone)]
pub struct HelpActions {
    pub close: Rc<dyn Fn()>,
    pub back: Option<Rc<dyn Fn()>>,
    pub forward: Option<Rc<dyn Fn()>>,
    pub show_target: Option<Rc<dyn Fn()>>,
    pub start_guide: Option<Rc<dyn Fn()>>,
    pub related: Option<Rc<dyn Fn(&str)>>,
}

impl Default for HelpActions {
    fn default() -> Self {
        Self {
            close: Rc::new(|| {}),
            back: None,
            forward: None,
            show_target: None,
            start_guide: None,
            related: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct HelpOverlayProps {
    pub topic: HelpTopic,
    pub viewport: Rect,
    /// Bounds of the visible anchor in the viewport's coordinate space. The host
    /// should intersect the target with all clipping/scroll ancestors first.
    pub target: Option<Rect>,
    pub preferred_size: Size,
    pub placement: PlacementOptions,
    pub name_prefix: String,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    /// False by default: dim strips and the spotlight ring do not intercept
    /// clicks. Inspect-mode interception belongs to the host's input routing.
    pub block_outside: bool,
    /// Human-readable related-topic labels, keyed by catalog topic identity.
    pub related_titles: BTreeMap<String, String>,
}

impl HelpOverlayProps {
    pub fn new(topic: HelpTopic, viewport: Rect) -> Self {
        Self {
            topic,
            viewport,
            target: None,
            preferred_size: Size::new(360.0, 420.0),
            placement: PlacementOptions::default(),
            name_prefix: "context-help".into(),
            can_go_back: false,
            can_go_forward: false,
            block_outside: false,
            related_titles: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct HelpCardOptions {
    pub name_prefix: String,
    pub height: f64,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub anchor_visibility: AnchorVisibility,
    pub overlaps_target: bool,
    pub related_titles: BTreeMap<String, String>,
}

impl Default for HelpCardOptions {
    fn default() -> Self {
        Self {
            name_prefix: "context-help".into(),
            height: 420.0,
            can_go_back: false,
            can_go_forward: false,
            anchor_visibility: AnchorVisibility::Missing,
            overlaps_target: false,
            related_titles: BTreeMap::new(),
        }
    }
}

/// Builds one native overlay in the host's root overlay layer. The returned
/// Canvas has viewport-local coordinates; `viewport.x/y` are subtracted from all
/// visual rectangles. Its children are clipped to the supplied viewport.
pub fn help_overlay(props: HelpOverlayProps, actions: HelpActions) -> Element {
    let layout = place_callout(
        props.viewport,
        props.target,
        props.preferred_size,
        props.placement,
    );
    // Keep normalization consistent with the geometry engine for transient
    // non-finite host layout values during resize/teardown.
    let coordinate = |value: f64| {
        if value.is_finite() {
            value.clamp(-1_000_000_000.0, 1_000_000_000.0)
        } else {
            0.0
        }
    };
    let extent = |value: f64| {
        if value.is_finite() {
            value.clamp(0.0, 1_000_000_000.0)
        } else {
            0.0
        }
    };
    let origin_x = coordinate(props.viewport.x);
    let origin_y = coordinate(props.viewport.y);
    let mut children = Vec::new();
    for (index, rect) in layout.dimming.iter().enumerate() {
        children.push(
            border()
                .key(format!("{}-dim-{index}", props.name_prefix))
                .name(format!("{}-dim-{index}", props.name_prefix))
                .canvas_left(rect.x - origin_x)
                .canvas_top(rect.y - origin_y)
                .width(rect.width)
                .height(rect.height)
                .is_hit_test_visible(props.block_outside)
                .dynamic_resource(Border::background_property(), "SmokeFillColorDefaultBrush")
                .on_pointer_pressed(|event| event.set_handled(true))
                .into_element(),
        );
    }
    if let Some(rect) = layout.spotlight {
        children.push(
            border()
                .key(format!("{}-spotlight", props.name_prefix))
                .name(format!("{}-spotlight", props.name_prefix))
                .canvas_left(rect.x - origin_x)
                .canvas_top(rect.y - origin_y)
                .width(rect.width)
                .height(rect.height)
                .border_thickness(2.0)
                .corner_radius(6.0)
                .is_hit_test_visible(false)
                .dynamic_resource(
                    Border::border_brush_property(),
                    "AccentFillColorDefaultBrush",
                )
                .into_element(),
        );
    }
    let options = HelpCardOptions {
        name_prefix: props.name_prefix.clone(),
        height: layout.callout.height,
        can_go_back: props.can_go_back,
        can_go_forward: props.can_go_forward,
        anchor_visibility: layout.anchor_visibility,
        overlaps_target: layout.overlaps_target,
        related_titles: props.related_titles,
    };
    children.push(
        border()
            // Resolving an anchor changes the preceding dim-strip count. Keep
            // the interactive card's identity (and native keyboard focus)
            // stable while those decorative siblings appear or disappear.
            .key(format!("{}-callout", props.name_prefix))
            .canvas_left(layout.callout.x - origin_x)
            .canvas_top(layout.callout.y - origin_y)
            .width(layout.callout.width)
            .height(layout.callout.height)
            .min_width(0.0)
            .min_height(0.0)
            .child(help_card(&props.topic, options, actions))
            .into_element(),
    );
    canvas()
        .name(format!("{}-overlay", props.name_prefix))
        .width(extent(props.viewport.width))
        .height(extent(props.viewport.height))
        .clip_to_bounds(true)
        .children(children)
        .into_element()
}

/// A theme-owned, scroll-bounded card that can also be embedded in a help pane.
/// Escape closes it; Alt+Left/Right navigate history. Unmodified arrow keys and
/// Tab retain the native controls' normal behavior. The parent restores focus to
/// the invoking control after dismissal and chooses initial focus on opening.
pub fn help_card(topic: &HelpTopic, options: HelpCardOptions, actions: HelpActions) -> Element {
    let prefix = &options.name_prefix;
    let height = if options.height.is_finite() {
        options.height.max(0.0)
    } else {
        420.0
    };
    let can_back = options.can_go_back && actions.back.is_some();
    let can_forward = options.can_go_forward && actions.forward.is_some();
    let keyboard_actions = actions.clone();
    let close = actions.close.clone();
    let back = actions.back.clone();
    let forward = actions.forward.clone();
    let header = grid()
        .row_definitions("44")
        .column_definitions("*,44,44,44")
        .column_spacing(8.0)
        .child(
            grid()
                .column_definitions("22,*")
                .margin((0.0, 0.0, 8.0, 0.0))
                .child(
                    border()
                        .vertical_alignment(VerticalAlignment::Center)
                        .child(icon(Icon::Help)),
                )
                .child(
                    text_block()
                        .grid_column(1)
                        .text("Help")
                        .font_size(14.0)
                        .font_weight(FontWeight::SemiBold)
                        .vertical_alignment(VerticalAlignment::Center)
                        .margin((8.0, 0.0, 0.0, 0.0)),
                ),
        )
        .child(
            icon_button(
                format!("{prefix}-back"),
                "Previous help topic (Alt+Left)",
                Icon::Back,
                can_back,
                Rc::new(move || {
                    if let Some(action) = &back {
                        action();
                    }
                }),
            )
            .grid_column(1),
        )
        .child(
            icon_button(
                format!("{prefix}-forward"),
                "Next help topic (Alt+Right)",
                Icon::Forward,
                can_forward,
                Rc::new(move || {
                    if let Some(action) = &forward {
                        action();
                    }
                }),
            )
            .grid_column(2),
        )
        .child(
            icon_button(
                format!("{prefix}-close"),
                "Close help (Escape)",
                Icon::Close,
                true,
                close,
            )
            .grid_column(3),
        )
        .into_element();

    let mut body = Vec::new();
    if !topic.category.is_empty() {
        body.push(
            text_block()
                .text(topic.category.clone())
                .font_size(12.0)
                .text_wrapping(TextWrapping::Wrap)
                .dynamic_resource(
                    TextBlock::foreground_property(),
                    "TextFillColorSecondaryBrush",
                )
                .into_element(),
        );
    }
    body.push(
        text_block()
            .name(format!("{prefix}-title"))
            .text(topic.title.clone())
            .font_size(20.0)
            .font_weight(FontWeight::SemiBold)
            .text_wrapping(TextWrapping::Wrap)
            .into_element(),
    );
    body.push(paragraph(&topic.summary));

    let notice = match options.anchor_visibility {
        AnchorVisibility::Missing if actions.show_target.is_some() => Some("This control is not visible in the current view. Choose Show tool to reveal it."),
        AnchorVisibility::Offscreen if actions.show_target.is_some() => Some("This control is outside the visible area. Choose Show tool to reveal it."),
        AnchorVisibility::Missing | AnchorVisibility::Offscreen => Some("This control is not visible in the current view. You can still read its help here."),
        AnchorVisibility::PartiallyVisible => Some("Only part of this control is visible in the current view."),
        AnchorVisibility::Visible if options.overlaps_target => Some("The help card shares space with this control. Close help when you are ready to use it."),
        _ => None,
    };
    if let Some(notice) = notice {
        body.push(
            border()
                .name(format!("{prefix}-anchor-status"))
                .padding(12.0)
                .corner_radius(6.0)
                .border_thickness(1.0)
                .dynamic_resource(
                    Border::border_brush_property(),
                    "CardStrokeColorDefaultBrush",
                )
                .child(
                    text_block()
                        .text(notice)
                        .font_size(13.0)
                        .text_wrapping(TextWrapping::Wrap)
                        .dynamic_resource(
                            TextBlock::foreground_property(),
                            "TextFillColorSecondaryBrush",
                        ),
                )
                .into_element(),
        );
    }
    for section in &topic.sections {
        if !section.heading.is_empty() {
            body.push(heading(&section.heading));
        }
        for text in &section.paragraphs {
            body.push(paragraph(text));
        }
    }
    if !topic.shortcuts.is_empty() {
        body.push(heading("Keyboard shortcuts"));
        for shortcut in &topic.shortcuts {
            body.push(
                grid()
                    .column_definitions("*,*")
                    .child(
                        text_block()
                            .text(shortcut.keys.clone())
                            .font_size(13.0)
                            .font_weight(FontWeight::SemiBold)
                            .text_wrapping(TextWrapping::Wrap)
                            .margin((0.0, 0.0, 12.0, 0.0)),
                    )
                    .child(
                        text_block()
                            .grid_column(1)
                            .text(shortcut.description.clone())
                            .font_size(13.0)
                            .text_wrapping(TextWrapping::Wrap),
                    )
                    .into_element(),
            );
        }
    }
    if let Some(related) = actions.related.as_ref() {
        if !topic.related.is_empty() {
            body.push(heading("Related help"));
        }
        for (index, id) in topic.related.iter().enumerate() {
            let related = related.clone();
            let related_id = id.clone();
            let title = options
                .related_titles
                .get(id)
                .cloned()
                .unwrap_or_else(|| id.replace(['-', '_'], " "));
            body.push(
                button()
                    .name(format!("{prefix}-related-{index}"))
                    .automation_properties_name(Some(format!("Read help: {title}")))
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .horizontal_content_alignment(HorizontalAlignment::Left)
                    .min_width(0.0)
                    .min_height(44.0)
                    .padding((12.0, 8.0))
                    .on_click(move |_| related(&related_id))
                    .child(text_block().text(title).text_wrapping(TextWrapping::Wrap))
                    .into_element(),
            );
        }
    }

    let mut footer = Vec::new();
    if let Some(show) = actions.show_target {
        footer.push(action_button(
            format!("{prefix}-show-target"),
            "Show tool",
            "Reveal this control without running its action",
            Icon::Target,
            show,
            false,
        ));
    }
    if let Some(guide) = actions.start_guide {
        footer.push(action_button(
            format!("{prefix}-start-guide"),
            "Guide me",
            "Open a guided workflow for this feature",
            Icon::Guide,
            guide,
            true,
        ));
    }
    let footer_count = footer.len();
    let footer = grid()
        .column_definitions(if footer_count > 1 { "*,*" } else { "*" })
        .children(
            footer
                .into_iter()
                .enumerate()
                .map(|(index, element)| {
                    border()
                        .grid_column(index as i32)
                        .margin(if index == 0 && footer_count > 1 {
                            (0.0, 0.0, 4.0, 0.0)
                        } else if index > 0 {
                            (4.0, 0.0, 0.0, 0.0)
                        } else {
                            (0.0, 0.0, 0.0, 0.0)
                        })
                        .child(element)
                        .into_element()
                })
                .collect::<Vec<_>>(),
        )
        .into_element();
    // On unusually short embedded cards, actions join the scrollable body so
    // a fixed header/footer cannot consume the entire reading viewport.
    let footer_in_body = height < 220.0;
    let mut footer_slot = None;
    if footer_count > 0 {
        if footer_in_body {
            body.insert(0, footer);
        } else {
            footer_slot = Some(
                border()
                    .grid_row(2)
                    .margin((0.0, 12.0, 0.0, 0.0))
                    .child(footer)
                    .into_element(),
            );
        }
    }
    let content = scroll_viewer()
        .key(format!("{prefix}-topic-{}", topic.id))
        .name(format!("{prefix}-content"))
        .grid_row(1)
        .min_height(0.0)
        .margin((0.0, 8.0, 0.0, 0.0))
        .horizontal_scroll_bar_visibility(ScrollBarVisibility::Disabled)
        .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
        .child(
            stack_panel()
                .spacing(12.0)
                .margin((0.0, 0.0, 8.0, 4.0))
                .children(body),
        )
        .into_element();
    let mut rows = vec![header, content];
    if let Some(footer) = footer_slot {
        rows.push(footer);
    }
    border()
        .name(format!("{prefix}-card"))
        .automation_properties_name(Some(format!("Help: {}", topic.title)))
        .automation_properties_help_text(Some(
            "Read feature help. Escape closes help. Alt+Left and Alt+Right navigate help history."
                .into(),
        ))
        .height(height)
        .min_width(0.0)
        .min_height(0.0)
        .padding(12.0)
        .border_thickness(1.0)
        .corner_radius(8.0)
        .clip_to_bounds(true)
        .keyboard_navigation_tab_navigation(KeyboardNavigationMode::Local)
        .dynamic_resource(
            Border::background_property(),
            "SolidBackgroundFillColorBaseBrush",
        )
        .dynamic_resource(
            Border::border_brush_property(),
            "CardStrokeColorDefaultBrush",
        )
        .on_key_down(move |event| {
            if event.handled() {
                return;
            }
            if event.key == Key::Escape {
                (keyboard_actions.close)();
                event.set_handled(true);
            } else if event.key_modifiers == KeyModifiers::ALT {
                let action = match event.key {
                    Key::Left if can_back => keyboard_actions.back.as_ref(),
                    Key::Right if can_forward => keyboard_actions.forward.as_ref(),
                    _ => None,
                };
                if let Some(action) = action {
                    action();
                    event.set_handled(true);
                }
            }
        })
        .child(grid().row_definitions("44,*,Auto").children(rows))
        .into_element()
}

fn paragraph(text: &str) -> Element {
    text_block()
        .text(text.to_owned())
        .font_size(14.0)
        .text_wrapping(TextWrapping::Wrap)
        .into_element()
}

fn heading(text: &str) -> Element {
    text_block()
        .text(text.to_owned())
        .font_size(14.0)
        .font_weight(FontWeight::SemiBold)
        .text_wrapping(TextWrapping::Wrap)
        .margin((0.0, 4.0, 0.0, 0.0))
        .into_element()
}

fn icon_button(
    name: String,
    label: &str,
    kind: Icon,
    enabled: bool,
    action: Rc<dyn Fn()>,
) -> El<ferroui_controls::Button> {
    button()
        .name(name)
        .width(44.0)
        .height(44.0)
        .padding(8.0)
        .is_enabled(enabled)
        .automation_properties_name(Some(label.to_owned()))
        .tool_tip_tip(Some(Rc::new(label.to_owned()) as BoxedValue))
        .on_click(move |_| action())
        .child(icon(kind))
}

fn action_button(
    name: String,
    label: &str,
    description: &str,
    kind: Icon,
    action: Rc<dyn Fn()>,
    primary: bool,
) -> Element {
    let element = button()
        .name(name)
        .min_height(44.0)
        .min_width(0.0)
        .padding((8.0, 8.0))
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .automation_properties_name(Some(label.to_owned()))
        .automation_properties_help_text(Some(description.to_owned()))
        .on_click(move |_| action())
        .child(
            grid()
                .column_definitions("18,*")
                .child(
                    border()
                        .vertical_alignment(VerticalAlignment::Center)
                        .child(icon(kind)),
                )
                .child(
                    text_block()
                        .grid_column(1)
                        .text(label.to_owned())
                        .text_wrapping(TextWrapping::Wrap)
                        .vertical_alignment(VerticalAlignment::Center)
                        .margin((8.0, 0.0, 0.0, 0.0)),
                ),
        );
    if primary {
        element.class("accent").into_element()
    } else {
        element.into_element()
    }
}

#[derive(Clone, Copy)]
enum Icon {
    Help,
    Close,
    Back,
    Forward,
    Target,
    Guide,
}

ferroui_base::ferro_thread_local! {
    static ICON_GEOMETRIES: RefCell<HashMap<&'static str, Ref<Geometry>>> = RefCell::new(HashMap::new());
}

fn icon(kind: Icon) -> Element {
    // Filled vector paths avoid platform font dependencies in native and WASM.
    let path = match kind {
        Icon::Help => "F0 M12,2A10,10 0 1 1 12,22A10,10 0 1 1 12,2Z M12,4A8,8 0 1 0 12,20A8,8 0 1 0 12,4Z M8,9C8,5 16,5 16,9C16,11 13,12 13,14H11C11,10 14,10 14,9C14,7 10,7 10,9Z M11,16H13V18H11Z",
        Icon::Close => "M5,3.5L12,10.5L19,3.5L20.5,5L13.5,12L20.5,19L19,20.5L12,13.5L5,20.5L3.5,19L10.5,12L3.5,5Z",
        Icon::Back => "M11,3L12.5,4.5L6,11H22V13H6L12.5,19.5L11,21L2,12Z",
        Icon::Forward => "M13,3L22,12L13,21L11.5,19.5L18,13H2V11H18L11.5,4.5Z",
        Icon::Target => "F0 M3,3H9V5H5V9H3Z M15,3H21V9H19V5H15Z M3,15H5V19H9V21H3Z M19,15H21V21H15V19H19Z M12,7A5,5 0 1 1 12,17A5,5 0 1 1 12,7Z M12,9A3,3 0 1 0 12,15A3,3 0 1 0 12,9Z",
        Icon::Guide => "F0 M3,3H9V9H3Z M5,5V7H7V5Z M15,15H21V21H15Z M17,17V19H19V17Z M11,5H18V12H16V7H11Z M6,11H8V17H13V19H6Z",
    };
    let geometry = ICON_GEOMETRIES.with(|cache| {
        cache
            .borrow_mut()
            .entry(path)
            .or_insert_with(|| Geometry::parse(path).expect("valid contextual-help icon geometry"))
            .clone()
    });
    path_icon()
        .data(Some(geometry))
        .width(18.0)
        .height(18.0)
        .is_hit_test_visible(false)
        .into_element()
}
