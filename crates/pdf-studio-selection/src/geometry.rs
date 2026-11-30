use crate::math::*;
use crate::spatial::Bvh;
use crate::{
    Affine, Bounds, Clip, FillRule, HitKind, LineCap, LineJoin, Path, Point, Query, QueryStats,
    RegionMode, Segment, Shape, StrokeStyle,
};

#[derive(Clone, Debug)]
pub(crate) struct Contour {
    pub points: Vec<Point>,
    pub closed: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Fill {
    pub contours: Vec<Contour>,
    pub rule: FillRule,
    edges: Vec<(Point, Point)>,
    edge_index: Bvh,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Prepared {
    /// Filled path contours share one winding rule; individual stroked pieces
    /// and glyph quads are unions and must not cancel one another's winding.
    pub fill: Option<Fill>,
    pub pieces: Vec<Vec<Point>>,
    pub fallback: bool,
    pub limited: bool,
    piece_index: Bvh,
    boundary_edges: Vec<(Point, Point)>,
    boundary_index: Bvh,
}

impl Prepared {
    pub fn weight(&self) -> usize {
        self.pieces.iter().map(Vec::len).sum::<usize>()
            + self
                .fill
                .as_ref()
                .map_or(0, |f| f.contours.iter().map(|c| c.points.len()).sum())
    }
    fn contains(&self, p: Point, stats: &mut QueryStats, query: Query) -> bool {
        if self
            .fill
            .as_ref()
            .is_some_and(|fill| fill.contains(p, stats, query))
        {
            return true;
        }
        let mut inside = false;
        self.piece_index.query([p[0], p[1], 0.0, 0.0], |index| {
            inside = polygon_contains(&self.pieces[index], p, stats, query);
            inside || stats.limit_reached
        });
        inside
    }
    fn edges(&self) -> impl Iterator<Item = (Point, Point)> + '_ {
        self.fill
            .iter()
            .flat_map(|fill| fill.edges())
            .chain(self.pieces.iter().flat_map(|p| polygon_edges(p)))
    }
}

impl Fill {
    fn new(contours: Vec<Contour>, rule: FillRule) -> Self {
        let edges = contours
            .iter()
            .flat_map(|c| polygon_edges(&c.points))
            .collect::<Vec<_>>();
        let edge_index = Bvh::new(
            edges
                .iter()
                .map(|(a, b)| point_bounds([*a, *b]).unwrap())
                .collect(),
        );
        Self {
            contours,
            rule,
            edges,
            edge_index,
        }
    }
    pub fn weight(&self) -> usize {
        self.contours.iter().map(|c| c.points.len()).sum()
    }
    fn edges(&self) -> impl Iterator<Item = (Point, Point)> + '_ {
        // PDF fills implicitly close every open subpath, unlike strokes.
        self.edges.iter().copied()
    }
    fn contains(&self, p: Point, stats: &mut QueryStats, query: Query) -> bool {
        let mut winding = 0i32;
        let Some(bounds) = self.edge_index.bounds() else {
            return false;
        };
        if p[0] > bounds[0] + bounds[2] || p[1] < bounds[1] || p[1] > bounds[1] + bounds[3] {
            return false;
        }
        self.edge_index.query(
            [p[0], p[1], (bounds[0] + bounds[2] - p[0]).max(0.0), 0.0],
            |index| {
                if !charge(stats, query, 1) {
                    return true;
                }
                let (a, b) = self.edges[index];
                winding += winding_edge(p, a, b);
                false
            },
        );
        if stats.limit_reached {
            return false;
        }
        match self.rule {
            FillRule::NonZero => winding != 0,
            FillRule::EvenOdd => winding.abs() % 2 != 0,
        }
    }
}

fn polygon_edges(points: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    points
        .iter()
        .copied()
        .zip(points.iter().copied().cycle().skip(1))
        .take(if points.len() >= 2 {
            points.len() - usize::from(points.first() == points.last())
        } else {
            0
        })
}
fn winding_edge(p: Point, a: Point, b: Point) -> i32 {
    if a[1] <= p[1] {
        if b[1] > p[1] && cross(sub(b, a), sub(p, a)) > 0.0 {
            1
        } else {
            0
        }
    } else if b[1] <= p[1] && cross(sub(b, a), sub(p, a)) < 0.0 {
        -1
    } else {
        0
    }
}
fn polygon_contains(points: &[Point], p: Point, stats: &mut QueryStats, query: Query) -> bool {
    let mut winding = 0;
    for (a, b) in polygon_edges(points) {
        if !charge(stats, query, 1) {
            return false;
        }
        winding += winding_edge(p, a, b);
    }
    winding != 0
}
pub(crate) fn charge(stats: &mut QueryStats, query: Query, count: usize) -> bool {
    if stats.tested_segments.saturating_add(count) > query.max_segments {
        stats.limit_reached = true;
        false
    } else {
        stats.tested_segments += count;
        true
    }
}

fn local_points(segments: &[Segment]) -> impl Iterator<Item = Point> + '_ {
    segments.iter().flat_map(|segment| {
        let mut points = [None; 3];
        match segment {
            Segment::Move(p) | Segment::Line(p) => points[0] = Some(*p),
            Segment::Cubic {
                control1,
                control2,
                to,
            } => points = [Some(*control1), Some(*control2), Some(*to)],
            Segment::Close => {}
        }
        points.into_iter().flatten()
    })
}

pub(crate) fn clip_bounds(clip: &Clip) -> Option<Bounds> {
    if !affine_valid(clip.transform) {
        return None;
    }
    point_bounds(local_points(&clip.segments).map(|p| transform(clip.transform, p)))
}

/// Recognize a single axis-aligned rectangular fill exactly. This deliberately
/// excludes curves, multiple contours, and rotated/sheared rectangles: their
/// bounds alone cannot prove that a clip is redundant for an object.
pub(crate) fn rectangular_clip_bounds(clip: &Clip) -> Option<Bounds> {
    if !affine_valid(clip.transform) {
        return None;
    }
    let mut points = Vec::with_capacity(5);
    let mut closed = false;
    for segment in &clip.segments {
        match segment {
            Segment::Move(point) if points.is_empty() && !closed => {
                points.push(transform(clip.transform, *point));
            }
            Segment::Line(point) if !points.is_empty() && !closed && points.len() < 5 => {
                points.push(transform(clip.transform, *point));
            }
            Segment::Close if !points.is_empty() && !closed => closed = true,
            _ => return None,
        }
    }
    if points.len() == 5 && points.first() == points.last() {
        points.pop();
    }
    if points.len() != 4 {
        return None;
    }
    let bounds = point_bounds(points.iter().copied())?;
    if bounds[2] <= 0.0 || bounds[3] <= 0.0 {
        return None;
    }
    let corners = corners(bounds);
    if !corners.into_iter().all(|corner| points.contains(&corner))
        || !polygon_edges(&points).all(|(a, b)| (a[0] == b[0]) != (a[1] == b[1]))
    {
        return None;
    }
    Some(bounds)
}
pub(crate) fn shape_bounds(shape: &Shape) -> Option<Bounds> {
    match shape {
        Shape::Bounds(b) => bounds_valid(*b).then_some(*b),
        Shape::Quad(q) => point_bounds(*q),
        Shape::Quads(q) => point_bounds(q.iter().flat_map(|q| q.iter().copied())),
        Shape::Path(path) => {
            if !affine_valid(path.transform) || path.fill.is_none() && path.stroke.is_none() {
                return None;
            }
            let mut bounds =
                point_bounds(local_points(&path.segments).map(|p| transform(path.transform, p)))?;
            if let Some(style) = &path.stroke {
                if !stroke_valid(style) {
                    return None;
                }
                let join = if style.join == LineJoin::Miter {
                    style.miter_limit.max(1.0)
                } else {
                    1.0
                };
                let extent = style.width
                    * 0.5
                    * join.max(if style.cap == LineCap::Square {
                        2.0_f64.sqrt()
                    } else {
                        1.0
                    });
                bounds = inflate(
                    bounds,
                    extent * path.transform[0].hypot(path.transform[2]),
                    extent * path.transform[1].hypot(path.transform[3]),
                );
            }
            bounds_valid(bounds).then_some(bounds)
        }
    }
}

pub(crate) fn hairline_extent(shape: &Shape) -> f64 {
    match shape {
        Shape::Path(path) => path.stroke.as_ref().map_or(0.0, |style| {
            if style.width != 0.0 {
                return 0.0;
            }
            let join = if style.join == LineJoin::Miter {
                style.miter_limit
            } else {
                1.0
            };
            let cap = if style.cap == LineCap::Square {
                2.0_f64.sqrt()
            } else {
                1.0
            };
            0.5 * join.max(cap)
        }),
        _ => 0.0,
    }
}
fn stroke_valid(style: &StrokeStyle) -> bool {
    style.width.is_finite()
        && style.width >= 0.0
        && style.width <= 1e9
        && style.miter_limit.is_finite()
        && style.miter_limit >= 1.0
        && style.miter_limit <= 1e6
        && style.dash_offset.is_finite()
        && style.dash_offset.abs() <= 1e12
        && style.dash.len() <= 1024
        && style
            .dash
            .iter()
            .all(|d| d.is_finite() && *d >= 0.0 && *d <= 1e12)
        && (style.dash.is_empty() || style.dash.iter().sum::<f64>() > EPS)
}

fn flatten(
    segments: &[Segment],
    matrix: Affine,
    query: Query,
    stats: &mut QueryStats,
) -> Option<Vec<Contour>> {
    if !affine_valid(matrix) {
        return None;
    }
    let mut result = Vec::new();
    let mut current: Option<Contour> = None;
    let mut resume = None;
    for segment in segments {
        if !charge(stats, query, 1) {
            return None;
        }
        match segment {
            Segment::Move(p) => {
                if !point_valid(*p) || !point_valid(transform(matrix, *p)) {
                    return None;
                }
                if let Some(contour) = current.take() {
                    result.push(contour);
                }
                current = Some(Contour {
                    points: vec![*p],
                    closed: false,
                });
                resume = None;
            }
            Segment::Line(p) => {
                if !point_valid(*p) || !point_valid(transform(matrix, *p)) {
                    return None;
                }
                if current.is_none() {
                    current = Some(Contour {
                        points: vec![resume?],
                        closed: false,
                    });
                    resume = None;
                }
                current.as_mut()?.points.push(*p);
            }
            Segment::Cubic {
                control1,
                control2,
                to,
            } => {
                if ![*control1, *control2, *to]
                    .into_iter()
                    .all(|p| point_valid(p) && point_valid(transform(matrix, p)))
                {
                    return None;
                }
                if current.is_none() {
                    current = Some(Contour {
                        points: vec![resume?],
                        closed: false,
                    });
                    resume = None;
                }
                let contour = current.as_mut()?;
                let from = *contour.points.last()?;
                flatten_cubic(
                    [from, *control1, *control2, *to],
                    matrix,
                    query,
                    stats,
                    &mut contour.points,
                )?;
            }
            Segment::Close => {
                let Some(mut contour) = current.take() else {
                    if resume.is_some() {
                        continue;
                    }
                    return None;
                };
                contour.closed = true;
                let start = *contour.points.first()?;
                if contour.points.last() != Some(&start) {
                    contour.points.push(start);
                }
                // A subsequent line after Close starts at the subpath's first point.
                result.push(contour);
                resume = Some(start);
            }
        }
    }
    if let Some(contour) = current {
        result.push(contour);
    }
    Some(result)
}
fn flatten_cubic(
    curve: [Point; 4],
    matrix: Affine,
    query: Query,
    stats: &mut QueryStats,
    out: &mut Vec<Point>,
) -> Option<()> {
    let mut stack = vec![(curve, 0u8)];
    while let Some((c, depth)) = stack.pop() {
        if !charge(stats, query, 1) {
            return None;
        }
        let device = c.map(|p| transform(matrix, p));
        // Distance to the finite chord (not its infinite line) also bounds
        // collinear reversals/cusps, which a cross-product-only test misses.
        let error = distance(device[1], closest(device[1], device[0], device[3])).max(distance(
            device[2],
            closest(device[2], device[0], device[3]),
        ));
        if error <= query.flatness_px {
            out.push(c[3]);
        } else if depth >= query.max_depth {
            stats.limit_reached = true;
            return None;
        } else {
            let a = lerp(c[0], c[1], 0.5);
            let b = lerp(c[1], c[2], 0.5);
            let d = lerp(c[2], c[3], 0.5);
            let e = lerp(a, b, 0.5);
            let f = lerp(b, d, 0.5);
            let m = lerp(e, f, 0.5);
            stack.push(([m, f, d, c[3]], depth + 1));
            stack.push(([c[0], a, e, m], depth + 1));
        }
    }
    Some(())
}

pub(crate) fn prepare_clip(clip: &Clip, query: Query, stats: &mut QueryStats) -> Option<Fill> {
    let matrix = metric_transform(clip.transform, query.metric);
    let mut contours = flatten(&clip.segments, matrix, query, stats)?;
    for contour in &mut contours {
        for p in &mut contour.points {
            *p = transform(matrix, *p);
        }
    }
    Some(Fill::new(contours, clip.rule))
}

pub(crate) fn prepare(shape: &Shape, query: Query, stats: &mut QueryStats) -> Option<Prepared> {
    let mut result = match shape {
        Shape::Bounds(b) => {
            if !bounds_valid(*b) {
                return None;
            }
            Some(Prepared {
                pieces: vec![corners(*b)
                    .map(|p| [p[0] * query.metric[0], p[1] * query.metric[1]])
                    .to_vec()],
                fallback: true,
                ..Default::default()
            })
        }
        Shape::Quad(quad) => prepare_quads(std::slice::from_ref(quad), query, stats),
        Shape::Quads(quads) => prepare_quads(quads, query, stats),
        Shape::Path(path) => prepare_path(path, query, stats),
    }?;
    if result
        .pieces
        .iter()
        .flatten()
        .any(|point| !point_valid(*point))
    {
        return None;
    }
    result.piece_index = Bvh::new(
        result
            .pieces
            .iter()
            .map(|p| point_bounds(p.iter().copied()).unwrap_or([0.0; 4]))
            .collect(),
    );
    result.boundary_edges = result.edges().collect();
    result.boundary_index = Bvh::new(
        result
            .boundary_edges
            .iter()
            .map(|(a, b)| point_bounds([*a, *b]).unwrap())
            .collect(),
    );
    Some(result)
}
fn prepare_quads(quads: &[[Point; 4]], query: Query, stats: &mut QueryStats) -> Option<Prepared> {
    if !charge(stats, query, quads.len().saturating_mul(4)) {
        return None;
    }
    if !quads.iter().flatten().copied().all(point_valid) {
        return None;
    }
    Some(Prepared {
        pieces: quads
            .iter()
            .map(|q| {
                q.map(|p| [p[0] * query.metric[0], p[1] * query.metric[1]])
                    .to_vec()
            })
            .collect(),
        ..Default::default()
    })
}
fn prepare_path(path: &Path, query: Query, stats: &mut QueryStats) -> Option<Prepared> {
    let matrix = metric_transform(path.transform, query.metric);
    let contours = flatten(&path.segments, matrix, query, stats)?;
    let mut result = Prepared::default();
    if let Some(rule) = path.fill {
        result.fill = Some(Fill::new(
            contours
                .iter()
                .map(|c| Contour {
                    points: c.points.iter().map(|p| transform(matrix, *p)).collect(),
                    closed: true,
                })
                .collect(),
            rule,
        ));
    }
    if let Some(style) = &path.stroke {
        if !stroke_valid(style) {
            return None;
        }
        for contour in &contours {
            for mut fragment in dash_contour(contour, style, query, stats)? {
                if style.width == 0.0 {
                    // A PDF hairline is a device-space stroke, independent of
                    // affine scale and skew. Dashes still use user-space length.
                    for p in &mut fragment.points {
                        *p = transform(matrix, *p);
                    }
                    stroke_contour(
                        &fragment,
                        &StrokeStyle {
                            width: 1.0,
                            ..style.clone()
                        },
                        crate::IDENTITY,
                        query,
                        stats,
                        &mut result.pieces,
                    )?;
                } else {
                    stroke_contour(&fragment, style, matrix, query, stats, &mut result.pieces)?;
                }
            }
        }
    }
    Some(result)
}

fn dash_contour(
    contour: &Contour,
    style: &StrokeStyle,
    query: Query,
    stats: &mut QueryStats,
) -> Option<Vec<Contour>> {
    if style.dash.is_empty() {
        return Some(vec![contour.clone()]);
    }
    let pattern = if style.dash.len() % 2 == 0 {
        style.dash.clone()
    } else {
        style.dash.iter().chain(&style.dash).copied().collect()
    };
    let period = pattern.iter().sum::<f64>();
    let mut phase = style.dash_offset.rem_euclid(period);
    let mut index = 0;
    while phase > 0.0 && phase >= pattern[index] {
        phase -= pattern[index];
        index = (index + 1) % pattern.len();
    }
    let mut remaining = pattern[index] - phase;
    let mut result: Vec<Contour> = Vec::new();
    let mut active: Option<Contour> = None;
    for pair in contour.points.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let len = distance(a, b);
        if len <= EPS {
            continue;
        }
        let mut cursor = 0.0;
        while cursor < len - EPS {
            if !charge(stats, query, 1) {
                return None;
            }
            // Zero-length on intervals are round/square dots. Zero-length off
            // intervals join adjacent painted spans rather than introducing gaps.
            while remaining <= EPS {
                let p = lerp(a, b, cursor / len);
                if index % 2 == 0 {
                    if pattern[index] <= EPS {
                        result.push(Contour {
                            points: vec![p, p],
                            closed: false,
                        });
                    }
                }
                index = (index + 1) % pattern.len();
                remaining = pattern[index];
                if !charge(stats, query, 1) {
                    return None;
                }
            }
            let step = remaining.min(len - cursor);
            let start = lerp(a, b, cursor / len);
            let end = lerp(a, b, (cursor + step) / len);
            if index % 2 == 0 {
                let points = &mut active
                    .get_or_insert_with(|| Contour {
                        points: vec![start],
                        closed: false,
                    })
                    .points;
                if points.last() != Some(&end) {
                    points.push(end);
                }
            } else if let Some(active) = active.take() {
                result.push(active);
            }
            cursor += step;
            remaining -= step;
        }
    }
    if let Some(active) = active {
        result.push(active);
    }
    if contour.closed && result.len() == 1 && result[0].points.first() == result[0].points.last() {
        result[0].closed = true;
    }
    // A painted dash spanning a closed subpath's seam has a join, not two caps.
    if contour.closed && result.len() > 1 {
        let first = result.first().and_then(|c| c.points.first()).copied();
        let last = result.last().and_then(|c| c.points.last()).copied();
        if first.is_some() && first == last {
            let mut tail = result.pop().unwrap();
            let head = result.remove(0);
            tail.points.extend(head.points.into_iter().skip(1));
            result.insert(0, tail);
        }
    }
    Some(result)
}

fn push_polygon(
    points: Vec<Point>,
    matrix: Affine,
    query: Query,
    stats: &mut QueryStats,
    out: &mut Vec<Vec<Point>>,
) -> Option<()> {
    if !charge(stats, query, points.len()) {
        return None;
    }
    let points = points
        .into_iter()
        .map(|p| transform(matrix, p))
        .collect::<Vec<_>>();
    if !points.iter().copied().all(point_valid) {
        return None;
    }
    out.push(points);
    Some(())
}
fn circle(
    center: Point,
    r: f64,
    matrix: Affine,
    query: Query,
    stats: &mut QueryStats,
    out: &mut Vec<Vec<Point>>,
) -> Option<()> {
    let scale = matrix[0].hypot(matrix[1]).max(matrix[2].hypot(matrix[3])) * 2.0_f64.sqrt();
    let radius = (r * scale).max(EPS);
    let angle = 2.0 * (1.0 - (query.flatness_px / radius).min(1.0)).acos();
    let count = (std::f64::consts::TAU / angle.max(1e-6)).ceil().max(8.0) as usize;
    if count > 8192 {
        stats.limit_reached = true;
        return None;
    }
    let points = (0..count)
        .map(|i| {
            let a = std::f64::consts::TAU * i as f64 / count as f64;
            [center[0] + r * a.cos(), center[1] + r * a.sin()]
        })
        .collect();
    push_polygon(points, matrix, query, stats, out)
}
fn stroke_contour(
    contour: &Contour,
    style: &StrokeStyle,
    matrix: Affine,
    query: Query,
    stats: &mut QueryStats,
    out: &mut Vec<Vec<Point>>,
) -> Option<()> {
    let mut points = contour.points.clone();
    points.dedup_by(|a, b| distance(*a, *b) <= EPS);
    let closed = contour.closed && points.len() > 2;
    if closed && points.first() == points.last() {
        points.pop();
    }
    let half = style.width * 0.5;
    if points.len() < 2 {
        if let Some(p) = points.first().copied() {
            match style.cap {
                LineCap::Round => circle(p, half, matrix, query, stats, out)?,
                LineCap::Square => push_polygon(
                    corners([p[0] - half, p[1] - half, half * 2.0, half * 2.0]).to_vec(),
                    matrix,
                    query,
                    stats,
                    out,
                )?,
                LineCap::Butt => {}
            }
        }
        return Some(());
    }
    let count = if closed {
        points.len()
    } else {
        points.len() - 1
    };
    let mut directions = Vec::with_capacity(count);
    for i in 0..count {
        let a = points[i];
        let b = points[(i + 1) % points.len()];
        let direction = scale(sub(b, a), 1.0 / distance(a, b));
        let normal = [-direction[1] * half, direction[0] * half];
        let start = if !closed && i == 0 && style.cap == LineCap::Square {
            sub(a, scale(direction, half))
        } else {
            a
        };
        let end = if !closed && i == count - 1 && style.cap == LineCap::Square {
            add(b, scale(direction, half))
        } else {
            b
        };
        push_polygon(
            vec![
                add(start, normal),
                add(end, normal),
                sub(end, normal),
                sub(start, normal),
            ],
            matrix,
            query,
            stats,
            out,
        )?;
        directions.push(direction);
    }
    let begin = if closed { 0 } else { 1 };
    let end = if closed {
        points.len()
    } else {
        points.len() - 1
    };
    for i in begin..end {
        let previous = directions[(i + count - 1) % count];
        let next = directions[i % count];
        let turn = cross(previous, next);
        if turn.abs() < EPS {
            continue;
        }
        let at = points[i];
        let side = -turn.signum();
        let n1 = [-previous[1] * half * side, previous[0] * half * side];
        let n2 = [-next[1] * half * side, next[0] * half * side];
        match style.join {
            LineJoin::Round => circle(at, half, matrix, query, stats, out)?,
            LineJoin::Bevel => push_polygon(
                vec![at, add(at, n1), add(at, n2)],
                matrix,
                query,
                stats,
                out,
            )?,
            LineJoin::Miter => {
                let p1 = add(at, n1);
                let p2 = add(at, n2);
                let t = cross(sub(p2, p1), next) / turn;
                let miter = add(p1, scale(previous, t));
                if distance(miter, at) <= half * style.miter_limit + EPS {
                    push_polygon(vec![at, p1, miter, p2], matrix, query, stats, out)?;
                } else {
                    push_polygon(vec![at, p1, p2], matrix, query, stats, out)?;
                }
            }
        }
    }
    if !closed && style.cap == LineCap::Round {
        circle(points[0], half, matrix, query, stats, out)?;
        circle(*points.last().unwrap(), half, matrix, query, stats, out)?;
    }
    Some(())
}

fn clipped_contains(
    p: Point,
    shape: &Prepared,
    clips: &[&Fill],
    stats: &mut QueryStats,
    query: Query,
) -> bool {
    shape.contains(p, stats, query) && clips.iter().all(|clip| clip.contains(p, stats, query))
}

/// A point on a coincident contour may have zero winding on both sides (for
/// example two opposite subpaths). It must not manufacture painted geometry.
fn boundary_has_paint(
    p: Point,
    direction: Point,
    shape: &Prepared,
    clips: &[&Fill],
    stats: &mut QueryStats,
    query: Query,
) -> bool {
    if clipped_contains(p, shape, clips, stats, query) {
        return true;
    }
    let len = length(direction);
    if len <= EPS {
        return false;
    }
    let normal = scale(
        [-direction[1], direction[0]],
        query.flatness_px.max(0.01) * 0.02 / len,
    );
    clipped_contains(add(p, normal), shape, clips, stats, query)
        || clipped_contains(sub(p, normal), shape, clips, stats, query)
}

/// Enumerate portions of each boundary that actually bound the intersection.
/// This handles holes and intersecting non-convex clips without treating their
/// bounding rectangles as visible paint. Restricting edges to a query region
/// before intersection work keeps a close pick local even on long outlines.
fn visible_segments(
    shape: &Prepared,
    clips: &[&Fill],
    limit: Option<Bounds>,
    query: Query,
    stats: &mut QueryStats,
    mut accept: impl FnMut(Point, Point) -> bool,
) -> bool {
    let sources: Vec<_> = std::iter::once((&shape.boundary_edges, &shape.boundary_index))
        .chain(clips.iter().map(|clip| (&clip.edges, &clip.edge_index)))
        .collect();
    for (owner, (edges, index)) in sources.iter().enumerate() {
        let Some(search) = limit.or_else(|| index.bounds()) else {
            continue;
        };
        let mut accepted = false;
        index.query(search, |edge| {
            let (from, to) = edges[edge];
            if !charge(stats, query, 1) {
                return true;
            }
            let (a, b) = if let Some(limit) = limit {
                let Some((lo, hi)) = segment_rect(from, to, limit) else {
                    return false;
                };
                (lerp(from, to, lo), lerp(from, to, hi))
            } else {
                (from, to)
            };
            let mut cuts = vec![0.0, 1.0];
            let edge_bounds = point_bounds([a, b]).unwrap();
            // Partition at all local boundaries, including the source's own
            // intersecting/cancelling contours. Only spatially overlapping
            // edges participate; cached hover never rebuilds whole edge arrays.
            for (cut_owner, (cut_edges, cut_index)) in sources.iter().enumerate() {
                cut_index.query(edge_bounds, |cut_edge| {
                    if cut_owner == owner && cut_edge == edge {
                        return false;
                    }
                    if !charge(stats, query, 1) {
                        return true;
                    }
                    let (c, d) = cut_edges[cut_edge];
                    if let Some(t) = segment_intersection(a, b, c, d) {
                        cuts.push(t);
                    }
                    // Coincident edges have no unique intersection. Their
                    // endpoints still partition changes of visible extent.
                    if cross(sub(b, a), sub(d, c)).abs() <= EPS {
                        let direction = sub(b, a);
                        let denominator = dot(direction, direction);
                        if denominator > EPS * EPS {
                            for p in [c, d] {
                                if distance(p, closest(p, a, b)) <= EPS {
                                    cuts.push(
                                        (dot(sub(p, a), direction) / denominator).clamp(0.0, 1.0),
                                    );
                                }
                            }
                        }
                    }
                    false
                });
                if stats.limit_reached {
                    return true;
                }
            }
            cuts.sort_by(f64::total_cmp);
            cuts.dedup_by(|a, b| (*a - *b).abs() < EPS);
            for interval in cuts.windows(2) {
                let p = lerp(a, b, interval[0]);
                let q = lerp(a, b, interval[1]);
                if boundary_has_paint(lerp(p, q, 0.5), sub(to, from), shape, clips, stats, query)
                    && accept(p, q)
                {
                    accepted = true;
                    return true;
                }
                if stats.limit_reached {
                    return true;
                }
            }
            false
        });
        if accepted {
            return true;
        }
        if stats.limit_reached {
            return false;
        }
    }
    false
}

pub(crate) fn point_hit(
    shape: &Prepared,
    clips: &[&Fill],
    point: Point,
    query: Query,
    stats: &mut QueryStats,
) -> Option<(HitKind, f64)> {
    if clipped_contains(point, shape, clips, stats, query) {
        return Some((
            if shape.fallback || shape.limited {
                HitKind::Fallback
            } else {
                HitKind::Exact
            },
            0.0,
        ));
    }
    if stats.limit_reached {
        return None;
    }
    let tolerance = query.tolerance_px.max(query.flatness_px);
    let limit = [
        point[0] - tolerance,
        point[1] - tolerance,
        tolerance * 2.0,
        tolerance * 2.0,
    ];
    let mut nearest = f64::INFINITY;
    visible_segments(shape, clips, Some(limit), query, stats, |a, b| {
        nearest = nearest.min(distance(point, closest(point, a, b)));
        false
    });
    if stats.limit_reached {
        return None;
    }
    if nearest <= tolerance + EPS {
        Some((
            if shape.fallback || shape.limited {
                HitKind::Fallback
            } else if nearest <= query.flatness_px {
                HitKind::Exact
            } else {
                HitKind::Proximity
            },
            nearest,
        ))
    } else {
        None
    }
}

pub(crate) fn region_hit(
    shape: &Prepared,
    clips: &[&Fill],
    region: Bounds,
    mode: RegionMode,
    query: Query,
    stats: &mut QueryStats,
) -> bool {
    // Quads and stroke pieces are a union of polygons. Without a fill rule or
    // clipping chain, their vertices/edges answer rectangular selection directly;
    // there is no need to reconstruct and sample every visible boundary.
    if shape.fill.is_none() && clips.is_empty() {
        return region_pieces(shape, region, mode, query, stats);
    }
    if mode == RegionMode::Intersect {
        for p in corners(region) {
            if clipped_contains(p, shape, clips, stats, query) {
                return true;
            }
        }
        if stats.limit_reached {
            return false;
        }
        visible_segments(shape, clips, Some(region), query, stats, |_, _| true)
    } else {
        let mut any = false;
        let mut outside = false;
        visible_segments(shape, clips, None, query, stats, |a, b| {
            any = true;
            outside = !contains(region, a) || !contains(region, b);
            outside
        });
        any && !outside && !stats.limit_reached
    }
}

fn polygon_has_area(points: &[Point]) -> bool {
    let Some(origin) = points.first().copied() else {
        return false;
    };
    points
        .windows(2)
        .any(|edge| cross(sub(edge[0], origin), sub(edge[1], origin)).abs() > EPS)
}

fn region_pieces(
    shape: &Prepared,
    region: Bounds,
    mode: RegionMode,
    query: Query,
    stats: &mut QueryStats,
) -> bool {
    if mode == RegionMode::Contain {
        let mut any = false;
        for polygon in &shape.pieces {
            if !charge(stats, query, polygon.len()) {
                return false;
            }
            if polygon_has_area(polygon) {
                any = true;
                if polygon.iter().any(|point| !contains(region, *point)) {
                    return false;
                }
            }
        }
        return any;
    }
    let mut intersects = false;
    shape.piece_index.query(region, |index| {
        let polygon = &shape.pieces[index];
        if !charge(stats, query, polygon.len()) {
            return true;
        }
        if !polygon_has_area(polygon) {
            return false;
        }
        intersects = polygon.iter().any(|point| contains(region, *point))
            || polygon_edges(polygon).any(|(a, b)| segment_rect(a, b, region).is_some())
            || polygon_contains(polygon, [region[0], region[1]], stats, query);
        intersects || stats.limit_reached
    });
    intersects && !stats.limit_reached
}
