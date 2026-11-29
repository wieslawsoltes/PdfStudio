//! Application preferences live outside document tasks and document history.

use crate::{
    appearance, design, dispatch, state::UiSnapshot, widgets::*, workspace::AdaptiveLayout,
};
use ferroui_base::layout::HorizontalAlignment;
use ferroui_controls::primitives::ScrollBarVisibility;
use ferroui_view::prelude::*;
use serde_json::json;

pub fn view(state: &UiSnapshot, layout: AdaptiveLayout) -> Element {
    let available = (layout.width - layout.navigation_width).max(1.0);
    let gutter = design::page_gutter(available);
    let width = design::page_content_width(available).min(design::SETTINGS_MAX_WIDTH);
    let field_width = (width - 42.0).max(1.0).min(design::FORM_FIELD_MAX_WIDTH);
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
            {surface(rsx! {StackPanel{spacing:16.0,
                {section_header("Appearance","Choose your app colors. Document pages keep their original appearance.")}
                Border{width:field_width,horizontal_alignment:HorizontalAlignment::Left,
                    {appearance::settings("settings-appearance")}
                }
            }},20.0)}
            {surface(rsx! {StackPanel{spacing:16.0,
                {section_header("Scan tools","Choose how much detail is shown when you clean up scanned pages.")}
                Border{width:field_width,horizontal_alignment:HorizontalAlignment::Left,
                    {select_field("Default tool detail","settings-experience",&[("guided","Guided"),("advanced","Advanced")],&state.workspace_mode,
                        |value| {
                            if crate::snapshot().workspace_mode != value {
                                dispatch(json!({"type":"ui-mode","value":value}));
                            }
                        })}
                }
                {caption("Guided keeps extra adjustments collapsed. Advanced opens the light, color and paper controls. Every tool remains available in either mode.")}
            }},20.0)}
            {surface(rsx! {StackPanel{spacing:design::ITEM_GAP,
                {section_header(presentation,"Navigation and task drawers adapt automatically to your window.")}
                {caption("On a wide screen, use the labeled navigation pane and a task drawer beside the document. On a smaller screen, open navigation from the menu and use the bottom task shortcuts. Expand a drawer when you need more room, or close it to return to your document.")}
            }},20.0)}
            Expander{name:"settings-saving",header:"PDFs and editable projects",
                horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                StackPanel{spacing:design::ITEM_GAP,margin:(0.0,12.0),
                    {section_header("Export PDF","Create the PDF you want to share, including your current edits and annotations.")}
                    {section_header("Save project","Keep the source pages, editing settings and annotations together in a .pdfstudio file so you can continue later.")}
                    {caption("Files lets you save to this browser or a connected storage provider. Open project restores an existing .pdfstudio file.")}
                }
            }
            Expander{name:"settings-shortcuts",header:"Keyboard shortcuts",
                horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                StackPanel{spacing:design::ITEM_GAP,margin:(0.0,12.0),
                    {section_header("Ctrl / Cmd + O","Import a PDF or image.")}
                    {section_header("Ctrl / Cmd + S","Save an editable project.")}
                    {section_header("Ctrl / Cmd + E","Export the current PDF.")}
                    {section_header("Ctrl / Cmd + Z","Undo the last document change.")}
                    {section_header("Escape","Close the current menu or drawer, cancel a reply draft, or cancel the active drawing operation.")}
                }
            }
        }})
        .into_element()
}
