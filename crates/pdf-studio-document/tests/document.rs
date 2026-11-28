use pdf_studio_document::*;

fn source(name: &str) -> SourceImage {
    SourceImage {
        key: format!("asset:{name}"),
        name: name.into(),
        width: 1200,
        height: 1600,
        mime_type: "image/jpeg".into(),
    }
}

#[test]
fn history_is_atomic_and_preserves_immutable_source_keys() {
    let mut document = Document::new("Scans");
    let id = document.append_source(source("one")).unwrap();
    let original = document.clone();
    let mut editor = DocumentEditor::new(document, 5).unwrap();
    assert!(editor
        .execute(Command::Batch {
            commands: vec![
                Command::Rotate {
                    ids: vec![id],
                    quarter_turns: 1
                },
                Command::Remove { ids: vec![999] }
            ]
        })
        .is_err());
    assert_eq!(editor.document(), &original);
    assert!(!editor.can_undo());
    editor
        .execute(Command::Duplicate { ids: vec![id] })
        .unwrap();
    assert_eq!(editor.document().pages.len(), 2);
    assert_eq!(
        editor.document().pages[0].source.key,
        editor.document().pages[1].source.key
    );
    assert_ne!(editor.document().pages[0].id, editor.document().pages[1].id);
    assert!(editor.undo());
    assert_eq!(editor.document(), &original);
    assert!(editor.redo());
    assert_eq!(editor.document().pages.len(), 2);
}

#[test]
fn reordering_requires_a_permutation_and_remains_undoable() {
    let mut document = Document::default();
    for name in ["a", "b", "c"] {
        document.append_source(source(name)).unwrap();
    }
    let mut editor = DocumentEditor::new(document, 2).unwrap();
    assert!(editor
        .execute(Command::Reorder { ids: vec![1, 1, 2] })
        .is_err());
    editor
        .execute(Command::Reorder { ids: vec![3, 1, 2] })
        .unwrap();
    assert_eq!(
        editor
            .document()
            .pages
            .iter()
            .map(|p| p.id)
            .collect::<Vec<_>>(),
        [3, 1, 2]
    );
    editor.execute(Command::Move { id: 3, index: 2 }).unwrap();
    assert_eq!(
        editor
            .document()
            .pages
            .iter()
            .map(|p| p.id)
            .collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert!(editor.undo());
    editor
        .execute(Command::Rotate {
            ids: vec![1, 1],
            quarter_turns: -1,
        })
        .unwrap();
    assert_eq!(editor.document().page(1).unwrap().rotation, 3);
    assert!(!editor.can_redo());
}

#[test]
fn history_capacity_is_bounded_and_no_ops_do_not_consume_it() {
    let mut document = Document::default();
    document.append_source(source("one")).unwrap();
    let mut editor = DocumentEditor::new(document, 1).unwrap();
    editor
        .execute(Command::Rotate {
            ids: vec![1],
            quarter_turns: 1,
        })
        .unwrap();
    editor
        .execute(Command::Rotate {
            ids: vec![1],
            quarter_turns: 1,
        })
        .unwrap();
    assert!(!editor
        .execute(Command::Rotate {
            ids: vec![1],
            quarter_turns: 4
        })
        .unwrap());
    assert!(editor.undo());
    assert_eq!(editor.document().pages[0].rotation, 1);
    assert!(!editor.undo());
}

#[test]
fn json_roundtrip_keeps_processing_and_unicode_metadata() {
    let mut doc = Document::new("Zażółć gęślą jaźń");
    doc.append_source(source("Łódź")).unwrap();
    doc.pages[0].processing =
        serde_json::json!({"crop": [[0.1,0.0],[0.9,0.0],[1.0,1.0],[0.0,1.0]], "exposure":0.3});
    let bytes = serde_json::to_vec(&doc).unwrap();
    let decoded: Document = serde_json::from_slice(&bytes).unwrap();
    decoded.validate().unwrap();
    assert_eq!(doc, decoded);
}

#[test]
fn geometry_preserves_physical_dimensions_and_rotates_all_corners() {
    let layout = PageLayout {
        paper: PaperSize::Image,
        margins: Margins::uniform(0.0),
        dpi: 300.0,
        ..PageLayout::default()
    };
    let a = layout.geometry(2400, 3000, 0).unwrap();
    assert!((a.width - 576.0).abs() < 0.001);
    assert!((a.height - 720.0).abs() < 0.001);
    let b = layout.geometry(2400, 3000, 1).unwrap();
    assert_eq!([b.width, b.height], [720.0, 576.0]);
    assert_eq!(b.point(0.0, 0.0), [720.0, 576.0]);
    assert_eq!(b.point(1.0, 0.0), [720.0, 0.0]);
    assert_eq!(b.point(0.0, 1.0), [0.0, 576.0]);
    let c = layout.geometry(2400, 3000, 2).unwrap();
    assert_eq!(c.point(0.0, 0.0), [576.0, 0.0]);
    let d = layout.geometry(2400, 3000, 3).unwrap();
    assert_eq!(d.point(0.0, 0.0), [0.0, 0.0]);
}

#[test]
fn contain_cover_and_asymmetric_margins_are_correct() {
    let mut layout = PageLayout {
        paper: PaperSize::Letter,
        margins: Margins {
            top_mm: 0.0,
            right_mm: 0.0,
            bottom_mm: 25.4,
            left_mm: 25.4,
        },
        ..PageLayout::default()
    };
    let contain = layout.geometry(100, 100, 0).unwrap();
    assert!((contain.clip[0] - 72.0).abs() < 0.001);
    assert_eq!(contain.image[2], contain.image[3]);
    assert!((contain.image[2] - 540.0).abs() < 0.001);
    layout.fit = ImageFit::Cover;
    let cover = layout.geometry(100, 100, 0).unwrap();
    assert!((cover.image[2] - 720.0).abs() < 0.001);
    assert!(cover.image[0] < cover.clip[0]);
    layout.margins = Margins::uniform(1000.0);
    assert!(layout.geometry(100, 100, 0).is_err());
}

#[test]
fn rejects_nonfinite_geometry_and_annotations() {
    let mut layout = PageLayout::default();
    layout.dpi = f32::NAN;
    assert!(layout.geometry(100, 100, 0).is_err());
    assert!(Annotation::Text {
        at: Point::new(0.2, 0.2),
        text: "Hello".into(),
        size: f32::INFINITY,
        color: [0.0; 3]
    }
    .validate()
    .is_err());
    assert!(Annotation::Highlight {
        bounds: Bounds {
            x: 0.9,
            y: 0.1,
            width: 0.5,
            height: 0.2
        },
        color: [1.0, 1.0, 0.0],
        opacity: 0.3
    }
    .validate()
    .is_err());
}
