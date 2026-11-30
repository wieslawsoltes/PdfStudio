//! Native original-content selection and contextual object properties.
//! Immutable paint geometry is indexed once per document revision/projection;
//! selection snapshots reuse it without reparsing or cloning page geometry.

use crate::pdf_path_geometry::{self as paths, Handle, Node, Segment};
use crate::{command, dispatch, pdf_object_geometry as geometry, state::UiSnapshot, widgets::*};
use ferroui_base::layout::HorizontalAlignment;
use ferroui_base::media::TextWrapping;
use ferroui_controls::TextBox;
use ferroui_controls::primitives::{SelectingItemsControl, ToggleButton};
use ferroui_view::prelude::*;
use pdf_studio_selection as picking;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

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
    pub kind: String,
    pub visible: bool,
    pub bounds: geometry::Bounds,
    pub transform: bool,
    pub duplicate: bool,
    pub copy: bool,
    pub delete: bool,
    pub edit_path: bool,
    pub path: Option<Rc<PathVisual>>,
}

/// Completed paint-visibility answers for lazy alignment targets. The owning
/// Scene scopes this to immutable index identity; zoom changes clear it.
#[derive(Default)]
pub(crate) struct SnapVisibilityCache {
    metric: Option<[u64; 2]>,
    values: HashMap<usize, bool>,
}

impl SnapVisibilityCache {
    pub fn bind(&mut self, metric: [f64; 2]) {
        let metric = metric.map(f64::to_bits);
        if self.metric != Some(metric) {
            self.values.clear();
            self.metric = Some(metric);
        }
    }
    pub fn get(&self, key: usize) -> Option<bool> {
        self.values.get(&key).copied()
    }
    pub fn insert(&mut self, key: usize, visible: bool) {
        if self.values.len() >= 4096 && !self.values.contains_key(&key) {
            self.values.clear();
        }
        self.values.insert(key, visible);
    }
}

#[derive(Clone, Default)]
pub(crate) struct Scene {
    pub source_id: String,
    pub page_index: u64,
    pub revision: String,
    pub view_key: String,
    pub objects: Rc<Vec<ObjectVisual>>,
    pub lookup: Rc<HashMap<String, usize>>,
    pub index: Option<Rc<picking::HitIndex>>,
    pub snap_index: Option<Rc<picking::SnapIndex>>,
    pub snap_visibility: Rc<RefCell<SnapVisibilityCache>>,
    pub children: Rc<HashMap<usize, Vec<usize>>>,
    pub group_leaves: Rc<HashMap<usize, usize>>,
    pub selected: Vec<String>,
    pub selected_indices: Rc<Vec<usize>>,
    selected_bounds: Option<geometry::Bounds>,
    pub can_transform_selection: bool,
    target_cache: Rc<RefCell<HashMap<(usize, bool), Option<usize>>>>,
    pub selected_set: HashSet<String>,
    pub selection_revision: u64,
    pub isolation_id: Option<String>,
    pub selection_filter: String,
    pub select_through: bool,
    pub snap: bool,
    pub snap_page: bool,
    pub marquee_mode: String,
    pub selection_drag: String,
    pub hit_stack: Vec<String>,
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
fn pair(value: &Value) -> Option<[f64; 2]> {
    let point = [value[0].as_f64()?, value[1].as_f64()?];
    point
        .iter()
        .all(|v| v.is_finite() && v.abs() <= 1e12)
        .then_some(point)
}
fn segments(value: &Value) -> Option<Vec<Segment>> {
    value
        .as_array()?
        .iter()
        .map(|segment| {
            Some(match segment["type"].as_str()? {
                "move" => Segment::Move(pair(&segment["to"])?),
                "line" => Segment::Line(pair(&segment["to"])?),
                "cubic" => Segment::Cubic {
                    control1: pair(&segment["control1"])?,
                    control2: pair(&segment["control2"])?,
                    to: pair(&segment["to"])?,
                },
                "close" => Segment::Close,
                _ => return None,
            })
        })
        .collect()
}
fn path_visual(value: &Value) -> Option<Rc<PathVisual>> {
    let segments = segments(&value["segments"])?;
    (!segments.is_empty()).then(|| {
        Rc::new(PathVisual {
            segments,
            paint: string(value, "paint"),
        })
    })
}
fn pick_segments(value: &Value) -> Option<Vec<picking::Segment>> {
    Some(
        segments(value)?
            .into_iter()
            .map(|s| match s {
                Segment::Move(p) => picking::Segment::Move(p),
                Segment::Line(p) => picking::Segment::Line(p),
                Segment::Cubic {
                    control1,
                    control2,
                    to,
                } => picking::Segment::Cubic {
                    control1,
                    control2,
                    to,
                },
                Segment::Close => picking::Segment::Close,
            })
            .collect(),
    )
}
fn matrix(value: &Value) -> Option<[f64; 6]> {
    let a = value.as_array()?;
    if a.len() != 6 {
        return None;
    }
    let mut result = [0.0; 6];
    for (out, input) in result.iter_mut().zip(a) {
        *out = input.as_f64()?;
    }
    result.iter().all(|v| v.is_finite()).then_some(result)
}
fn shape(value: &Value, bounds: geometry::Bounds) -> picking::Shape {
    let hit = &value["viewHit"];
    if flag(hit, "truncated") {
        return picking::Shape::Bounds(bounds);
    }
    if let Some(segments) = pick_segments(&hit["path"]) {
        let stroke = &hit["stroke"];
        let stroke = (!stroke.is_null()).then(|| picking::StrokeStyle {
            width: stroke["width"].as_f64().unwrap_or(1.0),
            cap: match stroke["cap"].as_u64() {
                Some(1) => picking::LineCap::Round,
                Some(2) => picking::LineCap::Square,
                _ => picking::LineCap::Butt,
            },
            join: match stroke["join"].as_u64() {
                Some(1) => picking::LineJoin::Round,
                Some(2) => picking::LineJoin::Bevel,
                _ => picking::LineJoin::Miter,
            },
            miter_limit: stroke["miter_limit"].as_f64().unwrap_or(10.0),
            dash: items(&stroke["dash"])
                .iter()
                .filter_map(Value::as_f64)
                .collect(),
            dash_offset: stroke["dash_phase"].as_f64().unwrap_or(0.0),
        });
        return picking::Shape::Path(picking::Path {
            segments,
            transform: matrix(&hit["matrix"]).unwrap_or(picking::IDENTITY),
            fill: flag(hit, "fill").then_some(if flag(hit, "even_odd") {
                picking::FillRule::EvenOdd
            } else {
                picking::FillRule::NonZero
            }),
            stroke,
        });
    }
    let quads: Vec<_> = items(&hit["quads"])
        .iter()
        .filter_map(|quad| {
            Some([
                pair(&quad[0])?,
                pair(&quad[1])?,
                pair(&quad[2])?,
                pair(&quad[3])?,
            ])
        })
        .collect();
    if !quads.is_empty() {
        return picking::Shape::Quads(quads);
    }
    if value["kind"].as_str() == Some("text") && !hit.is_null() {
        // Complete empty glyph coverage represents nonpainting text. Budget
        // exhaustion returned above; it must not be confused with whitespace.
        return picking::Shape::Quads(Vec::new());
    }
    picking::Shape::Bounds(bounds)
}

impl Scene {
    pub fn from_snapshot(state: &UiSnapshot, previous: &Self) -> Self {
        let editing = &state.pdf_editing;
        if !flag(editing, "loaded") {
            return Self::default();
        }
        let mut scene = Self {
            source_id: string(editing, "sourceId"),
            page_index: editing["pageIndex"].as_u64().unwrap_or(0),
            revision: string(editing, "objectRevision"),
            view_key: string(editing, "objectViewGeometryKey"),
            selected: items(&editing["selectedObjectIds"])
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            selection_revision: editing["objectSelectionRevision"].as_u64().unwrap_or(0),
            isolation_id: editing["objectIsolationId"].as_str().map(str::to_owned),
            selection_filter: editing["draft"]["objectSelectionFilter"]
                .as_str()
                .unwrap_or("all")
                .to_owned(),
            select_through: editing["draft"]["objectSelectThrough"].as_str() != Some("false"),
            snap: editing["draft"]["objectSnap"].as_str() != Some("false"),
            snap_page: editing["draft"]["objectSnapPage"].as_str() != Some("false"),
            marquee_mode: editing["draft"]["objectMarqueeMode"]
                .as_str()
                .unwrap_or("directional")
                .to_owned(),
            selection_drag: editing["draft"]["objectSelectionDrag"]
                .as_str()
                .unwrap_or("auto")
                .to_owned(),
            hit_stack: items(&editing["objectHitStackIds"])
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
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
            ..Self::default()
        };
        scene.selected_set = scene.selected.iter().cloned().collect();
        if previous.source_id == scene.source_id
            && previous.page_index == scene.page_index
            && previous.revision == scene.revision
            && previous.view_key == scene.view_key
            && previous.index.is_some()
        {
            scene.objects = previous.objects.clone();
            scene.lookup = previous.lookup.clone();
            scene.index = previous.index.clone();
            scene.snap_index = previous.snap_index.clone();
            scene.snap_visibility = previous.snap_visibility.clone();
            scene.children = previous.children.clone();
            scene.group_leaves = previous.group_leaves.clone();
            if scene.selection_revision == previous.selection_revision
                && scene.options_key() == previous.options_key()
            {
                scene.target_cache = previous.target_cache.clone();
            }
            scene.update_selection_indices();
            return scene;
        }
        let raw_clips = items(&editing["objectClips"]);
        let mut clips: Vec<_> = raw_clips
            .iter()
            .map(|clip| picking::Clip {
                segments: pick_segments(&clip["segments"]).unwrap_or_default(),
                transform: picking::IDENTITY,
                rule: if flag(clip, "even_odd") {
                    picking::FillRule::EvenOdd
                } else {
                    picking::FillRule::NonZero
                },
            })
            .collect();
        let page_clip = clips.len();
        clips.push(picking::Clip {
            segments: vec![
                picking::Segment::Move([0.0, 0.0]),
                picking::Segment::Line([1.0, 0.0]),
                picking::Segment::Line([1.0, 1.0]),
                picking::Segment::Line([0.0, 1.0]),
                picking::Segment::Close,
            ],
            ..Default::default()
        });
        // Construct every persistent clip chain once, then share it between all
        // occurrences. Parents must precede children; malformed cycles stop.
        let mut chains: Vec<Arc<[usize]>> = Vec::with_capacity(raw_clips.len());
        for (i, clip) in raw_clips.iter().enumerate() {
            let mut chain = clip["parent"]
                .as_u64()
                .and_then(|p| chains.get(p as usize))
                .map(|p| p.to_vec())
                .unwrap_or_else(|| vec![page_clip]);
            chain.push(i);
            chains.push(chain.into());
        }
        let raw_objects = items(&editing["objects"]);
        let mut objects = Vec::with_capacity(raw_objects.len());
        let mut indexed = Vec::with_capacity(raw_objects.len());
        let parents: HashSet<&str> = raw_objects
            .iter()
            .filter_map(|o| o["parent_id"].as_str())
            .collect();
        for object in raw_objects {
            let visible = object["visible"].as_bool() != Some(false);
            let Some(mut bounds) =
                serde_json::from_value::<[f64; 4]>(object["viewBounds"].clone()).ok()
            else {
                continue;
            };
            if !bounds.iter().all(|v| v.is_finite() && v.abs() <= 1e6)
                || bounds[2] < 0.0
                || bounds[3] < 0.0
            {
                continue;
            }
            // Zero-width painted hairlines remain pickable and can be moved.
            bounds[2] = bounds[2].max(1e-8);
            bounds[3] = bounds[3].max(1e-8);
            let id = string(object, "id");
            if id.is_empty() {
                continue;
            }
            let key = objects.len();
            let kind = string(object, "kind");
            if visible
                && (kind != "form"
                    || !parents.contains(id.as_str())
                    || !items(&object["viewHit"]["quads"]).is_empty()
                    || flag(&object["viewHit"], "truncated"))
            {
                indexed.push(picking::Object {
                    key,
                    bounds,
                    shape: if kind == "form" {
                        picking::Shape::Bounds(bounds)
                    } else {
                        shape(object, bounds)
                    },
                    clip_ids: object["viewHit"]["clip_id"]
                        .as_u64()
                        .and_then(|i| chains.get(i as usize))
                        .cloned()
                        .unwrap_or_else(|| Arc::from([page_clip])),
                    paint_order: key,
                    selectable: true,
                    approximate: object["viewHit"].is_null()
                        || flag(&object["viewHit"], "approximate"),
                });
            }
            objects.push(ObjectVisual {
                id,
                kind,
                visible,
                bounds,
                fingerprint: string(object, "fingerprint"),
                parent_id: object["parent_id"].as_str().map(str::to_owned),
                transform: flag(&object["capabilities"], "transform"),
                duplicate: flag(&object["capabilities"], "duplicate"),
                copy: flag(&object["capabilities"], "copy"),
                delete: flag(&object["capabilities"], "delete"),
                edit_path: flag(&object["capabilities"], "edit_path"),
                path: path_visual(&object["viewPath"]),
            });
        }
        scene.lookup = Rc::new(
            objects
                .iter()
                .enumerate()
                .map(|(i, o)| (o.id.clone(), i))
                .collect(),
        );
        scene.objects = Rc::new(objects);
        let mut children = HashMap::<usize, Vec<usize>>::new();
        for (key, object) in scene.objects.iter().enumerate() {
            if let Some(parent) = object
                .parent_id
                .as_ref()
                .and_then(|id| scene.lookup.get(id))
            {
                children.entry(*parent).or_default().push(key);
            }
        }
        scene.children = Rc::new(children);
        let index = Rc::new(picking::HitIndex::new(indexed, clips));
        let mut counts = HashMap::new();
        let mut visible_bounds: Vec<Option<geometry::Bounds>> = vec![None; scene.objects.len()];
        for key in 0..scene.objects.len() {
            let Some(bounds) = index.bounds(key) else {
                continue;
            };
            visible_bounds[key] = geometry::union(
                visible_bounds[key]
                    .into_iter()
                    .chain(std::iter::once(bounds)),
            );
            for ancestor in scene.ancestor_indices(key) {
                *counts.entry(ancestor).or_insert(0) += 1;
                visible_bounds[ancestor] = geometry::union(
                    visible_bounds[ancestor]
                        .into_iter()
                        .chain(std::iter::once(bounds)),
                );
            }
        }
        scene.group_leaves = Rc::new(counts);
        scene.index = Some(index);
        let anchors = visible_bounds
            .into_iter()
            .enumerate()
            .filter_map(|(key, bounds)| {
                bounds.map(|bounds| picking::SnapObject {
                    key,
                    bounds,
                    paint_order: key,
                })
            })
            .collect();
        scene.snap_index = Some(Rc::new(picking::SnapIndex::new(
            anchors,
            Some([0.0, 0.0, 1.0, 1.0]),
        )));
        scene.update_selection_indices();
        scene
    }
    pub fn get(&self, id: &str) -> Option<&ObjectVisual> {
        self.lookup.get(id).and_then(|i| self.objects.get(*i))
    }
    fn update_selection_indices(&mut self) {
        let mut keys: Vec<_> = self
            .selected
            .iter()
            .filter_map(|id| self.lookup.get(id).copied())
            .collect();
        keys.sort_unstable();
        keys.dedup();
        self.selected_indices = Rc::new(keys);
        self.selected_bounds = geometry::union(self.selected_objects().map(|object| object.bounds));
        self.can_transform_selection = !self.selected_indices.is_empty()
            && self.selected_objects().all(|object| object.transform);
    }
    pub fn selected_objects(
        &self,
    ) -> impl Iterator<Item = &ObjectVisual> + Clone + ExactSizeIterator {
        self.selected_indices.iter().map(|key| &self.objects[*key])
    }
    pub fn selection(&self) -> Vec<ObjectVisual> {
        self.selected_objects().cloned().collect()
    }
    pub fn selection_bounds(&self) -> Option<geometry::Bounds> {
        self.selected_bounds
    }

    pub fn selected_path(&self) -> Option<&ObjectVisual> {
        if !self.node_mode || self.selected.len() != 1 {
            return None;
        }
        self.get(&self.selected[0])
            .filter(|object| object.edit_path && object.path.is_some())
    }
    pub fn ancestor_indices(&self, key: usize) -> Vec<usize> {
        let mut result = Vec::new();
        let mut parent = self.objects.get(key).and_then(|o| o.parent_id.as_deref());
        while let Some(index) = parent.and_then(|id| self.lookup.get(id)).copied() {
            if result.contains(&index) || result.len() >= 128 {
                break;
            }
            result.push(index);
            parent = self.objects[index].parent_id.as_deref();
        }
        result
    }
    fn ancestors(&self, object: &ObjectVisual) -> Vec<String> {
        self.lookup
            .get(&object.id)
            .map(|key| {
                self.ancestor_indices(*key)
                    .into_iter()
                    .map(|i| self.objects[i].id.clone())
                    .collect()
            })
            .unwrap_or_default()
    }
    /// Promote a real painted child, never a synthetic Form bounding box. The
    /// same predicate is applied before the index's result limit and narrow phase.
    pub fn target(&self, key: usize, drill: bool) -> Option<usize> {
        if let Some(target) = self.target_cache.borrow().get(&(key, drill)) {
            return *target;
        }
        let target = self.resolve_target(key, drill);
        let mut cache = self.target_cache.borrow_mut();
        if cache.len() >= 4096 {
            cache.clear();
        }
        cache.insert((key, drill), target);
        target
    }
    fn resolve_target(&self, key: usize, drill: bool) -> Option<usize> {
        let object = self.objects.get(key)?;
        if !object.visible {
            return None;
        }
        let ancestors = self.ancestor_indices(key);
        let inside: Vec<_> = ancestors
            .into_iter()
            .take_while(|i| Some(self.objects[*i].id.as_str()) != self.isolation_id.as_deref())
            .collect();
        if let Some(isolation) = self.isolation_id.as_deref() {
            if object.id == isolation
                || !self
                    .ancestor_indices(key)
                    .iter()
                    .any(|i| self.objects[*i].id == isolation)
            {
                return None;
            }
        }
        if self.selection_filter == "form" {
            return inside
                .into_iter()
                .rev()
                .find(|i| self.objects[*i].kind == "form")
                .or_else(|| (object.kind == "form").then_some(key));
        }
        if self.selection_filter != "all" && self.selection_filter != object.kind {
            return None;
        }
        if self.selection_filter != "all" {
            return Some(key);
        }
        if !self.select_through {
            return Some(inside.last().copied().unwrap_or(key));
        }
        if !drill {
            if let Some(parent) = inside
                .into_iter()
                .find(|i| self.selected_set.contains(&self.objects[*i].id))
            {
                return Some(parent);
            }
        }
        Some(key)
    }
    pub fn options_key(&self) -> String {
        format!(
            "{}:{:?}:{}:{}:{}:{}:{}",
            self.selection_filter,
            self.isolation_id,
            self.select_through,
            self.selection_drag,
            self.marquee_mode,
            self.snap,
            self.snap_page
        )
    }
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
fn selection_option(key: &'static str, value: &str) {
    if crate::snapshot().pdf_editing["draft"][key].as_str() != Some(value) {
        dispatch(json!({"type":"pdf-object-selection-options","key":key,"value":value}));
    }
}

fn selection_panel(
    editing: &crate::state::PdfEditingSnapshot,
    enabled: bool,
    selected: &[&Value],
) -> Element {
    let draft = &editing["draft"];
    let scope = editing["objectIsolationId"].as_str();
    let stack = items(&editing["objectHitStackIds"]);
    let stack_ids: Vec<String> = stack
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let stack_index = editing["objectHitStackIndex"].as_i64().unwrap_or(-1);
    let stack_binding = editing.object_ui_binding(&["objectSelectionFilter"]);
    let stack_entries = stack_ids
        .iter()
        .filter_map(|id| {
            editing
                .object_index(id)
                .zip(editing.object_by_id(id))
                .map(|(index, object)| (id, object_label(object, index)))
        })
        .collect::<Vec<_>>();
    // FerroUI patches properties before children. Recreate this selector only
    // when its item identities or labels change so initialization commits the
    // selected index after the items exist and refreshes the selected content.
    // A selection within the same stack retains the control and keyboard focus.
    let stack_key = json!(stack_entries).to_string();
    let stack_choices = stack_entries
        .into_iter()
        .map(|(_, label)| combo_box_item().child(label).into_element())
        .collect::<Vec<_>>();
    let parent = (selected.len() == 1)
        .then(|| selected[0]["parent_id"].as_str())
        .flatten()
        .filter(|id| Some(*id) != scope)
        .and_then(|id| editing.object_by_id(id));
    let group = selected.len() == 1 && selected[0]["kind"].as_str() == Some("form");
    let filter = draft["objectSelectionFilter"].as_str().unwrap_or("all");
    let scope_text = scope
        .and_then(|id| editing.object_index(id).zip(editing.object_by_id(id)))
        .map(|(index, object)| {
            format!(
                "Editing inside {}. Only this group’s contents can be selected.",
                object_label(object, index)
            )
        })
        .unwrap_or_else(|| "Selection scope: whole page".into());
    rsx! {Expander{name:"pdf-object-selection-section",AutomationProperties.name:Some("Selection tools".into()),header:expander_heading("Selection tools","select-all"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
        StackPanel{spacing:10.0,margin:(0.0,10.0),is_enabled:enabled,
            {select_field("Pick object type","pdf-object-selection-filter",&[("all","All object types"),("text","Text"),("image","Images"),("path","Paths"),("form","Groups"),("shading","Gradients")],filter,|value| {
                if crate::snapshot().pdf_editing["draft"]["objectSelectionFilter"].as_str()!=Some(value) {
                    dispatch(json!({"type":"pdf-object-selection-filter","value":value}));
                }
            })}
            {select_field("Pointer drag","pdf-object-selection-drag",&[("auto","Mouse selects · touch pans"),("marquee","Draw a selection box"),("pan","Pan the page")],draft["objectSelectionDrag"].as_str().unwrap_or("auto"),|value|selection_option("objectSelectionDrag",value))}
            {select_field("Selection box","pdf-object-marquee-mode",&[("directional","Directional box"),("contain","Fully enclosed objects"),("intersect","Objects touched by the box")],draft["objectMarqueeMode"].as_str().unwrap_or("directional"),|value|selection_option("objectMarqueeMode",value))}
            {check_box().name("pdf-object-select-through").content("Select individual objects inside groups").min_height(44.0)
                .is_checked(Some(draft["objectSelectThrough"].as_str()!=Some("false")))
                .on_changed(ToggleButton::is_checked_property(),|value|selection_option("objectSelectThrough",if value.unwrap_or(false){"true"}else{"false"})).into_element()}
            {caption("A left-to-right box encloses objects; a right-to-left box crosses them. Use the drag setting to draw a box with touch.")}
            {check_box().name("pdf-object-snap").content("Snap while moving objects").min_height(44.0)
                .is_checked(Some(draft["objectSnap"].as_str()!=Some("false")))
                .on_changed(ToggleButton::is_checked_property(),|value|selection_option("objectSnap",if value.unwrap_or(false){"true"}else{"false"})).into_element()}
            {check_box().name("pdf-object-snap-page").content("Include page edges and center").min_height(44.0)
                .is_enabled(draft["objectSnap"].as_str()!=Some("false"))
                .is_checked(Some(draft["objectSnapPage"].as_str()!=Some("false")))
                .on_changed(ToggleButton::is_checked_property(),|value|selection_option("objectSnapPage",if value.unwrap_or(false){"true"}else{"false"})).into_element()}
            {caption("Alignment guides help match object edges and centers. Hold Alt while dragging to bypass snapping.")}
            {panel_action_rows([
                panel_button("pdf-object-select-invert","Invert selection","select-all",enabled&&editing["objectSelectableCount"].as_u64().unwrap_or(0)>0,false,||command("pdf-object-select-invert")),
                panel_button("pdf-object-select-similar-kind","Select same type","select",enabled&&!selected.is_empty(),false,||dispatch(json!({"type":"pdf-object-select-similar","mode":"kind"}))),
                panel_button("pdf-object-select-similar-style","Select same appearance","appearance",enabled&&!selected.is_empty(),false,||dispatch(json!({"type":"pdf-object-select-similar","mode":"style"}))),
            ])}
            {rule()}
            {caption(scope_text)}
            {panel_action_rows([
                panel_button("pdf-object-select-parent","Select parent group","group",enabled&&parent.is_some()&&matches!(filter,"all"|"form"),false,||command("pdf-object-select-parent")),
                panel_button("pdf-object-select-children","Select group contents","ungroup",enabled&&group,false,||command("pdf-object-select-children")),
                panel_button("pdf-object-isolate","Edit inside group","group",enabled&&(group||parent.is_some()),false,||command("pdf-object-isolate")),
                panel_button("pdf-object-exit-isolation","Exit group","back",enabled&&scope.is_some(),false,||command("pdf-object-exit-isolation")),
            ])}
            Border{is_visible:scope.is_some(),{caption("Changing the source PDF clears this scope so it cannot refer to an unrelated group.")}}
            {rule()}
            {icon_heading("Objects under the last click","layers")}
            {caption(if stack.is_empty(){"Click overlapping artwork to inspect its selection stack.".into()}else{format!("{} overlapping {} · {} selected",stack.len(),if stack.len()==1{"object"}else{"objects"},if stack_index>=0{format!("item {}",stack_index+1)}else{"none".into()})})}
            {combo_box().key(stack_key).name("pdf-object-hit-stack").automation_properties_name(Some("Overlapping object".into())).min_height(44.0).min_width(0.0)
                .horizontal_alignment(HorizontalAlignment::Stretch).is_enabled(enabled&&!stack_ids.is_empty()).selected_index(stack_index as i32)
                .on_changed(SelectingItemsControl::selected_index_property(),move|index|{
                    // A model echo must not collapse a multi-object selection
                    // just because its recorded stack has an active item.
                    if *index == stack_index as i32 { return; }
                    if let Some(id)=stack_ids.get(*index as usize){
                        let current=crate::snapshot();
                        if !stack_binding.matches(&current.pdf_editing)
                            || !items(&current.pdf_editing["objectHitStackIds"]).iter().filter_map(Value::as_str).eq(stack_ids.iter().map(String::as_str)) {
                            return;
                        }
                        let ids=items(&current.pdf_editing["selectedObjectIds"]);
                        if ids.len()!=1||ids[0].as_str()!=Some(id.as_str()) {
                            dispatch(json!({"type":"pdf-object-select","id":id,"candidates":stack_ids,"approximateCandidates":current.pdf_editing["objectHitApproximateIds"],"objectRevision":current.pdf_editing["objectRevision"],"selectionRevision":current.pdf_editing["objectSelectionRevision"]}));
                        }
                    }
                }).children(stack_choices).into_element()}
            {panel_action_rows([
                panel_button("pdf-object-cycle-previous","Previous overlap","back",enabled&&stack.len()>1,false,||dispatch(json!({"type":"pdf-object-cycle","direction":-1}))),
                panel_button("pdf-object-cycle-next","Next overlap","forward",enabled&&stack.len()>1,false,||dispatch(json!({"type":"pdf-object-cycle","direction":1}))),
            ])}
        }
    }}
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

fn path_panel(
    editing: &crate::state::PdfEditingSnapshot,
    object: &Value,
    enabled: bool,
) -> Element {
    let Some(path) = path_visual(&object["viewPath"]) else {
        return Element::Empty;
    };
    let draft = &editing["draft"];
    let node_binding = editing.object_ui_binding(&["objectNodeSegment", "objectNodeHandle"]);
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
                        if !node_binding.matches(&latest.pdf_editing) { return; }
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
    let selected_set: std::collections::HashSet<_> =
        selected_ids.iter().filter_map(Value::as_str).collect();
    let mut selected = selected_ids
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|id| editing.object_by_id(id))
        .collect::<Vec<_>>();
    selected.sort_unstable_by_key(|object| {
        object["id"]
            .as_str()
            .and_then(|id| editing.object_index(id))
    });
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
    let align_reference = draft["objectAlignReference"]
        .as_str()
        .unwrap_or("selection");
    let can_align = transform && (count > 1 || align_reference == "page");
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
    let filter = draft["objectSelectionFilter"].as_str().unwrap_or("all");
    let scope = editing["objectIsolationId"].as_str();
    let listed = objects
        .iter()
        .enumerate()
        .filter(|(_, object)| {
            if filter != "all" && object["kind"].as_str() != Some(filter) {
                return false;
            }
            let Some(scope) = scope else {
                return true;
            };
            let mut parent = object["parent_id"].as_str();
            let mut visited = std::collections::HashSet::new();
            while let Some(id) = parent {
                if id == scope {
                    return true;
                }
                if !visited.insert(id) {
                    break;
                }
                parent = editing
                    .object_by_id(id)
                    .and_then(|object| object["parent_id"].as_str());
            }
            false
        })
        .collect::<Vec<_>>();
    let page_size = 128;
    let last_page = listed.len().saturating_sub(1) / page_size;
    let page = string(draft, "objectListPage")
        .parse::<usize>()
        .unwrap_or(0)
        .min(last_page);
    let start = page * page_size;
    let visible = listed
        .iter()
        .skip(start)
        .take(page_size)
        .collect::<Vec<_>>();
    let choice_entries = visible
        .iter()
        .map(|(index, object)| {
            (
                string(object, "id"),
                format!(
                    "{}{}",
                    object_label(object, *index),
                    if object["visible"].as_bool() == Some(false) {
                        " · hidden or clipped"
                    } else {
                        ""
                    }
                ),
            )
        })
        .collect::<Vec<_>>();
    // Page/filter/scope changes may reuse the same selected index with entirely
    // different items. Key the displayed inventory, not the current selection.
    let list_key = json!(choice_entries).to_string();
    let choices = choice_entries
        .iter()
        .map(|(_, label)| combo_box_item().child(label.clone()).into_element())
        .collect::<Vec<_>>();
    let ids = choice_entries
        .into_iter()
        .map(|(id, _)| id)
        .collect::<Vec<_>>();
    let list_binding = editing.object_ui_binding(&["objectListPage", "objectSelectionFilter"]);
    let selected_index = visible
        .iter()
        .position(|(_, object)| {
            object["id"]
                .as_str()
                .is_some_and(|id| selected_set.contains(id))
        })
        .map_or(-1, |index| index as i32);
    let reasons = selected
        .iter()
        .filter_map(|object| object["unsupported_reason"].as_str())
        .filter(|value| !value.is_empty())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
        .join("\n");
    let hit_hint = if selected
        .iter()
        .any(|object| flag(&object["viewHit"], "truncated"))
    {
        "Some selected objects use bounding areas because their detailed outlines exceed the inspection limit. Empty space inside those bounds can also be selected."
    } else if selected
        .iter()
        .any(|object| flag(&object["viewHit"], "approximate"))
    {
        "Some selected objects use estimated hit areas. Font metrics, mask coverage, or complex clipping may differ from the visible pixels."
    } else if flag(editing, "objectHitApproximate") {
        "Precise picking reached its geometry limit for part of this selection. The hit area is estimated; inspect the highlighted object before editing."
    } else {
        ""
    };
    rsx! {StackPanel{spacing:12.0,
        {icon_heading("Page objects","select")}
        {caption("Select text, images and graphics on the page. Drag to move; use handles to resize.")}
        {panel_action_rows([
            panel_button("pdf-object-mode","Select objects","select",enabled,mode,||command("pdf-object-mode")),
            panel_button("pdf-object-pan","Pan page","pan",!state.busy,state.tool=="pan",||dispatch(json!({"type":"tool","tool":"pan"}))),
        ])}
        {toggle(draft,"Select multiple objects","objectMultiSelect")}
        {caption(if count==0 {format!("{} {} on this page",objects.len(),if objects.len()==1{"object"}else{"objects"})} else {format!("{count} {} selected",if count==1{"object"}else{"objects"})})}
        {selection_panel(editing,enabled,&selected)}
        Expander{name:"pdf-object-list-section",AutomationProperties.name:Some("Choose an object".into()),header:expander_heading("Choose an object","select"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
            StackPanel{spacing:10.0,margin:(0.0,10.0),
                {if choices.is_empty(){caption(if objects.is_empty(){"No page objects were found."}else{"No objects match this type and group scope."})}else{combo_box().key(list_key).name("pdf-object-list")
                    .automation_properties_name(Some("Page object".into())).min_height(44.0).horizontal_alignment(HorizontalAlignment::Stretch)
                    .selected_index(selected_index).is_enabled(!state.busy)
                    .on_changed(SelectingItemsControl::selected_index_property(),move |index|{
                        if let Some(id)=ids.get(*index as usize){
                            let current=crate::snapshot();
                            if !list_binding.matches(&current.pdf_editing) { return; }
                            let active=items(&current.pdf_editing["selectedObjectIds"]).iter().any(|value|value.as_str()==Some(id));
                            if !active {dispatch(json!({"type":"pdf-object-select","id":id,"allowHidden":true,"additive":current.pdf_editing["draft"]["objectMultiSelect"].as_str()==Some("true"),"sourceId":current.pdf_editing["sourceId"],"pageIndex":current.pdf_editing["pageIndex"],"objectRevision":current.pdf_editing["objectRevision"],"selectionRevision":current.pdf_editing["objectSelectionRevision"]}));}
                        }
                    }).children(choices).into_element()}}
                Border{is_visible:last_page>0,
                    StackPanel{spacing:8.0,
                        {caption(format!("Objects {}–{} of {} matching this scope and type",start+1,(start+page_size).min(listed.len()),listed.len()))}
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
                Border{is_visible:!hit_hint.is_empty(),{caption(hit_hint)}}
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
                        Border{is_visible:count>0,
                            StackPanel{spacing:10.0,
                                {select_field("Alignment reference","pdf-object-align-reference",&[("selection","Selection bounds"),("page","Page bounds"),("key","Last object added to selection")],align_reference,|value|option("objectAlignReference",value))}
                                {caption("Align to the selection, the displayed page, or the last object added. The key object stays in place.")}
                                {action_grid([
                                    panel_button("pdf-object-align-left","Left","align-left",can_align,false,||dispatch(json!({"type":"pdf-object-align","alignment":"left"}))),
                                    panel_button("pdf-object-align-center","Center","align-center",can_align,false,||dispatch(json!({"type":"pdf-object-align","alignment":"center"}))),
                                    panel_button("pdf-object-align-right","Right","align-right",can_align,false,||dispatch(json!({"type":"pdf-object-align","alignment":"right"}))),
                                    panel_button("pdf-object-align-top","Top","align-top",can_align,false,||dispatch(json!({"type":"pdf-object-align","alignment":"top"}))),
                                    panel_button("pdf-object-align-middle","Middle","align-middle",can_align,false,||dispatch(json!({"type":"pdf-object-align","alignment":"middle"}))),
                                    panel_button("pdf-object-align-bottom","Bottom","align-bottom",can_align,false,||dispatch(json!({"type":"pdf-object-align","alignment":"bottom"}))),
                                ],2)}
                                {select_field("Distribute objects","pdf-object-distribution",&[("gaps","Equal gaps between edges"),("centers","Equal distances between centers")],draft["objectDistribution"].as_str().unwrap_or("gaps"),|value|option("objectDistribution",value))}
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
