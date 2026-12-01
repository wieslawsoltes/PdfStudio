//! Browser-managed projects: metadata browsing and contextual document actions.

use crate::{design, dispatch, icons, state::UiSnapshot, widgets::*};
use ferroui_base::layout::{HorizontalAlignment, VerticalAlignment};
use ferroui_base::media::{TextTrimming, TextWrapping};
use ferroui_controls::primitives::ScrollBarVisibility;
use ferroui_controls::TextBox;
use ferroui_view::prelude::*;
use serde_json::json;

#[derive(Clone, Copy)]
pub struct ProjectInputs {
    pub search: Signal<String>,
    pub rename: Signal<String>,
    pub delete_id: Signal<Option<String>>,
}

fn available(state: &UiSnapshot) -> bool {
    state.project_library.available
        && !state.project_library.busy
        && !state.busy
        && !state.camera_open
}

fn controls(state: &UiSnapshot, inputs: ProjectInputs) -> Element {
    let library = &state.project_library;
    let enabled = available(state);
    let can_create = !library.busy && !state.busy && !state.camera_open;
    rsx! {StackPanel{name:"projects-controls",spacing:design::ITEM_GAP,
        {section_header("Your projects","Documents are saved automatically in this browser, with editable pages and annotations.")}
        {panel_action_rows([
            panel_button("project-new","New project","add",can_create,true,||dispatch(json!({"type":"project-new"}))),
            panel_button("project-import","Import files","open-project",!state.busy&&!state.camera_open,false,||dispatch(json!({"type":"project-import"}))),
        ])}
        {select_field("Show projects","project-filter",&[("recent","Recent"),("all","All projects"),("favorites","Favorites"),("trash","Trash")],&library.view,move |value|{
            if value!=crate::snapshot().project_library.view{
                inputs.delete_id.set(None);
                dispatch(json!({"type":"project-filter","value":value}));
            }
        })}
        Grid{column_definitions:"*,44",column_spacing:8.0,
            {text_box().name("project-query").automation_properties_name(Some("Search projects".into()))
                .placeholder_text("Search projects").text(inputs.search.get()).min_width(0.0).min_height(design::CONTROL_MIN)
                .on_changed(TextBox::text_property(),move |value|inputs.search.set_if_changed(value.clone().unwrap_or_default())).into_element()}
            Border{Grid.column:1,
                {compact_button("project-search","Search projects","search",enabled,false,
                    move ||dispatch(json!({"type":"project-search","value":inputs.search.get()})))}
            }
        }
        Border{is_visible:library.error.is_some()||library.busy,
            {caption(library.error.clone().unwrap_or_else(||library.status.clone()))}
        }
        Border{is_visible:library.error.is_some()&&!state.pages.is_empty(),
            {panel_action_rows([
                panel_button("project-save-copy","Save current copy","duplicate",enabled,false,
                    ||dispatch(json!({"type":"project-save-copy"}))),
                panel_button("project-export-recovery","Export project","save-project",!state.busy&&!library.busy&&!state.camera_open,false,
                    ||dispatch(json!({"type":"save-project"}))),
            ])}
        }
        ProgressBar{is_visible:library.busy,is_indeterminate:true}
    }}
}

fn details(state: &UiSnapshot, inputs: ProjectInputs) -> Element {
    let library = &state.project_library;
    let Some(item) = library
        .items
        .iter()
        .find(|item| Some(&item.id) == library.selected_id.as_ref())
    else {
        return surface(
            rsx! {StackPanel{spacing:8.0,
                {icon_heading("Project details","document")}
                {caption("Select a project to open, rename or organize it.")}
            }},
            16.0,
        );
    };
    let enabled = available(state);
    let trashed = item.trashed_at.is_some();
    let deleting = inputs.delete_id.get().as_deref() == Some(item.id.as_str());
    let open = item.id.clone();
    let duplicate = item.id.clone();
    let favorite = item.id.clone();
    let trash = item.id.clone();
    let restore = item.id.clone();
    let rename = item.id.clone();
    let delete = item.id.clone();
    let confirm = item.id.clone();
    let starred = item.favorite;
    let actions = if trashed {
        panel_action_rows([
            panel_button(
                "project-restore",
                "Restore",
                "restore",
                enabled,
                true,
                move || {
                    dispatch(json!({"type":"project-restore","id":restore}));
                },
            ),
            panel_button(
                "project-delete-request",
                "Delete…",
                "delete",
                enabled,
                false,
                move || {
                    inputs.delete_id.set(Some(delete.clone()));
                },
            ),
        ])
    } else {
        stack_panel()
            .spacing(8.0)
            .children([
                panel_button(
                    "project-open",
                    "Open project",
                    "open-project",
                    enabled,
                    true,
                    move || {
                        dispatch(json!({"type":"project-open","id":open}));
                    },
                ),
                panel_action_rows([
                    panel_button(
                        "project-favorite",
                        if starred { "Unfavorite" } else { "Favorite" },
                        "favorite",
                        enabled,
                        false,
                        move || {
                            dispatch(
                                json!({"type":"project-favorite","id":favorite,"value":!starred}),
                            );
                        },
                    ),
                    panel_button(
                        "project-duplicate",
                        "Duplicate",
                        "duplicate",
                        enabled,
                        false,
                        move || {
                            dispatch(json!({"type":"project-duplicate","id":duplicate}));
                        },
                    ),
                ]),
                panel_button(
                    "project-trash",
                    "Move to Trash",
                    "delete",
                    enabled,
                    false,
                    move || {
                        dispatch(json!({"type":"project-trash","id":trash}));
                    },
                ),
            ])
            .into_element()
    };
    surface(
        rsx! {StackPanel{name:"project-details",spacing:design::ITEM_GAP,
            {icon_heading("Selected project","document")}
            TextBlock{text:item.title.clone(),text_wrapping:TextWrapping::Wrap,max_lines:3,
                text_trimming:<dyn TextTrimming>::character_ellipsis()}
            {caption(format!("{} {}",item.page_count,if item.page_count==1{"page"}else{"pages"}))}
            {actions}
            Expander{name:"project-rename-options",AutomationProperties.name:Some("Rename project".into()),header:expander_heading("Rename project","rename"),is_expanded:false,is_visible:!trashed,
                horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                StackPanel{spacing:10.0,margin:(0.0,12.0),
                    {field("Project name","project-rename-name",inputs.rename.get(),move |value|inputs.rename.set_if_changed(value.to_string()))}
                    {panel_button("project-rename","Rename","rename",enabled&&!inputs.rename.get().trim().is_empty(),false,
                        move ||dispatch(json!({"type":"project-rename","id":rename,"title":inputs.rename.get().trim()})))}
                }
            }
            StackPanel{spacing:10.0,is_visible:trashed&&deleting,
                {rule()}
                {heading("Delete this project permanently?")}
                {caption("The project will be removed from this browser. Exported copies are kept.")}
                {panel_action_rows([
                    panel_button("project-delete-confirm","Delete project","delete",enabled,false,move ||{
                        dispatch(json!({"type":"project-delete","id":confirm}));inputs.delete_id.set(None);
                    }),
                    panel_button("project-delete-cancel","Keep project","close",true,false,move ||inputs.delete_id.set(None)),
                ])}
            }
        }},
        16.0,
    )
}

fn rows(state: &UiSnapshot, inputs: ProjectInputs, compact: bool) -> Element {
    let library = &state.project_library;
    let enabled = available(state);
    let mut rows = Vec::new();
    for item in &library.items {
        let selected = library.selected_id.as_deref() == Some(&item.id);
        let id = item.id.clone();
        let title = item.title.clone();
        let date = item.modified_at.split('T').next().unwrap_or_default();
        rows.push(button().name(format!("project-item-{}",item.id)).key(item.id.clone())
            .automation_properties_name(Some(format!("Project {}",item.title)))
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .horizontal_content_alignment(HorizontalAlignment::Stretch)
            .class(if selected{"accent"}else{""}).min_height(68.0).padding((12.0,10.0)).is_enabled(enabled)
            .on_click(move |_|{
                inputs.rename.set(title.clone());inputs.delete_id.set(None);
                dispatch(json!({"type":"project-select","id":id}));
            })
            .child(rsx! {Grid{column_definitions:"24,*,18",column_spacing:10.0,
                Border{vertical_alignment:VerticalAlignment::Center,{icons::icon("document",20.0)}}
                StackPanel{Grid.column:1,spacing:4.0,
                    TextBlock{text:item.title.clone(),font_size:design::BODY_SIZE,text_wrapping:TextWrapping::Wrap,
                        max_lines:2,text_trimming:<dyn TextTrimming>::character_ellipsis()}
                    {selection_caption(format!("{} {}{}{}",item.page_count,if item.page_count==1{"page"}else{"pages"},if date.is_empty(){""}else{" · "},date),selected)}
                }
                Border{Grid.column:2,is_visible:item.favorite,vertical_alignment:VerticalAlignment::Center,
                    {icons::icon("favorite",16.0)}}
            }}).into_element());
        if compact && selected {
            rows.push(
                border()
                    .key(format!("project-details-{}", item.id))
                    .child(details(state, inputs))
                    .into_element(),
            );
        }
    }
    rsx! {StackPanel{name:"projects-list",spacing:8.0,
        Border{is_visible:rows.is_empty(),
            {caption(if !library.available{"Browser projects are unavailable. You can still open files and use storage locations."}
                else if !library.query.is_empty(){"No projects match your search."}
                else if library.view=="trash"{"Trash is empty."}
                else if library.view=="favorites"{"Favorite projects to keep them close at hand."}
                else{"Create a project or open a document to get started."})}
        }
        {rows}
        Border{is_visible:library.can_load_more,
            {panel_button("project-more","Show more projects","down",enabled,false,
                ||dispatch(json!({"type":"project-more"})))}
        }
    }}
}

fn storage_details(state: &UiSnapshot) -> Element {
    let library = &state.project_library;
    let amount = match (library.usage, library.quota) {
        (Some(usage), Some(quota)) => format!(
            "{:.1} MB used of {:.0} MB available to this site",
            usage as f64 / 1_048_576.0,
            quota as f64 / 1_048_576.0
        ),
        (Some(usage), None) => format!("{:.1} MB used by this site", usage as f64 / 1_048_576.0),
        _ => "Projects and original files are stored on this device.".into(),
    };
    rsx! {Expander{name:"project-storage-details",AutomationProperties.name:Some("Browser storage".into()),header:expander_heading("Browser storage","files"),is_expanded:false,
        horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
        StackPanel{spacing:10.0,margin:(0.0,12.0),
            {caption(amount)}
            {caption(if library.persisted{"Persistent storage is enabled."}else{"Ask your browser to retain project data when storage is low."})}
            Border{is_visible:!library.persisted,
                {panel_button("project-persist","Keep on this device","shield",available(state),false,
                    ||dispatch(json!({"type":"project-persist"})))}
            }
            Border{name:"project-storage-status",is_visible:!library.busy&&!library.status.is_empty(),
                {caption(library.status.clone())}}
            {caption("Save a project file from Locations whenever you need a portable copy.")}
        }
    }}
}

pub fn panel(state: &UiSnapshot, inputs: ProjectInputs, split: bool) -> Element {
    if split {
        return rsx! {Grid{name:"projects-columns",column_definitions:"*,320",column_spacing:design::SECTION_GAP,
            ScrollViewer{name:"projects-scroll",horizontal_scroll_bar_visibility:ScrollBarVisibility::Disabled,vertical_scroll_bar_visibility:ScrollBarVisibility::Auto,
                StackPanel{spacing:design::SECTION_GAP,
                    {controls(state,inputs)}
                    {rows(state,inputs,false)}
                }
            }
            ScrollViewer{name:"projects-details-scroll",Grid.column:1,horizontal_scroll_bar_visibility:ScrollBarVisibility::Disabled,vertical_scroll_bar_visibility:ScrollBarVisibility::Auto,
                StackPanel{spacing:design::SECTION_GAP,
                    {details(state,inputs)}
                    {storage_details(state)}
                }
            }
        }};
    }
    rsx! {ScrollViewer{name:"projects-scroll",horizontal_scroll_bar_visibility:ScrollBarVisibility::Disabled,vertical_scroll_bar_visibility:ScrollBarVisibility::Auto,
        StackPanel{spacing:design::SECTION_GAP,
            {controls(state,inputs)}
            {rows(state,inputs,true)}
            {storage_details(state)}
        }
    }}
}
