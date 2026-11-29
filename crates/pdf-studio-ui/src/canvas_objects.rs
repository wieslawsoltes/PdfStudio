//! Original PDF object adorners and transient native gestures. Only pointer-up
//! commits a transform; interruption, pinch, undo, or a source revision cancels it.

use super::*;
use crate::pdf_object_geometry as objects_geometry;
use crate::pdf_objects::{ObjectVisual, Scene};
use serde_json::Value;

#[derive(Clone)]
pub(super) struct Manipulation {
    pub source_id: String,
    pub page_index: u64,
    pub revision: String,
    pub objects: Vec<ObjectVisual>,
    pub original: Bounds,
    pub current: Bounds,
    pub start: [f64; 2],
    pub handle: Option<usize>,
    pub toggle_id: Option<String>,
    pub moved: bool,
    pub view: Rect,
}

impl Manipulation {
    fn new(
        scene: &Scene,
        objects: Vec<ObjectVisual>,
        start: [f64; 2],
        handle: Option<usize>,
        view: Rect,
    ) -> Option<Self> {
        if !scene.editable || objects.is_empty() || objects.iter().any(|object| !object.transform) {
            return None;
        }
        let original = objects_geometry::union(objects.iter().map(|object| object.bounds))?;
        Some(Self {
            source_id: scene.source_id.clone(),
            page_index: scene.page_index,
            revision: scene.revision.clone(),
            objects,
            original,
            current: original,
            start,
            handle,
            toggle_id: None,
            moved: false,
            view,
        })
    }
    pub fn keeps_capture(&self, scene: &Scene) -> bool {
        scene.editable
            && scene.source_id == self.source_id
            && scene.page_index == self.page_index
            && scene.revision == self.revision
            && scene.selected.len() == self.objects.len()
            && self.objects.iter().all(|original| {
                scene.selected.contains(&original.id)
                    && scene.objects.iter().any(|current| current == original)
            })
    }
    pub fn command(&self) -> Value {
        json!({"type":"pdf-object-transform","sourceId":self.source_id,"pageIndex":self.page_index,"objectRevision":self.revision,
            "ids":self.objects.iter().map(|object|object.id.clone()).collect::<Vec<_>>(),
            "expected":self.objects.iter().map(|object|json!({"id":object.id,"fingerprint":object.fingerprint})).collect::<Vec<_>>(),
            "fromBounds":self.original,"bounds":self.current})
    }
}

#[derive(Clone)]
pub(super) struct SelectionTap {
    source_id: String,
    page_index: u64,
    revision: String,
    object: ObjectVisual,
    selected: Vec<String>,
    pub start: Point,
    pub moved: bool,
    pub view: Rect,
}

impl SelectionTap {
    fn new(scene: &Scene, object: ObjectVisual, start: Point, view: Rect) -> Self {
        Self {
            source_id: scene.source_id.clone(),
            page_index: scene.page_index,
            revision: scene.revision.clone(),
            object,
            selected: scene.selected.clone(),
            start,
            moved: false,
            view,
        }
    }
    pub fn keeps_capture(&self, scene: &Scene) -> bool {
        scene.editable
            && scene.source_id == self.source_id
            && scene.page_index == self.page_index
            && scene.revision == self.revision
            && scene.selected == self.selected
            && scene.objects.iter().any(|object| object == &self.object)
    }
    pub fn command(&self) -> Value {
        json!({"type":"pdf-object-select","id":self.object.id,"additive":true,
            "sourceId":self.source_id,"pageIndex":self.page_index,"objectRevision":self.revision})
    }
}

pub(super) fn same_view(original: Rect, current: Option<Rect>) -> bool {
    current.is_some_and(|current| {
        [original.x, original.y, original.width, original.height]
            .into_iter()
            .zip([current.x, current.y, current.width, current.height])
            .all(|(a, b)| (a - b).abs() < 1e-6)
    })
}

impl DocumentCanvas {
    pub(super) fn cancel_object_gesture(&self) {
        let active = matches!(
            *self.gesture.borrow(),
            Gesture::PdfObjects(_) | Gesture::PdfObjectTap(_) | Gesture::PdfNode(_)
        );
        if active {
            self.cancel_transient_gesture();
        }
    }

    pub(super) fn cancel_changed_object_view(&self) {
        let view = match &*self.gesture.borrow() {
            Gesture::PdfObjects(value) => Some(value.view),
            Gesture::PdfObjectTap(value) => Some(value.view),
            Gesture::PdfNode(value) => Some(Rect::new(
                value.capture.view[0],
                value.capture.view[1],
                value.capture.view[2],
                value.capture.view[3],
            )),
            _ => None,
        };
        if view.is_some_and(|view| !same_view(view, self.image_rect())) {
            self.cancel_object_gesture();
        }
    }

    fn object_handles(&self, rect: Rect, bounds: Bounds) -> Vec<(usize, Point)> {
        let target = Self::bounds_rect(rect, bounds);
        let minimum = if self.touch_input.get() { 88.0 } else { 40.0 };
        let compact = target.width < minimum || target.height < minimum;
        Self::handles(bounds)
            .into_iter()
            .enumerate()
            .filter(|(index, _)| !compact || index % 2 == 0)
            .map(|(index, point)| (index, Self::screen(rect, point)))
            .collect()
    }

    /// The ordinary annotation/crop normalizer clamps to the page. PDF object
    /// bounds may legitimately extend outside it and use the raw page mapping.
    pub(super) fn object_point(&self, point: Point) -> Option<[f64; 2]> {
        let rect = self.image_rect()?;
        Some([
            (point.x - rect.x) / rect.width,
            (point.y - rect.y) / rect.height,
        ])
    }

    pub(super) fn object_press(
        &self,
        point: Point,
        rect: Rect,
        touch: bool,
        modifiers: KeyModifiers,
    ) -> (Gesture, Option<Value>) {
        let scene = self.pdf_objects.borrow().clone();
        let normal = [
            (point.x - rect.x) / rect.width,
            (point.y - rect.y) / rect.height,
        ];
        let additive = scene.multi_select
            || modifiers
                .intersects(KeyModifiers::SHIFT | KeyModifiers::CONTROL | KeyModifiers::META);
        let pan = || Gesture::Pan {
            start: point,
            original: self.pan.get(),
        };
        if !scene.editable || !self.can_edit.get() {
            return (pan(), None);
        }
        if let Some(result) = self.node_press(&scene, point, rect, touch) {
            return result;
        }
        let selection = scene.selection();
        if !selection.is_empty() && selection.iter().all(|object| object.transform) {
            if let Some(bounds) = scene.selection_bounds() {
                let target = Self::bounds_rect(rect, bounds);
                let radius = if touch { 22.0 } else { 10.0 };
                // On a tiny object the expanded corner targets overlap its
                // entire body. Leave its interior available for moving; its
                // corners remain resizable from their outward hit area.
                let tiny_interior = target.width < radius * 2.0
                    && target.height < radius * 2.0
                    && point.x > target.x
                    && point.x < target.right()
                    && point.y > target.y
                    && point.y < target.bottom();
                let handle = (!tiny_interior)
                    .then(|| {
                        self.object_handles(rect, bounds)
                            .into_iter()
                            .map(|(index, p)| (index, (p.x - point.x).hypot(p.y - point.y)))
                            .min_by(|a, b| a.1.total_cmp(&b.1))
                    })
                    .flatten();
                if let Some((handle, _)) = handle.filter(|(_, distance)| *distance <= radius) {
                    if let Some(manipulation) =
                        Manipulation::new(&scene, selection.clone(), normal, Some(handle), rect)
                    {
                        return (Gesture::PdfObjects(manipulation), None);
                    }
                }
            }
        }
        let inside = point.x >= rect.x
            && point.x <= rect.right()
            && point.y >= rect.y
            && point.y <= rect.bottom();
        // The painted order resolves overlapping objects. Small graphics retain
        // an eight-pixel hit target without changing their stored geometry.
        let hit = inside
            .then(|| {
                scene
                    .objects
                    .iter()
                    .rev()
                    .find(|object| {
                        let target = Self::bounds_rect(rect, object.bounds);
                        let dx = ((if touch { 16.0 } else { 8.0 }) - target.width).max(0.0) / 2.0;
                        let dy = ((if touch { 16.0 } else { 8.0 }) - target.height).max(0.0) / 2.0;
                        point.x >= target.x - dx
                            && point.x <= target.right() + dx
                            && point.y >= target.y - dy
                            && point.y <= target.bottom() + dy
                    })
                    .cloned()
            })
            .flatten();
        if let Some(hit) = hit {
            let hit = scene.selected_ancestor(&hit).unwrap_or(hit);
            let selected = scene.selected.contains(&hit.id);
            if additive && selected {
                // A tap toggles membership on release. Moving an already
                // selected object keeps the group intact, including on touch
                // when the multi-select switch remains enabled.
                if let Some(mut manipulation) =
                    Manipulation::new(&scene, selection, normal, None, rect)
                {
                    manipulation.toggle_id = Some(hit.id);
                    return (Gesture::PdfObjects(manipulation), None);
                }
                return (
                    Gesture::PdfObjectTap(SelectionTap::new(&scene, hit, point, rect)),
                    None,
                );
            }
            let next = if selected {
                selection
            } else if additive {
                scene.selection_with(hit.clone())
            } else {
                vec![hit.clone()]
            };
            let command = (!selected)
                .then(|| json!({"type":"pdf-object-select","id":hit.id,"additive":additive,"objectRevision":scene.revision}));
            let gesture = Manipulation::new(&scene, next, normal, None, rect)
                .map(Gesture::PdfObjects)
                .unwrap_or_else(pan);
            (gesture, command)
        } else {
            (
                pan(),
                (!additive).then(|| json!({"type":"pdf-object-clear"})),
            )
        }
    }

    pub(super) fn draw_pdf_objects(&self, context: &mut DrawingContext, rect: Rect) {
        if self.draw_pdf_nodes(context, rect) {
            return;
        }
        let scene = self.pdf_objects.borrow();
        let selection = scene.selection();
        if selection.is_empty() {
            return;
        }
        let gesture = self.gesture.borrow();
        let transform = match &*gesture {
            Gesture::PdfObjects(value) => Some(value),
            _ => None,
        };
        let Some(frame) = transform
            .map(|value| value.current)
            .or_else(|| scene.selection_bounds())
        else {
            return;
        };
        let pen = CROP_PEN.with(Rc::clone);
        let thin: Rc<dyn IPen> = Pen::with_brush(Some(BLUE.with(Rc::clone)), 1.0).into();
        for object in &selection {
            let bounds = transform.map_or(object.bounds, |value| {
                objects_geometry::mapped(object.bounds, value.original, value.current)
            });
            context.draw_rectangle_outline(&thin, Self::bounds_rect(rect, bounds), 0.0);
        }
        context.draw_rectangle_outline(&pen, Self::bounds_rect(rect, frame), 0.0);
        if scene.editable && self.can_edit.get() && selection.iter().all(|object| object.transform)
        {
            for (_, point) in self.object_handles(rect, frame) {
                let size = if self.touch_input.get() { 12.0 } else { 8.0 };
                context.draw_rectangle(
                    Some(&(Brushes::white() as Rc<dyn IBrush>)),
                    Some(&pen),
                    Rect::new(point.x - size / 2.0, point.y - size / 2.0, size, size),
                    2.0,
                    2.0,
                    &ferroui_base::media::BoxShadows::default(),
                );
            }
        }
    }

    pub(super) fn object_key(&self, event: &KeyEventArgs) -> bool {
        if self.tool.borrow().as_str() != "pdf-object" {
            return false;
        }
        let scene = self.pdf_objects.borrow().clone();
        if event.key == Key::Escape {
            if scene.node_mode {
                self.cancel_drawing();
                crate::dispatch(json!({"type":"pdf-object-path-mode","value":"object"}));
                return true;
            }
            if scene.selected.is_empty() && matches!(*self.gesture.borrow(), Gesture::None) {
                return false;
            }
            self.cancel_drawing();
            crate::command("pdf-object-clear");
            return true;
        }
        if !scene.editable || !self.can_edit.get() {
            return false;
        }
        let primary = event
            .key_modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::META);
        if scene.node_mode {
            if let Some((object, node)) = scene.selected_path().zip(scene.node) {
                if matches!(event.key, Key::Delete | Key::Back) {
                    if node.handle == crate::pdf_path_geometry::Handle::Anchor
                        && object.path.as_ref().is_some_and(|path| {
                            crate::pdf_path_geometry::anchor_count(&path.segments, node.segment) > 2
                        })
                    {
                        crate::dispatch(
                            json!({"type":"pdf-object-node-delete","segment":node.segment}),
                        );
                    }
                    return true;
                }
                if !primary && !event.key_modifiers.contains(KeyModifiers::ALT) {
                    let step = if event.key_modifiers.contains(KeyModifiers::SHIFT) {
                        10.0
                    } else {
                        1.0
                    };
                    let delta = match event.key {
                        Key::Left => Some((-step, 0.0)),
                        Key::Right => Some((step, 0.0)),
                        Key::Up => Some((0.0, -step)),
                        Key::Down => Some((0.0, step)),
                        _ => None,
                    };
                    if let Some((dx, dy)) = delta {
                        crate::dispatch(json!({"type":"pdf-object-node-nudge","dx":dx,"dy":dy}));
                        return true;
                    }
                }
            }
            // Node mode must never reinterpret a missing/stale node as an
            // instruction to delete or move the entire PDF object.
            if matches!(event.key, Key::Delete | Key::Back)
                || (!primary
                    && !event.key_modifiers.contains(KeyModifiers::ALT)
                    && matches!(event.key, Key::Left | Key::Right | Key::Up | Key::Down))
            {
                return true;
            }
        }
        let selected = scene.selection();
        let has_selection = !selected.is_empty();
        if primary {
            let action = match event.key {
                Key::A => Some(("pdf-object-select-all", !scene.objects.is_empty())),
                Key::C => Some((
                    "pdf-object-copy",
                    has_selection && selected.iter().all(|object| object.copy),
                )),
                Key::X => Some((
                    "pdf-object-cut",
                    has_selection && selected.iter().all(|object| object.copy && object.delete),
                )),
                Key::V => Some(("pdf-object-paste", scene.can_paste)),
                Key::D => Some((
                    "pdf-object-duplicate",
                    has_selection && selected.iter().all(|object| object.duplicate),
                )),
                _ => None,
            };
            if let Some((action, enabled)) = action {
                if enabled {
                    crate::command(action);
                }
                return true;
            }
        }
        if !has_selection {
            return false;
        }
        if matches!(event.key, Key::Delete | Key::Back) {
            if selected.iter().all(|object| object.delete) {
                crate::command("pdf-object-delete");
            }
            return true;
        }
        if primary || event.key_modifiers.contains(KeyModifiers::ALT) {
            return false;
        }
        let step = if event.key_modifiers.contains(KeyModifiers::SHIFT) {
            10.0
        } else {
            1.0
        };
        let (dx, dy) = match event.key {
            Key::Left => (-step, 0.0),
            Key::Right => (step, 0.0),
            Key::Up => (0.0, -step),
            Key::Down => (0.0, step),
            _ => return false,
        };
        if selected.iter().all(|object| object.transform) {
            crate::dispatch(json!({"type":"pdf-object-nudge","dx":dx,"dy":dy}));
        }
        true
    }
}
