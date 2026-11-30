use pdf_studio_selection::*;

fn object(key: usize, bounds: Bounds) -> SnapObject {
    SnapObject {
        key,
        bounds,
        paint_order: key,
    }
}

fn x_query() -> SnapQuery {
    SnapQuery {
        axes: [true, false],
        ..Default::default()
    }
}

#[test]
fn snaps_bounds_edges_and_reports_the_final_guide_span() {
    let index = SnapIndex::new(vec![object(7, [20., 30., 10., 20.])], None);
    let result = index.snap([0., 0., 10., 10.], [8.8, 29.], SnapQuery::default(), |_| {
        true
    });
    assert_eq!(result.delta, [10., 30.]);
    let x = result.x.unwrap();
    assert_eq!(x.coordinate, 20.);
    assert_eq!(x.span, [30., 50.]);
    assert_eq!(x.key, Some(7));
    assert_eq!(x.moving_anchor, SnapAnchor::End);
    assert_eq!(x.target_anchor, SnapAnchor::Start);
    assert_eq!(result.y.unwrap().span, [10., 30.]);
}

#[test]
fn snap_thresholds_are_in_display_pixels_at_every_zoom() {
    let index = SnapIndex::new(vec![object(1, [1., 0., 0.1, 0.1])], None);
    for metric in [[100., 100.], [1000., 2000.], [8000., 4000.]] {
        let query = SnapQuery {
            metric,
            tolerance_px: 2.,
            ..x_query()
        };
        let bounds = [0., 0., 0.01, 0.01];
        let inside = index.snap(
            bounds,
            [1. - bounds[2] - 1.5 / metric[0], 0.],
            query,
            |_| true,
        );
        assert_eq!(inside.x.unwrap().coordinate, 1.);
        assert!((inside.delta[0] - 0.99).abs() < 1e-12);
        let outside = index.snap(
            bounds,
            [1. - bounds[2] - 2.5 / metric[0], 0.],
            query,
            |_| true,
        );
        assert!(outside.x.is_none());
    }
}

#[test]
fn moving_keys_are_filtered_before_snapping() {
    let index = SnapIndex::new(
        vec![
            object(0, [0., 0., 10., 10.]),
            object(1, [20., 0., 10., 10.]),
        ],
        None,
    );
    let result = index.snap([0., 0., 10., 10.], [8.7, 0.], x_query(), |key| key != 0);
    assert_eq!(result.x.unwrap().key, Some(1));
    assert_eq!(result.delta, [10., 0.]);
    let index = SnapIndex::new(vec![object(0, [0., 0., 10., 10.])], None);
    let result = index.snap([0., 0., 10., 10.], [1., 2.], SnapQuery::default(), |_| {
        false
    });
    assert!(result.x.is_none() && result.y.is_none());
    assert_eq!(result.delta, [1., 2.]);
    assert!(!result.stats.limit_reached);
}

#[test]
fn page_centers_and_edges_are_optional_targets() {
    let index = SnapIndex::new(vec![], Some([0., 0., 100., 200.]));
    let result = index.snap([0., 0., 10., 10.], [44., 96.], SnapQuery::default(), |_| {
        false
    });
    assert_eq!(result.delta, [45., 95.]);
    for guide in [result.x.unwrap(), result.y.unwrap()] {
        assert_eq!(guide.key, None);
        assert_eq!(guide.moving_anchor, SnapAnchor::Center);
        assert_eq!(guide.target_anchor, SnapAnchor::Center);
    }
    assert_eq!(result.x.unwrap().coordinate, 50.);
    assert_eq!(result.y.unwrap().coordinate, 100.);
    let edge = index.snap([0., 0., 10., 10.], [88., 0.], x_query(), |_| true);
    assert_eq!(edge.delta[0], 90.);
    assert_eq!(edge.x.unwrap().target_anchor, SnapAnchor::End);
    assert!(SnapIndex::new(vec![], None)
        .snap([0., 0., 10., 10.], [44., 96.], SnapQuery::default(), |_| {
            true
        })
        .x
        .is_none());
}

#[test]
fn disabled_axes_remain_exactly_constrained() {
    let index = SnapIndex::new(vec![object(1, [20., 30., 10., 20.])], None);
    let result = index.snap([0., 0., 10., 10.], [8.8, 29.], x_query(), |_| true);
    assert_eq!(result.delta, [10., 29.]);
    assert!(result.y.is_none());
    let disabled = index.snap(
        [0., 0., 10., 10.],
        [8.8, 29.],
        SnapQuery {
            axes: [false, false],
            ..Default::default()
        },
        |_| true,
    );
    assert_eq!(disabled.delta, [8.8, 29.]);
    assert_eq!(disabled.stats.inspected_anchors, 0);
    assert_eq!(disabled.stats.binary_search_steps, 0);
}

#[test]
fn ranking_prefers_distance_then_matching_anchor_then_front_paint() {
    let index = SnapIndex::new(
        vec![
            object(1, [6., 0., 2., 10.]),
            object(100, [14., 0., 4., 10.]),
        ],
        None,
    );
    let result = index.snap([0., 0., 10., 10.], [5., 0.], x_query(), |_| true);
    assert_eq!(result.x.unwrap().key, Some(1));
    assert_eq!(result.x.unwrap().moving_anchor, SnapAnchor::Start);
    assert_eq!(result.x.unwrap().target_anchor, SnapAnchor::Start);
    let index = SnapIndex::new(
        vec![
            object(1, [6., 0., 2., 10.]),
            object(100, [15.25, 0., 4., 10.]),
        ],
        None,
    );
    let result = index.snap([0., 0., 10., 10.], [5., 0.], x_query(), |_| true);
    assert_eq!(result.x.unwrap().key, Some(100));
    assert!((result.delta[0] - 5.25).abs() < 1e-12);
    for delta in [-2., 2.] {
        let index = SnapIndex::new(
            vec![
                object(1, [0., 0., 10., 10.]),
                object(100, [0., 0., 10., 10.]),
            ],
            None,
        );
        let result = index.snap([0., 0., 10., 10.], [delta, 0.], x_query(), |_| true);
        assert_eq!(result.x.unwrap().key, Some(100));
        assert_eq!(result.delta[0], 0.);
    }
}

#[test]
fn deterministic_limits_handle_dense_filtered_stacks() {
    let index = SnapIndex::new(
        (0..10_000)
            .map(|key| object(key, [0., 0., 10., 10.]))
            .collect(),
        None,
    );
    let result = index.snap(
        [0., 0., 10., 10.],
        [2., 0.],
        SnapQuery {
            max_candidates: 16,
            ..x_query()
        },
        |_| false,
    );
    assert!(result.stats.limit_reached);
    assert_eq!(result.stats.inspected_anchors, 16);
    assert_eq!(result.delta, [2., 0.]);
    assert!(result.x.is_none());
    let result = index.snap(
        [0., 0., 10., 10.],
        [2., 0.],
        SnapQuery {
            max_candidates: 1,
            ..x_query()
        },
        |_| true,
    );
    assert_eq!(result.x.unwrap().key, Some(9999));
    assert_eq!(result.stats.inspected_anchors, 1);
    assert!(!result.stats.limit_reached);
}

#[test]
fn dense_scene_queries_use_binary_search_and_bounded_candidates() {
    let index = SnapIndex::new(
        (0..100_000)
            .map(|key| object(key, [key as f64 * 100., key as f64 * 100., 10., 10.]))
            .collect(),
        None,
    );
    let result = index.snap(
        [0., 0., 10., 10.],
        [5_000_001., 5_000_002.],
        SnapQuery::default(),
        |_| true,
    );
    assert_eq!(result.delta, [5_000_000., 5_000_000.]);
    assert_eq!(result.x.unwrap().key, Some(50_000));
    assert_eq!(result.y.unwrap().key, Some(50_000));
    assert_eq!(result.stats.inspected_anchors, 2);
    assert!(result.stats.binary_search_steps < 650, "{:?}", result.stats);
}

#[test]
fn invalid_input_and_duplicate_keys_do_not_introduce_guides() {
    let index = SnapIndex::new(
        vec![
            object(1, [0., 0., 10., 10.]),
            object(1, [20., 0., 10., 10.]),
            object(2, [f64::NAN, 0., 10., 10.]),
        ],
        None,
    );
    assert_eq!(index.len(), 1);
    assert_eq!(index.invalid_objects(), 2);
    for metric in [[0., 1.], [f64::NAN, 1.], [1., f64::INFINITY]] {
        let result = index.snap(
            [0., 0., 10., 10.],
            [1., 2.],
            SnapQuery {
                metric,
                ..Default::default()
            },
            |_| true,
        );
        assert_eq!(result.delta, [1., 2.]);
        assert!(result.x.is_none() && result.y.is_none());
    }
}

#[test]
fn a_target_exactly_at_the_threshold_is_included() {
    let index = SnapIndex::new(vec![object(1, [20., 0., 10., 10.])], None);
    let result = index.snap(
        [0., 0., 10., 10.],
        [5., 0.],
        SnapQuery {
            tolerance_px: 5.,
            ..x_query()
        },
        |_| true,
    );
    assert_eq!(result.delta[0], 10.);
    assert!(result.x.is_some());
    let result = index.snap(
        [0., 0., 10., 10.],
        [4.999, 0.],
        SnapQuery {
            tolerance_px: 5.,
            ..x_query()
        },
        |_| true,
    );
    assert_eq!(result.delta[0], 4.999);
    assert!(result.x.is_none());
}

#[test]
fn page_anchors_can_be_toggled_without_rebuilding_the_index() {
    let index = SnapIndex::new(
        vec![object(1, [6., 30., 2., 10.])],
        Some([0., 0., 10., 10.]),
    );
    let bounds = [0., 0., 2., 2.];
    let enabled = index.snap(bounds, [4., 0.], x_query(), |_| true);
    assert_eq!(enabled.x.unwrap().key, None);
    assert_eq!(enabled.x.unwrap().target_anchor, SnapAnchor::Center);
    let disabled = index.snap(
        bounds,
        [4., 0.],
        SnapQuery {
            include_page: false,
            ..x_query()
        },
        |_| true,
    );
    assert_eq!(disabled.x.unwrap().key, Some(1));
}
