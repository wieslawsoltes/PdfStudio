use crate::math::{bounds_valid, point_valid, EPS};
use crate::{Bounds, Point};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::sync::Arc;

/// Object bounds from the editor's current immutable scene. Dynamic policies,
/// including hiding the moving selection, belong in the query's key filter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapObject {
    pub key: usize,
    pub bounds: Bounds,
    pub paint_order: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SnapAnchor {
    /// Left on the x axis, top on the y axis.
    Start,
    Center,
    /// Right on the x axis, bottom on the y axis.
    End,
}

impl SnapAnchor {
    const ALL: [Self; 3] = [Self::Start, Self::Center, Self::End];

    fn fraction(self) -> f64 {
        match self {
            Self::Start => 0.0,
            Self::Center => 0.5,
            Self::End => 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapQuery {
    /// Display pixels per page coordinate on each axis (both positive).
    pub metric: Point,
    /// Maximum adjustment in display pixels, clamped to 0..128.
    pub tolerance_px: f64,
    /// Whether snapping may adjust each delta component. A false axis is
    /// preserved exactly, for example when the host constrains a drag to x.
    pub axes: [bool; 2],
    /// Include configured page edge/center anchors without rebuilding the index.
    pub include_page: bool,
    /// Maximum candidate anchors inspected per enabled axis, including filtered
    /// candidates. Clamped to 4096; reaching it is reported in the result.
    pub max_candidates: usize,
}

impl Default for SnapQuery {
    fn default() -> Self {
        Self {
            metric: [1.0, 1.0],
            tolerance_px: 5.0,
            axes: [true, true],
            include_page: true,
            max_candidates: 128,
        }
    }
}

/// A vertical (result.x) or horizontal (result.y) alignment guide, in page
/// coordinates. `span` is the minimum/maximum on the other axis, covering both
/// the target and the final moved selection. A missing key denotes the page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapGuide {
    pub coordinate: f64,
    pub span: [f64; 2],
    pub key: Option<usize>,
    pub moving_anchor: SnapAnchor,
    pub target_anchor: SnapAnchor,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SnapStats {
    pub inspected_anchors: usize,
    pub binary_search_steps: usize,
    pub limit_reached: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SnapResult {
    pub delta: Point,
    pub x: Option<SnapGuide>,
    pub y: Option<SnapGuide>,
    pub stats: SnapStats,
}

#[derive(Clone, Copy, Debug)]
struct Target {
    coordinate: f64,
    span: [f64; 2],
    key: Option<usize>,
    paint_order: usize,
}

#[derive(Debug)]
struct Data {
    // Independent start/center/end lists make each nearest-neighbor stream
    // monotone in the full ranking order, even when many anchors coincide.
    axes: [[Vec<Target>; 3]; 2],
    objects: usize,
    invalid: usize,
    has_page: bool,
}

/// Immutable edge/center alignment index, cheap to clone. Construction is
/// O(n log n); each axis query performs bounded binary searches and merges a
/// fixed eighteen nearest-anchor streams, without scanning the page's objects.
#[derive(Clone, Debug)]
pub struct SnapIndex {
    data: Arc<Data>,
}

impl PartialEq for SnapIndex {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.data, &other.data)
    }
}
impl Eq for SnapIndex {}

impl SnapIndex {
    pub fn new(objects: Vec<SnapObject>, page: Option<Bounds>) -> Self {
        let mut data = Data {
            axes: std::array::from_fn(|_| std::array::from_fn(|_| Vec::new())),
            objects: 0,
            invalid: 0,
            has_page: false,
        };
        let mut keys = HashSet::new();
        for object in objects {
            if !bounds_valid(object.bounds) || !keys.insert(object.key) {
                data.invalid += 1;
                continue;
            }
            data.add(object.bounds, Some(object.key), object.paint_order);
            data.objects += 1;
        }
        if let Some(page) = page.filter(|b| bounds_valid(*b) && b[2] > 0.0 && b[3] > 0.0) {
            data.add(page, None, 0);
            data.has_page = true;
        }
        for axis in &mut data.axes {
            for anchors in axis {
                anchors.sort_unstable_by(|a, b| {
                    a.coordinate
                        .total_cmp(&b.coordinate)
                        .then_with(|| b.paint_order.cmp(&a.paint_order))
                        .then(a.key.is_none().cmp(&b.key.is_none()))
                        .then(a.key.cmp(&b.key))
                });
            }
        }
        Self {
            data: Arc::new(data),
        }
    }

    pub fn len(&self) -> usize {
        self.data.objects
    }

    pub fn is_empty(&self) -> bool {
        self.data.objects == 0 && !self.data.has_page
    }

    pub fn invalid_objects(&self) -> usize {
        self.data.invalid
    }

    /// Align `bounds + delta` to eligible object or page anchors. The filter is
    /// called before accepting any object target and should return false for
    /// every moving key. Configured page anchors respect `query.include_page`.
    ///
    /// Candidates rank by pixel distance, matching start/center/end anchor,
    /// descending paint order, then stable keys/anchor order. When a budget is
    /// reached without finding an eligible target, that axis stays unchanged.
    pub fn snap(
        &self,
        bounds: Bounds,
        delta: Point,
        mut query: SnapQuery,
        filter: impl Fn(usize) -> bool,
    ) -> SnapResult {
        let mut result = SnapResult {
            delta,
            ..Default::default()
        };
        if !bounds_valid(bounds)
            || !point_valid(delta)
            || query
                .metric
                .iter()
                .any(|v| !v.is_finite() || *v <= 0.0 || *v > 1e12)
            || !query.tolerance_px.is_finite()
        {
            return result;
        }
        let moved = [
            bounds[0] + delta[0],
            bounds[1] + delta[1],
            bounds[2],
            bounds[3],
        ];
        if !bounds_valid(moved) {
            return result;
        }
        query.tolerance_px = query.tolerance_px.clamp(0.0, 128.0);
        query.max_candidates = query.max_candidates.min(4096);
        let mut matches = [None, None];
        for axis in 0..2 {
            if query.axes[axis] {
                matches[axis] = self
                    .data
                    .nearest(axis, moved, query, &filter, &mut result.stats);
                if let Some(candidate) = matches[axis] {
                    result.delta[axis] += candidate.target.coordinate - candidate.desired;
                }
            }
        }
        let moved = [
            bounds[0] + result.delta[0],
            bounds[1] + result.delta[1],
            bounds[2],
            bounds[3],
        ];
        let guide = |axis: usize, candidate: Candidate| {
            let other = 1 - axis;
            SnapGuide {
                coordinate: candidate.target.coordinate,
                span: [
                    candidate.target.span[0].min(moved[other]),
                    candidate.target.span[1].max(moved[other] + moved[other + 2]),
                ],
                key: candidate.target.key,
                moving_anchor: candidate.moving,
                target_anchor: candidate.anchor,
            }
        };
        result.x = matches[0].map(|candidate| guide(0, candidate));
        result.y = matches[1].map(|candidate| guide(1, candidate));
        result
    }
}

impl Data {
    fn add(&mut self, bounds: Bounds, key: Option<usize>, paint_order: usize) {
        for axis in 0..2 {
            let other = 1 - axis;
            for (kind, anchor) in SnapAnchor::ALL.into_iter().enumerate() {
                self.axes[axis][kind].push(Target {
                    coordinate: bounds[axis] + bounds[axis + 2] * anchor.fraction(),
                    span: [bounds[other], bounds[other] + bounds[other + 2]],
                    key,
                    paint_order,
                });
            }
        }
    }

    fn nearest(
        &self,
        axis: usize,
        moved: Bounds,
        query: SnapQuery,
        filter: &impl Fn(usize) -> bool,
        stats: &mut SnapStats,
    ) -> Option<Candidate<'_>> {
        let mut streams: [Option<Cursor<'_>>; 18] = std::array::from_fn(|_| None);
        let mut slot = 0;
        for moving in SnapAnchor::ALL {
            let desired = moved[axis] + moved[axis + 2] * moving.fraction();
            for (kind, anchor) in SnapAnchor::ALL.into_iter().enumerate() {
                let values = &self.axes[axis][kind];
                let pivot = lower_bound(values, desired, stats);
                streams[slot] = Some(Cursor {
                    values,
                    index: pivot,
                    end: values.len(),
                    previous: None,
                    desired,
                    moving,
                    anchor,
                });
                slot += 1;
                let begin = if pivot == 0 {
                    0
                } else {
                    lower_bound(&values[..pivot], values[pivot - 1].coordinate, stats)
                };
                streams[slot] = Some(Cursor {
                    values,
                    index: begin,
                    end: pivot,
                    previous: Some(begin),
                    desired,
                    moving,
                    anchor,
                });
                slot += 1;
            }
        }
        for inspected in 0..=query.max_candidates {
            let mut best: Option<(usize, Candidate<'_>)> = None;
            for (index, cursor) in streams.iter().enumerate() {
                let Some(candidate) = cursor.as_ref().and_then(Cursor::peek) else {
                    continue;
                };
                if candidate.distance() * query.metric[axis] > query.tolerance_px + EPS {
                    continue;
                }
                if best.is_none_or(|(_, previous)| candidate.cmp(&previous) == Ordering::Less) {
                    best = Some((index, candidate));
                }
            }
            let (index, candidate) = best?;
            if inspected == query.max_candidates {
                stats.limit_reached = true;
                return None;
            }
            stats.inspected_anchors += 1;
            if candidate.target.key.map_or(query.include_page, filter) {
                return Some(candidate);
            }
            streams[index].as_mut()?.advance(stats);
        }
        None
    }
}

fn lower_bound(values: &[Target], coordinate: f64, stats: &mut SnapStats) -> usize {
    let mut lo = 0;
    let mut hi = values.len();
    while lo < hi {
        stats.binary_search_steps += 1;
        let mid = lo + (hi - lo) / 2;
        if values[mid].coordinate < coordinate {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}

struct Cursor<'a> {
    values: &'a [Target],
    index: usize,
    end: usize,
    // None walks right. Some walks coordinate groups left but preserves the
    // descending paint-order ranking within each group of coincident anchors.
    previous: Option<usize>,
    desired: f64,
    moving: SnapAnchor,
    anchor: SnapAnchor,
}

impl<'a> Cursor<'a> {
    fn peek(&self) -> Option<Candidate<'a>> {
        (self.index < self.end).then(|| Candidate {
            target: &self.values[self.index],
            desired: self.desired,
            moving: self.moving,
            anchor: self.anchor,
        })
    }

    fn advance(&mut self, stats: &mut SnapStats) {
        self.index += 1;
        if self.index >= self.end {
            if let Some(previous) = self.previous.filter(|previous| *previous > 0) {
                let begin = lower_bound(
                    &self.values[..previous],
                    self.values[previous - 1].coordinate,
                    stats,
                );
                self.index = begin;
                self.end = previous;
                self.previous = Some(begin);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Candidate<'a> {
    target: &'a Target,
    desired: f64,
    moving: SnapAnchor,
    anchor: SnapAnchor,
}

impl Candidate<'_> {
    fn distance(self) -> f64 {
        (self.target.coordinate - self.desired).abs()
    }

    fn cmp(&self, other: &Self) -> Ordering {
        self.distance()
            .total_cmp(&other.distance())
            .then((self.moving != self.anchor).cmp(&(other.moving != other.anchor)))
            .then_with(|| other.target.paint_order.cmp(&self.target.paint_order))
            .then(self.target.key.is_none().cmp(&other.target.key.is_none()))
            .then(self.target.key.cmp(&other.target.key))
            .then(self.moving.cmp(&other.moving))
            .then(self.anchor.cmp(&other.anchor))
            .then(self.target.coordinate.total_cmp(&other.target.coordinate))
    }
}
