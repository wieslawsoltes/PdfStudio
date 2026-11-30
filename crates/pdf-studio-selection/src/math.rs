use crate::{Affine, Bounds, Point};

pub(crate) const EPS: f64 = 1e-10;
pub(crate) fn point_valid(p: Point) -> bool {
    p.iter().all(|v| v.is_finite() && v.abs() <= 1e12)
}
pub(crate) fn bounds_valid(b: Bounds) -> bool {
    b.iter().all(|v| v.is_finite() && v.abs() <= 1e12) && b[2] >= 0.0 && b[3] >= 0.0
}
pub(crate) fn affine_valid(m: Affine) -> bool {
    m.iter().all(|v| v.is_finite() && v.abs() <= 1e12)
}
pub(crate) fn transform(m: Affine, p: Point) -> Point {
    [
        m[0] * p[0] + m[2] * p[1] + m[4],
        m[1] * p[0] + m[3] * p[1] + m[5],
    ]
}
pub(crate) fn metric_transform(m: Affine, metric: Point) -> Affine {
    [
        m[0] * metric[0],
        m[1] * metric[1],
        m[2] * metric[0],
        m[3] * metric[1],
        m[4] * metric[0],
        m[5] * metric[1],
    ]
}
pub(crate) fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}
pub(crate) fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}
pub(crate) fn scale(a: Point, s: f64) -> Point {
    [a[0] * s, a[1] * s]
}
pub(crate) fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
pub(crate) fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
pub(crate) fn length(a: Point) -> f64 {
    a[0].hypot(a[1])
}
pub(crate) fn lerp(a: Point, b: Point, t: f64) -> Point {
    add(a, scale(sub(b, a), t))
}
pub(crate) fn distance(a: Point, b: Point) -> f64 {
    length(sub(a, b))
}
pub(crate) fn closest(p: Point, a: Point, b: Point) -> Point {
    let d = sub(b, a);
    let d2 = dot(d, d);
    if d2 <= EPS * EPS {
        a
    } else {
        lerp(a, b, (dot(sub(p, a), d) / d2).clamp(0.0, 1.0))
    }
}
pub(crate) fn point_bounds(points: impl IntoIterator<Item = Point>) -> Option<Bounds> {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    let mut any = false;
    for p in points {
        if !point_valid(p) {
            return None;
        }
        any = true;
        for i in 0..2 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    any.then_some([lo[0], lo[1], hi[0] - lo[0], hi[1] - lo[1]])
}
pub(crate) fn union(a: Bounds, b: Bounds) -> Bounds {
    let x = a[0].min(b[0]);
    let y = a[1].min(b[1]);
    [
        x,
        y,
        (a[0] + a[2]).max(b[0] + b[2]) - x,
        (a[1] + a[3]).max(b[1] + b[3]) - y,
    ]
}
pub(crate) fn intersection(a: Bounds, b: Bounds) -> Option<Bounds> {
    let x = a[0].max(b[0]);
    let y = a[1].max(b[1]);
    let r = (a[0] + a[2]).min(b[0] + b[2]);
    let d = (a[1] + a[3]).min(b[1] + b[3]);
    (r >= x && d >= y).then_some([x, y, r - x, d - y])
}
pub(crate) fn overlaps(a: Bounds, b: Bounds) -> bool {
    // Bounds are stored as origin + extent. Reconstructing an endpoint, or a
    // ray extent as (right - origin), can round inward by an ulp. A strict BVH
    // overlap would then omit the only winding-crossing edge of a filled path.
    // Expand only this spatial predicate: actual paint/winding tests retain
    // their own semantics, so a conservative candidate cannot become a hit.
    (0..2).all(|axis| {
        let ar = a[axis] + a[axis + 2];
        let br = b[axis] + b[axis + 2];
        let magnitude = a[axis].abs().max(b[axis].abs()).max(ar.abs()).max(br.abs());
        let roundoff = EPS.max(8.0 * f64::EPSILON * magnitude);
        a[axis] <= br + roundoff && b[axis] <= ar + roundoff
    })
}
pub(crate) fn contains(b: Bounds, p: Point) -> bool {
    p[0] >= b[0] - EPS
        && p[0] <= b[0] + b[2] + EPS
        && p[1] >= b[1] - EPS
        && p[1] <= b[1] + b[3] + EPS
}
pub(crate) fn inflate(b: Bounds, x: f64, y: f64) -> Bounds {
    [b[0] - x, b[1] - y, b[2] + 2.0 * x, b[3] + 2.0 * y]
}
pub(crate) fn corners(b: Bounds) -> [Point; 4] {
    [
        [b[0], b[1]],
        [b[0] + b[2], b[1]],
        [b[0] + b[2], b[1] + b[3]],
        [b[0], b[1] + b[3]],
    ]
}
pub(crate) fn segment_intersection(a: Point, b: Point, c: Point, d: Point) -> Option<f64> {
    let r = sub(b, a);
    let s = sub(d, c);
    let den = cross(r, s);
    if den.abs() <= EPS {
        return None;
    }
    let delta = sub(c, a);
    let t = cross(delta, s) / den;
    let u = cross(delta, r) / den;
    (t >= -EPS && t <= 1.0 + EPS && u >= -EPS && u <= 1.0 + EPS).then_some(t.clamp(0.0, 1.0))
}
/// Liang–Barsky interval, including degenerate segments and rectangle edges.
pub(crate) fn segment_rect(a: Point, b: Point, r: Bounds) -> Option<(f64, f64)> {
    let d = sub(b, a);
    let mut lo: f64 = 0.0;
    let mut hi: f64 = 1.0;
    for (p, q) in [
        (-d[0], a[0] - r[0]),
        (d[0], r[0] + r[2] - a[0]),
        (-d[1], a[1] - r[1]),
        (d[1], r[1] + r[3] - a[1]),
    ] {
        if p.abs() <= EPS {
            if q < 0.0 {
                return None;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                lo = lo.max(t);
            } else {
                hi = hi.min(t);
            }
            if lo > hi + EPS {
                return None;
            }
        }
    }
    Some((lo.clamp(0.0, 1.0), hi.clamp(0.0, 1.0)))
}
