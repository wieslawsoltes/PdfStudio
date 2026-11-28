//! Framework-independent geometry shared by pointer, keyboard and touch gestures.

pub type Point = [f64; 2];
pub type Bounds = [f64; 4];
pub type Quad = [Point; 4];

/// A pointer press selects its target before the host echoes a snapshot. That
/// echo must preserve the capture, whereas undo, deletion, locking, hiding or
/// selecting another target must invalidate the original manipulation record.
pub fn selection_keeps_capture<T: PartialEq>(
    target_id: &str,
    original: &T,
    selected_id: Option<&str>,
    current: Option<&T>,
) -> bool {
    selected_id == Some(target_id) && current == Some(original)
}

pub fn valid_crop(points: &Quad) -> bool {
    points
        .iter()
        .flatten()
        .all(|v| v.is_finite() && (0.0..=1.0).contains(v))
        && (0..4).all(|i| {
            let a = points[i];
            let b = points[(i + 1) % 4];
            let c = points[(i + 2) % 4];
            (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]) > 0.0001
                && (b[0] - a[0]).hypot(b[1] - a[1]) > 0.008
        })
}

pub fn bounded_delta(points: &[Point], delta: Point) -> Point {
    let mut min = [1.0_f64; 2];
    let mut max = [0.0_f64; 2];
    for p in points {
        for axis in 0..2 {
            min[axis] = min[axis].min(p[axis]);
            max[axis] = max[axis].max(p[axis]);
        }
    }
    [
        delta[0].clamp(-min[0], 1.0 - max[0]),
        delta[1].clamp(-min[1], 1.0 - max[1]),
    ]
}

pub fn translated_crop(original: Quad, indices: &[usize], delta: Point) -> Quad {
    let selected = indices
        .iter()
        .map(|index| original[*index])
        .collect::<Vec<_>>();
    let delta = bounded_delta(&selected, delta);
    let mut output = original;
    for index in indices {
        output[*index] = [
            original[*index][0] + delta[0],
            original[*index][1] + delta[1],
        ];
    }
    if valid_crop(&output) {
        output
    } else {
        original
    }
}

pub fn point_in_polygon(point: Point, polygon: &[Point]) -> bool {
    if polygon.len() < 3 {
        return false;
    }
    let mut inside = false;
    for i in 0..polygon.len() {
        let a = polygon[i];
        let b = polygon[(i + 1) % polygon.len()];
        if (a[1] > point[1]) != (b[1] > point[1])
            && point[0] < (b[0] - a[0]) * (point[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
    }
    inside
}

pub fn segment_distance(point: Point, a: Point, b: Point) -> f64 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let length = d[0] * d[0] + d[1] * d[1];
    let t = if length <= f64::EPSILON {
        0.0
    } else {
        ((point[0] - a[0]) * d[0] + (point[1] - a[1]) * d[1]) / length
    }
    .clamp(0.0, 1.0);
    (point[0] - a[0] - t * d[0]).hypot(point[1] - a[1] - t * d[1])
}

pub fn contains(bounds: Bounds, p: Point) -> bool {
    p[0] >= bounds[0]
        && p[0] <= bounds[0] + bounds[2]
        && p[1] >= bounds[1]
        && p[1] <= bounds[1] + bounds[3]
}

pub fn move_bounds(bounds: Bounds, delta: Point) -> Bounds {
    let x = (bounds[0] + delta[0]).clamp(0.0, (1.0 - bounds[2]).max(0.0));
    let y = (bounds[1] + delta[1]).clamp(0.0, (1.0 - bounds[3]).max(0.0));
    [x, y, bounds[2], bounds[3]]
}

/// Eight clockwise handles: top-left, top, top-right, right, bottom-right,
/// bottom, bottom-left, left. The opposite edge stays fixed, and crossing a
/// handle never inverts the annotation's coordinates.
pub fn resize_bounds(bounds: Bounds, handle: usize, point: Point) -> Bounds {
    let minimum = 0.002;
    // Appearance bounds include stroke, arrowheads and text that can extend
    // beyond the page even though the annotation's stored points are valid.
    // Normalize every edge, including those this handle will not move, before
    // producing the strictly page-bounded frame required by the model.
    let mut left = bounds[0].clamp(0.0, 1.0 - minimum);
    let mut top = bounds[1].clamp(0.0, 1.0 - minimum);
    let mut right = (bounds[0] + bounds[2]).clamp(left + minimum, 1.0);
    let mut bottom = (bounds[1] + bounds[3]).clamp(top + minimum, 1.0);
    if matches!(handle, 0 | 6 | 7) {
        left = point[0].clamp(0.0, (right - minimum).max(0.0));
    }
    if matches!(handle, 2 | 3 | 4) {
        right = point[0].clamp((left + minimum).min(1.0), 1.0);
    }
    if matches!(handle, 0 | 1 | 2) {
        top = point[1].clamp(0.0, (bottom - minimum).max(0.0));
    }
    if matches!(handle, 4 | 5 | 6) {
        bottom = point[1].clamp((top + minimum).min(1.0), 1.0);
    }
    [
        left,
        top,
        (right - left).max(minimum),
        (bottom - top).max(minimum),
    ]
}

pub fn map_point(point: Point, from: Bounds, to: Bounds) -> Point {
    [
        (to[0] + (point[0] - from[0]) / from[2].max(1e-9) * to[2]).clamp(0.0, 1.0),
        (to[1] + (point[1] - from[1]) / from[3].max(1e-9) * to[3]).clamp(0.0, 1.0),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn own_selection_echo_preserves_capture_but_external_edits_cancel_it() {
        // Geometry, opacity, visibility and lock state are all part of the
        // original model record, not merely the selected annotation identity.
        let original = ([0.2, 0.3, 0.4, 0.5], 0.5, false, false);
        assert!(selection_keeps_capture(
            "rectangle",
            &original,
            Some("rectangle"),
            Some(&original)
        ));
        assert!(!selection_keeps_capture(
            "rectangle",
            &original,
            Some("note"),
            Some(&original)
        ));
        assert!(!selection_keeps_capture(
            "rectangle",
            &original,
            None,
            Some(&original)
        ));
        assert!(!selection_keeps_capture(
            "rectangle",
            &original,
            Some("rectangle"),
            None
        ));
        for changed in [
            ([0.1, 0.3, 0.4, 0.5], 0.5, false, false), // Undo geometry.
            (original.0, 0.2, false, false),           // Change opacity.
            (original.0, 0.5, true, false),            // Hide.
            (original.0, 0.5, false, true),            // Lock.
        ] {
            assert!(!selection_keeps_capture(
                "rectangle",
                &original,
                Some("rectangle"),
                Some(&changed)
            ));
        }
    }
    #[test]
    fn crop_move_preserves_shape_and_stops_at_image_boundary() {
        let q = [[0.1, 0.2], [0.8, 0.1], [0.9, 0.8], [0.2, 0.9]];
        let moved = translated_crop(q, &[0, 1, 2, 3], [0.8, -0.8]);
        assert!(valid_crop(&moved));
        for i in 0..4 {
            assert!((moved[i][0] - q[i][0] - 0.1).abs() < 1e-12);
            assert!((moved[i][1] - q[i][1] + 0.1).abs() < 1e-12);
        }
    }
    #[test]
    fn crop_edges_cannot_cross_or_collapse() {
        let q = [[0.1, 0.1], [0.9, 0.1], [0.9, 0.9], [0.1, 0.9]];
        assert_eq!(translated_crop(q, &[0, 1], [0.0, 0.9]), q);
        assert!(!valid_crop(&[
            [0.0, 0.0],
            [1.0, 1.0],
            [1.0, 0.0],
            [0.0, 1.0]
        ]));
    }
    #[test]
    fn each_resize_handle_keeps_a_positive_bounded_frame() {
        for handle in 0..8 {
            for p in [[-1.0, -1.0], [2.0, 2.0], [0.5, 0.5]] {
                let [x, y, w, h] = resize_bounds([0.2, 0.3, 0.4, 0.5], handle, p);
                assert!(
                    x >= 0.0
                        && y >= 0.0
                        && w > 0.0
                        && h > 0.0
                        && x + w <= 1.0000001
                        && y + h <= 1.0000001
                );
            }
        }
    }
    #[test]
    fn resizing_clips_appearance_overflow_on_untouched_edges() {
        // A rectangle drawn at x=0 has a negative appearance bound because
        // half its stroke lies outside the page. Dragging the opposite edge
        // must still produce a frame accepted by resizeAnnotation.
        assert_eq!(
            resize_bounds([-0.01, 0.19, 0.42, 0.32], 3, [0.6, 0.35]),
            [0.0, 0.19, 0.6, 0.32]
        );
        for frame in [
            [-0.01, 0.19, 0.42, 0.32],
            [0.5, 0.8, 0.51, 0.21],
            [-0.02, -0.03, 1.04, 1.06],
            [0.99, 0.99, 0.2, 0.1],
        ] {
            for handle in 0..8 {
                let [x, y, w, h] = resize_bounds(frame, handle, [0.7, 0.6]);
                assert!(x >= 0.0 && y >= 0.0 && w > 0.0 && h > 0.0);
                assert!(x + w <= 1.0 && y + h <= 1.0);
            }
        }
    }
    #[test]
    fn resize_maps_all_geometry_with_one_affine_transform() {
        let from = [0.2, 0.3, 0.4, 0.5];
        let to = [0.1, 0.2, 0.6, 0.7];
        let p = map_point([0.4, 0.55], from, to);
        assert!((p[0] - 0.4).abs() < 1e-12 && (p[1] - 0.55).abs() < 1e-12);
        assert_eq!(map_point([0.2, 0.3], from, to), [0.1, 0.2]);
    }
    #[test]
    fn hit_testing_uses_segments_and_concave_polygon_interior() {
        assert!((segment_distance([0.5, 0.3], [0.0, 0.0], [1.0, 0.0]) - 0.3).abs() < 1e-12);
        assert!((segment_distance([2.0, 0.0], [0.0, 0.0], [1.0, 0.0]) - 1.0).abs() < 1e-12);
        let concave = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.5, 0.5], [0.0, 1.0]];
        assert!(point_in_polygon([0.5, 0.2], &concave));
        assert!(!point_in_polygon([0.5, 0.9], &concave));
    }
}
