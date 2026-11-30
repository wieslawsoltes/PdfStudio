//! Paint-aware selection independent of a PDF parser, renderer or UI framework.
//!
//! Geometry uses page coordinates. [`Query::metric`] converts those coordinates
//! into display pixels; tolerance and adaptive approximation are consequently
//! stable while zooming. An immutable [`HitIndex`] owns a broad-phase BVH, while
//! a host-owned [`QueryCache`] lazily prepares only candidate shapes and clips.

mod geometry;
mod index;
mod math;
mod snapping;
mod spatial;

pub use index::{HitIndex, QueryCache};
pub use snapping::{
    SnapAnchor, SnapGuide, SnapIndex, SnapObject, SnapQuery, SnapResult, SnapStats,
};
use std::sync::Arc;

pub type Point = [f64; 2];
/// `[left, top, width, height]`; widths and heights may be zero for hairlines.
pub type Bounds = [f64; 4];
/// `[a, b, c, d, e, f]`, mapping `(x,y)` to `(ax+cy+e,bx+dy+f)`.
pub type Affine = [f64; 6];
pub const IDENTITY: Affine = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

#[derive(Clone, Debug, PartialEq)]
pub enum Segment {
    Move(Point),
    Line(Point),
    Cubic {
        control1: Point,
        control2: Point,
        to: Point,
    },
    Close,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FillRule {
    #[default]
    NonZero,
    EvenOdd,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineCap {
    #[default]
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StrokeStyle {
    /// Width in the path's local coordinates. Zero means a one-display-pixel hairline.
    pub width: f64,
    pub cap: LineCap,
    pub join: LineJoin,
    pub miter_limit: f64,
    pub dash: Vec<f64>,
    pub dash_offset: f64,
}

impl Default for StrokeStyle {
    fn default() -> Self {
        Self {
            width: 1.0,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            miter_limit: 10.0,
            dash: Vec::new(),
            dash_offset: 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Path {
    pub segments: Vec<Segment>,
    pub transform: Affine,
    pub fill: Option<FillRule>,
    pub stroke: Option<StrokeStyle>,
}

impl Default for Path {
    fn default() -> Self {
        Self {
            segments: Vec::new(),
            transform: IDENTITY,
            fill: None,
            stroke: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// Explicit conservative fallback. It never outranks known painted geometry.
    Bounds(Bounds),
    Quad([Point; 4]),
    /// For text, each entry can describe one glyph or a correctly oriented run.
    Quads(Vec<[Point; 4]>),
    Path(Path),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub segments: Vec<Segment>,
    pub transform: Affine,
    pub rule: FillRule,
}

impl Default for Clip {
    fn default() -> Self {
        Self {
            segments: Vec::new(),
            transform: IDENTITY,
            rule: FillRule::NonZero,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    /// Stable host identity. This need not equal the object's vector position.
    pub key: usize,
    /// Additional conservative bounds. Exact geometry expands these when needed.
    pub bounds: Bounds,
    pub shape: Shape,
    /// Indices in the index's shared clip pool, intersected in sequence.
    pub clip_ids: Arc<[usize]>,
    pub paint_order: usize,
    pub selectable: bool,
    /// Geometry is useful, but a mask/font/other renderer feature is approximate.
    pub approximate: bool,
}

impl Object {
    pub fn new(key: usize, shape: Shape) -> Self {
        Self {
            key,
            bounds: [0.0; 4],
            shape,
            clip_ids: Arc::from([]),
            paint_order: key,
            selectable: true,
            approximate: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Query {
    /// Display pixels per page coordinate on each axis (both positive).
    pub metric: Point,
    pub tolerance_px: f64,
    /// Cubic centerline and round-arc approximation tolerance in display pixels,
    /// clamped to 0.01..1. Stroke offsets and dash lengths use the resulting polyline.
    pub flatness_px: f64,
    /// Maximum adaptive subdivisions on one cubic (clamped to 1..20).
    pub max_depth: u8,
    /// Work budget for preparing geometry and testing its edges in one query.
    pub max_segments: usize,
    pub max_results: usize,
}

impl Default for Query {
    fn default() -> Self {
        Self {
            metric: [1.0, 1.0],
            tolerance_px: 4.0,
            flatness_px: 0.2,
            max_depth: 16,
            max_segments: 262_144,
            max_results: 64,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum HitKind {
    Exact,
    Proximity,
    Fallback,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub key: usize,
    pub kind: HitKind,
    pub distance_px: f64,
    /// Confidence metadata is independent of painted stacking order. For
    /// example a glyph metric quad still sits above the page background.
    pub approximate: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionMode {
    /// All of the object's visible, painted geometry lies in the selection rectangle.
    Contain,
    /// Any visible painted geometry touches the selection rectangle.
    Intersect,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QueryStats {
    pub visited_nodes: usize,
    pub tested_objects: usize,
    pub tested_segments: usize,
    pub prepared_shapes: usize,
    pub prepared_clips: usize,
    pub cache_hits: usize,
    /// A work or subdivision bound stopped an evaluation. Point hits for the
    /// affected object are conservative `Fallback`s; region results may be
    /// incomplete and must not replace a selection. Region result-cap truncation
    /// also sets this flag.
    pub limit_reached: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct QueryResult {
    pub hits: Vec<Hit>,
    pub stats: QueryStats,
}

/// Direct keyed painted-visibility result. `None` means a work/subdivision
/// bound or unsupported bounds-only geometry prevented a definite answer.
/// Source approximations with useful quad/path coverage remain usable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VisibilityResult {
    pub visible: Option<bool>,
    pub stats: QueryStats,
}
