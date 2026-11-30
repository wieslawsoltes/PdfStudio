//! Provider-neutral Files workspace with independent browsing and document context.
//! Provider capabilities govern actions; credentials and file bytes stay in the host.

use crate::{
    design, dispatch, icons, projects,
    state::{StorageItem, StorageProvider, UiSnapshot},
    widgets::*,
};
use ferroui_base::layout::{HorizontalAlignment, VerticalAlignment};
use ferroui_base::media::{TextTrimming, TextWrapping};
use ferroui_controls::primitives::{ScrollBarVisibility, SelectingItemsControl, ToggleButton};
use ferroui_controls::TextBox;
use ferroui_view::prelude::*;
use serde_json::json;

#[derive(Clone, Copy)]
pub struct FileInputs {
    pub search: Signal<String>,
    pub name: Signal<String>,
    pub folder: Signal<String>,
    pub rename: Signal<String>,
    pub client_id: Signal<String>,
    pub tenant: Signal<String>,
    pub delete_id: Signal<Option<String>>,
    pub move_id: Signal<Option<String>>,
    pub copy: Signal<bool>,
    pub replace_id: Signal<Option<String>>,
    pub show_projects: Signal<bool>,
    pub project: projects::ProjectInputs,
}

struct Context<'a> {
    state: &'a UiSnapshot,
    provider: Option<&'a StorageProvider>,
    available: bool,
    connected: bool,
    picker: bool,
    can_list: bool,
    can_write: bool,
}

impl<'a> Context<'a> {
    fn new(state: &'a UiSnapshot) -> Self {
        let provider = state
            .storage
            .providers
            .iter()
            .find(|p| p.id == state.storage.active_provider);
        let available = !state.storage.busy && !state.busy;
        let connected = provider.is_some_and(|p| p.connected);
        let picker = provider.is_some_and(|p| p.mode == "picker");
        Self {
            state,
            provider,
            available,
            connected,
            picker,
            can_list: connected && provider.is_some_and(|p| p.capabilities.list),
            can_write: available
                && state.storage.view != "trash"
                && (connected || picker)
                && provider.is_some_and(|p| p.capabilities.write),
        }
    }

    fn picked(&self) -> Option<&'a StorageItem> {
        self.state
            .storage
            .items
            .iter()
            .find(|item| Some(&item.id) == self.state.storage.selected_id.as_ref())
    }
}

fn bytes(size: Option<u64>) -> String {
    match size {
        Some(n) if n >= 1_048_576 => format!("{:.1} MB", n as f64 / 1_048_576.0),
        Some(n) if n >= 1024 => format!("{:.0} KB", n as f64 / 1024.0),
        Some(n) => format!("{n} bytes"),
        None => String::new(),
    }
}

fn location(context: &Context<'_>, inputs: FileInputs) -> Element {
    let storage = &context.state.storage;
    // Mount only after items exist. The retained selector may otherwise coerce
    // index 0 to -1 before its native children arrive.
    let picker = if storage.providers.is_empty() {
        Element::Empty
    } else {
        combo_box()
            .name("storage-provider")
            .automation_properties_name(Some("Storage location".into()))
            .min_height(design::CONTROL_MIN)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_enabled(context.available)
            .selected_index(
                storage
                    .providers
                    .iter()
                    .position(|p| p.id == storage.active_provider)
                    .map_or(-1, |index| index as i32),
            )
            .on_changed(SelectingItemsControl::selected_index_property(), {
                let providers = storage.providers.clone();
                move |index| {
                    if let Some(provider) = providers
                        .get(*index as usize)
                        .filter(|p| p.id != crate::snapshot().storage.active_provider)
                    {
                        inputs.delete_id.set(None);
                        inputs.replace_id.set(None);
                        inputs.move_id.set(None);
                        inputs.search.set(String::new());
                        // Provider settings are distinct drafts. Never show a
                        // previous account registration in a different provider.
                        inputs.client_id.set(provider.client_id.clone());
                        inputs.tenant.set(if provider.tenant.is_empty() {
                            "common".into()
                        } else {
                            provider.tenant.clone()
                        });
                        dispatch(json!({"type":"storage-select-provider","value":provider.id}));
                    }
                }
            })
            .children(
                storage
                    .providers
                    .iter()
                    .map(|p| combo_box_item().child(p.label.clone()).into_element())
                    .collect::<Vec<_>>(),
            )
            .into_element()
    };
    let connection = match context.provider {
        None => caption("Storage locations are starting…"),
        Some(provider) if provider.id == "workspace" => caption("Files and folders saved in this browser. Your editable projects are also available in My projects."),
        Some(provider) => {
            let active = provider.id.clone();
            let cloud = provider.mode == "oauth";
            let directory = provider.mode == "directory";
            let remembered = !provider.remembered_name.is_empty();
            let choose_new = directory && context.connected;
            let switch_account = cloud && context.connected && provider.id != "dropbox";
            let label = match provider.mode.as_str() {
                "directory" if context.connected => "Change folder",
                "directory" if remembered => "Allow folder access",
                "directory" => "Choose folder",
                "picker" if context.connected => "Choose more files",
                "picker" => "Open system Files",
                _ if context.connected && provider.id == "dropbox" => "Reconnect",
                _ if context.connected => "Switch account",
                _ => match provider.id.as_str() {
                    "google-drive" => "Sign in with Google",
                    "onedrive" => "Sign in with Microsoft",
                    "dropbox" => "Sign in with Dropbox",
                    _ => "Sign in",
                },
            };
            let can_connect = context.available && provider.available
                && (!cloud || provider.configured)
                && !matches!(provider.auth_status.as_str(),"loading"|"connecting"|"unavailable");
            let google_preparing = provider.id == "google-drive" && provider.configured
                && matches!(provider.auth_status.as_str(),"loading"|"error");
            rsx! {StackPanel{name:"storage-connection-settings",spacing:design::ITEM_GAP,
                Border{is_visible:!cloud&&!provider.message.is_empty(),{caption(provider.message.clone())}}
                Border{is_visible:directory&&remembered,
                    {caption(format!("Saved folder: {}",provider.remembered_name))}}
                Border{is_visible:cloud&&!provider.configured,
                    {caption("Web sign-in is not available here yet. Use System Files to open documents from your device or connected services.")}}
                Border{is_visible:directory&&!provider.available,
                    {caption("Choose files through your device's Files picker in this browser.")}}
                StackPanel{spacing:8.0,is_visible:google_preparing,
                    {caption(if provider.auth_status=="loading"{"Preparing Google sign-in…"}
                        else{"Google sign-in needs attention. Retry setup, then choose Sign in with Google."})}
                    {panel_button("storage-auth-prepare",if provider.auth_status=="loading"{"Preparing sign-in…"}else{"Retry sign-in setup"},"refresh",
                        context.available&&provider.auth_status!="loading",false,
                        ||dispatch(json!({"type":"storage-auth-prepare","providerId":"google-drive"})))}
                }
                {panel_action_rows([
                    panel_button("storage-connect",label,if cloud{"connect"}else{"files"},can_connect,true,
                        move ||dispatch(json!({"type":"storage-connect","chooseNew":choose_new,"prompt":if switch_account{Some("select_account")}else{None}}))),
                    if context.connected||remembered{panel_button("storage-disconnect",if directory{"Forget folder"}else if cloud{"Disconnect"}else{"Clear selection"},"disconnect",context.available,false,
                        ||dispatch(json!({"type":"storage-disconnect"})))}else{Element::Empty},
                ])}
                Border{is_visible:directory&&remembered&&!context.connected,
                    {panel_button("storage-change-folder","Choose another folder","files",context.available&&provider.available,false,
                        ||dispatch(json!({"type":"storage-connect","chooseNew":true})))}}
                Border{is_visible:cloud||directory&&!provider.available,
                    {panel_button("storage-system-files","Use system Files","files",context.available,false,
                        ||dispatch(json!({"type":"storage-connect","providerId":"icloud"})))}}
                Border{is_visible:cloud,
                    Expander{name:"storage-application-settings",AutomationProperties.name:Some("Application settings".into()),header:expander_heading("Application settings","settings"),is_expanded:false,
                        horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                        StackPanel{spacing:design::ITEM_GAP,margin:(0.0,12.0),
                            Border{is_visible:!provider.message.is_empty(),{caption(provider.message.clone())}}
                            {caption(if provider.configured_by_deployment{"Sign-in is configured by this deployment."}else{"For app owners: configure a registered public application ID for this deployment."})}
                            {field("Public client ID","storage-client-id",inputs.client_id.get(),move |value|inputs.client_id.set_if_changed(value.to_string()))}
                            Border{is_visible:provider.id=="onedrive",{field("Microsoft tenant","storage-tenant",inputs.tenant.get(),move |value|inputs.tenant.set_if_changed(value.to_string()))}}
                            {panel_button("storage-configure","Save settings","settings",context.available&&!inputs.client_id.get().trim().is_empty(),false,move ||{
                                dispatch(json!({"type":"storage-configure","providerId":active,"clientId":inputs.client_id.get().trim(),"tenant":inputs.tenant.get().trim()}));
                            })}
                        }
                    }
                }
            }}
        }
    };
    rsx! {StackPanel{name:"files-location",spacing:design::ITEM_GAP,
        {icon_heading("Storage location","files")}
        {picker}
        {connection}
    }}
}

fn transfer(context: &Context<'_>) -> Element {
    let storage = &context.state.storage;
    rsx! {StackPanel{name:"files-transfer",spacing:8.0,
        is_visible:storage.busy||storage.error.is_some(),
        {caption(storage.error.clone().unwrap_or_else(||storage.status.clone()))}
        ProgressBar{is_visible:storage.busy,minimum:0.0,maximum:100.0,value:storage.progress*100.0,is_indeterminate:storage.progress<=0.0}
        Border{is_visible:storage.busy,
            {panel_button("storage-cancel","Cancel transfer","close",storage.busy,false,||dispatch(json!({"type":"storage-cancel"})))}
        }
    }}
}

fn document(context: &Context<'_>, inputs: FileInputs) -> Element {
    let has_document = !context.state.pages.is_empty();
    surface(
        rsx! {StackPanel{name:"files-current-document",spacing:design::ITEM_GAP,
            {icon_heading("Current document","document")}
            TextBlock{text:if has_document{context.state.title.clone()}else{"No document open".into()},
                text_wrapping:TextWrapping::Wrap,max_lines:2,text_trimming:<dyn TextTrimming>::character_ellipsis()}
            {caption(if has_document{format!("{} {} · save to the selected location",context.state.pages.len(),if context.state.pages.len()==1{"page"}else{"pages"})}
                else{"Open or create a document before saving.".into()})}
            {panel_action_rows([
                panel_button("storage-save-project","Save project","save-project",context.can_write&&has_document,true,
                    move ||dispatch(json!({"type":"storage-save-project","name":inputs.name.get().trim(),"copy":inputs.copy.get()}))),
                panel_button("storage-save-pdf","Save PDF","export",context.can_write&&has_document,false,
                    move ||dispatch(json!({"type":"storage-save-pdf","name":inputs.name.get().trim(),"copy":inputs.copy.get()}))),
            ])}
            {caption("A project keeps editable originals and annotations. A PDF is ready to share.")}
            Expander{name:"storage-save-options",AutomationProperties.name:Some("File name & options".into()),header:expander_heading("File name & options","settings"),is_expanded:false,
                horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                StackPanel{spacing:design::ITEM_GAP,margin:(0.0,12.0),
                    {field("File name (optional)","storage-save-name",inputs.name.get(),move |value|inputs.name.set_if_changed(value.to_string()))}
                    {check_box().name("storage-save-copy").min_height(design::CONTROL_MIN).is_checked(Some(inputs.copy.get()))
                        .on_changed(ToggleButton::is_checked_property(),move |value|inputs.copy.set(value.unwrap_or(false)))
                        .child("Save a copy").into_element()}
                }
            }
        }},
        16.0,
    )
}

fn selection(context: &Context<'_>, inputs: FileInputs, show_empty: bool) -> Element {
    let storage = &context.state.storage;
    if let Some(id) = inputs.move_id.get() {
        let folder = storage.folder.id.clone();
        return surface(
            rsx! {StackPanel{name:"files-selection",spacing:design::ITEM_GAP,
                {section_header("Move file","Browse to the destination folder, then move the selected file here.")}
                {caption(format!("Destination: {}",storage.folder.name))}
                {panel_action_rows([
                    panel_button("storage-move-here","Move here","move",context.available,true,move ||{
                        dispatch(json!({"type":"storage-move","id":id,"parentId":folder}));inputs.move_id.set(None);
                    }),
                    panel_button("storage-move-cancel","Cancel move","close",true,false,move ||inputs.move_id.set(None)),
                ])}
            }},
            16.0,
        );
    }
    let Some(item) = context.picked() else {
        return if show_empty {
            surface(
                rsx! {StackPanel{name:"files-selection",spacing:8.0,
                    {icon_heading("Selected file","document")}
                    {caption("Select a file to open it or manage its name and location.")}
                }},
                16.0,
            )
        } else {
            Element::Empty
        };
    };
    let workspace = storage.active_provider == "workspace";
    if workspace && storage.view == "trash" {
        let restore = item.id.clone();
        let delete = item.id.clone();
        let confirm = item.id.clone();
        let deleting = inputs.delete_id.get().as_deref() == Some(item.id.as_str());
        return surface(
            rsx! {StackPanel{name:"files-selection",spacing:design::ITEM_GAP,
                {icon_heading("Trashed file","delete")}
                TextBlock{text:item.name.clone(),text_wrapping:TextWrapping::Wrap,max_lines:3,
                    text_trimming:<dyn TextTrimming>::character_ellipsis()}
                {panel_action_rows([
                    panel_button("storage-restore","Restore","restore",context.available,true,
                        move ||dispatch(json!({"type":"storage-restore","id":restore}))),
                    panel_button("storage-delete-request","Delete…","delete",context.available,false,
                        move ||inputs.delete_id.set(Some(delete.clone()))),
                ])}
                StackPanel{is_visible:deleting,spacing:10.0,
                    {heading("Delete permanently?")}
                    {caption("The selected file and any files inside it will be removed from this browser.")}
                    {panel_action_rows([
                        panel_button("storage-delete-confirm","Delete file","delete",context.available,false,move ||{
                            dispatch(json!({"type":"storage-purge","id":confirm}));inputs.delete_id.set(None);
                        }),
                        panel_button("storage-delete-cancel","Keep file","close",true,false,move ||inputs.delete_id.set(None)),
                    ])}
                }
            }},
            16.0,
        );
    }
    let open = item.id.clone();
    let move_id = item.id.clone();
    let rename_id = item.id.clone();
    let delete_id = item.id.clone();
    let replace_id = item.id.clone();
    let deleting = inputs.delete_id.get().as_deref() == Some(item.id.as_str());
    let replacing = inputs.replace_id.get().as_deref() == Some(item.id.as_str());
    let delete_confirm = item.id.clone();
    let replace_confirm = item.id.clone();
    let replace_name = item.name.clone();
    let favorite_id = item.id.clone();
    let favorite = item.favorite;
    let project = item.name.to_lowercase().ends_with(".pdfstudio");
    surface(
        rsx! {StackPanel{name:"files-selection",spacing:design::ITEM_GAP,
            {icon_heading("Selected file","document")}
            TextBlock{text:item.name.clone(),text_wrapping:TextWrapping::Wrap,max_lines:3,text_trimming:<dyn TextTrimming>::character_ellipsis()}
            {panel_button("storage-open-selected",if project{"Open project"}else{"Open document"},"open-project",context.available&&context.provider.is_some_and(|p|p.capabilities.read),true,
                move ||dispatch(json!({"type":"storage-open","id":open})))}
            {panel_action_rows([
                if workspace{panel_button("storage-favorite",if favorite{"Unfavorite"}else{"Favorite"},"favorite",context.available,false,
                    move ||dispatch(json!({"type":"storage-favorite","id":favorite_id,"value":!favorite})))}else{Element::Empty},
                panel_button("storage-start-move","Move…","move",context.available&&context.provider.is_some_and(|p|p.capabilities.r#move),false,
                    move ||{inputs.delete_id.set(None);inputs.replace_id.set(None);inputs.move_id.set(Some(move_id.clone()));}),
                panel_button("storage-delete-request",if workspace{"Move to Trash…"}else{"Delete…"},"delete",context.available&&context.provider.is_some_and(|p|p.capabilities.delete),false,
                    move ||{inputs.replace_id.set(None);inputs.delete_id.set(Some(delete_id.clone()));}),
                panel_button("storage-replace-request","Replace file…","save-project",context.can_write&&!context.state.pages.is_empty()&&(item.name.to_lowercase().ends_with(".pdf")||project),false,
                    move ||{inputs.delete_id.set(None);inputs.replace_id.set(Some(replace_id.clone()));}),
            ])}
            Expander{name:"storage-rename-options",AutomationProperties.name:Some("Rename file".into()),header:expander_heading("Rename file","rename"),is_expanded:false,
                horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                is_enabled:context.available&&context.provider.is_some_and(|p|p.capabilities.rename),
                StackPanel{spacing:10.0,margin:(0.0,12.0),
                    {field("New name","storage-rename-name",inputs.rename.get(),move |value|inputs.rename.set_if_changed(value.to_string()))}
                    {panel_button("storage-rename","Rename","rename",context.available&&!inputs.rename.get().trim().is_empty(),false,
                        move ||dispatch(json!({"type":"storage-rename","id":rename_id,"name":inputs.rename.get().trim()})))}
                }
            }
            StackPanel{is_visible:deleting,spacing:10.0,
                {rule()}
                {heading(if workspace{"Move this file to Trash?"}else{"Delete this file?"})}
                {caption(if workspace{"You can restore it later from Trash."}else{"The selected file will be removed from this storage location."})}
                {panel_action_rows([
                    panel_button("storage-delete-confirm",if workspace{"Move to Trash"}else{"Delete file"},"delete",context.available,false,move ||{
                        dispatch(json!({"type":if workspace{"storage-trash"}else{"storage-delete"},"id":delete_confirm}));inputs.delete_id.set(None);
                    }),
                    panel_button("storage-delete-cancel","Keep file","close",true,false,move ||inputs.delete_id.set(None)),
                ])}
            }
            StackPanel{is_visible:replacing,spacing:10.0,
                {rule()}
                {heading("Replace this file?")}
                {caption("Replace the selected stored file with the current document. Save a copy to keep both versions.")}
                {panel_action_rows([
                    panel_button("storage-replace-confirm","Replace file","save-project",context.can_write&&!context.state.pages.is_empty(),false,move ||{
                        dispatch(json!({"type":if project{"storage-save-project"}else{"storage-save-pdf"},"existingId":replace_confirm,"name":replace_name,"replace":true,"copy":false}));inputs.replace_id.set(None);
                    }),
                    panel_button("storage-replace-cancel","Keep existing file","close",true,false,move ||inputs.replace_id.set(None)),
                ])}
            }
        }},
        16.0,
    )
}

fn browse(context: &Context<'_>, inputs: FileInputs, compact: bool) -> Element {
    let storage = &context.state.storage;
    if !context.can_list && !(context.picker && context.connected) {
        return surface(
            rsx! {StackPanel{spacing:8.0,
                {heading("Your files will appear here")}
                {caption("Choose a storage location and connect it to browse documents.")}
            }},
            16.0,
        );
    }
    let moving = inputs.move_id.get();
    let trash = storage.view == "trash";
    let crumbs = storage
        .breadcrumbs
        .iter()
        .map(|folder| {
            let id = folder.id.clone();
            button()
                .name(format!("storage-folder-{id}"))
                .automation_properties_name(Some(format!("Open folder {}", folder.name)))
                .min_height(design::CONTROL_MIN)
                .max_width(if compact { 240.0 } else { 320.0 })
                .is_enabled(context.available)
                .on_click(move |_| dispatch(json!({"type":"storage-open","id":id})))
                .horizontal_content_alignment(HorizontalAlignment::Stretch)
                .child(rsx! {Grid{column_definitions:"18,*",column_spacing:8.0,
                    Border{vertical_alignment:VerticalAlignment::Center,{icons::icon("files",18.0)}}
                    TextBlock{Grid.column:1,text:folder.name.clone(),font_size:design::BODY_SIZE,
                        vertical_alignment:VerticalAlignment::Center,text_trimming:<dyn TextTrimming>::character_ellipsis()}
                }})
                .into_element()
        })
        .collect::<Vec<_>>();
    let mut rows=storage.items.iter().map(|item| {
        let id=item.id.clone();let name=item.name.clone();let folder=item.kind=="folder";
        let selected=storage.selected_id.as_deref()==Some(&item.id);
        button().name(format!("storage-item-{}",item.id)).key(item.id.clone())
            .automation_properties_name(Some(format!("{} {}",if folder{"Folder"}else{"File"},item.name)))
            .horizontal_alignment(HorizontalAlignment::Stretch).class(if selected{"accent"}else{""})
            .horizontal_content_alignment(HorizontalAlignment::Stretch).min_height(68.0)
            .padding((12.0,10.0)).is_enabled(context.available&&(moving.is_none()||folder))
            .on_click(move |_|{
                inputs.rename.set(name.clone());inputs.delete_id.set(None);inputs.replace_id.set(None);
                dispatch(if folder&&!trash{json!({"type":"storage-open","id":id})}else{json!({"type":"storage-select","id":id})});
            })
            .child(rsx! {Grid{column_definitions:"24,*,Auto",column_spacing:10.0,
                Border{vertical_alignment:VerticalAlignment::Center,{icons::icon(if folder{"files"}else{"document"},20.0)}}
                StackPanel{Grid.column:1,spacing:4.0,
                    TextBlock{text:item.name.clone(),font_size:design::BODY_SIZE,text_wrapping:TextWrapping::Wrap,max_lines:2,
                        text_trimming:<dyn TextTrimming>::character_ellipsis()}
                    {selection_caption({let date=item.modified_time.as_deref().unwrap_or("").split('T').next().unwrap_or("");
                        if compact{format!("{}{}{}",date,if date.is_empty(){""}else{" · "},if folder{"Folder".into()}else{bytes(item.size)})}else{date.into()}},selected)}
                }
                TextBlock{Grid.column:2,is_visible:!compact,text:if folder{"Folder".into()}else{bytes(item.size)},font_size:12.0,vertical_alignment:VerticalAlignment::Center}
            }}).into_element()
    }).collect::<Vec<_>>();
    // Narrow mode keeps file commands next to the selected row. Wide mode has
    // an independently scrolling details column, so no action moves offscreen
    // simply because the current directory contains many files.
    if compact && moving.is_none() {
        if let Some(index) = storage
            .items
            .iter()
            .position(|item| Some(&item.id) == storage.selected_id.as_ref())
        {
            rows.insert(
                index + 1,
                border()
                    .key(format!("storage-actions-{}", storage.items[index].id))
                    .child(selection(context, inputs, false))
                    .into_element(),
            );
        }
    }
    rsx! {StackPanel{name:"files-browser",spacing:design::ITEM_GAP,
        Border{is_visible:storage.active_provider=="workspace",
            {select_field("Browse workspace","storage-view",&[("folder","Folders"),("recent","Recent files"),("favorites","Favorites"),("projects","Project files"),("documents","Documents"),("trash","Trash")],&storage.view,move |value|{
                if value!=crate::snapshot().storage.view{
                    inputs.delete_id.set(None);inputs.replace_id.set(None);inputs.move_id.set(None);
                    dispatch(json!({"type":"storage-view","value":value}));
                }
            })}
        }
        Grid{column_definitions:"*,Auto",column_spacing:8.0,
            {icon_heading(if context.picker{"Chosen files"}else{"Browse files"},"document")}
            Border{Grid.column:1,vertical_alignment:VerticalAlignment::Center,
                {caption(format!("{} {}",storage.items.len(),if storage.items.len()==1{"item"}else{"items"}))}
            }
        }
        Grid{column_definitions:"44,*",column_spacing:8.0,is_visible:context.can_list&&storage.breadcrumbs.len()>1&&(storage.view.is_empty()||storage.view=="folder"),
            {compact_button("storage-up","Parent folder","up",context.available&&storage.breadcrumbs.len()>1,false,||dispatch(json!({"type":"storage-up"})))}
            WrapPanel{Grid.column:1,item_spacing:8.0,line_spacing:8.0,{crumbs}}
        }
        Grid{column_definitions:"*,44,44",column_spacing:8.0,is_visible:context.can_list,
            {text_box().name("storage-query").automation_properties_name(Some("Search files".into()))
                .is_visible(context.provider.is_some_and(|p|p.capabilities.search))
                .placeholder_text("Search files").text(inputs.search.get()).min_width(0.0).min_height(design::CONTROL_MIN)
                .on_changed(TextBox::text_property(),move |value|inputs.search.set_if_changed(value.clone().unwrap_or_default())).into_element()}
            Border{Grid.column:1,is_visible:context.provider.is_some_and(|p|p.capabilities.search),{compact_button("storage-search","Search files","search",context.available,false,
                move ||dispatch(json!({"type":"storage-search","value":inputs.search.get()})))}}
            Border{Grid.column:2,{compact_button("storage-refresh","Refresh files","refresh",context.available,false,
                ||dispatch(json!({"type":"storage-refresh"})))}}
        }
        {if compact&&moving.is_some(){selection(context,inputs,false)}else{Element::Empty}}
        Border{is_visible:storage.items.is_empty(),
            {caption(if context.picker{"No files chosen yet."}else if !storage.query.is_empty(){"No files match your search."}else if trash{"Trash is empty."}else{"No files here yet."})}
        }
        StackPanel{spacing:8.0,{rows}}
        Border{is_visible:context.can_list&&storage.can_load_more,
            {panel_button("storage-more","Load more","down",context.available,false,||dispatch(json!({"type":"storage-more"})))}
        }
        Expander{name:"storage-new-folder",AutomationProperties.name:Some("New folder".into()),header:expander_heading("New folder","files"),is_expanded:false,
            horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
            is_visible:context.can_list&&(storage.view.is_empty()||storage.view=="folder")&&context.provider.is_some_and(|p|p.capabilities.create_folder),is_enabled:context.available,
            StackPanel{spacing:10.0,margin:(0.0,12.0),
                {field("Folder name","storage-new-folder-name",inputs.folder.get(),move |value|inputs.folder.set_if_changed(value.to_string()))}
                {panel_button("storage-create-folder","Create folder","files",!inputs.folder.get().trim().is_empty(),false,move ||{
                    dispatch(json!({"type":"storage-create-folder","name":inputs.folder.get().trim()}));inputs.folder.set(String::new());
                })}
            }
        }
    }}
}

/// The native view selector separates managed projects from provider files.
/// Both destinations retain a single vertical scroll owner on compact screens.
pub fn panel(state: &UiSnapshot, inputs: FileInputs, available_width: f64, phone: bool) -> Element {
    let gutter = design::page_gutter(available_width);
    let content = design::page_content_width(available_width);
    let split = !phone && content >= 900.0;
    let show_projects = inputs.show_projects.get();
    rsx! {Grid{name:"files-page",margin:gutter,max_width:design::PAGE_MAX_WIDTH,
        row_definitions:"Auto,Auto,*",row_spacing:design::SECTION_GAP,
        {page_header("Files","Manage projects and connected storage.")}
        Border{Grid.row:1,
            {panel_action_rows([
                panel_button("files-projects-tab","My projects","document",true,show_projects,
                    move ||inputs.show_projects.set(true)),
                panel_button("files-locations-tab","Locations","files",true,!show_projects,
                    move ||inputs.show_projects.set(false)),
            ])}
        }
        Border{Grid.row:2,
            {if show_projects{projects::panel(state,inputs.project,split)}else{locations(state,inputs,split)}}
        }
    }}
}

fn locations(state: &UiSnapshot, inputs: FileInputs, split: bool) -> Element {
    let context = Context::new(state);
    if split {
        return rsx! {Grid{name:"files-columns",column_definitions:"*,320",column_spacing:design::SECTION_GAP,
            ScrollViewer{name:"files-scroll",horizontal_scroll_bar_visibility:ScrollBarVisibility::Disabled,vertical_scroll_bar_visibility:ScrollBarVisibility::Auto,
                StackPanel{spacing:design::SECTION_GAP,
                    {location(&context,inputs)}
                    {transfer(&context)}
                    {browse(&context,inputs,false)}
                }
            }
            ScrollViewer{name:"files-details-scroll",Grid.column:1,horizontal_scroll_bar_visibility:ScrollBarVisibility::Disabled,vertical_scroll_bar_visibility:ScrollBarVisibility::Auto,
                StackPanel{spacing:design::SECTION_GAP,
                    {document(&context,inputs)}
                    {selection(&context,inputs,true)}
                }
            }
        }};
    }
    rsx! {ScrollViewer{name:"files-scroll",horizontal_scroll_bar_visibility:ScrollBarVisibility::Disabled,vertical_scroll_bar_visibility:ScrollBarVisibility::Auto,
        StackPanel{spacing:design::SECTION_GAP,
            {location(&context,inputs)}
            {transfer(&context)}
            Expander{name:"storage-document-actions",AutomationProperties.name:Some("Save current document".into()),header:expander_heading("Save current document","save"),is_expanded:false,
                horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                {document(&context,inputs)}
            }
            {browse(&context,inputs,true)}
        }
    }}
}
