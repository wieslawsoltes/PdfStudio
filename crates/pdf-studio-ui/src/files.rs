//! Provider-neutral file browser. Capabilities and connection state are supplied
//! by the reusable storage layer; credentials and file bytes never enter this view.

use crate::{dispatch, icons, state::UiSnapshot, widgets::*};
use ferroui_base::layout::HorizontalAlignment;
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
}

fn bytes(size: Option<u64>) -> String {
    match size {
        Some(n) if n >= 1_048_576 => format!("{:.1} MB", n as f64 / 1_048_576.0),
        Some(n) if n >= 1024 => format!("{:.0} KB", n as f64 / 1024.0),
        Some(n) => format!("{n} bytes"),
        None => String::new(),
    }
}

pub fn panel(state: &UiSnapshot, inputs: FileInputs, phone: bool) -> Element {
    let storage = &state.storage;
    let provider = storage
        .providers
        .iter()
        .find(|p| p.id == storage.active_provider);
    let connected = provider.is_some_and(|p| p.connected);
    let picker_mode = provider.is_some_and(|p| p.mode == "picker");
    let available = !storage.busy && !state.busy;
    let can_list = provider.is_some_and(|p| p.capabilities.list) && connected;
    let show_items = can_list || (picker_mode && connected);
    let can_write =
        provider.is_some_and(|p| p.capabilities.write) && (connected || picker_mode) && available;
    let picked = storage
        .items
        .iter()
        .find(|item| Some(&item.id) == storage.selected_id.as_ref());
    let moving = inputs.move_id.get();
    let active = storage.active_provider.clone();
    // Files is retained while hidden, including before the first host snapshot.
    // Mount the picker with its items: native initialization defers selection
    // until children exist. A retained empty picker would coerce index 0 to -1
    // and an unchanged index would not be reapplied when its items arrive.
    let picker = if storage.providers.is_empty() {
        Element::Empty
    } else {
        combo_box()
            .name("storage-provider")
            .automation_properties_name(Some("Storage location".into()))
            .min_height(44.0)
            .horizontal_alignment(HorizontalAlignment::Stretch)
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
                    // Initialization can raise this event as the selected item
                    // arrives. A patch also sets properties before swapping
                    // handlers, so compare against live host state, not the
                    // previous render's captured active provider.
                    if let Some(p) = providers
                        .get(*index as usize)
                        .filter(|p| p.id != crate::snapshot().storage.active_provider)
                    {
                        inputs.delete_id.set(None);
                        inputs.replace_id.set(None);
                        inputs.move_id.set(None);
                        inputs.search.set(String::new());
                        dispatch(json!({"type":"storage-select-provider","value":p.id}));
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
    let connect = if let Some(p) = provider {
        let label = p.label.clone();
        rsx! {StackPanel{spacing:10.0,
            TextBlock{text:label,font_size:14.0,text_wrapping:TextWrapping::Wrap}
            {caption(if p.connected{"Connected".into()}else{p.message.clone()})}
            WrapPanel{is_visible:p.id!="workspace",
                {named_button("storage-connect",if p.connected{"Reconnect"}else{"Connect"},"files",available&&(p.configured||p.mode!="oauth"),false,||dispatch(json!({"type":"storage-connect"})))}
                {named_button("storage-disconnect","Disconnect","close",available&&p.connected&&p.id!="workspace",false,||dispatch(json!({"type":"storage-disconnect"})))}
            }
            Expander{horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,name:"storage-connection-settings",header:"Connection settings",is_expanded:!p.configured&&p.mode=="oauth",is_visible:p.mode=="oauth",
                StackPanel{spacing:10.0,margin:(0.0,12.0),
                    {caption("Use your registered application's public client ID. Sign-in is completed by the provider.")}
                    {field("Public client ID","storage-client-id",inputs.client_id.get(),move |value|inputs.client_id.set_if_changed(value.to_string()))}
                    Border{is_visible:p.id=="onedrive",{field("Microsoft tenant","storage-tenant",inputs.tenant.get(),move |value|inputs.tenant.set_if_changed(value.to_string()))}}
                    {named_button("storage-configure","Save settings","settings",!inputs.client_id.get().trim().is_empty()&&available,false,move ||{
                        dispatch(json!({"type":"storage-configure","providerId":active,"clientId":inputs.client_id.get().trim(),"tenant":inputs.tenant.get().trim()}));
                    })}
                    {caption(p.message.clone())}
                }
            }
        }}
    } else {
        caption("Storage providers are starting…")
    };
    let crumbs = storage
        .breadcrumbs
        .iter()
        .map(|folder| {
            let id = folder.id.clone();
            button()
                .name(format!("storage-folder-{id}"))
                .automation_properties_name(Some(format!("Open folder {}", folder.name)))
                .min_height(44.0)
                .max_width(if phone { 240.0 } else { 320.0 })
                .is_enabled(available)
                .on_click(move |_| dispatch(json!({"type":"storage-open","id":id})))
                .child(
                    text_block()
                        .text(folder.name.clone())
                        .text_trimming(<dyn TextTrimming>::character_ellipsis()),
                )
                .into_element()
        })
        .collect::<Vec<_>>();
    let mut rows=storage.items.iter().map(|item| {
        let id=item.id.clone();let name=item.name.clone();let folder=item.kind=="folder";
        let selected=storage.selected_id.as_deref()==Some(&item.id);
        button().name(format!("storage-item-{}",item.id)).key(item.id.clone())
            .automation_properties_name(Some(format!("{} {}",if folder{"Folder"}else{"File"},item.name)))
            .horizontal_alignment(HorizontalAlignment::Stretch).class(if selected{"accent"}else{""})
            .horizontal_content_alignment(HorizontalAlignment::Stretch).min_height(64.0)
            .padding((12.0,10.0)).is_enabled(available&&(moving.is_none()||folder))
            .on_click(move |_|{
                inputs.rename.set(name.clone());inputs.delete_id.set(None);inputs.replace_id.set(None);
                dispatch(if folder{json!({"type":"storage-open","id":id})}else{json!({"type":"storage-select","id":id})});
            })
            .child(rsx! {Grid{column_definitions:"28,*,Auto",
                {icons::icon(if folder{"files"}else{"document"},20.0)}
                StackPanel{Grid.column:1,spacing:3.0,
                    TextBlock{text:item.name.clone(),text_wrapping:TextWrapping::Wrap,max_lines:2,text_trimming:<dyn TextTrimming>::character_ellipsis()}
                    {selection_caption({let date=item.modified_time.as_deref().unwrap_or("").split('T').next().unwrap_or("");
                        if phone{format!("{}{}{}",date,if date.is_empty(){""}else{" · "},if folder{"Folder".into()}else{bytes(item.size)})}else{date.into()}},selected)}
                }
                TextBlock{Grid.column:2,is_visible:!phone,text:if folder{"Folder".into()}else{bytes(item.size)},font_size:11.0,margin:(8.0,0.0)}
            }}).into_element()
    }).collect::<Vec<_>>();
    let selection_actions = if let Some(item) = picked.filter(|_| moving.is_none()) {
        let open = item.id.clone();
        let move_id = item.id.clone();
        let rename_id = item.id.clone();
        let delete_id = item.id.clone();
        let replace_id = item.id.clone();
        rsx! {StackPanel{spacing:9.0,
            {heading("Selected file")}
            TextBlock{text:item.name.clone(),text_wrapping:TextWrapping::Wrap,max_lines:3,text_trimming:<dyn TextTrimming>::character_ellipsis()}
            WrapPanel{
                {named_button("storage-open-selected","Open document","open-project",available&&provider.is_some_and(|p|p.capabilities.read),true,move ||dispatch(json!({"type":"storage-open","id":open})))}
                {named_button("storage-start-move","Move…","files",available&&provider.is_some_and(|p|p.capabilities.r#move),false,move ||inputs.move_id.set(Some(move_id.clone())))}
                {named_button("storage-delete-request","Delete…","delete",available&&provider.is_some_and(|p|p.capabilities.delete),false,move ||inputs.delete_id.set(Some(delete_id.clone())))}
                {named_button("storage-replace-request","Replace file…","save-project",can_write&&(item.name.to_lowercase().ends_with(".pdf")||item.name.to_lowercase().ends_with(".pdfstudio")),false,move ||inputs.replace_id.set(Some(replace_id.clone())))}
            }
            Expander{horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,name:"storage-rename-options",header:"Rename file",is_expanded:false,is_enabled:available&&provider.is_some_and(|p|p.capabilities.rename),
                StackPanel{spacing:8.0,margin:(0.0,10.0),
                    {field("New name","storage-rename-name",inputs.rename.get(),move |value|inputs.rename.set_if_changed(value.to_string()))}
                    {named_button("storage-rename","Rename","document",!inputs.rename.get().trim().is_empty(),false,move ||dispatch(json!({"type":"storage-rename","id":rename_id,"name":inputs.rename.get().trim()})))}
                }
            }
        }}
    } else {
        Element::Empty
    };
    let move_confirmation = if let Some(id) = moving {
        let folder = storage.folder.id.clone();
        surface(
            rsx! {StackPanel{spacing:8.0,
                {heading("Move to folder")}
                {caption("Open a folder below, then choose Move here.")}
                WrapPanel{
                    {named_button("storage-move-here","Move here","files",available,true,move ||{
                        dispatch(json!({"type":"storage-move","id":id,"parentId":folder}));inputs.move_id.set(None);
                    })}
                    {named_button("storage-move-cancel","Cancel move","close",true,false,move ||inputs.move_id.set(None))}
                }
            }},
            12.0,
        )
    } else {
        Element::Empty
    };
    let deletion = if let Some(id) = inputs.delete_id.get() {
        let name = storage
            .items
            .iter()
            .find(|i| i.id == id)
            .map_or("this item", |i| i.name.as_str());
        surface(
            rsx! {StackPanel{spacing:8.0,
                {heading("Delete selected item?")}
                {caption(name.to_string())}
                {caption("This removes the item from the selected storage location.")}
                WrapPanel{
                    {named_button("storage-delete-confirm","Delete item","delete",available,false,move ||{
                        dispatch(json!({"type":"storage-delete","id":id}));inputs.delete_id.set(None);
                    })}
                    {named_button("storage-delete-cancel","Keep item","close",true,false,move ||inputs.delete_id.set(None))}
                }
            }},
            12.0,
        )
    } else {
        Element::Empty
    };
    let replacement = if let Some(item) = inputs
        .replace_id
        .get()
        .and_then(|id| storage.items.iter().find(|item| item.id == id))
    {
        let id = item.id.clone();
        let name = item.name.clone();
        let project = name.to_lowercase().ends_with(".pdfstudio");
        surface(
            rsx! {StackPanel{spacing:8.0,
                {heading("Replace selected file?")}
                {caption(item.name.clone())}
                {caption("This explicitly replaces the selected stored file with the current document. Choose Save a copy to keep both versions instead.")}
                WrapPanel{
                    {named_button("storage-replace-confirm","Replace selected file","save-project",can_write&&!state.pages.is_empty(),false,move ||{
                        dispatch(json!({"type":if project{"storage-save-project"}else{"storage-save-pdf"},"existingId":id,"name":name,"replace":true,"copy":false}));inputs.replace_id.set(None);
                    })}
                    {named_button("storage-replace-cancel","Keep existing file","close",true,false,move ||inputs.replace_id.set(None))}
                }
            }},
            12.0,
        )
    } else {
        Element::Empty
    };
    // Keep the selected file's commands beside that row. A long directory no
    // longer pushes its Open, Rename and confirmation controls past every file.
    if let Some(index) = storage
        .items
        .iter()
        .position(|item| Some(&item.id) == storage.selected_id.as_ref())
        .filter(|_| inputs.move_id.get().is_none())
    {
        rows.insert(
            index + 1,
            border()
                .key(format!("storage-actions-{}", storage.items[index].id))
                .child(surface(
                    rsx! {StackPanel{spacing:10.0,
                        {selection_actions}
                        {deletion}
                        {replacement}
                    }},
                    12.0,
                ))
                .into_element(),
        );
    }
    rsx! {
        ScrollViewer{name:"files-scroll",horizontal_scroll_bar_visibility:ScrollBarVisibility::Disabled,vertical_scroll_bar_visibility:ScrollBarVisibility::Auto,
            StackPanel{spacing:16.0,margin:if phone{16.0}else{28.0},max_width:960.0,
                TextBlock{text:"Files",font_size:if phone{24.0}else{28.0}}
                {caption("Open a document or save your work to a storage location.")}
                {heading("Location")}
                {picker}
                {connect}
                {surface(rsx!{StackPanel{spacing:10.0,
                    {heading("Save your document")}
                    TextBlock{text:state.title.clone(),text_wrapping:TextWrapping::Wrap,max_lines:2,text_trimming:<dyn TextTrimming>::character_ellipsis()}
                    WrapPanel{
                        {named_button("storage-save-project","Save project","save-project",can_write&&!state.pages.is_empty(),true,move ||dispatch(json!({"type":"storage-save-project","name":inputs.name.get().trim(),"copy":inputs.copy.get()})))}
                        {named_button("storage-save-pdf","Save PDF","export",can_write&&!state.pages.is_empty(),false,move ||dispatch(json!({"type":"storage-save-pdf","name":inputs.name.get().trim(),"copy":inputs.copy.get()})))}
                    }
                    Expander{horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,name:"storage-save-options",header:"File name & save options",is_expanded:false,
                        StackPanel{spacing:10.0,margin:(0.0,10.0),
                            {field("File name (optional)","storage-save-name",inputs.name.get(),move |value|inputs.name.set_if_changed(value.to_string()))}
                            {check_box().name("storage-save-copy").min_height(44.0).is_checked(Some(inputs.copy.get()))
                                .on_changed(ToggleButton::is_checked_property(),move |value|inputs.copy.set(value.unwrap_or(false)))
                                .child("Save a copy").into_element()}
                            {caption("Projects preserve original images, crops, adjustments and annotations for further editing.")}
                        }
                    }
                }},12.0)}
                {caption(storage.error.clone().unwrap_or_else(||storage.status.clone()))}
                ProgressBar{is_visible:storage.busy,minimum:0.0,maximum:100.0,value:storage.progress*100.0,is_indeterminate:storage.progress<=0.0}
                Border{is_visible:storage.busy,{named_button("storage-cancel","Cancel transfer","close",storage.busy,false,||dispatch(json!({"type":"storage-cancel"})))}}
                StackPanel{spacing:12.0,is_visible:show_items,
                    {heading(if picker_mode {"Chosen system files"}else{"Browse files"})}
                    WrapPanel{is_visible:can_list,{crumbs}}
                    WrapPanel{is_visible:can_list,
                        {named_button("storage-up","Parent folder","up",available&&storage.breadcrumbs.len()>1,false,||dispatch(json!({"type":"storage-up"})))}
                        {named_button("storage-refresh","Refresh","refresh",available,false,||dispatch(json!({"type":"storage-refresh"})))}
                    }
                    Grid{column_definitions:"*,Auto",is_visible:can_list&&provider.is_some_and(|p|p.capabilities.search),
                        {text_box().name("storage-query").automation_properties_name(Some("Search files".into()))
                            .placeholder_text("Search files").text(inputs.search.get()).min_height(44.0).margin((0.0,0.0,8.0,0.0))
                            .on_changed(TextBox::text_property(),move |value|inputs.search.set_if_changed(value.clone().unwrap_or_default())).into_element()}
                        Border{Grid.column:1,{compact_button("storage-search","Search files","search",available,false,move ||dispatch(json!({"type":"storage-search","value":inputs.search.get()})))}}
                    }
                    {move_confirmation}
                    {caption(if storage.items.is_empty(){if picker_mode{"No files chosen yet.".into()}else{"This folder is empty.".into()}}else{format!("{} items",storage.items.len())})}
                    StackPanel{spacing:4.0,{rows}}
                    Border{is_visible:can_list&&storage.can_load_more,
                        {named_button("storage-more","Load more","down",available,false,||dispatch(json!({"type":"storage-more"})))}
                    }
                    Expander{horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,name:"storage-new-folder",header:"New folder",is_expanded:false,is_visible:can_list&&provider.is_some_and(|p|p.capabilities.create_folder),is_enabled:available,
                        StackPanel{spacing:8.0,margin:(0.0,12.0),
                            {field("Folder name","storage-new-folder-name",inputs.folder.get(),move |value|inputs.folder.set_if_changed(value.to_string()))}
                            {named_button("storage-create-folder","Create folder","files",!inputs.folder.get().trim().is_empty(),false,move ||{
                                dispatch(json!({"type":"storage-create-folder","name":inputs.folder.get().trim()}));inputs.folder.set(String::new());
                            })}
                        }
                    }
                }
            }
        }
    }
}
