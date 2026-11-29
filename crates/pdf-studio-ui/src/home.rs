//! A responsive starting point with concrete capture and continuation actions.

use crate::{command, dispatch, icons, state::UiSnapshot, widgets::*, workspace::*};
use ferroui_base::layout::{HorizontalAlignment, VerticalAlignment};
use ferroui_base::media::{FontWeight, TextTrimming, TextWrapping};
use ferroui_controls::primitives::ScrollBarVisibility;
use ferroui_view::prelude::*;
use serde_json::json;

fn card(
    name: &'static str,
    title: &'static str,
    description: &'static str,
    icon: &'static str,
    width: f64,
    on_click: impl Fn() + 'static,
) -> Element {
    button().name(name).automation_properties_name(Some(title.into()))
        .width(width).min_height(132.0).margin(6.0).padding(16.0)
        .horizontal_content_alignment(HorizontalAlignment::Stretch)
        .on_click(move |_|on_click())
        .child(rsx! {Grid{column_definitions:"32,*",
            Border{vertical_alignment:VerticalAlignment::Top,margin:(0.0,3.0,0.0,0.0),{icons::icon(icon,24.0)}}
            StackPanel{Grid.column:1,spacing:8.0,margin:(8.0,0.0,0.0,0.0),
                TextBlock{text:title,font_size:16.0,font_weight:FontWeight::SemiBold,text_wrapping:TextWrapping::Wrap}
                {caption(description)}
            }
        }}).into_element()
}

pub fn view(state: &UiSnapshot, layout: AdaptiveLayout, workspace: Signal<Workspace>) -> Element {
    let margin = if layout.phone { 16.0 } else { 32.0 };
    let content = (layout.width - layout.navigation_width - margin * 2.0)
        .min(1040.0)
        .max(1.0);
    let columns = if content >= 950.0 {
        4.0
    } else if content >= 520.0 {
        2.0
    } else {
        1.0
    };
    let card_width = (content / columns - 12.0).max(1.0);
    let guided = state.workspace_mode != "advanced";
    rsx! {ScrollViewer{name:"home-scroll",horizontal_scroll_bar_visibility:ScrollBarVisibility::Disabled,vertical_scroll_bar_visibility:ScrollBarVisibility::Auto,
        StackPanel{spacing:22.0,margin:margin,max_width:1040.0,
            StackPanel{spacing:10.0,
                TextBlock{text:"Make something clear.",font_size:if layout.phone{28.0}else{38.0},font_weight:FontWeight::SemiBold,text_wrapping:TextWrapping::Wrap}
                {caption("Turn photos, paper and existing PDFs into a document that is ready to share.")}
            }
            Border{is_visible:!state.pages.is_empty(),
                {button().name("resume-document").min_height(64.0).padding(14.0)
                    .automation_properties_name(Some("Continue current document".into()))
                    .horizontal_content_alignment(HorizontalAlignment::Stretch)
                    .on_click(move |_|workspace.update(|w|w.show_document(layout.temporary_panes())))
                    .child(rsx! {Grid{column_definitions:"32,*,Auto",
                        {icons::icon("document",24.0)}
                        StackPanel{Grid.column:1,spacing:4.0,margin:(8.0,0.0),
                            TextBlock{text:state.title.clone(),font_weight:FontWeight::SemiBold,text_trimming:<dyn TextTrimming>::character_ellipsis()}
                            {caption(format!("Continue editing · {} pages",state.pages.len()))}
                        }
                        Border{Grid.column:2,{icons::icon("arrow",18.0)}}
                    }}).into_element()}
            }
            StackPanel{spacing:8.0,
                {heading("Start a document")}
                WrapPanel{margin:(-6.0,0.0),
                    {card("empty-import","Import files","Photos, gallery images, or an existing PDF.","import",card_width,||command("import"))}
                    {card("empty-camera","Scan a page","Capture paper and correct its perspective.","camera",card_width,||command("camera"))}
                    {card("open-project","Open a project","Continue with every edit and comment intact.","open-project",card_width,||command("open-project"))}
                    {card("home-files","Browse files","Device folders, browser storage, or cloud files.","files",card_width,move ||workspace.update(|w|w.navigate(Destination::Files)))}
                }
            }
            {surface(rsx! {StackPanel{spacing:14.0,
                {heading("Your workspace, your pace")}
                {caption("Guided mode shows the essentials. Advanced mode opens detailed scan and annotation controls.")}
                WrapPanel{
                    {named_button("mode-guided","Guided","auto-prepare",true,guided,||dispatch(json!({"type":"ui-mode","value":"guided"})))}
                    {named_button("mode-advanced","Advanced","adjust",true,!guided,||dispatch(json!({"type":"ui-mode","value":"advanced"})))}
                }
                {caption("1  Add pages    2  Clean up    3  Review    4  Save & share")}
                {rule()}
                {crate::appearance::settings("home-appearance")}
            }},16.0)}
            StackPanel{spacing:8.0,
                {heading("Explore Pdf Studio")}
                WrapPanel{
                    {named_button("sample","Try a sample scan","sample",!state.busy,false,||command("sample"))}
                    {named_button("empty-blank","Add a blank page","add-blank",!state.busy,false,||command("add-blank"))}
                    {named_button("home-all-tools","See all tools","tools",true,false,move ||workspace.update(|w|w.navigate(Destination::Tools)))}
                }
                {caption("Drop files into the workspace or paste an image to begin. Original images and reversible edits remain together in your project.")}
            }
        }
    }}
}
