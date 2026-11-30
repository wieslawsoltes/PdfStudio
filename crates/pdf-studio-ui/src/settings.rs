//! Application preferences live outside document tasks and document history.

use crate::{
    appearance, design, dispatch, state::UiSnapshot, widgets::*, workspace::AdaptiveLayout,
};
use ferroui_base::layout::HorizontalAlignment;
use ferroui_controls::primitives::ScrollBarVisibility;
use ferroui_view::prelude::*;
use serde_json::json;

fn shortcut(keys: &'static str, description: &'static str) -> Element {
    rsx! {Grid{column_definitions:"Auto,*",column_spacing:design::ITEM_GAP,min_width:0.0,
        Border{max_width:132.0,{caption(keys)}}
        Border{Grid.column:1,min_width:0.0,{caption(description)}}
    }}
}

pub fn view(state: &UiSnapshot, layout: AdaptiveLayout) -> Element {
    let available = (layout.width - layout.navigation_width).max(1.0);
    let gutter = design::page_gutter(available);
    let width = design::page_content_width(available).min(design::SETTINGS_MAX_WIDTH);
    let preference_columns = if width >= 700.0 { 2 } else { 1 };
    let card_width =
        (width - design::ACTION_GAP * (preference_columns - 1) as f64) / preference_columns as f64;
    let field_width = (card_width - 34.0)
        .max(1.0)
        .min(design::FORM_FIELD_MAX_WIDTH);
    let presentation = if layout.phone {
        "Compact workspace"
    } else if available >= 1000.0 {
        "Desktop workspace"
    } else {
        "Adaptive workspace"
    };
    scroll_viewer()
        .name("settings-scroll")
        .horizontal_scroll_bar_visibility(ScrollBarVisibility::Disabled)
        .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
        .child(rsx! {StackPanel{
            name:"settings-page",width:width,margin:gutter,spacing:design::SECTION_GAP,
            horizontal_alignment:HorizontalAlignment::Center,
            {page_header("Settings","Make the workspace comfortable for the way you work.")}
            Border{name:"settings-preferences",
                {field_grid([
                    surface(rsx! {StackPanel{spacing:design::ITEM_GAP,
                        {icon_heading("Appearance","appearance")}
                        Border{width:field_width,horizontal_alignment:HorizontalAlignment::Left,
                            {appearance::settings("settings-appearance")}
                        }
                        {caption("System follows your device. Light and Dark keep a fixed app theme. Document pages retain their original appearance.")}
                    }},16.0),
                    surface(rsx! {StackPanel{spacing:design::ITEM_GAP,
                        {icon_heading("Scan tools","adjust")}
                        Border{width:field_width,horizontal_alignment:HorizontalAlignment::Left,
                            {select_field("Scan control detail","settings-experience",&[("guided","Essential"),("advanced","Detailed")],&state.workspace_mode,
                                |value| {
                                    if crate::snapshot().workspace_mode != value {
                                        dispatch(json!({"type":"ui-mode","value":value}));
                                    }
                                })}
                        }
                        {caption("Essential keeps extra adjustments folded. Detailed opens light, color and paper controls. Both include every scan tool.")}
                    }},16.0)
                ],preference_columns)}
            }
            Expander{name:"settings-workspace",AutomationProperties.name:Some("Workspace & navigation".into()),header:expander_heading("Workspace & navigation","view"),
                horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                StackPanel{spacing:design::ITEM_GAP,margin:(0.0,12.0),
                    {icon_heading(presentation,"view")}
                    {caption("Navigation and task drawers adapt to your window. On wide screens, use the labeled navigation pane and the drawer beside your document. On smaller screens, use the navigation menu and bottom task shortcuts.")}
                    {caption("Expand a drawer for more room, or close it to return to your document.")}
                }
            }
            Expander{name:"settings-saving",AutomationProperties.name:Some("PDFs and editable projects".into()),header:expander_heading("PDFs and editable projects","document"),
                horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                StackPanel{spacing:design::ITEM_GAP,margin:(0.0,12.0),
                    {icon_heading("Export PDF","export")}
                    {caption("Create a PDF to share with your current edits and annotations.")}
                    {icon_heading("Save project","save-project")}
                    {caption("Keep source pages, editing settings and annotations in a .pdfstudio file to continue later.")}
                    {caption("Files lets you save to this browser or a connected storage provider. Open project restores an existing .pdfstudio file.")}
                }
            }
            Expander{name:"settings-shortcuts",AutomationProperties.name:Some("Keyboard shortcuts".into()),header:expander_heading("Keyboard shortcuts","info"),
                horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                StackPanel{spacing:design::ITEM_GAP,margin:(0.0,12.0),
                    {shortcut("Ctrl / Cmd + O","Import a PDF or image.")}
                    {shortcut("Ctrl / Cmd + S","Save an editable project.")}
                    {shortcut("Ctrl / Cmd + E","Export the current PDF.")}
                    {shortcut("Ctrl / Cmd + Z","Undo the last document change.")}
                    {shortcut("F1","Open help for the focused control or current task.")}
                    {shortcut("Shift + F1","Choose a control to explain without running its action.")}
                    {shortcut("Escape","Close a menu or drawer, cancel a reply draft, or cancel drawing.")}
                }
            }
        }})
        .into_element()
}
