//! Page-normalized object manipulation geometry, independent of the UI backend.
//! Unlike annotations, PDF content can extend beyond the CropBox. Transforming
//! an object must not silently clip or shrink that existing geometry.

pub type Bounds = [f64; 4];
pub type Point = [f64; 2];

pub fn valid(bounds: Bounds) -> bool {
    bounds
        .iter()
        .all(|value| value.is_finite() && value.abs() <= 1_000_000.0)
        && bounds[2] > 1e-9
        && bounds[3] > 1e-9
}

pub fn union(bounds: impl IntoIterator<Item = Bounds>) -> Option<Bounds> {
    let mut result: Option<Bounds> = None;
    for bounds in bounds.into_iter().filter(|bounds| valid(*bounds)) {
        result = Some(match result {
            None => bounds,
            Some(previous) => {
                let left = previous[0].min(bounds[0]);
                let top = previous[1].min(bounds[1]);
                let right = (previous[0] + previous[2]).max(bounds[0] + bounds[2]);
                let bottom = (previous[1] + previous[3]).max(bounds[1] + bounds[3]);
                [left, top, right - left, bottom - top]
            }
        });
    }
    result
}

pub fn moved(bounds: Bounds, delta: Point) -> Bounds {
    let result = [
        bounds[0] + delta[0],
        bounds[1] + delta[1],
        bounds[2],
        bounds[3],
    ];
    if valid(result) {
        result
    } else {
        bounds
    }
}

/// Eight clockwise handles; the opposite edge remains fixed. Shift/locked
/// aspect constrains both dimensions, and edge handles preserve the other
/// axis's center. Crossing a handle never creates a singular affine matrix.
pub fn resized(bounds: Bounds, handle: usize, point: Point, keep_aspect: bool) -> Bounds {
    if !valid(bounds) || !point.iter().all(|value| value.is_finite()) || handle > 7 {
        return bounds;
    }
    let minimum = 1e-5;
    let [x, y, w, h] = bounds;
    let mut left = x;
    let mut top = y;
    let mut right = x + w;
    let mut bottom = y + h;
    if matches!(handle, 0 | 6 | 7) {
        left = point[0].min(right - minimum);
    }
    if matches!(handle, 2 | 3 | 4) {
        right = point[0].max(left + minimum);
    }
    if matches!(handle, 0 | 1 | 2) {
        top = point[1].min(bottom - minimum);
    }
    if matches!(handle, 4 | 5 | 6) {
        bottom = point[1].max(top + minimum);
    }
    if keep_aspect {
        let sx = (right - left) / w;
        let sy = (bottom - top) / h;
        let scale = if matches!(handle, 1 | 5) {
            sy
        } else if matches!(handle, 3 | 7) {
            sx
        } else if (sx - 1.0).abs() >= (sy - 1.0).abs() {
            sx
        } else {
            sy
        };
        let width = (w * scale).max(minimum);
        let height = (h * scale).max(minimum);
        if matches!(handle, 0 | 6 | 7) {
            left = x + w - width;
            right = x + w;
        } else if matches!(handle, 2 | 3 | 4) {
            left = x;
            right = x + width;
        } else {
            left = x + (w - width) / 2.0;
            right = left + width;
        }
        if matches!(handle, 0 | 1 | 2) {
            top = y + h - height;
            bottom = y + h;
        } else if matches!(handle, 4 | 5 | 6) {
            top = y;
            bottom = y + height;
        } else {
            top = y + (h - height) / 2.0;
            bottom = top + height;
        }
    }
    let result = [left, top, right - left, bottom - top];
    if valid(result) {
        result
    } else {
        bounds
    }
}

pub fn mapped(bounds: Bounds, from: Bounds, to: Bounds) -> Bounds {
    if !valid(bounds) || !valid(from) || !valid(to) {
        return bounds;
    }
    [
        to[0] + (bounds[0] - from[0]) / from[2] * to[2],
        to[1] + (bounds[1] - from[1]) / from[3] * to[3],
        bounds[2] / from[2] * to[2],
        bounds[3] / from[3] * to[3],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    fn close(actual: Bounds, expected: Bounds) {
        for (actual, expected) in actual.into_iter().zip(expected) {
            assert!((actual - expected).abs() < 1e-8, "{actual} != {expected}");
        }
    }
    #[test]
    fn union_and_move_preserve_content_outside_visible_page() {
        close(
            union([[-0.2, 0.1, 0.4, 0.2], [0.5, 0.2, 0.7, 0.3]]).unwrap(),
            [-0.2, 0.1, 1.4, 0.4],
        );
        close(
            moved([-0.2, 0.1, 0.4, 0.2], [-0.1, 0.2]),
            [-0.3, 0.3, 0.4, 0.2],
        );
    }
    #[test]
    fn corner_resize_keeps_opposite_corner_and_aspect() {
        close(
            resized([0.1, 0.2, 0.4, 0.2], 4, [0.9, 0.6], true),
            [0.1, 0.2, 0.8, 0.4],
        );
        close(
            resized([0.1, 0.2, 0.4, 0.2], 0, [-0.3, 0.0], true),
            [-0.3, 0.0, 0.8, 0.4],
        );
    }
    #[test]
    fn edge_resize_keeps_center_and_never_mirrors() {
        close(
            resized([0.1, 0.2, 0.4, 0.2], 3, [0.9, 0.3], true),
            [0.1, 0.1, 0.8, 0.4],
        );
        let crossed = resized([0.1, 0.2, 0.4, 0.2], 0, [0.8, 0.8], false);
        assert!(valid(crossed));
        assert!((crossed[0] + crossed[2] - 0.5).abs() < 1e-8);
        assert!((crossed[1] + crossed[3] - 0.4).abs() < 1e-8);
    }
    #[test]
    fn group_mapping_preserves_each_member_relative_geometry() {
        close(
            mapped(
                [0.2, 0.3, 0.1, 0.2],
                [0.1, 0.2, 0.4, 0.4],
                [0.3, 0.1, 0.8, 0.2],
            ),
            [0.5, 0.15, 0.2, 0.1],
        );
    }
    #[test]
    fn invalid_input_never_reaches_a_transform() {
        assert!(union([[f64::NAN, 0.0, 1.0, 1.0]]).is_none());
        assert!(!valid([0.0, 0.0, 0.0, 1.0]));
        close(
            resized([0.0, 0.0, 0.2, 0.3], 4, [f64::INFINITY, 0.2], true),
            [0.0, 0.0, 0.2, 0.3],
        );
    }
}
