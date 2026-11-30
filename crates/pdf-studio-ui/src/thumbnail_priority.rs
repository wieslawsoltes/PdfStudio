//! Pure viewport ordering for a bounded native thumbnail request.

/// Visible rows precede recycled offscreen rows; distance to the viewport
/// centre breaks ties without giving document UUIDs any spatial meaning.
pub(crate) fn thumbnail_priority(top: f64, row_height: f64, viewport_height: f64) -> (bool, f64) {
    let visible = top < viewport_height && top + row_height > 0.0;
    (
        !visible,
        (top + row_height / 2.0 - viewport_height / 2.0).abs(),
    )
}

#[cfg(test)]
mod tests {
    use super::thumbnail_priority;

    #[test]
    fn visible_rows_precede_recycling_cache_in_tall_viewports() {
        // Twenty visible rows and half a viewport cached on either side.
        // Thirty-two requests must include all visible rows, regardless of IDs.
        let mut rows: Vec<_> = (-10..30)
            .map(|index| {
                (
                    thumbnail_priority(index as f64 * 100.0, 100.0, 2000.0),
                    index,
                )
            })
            .collect();
        rows.sort_by(|a, b| a.0 .0.cmp(&b.0 .0).then_with(|| a.0 .1.total_cmp(&b.0 .1)));
        rows.truncate(32);
        for visible in 0..20 {
            assert!(rows.iter().any(|(_, index)| *index == visible));
        }
    }

    #[test]
    fn partially_visible_rows_outrank_offscreen_rows() {
        assert!(!thumbnail_priority(-50.0, 100.0, 500.0).0);
        assert!(!thumbnail_priority(450.0, 100.0, 500.0).0);
        assert!(thumbnail_priority(-100.0, 100.0, 500.0).0);
        assert!(thumbnail_priority(500.0, 100.0, 500.0).0);
    }
}
