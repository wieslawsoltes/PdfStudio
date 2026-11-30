//! Small composable controls; colors and control templates come from WinUI resources.

use crate::{command, design, icons};
use ferroui_base::layout::{HorizontalAlignment, VerticalAlignment};
use ferroui_base::media::{FontWeight, TextWrapping};
use ferroui_base::BoxedValue;
use ferroui_controls::primitives::SelectingItemsControl;
use ferroui_controls::{Border, TextBlock, TextBox};
use ferroui_view::prelude::*;
use std::rc::Rc;

pub fn caption(text: impl Into<String>) -> Element {
    text_block()
        .text(text.into())
        .min_width(0.0)
        .font_size(design::CAPTION_SIZE)
        .dynamic_resource(
            TextBlock::foreground_property(),
            "TextFillColorSecondaryBrush",
        )
        .text_wrapping(TextWrapping::Wrap)
        .into_element()
}

/// Selected cards inherit the native accent button's foreground, including
/// its hover, pressed and disabled colors, instead of forcing secondary text.
pub fn selection_caption(text: impl Into<String>, selected: bool) -> Element {
    if selected {
        text_block()
            .text(text.into())
            .font_size(design::CAPTION_SIZE)
            .text_wrapping(TextWrapping::Wrap)
            .into_element()
    } else {
        caption(text)
    }
}

pub fn heading(text: impl Into<String>) -> Element {
    text_block()
        .text(text.into())
        .min_width(0.0)
        .font_size(design::SECTION_TITLE_SIZE)
        .font_weight(FontWeight::SemiBold)
        .text_wrapping(TextWrapping::Wrap)
        .into_element()
}

pub fn icon_heading(text: impl Into<String>, icon: &str) -> Element {
    icon_label(
        text.into(),
        icon,
        design::SECTION_TITLE_SIZE,
        FontWeight::SemiBold,
    )
}

/// Wrapping section content inside the standard WinUI Expander header. The
/// owning expander supplies its accessible name; the native template continues
/// to own the chevron, pointer states, focus indication and expansion behavior.
pub fn expander_heading(text: impl Into<String>, icon: &str) -> Element {
    icon_label(text.into(), icon, design::BODY_SIZE, FontWeight::SemiBold)
}

/// A focused inspector group. Only the header content and content inset belong
/// to the app; the control and its theme remain the native Expander.
pub fn inspector_group(
    name: impl Into<String>,
    title: impl Into<String>,
    icon: &str,
    content: Element,
) -> Element {
    let title = title.into();
    expander()
        .name(name.into())
        .automation_properties_name(Some(title.clone()))
        .header(expander_heading(title, icon))
        .min_width(0.0)
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .horizontal_content_alignment(HorizontalAlignment::Stretch)
        .child(
            border()
                .min_width(0.0)
                .margin((0.0, design::GROUP_INSET))
                .child(content),
        )
        .into_element()
}

fn icon_label(text: String, icon: &str, size: f64, weight: FontWeight) -> Element {
    grid()
        .column_definitions("18,*")
        .column_spacing(design::ACTION_GAP)
        .min_width(0.0)
        .children([
            border()
                .vertical_alignment(VerticalAlignment::Center)
                .child(icons::icon(icon, design::ACTION_ICON_SIZE))
                .into_element(),
            text_block()
                .grid_column(1)
                .min_width(0.0)
                .text(text)
                .font_size(size)
                .font_weight(weight)
                .text_wrapping(TextWrapping::Wrap)
                .vertical_alignment(VerticalAlignment::Center)
                .into_element(),
        ])
        .into_element()
}

pub fn page_header(title: impl Into<String>, description: impl Into<String>) -> Element {
    stack_panel()
        .spacing(6.0)
        .children([
            text_block()
                .text(title.into())
                .font_size(design::PAGE_TITLE_SIZE)
                .font_weight(FontWeight::SemiBold)
                .text_wrapping(TextWrapping::Wrap)
                .into_element(),
            caption(description),
        ])
        .into_element()
}

pub fn section_header(title: impl Into<String>, description: impl Into<String>) -> Element {
    stack_panel()
        .min_width(0.0)
        .spacing(design::FIELD_GAP)
        .children([heading(title), caption(description)])
        .into_element()
}

/// Deliberate command rows with equal native Grid columns and a shared height
/// for each row. Labels wrap inside their cell instead of moving whole buttons
/// onto unrelated rows. Use two columns for compact panel actions, one for long
/// actions, and three only for short tool labels. A final lone action fills its
/// row; empty conditional elements do not leave holes.
pub fn action_grid(children: impl IntoChildren, columns: usize) -> Element {
    let children: Vec<_> = children
        .into_children()
        .into_iter()
        .filter(|child| !matches!(child, Element::Empty))
        .collect();
    if children.is_empty() {
        return Element::Empty;
    }
    let count = children.len();
    let columns = columns.max(1).min(count);
    let rows = count.div_ceil(columns);
    grid()
        .column_definitions(vec!["*"; columns].join(","))
        .row_definitions(vec!["Auto"; rows].join(","))
        .column_spacing(design::ACTION_GAP)
        .row_spacing(design::ACTION_GAP)
        .min_width(0.0)
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .children(
            children
                .into_iter()
                .enumerate()
                .map(|(index, child)| {
                    let column = index % columns;
                    border()
                        .grid_row((index / columns) as i32)
                        .grid_column(column as i32)
                        .grid_column_span(if index + 1 == count && column == 0 {
                            columns as i32
                        } else {
                            1
                        })
                        .min_width(0.0)
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .vertical_alignment(VerticalAlignment::Stretch)
                        .child(child)
                        .into_element()
                })
                .collect::<Vec<_>>(),
        )
        .into_element()
}

pub fn panel_action_rows(children: impl IntoChildren) -> Element {
    action_grid(children, 2)
}

pub fn field_grid(children: impl IntoChildren, columns: usize) -> Element {
    action_grid(children, columns)
}

/// Label and control stay together when a two-column form narrows. Explicitly
/// allowing both to shrink prevents long values from widening an inspector.
pub fn labeled_control(label: impl Into<String>, control: Element) -> Element {
    stack_panel()
        .min_width(0.0)
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .spacing(design::FIELD_GAP)
        .children([caption(label), control])
        .into_element()
}

/// Values align at the trailing edge while long slider labels wrap before them.
pub fn value_label(label: impl Into<String>, value: impl Into<String>) -> Element {
    grid()
        .column_definitions("*,Auto")
        .column_spacing(design::ACTION_GAP)
        .min_width(0.0)
        .children([
            caption(label),
            text_block()
                .grid_column(1)
                .text(value.into())
                .font_size(design::CAPTION_SIZE)
                .vertical_alignment(VerticalAlignment::Top)
                .into_element(),
        ])
        .into_element()
}

pub fn rule() -> Element {
    border()
        .height(1.0)
        .margin((0.0, 6.0))
        .dynamic_resource(Border::background_property(), "CardStrokeColorDefaultBrush")
        .into_element()
}

pub fn surface(content: Element, padding: f64) -> Element {
    border()
        .min_width(0.0)
        .padding(padding)
        .corner_radius(8.0)
        .border_thickness(1.0)
        .dynamic_resource(
            Border::background_property(),
            "CardBackgroundFillColorDefaultBrush",
        )
        .dynamic_resource(
            Border::border_brush_property(),
            "CardStrokeColorDefaultBrush",
        )
        .child(content)
        .into_element()
}

pub fn button_content(label: impl Into<String>, icon: &str) -> Element {
    icon_label(label.into(), icon, design::BODY_SIZE, FontWeight::Normal)
}

pub fn named_button(
    name: impl Into<String>,
    label: impl Into<String>,
    icon: &str,
    enabled: bool,
    selected: bool,
    on_click: impl Fn() + 'static,
) -> Element {
    command_button(name, label, icon, enabled, selected, false, on_click)
}

/// Native panel action: a fixed icon column and a wrapping label align across
/// rows while the standard WinUI template owns all control states and colors.
pub fn panel_button(
    name: impl Into<String>,
    label: impl Into<String>,
    icon: &str,
    enabled: bool,
    selected: bool,
    on_click: impl Fn() + 'static,
) -> Element {
    command_button(name, label, icon, enabled, selected, true, on_click)
}

fn command_button(
    name: impl Into<String>,
    label: impl Into<String>,
    icon: &str,
    enabled: bool,
    selected: bool,
    panel: bool,
    on_click: impl Fn() + 'static,
) -> Element {
    let label = label.into();
    let mut control = button()
        .name(name.into())
        .automation_properties_name(Some(label.clone()))
        .tool_tip_tip(Some(Rc::new(label.clone()) as BoxedValue))
        .class(if selected { "accent" } else { "" })
        .min_height(design::CONTROL_MIN)
        .is_enabled(enabled)
        .on_click(move |_| on_click());
    if panel {
        control = control
            .min_width(design::CONTROL_MIN)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .vertical_alignment(VerticalAlignment::Stretch)
            .horizontal_content_alignment(HorizontalAlignment::Stretch);
    }
    control.child(button_content(label, icon)).into_element()
}

pub fn compact_button(
    name: impl Into<String>,
    label: impl Into<String>,
    icon: &str,
    enabled: bool,
    selected: bool,
    on_click: impl Fn() + 'static,
) -> Element {
    let label = label.into();
    button()
        .name(name.into())
        .automation_properties_name(Some(label.clone()))
        .tool_tip_tip(Some(Rc::new(label) as BoxedValue))
        .class(if selected { "accent" } else { "" })
        .width(design::CONTROL_MIN)
        .height(design::CONTROL_MIN)
        .is_enabled(enabled)
        .on_click(move |_| on_click())
        .child(icons::icon(icon, design::ACTION_ICON_SIZE))
        .into_element()
}

pub fn panel_action(label: &'static str, kind: &'static str, enabled: bool) -> Element {
    panel_button(kind, label, kind, enabled, false, move || command(kind))
}

pub fn field(
    label: &'static str,
    name: impl Into<String>,
    value: impl Into<String>,
    on_change: impl Fn(&str) + 'static,
) -> Element {
    labeled_control(
        label,
        text_box()
            .name(name.into())
            .automation_properties_name(Some(label.into()))
            .text(value.into())
            .min_width(0.0)
            .min_height(design::CONTROL_MIN)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .on_changed(TextBox::text_property(), move |value| {
                on_change(value.as_deref().unwrap_or_default())
            })
            .into_element(),
    )
}

pub fn select_field(
    label: &'static str,
    name: impl Into<String>,
    values: &'static [(&'static str, &'static str)],
    selected: &str,
    on_change: impl Fn(&str) + 'static,
) -> Element {
    let index = values
        .iter()
        .position(|(value, _)| *value == selected)
        .unwrap_or(0) as i32;
    labeled_control(
        label,
        combo_box()
            .name(name.into())
            .min_width(0.0)
            .min_height(design::CONTROL_MIN)
            .automation_properties_name(Some(label.into()))
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .selected_index(index)
            .on_changed(
                SelectingItemsControl::selected_index_property(),
                move |index| {
                    if let Some((value, _)) = values.get(*index as usize) {
                        on_change(value);
                    }
                },
            )
            .children(
                values
                    .iter()
                    .map(|(_, label)| combo_box_item().child(*label).into_element())
                    .collect::<Vec<_>>(),
            )
            .into_element(),
    )
}

pub fn value_slider(
    label: &'static str,
    name: impl Into<String>,
    value: f64,
    min: f64,
    max: f64,
    on_change: impl Fn(f64) + 'static,
) -> Element {
    let name = name.into();
    rsx! {
        StackPanel { spacing: design::FIELD_GAP,min_width:0.0,
            {value_label(label,format!("{value:.1}"))}
            Slider { name:name,minimum:min,maximum:max,value:value,min_height:design::CONTROL_MIN,min_width:0.0,
                AutomationProperties.name:Some(label.to_string()),
                on_value_changed:move |e|on_change(e.new_value()) }
        }
    }
}
