use pdf_studio_selection::*;
use std::sync::Arc;

fn query() -> Query {
    Query {
        tolerance_px: 0.0,
        flatness_px: 0.02,
        ..Default::default()
    }
}
fn rect(x: f64, y: f64, w: f64, h: f64) -> [Point; 4] {
    [[x, y], [x + w, y], [x + w, y + h], [x, y + h]]
}
fn rectangle(x: f64, y: f64, w: f64, h: f64) -> Vec<Segment> {
    let q = rect(x, y, w, h);
    vec![
        Segment::Move(q[0]),
        Segment::Line(q[1]),
        Segment::Line(q[2]),
        Segment::Line(q[3]),
        Segment::Close,
    ]
}
fn path(segments: Vec<Segment>, fill: Option<FillRule>, stroke: Option<StrokeStyle>) -> Shape {
    Shape::Path(Path {
        segments,
        fill,
        stroke,
        ..Default::default()
    })
}
fn index(shape: Shape) -> HitIndex {
    HitIndex::new(vec![Object::new(1, shape)], vec![])
}
fn hit(index: &HitIndex, p: Point) -> bool {
    !index.query_point(p, query()).hits.is_empty()
}
fn stroke(width: f64) -> StrokeStyle {
    StrokeStyle {
        width,
        ..Default::default()
    }
}

#[test]
fn oriented_quads_reject_empty_aabb_corners_and_text_gaps() {
    let diamond = index(Shape::Quad([[0., 5.], [5., 0.], [10., 5.], [5., 10.]]));
    assert!(hit(&diamond, [5., 5.]));
    assert!(!hit(&diamond, [0.5, 0.5]));
    let glyphs = index(Shape::Quads(vec![
        rect(0., 0., 3., 5.),
        rect(8., 0., 3., 5.),
    ]));
    assert!(hit(&glyphs, [1., 2.]));
    assert!(!hit(&glyphs, [5., 2.]));
}

#[test]
fn unpainted_path_interiors_do_not_steal_clicks() {
    let outline = index(path(rectangle(0., 0., 10., 10.), None, Some(stroke(1.))));
    assert!(hit(&outline, [0., 5.]));
    assert!(!hit(&outline, [5., 5.]));
    let open_fill = index(path(
        vec![
            Segment::Move([0., 0.]),
            Segment::Line([10., 0.]),
            Segment::Line([5., 10.]),
        ],
        Some(FillRule::NonZero),
        None,
    ));
    assert!(hit(&open_fill, [5., 3.]));
    assert!(!hit(&open_fill, [1., 8.]));
}

#[test]
fn winding_and_even_odd_holes_are_distinct() {
    let mut same = rectangle(0., 0., 20., 20.);
    same.extend(rectangle(5., 5., 10., 10.));
    let nonzero = index(path(same.clone(), Some(FillRule::NonZero), None));
    let evenodd = index(path(same, Some(FillRule::EvenOdd), None));
    assert!(hit(&nonzero, [10., 10.]));
    assert!(!hit(&evenodd, [10., 10.]));
    let mut opposite = rectangle(0., 0., 20., 20.);
    opposite.extend([
        Segment::Move([5., 5.]),
        Segment::Line([5., 15.]),
        Segment::Line([15., 15.]),
        Segment::Line([15., 5.]),
        Segment::Close,
    ]);
    let nonzero = index(path(opposite, Some(FillRule::NonZero), None));
    assert!(!hit(&nonzero, [10., 10.]));
    assert!(hit(&nonzero, [2., 10.]));
}

#[test]
fn cancelled_winding_has_no_ghost_edge_hits() {
    let mut segments = rectangle(0., 0., 10., 10.);
    segments.extend([
        Segment::Move([0., 0.]),
        Segment::Line([0., 10.]),
        Segment::Line([10., 10.]),
        Segment::Line([10., 0.]),
        Segment::Close,
    ]);
    let scene = index(path(segments, Some(FillRule::NonZero), None));
    assert!(!hit(&scene, [5., 5.]));
    assert!(!hit(&scene, [0., 5.]));
    assert!(scene
        .query_region([-1., -1., 12., 12.], RegionMode::Intersect, query())
        .hits
        .is_empty());
}

#[test]
fn cubic_flattening_rejects_control_hulls_and_preserves_collinear_reversals() {
    let curve = index(path(
        vec![
            Segment::Move([0., 0.]),
            Segment::Cubic {
                control1: [0., 100.],
                control2: [100., 100.],
                to: [100., 0.],
            },
        ],
        None,
        Some(stroke(1.)),
    ));
    assert!(hit(&curve, [50., 75.]));
    assert!(!hit(&curve, [50., 95.]));
    let cusp = index(path(
        vec![
            Segment::Move([0., 0.]),
            Segment::Cubic {
                control1: [100., 0.],
                control2: [-100., 0.],
                to: [1., 0.],
            },
        ],
        None,
        Some(stroke(1.)),
    ));
    assert!(hit(&cusp, [25., 0.]));
    assert!(hit(&cusp, [-25., 0.]));
    assert!(!hit(&cusp, [60., 0.]));
}

#[test]
fn nonuniform_affine_strokes_use_the_transformed_outline() {
    let scene = index(Shape::Path(Path {
        segments: vec![Segment::Move([0., 0.]), Segment::Line([10., 0.])],
        transform: [3., 0., 1., 1., 20., 20.],
        stroke: Some(stroke(2.)),
        fill: None,
    }));
    assert!(hit(&scene, [34., 20.9]));
    assert!(!hit(&scene, [34., 21.2]));
    assert!(hit(&scene, [19.2, 19.1]));
}

#[test]
fn cap_shapes_are_distinct_and_do_not_extend_butt_strokes() {
    let line = vec![Segment::Move([0., 0.]), Segment::Line([10., 0.])];
    let butt = index(path(line.clone(), None, Some(stroke(2.))));
    let round = index(path(
        line.clone(),
        None,
        Some(StrokeStyle {
            cap: LineCap::Round,
            ..stroke(2.)
        }),
    ));
    let square = index(path(
        line,
        None,
        Some(StrokeStyle {
            cap: LineCap::Square,
            ..stroke(2.)
        }),
    ));
    assert!(!hit(&butt, [-0.8, 0.]));
    assert!(hit(&round, [-0.8, 0.]));
    assert!(!hit(&round, [-0.8, 0.8]));
    assert!(hit(&square, [-0.8, 0.8]));
}

#[test]
fn joins_and_miter_limit_change_the_painted_extent() {
    let line = vec![
        Segment::Move([0., 10.]),
        Segment::Line([0., 0.]),
        Segment::Line([10., 0.]),
    ];
    let miter = index(path(line.clone(), None, Some(stroke(4.))));
    let bevel = index(path(
        line.clone(),
        None,
        Some(StrokeStyle {
            join: LineJoin::Bevel,
            ..stroke(4.)
        }),
    ));
    let round = index(path(
        line.clone(),
        None,
        Some(StrokeStyle {
            join: LineJoin::Round,
            ..stroke(4.)
        }),
    ));
    let limited = index(path(
        line,
        None,
        Some(StrokeStyle {
            miter_limit: 1.,
            ..stroke(4.)
        }),
    ));
    assert!(hit(&miter, [-1.8, -1.8]));
    assert!(!hit(&bevel, [-1.8, -1.8]));
    assert!(!hit(&round, [-1.8, -1.8]));
    assert!(hit(&round, [-1.3, -1.3]));
    assert!(!hit(&limited, [-1.8, -1.8]));
}

#[test]
fn broadphase_covers_acute_miters_beyond_the_original_path_aabb() {
    let scene = index(path(
        vec![
            Segment::Move([-10., 1.]),
            Segment::Line([0., 0.]),
            Segment::Line([-10., -1.]),
        ],
        None,
        Some(StrokeStyle {
            miter_limit: 12.,
            ..stroke(2.)
        }),
    ));
    assert!(scene.bounds(1).unwrap()[0] + scene.bounds(1).unwrap()[2] > 9.);
    assert!(hit(&scene, [9., 0.]));
}

#[test]
fn dash_gaps_phases_and_odd_patterns_follow_user_space_lengths() {
    let line = vec![Segment::Move([0., 0.]), Segment::Line([30., 0.])];
    let dashed = index(path(
        line.clone(),
        None,
        Some(StrokeStyle {
            dash: vec![3., 2.],
            ..stroke(1.)
        }),
    ));
    assert!(hit(&dashed, [1., 0.]));
    assert!(!hit(&dashed, [4., 0.]));
    assert!(hit(&dashed, [6., 0.]));
    let phase = index(path(
        line.clone(),
        None,
        Some(StrokeStyle {
            dash: vec![3., 2.],
            dash_offset: 1.,
            ..stroke(1.)
        }),
    ));
    assert!(hit(&phase, [1., 0.]));
    assert!(!hit(&phase, [3., 0.]));
    assert!(hit(&phase, [5., 0.]));
    let odd = index(path(
        line,
        None,
        Some(StrokeStyle {
            dash: vec![2., 1., 3.],
            ..stroke(1.)
        }),
    ));
    assert!(!hit(&odd, [7., 0.]));
    assert!(hit(&odd, [8.5, 0.]));
    assert!(!hit(&odd, [10., 0.]));
}

#[test]
fn round_zero_length_dashes_form_dots_including_the_start() {
    let scene = index(path(
        vec![Segment::Move([0., 0.]), Segment::Line([12., 0.])],
        None,
        Some(StrokeStyle {
            dash: vec![0., 5.],
            cap: LineCap::Round,
            ..stroke(1.)
        }),
    ));
    assert!(hit(&scene, [0., 0.]));
    assert!(hit(&scene, [5., 0.]));
    assert!(!hit(&scene, [2., 0.]));
}

#[test]
fn closing_then_continuing_a_path_does_not_close_the_new_tail() {
    let scene = index(path(
        vec![
            Segment::Move([0., 0.]),
            Segment::Line([10., 0.]),
            Segment::Line([10., 10.]),
            Segment::Close,
            Segment::Line([-10., 10.]),
        ],
        None,
        Some(stroke(1.)),
    ));
    assert!(hit(&scene, [-5., 5.]));
    assert!(!hit(&scene, [-10., 5.]));
}

#[test]
fn hairlines_and_tolerance_are_constant_in_display_pixels() {
    let scene = index(path(
        vec![Segment::Move([0., 0.]), Segment::Line([1., 0.])],
        None,
        Some(stroke(0.)),
    ));
    for metric in [[100., 100.], [1000., 2000.]] {
        let q = Query {
            metric,
            tolerance_px: 2.,
            ..query()
        };
        assert_eq!(
            scene.query_point([0.5, 0.4 / metric[1]], q).hits[0].kind,
            HitKind::Exact
        );
        assert_eq!(
            scene.query_point([0.5, 2. / metric[1]], q).hits[0].kind,
            HitKind::Proximity
        );
        assert!(scene.query_point([0.5, 3. / metric[1]], q).hits.is_empty());
    }
}

#[test]
fn exact_clip_holes_and_concave_boundaries_are_respected() {
    let mut hole = rectangle(0., 0., 20., 20.);
    hole.extend(rectangle(5., 5., 10., 10.));
    let clip = Clip {
        segments: hole,
        rule: FillRule::EvenOdd,
        ..Default::default()
    };
    let mut object = Object::new(1, Shape::Quad(rect(-10., -10., 40., 40.)));
    object.clip_ids = Arc::from([0]);
    let scene = HitIndex::new(vec![object], vec![clip]);
    assert!(hit(&scene, [2., 10.]));
    assert!(!hit(&scene, [10., 10.]));
    assert_eq!(
        scene
            .query_point(
                [5.5, 10.],
                Query {
                    tolerance_px: 1.,
                    ..query()
                }
            )
            .hits[0]
            .kind,
        HitKind::Proximity
    );
    assert!(scene
        .query_region([8., 8., 4., 4.], RegionMode::Intersect, query())
        .hits
        .is_empty());
    let l = Clip {
        segments: vec![
            Segment::Move([0., 0.]),
            Segment::Line([10., 0.]),
            Segment::Line([10., 3.]),
            Segment::Line([3., 3.]),
            Segment::Line([3., 10.]),
            Segment::Line([0., 10.]),
            Segment::Close,
        ],
        ..Default::default()
    };
    let mut object = Object::new(1, Shape::Quad(rect(0., 0., 10., 10.)));
    object.clip_ids = Arc::from([0]);
    let scene = HitIndex::new(vec![object], vec![l]);
    assert!(hit(&scene, [1., 8.]));
    assert!(!hit(&scene, [8., 8.]));
}

#[test]
fn multiple_clips_intersect_their_shapes_instead_of_their_bounds() {
    let a = Clip {
        segments: vec![
            Segment::Move([0., 0.]),
            Segment::Line([10., 0.]),
            Segment::Line([0., 10.]),
            Segment::Close,
        ],
        ..Default::default()
    };
    let b = Clip {
        segments: vec![
            Segment::Move([10., 10.]),
            Segment::Line([10., 2.]),
            Segment::Line([2., 10.]),
            Segment::Close,
        ],
        ..Default::default()
    };
    let mut object = Object::new(1, Shape::Quad(rect(0., 0., 10., 10.)));
    object.clip_ids = Arc::from([0, 1]);
    let scene = HitIndex::new(vec![object], vec![a, b]);
    assert!(!hit(&scene, [5., 5.]));
    assert!(scene
        .query_region([0., 0., 10., 10.], RegionMode::Intersect, query())
        .hits
        .is_empty());
    assert!(scene
        .query_region([0., 0., 10., 10.], RegionMode::Contain, query())
        .hits
        .is_empty());
}

#[test]
fn region_selection_uses_paint_and_visible_clip_extent() {
    let scene = index(Shape::Quad([[0., 5.], [5., 0.], [10., 5.], [5., 10.]]));
    assert!(scene
        .query_region([0., 0., 2., 2.], RegionMode::Intersect, query())
        .hits
        .is_empty());
    assert!(!scene
        .query_region([4., 4., 2., 2.], RegionMode::Intersect, query())
        .hits
        .is_empty());
    assert!(scene
        .query_region([4., 4., 2., 2.], RegionMode::Contain, query())
        .hits
        .is_empty());
    assert!(!scene
        .query_region([-1., -1., 12., 12.], RegionMode::Contain, query())
        .hits
        .is_empty());
    let mut object = Object::new(1, Shape::Quad(rect(-100., -100., 200., 200.)));
    object.clip_ids = Arc::from([0]);
    let clipped = HitIndex::new(
        vec![object],
        vec![Clip {
            segments: rectangle(1., 1., 3., 3.),
            ..Default::default()
        }],
    );
    assert_eq!(
        clipped
            .query_region([0., 0., 5., 5.], RegionMode::Contain, query())
            .hits
            .len(),
        1
    );
}

#[test]
fn visible_boundary_can_be_picked_from_outside_a_clip() {
    let mut object = Object::new(1, Shape::Quad(rect(-10., -10., 40., 40.)));
    object.clip_ids = Arc::from([0]);
    let scene = HitIndex::new(
        vec![object],
        vec![Clip {
            segments: rectangle(0., 0., 10., 10.),
            ..Default::default()
        }],
    );
    let result = scene.query_point(
        [-1., 5.],
        Query {
            tolerance_px: 2.,
            ..query()
        },
    );
    assert_eq!(result.hits.len(), 1);
    assert!((result.hits[0].distance_px - 1.).abs() < 1e-8);
}

#[test]
fn useful_approximate_geometry_retains_paint_order_above_backgrounds() {
    let mut exact = Object::new(1, Shape::Quad(rect(0., 0., 10., 10.)));
    exact.paint_order = 0;
    let mut near = Object::new(2, Shape::Quad(rect(10.5, 0., 10., 10.)));
    near.paint_order = 100;
    let mut approximate = Object::new(3, Shape::Quad(rect(0., 0., 10., 10.)));
    approximate.approximate = true;
    approximate.paint_order = 200;
    let scene = HitIndex::new(vec![exact, near, approximate], vec![]);
    let result = scene.query_point(
        [9., 5.],
        Query {
            tolerance_px: 3.,
            ..query()
        },
    );
    assert_eq!(
        result.hits.iter().map(|h| h.key).collect::<Vec<_>>(),
        [3, 1, 2]
    );
    assert!(result.hits[0].approximate);
    assert_eq!(result.hits[0].kind, HitKind::Exact);
}

#[test]
fn paint_order_is_deterministic_for_exact_overlaps() {
    let mut a = Object::new(1, Shape::Quad(rect(0., 0., 10., 10.)));
    a.paint_order = 7;
    let mut b = Object::new(2, Shape::Quad(rect(0., 0., 10., 10.)));
    b.paint_order = 8;
    let scene = HitIndex::new(vec![b, a], vec![]);
    assert_eq!(
        scene
            .query_point([5., 5.], query())
            .hits
            .iter()
            .map(|h| h.key)
            .collect::<Vec<_>>(),
        [2, 1]
    );
}

#[test]
fn filtering_precedes_narrow_phase_and_truncation() {
    let scene = HitIndex::new(
        (0..200)
            .map(|i| Object::new(i, Shape::Quad(rect(0., 0., 10., 10.))))
            .collect(),
        vec![],
    );
    let result = scene.query_point_filtered(
        [5., 5.],
        Query {
            max_results: 1,
            ..query()
        },
        |key| key == 0,
    );
    assert_eq!(result.hits[0].key, 0);
    assert_eq!(result.stats.tested_objects, 1);
    let region = scene.query_region_filtered(
        [0., 0., 10., 10.],
        RegionMode::Contain,
        Query {
            max_results: 1,
            ..query()
        },
        |key| key == 0,
    );
    assert_eq!(region.hits[0].key, 0);
    assert_eq!(region.stats.tested_objects, 1);
}

#[test]
fn dense_scene_point_queries_visit_only_spatial_candidates() {
    let scene = HitIndex::new(
        (0..20_000)
            .map(|i| {
                Object::new(
                    i,
                    Shape::Quad(rect((i % 100) as f64 * 20., (i / 100) as f64 * 20., 8., 8.)),
                )
            })
            .collect(),
        vec![],
    );
    let result = scene.query_point(
        [1004., 2004.],
        Query {
            tolerance_px: 3.,
            ..query()
        },
    );
    assert_eq!(result.hits.len(), 1);
    assert_eq!(result.hits[0].key, 10_050);
    assert!(result.stats.tested_objects <= 4, "{:?}", result.stats);
    assert!(result.stats.visited_nodes < 100, "{:?}", result.stats);
}

#[test]
fn cached_shapes_and_clips_are_reused_but_rebound_on_zoom_or_scene_change() {
    let mut object = Object::new(1, Shape::Quad(rect(0., 0., 10., 10.)));
    object.clip_ids = Arc::from([0]);
    let scene = HitIndex::new(
        vec![object],
        vec![Clip {
            segments: rectangle(2., 2., 10., 10.),
            ..Default::default()
        }],
    );
    let mut cache = QueryCache::default();
    let first = scene.query_point_cached([5., 5.], query(), &mut cache, |_| true);
    assert_eq!(first.stats.prepared_shapes, 1);
    assert_eq!(first.stats.prepared_clips, 1);
    let second = scene.query_point_cached([6., 5.], query(), &mut cache, |_| true);
    assert_eq!(second.stats.prepared_shapes, 0);
    assert_eq!(second.stats.prepared_clips, 0);
    assert_eq!(second.stats.cache_hits, 2);
    let zoom = scene.query_point_cached(
        [5., 5.],
        Query {
            metric: [2., 2.],
            ..query()
        },
        &mut cache,
        |_| true,
    );
    assert_eq!(zoom.stats.prepared_shapes, 1);
    let changed = index(Shape::Quad(rect(0., 0., 10., 10.)));
    let rebound = changed.query_point_cached([5., 5.], query(), &mut cache, |_| true);
    assert_eq!(rebound.stats.prepared_shapes, 1);
    assert_eq!(rebound.stats.prepared_clips, 0);
}

#[test]
fn cache_capacity_is_bounded_and_does_not_change_results() {
    let scene = HitIndex::new(
        (0..10)
            .map(|i| Object::new(i, Shape::Quad(rect(i as f64 * 20., 0., 10., 10.))))
            .collect(),
        vec![],
    );
    let mut cache = QueryCache::with_limits(2, 8);
    for i in 0..10 {
        let result =
            scene.query_point_cached([i as f64 * 20. + 5., 5.], query(), &mut cache, |_| true);
        assert_eq!(result.hits[0].key, i);
        assert!(cache.len() <= 2);
        assert!(cache.vertex_count() <= 8);
    }
}

#[test]
fn exhausted_work_is_reported_as_a_conservative_fallback() {
    let scene = index(path(
        vec![
            Segment::Move([0., 0.]),
            Segment::Cubic {
                control1: [0., 100.],
                control2: [100., 100.],
                to: [100., 0.],
            },
        ],
        None,
        Some(stroke(1.)),
    ));
    let result = scene.query_point(
        [50., 75.],
        Query {
            max_segments: 5,
            ..query()
        },
    );
    assert!(result.stats.limit_reached);
    assert_eq!(result.hits.len(), 1);
    assert_eq!(result.hits[0].kind, HitKind::Fallback);
    assert!(result.hits[0].approximate);
    assert!(result.stats.tested_segments <= 5);
}

#[test]
fn malformed_geometry_and_unknown_clips_never_produce_a_target() {
    let mut wrong = Object::new(1, Shape::Quad(rect(0., 0., 10., 10.)));
    wrong.clip_ids = Arc::from([999]);
    let nan = Object::new(2, Shape::Quad([[f64::NAN, 0.]; 4]));
    let scene = HitIndex::new(vec![wrong, nan], vec![]);
    assert!(scene.is_empty());
    assert!(scene.query_point([f64::NAN, 0.], query()).hits.is_empty());
    assert!(index(Shape::Quad(rect(0., 0., 10., 10.)))
        .query_point(
            [5., 5.],
            Query {
                metric: [0., 1.],
                ..query()
            }
        )
        .hits
        .is_empty());
}

#[test]
fn empty_clip_means_no_visible_paint() {
    let mut object = Object::new(1, Shape::Quad(rect(0., 0., 10., 10.)));
    object.clip_ids = Arc::from([0]);
    let scene = HitIndex::new(vec![object], vec![Clip::default()]);
    assert!(scene.is_empty());
}

#[test]
fn hairline_can_enter_a_clip_even_when_its_centerline_is_outside() {
    let mut object = Object::new(
        1,
        path(
            vec![Segment::Move([0., 0.]), Segment::Line([10., 0.])],
            None,
            Some(stroke(0.)),
        ),
    );
    object.clip_ids = Arc::from([0]);
    let scene = HitIndex::new(
        vec![object],
        vec![Clip {
            segments: rectangle(0., 0.2, 10., 1.),
            ..Default::default()
        }],
    );
    assert!(hit(&scene, [5., 0.3]));
    assert!(!hit(&scene, [5., 0.8]));
}

#[test]
fn quad_marquee_handles_both_containment_directions_and_glyph_gaps() {
    let scene = index(Shape::Quads(vec![
        [[0., 5.], [5., 0.], [10., 5.], [5., 10.]],
        rect(20., 0., 10., 10.),
    ]));
    for region in [[4., 4., 2., 2.], [-1., -1., 12., 12.], [8., 4., 14., 2.]] {
        assert_eq!(
            scene
                .query_region(region, RegionMode::Intersect, query())
                .hits
                .len(),
            1,
            "{region:?}"
        );
    }
    assert!(scene
        .query_region([11., 0., 8., 10.], RegionMode::Intersect, query())
        .hits
        .is_empty());
    assert!(scene
        .query_region([-1., -1., 12., 12.], RegionMode::Contain, query())
        .hits
        .is_empty());
    assert_eq!(
        scene
            .query_region([-1., -1., 32., 12.], RegionMode::Contain, query())
            .hits
            .len(),
        1
    );
}

#[test]
fn quad_marquee_respects_a_clip_hole_even_when_it_encloses_the_entire_query() {
    let mut segments = rectangle(0., 0., 30., 30.);
    segments.extend(rectangle(5., 5., 20., 20.));
    let mut object = Object::new(1, Shape::Quads(vec![rect(0., 0., 30., 30.)]));
    object.clip_ids = Arc::from([0]);
    let scene = HitIndex::new(
        vec![object],
        vec![Clip {
            segments,
            rule: FillRule::EvenOdd,
            ..Default::default()
        }],
    );
    assert!(scene
        .query_region([10., 10., 10., 10.], RegionMode::Intersect, query())
        .hits
        .is_empty());
    assert_eq!(
        scene
            .query_region([-1., -1., 32., 32.], RegionMode::Intersect, query())
            .hits
            .len(),
        1
    );
}

#[test]
fn dense_quad_marquee_fits_the_default_work_budget() {
    let scene = HitIndex::new(
        (0..20_000)
            .map(|key| {
                Object::new(
                    key,
                    Shape::Quad(rect(
                        (key % 100) as f64 * 10.,
                        (key / 100) as f64 * 10.,
                        5.,
                        5.,
                    )),
                )
            })
            .collect(),
        vec![],
    );
    for mode in [RegionMode::Contain, RegionMode::Intersect] {
        let result = scene.query_region(
            [0., 0., 1000., 2000.],
            mode,
            Query {
                max_results: 20_000,
                ..query()
            },
        );
        assert_eq!(result.hits.len(), 20_000);
        assert!(!result.stats.limit_reached, "{:?}", result.stats);
        assert!(
            result.stats.tested_segments <= 160_000,
            "{:?}",
            result.stats
        );
    }
}

#[test]
fn explicit_bounds_fallback_does_not_outrank_precise_paint() {
    let mut fallback = Object::new(100, Shape::Bounds([0., 0., 10., 10.]));
    fallback.paint_order = 100;
    let scene = HitIndex::new(
        vec![
            Object::new(1, Shape::Quad(rect(0., 0., 10., 10.))),
            fallback,
        ],
        vec![],
    );
    let result = scene.query_point([5., 5.], query());
    assert_eq!(
        result.hits.iter().map(|h| h.key).collect::<Vec<_>>(),
        [1, 100]
    );
    assert_eq!(result.hits[1].kind, HitKind::Fallback);
    assert!(result.hits[1].approximate);
}

#[test]
fn page_clip_is_elided_for_contained_geometry_but_source_chain_is_preserved() {
    let ids: Arc<[usize]> = Arc::from([0]);
    let objects = (0..20_000)
        .map(|key| {
            let mut object = Object::new(
                key,
                Shape::Quad(rect(
                    (key % 100) as f64 * 10.,
                    (key / 100) as f64 * 10.,
                    5.,
                    5.,
                )),
            );
            object.clip_ids = ids.clone();
            object
        })
        .collect();
    let scene = HitIndex::new(
        objects,
        vec![Clip {
            segments: rectangle(0., 0., 1000., 2000.),
            ..Default::default()
        }],
    );
    assert_eq!(scene.object(0).unwrap().clip_ids.as_ref(), [0]);
    assert!(scene.clip(0).is_some());
    let result = scene.query_region(
        [0., 0., 1000., 2000.],
        RegionMode::Contain,
        Query {
            max_results: 20_000,
            ..query()
        },
    );
    assert_eq!(result.hits.len(), 20_000);
    assert_eq!(result.stats.prepared_clips, 0);
    assert!(result.stats.tested_segments <= 160_000);
    assert!(!result.stats.limit_reached);
}

#[test]
fn page_clip_retains_partial_geometry_and_hairline_extent() {
    let mut object = Object::new(1, Shape::Quad(rect(-10., -10., 30., 30.)));
    object.clip_ids = Arc::from([0]);
    let scene = HitIndex::new(
        vec![object],
        vec![Clip {
            segments: rectangle(0., 0., 10., 10.),
            ..Default::default()
        }],
    );
    let result = scene.query_region([0., 0., 10., 10.], RegionMode::Contain, query());
    assert_eq!(result.hits.len(), 1);
    assert_eq!(result.stats.prepared_clips, 1);
    let mut object = Object::new(
        1,
        path(
            vec![Segment::Move([0., 0.]), Segment::Line([10., 0.])],
            None,
            Some(stroke(0.)),
        ),
    );
    object.clip_ids = Arc::from([0]);
    let scene = HitIndex::new(
        vec![object],
        vec![Clip {
            segments: rectangle(0., 0., 10., 10.),
            ..Default::default()
        }],
    );
    assert!(!hit(&scene, [5., -0.3]));
    assert!(hit(&scene, [5., 0.3]));
}

#[test]
fn hairline_miter_extent_is_included_in_both_broadphase_queries() {
    let scene = index(path(
        vec![
            Segment::Move([-10., 1.]),
            Segment::Line([0., 0.]),
            Segment::Line([-10., -1.]),
        ],
        None,
        Some(StrokeStyle {
            miter_limit: 12.,
            ..stroke(0.)
        }),
    ));
    assert!(hit(&scene, [4.5, 0.]));
    assert_eq!(
        scene
            .query_region([4.4, -0.01, 0.2, 0.02], RegionMode::Intersect, query())
            .hits
            .len(),
        1
    );
}

#[test]
fn budget_fallback_does_not_stop_later_affordable_precise_hits() {
    let expensive = Object::new(100, Shape::Quads(vec![rect(0., 0., 10., 10.); 100]));
    let cheap = Object::new(1, Shape::Quad(rect(0., 0., 10., 10.)));
    let scene = HitIndex::new(vec![expensive, cheap], vec![]);
    let result = scene.query_point(
        [5., 5.],
        Query {
            max_segments: 16,
            ..query()
        },
    );
    assert!(result.stats.limit_reached);
    assert_eq!(
        result
            .hits
            .iter()
            .map(|hit| (hit.key, hit.kind))
            .collect::<Vec<_>>(),
        [(1, HitKind::Exact), (100, HitKind::Fallback)]
    );
    assert!(result.stats.tested_segments <= 16);
}

#[test]
fn work_limited_clip_holes_are_only_conservative_fallbacks() {
    let mut segments = rectangle(0., 0., 30., 30.);
    segments.extend(rectangle(5., 5., 20., 20.));
    let mut object = Object::new(1, Shape::Quad(rect(0., 0., 30., 30.)));
    object.clip_ids = Arc::from([0]);
    let scene = HitIndex::new(
        vec![object],
        vec![Clip {
            segments,
            rule: FillRule::EvenOdd,
            ..Default::default()
        }],
    );
    let limited = scene.query_point(
        [15., 15.],
        Query {
            max_segments: 4,
            ..query()
        },
    );
    assert!(limited.stats.limit_reached);
    assert_eq!(limited.hits[0].kind, HitKind::Fallback);
    assert!(limited.hits[0].approximate);
    assert!(scene.query_point([15., 15.], query()).hits.is_empty());
    let region = scene.query_region(
        [0., 0., 30., 30.],
        RegionMode::Contain,
        Query {
            max_segments: 4,
            ..query()
        },
    );
    assert!(region.stats.limit_reached);
    assert!(region.hits.is_empty());
}

#[test]
fn truncated_marquee_results_are_reported() {
    let scene = HitIndex::new(
        (0..10)
            .map(|key| Object::new(key, Shape::Quad(rect(key as f64 * 20., 0., 10., 10.))))
            .collect(),
        vec![],
    );
    let result = scene.query_region(
        [0., 0., 200., 10.],
        RegionMode::Contain,
        Query {
            max_results: 5,
            ..query()
        },
    );
    assert_eq!(result.hits.len(), 5);
    assert!(result.stats.limit_reached);
}

#[test]
fn partially_cancelled_contours_partition_nearest_visible_boundaries() {
    let mut segments = rectangle(0., 0., 10., 10.);
    segments.extend([
        Segment::Move([5., 0.]),
        Segment::Line([5., 10.]),
        Segment::Line([15., 10.]),
        Segment::Line([15., 0.]),
        Segment::Close,
    ]);
    let filled = index(path(segments.clone(), Some(FillRule::NonZero), None));
    let mut object = Object::new(1, Shape::Quad(rect(-10., -10., 40., 40.)));
    object.clip_ids = Arc::from([0]);
    let clipped = HitIndex::new(
        vec![object],
        vec![Clip {
            segments,
            ..Default::default()
        }],
    );
    for scene in [filled, clipped] {
        let result = scene.query_point(
            [4., -1.],
            Query {
                tolerance_px: 8.,
                ..query()
            },
        );
        assert_eq!(result.hits.len(), 1);
        assert!(
            (result.hits[0].distance_px - 1.).abs() < 1e-8,
            "{:?}",
            result
        );
        assert!(!result.stats.limit_reached);
        assert!(!hit(&scene, [7., 5.]));
    }
}

#[test]
fn cached_dense_glyph_boundaries_use_local_edge_candidates() {
    let quads = (0..10_000)
        .map(|i| rect(i as f64 * 20., 0., 8., 8.))
        .collect();
    let scene = index(Shape::Quads(quads));
    let mut cache = QueryCache::default();
    let query = Query {
        tolerance_px: 2.,
        ..query()
    };
    let warm = scene.query_point_cached([100_004., 4.], query, &mut cache, |_| true);
    assert_eq!(warm.hits.len(), 1);
    let result = scene.query_point_cached([100_004., -1.], query, &mut cache, |_| true);
    assert_eq!(result.hits.len(), 1);
    assert!((result.hits[0].distance_px - 1.).abs() < 1e-8);
    assert_eq!(result.stats.prepared_shapes, 0);
    assert!(result.stats.tested_segments < 32, "{:?}", result.stats);
}

#[test]
fn reflected_nonzero_rectangle_survives_fractional_display_metrics() {
    let segments = vec![
        Segment::Move([0.06666666666666667, 0.25]),
        Segment::Line([0.33333333333333337, 0.25]),
        Segment::Line([0.33333333333333337, 0.04999999999999993]),
        Segment::Line([0.06666666666666667, 0.04999999999999993]),
        Segment::Close,
    ];
    let mut object = Object::new(1, path(segments, Some(FillRule::NonZero), None));
    object.clip_ids = Arc::from([0]);
    let mut ring = rectangle(0.1, 0.075, 0.2, 0.15);
    ring.extend(rectangle(0.15, 0.1125, 0.1, 0.075));
    let mut ring = Object::new(2, path(ring, Some(FillRule::EvenOdd), None));
    ring.clip_ids = Arc::from([0]);
    let scene = HitIndex::new(
        vec![object, ring],
        vec![Clip {
            segments: rectangle(0., 0., 1., 1.),
            ..Default::default()
        }],
    );
    for metric in std::iter::once([600., 800.])
        .chain((1..2000).map(|i| [i as f64 * 0.7333333333333334, i as f64 * 0.9777777777777777]))
    {
        let result = scene.query_point([0.2, 0.15], Query { metric, ..query() });
        assert_eq!(
            result.hits.len(),
            1,
            "metric={metric:?}, stats={:?}",
            result.stats
        );
        assert_eq!(result.hits[0].key, 1);
        assert_eq!(result.hits[0].kind, HitKind::Exact);
        let bar = scene.query_point([0.125, 0.15], Query { metric, ..query() });
        assert_eq!(
            bar.hits.iter().map(|hit| hit.key).collect::<Vec<_>>(),
            [2, 1],
            "metric={metric:?}, stats={:?}",
            bar.stats
        );
    }
}

#[test]
fn opposite_winding_holes_survive_axis_reflections_and_contour_reversal() {
    let outer = rect(0.1, 0.1, 0.8, 0.8);
    let inner = rect(0.3, 0.3, 0.4, 0.4);
    for reverse in [false, true] {
        let mut segments = Vec::new();
        for (points, backwards) in [(outer, reverse), (inner, !reverse)] {
            let points = if backwards {
                [points[0], points[3], points[2], points[1]]
            } else {
                points
            };
            segments.push(Segment::Move(points[0]));
            segments.extend(points[1..].iter().copied().map(Segment::Line));
            segments.push(Segment::Close);
        }
        for transform in [
            IDENTITY,
            [-1., 0., 0., 1., 1., 0.],
            [1., 0., 0., -1., 0., 1.],
            [-1., 0., 0., -1., 1., 1.],
        ] {
            let scene = index(Shape::Path(Path {
                segments: segments.clone(),
                transform,
                fill: Some(FillRule::NonZero),
                stroke: None,
            }));
            for metric in [
                [9.533333333333335, 12.71111111111111],
                [600., 800.],
                [733.3333333333334, 977.7777777777777],
            ] {
                let query = Query { metric, ..query() };
                let paint = scene.query_point([0.2, 0.5], query);
                assert_eq!(
                    paint.hits.len(),
                    1,
                    "reverse={reverse}, transform={transform:?}, metric={metric:?}"
                );
                assert_eq!(paint.hits[0].kind, HitKind::Exact);
                assert!(scene.query_point([0.5, 0.5], query).hits.is_empty());
                assert!(scene.query_point([0.95, 0.5], query).hits.is_empty());
            }
        }
    }
}

#[test]
fn group_visibility_excludes_a_clip_hole_child_that_survives_broadphase() {
    let mut clip = rectangle(0., 0., 1., 1.);
    clip.extend(rectangle(0.4, 0.4, 0.2, 0.2));
    let painted = Object::new(1, Shape::Quad(rect(0.1, 0.1, 0.1, 0.1)));
    let mut hidden = Object::new(2, Shape::Quad(rect(0.45, 0.45, 0.1, 0.1)));
    hidden.clip_ids = Arc::from([0]);
    let scene = HitIndex::new(
        vec![painted, hidden],
        vec![Clip {
            segments: clip,
            rule: FillRule::EvenOdd,
            ..Default::default()
        }],
    );
    // Both conservative child bounds survive; this is not a painted-leaf count.
    assert_eq!(scene.len(), 2);
    assert!(scene.bounds(2).is_some());
    let mut cache = QueryCache::default();
    let query = Query {
        metric: [600., 800.],
        max_segments: 1024,
        ..query()
    };
    let contained = scene.query_region_cached(
        [0.05, 0.05, 0.6, 0.6],
        RegionMode::Contain,
        query,
        &mut cache,
        |_| true,
    );
    assert!(!contained.stats.limit_reached);
    assert_eq!(
        contained.hits.iter().map(|hit| hit.key).collect::<Vec<_>>(),
        [1]
    );
    // The promotion layer can compare this visible denominator against the
    // containment count, using one combined budget across both queries.
    let visible = scene.query_region_cached(
        [0., 0., 1., 1.],
        RegionMode::Intersect,
        Query {
            max_segments: query
                .max_segments
                .saturating_sub(contained.stats.tested_segments),
            ..query
        },
        &mut cache,
        |_| true,
    );
    assert!(!visible.stats.limit_reached);
    assert_eq!(
        visible.hits.iter().map(|hit| hit.key).collect::<Vec<_>>(),
        [1]
    );
    assert!(contained.stats.tested_segments + visible.stats.tested_segments <= query.max_segments);
    assert!(visible.stats.cache_hits > 0);
}

#[test]
fn keyed_visibility_prepares_one_object_without_page_candidate_collection() {
    let scene = HitIndex::new(
        (0..20_000)
            .map(|key| Object::new(key, Shape::Quad(rect(key as f64 * 20., 0., 10., 10.))))
            .collect(),
        vec![],
    );
    let mut cache = QueryCache::default();
    let query = Query {
        max_results: 0,
        ..query()
    };
    let first = scene.visible_cached(12_345, query, &mut cache);
    assert_eq!(first.visible, Some(true));
    assert_eq!(first.stats.visited_nodes, 0);
    assert_eq!(first.stats.tested_objects, 1);
    assert_eq!(first.stats.prepared_shapes, 1);
    assert!(first.stats.tested_segments <= 8);
    let warm = scene.visible_cached(12_345, query, &mut cache);
    assert_eq!(warm.visible, Some(true));
    assert_eq!(warm.stats.prepared_shapes, 0);
    assert_eq!(warm.stats.cache_hits, 1);
    let missing = scene.visible_cached(30_000, query, &mut cache);
    assert_eq!(missing.visible, Some(false));
    assert_eq!(missing.stats.tested_objects, 0);
}

#[test]
fn keyed_visibility_rejects_clip_hole_targets_and_distinguishes_unsupported_bounds() {
    let mut clip = rectangle(0., 0., 1., 1.);
    clip.extend(rectangle(0.4, 0.4, 0.2, 0.2));
    let mut hidden = Object::new(1, Shape::Quad(rect(0.45, 0.45, 0.1, 0.1)));
    hidden.clip_ids = Arc::from([0]);
    let fallback = Object::new(2, Shape::Bounds([0.1, 0.1, 0.1, 0.1]));
    let mut approximate = Object::new(3, Shape::Quad(rect(0.1, 0.1, 0.1, 0.1)));
    approximate.approximate = true;
    let mut hidden_fallback = Object::new(4, Shape::Bounds([0.45, 0.45, 0.1, 0.1]));
    hidden_fallback.clip_ids = Arc::from([0]);
    let scene = HitIndex::new(
        vec![hidden, fallback, approximate, hidden_fallback],
        vec![Clip {
            segments: clip,
            rule: FillRule::EvenOdd,
            ..Default::default()
        }],
    );
    let mut cache = QueryCache::default();
    let query = Query {
        metric: [600., 800.],
        ..query()
    };
    assert!(scene.bounds(1).is_some());
    assert_eq!(
        scene.visible_cached(1, query, &mut cache).visible,
        Some(false)
    );
    let fallback = scene.visible_cached(2, query, &mut cache);
    assert_eq!(fallback.visible, None);
    assert!(!fallback.stats.limit_reached);
    assert_eq!(
        scene.visible_cached(3, query, &mut cache).visible,
        Some(true)
    );
    assert_eq!(
        scene.visible_cached(4, query, &mut cache).visible,
        Some(false)
    );
}

#[test]
fn keyed_visibility_handles_hairlines_point_caps_and_unknown_work_limits() {
    let mut hairline = Object::new(
        1,
        path(
            vec![Segment::Move([0., 0.]), Segment::Line([1., 0.])],
            None,
            Some(stroke(0.)),
        ),
    );
    hairline.clip_ids = Arc::from([0]);
    let dot = Object::new(
        2,
        path(
            vec![Segment::Move([0.5, 0.5])],
            None,
            Some(StrokeStyle {
                cap: LineCap::Round,
                ..stroke(0.)
            }),
        ),
    );
    let scene = HitIndex::new(
        vec![hairline, dot],
        vec![Clip {
            segments: rectangle(0., 0.0002, 1., 1.),
            ..Default::default()
        }],
    );
    let mut cache = QueryCache::default();
    let query = Query {
        metric: [600., 800.],
        ..query()
    };
    let limited = scene.visible_cached(
        1,
        Query {
            max_segments: 5,
            ..query
        },
        &mut cache,
    );
    assert_eq!(limited.visible, None);
    assert!(limited.stats.limit_reached);
    assert!(limited.stats.tested_segments <= 5);
    assert_eq!(
        scene.visible_cached(1, query, &mut cache).visible,
        Some(true)
    );
    assert_eq!(
        scene.visible_cached(2, query, &mut cache).visible,
        Some(true)
    );
}
