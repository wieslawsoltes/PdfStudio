//! Native original-content selection and contextual object properties.
//! Geometry is supplied by the host in displayed-page normalized coordinates;
//! all mutations still pass through the reusable PDF editor's transactions.

use crate::pdf_path_geometry::{self as paths, Handle, Node, Segment};
use crate::{command, dispatch, pdf_object_geometry as geometry, state::UiSnapshot, widgets::*};
use ferroui_base::layout::HorizontalAlignment;
use ferroui_base::media::TextWrapping;
use ferroui_controls::primitives::{SelectingItemsControl, ToggleButton};
use ferroui_controls::TextBox;
use ferroui_view::prelude::*;
use serde_json::{json, Value};
use std::rc::Rc;

#[path = "pdf_text_frame.rs"]
mod text_frame;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PathVisual {
    pub segments: Vec<Segment>,
    pub paint: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ObjectVisual {
    pub id: String,
    pub fingerprint: String,
    pub parent_id: Option<String>,
    pub bounds: geometry::Bounds,
    pub transform: bool,
    pub duplicate: bool,
    pub copy: bool,
    pub delete: bool,
    pub edit_path: bool,
    pub path: Option<Rc<PathVisual>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Scene {
    pub source_id: String,
    pub page_index: u64,
    pub revision: String,
    pub objects: Vec<ObjectVisual>,
    pub selected: Vec<String>,
    pub multi_select: bool,
    pub keep_aspect: bool,
    pub editable: bool,
    pub can_paste: bool,
    pub node_mode: bool,
    pub node: Option<Node>,
}

fn string(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_string()
}
fn flag(value: &Value, key: &str) -> bool {
    value[key].as_bool().unwrap_or(false)
}
fn items(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn path_visual(value: &Value) -> Option<Rc<PathVisual>> {
    let source = value["segments"].as_array()?;
    if source.is_empty() {
        return None;
    }
    let read = |value: &Value| {
        let point: [f64; 2] = serde_json::from_value(value.clone()).ok()?;
        paths::valid_point(point).then_some(point)
    };
    let segments = source
        .iter()
        .map(|segment| {
            Some(match segment["type"].as_str()? {
                "move" => Segment::Move(read(&segment["to"])?),
                "line" => Segment::Line(read(&segment["to"])?),
                "cubic" => Segment::Cubic {
                    control1: read(&segment["control1"])?,
                    control2: read(&segment["control2"])?,
                    to: read(&segment["to"])?,
                },
                "close" => Segment::Close,
                _ => return None,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Rc::new(PathVisual {
        segments,
        paint: string(value, "paint"),
    }))
}

impl Scene {
    pub fn from_snapshot(state: &UiSnapshot) -> Self {
        let editing = &state.pdf_editing;
        if !flag(editing, "loaded") {
            return Self::default();
        }
        let objects = items(&editing["objects"])
            .iter()
            .filter_map(|object| {
                // Keep fully clipped records in the inspector, but never
                // manufacture canvas hit targets for invisible content.
                if object["visible"].as_bool() == Some(false) {
                    return None;
                }
                let bounds: [f64; 4] = serde_json::from_value(object["viewBounds"].clone()).ok()?;
                let id = string(object, "id");
                if id.is_empty() || !geometry::valid(bounds) {
                    return None;
                }
                Some(ObjectVisual {
                    id,
                    fingerprint: string(object, "fingerprint"),
                    parent_id: object["parent_id"].as_str().map(str::to_owned),
                    bounds,
                    transform: flag(&object["capabilities"], "transform"),
                    duplicate: flag(&object["capabilities"], "duplicate"),
                    copy: flag(&object["capabilities"], "copy"),
                    delete: flag(&object["capabilities"], "delete"),
                    edit_path: flag(&object["capabilities"], "edit_path"),
                    path: path_visual(&object["viewPath"]),
                })
            })
            .collect();
        Self {
            source_id: string(editing, "sourceId"),
            page_index: editing["pageIndex"].as_u64().unwrap_or(0),
            revision: string(editing, "objectRevision"),
            objects,
            selected: items(&editing["selectedObjectIds"])
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            multi_select: editing["draft"]["objectMultiSelect"].as_str() == Some("true"),
            keep_aspect: editing["draft"]["objectKeepAspect"].as_str() == Some("true"),
            editable: flag(editing, "editable") && !state.busy,
            can_paste: flag(editing, "canPaste"),
            node_mode: editing["draft"]["objectPathMode"].as_str() == Some("nodes"),
            node: editing["draft"]["objectNodeSegment"]
                .as_str()
                .and_then(|index| index.parse().ok())
                .map(|segment| Node {
                    segment,
                    handle: Handle::from_key(
                        editing["draft"]["objectNodeHandle"]
                            .as_str()
                            .unwrap_or("anchor"),
                    ),
                }),
        }
    }
    pub fn selection(&self) -> Vec<ObjectVisual> {
        self.objects
            .iter()
            .filter(|object| self.selected.contains(&object.id))
            .cloned()
            .collect()
    }
    pub fn selection_bounds(&self) -> Option<geometry::Bounds> {
        geometry::union(self.selection().into_iter().map(|object| object.bounds))
    }

    pub fn selected_path(&self) -> Option<&ObjectVisual> {
        if !self.node_mode || self.selected.len() != 1 {
            return None;
        }
        self.objects.iter().find(|object| {
            self.selected[0] == object.id && object.edit_path && object.path.is_some()
        })
    }

    fn ancestors(&self, object: &ObjectVisual) -> Vec<String> {
        let mut ids = Vec::new();
        let mut parent = object.parent_id.as_deref();
        while let Some(id) = parent {
            if ids.iter().any(|previous| previous == id) {
                break;
            }
            ids.push(id.to_owned());
            parent = self
                .objects
                .iter()
                .find(|object| object.id == id)
                .and_then(|object| object.parent_id.as_deref());
        }
        ids
    }

    pub fn selected_ancestor(&self, object: &ObjectVisual) -> Option<ObjectVisual> {
        self.ancestors(object)
            .iter()
            .find(|id| self.selected.contains(id))
            .and_then(|id| self.objects.iter().find(|object| &object.id == id))
            .cloned()
    }

    /// A Form and its descendants cannot be transformed simultaneously. The
    /// newly selected object wins, matching the host's selection transaction.
    pub fn selection_with(&self, object: ObjectVisual) -> Vec<ObjectVisual> {
        let ancestors = self.ancestors(&object);
        let mut selected = self
            .selection()
            .into_iter()
            .filter(|selected| {
                selected.id != object.id
                    && !ancestors.contains(&selected.id)
                    && !self.ancestors(selected).contains(&object.id)
            })
            .collect::<Vec<_>>();
        selected.push(object);
        selected
    }
}

fn option(key: &'static str, value: &str) {
    if crate::snapshot().pdf_editing["draft"][key].as_str() != Some(value) {
        dispatch(json!({"type":"pdf-option","key":key,"value":value}));
    }
}
fn input(draft: &Value, label: &'static str, key: &'static str) -> Element {
    field(
        label,
        format!("pdf-{key}"),
        string(draft, key),
        move |value| option(key, value),
    )
}
fn toggle(draft: &Value, label: &'static str, key: &'static str) -> Element {
    check_box()
        .name(format!("pdf-{key}"))
        .content(label)
        .min_height(44.0)
        .is_checked(Some(draft[key].as_str() == Some("true")))
        .on_changed(ToggleButton::is_checked_property(), move |value| {
            option(
                key,
                if value.unwrap_or(false) {
                    "true"
                } else {
                    "false"
                },
            )
        })
        .into_element()
}
fn object_label(object: &Value, index: usize) -> String {
    let kind = match object["kind"].as_str().unwrap_or_default() {
        "text" => "Text",
        "image" => "Image",
        "path" => "Shape",
        "form" => "Group",
        "shading" => "Shading",
        _ => "Object",
    };
    let preview = object["text"]
        .as_str()
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let preview = preview.chars().take(64).collect::<String>();
    if preview.is_empty() {
        format!("{} · {kind}", index + 1)
    } else {
        format!("{} · {kind}: {preview}", index + 1)
    }
}

fn path_panel(editing: &Value, object: &Value, enabled: bool) -> Element {
    let Some(path) = path_visual(&object["viewPath"]) else {
        return Element::Empty;
    };
    let draft = &editing["draft"];
    let active = Node {
        segment: string(draft, "objectNodeSegment").parse().unwrap_or(0),
        handle: Handle::from_key(&string(draft, "objectNodeHandle")),
    };
    let all_nodes = paths::nodes(&path.segments)
        .map(|(node, _)| node)
        .collect::<Vec<_>>();
    let active_index = all_nodes
        .iter()
        .position(|node| *node == active)
        .unwrap_or(0);
    let first = active_index / 128 * 128;
    let visible = all_nodes
        .iter()
        .copied()
        .skip(first)
        .take(128)
        .collect::<Vec<_>>();
    let last = first + visible.len();
    let selected_index = visible
        .iter()
        .position(|node| *node == active)
        .map_or(-1, |index| index as i32);
    let choices = visible
        .iter()
        .map(|node| {
            combo_box_item()
                .child(format!(
                    "Segment {} · {}",
                    node.segment + 1,
                    match node.handle {
                        Handle::Anchor => "Anchor",
                        Handle::Control1 => "Start handle",
                        Handle::Control2 => "End handle",
                    }
                ))
                .into_element()
        })
        .collect::<Vec<_>>();
    let segment = active.segment;
    let handle = active.handle.key();
    let current = path.segments.get(segment);
    let is_line = matches!(current, Some(Segment::Line(_)));
    let is_curve = matches!(current, Some(Segment::Cubic { .. }));
    let has_node = paths::point(&path.segments, active).is_some();
    let can_delete = has_node
        && active.handle == Handle::Anchor
        && paths::anchor_count(&path.segments, segment) > 2;
    let mode = string(draft, "objectPathMode") == "nodes";
    let previous = all_nodes.get(first.saturating_sub(128)).copied();
    let next = all_nodes.get(last).copied();
    rsx! {Expander{name:"pdf-object-path-section",AutomationProperties.name:Some("Vector nodes".into()),header:expander_heading("Vector nodes","nodes"),is_expanded:mode,horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
        StackPanel{spacing:10.0,margin:(0.0,10.0),is_enabled:enabled,
            {caption("Move anchors and Bézier handles directly on the page. Shift keeps movement straight or opposite handles aligned.")}
            {panel_action_rows([
                panel_button("pdf-object-path-start","Edit nodes","nodes",enabled,mode,||dispatch(json!({"type":"pdf-object-path-mode","value":"nodes"}))),
                panel_button("pdf-object-path-finish","Finish nodes","accept",enabled&&mode,false,||dispatch(json!({"type":"pdf-object-path-mode","value":"object"}))),
            ])}
            {combo_box().name("pdf-object-node-list").automation_properties_name(Some("Path node or handle".into())).min_height(44.0)
                .horizontal_alignment(HorizontalAlignment::Stretch).selected_index(selected_index)
                .on_changed(SelectingItemsControl::selected_index_property(),move|index|{
                    if let Some(node)=visible.get(*index as usize){
                        let latest=crate::snapshot();
                        if latest.pdf_editing["draft"]["objectNodeSegment"].as_str()!=Some(node.segment.to_string().as_str()) || latest.pdf_editing["draft"]["objectNodeHandle"].as_str()!=Some(node.handle.key()) {
                            dispatch(json!({"type":"pdf-object-node-select","segment":node.segment,"handle":node.handle.key(),"objectRevision":latest.pdf_editing["objectRevision"]}));
                        }
                    }
                }).children(choices).into_element()}
            Border{is_visible:all_nodes.len()>128,
                StackPanel{spacing:8.0,
                    {caption(format!("Handles {}–{} of {}",first+1,last,all_nodes.len()))}
                    {panel_action_rows([
                        panel_button("pdf-object-node-previous","Previous handles","back",first>0,false,move||{if let Some(node)=previous{dispatch(json!({"type":"pdf-object-node-select","segment":node.segment,"handle":node.handle.key()}));}}),
                        panel_button("pdf-object-node-next","Next handles","forward",next.is_some(),false,move||{if let Some(node)=next{dispatch(json!({"type":"pdf-object-node-select","segment":node.segment,"handle":node.handle.key()}));}}),
                    ])}
                }
            }
            {field_grid([input(draft,"Node X (pt)","objectNodeX"),input(draft,"Node Y (pt)","objectNodeY")],2)}
            {panel_button("pdf-object-node-position","Apply node position","accept",enabled&&has_node,false,move||dispatch(json!({"type":"pdf-object-node-move","segment":segment,"handle":handle})))}
            {panel_action_rows([
                panel_button("pdf-object-node-insert","Insert midpoint","add",enabled&&(is_line||is_curve),false,move||dispatch(json!({"type":"pdf-object-node-insert","segment":segment,"t":0.5}))),
                panel_button("pdf-object-node-delete","Delete node","delete",enabled&&can_delete,false,move||dispatch(json!({"type":"pdf-object-node-delete","segment":segment}))),
                panel_button("pdf-object-node-line","Straight segment","line",enabled&&is_curve,false,move||dispatch(json!({"type":"pdf-object-node-convert","segment":segment,"kind":"line"}))),
                panel_button("pdf-object-node-curve","Curve segment","bezier",enabled&&is_line,false,move||dispatch(json!({"type":"pdf-object-node-convert","segment":segment,"kind":"cubic"}))),
            ])}
            Border{is_visible:has_node&&!can_delete,{caption("A subpath keeps at least two anchors. Select an anchor to delete a node; curve handles are adjusted or converted with the segment.")}}
        }
    }}
}

pub(crate) fn panel(state: &UiSnapshot) -> Element {
    let editing = &state.pdf_editing;
    let draft = &editing["draft"];
    let objects = items(&editing["objects"]);
    let selected_ids = items(&editing["selectedObjectIds"]);
    let selected = objects
        .iter()
        .filter(|object| selected_ids.iter().any(|id| id == &object["id"]))
        .collect::<Vec<_>>();
    let count = selected.len();
    let enabled = flag(editing, "editable") && !state.busy;
    let capable = |key: &str| {
        enabled
            && count > 0
            && selected
                .iter()
                .all(|object| flag(&object["capabilities"], key))
    };
    let transform = capable("transform");
    let style = capable("style");
    let text = count == 1 && selected[0]["kind"].as_str() == Some("text");
    let image = count == 1 && selected[0]["kind"].as_str() == Some("image");
    let text_edit = text && capable("replace_text");
    let image_edit = image && capable("replace_image");
    let crop = image && capable("clip");
    let reflow = text && capable("reflow_text");
    let path_edit = count == 1 && capable("edit_path");
    let can_duplicate = capable("duplicate");
    let can_copy = capable("copy");
    let shapes = count > 0
        && selected
            .iter()
            .all(|object| object["kind"].as_str() == Some("path"));
    let mode = state.tool == "pdf-object";
    let page_size = 128;
    let last_page = objects.len().saturating_sub(1) / page_size;
    let page = string(draft, "objectListPage")
        .parse::<usize>()
        .unwrap_or(0)
        .min(last_page);
    let start = page * page_size;
    let visible = objects
        .iter()
        .enumerate()
        .skip(start)
        .take(page_size)
        .collect::<Vec<_>>();
    let choices = visible
        .iter()
        .map(|(index, object)| {
            combo_box_item()
                .child(object_label(object, *index))
                .into_element()
        })
        .collect::<Vec<_>>();
    let ids = visible
        .iter()
        .map(|(_, object)| string(object, "id"))
        .collect::<Vec<_>>();
    let selected_index = visible
        .iter()
        .position(|(_, object)| selected_ids.iter().any(|id| id == &object["id"]))
        .map_or(-1, |index| index as i32);
    let reasons = selected
        .iter()
        .filter_map(|object| object["unsupported_reason"].as_str())
        .filter(|value| !value.is_empty())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
        .join("\n");
    rsx! {StackPanel{spacing:12.0,
        {icon_heading("Page objects","select")}
        {caption("Select text, images and graphics on the page. Drag to move; use handles to resize.")}
        {panel_action_rows([
            panel_button("pdf-object-mode","Select objects","select",enabled,mode,||command("pdf-object-mode")),
            panel_button("pdf-object-pan","Pan page","pan",!state.busy,state.tool=="pan",||dispatch(json!({"type":"tool","tool":"pan"}))),
        ])}
        {toggle(draft,"Select multiple objects","objectMultiSelect")}
        {caption(if count==0 {format!("{} {} on this page",objects.len(),if objects.len()==1{"object"}else{"objects"})} else {format!("{count} {} selected",if count==1{"object"}else{"objects"})})}
        Expander{name:"pdf-object-list-section",AutomationProperties.name:Some("Choose an object".into()),header:expander_heading("Choose an object","select"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
            StackPanel{spacing:10.0,margin:(0.0,10.0),
                {if choices.is_empty(){caption("No page objects were found.")}else{combo_box().name("pdf-object-list")
                    .automation_properties_name(Some("Page object".into())).min_height(44.0).horizontal_alignment(HorizontalAlignment::Stretch)
                    .selected_index(selected_index).is_enabled(!state.busy)
                    .on_changed(SelectingItemsControl::selected_index_property(),move |index|{
                        if let Some(id)=ids.get(*index as usize){
                            let current=crate::snapshot();
                            let active=items(&current.pdf_editing["selectedObjectIds"]).iter().any(|value|value.as_str()==Some(id));
                            if !active {dispatch(json!({"type":"pdf-object-select","id":id,"additive":current.pdf_editing["draft"]["objectMultiSelect"].as_str()==Some("true")}));}
                        }
                    }).children(choices).into_element()}}
                Border{is_visible:last_page>0,
                    StackPanel{spacing:8.0,
                        {caption(format!("Objects {}–{} of {}",start+1,(start+page_size).min(objects.len()),objects.len()))}
                        {panel_action_rows([
                            panel_button("pdf-object-list-previous","Previous","back",page>0,false,move ||option("objectListPage",&page.saturating_sub(1).to_string())),
                            panel_button("pdf-object-list-next","Next","forward",page<last_page,false,move ||option("objectListPage",&(page+1).to_string())),
                        ])}
                    }
                }
                {panel_action_rows([
                    panel_button("pdf-object-select-all","Select all","select-all",enabled&&!objects.is_empty(),false,||command("pdf-object-select-all")),
                    panel_button("pdf-object-clear","Clear selection","close",count>0,false,||command("pdf-object-clear")),
                ])}
            }
        }
        {crate::font_tools::import_panel(editing,enabled)}
        Border{is_visible:count>0,
            StackPanel{spacing:10.0,
                Border{is_visible:!reasons.is_empty(),{caption(reasons)}}
                {panel_action_rows([
                    panel_button("pdf-object-duplicate","Duplicate","duplicate",can_duplicate,false,||command("pdf-object-duplicate")),
                    panel_button("pdf-object-delete","Delete","delete",capable("delete"),false,||command("pdf-object-delete")),
                ])}
                Expander{name:"pdf-object-geometry-section",AutomationProperties.name:Some("Position & size".into()),header:expander_heading("Position & size","move"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                    StackPanel{spacing:10.0,margin:(0.0,10.0),is_enabled:transform,
                        {field_grid([input(draft,"X (pt)","objectX"),input(draft,"Y (pt)","objectY"),input(draft,"Width (pt)","objectWidth"),input(draft,"Height (pt)","objectHeight")],2)}
                        {toggle(draft,"Keep aspect ratio","objectKeepAspect")}
                        {caption("Position is measured from the displayed page’s top-left corner.")}
                        {panel_button("pdf-object-geometry","Apply position & size","accept",transform,true,||command("pdf-object-geometry"))}
                        {panel_action_rows([
                            panel_button("pdf-object-rotate-left","Rotate left","rotate-left",transform,false,||dispatch(json!({"type":"pdf-object-rotate","degrees":-90}))),
                            panel_button("pdf-object-rotate-right","Rotate right","rotate",transform,false,||dispatch(json!({"type":"pdf-object-rotate","degrees":90}))),
                            panel_button("pdf-object-flip-horizontal","Flip horizontal","flip-horizontal",transform,false,||dispatch(json!({"type":"pdf-object-flip","axis":"horizontal"}))),
                            panel_button("pdf-object-flip-vertical","Flip vertical","flip-vertical",transform,false,||dispatch(json!({"type":"pdf-object-flip","axis":"vertical"}))),
                        ])}
                        {input(draft,"Rotation (degrees)","objectRotation")}
                        {panel_button("pdf-object-rotate","Apply rotation","rotate",transform,false,||command("pdf-object-rotate"))}
                    }
                }
                Expander{name:"pdf-object-text-section",AutomationProperties.name:Some("Text content".into()),header:expander_heading("Text content","text"),is_visible:text,is_expanded:text_edit,horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                    StackPanel{spacing:10.0,margin:(0.0,10.0),is_enabled:text_edit,
                        {text_box().name("pdf-objectText").automation_properties_name(Some("Object text".into())).text(string(draft,"objectText"))
                            .accepts_return(true).text_wrapping(TextWrapping::Wrap).min_height(100.0).max_height(220.0)
                            .on_changed(TextBox::text_property(),|value|option("objectText",value.as_deref().unwrap_or_default())).into_element()}
                        {if text {field_grid([input(draft,"Font size","objectFontSize"),input(draft,"Text color (#RRGGBB)","objectFill")],2)} else {border().into_element()}}
                        {caption(format!("Replacement font: {}",editing["fontName"].as_str().unwrap_or("DejaVu Sans")))}
                        {panel_action_rows([
                            panel_button("pdf-object-font","Choose font…","text",text_edit,false,||command("pdf-object-font")),
                            panel_button("pdf-object-reset-font","Default font","refresh",text_edit,false,||command("pdf-object-reset-font")),
                        ])}
                        {panel_button("pdf-object-text","Apply text","accept",text_edit,true,||command("pdf-object-text"))}
                    }
                }
                {if text&&selected[0]["capabilities"]["reflow_text"].as_bool()==Some(true){text_frame::panel(editing,reflow)}else{Element::Empty}}
                {if count==1&&selected[0]["kind"].as_str()==Some("path"){path_panel(editing,selected[0],path_edit)}else{Element::Empty}}
                Border{is_visible:image,
                    {panel_button("pdf-object-replace-image","Replace image…","image",image_edit,false,||command("pdf-replace-image"))}
                }
                Border{is_visible:image&&capable("promote_inline_image"),
                    StackPanel{spacing:8.0,
                        {caption("Convert this inline image to an independent image object to replace its content.")}
                        {panel_button("pdf-object-promote-inline-image","Make image editable","image",capable("promote_inline_image"),false,||command("pdf-object-promote-inline-image"))}
                    }
                }
                Expander{name:"pdf-object-crop-section",AutomationProperties.name:Some("Crop image".into()),header:expander_heading("Crop image","crop"),is_visible:image,horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                    StackPanel{spacing:10.0,margin:(0.0,10.0),is_enabled:crop,
                        {field_grid([input(draft,"Left inset (pt)","objectCropLeft"),input(draft,"Right inset (pt)","objectCropRight"),input(draft,"Top inset (pt)","objectCropTop"),input(draft,"Bottom inset (pt)","objectCropBottom")],2)}
                        {caption("Cropping changes the visible area while retaining the image content.")}
                        {panel_button("pdf-object-crop","Apply image crop","crop",crop,true,||command("pdf-object-crop"))}
                    }
                }
                Expander{name:"pdf-object-style-section",AutomationProperties.name:Some("Appearance".into()),header:expander_heading("Appearance","appearance"),is_visible:style,is_expanded:style&&!text&&!image,horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                    StackPanel{spacing:10.0,margin:(0.0,10.0),
                        {if shapes {rsx! {StackPanel{spacing:10.0,
                            {input(draft,"Fill (#RRGGBB)","objectFill")}
                            {panel_button("pdf-object-fill","Apply fill","fill",style,false,||dispatch(json!({"type":"pdf-object-style","target":"fill"})))}
                            {field_grid([input(draft,"Stroke (#RRGGBB)","objectStroke"),input(draft,"Stroke width (pt)","objectStrokeWidth")],2)}
                            {panel_button("pdf-object-stroke","Apply stroke","line",style,false,||dispatch(json!({"type":"pdf-object-style","target":"stroke"})))}
                        }}} else {border().into_element()}}
                        {input(draft,"Opacity (0–1)","objectOpacity")}
                        {panel_button("pdf-object-opacity","Apply opacity","appearance",style,false,||dispatch(json!({"type":"pdf-object-style","target":"opacity"})))}
                    }
                }
                Expander{name:"pdf-object-arrange-section",AutomationProperties.name:Some("Arrange & align".into()),header:expander_heading("Arrange & align","align-left"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                    StackPanel{spacing:10.0,margin:(0.0,10.0),
                        {panel_action_rows([
                            panel_button("pdf-object-group","Group objects","group",count>1&&capable("group"),false,||command("pdf-object-group")),
                            panel_button("pdf-object-ungroup","Ungroup","ungroup",count==1&&capable("ungroup"),false,||command("pdf-object-ungroup")),
                        ])}
                        {panel_action_rows([
                            panel_button("pdf-object-front","Bring to front","bring-front",capable("arrange"),false,||dispatch(json!({"type":"pdf-object-arrange","position":"front"}))),
                            panel_button("pdf-object-back","Send to back","send-back",capable("arrange"),false,||dispatch(json!({"type":"pdf-object-arrange","position":"back"}))),
                            panel_button("pdf-object-forward","Bring forward","up",capable("arrange"),false,||dispatch(json!({"type":"pdf-object-arrange","position":"forward"}))),
                            panel_button("pdf-object-backward","Send backward","down",capable("arrange"),false,||dispatch(json!({"type":"pdf-object-arrange","position":"backward"}))),
                        ])}
                        Border{is_visible:count>1,
                            StackPanel{spacing:10.0,
                                {caption("Align the selected objects to their shared bounds.")}
                                {action_grid([
                                    panel_button("pdf-object-align-left","Left","align-left",transform,false,||dispatch(json!({"type":"pdf-object-align","alignment":"left"}))),
                                    panel_button("pdf-object-align-center","Center","align-center",transform,false,||dispatch(json!({"type":"pdf-object-align","alignment":"center"}))),
                                    panel_button("pdf-object-align-right","Right","align-right",transform,false,||dispatch(json!({"type":"pdf-object-align","alignment":"right"}))),
                                    panel_button("pdf-object-align-top","Top","align-top",transform,false,||dispatch(json!({"type":"pdf-object-align","alignment":"top"}))),
                                    panel_button("pdf-object-align-middle","Middle","align-middle",transform,false,||dispatch(json!({"type":"pdf-object-align","alignment":"middle"}))),
                                    panel_button("pdf-object-align-bottom","Bottom","align-bottom",transform,false,||dispatch(json!({"type":"pdf-object-align","alignment":"bottom"}))),
                                ],2)}
                                {panel_action_rows([
                                    panel_button("pdf-object-distribute-horizontal","Space across","distribute-horizontal",transform&&count>2,false,||dispatch(json!({"type":"pdf-object-distribute","axis":"horizontal"}))),
                                    panel_button("pdf-object-distribute-vertical","Space down","distribute-vertical",transform&&count>2,false,||dispatch(json!({"type":"pdf-object-distribute","axis":"vertical"}))),
                                ])}
                            }
                        }
                    }
                }
            }
        }
        Expander{name:"pdf-object-clipboard-section",AutomationProperties.name:Some("Clipboard & shortcuts".into()),header:expander_heading("Clipboard & shortcuts","paste"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
            StackPanel{spacing:10.0,margin:(0.0,10.0),
                Border{is_visible:!string(editing,"clipboardLabel").is_empty(),{caption(string(editing,"clipboardLabel"))}}
                {panel_action_rows([
                    panel_button("pdf-object-copy","Copy objects","copy",can_copy,false,||command("pdf-object-copy")),
                    panel_button("pdf-object-cut","Cut objects","cut",can_copy&&capable("delete"),false,||command("pdf-object-cut")),
                    panel_button("pdf-object-paste","Paste objects","paste",enabled&&flag(editing,"canPaste"),false,||command("pdf-object-paste")),
                    panel_button("pdf-object-paste-in-place","Paste in place","paste",enabled&&flag(editing,"canPaste"),false,||command("pdf-object-paste-in-place")),
                ])}
                {caption("Copy objects, open another PDF or project, then paste them into the selected page.")}
                {caption("Shift-click selects multiple objects. Arrow keys move by 1 pt; Shift moves by 10 pt. Shift-drag constrains movement or preserves resize proportions.")}
            }
        }
    }}
}
