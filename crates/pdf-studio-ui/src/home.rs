//! A task-oriented start page that shares the application's Fluent composition.

use crate::{command, design, icons, state::UiSnapshot, widgets::*, workspace::*};
use ferroui_base::layout::{HorizontalAlignment, VerticalAlignment};
use ferroui_base::media::{FontWeight, TextTrimming};
use ferroui_controls::primitives::ScrollBarVisibility;
use ferroui_view::prelude::*;

pub fn view(state: &UiSnapshot, layout: AdaptiveLayout, workspace: Signal<Workspace>) -> Element {
    let available_width = (layout.width - layout.navigation_width).max(1.0);
    let gutter = design::page_gutter(available_width);
    let content = design::page_content_width(available_width);
    let columns = if content >= 960.0 {
        4.0
    } else if content >= 540.0 {
        2.0
    } else {
        1.0
    };
    let card_width = (content / columns - 12.0).max(1.0);
    let has_document = !state.pages.is_empty();
    let available = !state.busy && !state.camera_open;

    rsx! {ScrollViewer{name:"home-scroll",
        horizontal_scroll_bar_visibility:ScrollBarVisibility::Disabled,
        vertical_scroll_bar_visibility:ScrollBarVisibility::Auto,
        StackPanel{spacing:design::SECTION_GAP,margin:gutter,max_width:design::PAGE_MAX_WIDTH,
            {page_header("Home","Open a PDF, scan a page, or continue your work.")}
            StackPanel{is_visible:has_document,spacing:design::ITEM_GAP,
                {section_header("Current document","Your pages and reversible edits stay together as you switch tasks.")}
                {button().name("resume-document").min_height(76.0).padding(16.0)
                    .automation_properties_name(Some("Continue current document".into()))
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .horizontal_content_alignment(HorizontalAlignment::Stretch)
                    .on_click(move |_|workspace.update(|w|w.show_document(layout.temporary_panes())))
                    .child(rsx! {Grid{column_definitions:"28,*,24",column_spacing:12.0,
                        Border{vertical_alignment:VerticalAlignment::Center,{icons::icon("document",24.0)}}
                        StackPanel{Grid.column:1,spacing:5.0,
                            TextBlock{text:state.title.clone(),font_size:16.0,font_weight:FontWeight::SemiBold,
                                text_trimming:<dyn TextTrimming>::character_ellipsis()}
                            {caption(format!("Continue editing · {} {}",state.pages.len(),if state.pages.len()==1{"page"}else{"pages"}))}
                        }
                        Border{Grid.column:2,vertical_alignment:VerticalAlignment::Center,{icons::icon("forward",18.0)}}
                    }}).into_element()}
                WrapPanel{{named_button("home-new-document","New document","new-document",available,false,||command("new-document"))}}
            }
            StackPanel{spacing:design::ITEM_GAP,
                {section_header(if has_document{"Add pages or open a project"}else{"Start a document"},
                    if has_document{"PDFs, images and camera scans are added to the current document. Opening a project switches to that project."}
                    else{"Choose where your pages come from. You can edit, review and export them in one workspace."})}
                WrapPanel{margin:(-6.0,0.0),is_enabled:available,
                    {workflow_card("empty-import",if has_document{"Add files"}else{"Open files"},
                        "Open PDF documents and images from your device.","import",card_width,||command("import"))}
                    {workflow_card("empty-camera","Scan with camera",
                        "Capture paper and clean up its perspective.","camera",card_width,||command("camera"))}
                    {workflow_card("open-project","Open project",
                        "Restore saved pages, comments and originals.","open-project",card_width,||command("open-project"))}
                    {workflow_card("home-files","Browse files",
                        "Open browser, device or connected storage.","files",card_width,
                        move ||workspace.update(|w|w.navigate(Destination::Files)))}
                }
                {action_row([
                    named_button("empty-blank","Add blank page","add-blank",available,false,||command("add-blank")),
                    named_button("sample","Try sample scan","sample",available,false,||command("sample")),
                ])}
            }
            {surface(rsx! {StackPanel{spacing:design::ITEM_GAP,
                {section_header("Find your next task","Edit text, annotate, organize pages, fill forms, or prepare an agreement.")}
                {action_row([
                    named_button("home-all-tools","Browse all tools","tools",true,false,
                        move ||workspace.update(|w|w.navigate(Destination::Tools))),
                    named_button("home-settings","Workspace settings","settings",true,false,
                        move ||workspace.update(|w|w.navigate(Destination::Settings))),
                ])}
                {caption("You can also drop files into the workspace or paste an image. Save a project to keep editable originals; export a PDF to share your document.")}
            }},16.0)}
        }
    }}
}
