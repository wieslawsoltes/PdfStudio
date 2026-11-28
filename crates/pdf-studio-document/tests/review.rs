use pdf_studio_document::review::*;
use pdf_studio_document::{export_pdf, Document, ExportOptions, ImageData, PageImage, SourceImage};

fn id(value: &str) -> ReviewId {
    ReviewId::new(value).unwrap()
}
fn now() -> ReviewTimestamp {
    ReviewTimestamp::new("2026-11-28T12:00:00.000Z").unwrap()
}
fn later() -> ReviewTimestamp {
    ReviewTimestamp::new("2026-11-28T13:00:00+00:00").unwrap()
}
fn fixture() -> ReviewLayer {
    serde_json::from_str(include_str!("fixtures/review-records.json")).unwrap()
}
fn note() -> ReviewAnnotation {
    ReviewAnnotation::new(
        id("note"),
        ReviewKind::Note,
        ReviewGeometry {
            point: Some([0.2, 0.3]),
            ..Default::default()
        },
        now(),
    )
    .unwrap()
}
fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-10, "{a} differs from {b}");
}

#[test]
fn browser_records_roundtrip_all_tools_unicode_and_multistroke_threads() {
    let layer = fixture();
    layer.validate().unwrap();
    assert_eq!(layer.pages[0].annotations.len(), 17);
    let note = &layer.pages[0].annotations[0];
    assert_eq!(note.author, "Wiesław");
    assert_eq!(note.replies[1].in_reply_to, id("reply:one"));
    assert!(note.contents.contains("gęślą"));
    let ink = layer.annotation(&id("annotation:ink")).unwrap();
    assert_eq!(ink.geometry.paths.len(), 2);
    assert_eq!(ink.geometry.points, ink.geometry.paths[0]);
    let bytes = serde_json::to_vec(&layer).unwrap();
    assert_eq!(
        serde_json::from_slice::<ReviewLayer>(&bytes).unwrap(),
        layer
    );
    let json = serde_json::to_value(ink).unwrap();
    assert_eq!(json["kind"], "ink");
    assert!(json.get("createdAt").is_some());
    assert_eq!(json["sizeAxis"], "width");
    assert!(json.get("geometry").is_none());
    assert!(json.get("style").is_none());
}

#[test]
fn validation_rejects_invalid_geometry_calendar_dates_and_global_identity_collisions() {
    let mut layer = fixture();
    let mut copy = layer.pages[0].clone();
    copy.id = id("page:two");
    layer.pages.push(copy);
    assert!(matches!(
        layer.validate(),
        Err(ReviewError::DuplicateIdentity(_))
    ));
    let mut ink = fixture().annotation(&id("annotation:ink")).unwrap().clone();
    ink.geometry.paths[0][0][0] = 0.9;
    assert!(ink.validate().is_err());
    let mut a = note();
    a.geometry.point = Some([f64::NAN, 0.2]);
    assert!(a.validate().is_err());
    let mut a = note();
    a.style.rotation = 45;
    assert!(a.validate().is_err());
    assert!(ReviewColor::new("#ffff").is_err());
    assert!(ReviewId::new("unsafe\0identity").is_err());
    for date in [
        "2025-02-29T00:00:00Z",
        "2026-13-01T00:00:00Z",
        "2026-11-28T25:00:00Z",
        "2026-11-28",
        "2026-11-28T12:00:00.1234567890Z",
        "2026-11-28T12:00:00+24:00",
    ] {
        assert!(ReviewTimestamp::new(date).is_err(), "accepted {date}");
    }
    assert!(ReviewTimestamp::new("2024-02-29T00:00:00.123456789-08:30").is_ok());
    let mut quad = fixture()
        .annotation(&id("annotation:highlight"))
        .unwrap()
        .clone();
    quad.geometry.quads[0].swap(1, 2);
    assert!(quad.validate().is_err());
}

#[test]
fn atomic_commands_preserve_history_and_locked_threads_remain_reviewable() {
    let mut layer = ReviewLayer::new([id("page")]).unwrap();
    layer
        .apply(
            ReviewCommand::Upsert {
                page_id: id("page"),
                annotation: Box::new(note()),
            },
            now(),
        )
        .unwrap();
    let original = layer.clone();
    let mut editor = ReviewEditor::new(layer, 3).unwrap();
    assert!(editor
        .execute(
            ReviewCommand::Batch {
                commands: vec![
                    ReviewCommand::Translate {
                        id: id("note"),
                        delta: [0.2, 0.1]
                    },
                    ReviewCommand::Remove { id: id("missing") }
                ]
            },
            later()
        )
        .is_err());
    assert_eq!(editor.layer(), &original);
    assert!(!editor.can_undo());
    assert!(!editor
        .execute(
            ReviewCommand::Translate {
                id: id("note"),
                delta: [0.0, 0.0]
            },
            later()
        )
        .unwrap());
    editor
        .execute(
            ReviewCommand::SetLocked {
                id: id("note"),
                locked: true,
            },
            later(),
        )
        .unwrap();
    assert!(matches!(
        editor.execute(
            ReviewCommand::Translate {
                id: id("note"),
                delta: [0.1, 0.1]
            },
            later()
        ),
        Err(ReviewError::Locked(_))
    ));
    editor
        .execute(
            ReviewCommand::Reply {
                id: id("note"),
                reply: ReviewReply::new(id("reply"), id("note"), "Reviewed while locked", later()),
            },
            later(),
        )
        .unwrap();
    editor
        .execute(
            ReviewCommand::Resolve {
                id: id("note"),
                resolved: true,
            },
            later(),
        )
        .unwrap();
    assert_eq!(
        editor.layer().annotation(&id("note")).unwrap().status,
        ReviewStatus::Completed
    );
    assert_eq!(
        editor
            .layer()
            .annotation(&id("note"))
            .unwrap()
            .replies
            .len(),
        1
    );
    assert!(editor.undo());
    assert!(!editor.layer().annotation(&id("note")).unwrap().resolved);
    assert!(editor.redo());
    assert!(editor.layer().annotation(&id("note")).unwrap().resolved);
    let command = serde_json::to_value(ReviewCommand::RotatePage {
        page_id: id("page"),
        quarter_turns: -1,
    })
    .unwrap();
    assert_eq!(command["type"], "rotate-page");
    assert_eq!(command["pageId"], "page");
    assert_eq!(command["quarterTurns"], -1);
}

#[test]
fn duplicates_rewrite_nested_ids_and_reply_deletion_removes_descendants() {
    let source = fixture()
        .annotation(&id("annotation:note"))
        .unwrap()
        .clone();
    let mut locked = source.clone();
    locked.locked = true;
    locked.source_annotation_id = Some("12 0 R".into());
    let copy = locked
        .duplicated(id("copy"), &[id("copy:r1"), id("copy:r2")], later())
        .unwrap();
    assert!(!copy.locked);
    assert_eq!(copy.source_annotation_id, None);
    assert_eq!(copy.replies[0].in_reply_to, id("copy"));
    assert_eq!(copy.replies[1].in_reply_to, id("copy:r1"));
    assert_eq!(copy.created_at, later());
    assert!(copy
        .without_reply(&id("copy:r1"), later())
        .unwrap()
        .replies
        .is_empty());
    assert!(locked
        .duplicated(id("copy"), &[id("copy:r1"), id("copy:r1")], later())
        .is_err());
    let bad = ReviewReply::new(id("bad"), id("future-parent"), "Invalid", now());
    assert!(source.with_reply(bad).is_err());
}

#[test]
fn quarter_turns_preserve_local_axes_and_physical_sizes_for_every_tool() {
    let page = ReviewPageSize::new(600.0, 780.0).unwrap();
    for original in &fixture().pages[0].annotations {
        let rotated = original.rotated_quarter_turns(1).unwrap();
        near(
            original.style.size * original.sizing_basis(page),
            rotated.style.size * rotated.sizing_basis(page.swapped()),
        );
        near(
            original.style.width * original.sizing_basis(page),
            rotated.style.width * rotated.sizing_basis(page.swapped()),
        );
        if original.kind.is_text() || original.kind == ReviewKind::Note {
            assert_eq!(rotated.style.rotation, 90);
        }
        let restored = rotated.rotated_quarter_turns(3).unwrap();
        assert_eq!(restored.id, original.id);
        assert_eq!(restored.style, original.style);
        let actual = serde_json::to_value(&restored.geometry).unwrap();
        let expected = serde_json::to_value(&original.geometry).unwrap();
        fn compare(a: &serde_json::Value, b: &serde_json::Value) {
            match b {
                serde_json::Value::Number(v) => near(a.as_f64().unwrap(), v.as_f64().unwrap()),
                serde_json::Value::Array(values) => {
                    for (i, value) in values.iter().enumerate() {
                        compare(&a[i], value);
                    }
                }
                serde_json::Value::Object(values) => {
                    for (key, value) in values {
                        compare(&a[key], value);
                    }
                }
                _ => assert_eq!(a, b),
            }
        }
        compare(&actual, &expected);
        assert_eq!(
            original.rotated_quarter_turns(-1).unwrap(),
            original.rotated_quarter_turns(3).unwrap()
        );
    }
    let rotated = note().rotated_quarter_turns(1).unwrap();
    assert_eq!(rotated.geometry.point, Some([0.7, 0.2]));
    let metrics = DejaVuReviewMetrics::new().unwrap();
    let bounds = rotated.bounds(page.swapped(), &metrics).unwrap();
    assert!(bounds.x < 0.7 && bounds.x + bounds.width > 0.7);
}

#[test]
fn affine_edits_and_shape_hit_testing_preserve_all_ink_strokes_and_quads() {
    let metrics = DejaVuReviewMetrics::new().unwrap();
    let page = ReviewPageSize::new(600.0, 800.0).unwrap();
    let source = fixture();
    let ink = source.annotation(&id("annotation:ink")).unwrap();
    let moved = ink.translated([0.1, 0.1], later()).unwrap();
    near(moved.geometry.paths[1][2][0], 0.4);
    assert_eq!(moved.geometry.paths[0], moved.geometry.points);
    let resized = ink
        .resized(
            ReviewBounds {
                x: 0.1,
                y: 0.1,
                width: 0.4,
                height: 0.4,
            },
            page,
            &metrics,
            later(),
        )
        .unwrap();
    assert_eq!(resized.geometry.paths[0], resized.geometry.points);
    assert_ne!(resized.geometry.paths[1], ink.geometry.paths[1]);
    let line = source.annotation(&id("annotation:line")).unwrap();
    assert!(line.hit_test([0.45, 0.45], page, &metrics, 4.0).unwrap());
    assert!(!line.hit_test([0.25, 0.55], page, &metrics, 4.0).unwrap());
    let text = source.annotation(&id("annotation:text")).unwrap();
    let layout = text.text_layout(page, &metrics).unwrap();
    assert!(layout.width > 0.0);
    near(layout.lines[0].y, 18.0);
    let highlight = source.annotation(&id("annotation:highlight")).unwrap();
    assert!(highlight
        .hit_test([0.4, 0.34], page, &metrics, 0.0)
        .unwrap());
    assert!(!highlight.hit_test([0.4, 0.5], page, &metrics, 0.0).unwrap());
    assert!(source
        .hit_test(&id("page:one"), [0.4, 0.4], page, &metrics, 0.0)
        .unwrap()
        .is_some());
}

#[test]
fn legacy_bridge_produces_valid_pdf_and_refuses_lossy_styles_or_vector_redactions() {
    let source = fixture();
    let placement = ReviewPageSize::new(600.0, 800.0).unwrap();
    let overlays = source
        .annotation(&id("annotation:ink"))
        .unwrap()
        .to_legacy_overlays(placement)
        .unwrap();
    assert_eq!(overlays.len(), 2);
    assert!(matches!(
        source
            .annotation(&id("annotation:redact"))
            .unwrap()
            .to_legacy_overlays(placement),
        Err(ReviewError::UnsupportedFlattening { .. })
    ));
    assert!(matches!(
        note().to_legacy_overlays(placement),
        Err(ReviewError::UnsupportedFlattening { .. })
    ));
    assert!(source
        .annotation(&id("annotation:arrow"))
        .unwrap()
        .to_legacy_overlays(placement)
        .is_err());
    let mut document = Document::new("Portable review bridge");
    let page_id = document
        .append_source(SourceImage {
            key: "source".into(),
            name: "Page".into(),
            width: 2,
            height: 3,
            mime_type: "image/png".into(),
        })
        .unwrap();
    let geometry = document.pages[0].layout.geometry(2, 3, 0).unwrap();
    document.pages[0].annotations = source
        .annotation(&id("annotation:ink"))
        .unwrap()
        .to_legacy_overlays(
            ReviewPageSize::new(f64::from(geometry.image[2]), f64::from(geometry.image[3]))
                .unwrap(),
        )
        .unwrap();
    let image = PageImage {
        page_id,
        width: 2,
        height: 3,
        data: ImageData::Rgb(vec![255; 18]),
    };
    let bytes = export_pdf(&document, &[image], &ExportOptions::default()).unwrap();
    let parsed = lopdf::Document::load_mem(&bytes).unwrap();
    assert_eq!(parsed.get_pages().len(), 1);
}
