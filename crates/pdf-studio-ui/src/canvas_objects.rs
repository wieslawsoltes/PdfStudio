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
    pub selection_revision: u64,
    options: String,
    pub objects: Vec<ObjectVisual>,
    pub original: Bounds,
    pub current: Bounds,
    pub start: [f64; 2],
    pub handle: Option<usize>,
    pub toggle_id: Option<String>,
    pub moved: bool,
    pub view: Rect,
    pub snap_guides: [Option<pdf_studio_selection::SnapGuide>; 2],
    snap_keys: std::collections::HashSet<usize>,
    snap_excluded: std::collections::HashSet<usize>,
    snap_visibility_remaining: usize,
    snap_visibility_visits_remaining: usize,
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
        let snap_keys: std::collections::HashSet<_> = objects
            .iter()
            .filter_map(|o| scene.lookup.get(&o.id).copied())
            .collect();
        let snap_excluded = snap_keys
            .iter()
            .flat_map(|key| std::iter::once(*key).chain(scene.ancestor_indices(*key)))
            .collect();
        Some(Self {
            source_id: scene.source_id.clone(),
            page_index: scene.page_index,
            revision: scene.revision.clone(),
            selection_revision: scene.selection_revision
                + u64::from(
                    objects.len() != scene.selected.len()
                        || objects.iter().any(|o| !scene.selected_set.contains(&o.id)),
                ),
            options: scene.options_key(),
            snap_keys,
            snap_excluded,
            snap_visibility_remaining: pdf_studio_selection::Query::default().max_segments,
            snap_visibility_visits_remaining: 4096,
            objects,
            original,
            current: original,
            start,
            handle,
            toggle_id: None,
            moved: false,
            view,
            snap_guides: [None, None],
        })
    }
    pub fn keeps_capture(&self, scene: &Scene) -> bool {
        scene.editable
            && scene.source_id == self.source_id
            && scene.page_index == self.page_index
            && scene.revision == self.revision
            && scene.selection_revision == self.selection_revision
            && scene.options_key() == self.options
            && scene.selected.len() == self.objects.len()
            && self.objects.iter().all(|original| {
                scene.selected_set.contains(&original.id)
                    && scene.get(&original.id).is_some_and(|current| {
                        current.fingerprint == original.fingerprint
                            && current.bounds == original.bounds
                    })
            })
    }
    pub fn command(&self) -> Value {
        json!({"type":"pdf-object-transform","sourceId":self.source_id,"pageIndex":self.page_index,"objectRevision":self.revision,"selectionRevision":self.selection_revision,
            "ids":self.objects.iter().map(|object|object.id.clone()).collect::<Vec<_>>(),
            "expected":self.objects.iter().map(|object|json!({"id":object.id,"fingerprint":object.fingerprint})).collect::<Vec<_>>(),
            "fromBounds":self.original,"bounds":self.current})
    }
}

/// Verify only a prospective snap target. A normal group has no indexed paint
/// of its own, so a bounded traversal looks for any painted descendant. This
/// proves visibility, not exact visible extrema: group anchors remain the
/// conservative union built by Scene. No page-wide candidate query occurs.
fn snap_target_visible(
    scene: &Scene,
    key: usize,
    metric: [f64; 2],
    geometry_cache: &mut pdf_studio_selection::QueryCache,
    remaining: &Cell<usize>,
    visits_remaining: &Cell<usize>,
) -> Option<bool> {
    let index = scene.index.as_ref()?;
    let mut memo = scene.snap_visibility.borrow_mut();
    memo.bind(metric);
    if let Some(visible) = memo.get(key) {
        return Some(visible);
    }
    let mut pending = vec![key];
    let mut visited = std::collections::HashSet::new();
    let mut unknown = false;
    while let Some(current) = pending.pop() {
        // Even a missing indexed key or cached empty descendant takes bounded
        // traversal work. Do not let wholly clipped groups scan for free.
        let visits = visits_remaining.get().checked_sub(1)?;
        visits_remaining.set(visits);
        if !visited.insert(current) {
            continue;
        }
        if let Some(visible) = memo.get(current) {
            if visible {
                memo.insert(key, true);
                return Some(true);
            }
            continue;
        }
        if !scene
            .objects
            .get(current)
            .is_some_and(|object| object.visible)
        {
            memo.insert(current, false);
            continue;
        }
        let answer = index.visible_cached(
            current,
            pdf_studio_selection::Query {
                metric,
                tolerance_px: 0.0,
                max_segments: remaining.get(),
                ..Default::default()
            },
            geometry_cache,
        );
        remaining.set(remaining.get().saturating_sub(answer.stats.tested_segments));
        if answer.stats.limit_reached {
            return None;
        }
        if answer.visible == Some(true) {
            memo.insert(current, true);
            memo.insert(key, true);
            return Some(true);
        }
        unknown |= answer.visible.is_none();
        let children = scene
            .children
            .get(&current)
            .map(Vec::as_slice)
            .unwrap_or_default();
        if children.is_empty() {
            if answer.visible == Some(false) {
                memo.insert(current, false);
            }
            continue;
        }
        // Bound queued work as well as visited work; a huge group's adjacency
        // list must not allocate or scan all descendants before the first hit.
        let available = visits.saturating_sub(pending.len());
        let first = children.len().saturating_sub(available);
        unknown |= first > 0;
        pending.extend(children[first..].iter().copied());
    }
    if unknown {
        None
    } else {
        memo.insert(key, false);
        Some(false)
    }
}

#[derive(Clone)]
pub(super) struct SelectionTap {
    source_id: String,
    page_index: u64,
    revision: String,
    selection_revision: u64,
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
            selection_revision: scene.selection_revision,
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
            && scene.selection_revision == self.selection_revision
            && scene.selected == self.selected
            && scene.get(&self.object.id) == Some(&self.object)
    }
    pub fn command(&self) -> Value {
        json!({"type":"pdf-object-select","id":self.object.id,"additive":true,
            "sourceId":self.source_id,"pageIndex":self.page_index,"objectRevision":self.revision,
            "selectionRevision":self.selection_revision})
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Hover {
    pub key: usize,
    pub kind: pdf_studio_selection::HitKind,
    pub count: usize,
    pub approximate: bool,
}

/// Selection is transient until release, scoped to the exact page, projection
/// and selection epoch. Pinch/capture loss/Escape drops it without a host edit.
#[derive(Clone)]
pub(super) struct Marquee {
    pub source_id: String,
    pub page_index: u64,
    pub revision: String,
    pub selection_revision: u64,
    pub start: [f64; 2],
    pub current: [f64; 2],
    pub view: Rect,
    pub mode: &'static str,
    pub region_mode: String,
    pub moved: bool,
}
impl Marquee {
    fn new(scene: &Scene, start: [f64; 2], view: Rect, modifiers: KeyModifiers) -> Self {
        let shift = modifiers.contains(KeyModifiers::SHIFT);
        let primary = modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::META);
        let mode = if modifiers.contains(KeyModifiers::ALT) {
            "subtract"
        } else if shift && primary {
            "intersect"
        } else if primary {
            "toggle"
        } else if shift || scene.multi_select {
            "add"
        } else {
            "replace"
        };
        Self {
            source_id: scene.source_id.clone(),
            page_index: scene.page_index,
            revision: scene.revision.clone(),
            selection_revision: scene.selection_revision,
            start,
            current: start,
            view,
            mode,
            region_mode: scene.marquee_mode.clone(),
            moved: false,
        }
    }
    pub fn keeps_capture(&self, scene: &Scene) -> bool {
        scene.editable
            && self.source_id == scene.source_id
            && self.page_index == scene.page_index
            && self.revision == scene.revision
            && self.selection_revision == scene.selection_revision
    }
    pub fn bounds(&self) -> Bounds {
        [
            self.start[0].min(self.current[0]),
            self.start[1].min(self.current[1]),
            (self.start[0] - self.current[0]).abs(),
            (self.start[1] - self.current[1]).abs(),
        ]
    }
    fn region(&self) -> pdf_studio_selection::RegionMode {
        if self.region_mode == "contain"
            || (self.region_mode == "directional" && self.current[0] >= self.start[0])
        {
            pdf_studio_selection::RegionMode::Contain
        } else {
            pdf_studio_selection::RegionMode::Intersect
        }
    }
}

pub(super) struct HoverVisual {
    key: usize,
    revision: String,
    view: Rect,
    geometry: Ref<StreamGeometry>,
    clips: Vec<Ref<StreamGeometry>>,
}

fn outline_geometry(
    segments: &[pdf_studio_selection::Segment],
    matrix: [f64; 6],
    rect: Rect,
    rule: pdf_studio_selection::FillRule,
) -> Ref<StreamGeometry> {
    use pdf_studio_selection::Segment;
    let output = StreamGeometry::new();
    let point = |p: [f64; 2]| {
        Point::new(
            rect.x + (matrix[0] * p[0] + matrix[2] * p[1] + matrix[4]) * rect.width,
            rect.y + (matrix[1] * p[0] + matrix[3] * p[1] + matrix[5]) * rect.height,
        )
    };
    {
        let mut builder = output.open();
        builder.set_fill_rule(if rule == pdf_studio_selection::FillRule::EvenOdd {
            FillRule::EvenOdd
        } else {
            FillRule::NonZero
        });
        let mut open = false;
        let mut first = None;
        let mut current = None;
        for segment in segments {
            match segment {
                Segment::Move(p) => {
                    if open {
                        builder.end_figure(false);
                    }
                    let p = point(*p);
                    builder.begin_figure(p, true);
                    open = true;
                    first = Some(p);
                    current = Some(p);
                }
                Segment::Line(p) => {
                    if !open {
                        if let Some(p) = current {
                            builder.begin_figure(p, true);
                            open = true;
                        }
                    }
                    if open {
                        let p = point(*p);
                        builder.line_to(p, true);
                        current = Some(p);
                    }
                }
                Segment::Cubic {
                    control1,
                    control2,
                    to,
                } => {
                    if !open {
                        if let Some(p) = current {
                            builder.begin_figure(p, true);
                            open = true;
                        }
                    }
                    if open {
                        let p = point(*to);
                        builder.cubic_bezier_to(point(*control1), point(*control2), p, true);
                        current = Some(p);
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
    output
}
fn quad_segments(quads: &[[[f64; 2]; 4]]) -> Vec<pdf_studio_selection::Segment> {
    use pdf_studio_selection::Segment;
    quads
        .iter()
        .flat_map(|q| {
            [
                Segment::Move(q[0]),
                Segment::Line(q[1]),
                Segment::Line(q[2]),
                Segment::Line(q[3]),
                Segment::Close,
            ]
        })
        .collect()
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
            Gesture::PdfObjects(_)
                | Gesture::PdfObjectTap(_)
                | Gesture::PdfNode(_)
                | Gesture::PdfMarquee(_)
        );
        if active {
            self.cancel_transient_gesture();
        }
    }

    pub(super) fn cancel_changed_object_view(&self) {
        let view = match &*self.gesture.borrow() {
            Gesture::PdfObjects(value) => Some(value.view),
            Gesture::PdfObjectTap(value) => Some(value.view),
            Gesture::PdfMarquee(value) => Some(value.view),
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

    fn object_handle_hit(
        &self,
        scene: &Scene,
        point: Point,
        rect: Rect,
        touch: bool,
    ) -> Option<usize> {
        if !scene.can_transform_selection {
            return None;
        }
        let bounds = scene.selection_bounds()?;
        let target = Self::bounds_rect(rect, bounds);
        let radius = if touch { 22.0 } else { 10.0 };
        let tiny_interior = target.width < radius * 2.0
            && target.height < radius * 2.0
            && point.x > target.x
            && point.x < target.right()
            && point.y > target.y
            && point.y < target.bottom();
        if tiny_interior {
            return None;
        }
        self.object_handles(rect, bounds)
            .into_iter()
            .map(|(index, p)| (index, (p.x - point.x).hypot(p.y - point.y)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .filter(|(_, distance)| *distance <= radius)
            .map(|(index, _)| index)
    }
    fn set_object_cursor(
        &self,
        scene: &Scene,
        hover: bool,
        point: Point,
        rect: Rect,
        modifiers: KeyModifiers,
    ) {
        use ferroui_base::input::{Cursor, StandardCursorType as C};
        let cursor = if self.space_pan.get() || (scene.selection_drag == "pan" && !hover) {
            C::Hand
        } else if scene.selection_drag == "marquee" {
            C::Cross
        } else if let Some(handle) = (!modifiers.contains(KeyModifiers::ALT))
            .then(|| self.object_handle_hit(scene, point, rect, false))
            .flatten()
        {
            match handle {
                0 => C::TopLeftCorner,
                1 | 5 => C::SizeNorthSouth,
                2 => C::TopRightCorner,
                3 | 7 => C::SizeWestEast,
                4 => C::BottomRightCorner,
                6 => C::BottomLeftCorner,
                _ => C::Arrow,
            }
        } else if hover {
            C::SizeAll
        } else {
            C::Cross
        };
        if self.object_cursor.replace(Some(cursor)) != Some(cursor) {
            self.set_cursor(Some(Cursor::new(cursor)));
        }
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

    fn object_hits(
        &self,
        scene: &Scene,
        point: [f64; 2],
        rect: Rect,
        touch: bool,
        drill: bool,
    ) -> Vec<(usize, pdf_studio_selection::HitKind, bool)> {
        let Some(index) = &scene.index else {
            return Vec::new();
        };
        let result = index.query_point_cached(
            point,
            pdf_studio_selection::Query {
                metric: [rect.width, rect.height],
                tolerance_px: if touch { 9.0 } else { 4.0 },
                max_results: scene.objects.len(),
                ..Default::default()
            },
            &mut self.object_query_cache.borrow_mut(),
            |key| scene.target(key, drill).is_some(),
        );
        self.object_query_stats.set(result.stats);
        let mut seen = std::collections::HashSet::new();
        result
            .hits
            .into_iter()
            .filter_map(|hit| {
                let key = scene.target(hit.key, drill)?;
                seen.insert(key).then_some((key, hit.kind, hit.approximate))
            })
            .take(256)
            .collect()
    }

    pub(super) fn hover_pdf_objects(&self, point: Point, rect: Rect, modifiers: KeyModifiers) {
        if self.tool.borrow().as_str() != "pdf-object" || self.touch_input.get() {
            self.object_hover.borrow_mut().take();
            return;
        }
        let scene = self.pdf_objects.borrow();
        let normal = [
            (point.x - rect.x) / rect.width,
            (point.y - rect.y) / rect.height,
        ];
        let next = if scene.editable && !scene.node_mode && rect.contains(point) {
            let hits = self.object_hits(
                &scene,
                normal,
                rect,
                false,
                modifiers.contains(KeyModifiers::ALT),
            );
            hits.first().map(|(key, kind, approximate)| Hover {
                key: *key,
                kind: *kind,
                count: hits.len(),
                approximate: *approximate,
            })
        } else {
            None
        };
        self.set_object_cursor(&scene, next.is_some(), point, rect, modifiers);
        if *self.object_hover.borrow() != next {
            *self.object_hover.borrow_mut() = next;
            self.invalidate_visual();
        }
    }

    pub(super) fn finish_marquee(&self, marquee: &Marquee) -> Option<Value> {
        let scene = self.pdf_objects.borrow();
        if !marquee.keeps_capture(&scene) || !same_view(marquee.view, self.image_rect()) {
            return None;
        }
        let mut ids = Vec::new();
        if marquee.moved {
            let index = scene.index.as_ref()?;
            let query = pdf_studio_selection::Query {
                metric: [marquee.view.width, marquee.view.height],
                tolerance_px: 0.0,
                max_results: scene.objects.len(),
                ..Default::default()
            };
            let result = index.query_region_cached(
                marquee.bounds(),
                marquee.region(),
                query,
                &mut self.object_query_cache.borrow_mut(),
                |key| scene.target(key, true).is_some(),
            );
            let mut stats = result.stats;
            self.object_query_stats.set(stats);
            if stats.limit_reached {
                return Some(
                    json!({"type":"pdf-object-select-many","ids":[],"limitReached":true,
                    "sourceId":marquee.source_id,"pageIndex":marquee.page_index,
                    "objectRevision":marquee.revision,"selectionRevision":marquee.selection_revision}),
                );
            }
            let mut counts = HashMap::new();
            let mut ordered = Vec::new();
            for hit in result.hits {
                if let Some(key) = scene.target(hit.key, true) {
                    let count = counts.entry(key).or_insert(0);
                    if *count == 0 {
                        ordered.push(key);
                    }
                    *count += 1;
                }
            }
            // Index bounds are conservative: a child wholly inside a clip hole
            // can survive indexing while painting nothing. Only unresolved
            // promoted groups need a page visibility query to establish their
            // true denominator. Reuse prepared geometry and the initial query's
            // remaining work budget instead of preparing visibility eagerly.
            let unresolved: std::collections::HashSet<_> = ordered
                .iter()
                .copied()
                .filter(|key| {
                    marquee.region() == pdf_studio_selection::RegionMode::Contain
                        && scene.objects[*key].kind == "form"
                        && counts[key] < scene.group_leaves.get(key).copied().unwrap_or(1)
                })
                .collect();
            let mut visible_counts: HashMap<_, usize> =
                unresolved.iter().map(|key| (*key, 0)).collect();
            if !unresolved.is_empty() {
                let visible = index.query_region_cached(
                    [0.0, 0.0, 1.0, 1.0],
                    pdf_studio_selection::RegionMode::Intersect,
                    pdf_studio_selection::Query {
                        max_segments: query.max_segments.saturating_sub(stats.tested_segments),
                        ..query
                    },
                    &mut self.object_query_cache.borrow_mut(),
                    |key| {
                        scene
                            .target(key, true)
                            .is_some_and(|target| unresolved.contains(&target))
                    },
                );
                stats.visited_nodes += visible.stats.visited_nodes;
                stats.tested_objects += visible.stats.tested_objects;
                stats.tested_segments += visible.stats.tested_segments;
                stats.prepared_shapes += visible.stats.prepared_shapes;
                stats.prepared_clips += visible.stats.prepared_clips;
                stats.cache_hits += visible.stats.cache_hits;
                stats.limit_reached |= visible.stats.limit_reached;
                self.object_query_stats.set(stats);
                if stats.limit_reached {
                    return Some(
                        json!({"type":"pdf-object-select-many","ids":[],"limitReached":true,
                        "sourceId":marquee.source_id,"pageIndex":marquee.page_index,
                        "objectRevision":marquee.revision,"selectionRevision":marquee.selection_revision}),
                    );
                }
                for hit in visible.hits {
                    if let Some(key) = scene.target(hit.key, true) {
                        *visible_counts.entry(key).or_insert(0) += 1;
                    }
                }
            }
            // Every painted descendant must fit before a promoted group is
            // accepted by a containment window. Crossing needs just one hit.
            for key in ordered.into_iter().rev() {
                if marquee.region() == pdf_studio_selection::RegionMode::Contain
                    && scene.objects[key].kind == "form"
                    && counts[&key]
                        < visible_counts
                            .get(&key)
                            .copied()
                            .unwrap_or_else(|| scene.group_leaves.get(&key).copied().unwrap_or(1))
                {
                    continue;
                }
                ids.push(scene.objects[key].id.clone());
            }
        } else if marquee.mode != "replace" {
            return None;
        }
        Some(
            json!({"type":"pdf-object-select-many","ids":ids,"mode":marquee.mode,
            "sourceId":marquee.source_id,"pageIndex":marquee.page_index,
            "objectRevision":marquee.revision,"selectionRevision":marquee.selection_revision}),
        )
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
        if scene.selection_drag == "marquee" {
            return (
                Gesture::PdfMarquee(Marquee::new(&scene, normal, rect, modifiers)),
                None,
            );
        }
        let selection = scene.selection();
        if !modifiers.contains(KeyModifiers::ALT) {
            if let Some(handle) = self.object_handle_hit(&scene, point, rect, touch) {
                if let Some(manipulation) =
                    Manipulation::new(&scene, selection.clone(), normal, Some(handle), rect)
                {
                    return (Gesture::PdfObjects(manipulation), None);
                }
            }
        }
        let inside = point.x >= rect.x
            && point.x <= rect.right()
            && point.y >= rect.y
            && point.y <= rect.bottom();
        let cycle = modifiers.contains(KeyModifiers::ALT);
        let hits = if inside {
            self.object_hits(&scene, normal, rect, touch, cycle)
        } else {
            Vec::new()
        };
        let hit_index = if cycle {
            hits.iter()
                .position(|(key, _, _)| scene.selected_set.contains(&scene.objects[*key].id))
                .map(|current| {
                    if modifiers.contains(KeyModifiers::SHIFT) {
                        (current + hits.len() - 1) % hits.len()
                    } else {
                        (current + 1) % hits.len()
                    }
                })
                .unwrap_or(0)
        } else {
            0
        };
        if let Some((key, _, approximate)) = hits.get(hit_index) {
            let hit = scene.objects[*key].clone();
            let selected = scene.selected_set.contains(&hit.id);
            let candidates: Vec<_> = hits
                .iter()
                .map(|(key, _, _)| scene.objects[*key].id.clone())
                .collect();
            let approximate_candidates: Vec<_> = hits
                .iter()
                .filter(|(_, _, approximate)| *approximate)
                .map(|(key, _, _)| scene.objects[*key].id.clone())
                .collect();
            if cycle {
                return (
                    Manipulation::new(&scene, vec![hit.clone()], normal, None, rect)
                        .map(Gesture::PdfObjects)
                        .unwrap_or(Gesture::None),
                    Some(
                        json!({"type":"pdf-object-select","id":hit.id,"candidates":candidates,"approximate":approximate,"approximateCandidates":approximate_candidates,
                    "sourceId":scene.source_id,"pageIndex":scene.page_index,"objectRevision":scene.revision,
                    "selectionRevision":scene.selection_revision}),
                    ),
                );
            }
            if additive && selected {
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
            let command = Some(
                json!({"type":"pdf-object-select","id":hit.id,"candidates":candidates,"approximate":approximate,"approximateCandidates":approximate_candidates,
                "additive":additive,"preserveSelection":selected,
                "sourceId":scene.source_id,"pageIndex":scene.page_index,"objectRevision":scene.revision,
                "selectionRevision":scene.selection_revision}),
            );
            let gesture = Manipulation::new(&scene, next, normal, None, rect)
                .map(Gesture::PdfObjects)
                .unwrap_or(Gesture::None);
            (gesture, command)
        } else if inside
            && scene.selection_drag != "pan"
            && (!touch || scene.selection_drag == "marquee")
        {
            (
                Gesture::PdfMarquee(Marquee::new(&scene, normal, rect, modifiers)),
                None,
            )
        } else {
            (
                pan(),
                (!additive).then(|| json!({"type":"pdf-object-clear"})),
            )
        }
    }

    pub(super) fn snap_object_move(
        &self,
        manipulation: &mut Manipulation,
        modifiers: KeyModifiers,
    ) {
        manipulation.snap_guides = [None, None];
        self.object_snap_stats.set(Default::default());
        let scene = self.pdf_objects.borrow();
        if !scene.snap
            || !manipulation.moved
            || manipulation.handle.is_some()
            || modifiers.contains(KeyModifiers::ALT)
        {
            return;
        }
        let Some(index) = &scene.snap_index else {
            return;
        };
        let delta = [
            manipulation.current[0] - manipulation.original[0],
            manipulation.current[1] - manipulation.original[1],
        ];
        let constrained = modifiers.contains(KeyModifiers::SHIFT);
        let axes = if constrained && delta[0].abs() > 0.0 {
            [true, false]
        } else if constrained && delta[1].abs() > 0.0 {
            [false, true]
        } else if constrained {
            [false, false]
        } else {
            [true, true]
        };
        let metric = [manipulation.view.width, manipulation.view.height];
        let remaining = Cell::new(manipulation.snap_visibility_remaining);
        let visits_remaining = Cell::new(manipulation.snap_visibility_visits_remaining);
        let visibility_limit = Cell::new(false);
        let mut result = index.snap(
            manipulation.original,
            delta,
            pdf_studio_selection::SnapQuery {
                metric,
                tolerance_px: 5.0,
                axes,
                include_page: scene.snap_page,
                ..Default::default()
            },
            |key| {
                if manipulation.snap_excluded.contains(&key)
                    || scene
                        .ancestor_indices(key)
                        .iter()
                        .any(|parent| manipulation.snap_keys.contains(parent))
                    || scene.target(key, true) != Some(key)
                {
                    return false;
                }
                match snap_target_visible(
                    &scene,
                    key,
                    metric,
                    &mut self.object_query_cache.borrow_mut(),
                    &remaining,
                    &visits_remaining,
                ) {
                    Some(visible) => visible,
                    None => {
                        visibility_limit.set(true);
                        false
                    }
                }
            },
        );
        manipulation.snap_visibility_remaining = remaining.get();
        manipulation.snap_visibility_visits_remaining = visits_remaining.get();
        result.stats.limit_reached |= visibility_limit.get();
        self.object_snap_stats.set(result.stats);
        manipulation.current = objects_geometry::moved(manipulation.original, result.delta);
        manipulation.snap_guides = [result.x, result.y];
    }

    fn draw_object_guides(&self, context: &mut DrawingContext, rect: Rect) {
        let gesture = self.gesture.borrow();
        let Gesture::PdfObjects(manipulation) = &*gesture else {
            return;
        };
        let pen: Rc<dyn IPen> = Pen::with_brush(
            Some(SolidColorBrush::with_color(Color::from_rgb(151, 57, 195)).into()),
            1.0,
        )
        .into();
        for (axis, guide) in manipulation.snap_guides.iter().enumerate() {
            let Some(guide) = guide else {
                continue;
            };
            let start = guide.span[0].clamp(0.0, 1.0);
            let end = guide.span[1].clamp(0.0, 1.0);
            let (a, b) = if axis == 0 {
                ([guide.coordinate, start], [guide.coordinate, end])
            } else {
                ([start, guide.coordinate], [end, guide.coordinate])
            };
            context.draw_line(&pen, Self::screen(rect, a), Self::screen(rect, b));
        }
    }

    fn draw_object_hover(&self, context: &mut DrawingContext, rect: Rect, scene: &Scene) {
        use pdf_studio_selection::{FillRule as Rule, IDENTITY, Shape};
        let hover = self.object_hover.borrow();
        let Some(hover) = hover.as_ref() else {
            return;
        };
        let Some(visual) = scene.objects.get(hover.key) else {
            return;
        };
        if scene.selected_set.contains(&visual.id) {
            return;
        }
        let mut cached = self.object_hover_visual.borrow_mut();
        let valid = cached
            .as_ref()
            .is_some_and(|v| v.key == hover.key && v.revision == scene.revision && v.view == rect);
        if !valid {
            let object = scene
                .index
                .as_ref()
                .and_then(|index| index.object(hover.key));
            // Adorners must remain bounded too: a cheap fallback pick must not
            // compile hundreds of thousands of glyph outlines on the UI thread.
            let shape_cost = object.map_or(0, |object| match &object.shape {
                Shape::Path(path) => path.segments.len(),
                Shape::Quads(quads) => quads.len().saturating_mul(5),
                _ => 5,
            });
            let clip_cost = object
                .into_iter()
                .flat_map(|o| o.clip_ids.iter())
                .filter_map(|id| scene.index.as_ref()?.clip(*id))
                .map(|clip| clip.segments.len())
                .sum::<usize>();
            let detailed = hover.kind != pdf_studio_selection::HitKind::Fallback
                && shape_cost.saturating_add(clip_cost) <= 8192;
            let geometry = match object.filter(|_| detailed).map(|o| &o.shape) {
                Some(Shape::Path(path)) => outline_geometry(
                    &path.segments,
                    path.transform,
                    rect,
                    path.fill.unwrap_or_default(),
                ),
                Some(Shape::Quad(quad)) => {
                    outline_geometry(&quad_segments(&[*quad]), IDENTITY, rect, Rule::NonZero)
                }
                Some(Shape::Quads(quads)) => {
                    outline_geometry(&quad_segments(quads), IDENTITY, rect, Rule::NonZero)
                }
                _ => {
                    let [x, y, w, h] = scene
                        .index
                        .as_ref()
                        .and_then(|index| index.bounds(hover.key))
                        .unwrap_or(visual.bounds);
                    outline_geometry(
                        &quad_segments(&[[[x, y], [x + w, y], [x + w, y + h], [x, y + h]]]),
                        IDENTITY,
                        rect,
                        Rule::NonZero,
                    )
                }
            };
            let clips = object
                .into_iter()
                .filter(|_| detailed)
                .flat_map(|o| o.clip_ids.iter())
                .filter_map(|id| scene.index.as_ref()?.clip(*id))
                .map(|clip| outline_geometry(&clip.segments, clip.transform, rect, clip.rule))
                .collect();
            *cached = Some(HoverVisual {
                key: hover.key,
                revision: scene.revision.clone(),
                view: rect,
                geometry,
                clips,
            });
        }
        let Some(cached) = cached.as_ref() else {
            return;
        };
        let states: Vec<_> = cached
            .clips
            .iter()
            .map(|clip| context.push_geometry_clip(&clip.upcast_ref()))
            .collect();
        let colour = if hover.kind == pdf_studio_selection::HitKind::Fallback {
            Color::from_rgb(180, 104, 8)
        } else {
            Color::from_rgb(0, 123, 167)
        };
        let pen: Rc<dyn IPen> =
            Pen::with_brush(Some(SolidColorBrush::with_color(colour).into()), 1.5).into();
        context.draw_geometry(None, Some(&pen), &cached.geometry.upcast_ref());
        for state in states.into_iter().rev() {
            context.pop(state);
        }
    }
    fn draw_object_marquee(&self, context: &mut DrawingContext, rect: Rect) {
        let gesture = self.gesture.borrow();
        let Gesture::PdfMarquee(marquee) = &*gesture else {
            return;
        };
        if !marquee.moved {
            return;
        }
        let colour = if marquee.region() == pdf_studio_selection::RegionMode::Contain {
            Color::from_argb(28, 0, 95, 184)
        } else {
            Color::from_argb(32, 0, 128, 96)
        };
        let brush: Rc<dyn IBrush> = SolidColorBrush::with_color(colour).into();
        let pen: Rc<dyn IPen> = Pen::with_brush(Some(BLUE.with(Rc::clone)), 1.0).into();
        context.draw_rectangle(
            Some(&brush),
            Some(&pen),
            Self::bounds_rect(rect, marquee.bounds()),
            0.0,
            0.0,
            &ferroui_base::media::BoxShadows::default(),
        );
    }

    pub(super) fn draw_pdf_objects(&self, context: &mut DrawingContext, rect: Rect) {
        if self.draw_pdf_nodes(context, rect) {
            return;
        }
        let scene = self.pdf_objects.borrow();
        self.draw_object_hover(context, rect, &scene);
        self.draw_object_marquee(context, rect);
        self.draw_object_guides(context, rect);
        let selection = scene.selected_objects();
        if scene.selected_indices.is_empty() {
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
        // Large selections use one aggregate adorner; painting thousands of
        // tiny frames cannot communicate more information and stalls dragging.
        for object in selection
            .clone()
            .take(if scene.selected_indices.len() <= 256 {
                256
            } else {
                0
            })
        {
            let bounds = transform.map_or(object.bounds, |value| {
                objects_geometry::mapped(object.bounds, value.original, value.current)
            });
            context.draw_rectangle_outline(&thin, Self::bounds_rect(rect, bounds), 0.0);
        }
        context.draw_rectangle_outline(&pen, Self::bounds_rect(rect, frame), 0.0);
        if scene.editable && self.can_edit.get() && selection.clone().all(|object| object.transform)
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
            if !matches!(*self.gesture.borrow(), Gesture::None) {
                self.cancel_drawing();
                return true;
            }
            if scene.node_mode {
                self.cancel_drawing();
                crate::dispatch(json!({"type":"pdf-object-path-mode","value":"object"}));
                return true;
            }
            if scene.selected.is_empty() && scene.isolation_id.is_some() {
                crate::command("pdf-object-exit-isolation");
                return true;
            }
            if scene.selected.is_empty() {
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
        if event.key_modifiers.contains(KeyModifiers::ALT) {
            match event.key {
                Key::PageUp | Key::PageDown => {
                    if scene.hit_stack.len() > 1 {
                        crate::dispatch(
                            json!({"type":"pdf-object-cycle","direction":if event.key == Key::PageUp {-1} else {1}}),
                        );
                    }
                    return true;
                }
                Key::Up => {
                    if selected.len() == 1
                        && selected[0]
                            .parent_id
                            .as_deref()
                            .and_then(|id| scene.get(id))
                            .is_some_and(|parent| {
                                Some(parent.id.as_str()) != scene.isolation_id.as_deref()
                                    && (scene.selection_filter == "all"
                                        || scene.selection_filter == parent.kind)
                            })
                    {
                        crate::command("pdf-object-select-parent");
                    }
                    return true;
                }
                Key::Down => {
                    if selected.len() == 1 && selected[0].kind == "form" {
                        crate::command("pdf-object-select-children");
                    }
                    return true;
                }
                _ => {}
            }
        }
        if event.key == Key::Enter && selected.len() == 1 && selected[0].kind == "form" {
            crate::command("pdf-object-isolate");
            return true;
        }
        if primary {
            let action = match event.key {
                Key::A if event.key_modifiers.contains(KeyModifiers::SHIFT) => {
                    Some(("pdf-object-clear", has_selection))
                }
                Key::I if event.key_modifiers.contains(KeyModifiers::SHIFT) => {
                    Some(("pdf-object-select-invert", !scene.objects.is_empty()))
                }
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
