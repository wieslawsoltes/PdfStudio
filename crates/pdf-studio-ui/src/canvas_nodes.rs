//! Native Bézier node manipulation. Pointer movement is a preview; a guarded
//! original-content edit is sent only on release. Pinch and modal flows cancel.

use super::*;
use crate::pdf_objects::{ObjectVisual, Scene};
use crate::pdf_path_geometry::{self as paths, Capture, Handle, Node, Segment};
use serde_json::Value;

#[derive(Clone)]
pub(super) struct NodeManipulation {
    pub capture: Capture,
    selection_revision: u64,
    visual: Rc<crate::pdf_objects::PathVisual>,
    pub current: Vec<Segment>,
    pub original_point: [f64; 2],
    pub current_point: [f64; 2],
    start: [f64; 2],
    threshold: f64,
    pub moved: bool,
    pub keep_tangent: bool,
}

impl NodeManipulation {
    fn record(scene: &Scene, object: &ObjectVisual, node: Node, rect: Rect) -> Option<Capture> {
        Some(Capture {
            source: scene.source_id.clone(),
            page: scene.page_index,
            revision: scene.revision.clone(),
            id: object.id.clone(),
            fingerprint: object.fingerprint.clone(),
            path: object.path.as_ref()?.segments.clone(),
            view: [rect.x, rect.y, rect.width, rect.height],
            node,
        })
    }
    fn new(
        scene: &Scene,
        object: &ObjectVisual,
        node: Node,
        start: [f64; 2],
        rect: Rect,
        touch: bool,
    ) -> Option<Self> {
        let capture = Self::record(scene, object, node, rect)?;
        let original_point = paths::point(&capture.path, node)?;
        Some(Self {
            selection_revision: scene.selection_revision,
            visual: object.path.clone()?,
            current: capture.path.clone(),
            capture,
            original_point,
            current_point: original_point,
            start,
            threshold: if touch { 4.0 } else { 1.0 },
            moved: false,
            keep_tangent: false,
        })
    }
    pub fn keeps_capture(&self, scene: &Scene, view: Option<Rect>) -> bool {
        let Some((object, node, rect)) = scene
            .selected_path()
            .zip(scene.node)
            .zip(view)
            .map(|((object, node), rect)| (object, node, rect))
        else {
            return false;
        };
        scene.editable
            && object.edit_path
            && scene.selection_revision == self.selection_revision
            && scene.source_id == self.capture.source
            && scene.page_index == self.capture.page
            && scene.revision == self.capture.revision
            && object.id == self.capture.id
            && object.fingerprint == self.capture.fingerprint
            && node == self.capture.node
            && object
                .path
                .as_ref()
                .is_some_and(|path| Rc::ptr_eq(path, &self.visual))
            && self
                .capture
                .view
                .into_iter()
                .zip([rect.x, rect.y, rect.width, rect.height])
                .all(|(a, b)| (a - b).abs() < 1e-6)
    }
    pub fn update(&mut self, point: [f64; 2], shift: bool) {
        let metric = [self.capture.view[2], self.capture.view[3]];
        let mut delta = [point[0] - self.start[0], point[1] - self.start[1]];
        if (delta[0] * metric[0]).hypot(delta[1] * metric[1]) > self.threshold {
            self.moved = true;
        }
        if !self.moved {
            return;
        }
        if shift && self.capture.node.handle == Handle::Anchor {
            if (delta[0] * metric[0]).abs() >= (delta[1] * metric[1]).abs() {
                delta[1] = 0.0;
            } else {
                delta[0] = 0.0;
            }
        }
        let target = [
            self.original_point[0] + delta[0],
            self.original_point[1] + delta[1],
        ];
        if let Some(path) =
            paths::moved(&self.capture.path, self.capture.node, target, shift, metric)
        {
            self.current = path;
            self.current_point = target;
            self.keep_tangent = shift;
        }
    }
    pub fn changed(&self) -> bool {
        self.moved && self.current != self.capture.path
    }
    pub fn command(&self) -> Value {
        json!({"type":"pdf-object-node-move","sourceId":self.capture.source,"pageIndex":self.capture.page,
            "objectRevision":self.capture.revision,"selectionRevision":self.selection_revision,"ids":[self.capture.id],
            "expected":[{"id":self.capture.id,"fingerprint":self.capture.fingerprint}],
            "segment":self.capture.node.segment,"handle":self.capture.node.handle.key(),
            "fromPoint":self.original_point,"point":self.current_point,"keepTangent":self.keep_tangent})
    }
}

fn visible_handle(node: Node, selected: Option<Node>) -> bool {
    if node.handle == Handle::Anchor {
        return true;
    }
    let Some(selected) = selected else {
        return false;
    };
    match selected.handle {
        Handle::Anchor | Handle::Control2 => {
            (node.segment == selected.segment && node.handle == Handle::Control2)
                || (node.segment == selected.segment + 1 && node.handle == Handle::Control1)
        }
        Handle::Control1 => {
            (node.segment == selected.segment && node.handle == Handle::Control1)
                || (selected.segment > 0
                    && node.segment + 1 == selected.segment
                    && node.handle == Handle::Control2)
        }
    }
}

impl DocumentCanvas {
    pub(super) fn node_press(
        &self,
        scene: &Scene,
        point: Point,
        rect: Rect,
        touch: bool,
    ) -> Option<(Gesture, Option<Value>)> {
        let object = scene.selected_path()?;
        let path = &object.path.as_ref()?.segments;
        let radius = if touch { 22.0 } else { 10.0 };
        let hit = paths::nodes(path)
            .filter(|(node, _)| visible_handle(*node, scene.node))
            .map(|(node, p)| {
                let p = Self::screen(rect, p);
                (node, (p.x - point.x).hypot(p.y - point.y))
            })
            .filter(|(_, distance)| *distance <= radius)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((node, _)) = hit else {
            return Some((
                Gesture::Pan {
                    start: point,
                    original: self.pan.get(),
                },
                None,
            ));
        };
        let start = [
            (point.x - rect.x) / rect.width,
            (point.y - rect.y) / rect.height,
        ];
        let manipulation = NodeManipulation::new(scene, object, node, start, rect, touch)?;
        let command=(scene.node!=Some(node)).then(||json!({"type":"pdf-object-node-select","segment":node.segment,"handle":node.handle.key(),"objectRevision":scene.revision}));
        Some((Gesture::PdfNode(manipulation), command))
    }

    pub(super) fn draw_pdf_nodes(&self, context: &mut DrawingContext, rect: Rect) -> bool {
        let scene = self.pdf_objects.borrow();
        let Some(object) = scene.selected_path() else {
            return false;
        };
        let Some(path) = object.path.as_ref() else {
            return false;
        };
        let gesture = self.gesture.borrow();
        let (segments, selected) = match &*gesture {
            Gesture::PdfNode(value) => (&value.current, Some(value.capture.node)),
            _ => (&path.segments, scene.node),
        };
        let geometry = StreamGeometry::new();
        {
            let mut builder = geometry.open();
            let mut open = false;
            let mut current = None;
            let mut first = None;
            for segment in segments {
                match segment {
                    Segment::Move(point) => {
                        if open {
                            builder.end_figure(false);
                        }
                        let point = Self::screen(rect, *point);
                        builder.begin_figure(point, false);
                        open = true;
                        current = Some(point);
                        first = current;
                    }
                    Segment::Line(point) => {
                        if !open {
                            if let Some(point) = current {
                                builder.begin_figure(point, false);
                                open = true;
                            }
                        }
                        if open {
                            let point = Self::screen(rect, *point);
                            builder.line_to(point, true);
                            current = Some(point);
                        }
                    }
                    Segment::Cubic {
                        control1,
                        control2,
                        to,
                    } => {
                        if !open {
                            if let Some(point) = current {
                                builder.begin_figure(point, false);
                                open = true;
                            }
                        }
                        if open {
                            let point = Self::screen(rect, *to);
                            builder.cubic_bezier_to(
                                Self::screen(rect, *control1),
                                Self::screen(rect, *control2),
                                point,
                                true,
                            );
                            current = Some(point);
                        }
                    }
                    Segment::Close => {
                        if open {
                            builder.end_figure(true);
                            open = false;
                        }
                        current = first;
                    }
                }
            }
            if open {
                builder.end_figure(false);
            }
        }
        let outline: Rc<dyn IPen> = Pen::with_brush(Some(BLUE.with(Rc::clone)), 1.5).into();
        context.draw_geometry(None, Some(&outline), &geometry.upcast());
        if !scene.editable || !self.can_edit.get() {
            return true;
        }
        let guide: Rc<dyn IPen> = Pen::with_brush(Some(BLUE.with(Rc::clone)), 1.0).into();
        let white: Rc<dyn IBrush> = Brushes::white();
        let blue = BLUE.with(Rc::clone);
        for (node, point) in
            paths::nodes(segments).filter(|(node, _)| visible_handle(*node, selected))
        {
            let point = Self::screen(rect, point);
            let active = selected == Some(node);
            let brush = if active { &blue } else { &white };
            if node.handle != Handle::Anchor {
                let anchor = if node.handle == Handle::Control1 {
                    paths::start(segments, node.segment)
                } else {
                    paths::point(
                        segments,
                        Node {
                            segment: node.segment,
                            handle: Handle::Anchor,
                        },
                    )
                };
                if let Some(anchor) = anchor {
                    context.draw_line(&guide, Self::screen(rect, anchor), point);
                }
                let radius = if self.touch_input.get() { 6.0 } else { 4.0 };
                context.draw_ellipse_at(Some(brush), Some(&outline), point, radius, radius);
            } else {
                let size = if self.touch_input.get() { 12.0 } else { 8.0 };
                context.draw_rectangle(
                    Some(brush),
                    Some(&outline),
                    Rect::new(point.x - size / 2.0, point.y - size / 2.0, size, size),
                    1.0,
                    1.0,
                    &ferroui_base::media::BoxShadows::default(),
                );
            }
        }
        true
    }
}
