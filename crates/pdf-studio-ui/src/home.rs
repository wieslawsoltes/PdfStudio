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
        return if state.project_library.current_id.is_empty() && !state.can_undo {
            Element::Empty
        } else {
            rsx! {StackPanel{name:"home-current-document",spacing:8.0,
                {icon_heading("Current project","document")}
                TextBlock{text:state.title.clone(),font_size:design::SECTION_TITLE_SIZE,
                    font_weight:FontWeight::SemiBold,text_wrapping:TextWrapping::Wrap}
                {caption(if state.project_library.available {
                    "Empty project · add files or a blank page"
                } else {
                    "Temporary project · save a project file to keep your work"
                })}
            }}
        };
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
    let library = &state.project_library;
    let available = library.available && !library.busy && !state.busy && !state.camera_open;
    let can_create = !library.busy && !state.busy && !state.camera_open;
    let rows = library.recent_items.iter().filter(|item|item.trashed_at.is_none()).take(4).map(|item| {
        let id=item.id.clone();
        button().name(format!("home-project-{}",item.id)).key(item.id.clone())
            .automation_properties_name(Some(format!("Open project {}",item.title)))
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .horizontal_content_alignment(HorizontalAlignment::Stretch)
            .min_height(64.0).padding(12.0).is_enabled(available)
            .on_click(move |_|dispatch(json!({"type":"project-open","id":id})))
            .child(rsx! {Grid{column_definitions:"22,*,16",column_spacing:10.0,
                Border{vertical_alignment:VerticalAlignment::Center,{icons::icon("document",20.0)}}
                StackPanel{Grid.column:1,spacing:4.0,vertical_alignment:VerticalAlignment::Center,
                    TextBlock{text:item.title.clone(),font_size:design::BODY_SIZE,
                        text_trimming:<dyn TextTrimming>::character_ellipsis()}
                    {caption(format!("{} {}",item.page_count,if item.page_count==1{"page"}else{"pages"}))}
                }
                Border{Grid.column:2,vertical_alignment:VerticalAlignment::Center,
                    {icons::icon(if item.favorite{"favorite"}else{"forward"},14.0)}}
            }}).into_element()
    }).collect::<Vec<_>>();
    surface(
        rsx! {StackPanel{name:"home-saved-projects",spacing:design::ITEM_GAP,
            StackPanel{spacing:4.0,
                {icon_heading("Recent projects","files")}
                {caption("Saved automatically in this browser.")}
            }
            {if rows.is_empty(){caption(if library.busy{"Loading projects…"}
                else if !library.available{"Open files to begin. Browser project storage is not available yet."}
                else{"Create a project or open a document. Your work will appear here."})}
                else{stack_panel().spacing(8.0).children(rows).into_element()}}
            {panel_action_rows([
                panel_button("home-new-project","New project","add",can_create,false,
                    ||dispatch(json!({"type":"project-new"}))),
                panel_button("home-saved-files","All projects","files",!state.busy,false,move ||{
                    workspace.update(|w|w.navigate(Destination::Files));
                    dispatch(json!({"type":"project-filter","value":"all"}));
                }),
            ])}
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
                {panel_button("home-new-document","New project","new-document",available,false,||command("project-new"))}}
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
    // A project switch changes the task shown at the top of Home. In a narrow
    // layout New project and recent-project rows are below the acquisition
    // controls; retaining their old offset hides the newly opened project and
    // makes the action appear to do nothing. Keep scroll within one document,
    // but begin a different document at its current-project/add-pages section.
    rsx! {ScrollViewer{key:state.document_id.clone(),name:"home-scroll",
        horizontal_scroll_bar_visibility:ScrollBarVisibility::Disabled,
        vertical_scroll_bar_visibility:ScrollBarVisibility::Auto,
        StackPanel{spacing:20.0,margin:gutter,max_width:design::PAGE_MAX_WIDTH,
            StackPanel{spacing:4.0,
                TextBlock{text:"Your documents",font_size:if layout.phone{24.0}else{design::PAGE_TITLE_SIZE},
                    font_weight:FontWeight::SemiBold,text_wrapping:TextWrapping::Wrap}
                {caption("Open, scan or continue editing.")}
            }
            {body}
            {surface(rsx! {StackPanel{name:"home-guidance",spacing:design::ITEM_GAP,
                {icon_heading("Finish a task from start to saved document","workflows")}
                {caption("Capture a stack of pages, review scan quality, arrange documents, or follow an editing workflow. Manual tools stay available at every step.")}
                {action_grid([
                    panel_button("home-workflows","Workflows","workflows",true,true,
                        crate::workflows::open),
                    panel_button("home-guides","Guided tasks","guide",true,false,
                        ||dispatch(json!({"type":"guide-library"}))),
                    panel_button("home-help","Help & guides","help",true,false,
                        ||dispatch(json!({"type":"help-library"}))),
                ],2)}
            }},16.0)}
            {action_grid([
                panel_button("home-all-tools","All tools","tools",true,false,
                    move ||workspace.update(|w|w.navigate(Destination::Tools))),
                panel_button("home-settings","Settings","settings",true,false,
                    move ||workspace.update(|w|w.navigate(Destination::Settings))),
            ],2)}
        }
    }}
}
