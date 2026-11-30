//! Native layer presentations and tagged-PDF authoring. Large inventories use
//! recycled FerroUI rows in finite viewports; detailed actions follow selection.
use crate::{dispatch, state::UiSnapshot, widgets::*};
use ferroui_base::{
    layout::{HorizontalAlignment, VerticalAlignment},
    media::{TextTrimming, TextWrapping},
    BoxedValue, Ref, Thickness,
};
use ferroui_controls::{
    primitives::{ScrollBarVisibility, SelectingItemsControl},
    templates::{FuncTemplate, ITemplateOf},
    IItemsList, IKeyIndexMapping, ItemsSource, ListBox, ListBoxItem, Panel, TextBox,
    VirtualizingStackPanel,
};
use ferroui_view::prelude::*;
use serde_json::{json, Map, Value};
use std::{
    any::Any,
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

fn items(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn string(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_owned()
}
fn flag(value: &Value, key: &str) -> bool {
    value[key].as_bool().unwrap_or(false)
}
fn short(value: &str, limit: usize) -> String {
    let mut chars = value.chars();
    let text = chars.by_ref().take(limit).collect::<String>();
    if chars.next().is_some() {
        format!("{text}…")
    } else {
        text
    }
}
fn option(key: impl Into<String>, value: impl Into<Value>) {
    let key = key.into();
    let value = value.into();
    if crate::snapshot().document_tools["draft"][&key] != value {
        dispatch(json!({"type":"doc-option","key":key,"value":value}));
    }
}
fn layer(command: Value) {
    dispatch(json!({"type":"doc-layer","command":command}));
}
fn tag(command: Value) {
    dispatch(json!({"type":"doc-accessibility","command":command}));
}
fn draft_value(draft: &Value, key: &str, fallback: &str) -> String {
    draft[key].as_str().unwrap_or(fallback).to_owned()
}
fn input(draft: &Value, label: &'static str, key: impl Into<String>, fallback: &str) -> Element {
    let key = key.into();
    field(
        label,
        format!("doc-{key}"),
        draft_value(draft, &key, fallback),
        move |value| option(key.clone(), value),
    )
}
fn multiline(
    draft: &Value,
    label: &'static str,
    key: impl Into<String>,
    fallback: &str,
) -> Element {
    let key = key.into();
    let value = draft_value(draft, &key, fallback);
    labeled_control(
        label,
        text_box()
            .name(format!("doc-{key}"))
            .key(key.clone())
            .automation_properties_name(Some(label.into()))
            .text(value)
            .min_width(0.0)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .accepts_return(true)
            .text_wrapping(TextWrapping::Wrap)
            .min_height(88.0)
            .max_height(160.0)
            .on_changed(TextBox::text_property(), move |value| {
                option(key.clone(), value.as_deref().unwrap_or_default())
            })
            .into_element(),
    )
}
fn choose(
    label: &'static str,
    key: &'static str,
    values: Vec<(String, String)>,
    selected: &str,
    enabled: bool,
) -> Element {
    // Mount the selector once the asynchronously inspected choices exist. A
    // selector mounted against an empty collection can retain its coerced -1
    // selection when the first document presentation arrives.
    if values.is_empty() {
        return Element::Empty;
    }
    let index = values
        .iter()
        .position(|(id, _)| id == selected)
        .map_or(-1, |index| index as i32);
    let choices = values
        .iter()
        .map(|(_, label)| combo_box_item().child(short(label, 90)).into_element())
        .collect::<Vec<_>>();
    labeled_control(
        label,
        combo_box()
            .name(format!("doc-{key}"))
            .automation_properties_name(Some(label.into()))
            .min_width(0.0)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .min_height(44.0)
            .is_enabled(enabled)
            .selected_index(index)
            .on_changed(
                SelectingItemsControl::selected_index_property(),
                move |index| {
                    if let Some((id, _)) = usize::try_from(*index)
                        .ok()
                        .and_then(|index| values.get(index))
                    {
                        option(key, id.as_str());
                    }
                },
            )
            .children(choices)
            .into_element(),
    )
}
fn header(
    state: &UiSnapshot,
    title: &'static str,
    description: &'static str,
    icon: &'static str,
) -> Element {
    let tools = &state.document_tools;
    let available = flag(tools, "available");
    let loaded = flag(tools, "loaded");
    rsx! {StackPanel{spacing:10.0,
        {icon_heading(title,icon)}{caption(description)}
        {panel_button(format!("{icon}-inspect"),if loaded{"Refresh document details"}else{"Inspect document"},"refresh",available&&!state.busy,!loaded,||dispatch(json!({"type":"doc-tools-inspect"})))}
        Border{is_visible:!available,{caption("Open an existing PDF to work with its document structure.")}}
        Border{is_visible:loaded&&!flag(tools,"editable"),{caption("This document is currently available for inspection. Its editing status is shown in document details.")}}
    }}
}
fn current_page(state: &UiSnapshot) -> Option<usize> {
    state.document_tools["pageIndex"]
        .as_u64()
        .or_else(|| state.pdf_editing["pageIndex"].as_u64())
        .map(|value| value as usize)
        .or_else(|| {
            state
                .pages
                .iter()
                .position(|page| Some(&page.id) == state.selected_id.as_ref())
        })
}

#[derive(Clone, PartialEq, Eq)]
struct ChoiceRow {
    id: String,
    target: String,
    title: String,
    detail: String,
    icon: String,
    depth: usize,
}
struct Rows {
    values: Vec<ChoiceRow>,
    indices: HashMap<String, usize>,
}
impl Rows {
    fn new(values: Vec<ChoiceRow>) -> Self {
        let indices = values
            .iter()
            .enumerate()
            .map(|(index, row)| (row.id.clone(), index))
            .collect();
        Self { values, indices }
    }
}
impl IKeyIndexMapping for Rows {
    fn key_from_index(&self, index: i32) -> String {
        usize::try_from(index)
            .ok()
            .and_then(|index| self.values.get(index))
            .map_or(String::new(), |row| row.id.clone())
    }
    fn index_from_key(&self, key: &str) -> i32 {
        self.indices.get(key).map_or(-1, |index| *index as i32)
    }
}
impl IItemsList for Rows {
    fn key_index_mapping(&self) -> Option<&dyn IKeyIndexMapping> {
        Some(self)
    }
    fn count(&self) -> usize {
        self.values.len()
    }
    fn get_at(&self, index: usize) -> Option<BoxedValue> {
        Some(Rc::new(self.values.get(index)?.clone()))
    }
    fn index_of(&self, item: &Option<BoxedValue>) -> i32 {
        item.as_ref()
            .and_then(|item| item.downcast_ref::<ChoiceRow>())
            .map_or(-1, |row| self.index_from_key(&row.id))
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}
#[derive(Clone)]
struct RowSource {
    rows: Rc<Rows>,
    source: ItemsSource,
}

#[component(rerender)]
fn Inventory(
    name: &'static str,
    selection_key: &'static str,
    rows: Vec<ChoiceRow>,
    selected: String,
    height: f64,
) -> Element {
    // Keep virtualization bounded for large documents without reserving blank
    // rows in the inspector for a small layer, tag or finding inventory.
    let height = height.min(rows.len().max(1) as f64 * 68.0);
    let cache = use_hook(|| Rc::new(RefCell::new(None::<RowSource>)));
    let source = {
        let mut cache = cache.borrow_mut();
        if cache
            .as_ref()
            .is_none_or(|cached| cached.rows.values != rows)
        {
            let rows = Rc::new(Rows::new(rows));
            *cache = Some(RowSource {
                source: ItemsSource::new(rows.clone()),
                rows,
            });
        }
        cache.as_ref().unwrap().clone()
    };
    let list_ref = use_hook(NodeRef::<ListBox>::new);
    let syncing = use_hook(|| Rc::new(Cell::new(false)));
    let template = use_hook(|| {
        template(|row: ChoiceRow| {
            grid()
                .column_definitions("18,*")
                .column_spacing(8.0)
                .min_height(58.0)
                .min_width(0.0)
                .margin((8.0 + row.depth.min(6) as f64 * 10.0, 5.0, 8.0, 5.0))
                .children([
                    border()
                        .vertical_alignment(VerticalAlignment::Center)
                        .child(crate::icons::icon(&row.icon, 18.0))
                        .into_element(),
                    stack_panel()
                        .grid_column(1)
                        .spacing(3.0)
                        .min_width(0.0)
                        .children([
                            text_block()
                                .text(row.title)
                                .text_wrapping(TextWrapping::NoWrap)
                                .text_trimming(<dyn TextTrimming>::character_ellipsis())
                                .font_size(14.0)
                                .into_element(),
                            text_block()
                                .text(row.detail)
                                .text_wrapping(TextWrapping::NoWrap)
                                .text_trimming(<dyn TextTrimming>::character_ellipsis())
                                .font_size(12.0)
                                .into_element(),
                        ])
                        .into_element(),
                ])
                .into_element()
        })
    });
    let panel = use_hook(|| {
        let panel: Rc<dyn ITemplateOf<Option<Ref<Panel>>>> = FuncTemplate::new(|| {
            let panel = VirtualizingStackPanel::new();
            panel.set_cache_length(0.5);
            Some(panel.upcast())
        });
        panel
    });
    let index = source.rows.index_from_key(&selected);
    let synchronizing = syncing.clone();
    use_effect_with((source.source.clone(), selected), move |(source, _)| {
        if let Some(list) = list_ref.get_untracked() {
            synchronizing.set(true);
            if list.items_source().as_ref() != Some(source) {
                list.set_items_source(Some(source.clone()));
            }
            list.set_selected_index(index);
            synchronizing.set(false);
        }
    });
    let rows = source.rows.clone();
    list_box()
        .name(name)
        .automation_properties_name(Some(name.replace('-', " ")))
        .min_width(0.0)
        .height(height)
        .padding(0.0)
        .border_thickness(0.0)
        .clip_to_bounds(true)
        .auto_scroll_to_selected_item(false)
        .scroll_viewer_horizontal_scroll_bar_visibility(ScrollBarVisibility::Disabled)
        .scroll_viewer_vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
        .scroll_viewer_is_scroll_inertia_enabled(true)
        .scroll_viewer_is_scroll_chaining_enabled(true)
        .items_panel(panel)
        .item_template(template)
        .node_ref(list_ref)
        .on_changed(
            SelectingItemsControl::selected_index_property(),
            move |index| {
                if syncing.get() {
                    return;
                }
                if let Some(row) = usize::try_from(*index)
                    .ok()
                    .and_then(|index| rows.values.get(index))
                {
                    if !row.target.is_empty() {
                        option(selection_key, row.target.as_str());
                    }
                }
            },
        )
        .with(|list| {
            list.container_prepared(|args| {
                if let Some(item) = args.container().cast::<ListBoxItem>() {
                    item.set_horizontal_content_alignment(HorizontalAlignment::Stretch);
                    item.set_padding(Thickness::uniform(0.0));
                }
            })
            .detach();
        })
        .into_element()
}

fn order_ids(order: &[Value], output: &mut Vec<(String, usize, Option<String>)>, depth: usize) {
    if depth > 64 {
        return;
    }
    for value in order {
        match value["type"].as_str() {
            Some("layer") => output.push((string(value, "id"), depth, None)),
            Some("group") => {
                output.push((
                    format!("layer-group:{}", output.len()),
                    depth,
                    Some(
                        value["label"]
                            .as_str()
                            .filter(|label| !label.is_empty())
                            .unwrap_or("Layer group")
                            .to_owned(),
                    ),
                ));
                order_ids(items(&value["children"]), output, depth + 1);
            }
            _ => {}
        }
    }
}
fn change_order(values: &mut Vec<Value>, id: &str, direction: i32) -> bool {
    if let Some(index) = values
        .iter()
        .position(|value| value["type"] == "layer" && value["id"] == id)
    {
        let next = index as i64 + direction as i64;
        if next < 0 || next >= values.len() as i64 {
            return false;
        }
        values.swap(index, next as usize);
        return true;
    }
    for value in values {
        if let Some(children) = value.get_mut("children").and_then(Value::as_array_mut) {
            if change_order(children, id, direction) {
                return true;
            }
        }
    }
    false
}
fn group_order(values: &mut Vec<Value>, id: &str, label: &str) -> bool {
    for value in values {
        if value["type"] == "layer" && value["id"] == id {
            *value = json!({"type":"group","label":label,"children":[value.clone()]});
            return true;
        }
        if let Some(children) = value.get_mut("children").and_then(Value::as_array_mut) {
            if group_order(children, id, label) {
                return true;
            }
        }
    }
    false
}
fn promote_layer(values: &mut Vec<Value>, id: &str) -> bool {
    for index in 0..values.len() {
        let Some(children) = values[index]
            .get_mut("children")
            .and_then(Value::as_array_mut)
        else {
            continue;
        };
        if let Some(child) = children
            .iter()
            .position(|value| value["type"] == "layer" && value["id"] == id)
        {
            let item = children.remove(child);
            let empty = children.is_empty();
            if empty {
                values[index] = item;
            } else {
                values.insert(index + 1, item);
            }
            return true;
        }
        if promote_layer(children, id) {
            return true;
        }
    }
    false
}

pub fn layers_panel(state: &UiSnapshot) -> Element {
    let tools = &state.document_tools;
    let data = &tools["data"]["layers"];
    let draft = &tools["draft"];
    let layers = items(&data["layers"]);
    let configurations = items(&data["configurations"]);
    let enabled = flag(tools, "editable") && !state.busy && !state.compare_original;
    let loaded = flag(tools, "loaded");
    let requested_config = draft["layerConfiguration"].as_str().unwrap_or("default");
    let config = configurations
        .iter()
        .find(|value| value["id"] == requested_config)
        .or_else(|| configurations.first());
    let config_id = config
        .map(|value| string(value, "id"))
        .unwrap_or_else(|| "default".into());
    let selected_id = draft["layerId"].as_str().unwrap_or_default();
    let selected = layers
        .iter()
        .find(|value| value["id"] == selected_id)
        .or_else(|| layers.first());
    let selected_id = selected
        .map(|value| string(value, "id"))
        .unwrap_or_default();
    let query = draft_value(draft, "layerSearch", "").to_lowercase();
    let mut ordered = vec![];
    if let Some(config) = config {
        order_ids(items(&config["order"]), &mut ordered, 0);
    }
    for value in layers {
        let id = string(value, "id");
        if !ordered
            .iter()
            .any(|(value, _, group)| group.is_none() && value == &id)
        {
            ordered.push((id, 0, None));
        }
    }
    let by_id = layers
        .iter()
        .filter_map(|value| value["id"].as_str().map(|id| (id, value)))
        .collect::<HashMap<_, _>>();
    let rows = ordered
        .iter()
        .filter_map(|(id, depth, group)| {
            if let Some(label) = group {
                return query.is_empty().then(|| ChoiceRow {
                    id: id.clone(),
                    target: String::new(),
                    title: short(label, 100),
                    detail: "Layer group".into(),
                    icon: "group".into(),
                    depth: *depth,
                });
            }
            let value = *by_id.get(id.as_str())?;
            let name = string(value, "name");
            if !name.to_lowercase().contains(&query) {
                return None;
            }
            let visible = config
                .and_then(|config| config["states"][id].as_bool())
                .unwrap_or(flag(value, "visible"));
            let locked = config
                .is_some_and(|config| items(&config["locked"]).iter().any(|value| value == id));
            Some(ChoiceRow {
                id: id.clone(),
                target: id.clone(),
                title: short(&name, 100),
                detail: format!(
                    "{}{}",
                    if visible { "Shown" } else { "Hidden" },
                    if locked { " · Locked" } else { "" }
                ),
                icon: if locked { "lock" } else { "layers" }.into(),
                depth: *depth,
            })
        })
        .collect::<Vec<_>>();
    let count = rows.iter().filter(|row| !row.target.is_empty()).count();
    let choices = configurations
        .iter()
        .map(|value| (string(value, "id"), string(value, "name")))
        .collect();
    let selected_panel = selected.map_or(Element::Empty, |selected| {
        layer_selection(state, selected, config, &config_id)
    });
    let new_name = draft_value(draft, "layerName", "");
    let create_name = new_name.clone();
    let configuration_name = draft_value(draft, "layerConfigName", "");
    let save_name = configuration_name.clone();
    let save_config = config_id.clone();
    let activate = config_id.clone();
    let delete = config_id.clone();
    rsx! {StackPanel{spacing:12.0,min_width:0.0,
        {header(state,"Layers","Control visibility and saved presentations without removing page content.","layers")}
        Border{is_visible:loaded,
            StackPanel{spacing:12.0,
                Border{is_visible:!configurations.is_empty(),{choose("Presentation to edit","layerConfiguration",choices,&config_id,!state.busy)}}
                Border{is_visible:layers.len()>8,{input(draft,"Find a layer","layerSearch","")}}
                {caption(format!("{count} {}",if count==1{"layer"}else{"layers"}))}
                Border{is_visible:!rows.is_empty(),{rsx!{Inventory{name:"document-layers",selection_key:"layerId",rows:rows,selected:selected_id,height:224.0}}}}
                {selected_panel}
                Expander{name:"layer-create",AutomationProperties.name:Some("Create a layer".into()),header:expander_heading("Create a layer","add"),is_expanded:layers.is_empty(),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                    StackPanel{spacing:10.0,margin:(0.0,10.0),{input(draft,"Layer name","layerName","")}
                        {panel_button("layer-create-apply","Create layer","add",enabled&&!new_name.trim().is_empty(),true,move||layer(json!({"type":"create","name":create_name,"visible":true})))}
                    }
                }
                Expander{name:"layer-configurations",AutomationProperties.name:Some("Saved presentations".into()),header:expander_heading("Saved presentations","view"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                    StackPanel{spacing:10.0,margin:(0.0,10.0),
                        {caption("Save visibility, ordering and locks as a presentation. Applying it sets the document's opening view.")}
                        {input(draft,"Presentation name","layerConfigName","")}
                        {panel_button("layer-save-configuration","Save presentation","save-project",enabled&&!configuration_name.trim().is_empty(),false,move||layer(json!({"type":"save_configuration","name":save_name,"configuration":save_config})))}
                        {action_grid([
                            panel_button("layer-use-configuration","Use as opening view","accept",enabled&&config_id!="default",false,move||layer(json!({"type":"activate_configuration","id":activate}))),
                            panel_button("layer-delete-configuration","Delete presentation","delete",enabled&&config_id!="default",false,move||layer(json!({"type":"delete_configuration","id":delete}))),
                        ],2)}
                    }
                }
            }
        }
    }}
}

fn layer_selection(
    state: &UiSnapshot,
    selected: &Value,
    config: Option<&Value>,
    config_id: &str,
) -> Element {
    let tools = &state.document_tools;
    let draft = &tools["draft"];
    let enabled = flag(tools, "editable") && !state.busy && !state.compare_original;
    let id = string(selected, "id");
    let name = string(selected, "name");
    let visible = config
        .and_then(|value| value["states"][&id].as_bool())
        .unwrap_or(flag(selected, "visible"));
    let locked =
        config.is_some_and(|value| items(&value["locked"]).iter().any(|value| value == &id));
    let visibility_id = id.clone();
    let visibility_config = config_id.to_owned();
    let lock_id = id.clone();
    let lock_config = config_id.to_owned();
    let rename_id = id.clone();
    let rename = draft_value(draft, &format!("layerRename:{id}"), &name);
    let mut up = config.map_or(vec![], |value| items(&value["order"]).to_vec());
    let mut down = up.clone();
    let can_up = change_order(&mut up, &id, -1);
    let can_down = change_order(&mut down, &id, 1);
    let up_config = config_id.to_owned();
    let down_config = config_id.to_owned();
    let group_name = draft_value(draft, "layerGroupName", "");
    let mut grouped = config.map_or(vec![], |value| items(&value["order"]).to_vec());
    let can_group = !group_name.trim().is_empty() && group_order(&mut grouped, &id, &group_name);
    let group_config = config_id.to_owned();
    let mut promoted = config.map_or(vec![], |value| items(&value["order"]).to_vec());
    let can_promote = promote_layer(&mut promoted, &id);
    let promote_config = config_id.to_owned();
    let current = current_page(state);
    let page_id = id.clone();
    let all_id = id.clone();
    let selection_id = id.clone();
    let selected_objects = items(&state.pdf_editing["selectedObjectIds"]);
    let objects = items(&state.pdf_editing["objects"]);
    let can_assign_selection = !selected_objects.is_empty()
        && selected_objects.iter().all(|id| {
            objects
                .iter()
                .any(|object| object["id"] == *id && flag(&object["capabilities"], "transform"))
        });
    let delete_id = id.clone();
    let state_text = |key: &str| {
        selected[key]
            .as_bool()
            .map_or("default", |value| if value { "on" } else { "off" })
    };
    let view_key = format!("layerView:{id}");
    let print_key = format!("layerPrint:{id}");
    let export_key = format!("layerExport:{id}");
    let usage = |key: &str, fallback: &str| match draft[key].as_str().unwrap_or(fallback) {
        "on" => Value::Bool(true),
        "off" => Value::Bool(false),
        _ => Value::Null,
    };
    let usage_view = usage(&view_key, state_text("view"));
    let usage_print = usage(&print_key, state_text("print"));
    let usage_export = usage(&export_key, state_text("export"));
    let usage_id = id.clone();
    let usage_field = |label: &'static str, key: String, value: &str| {
        let selection = draft_value(draft, &key, value);
        select_field(
            label,
            format!("doc-{key}"),
            &[
                ("default", "Document default"),
                ("on", "Show"),
                ("off", "Hide"),
            ],
            &selection,
            move |value| option(key.clone(), value),
        )
    };
    rsx! {StackPanel{spacing:10.0,
        {action_grid([
            panel_button("layer-toggle",if visible{"Hide layer"}else{"Show layer"},"view",enabled&&!locked,false,move||layer(json!({"type":"set_visibility","id":visibility_id,"visible":!visible,"configuration":visibility_config}))),
            panel_button("layer-lock",if locked{"Unlock layer"}else{"Lock layer"},if locked{"unlock"}else{"lock"},enabled,locked,move||layer(json!({"type":"set_locked","id":lock_id,"locked":!locked,"configuration":lock_config}))),
        ],2)}
        Border{is_visible:!selected_objects.is_empty(),{panel_button("layer-assign-selection","Add selected objects to layer","layers",enabled&&!locked&&can_assign_selection,false,move||dispatch(json!({"type":"doc-layer-assign-selection","id":selection_id})))}}
        Border{is_visible:can_assign_selection,{caption("Adds layer membership to the selected paint objects. Existing outer memberships continue to apply.")}}
        Expander{name:"layer-properties",AutomationProperties.name:Some("Layer properties".into()),header:expander_heading("Layer properties","settings"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
            StackPanel{spacing:10.0,margin:(0.0,10.0),
                {input(draft,"Name",format!("layerRename:{id}"),&name)}
                {panel_button("layer-rename","Rename layer","rename",enabled&&!rename.trim().is_empty()&&rename!=name,false,move||layer(json!({"type":"rename","id":rename_id,"name":rename})))}
                {field_grid([usage_field("On screen",view_key,state_text("view")),usage_field("When printing",print_key,state_text("print")),usage_field("When exporting",export_key,state_text("export"))],2)}
                {panel_button("layer-usage","Apply usage defaults","accept",enabled,false,move||layer(json!({"type":"set_usage","id":usage_id,"view":usage_view,"print":usage_print,"export":usage_export})))}
                {panel_button("layer-delete-unused","Delete unused layer","delete",enabled,false,move||layer(json!({"type":"delete_unused","id":delete_id})))}
                {caption("Layers referenced by page content cannot be deleted here. Hide them to keep the document's original graphics intact.")}
            }
        }
        Expander{name:"layer-order",AutomationProperties.name:Some("Layer order and groups".into()),header:expander_heading("Layer order and groups","layers"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
            StackPanel{spacing:10.0,margin:(0.0,10.0),
                {action_grid([
                    panel_button("layer-up","Move up","up",enabled&&can_up,false,move||layer(json!({"type":"set_order","order":up,"configuration":up_config}))),
                    panel_button("layer-down","Move down","down",enabled&&can_down,false,move||layer(json!({"type":"set_order","order":down,"configuration":down_config}))),
                ],2)}
                {input(draft,"Group label","layerGroupName","")}
                {panel_button("layer-group","Group selected layer","group",enabled&&can_group,false,move||layer(json!({"type":"set_order","order":grouped,"configuration":group_config})))}
                {panel_button("layer-promote","Move out of group","back",enabled&&can_promote,false,move||layer(json!({"type":"set_order","order":promoted,"configuration":promote_config})))}
            }
        }
        Expander{name:"layer-page-membership",AutomationProperties.name:Some("Add page content to this layer".into()),header:expander_heading("Add page content to this layer","pages"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
            StackPanel{spacing:10.0,margin:(0.0,10.0),
                {caption("Apply this layer to a whole page. Any existing layer conditions inside that page continue to apply.")}
                {action_grid([
                    panel_button("layer-assign-page","Current page","page-single",enabled&&!locked&&current.is_some(),false,move||layer(json!({"type":"assign_pages","id":page_id,"pages":current.into_iter().collect::<Vec<_>>()}))),
                    panel_button("layer-assign-all","All pages","pages",enabled&&!locked,false,move||layer(json!({"type":"assign_pages","id":all_id,"pages":[]}))),
                ],2)}
            }
        }
    }}
}

fn node_depth(value: &Value, nodes: &HashMap<&str, &Value>) -> usize {
    let mut current = value;
    let mut depth = 0;
    while let Some(parent) = current["parent"].as_str() {
        let Some(next) = nodes.get(parent) else {
            break;
        };
        depth += 1;
        if depth >= 128 {
            break;
        }
        current = next;
    }
    depth
}
fn tag_patch(draft: &Value, id: &str) -> Value {
    let mut patch = Map::new();
    let mut clear = vec![];
    for (prefix, field) in [
        ("tagRole", "role"),
        ("tagAlt", "alt_text"),
        ("tagActualText", "actual_text"),
        ("tagLanguage", "language"),
        ("tagTitle", "title"),
    ] {
        if let Some(value) = draft[format!("{prefix}:{id}")].as_str() {
            if value.is_empty() && field != "role" {
                clear.push(json!(field));
            } else {
                patch.insert(field.into(), json!(value));
            }
        }
    }
    if !clear.is_empty() {
        patch.insert("clear".into(), Value::Array(clear));
    }
    Value::Object(patch)
}

pub fn accessibility_panel(state: &UiSnapshot) -> Element {
    let tools = &state.document_tools;
    let report = &tools["data"]["accessibility"];
    let draft = &tools["draft"];
    let nodes = items(&report["nodes"]);
    let issues = items(&report["issues"]);
    let enabled = flag(tools, "editable") && !state.busy && !state.compare_original;
    let loaded = flag(tools, "loaded");
    let selected_id = draft["tagId"].as_str().unwrap_or_default();
    let selected = nodes
        .iter()
        .find(|node| node["id"] == selected_id)
        .or_else(|| nodes.first());
    let selected_id = selected.map(|node| string(node, "id")).unwrap_or_default();
    let by_id = nodes
        .iter()
        .filter_map(|node| node["id"].as_str().map(|id| (id, node)))
        .collect::<HashMap<_, _>>();
    let query = draft_value(draft, "tagSearch", "").to_lowercase();
    let rows = nodes
        .iter()
        .filter_map(|node| {
            let role = string(node, "role");
            let title = node["title"]
                .as_str()
                .filter(|v| !v.is_empty())
                .or_else(|| node["alt_text"].as_str())
                .unwrap_or_default();
            if !format!("{role} {title}").to_lowercase().contains(&query) {
                return None;
            }
            let id = string(node, "id");
            let content = items(&node["content"]).len();
            let children = items(&node["children"]).len();
            let page = node["page"]
                .as_u64()
                .map_or(String::new(), |page| format!("Page {} · ", page + 1));
            Some(ChoiceRow {
                id: id.clone(),
                target: id,
                title: if title.is_empty() {
                    role.clone()
                } else {
                    format!("{role} · {}", short(title, 80))
                },
                detail: format!("{page}{children} children · {content} content items"),
                icon: match role.as_str() {
                    "Figure" => "image",
                    "Link" => "connect",
                    "Form" => "forms",
                    _ => "text",
                }
                .into(),
                depth: node_depth(node, &by_id),
            })
        })
        .collect::<Vec<_>>();
    let count = rows.len();
    let current = current_page(state);
    let current_tagged = current.is_some_and(|index| {
        nodes.iter().any(|node| {
            node["page"].as_u64() == Some(index as u64) && !items(&node["content"]).is_empty()
        })
    });
    let language = draft_value(
        draft,
        "tagDocumentLanguage",
        report["language"].as_str().unwrap_or_default(),
    );
    let language_value = if language.trim().is_empty() {
        Value::Null
    } else {
        json!(language)
    };
    let tag_language = if language.trim().is_empty() {
        Value::Null
    } else {
        json!(language)
    };
    let tag_all_language = tag_language.clone();
    let root_role = draft_value(
        draft,
        "tagRootRole",
        if nodes.is_empty() { "Document" } else { "Sect" },
    );
    let root_index = items(&report["roots"]).len();
    let selected_panel = selected.map_or(Element::Empty, |node| {
        tag_selection(state, report, node, &by_id)
    });
    let errors = issues
        .iter()
        .filter(|issue| issue["severity"] == "error")
        .count();
    let issue_rows = issues
        .iter()
        .enumerate()
        .map(|(index, issue)| ChoiceRow {
            id: format!("issue:{index}"),
            target: issue["node"].as_str().unwrap_or_default().into(),
            title: short(issue["message"].as_str().unwrap_or("Document finding"), 100),
            detail: format!(
                "{}{}",
                if issue["severity"] == "error" {
                    "Structure issue"
                } else {
                    "Review suggested"
                },
                issue["page"]
                    .as_u64()
                    .map_or(String::new(), |page| format!(" · Page {}", page + 1))
            ),
            icon: if issue["severity"] == "error" {
                "shield"
            } else {
                "review"
            }
            .into(),
            depth: 0,
        })
        .collect::<Vec<_>>();
    rsx! {StackPanel{spacing:12.0,min_width:0.0,
        {header(state,"Accessibility and reading order","Author semantic tags, meaningful alternatives and the order used by assistive technology.","accessibility")}
        Border{is_visible:loaded,
            StackPanel{spacing:12.0,
                {caption(if flag(report,"tagged"){format!("{} tags · {errors} structure issues · {} review findings",nodes.len(),issues.len().saturating_sub(errors))}else{"This document has not been marked as tagged.".into()})}
                Expander{name:"tag-language",AutomationProperties.name:Some("Document language".into()),header:expander_heading("Document language","text"),is_expanded:report["language"].as_str().is_none(),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                    StackPanel{spacing:10.0,margin:(0.0,10.0),{input(draft,"Language code","tagDocumentLanguage",report["language"].as_str().unwrap_or_default())}{caption("Use a language code such as en-US, pl-PL or de-DE.")}
                        {panel_button("tag-set-language","Set document language","accept",enabled,false,move||tag(json!({"type":"set_language","language":language_value})))}
                    }
                }
                Border{is_visible:nodes.len()>8,{input(draft,"Find a tag","tagSearch","")}}
                {caption(format!("{count} tags in reading order"))}
                Border{is_visible:!rows.is_empty(),{rsx!{Inventory{name:"document-tags",selection_key:"tagId",rows:rows,selected:selected_id,height:250.0}}}}
                {selected_panel}
                Expander{name:"tag-create-container",AutomationProperties.name:Some("Create a reading-order container".into()),header:expander_heading("Create a reading-order container","group"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                    StackPanel{spacing:10.0,margin:(0.0,10.0),
                        {input(draft,"Container role","tagRootRole",if nodes.is_empty(){"Document"}else{"Sect"})}
                        {caption("Create a top-level Document, Part or Sect container, then move existing tags into it. Tagging page content remains a separate action.")}
                        {panel_button("tag-add-root","Add top-level tag","add",enabled&&!root_role.trim().is_empty(),false,move||tag(json!({"type":"create_node","parent":null,"index":root_index,"role":root_role,"page":null})))}
                    }
                }
                Expander{name:"tag-automatic",AutomationProperties.name:Some("Tag untagged pages".into()),header:expander_heading("Tag untagged pages","accessibility"),is_expanded:nodes.is_empty(),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                    StackPanel{spacing:10.0,margin:(0.0,10.0),
                        {caption("Create editable tags for native text, painted graphics and annotations in content order. Existing artifacts stay artifacts. Review headings, tables, reading order and figure descriptions afterwards.")}
                        {action_grid([
                            panel_button("tag-current-page","Tag current page","page-single",enabled&&current.is_some()&&!current_tagged,false,move||tag(json!({"type":"auto_tag","pages":current.into_iter().collect::<Vec<_>>(),"language":tag_language}))),
                            panel_button("tag-untagged-pages","Tag untagged pages","pages",enabled,false,move||tag(json!({"type":"auto_tag","pages":[],"language":tag_all_language}))),
                        ],2)}
                    }
                }
                Expander{name:"tag-findings",AutomationProperties.name:Some("Structure review".into()),header:expander_heading(format!("Structure review ({})",issues.len()),"accessibility"),is_expanded:errors>0,horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                    StackPanel{spacing:10.0,margin:(0.0,10.0),
                        {caption("Select a finding to inspect its tag. These checks cover structure associations and common omissions; they do not certify PDF/UA or WCAG compliance.")}
                        Border{is_visible:!issue_rows.is_empty(),{rsx!{Inventory{name:"document-tag-findings",selection_key:"tagId",rows:issue_rows,selected:String::new(),height:190.0}}}}
                        {panel_button("tag-rebuild-parents","Repair structure associations","refresh",enabled&&!nodes.is_empty(),false,||tag(json!({"type":"rebuild_parent_tree"})))}
                        {caption("Repair rebuilds reverse content associations and element identifiers from the existing tree. It keeps page paint and semantic reading order.")}
                    }
                }
            }
        }
    }}
}

fn tag_selection(
    state: &UiSnapshot,
    report: &Value,
    node: &Value,
    by_id: &HashMap<&str, &Value>,
) -> Element {
    let tools = &state.document_tools;
    let draft = &tools["draft"];
    let enabled = flag(tools, "editable") && !state.busy && !state.compare_original;
    let id = string(node, "id");
    let patch = tag_patch(draft, &id);
    let changed = patch.as_object().is_some_and(|value| !value.is_empty());
    let apply_id = id.clone();
    let parent = node["parent"].as_str();
    let siblings = parent.and_then(|id| by_id.get(id)).map_or_else(
        || items(&report["roots"]),
        |parent| items(&parent["children"]),
    );
    let index = siblings.iter().position(|value| value == &id).unwrap_or(0);
    let mut up = siblings.to_vec();
    let mut down = up.clone();
    if index > 0 {
        up.swap(index, index - 1);
    }
    if index + 1 < down.len() {
        down.swap(index, index + 1);
    }
    let up_parent = parent.map(str::to_owned);
    let down_parent = up_parent.clone();
    let previous = index
        .checked_sub(1)
        .and_then(|index| siblings.get(index))
        .and_then(Value::as_str)
        .and_then(|id| by_id.get(id));
    let nest_parent = previous.map(|node| string(node, "id"));
    let nest_index = previous.map_or(0, |node| items(&node["children"]).len());
    let nest_id = id.clone();
    let parent_node = parent.and_then(|id| by_id.get(id));
    let grandparent = parent_node
        .and_then(|node| node["parent"].as_str())
        .map(str::to_owned);
    let grand_siblings = grandparent
        .as_deref()
        .and_then(|id| by_id.get(id))
        .map_or_else(|| items(&report["roots"]), |node| items(&node["children"]));
    let promote_index = parent
        .and_then(|parent| grand_siblings.iter().position(|value| value == parent))
        .map_or(0, |index| index + 1);
    let promote_id = id.clone();
    let delete_id = id.clone();
    let add_parent = id.clone();
    let add_index = items(&node["children"]).len();
    let add_role = draft_value(draft, "tagNewRole", "P");
    let page = node["page"]
        .as_u64()
        .map(|value| value as usize)
        .or_else(|| current_page(state));
    let navigate_page = node["page"]
        .as_u64()
        .and_then(|index| state.pages.get(index as usize))
        .map(|page| page.id.clone());
    rsx! {StackPanel{spacing:10.0,
        {icon_heading(format!("Selected tag: {}",string(node,"role")),"text")}
        {input(draft,"Semantic role",format!("tagRole:{id}"),node["role"].as_str().unwrap_or("P"))}
        {caption("Common roles: P for paragraph, H1–H6 for headings, Figure, Link, Table, TR, TH, TD, L and LI.")}
        {multiline(draft,"Alternative description",format!("tagAlt:{id}"),node["alt_text"].as_str().unwrap_or_default())}
        {panel_button("tag-apply-properties","Apply tag properties","accept",enabled&&changed,true,move||tag(json!({"type":"patch_node","id":apply_id,"patch":patch})))}
        {action_grid([
            panel_button("tag-move-up","Earlier in reading order","up",enabled&&index>0,false,move||tag(json!({"type":"reorder_children","parent":up_parent,"children":up}))),
            panel_button("tag-move-down","Later in reading order","down",enabled&&index+1<siblings.len(),false,move||tag(json!({"type":"reorder_children","parent":down_parent,"children":down}))),
        ],2)}
        {panel_button("tag-show-page","Show associated page","page-single",navigate_page.is_some()&&!state.busy,false,move||{if let Some(id)=&navigate_page{crate::toolbars::navigate_to_page(id);}})}
        Expander{name:"tag-details",AutomationProperties.name:Some("Tag details and hierarchy".into()),header:expander_heading("Tag details and hierarchy","tag"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
            StackPanel{spacing:10.0,margin:(0.0,10.0),
                {field_grid([input(draft,"Title",format!("tagTitle:{id}"),node["title"].as_str().unwrap_or_default()),input(draft,"Language",format!("tagLanguage:{id}"),node["language"].as_str().unwrap_or_default())],2)}
                {multiline(draft,"Replacement text for assistive technology",format!("tagActualText:{id}"),node["actual_text"].as_str().unwrap_or_default())}
                {caption("Use Apply tag properties above to save these fields. Empty edited fields remove the corresponding override.")}
                {action_grid([
                    panel_button("tag-indent","Nest under previous tag","forward",enabled&&nest_parent.is_some(),false,move||tag(json!({"type":"move_node","id":nest_id,"parent":nest_parent,"index":nest_index}))),
                    panel_button("tag-outdent","Promote one level","back",enabled&&parent_node.is_some(),false,move||tag(json!({"type":"move_node","id":promote_id,"parent":grandparent,"index":promote_index}))),
                    panel_button("tag-ungroup","Ungroup this tag","ungroup",enabled,false,move||tag(json!({"type":"delete_node","id":delete_id}))),
                ],2)}
                {input(draft,"New child role","tagNewRole","P")}
                {panel_button("tag-add-child","Add child tag","add",enabled&&!add_role.trim().is_empty(),false,move||tag(json!({"type":"create_node","parent":add_parent,"index":add_index,"role":add_role,"page":page})))}
            }
        }
    }}
}
