//! Small composable controls; colors and control templates come from WinUI resources.

use crate::{command, dispatch, icons};
use ferroui_base::layout::{HorizontalAlignment, Orientation, VerticalAlignment};
use ferroui_base::media::{FontWeight, TextWrapping};
use ferroui_base::BoxedValue;
use ferroui_controls::primitives::SelectingItemsControl;
use ferroui_controls::{Border, TextBlock, TextBox};
use ferroui_view::prelude::*;
use serde_json::json;
use std::rc::Rc;

pub fn caption(text: impl Into<String>) -> Element {
    text_block()
        .text(text.into())
        .font_size(12.0)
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
            .font_size(12.0)
            .text_wrapping(TextWrapping::Wrap)
            .into_element()
    } else {
        caption(text)
    }
}

pub fn heading(text: impl Into<String>) -> Element {
    text_block()
        .text(text.into())
        .font_size(14.0)
        .font_weight(FontWeight::SemiBold)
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
    stack_panel()
        .orientation(Orientation::Horizontal)
        .spacing(8.0)
        .vertical_alignment(VerticalAlignment::Center)
        .children([
            icons::icon(icon, 18.0),
            text_block().text(label.into()).into_element(),
        ])
        .into_element()
}

pub fn named_button(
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
        .tool_tip_tip(Some(Rc::new(label.clone()) as BoxedValue))
        .class(if selected { "accent" } else { "" })
        .min_height(44.0)
        .is_enabled(enabled)
        .on_click(move |_| on_click())
        .child(button_content(label, icon))
        .into_element()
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
        .width(44.0)
        .height(44.0)
        .is_enabled(enabled)
        .on_click(move |_| on_click())
        .child(icons::icon(icon, 18.0))
        .into_element()
}

pub fn action(label: &'static str, kind: &'static str, enabled: bool) -> Element {
    named_button(kind, label, kind, enabled, false, move || command(kind))
}

pub fn tool(label: &'static str, kind: &'static str, selected: &str, enabled: bool) -> Element {
    named_button(
        format!("tool-{kind}"),
        label,
        kind,
        enabled,
        selected == kind,
        move || dispatch(json!({"type":"tool","tool":kind})),
    )
}

pub fn field(
    label: &'static str,
    name: impl Into<String>,
    value: impl Into<String>,
    on_change: impl Fn(&str) + 'static,
) -> Element {
    stack_panel()
        .spacing(5.0)
        .children([
            caption(label),
            text_box()
                .name(name.into())
                .automation_properties_name(Some(label.into()))
                .text(value.into())
                .min_height(44.0)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .on_changed(TextBox::text_property(), move |value| {
                    on_change(value.as_deref().unwrap_or_default())
                })
                .into_element(),
        ])
        .into_element()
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
    stack_panel()
        .spacing(5.0)
        .children([
            caption(label),
            combo_box()
                .name(name.into())
                .min_height(44.0)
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
        ])
        .into_element()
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
        StackPanel { spacing: 3.0,
            Grid { column_definitions: "*,Auto",
                TextBlock { text:label,font_size:12.0 }
                TextBlock { Grid.column:1,text:format!("{value:.1}"),font_size:11.0 }
            }
            Slider { name:name,minimum:min,maximum:max,value:value,min_height:44.0,
                AutomationProperties.name:Some(label.to_string()),
                on_value_changed:move |e|on_change(e.new_value()) }
        }
    }
}
