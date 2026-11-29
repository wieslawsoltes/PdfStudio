//! A document launcher with compact actions and genuine saved-project entries.

use crate::{command, design, dispatch, icons, state::UiSnapshot, widgets::*, workspace::*};
use ferroui_base::layout::{HorizontalAlignment, VerticalAlignment};
use ferroui_base::media::{FontWeight, TextTrimming, TextWrapping};
use ferroui_controls::primitives::ScrollBarVisibility;
use ferroui_view::prelude::*;
use serde_json::json;

fn start_action(
    name: &'static str,
    title: &'static str,
    icon: &'static str,
    enabled: bool,
    primary: bool,
    kind: &'static str,
) -> Element {
    button()
        .name(name)
        .automation_properties_name(Some(title.into()))
        .class(if primary { "accent" } else { "" })
        .min_height(60.0)
        .padding((12.0, 10.0))
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .vertical_alignment(VerticalAlignment::Stretch)
        .horizontal_content_alignment(HorizontalAlignment::Stretch)
        .is_enabled(enabled)
        .on_click(move |_| command(kind))
        .child(rsx! {Grid{column_definitions:"22,*",column_spacing:10.0,
            Border{vertical_alignment:VerticalAlignment::Center,{icons::icon(icon,22.0)}}
            TextBlock{Grid.column:1,text:title,font_size:design::SECTION_TITLE_SIZE,
                font_weight:FontWeight::SemiBold,text_wrapping:TextWrapping::Wrap,
                vertical_alignment:VerticalAlignment::Center}
        }})
        .into_element()
}

fn current_document(
    state: &UiSnapshot,
    layout: AdaptiveLayout,
    workspace: Signal<Workspace>,
) -> Element {
    if state.pages.is_empty() {
        return Element::Empty;
    }
    rsx! {StackPanel{name:"home-current-document",spacing:8.0,
        {icon_heading("Continue editing","document")}
        {button().name("resume-document").min_height(72.0).padding(12.0)
            .automation_properties_name(Some(format!("Continue editing {}",state.title)))
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .horizontal_content_alignment(HorizontalAlignment::Stretch)
            .on_click(move |_|workspace.update(|w|w.show_document(layout.temporary_panes())))
            .child(rsx! {Grid{column_definitions:"24,*,18",column_spacing:12.0,
                Border{vertical_alignment:VerticalAlignment::Center,{icons::icon("document",24.0)}}
                StackPanel{Grid.column:1,spacing:4.0,vertical_alignment:VerticalAlignment::Center,
                    TextBlock{text:state.title.clone(),font_size:design::BODY_SIZE,font_weight:FontWeight::SemiBold,
                        text_trimming:<dyn TextTrimming>::character_ellipsis()}
                    {caption(format!("{} {}",state.pages.len(),if state.pages.len()==1{"page"}else{"pages"}))}
                }
                Border{Grid.column:2,vertical_alignment:VerticalAlignment::Center,{icons::icon("forward",16.0)}}
            }}).into_element()}
    }}
}

fn saved_projects(state: &UiSnapshot, workspace: Signal<Workspace>) -> Element {
    let local = state.storage.active_provider == "workspace";
    // The snapshot exposes the current provider/folder listing, not a global
    // recent-document database. Never relabel a cloud listing as local history.
    let mut projects = state
        .storage
        .items
        .iter()
        .filter(|item| {
            local
                && item.provider_id == "workspace"
                && item.kind == "file"
                && item.name.to_lowercase().ends_with(".pdfstudio")
        })
        .collect::<Vec<_>>();
    projects.sort_by(|a, b| {
        b.modified_time
            .cmp(&a.modified_time)
            .then_with(|| a.name.cmp(&b.name))
    });
    let available = !state.busy && !state.storage.busy && !state.camera_open;
    let can_open = available
        && state.storage.providers.iter().any(|provider| {
            provider.id == "workspace" && provider.connected && provider.capabilities.read
        });
    let rows = projects
        .iter()
        .take(4)
        .map(|item| {
            let id = item.id.clone();
            let date = item
                .modified_time
                .as_deref()
                .unwrap_or_default()
                .split('T')
                .next()
                .unwrap_or_default();
            button()
                .name(format!("home-project-{}", item.id))
                .key(item.id.clone())
                .automation_properties_name(Some(format!("Open project {}", item.name)))
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .horizontal_content_alignment(HorizontalAlignment::Stretch)
                .min_height(64.0)
                .padding(12.0)
                .is_enabled(can_open)
                .on_click(move |_| dispatch(json!({"type":"storage-open","id":id})))
                .child(rsx! {Grid{column_definitions:"22,*,16",column_spacing:10.0,
                    Border{vertical_alignment:VerticalAlignment::Center,{icons::icon("document",20.0)}}
                    StackPanel{Grid.column:1,spacing:4.0,vertical_alignment:VerticalAlignment::Center,
                        TextBlock{text:item.name.clone(),font_size:design::BODY_SIZE,
                            text_trimming:<dyn TextTrimming>::character_ellipsis()}
                        {caption(if date.is_empty(){"Saved project".into()}else{format!("Updated {date}")})}
                    }
                    Border{Grid.column:2,vertical_alignment:VerticalAlignment::Center,{icons::icon("forward",14.0)}}
                }})
                .into_element()
        })
        .collect::<Vec<_>>();
    let description = if local && !state.storage.folder.name.is_empty() {
        if state.storage.folder.name == "Browser workspace" {
            "Browser workspace".to_string()
        } else {
            format!("Browser workspace · {}", state.storage.folder.name)
        }
    } else {
        "Editable projects saved in this browser.".to_string()
    };
    surface(
        rsx! {StackPanel{name:"home-saved-projects",spacing:design::ITEM_GAP,
            StackPanel{spacing:4.0,
                {icon_heading("Saved projects","files")}
                {caption(description)}
            }
            {if rows.is_empty(){caption(if local&&state.storage.busy{"Loading saved projects…"}
                else{"Browse your saved projects, or save your current document from Files."})}
                else{stack_panel().spacing(8.0).children(rows).into_element()}}
            {panel_button("home-saved-files","Browse saved projects","files",available,false,move ||{
                workspace.update(|w|w.navigate(Destination::Files));
                if !local{dispatch(json!({"type":"storage-select-provider","value":"workspace"}));}
            })}
        }},
        16.0,
    )
}

pub fn view(state: &UiSnapshot, layout: AdaptiveLayout, workspace: Signal<Workspace>) -> Element {
    let available_width = (layout.width - layout.navigation_width).max(1.0);
    let gutter = design::page_gutter(available_width);
    let content = design::page_content_width(available_width);
    let wide = content >= 820.0;
    let has_document = !state.pages.is_empty();
    let available = !state.busy && !state.camera_open;
    let start = rsx! {StackPanel{name:"home-start",spacing:16.0,
        {current_document(state,layout,workspace)}
        StackPanel{spacing:8.0,
            {action_grid([
                start_action("empty-import",if has_document{"Add files"}else{"Open files"},"open-project",available,true,"import"),
                start_action("empty-camera","Scan page","camera",available,false,"camera"),
            ],2)}
            {caption(if has_document{"PDFs, images and scans are added to your current document."}
                else{"Open PDFs and images, or use your camera."})}
        }
        StackPanel{spacing:8.0,
            {heading("Quick actions")}
            {action_grid([
                panel_button("open-project","Open project","open-project",available,false,||command("open-project")),
                panel_button("home-files","Browse files","files",true,false,
                    move ||workspace.update(|w|w.navigate(Destination::Files))),
                panel_button("empty-blank",if has_document{"Add blank page"}else{"Blank page"},"add-blank",available,false,||command("add-blank")),
                panel_button("sample","Sample scan","sample",available,false,||command("sample")),
            ],2)}
            Border{is_visible:has_document,
                {panel_button("home-new-document","New document","new-document",available,false,||command("new-document"))}}
        }
        {caption("Drop files here or paste an image to add pages.")}
    }};
    let saved = saved_projects(state, workspace);
    let body = if wide {
        rsx! {Grid{name:"home-columns",column_definitions:"3*,2*",column_spacing:24.0,
            Border{{start}}
            Border{Grid.column:1,vertical_alignment:VerticalAlignment::Top,{saved}}
        }}
    } else {
        stack_panel()
            .spacing(20.0)
            .children([start, saved])
            .into_element()
    };
    rsx! {ScrollViewer{name:"home-scroll",
        horizontal_scroll_bar_visibility:ScrollBarVisibility::Disabled,
        vertical_scroll_bar_visibility:ScrollBarVisibility::Auto,
        StackPanel{spacing:20.0,margin:gutter,max_width:design::PAGE_MAX_WIDTH,
            StackPanel{spacing:4.0,
                TextBlock{text:"Your documents",font_size:if layout.phone{24.0}else{design::PAGE_TITLE_SIZE},
                    font_weight:FontWeight::SemiBold,text_wrapping:TextWrapping::Wrap}
                {caption("Open, scan or continue editing.")}
            }
            {body}
            {action_grid([
                panel_button("home-all-tools","All tools","tools",true,false,
                    move ||workspace.update(|w|w.navigate(Destination::Tools))),
                panel_button("home-settings","Settings","settings",true,false,
                    move ||workspace.update(|w|w.navigate(Destination::Settings))),
            ],2)}
        }
    }}
}
