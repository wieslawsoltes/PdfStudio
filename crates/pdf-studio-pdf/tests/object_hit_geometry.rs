//! Authored streams exercise PDF semantics, rather than mirroring the picker.
use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};
use pdf_studio_pdf::*;

struct Fixture {
    doc: Document,
    page: ObjectId,
    image: ObjectId,
    form: ObjectId,
}

impl Fixture {
    fn new(content: &str) -> Self {
        let mut doc = Document::with_version("1.7");
        let pages = doc.new_object_id();
        let descriptor = doc.add_object(dictionary! {
            "Type" => "FontDescriptor", "FontName" => "Helvetica", "Flags" => 32,
            "FontBBox" => vec![0.into(), (-200).into(), 1000.into(), 800.into()],
            "Ascent" => 800, "Descent" => -200, "CapHeight" => 700,
            "ItalicAngle" => 0, "StemV" => 80
        });
        let widths = (32..=126)
            .map(|code| Object::Integer(if code == 32 { 250 } else { 600 }))
            .collect::<Vec<_>>();
        let font = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
            "Encoding" => "WinAnsiEncoding", "FirstChar" => 32, "LastChar" => 126,
            "Widths" => widths, "FontDescriptor" => descriptor
        });
        let image = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Image", "Width" => 2,
                "Height" => 2, "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8
            },
            vec![255; 12],
        ));
        let form = doc.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject", "Subtype" => "Form",
                "BBox" => vec![0.into(), 0.into(), 10.into(), 10.into()],
                "Matrix" => vec![1.into(), 0.5.into(), 0.into(), 1.into(), 0.into(), 0.into()],
                "Resources" => Dictionary::new()
            },
            b"0 0 10 10 re f".to_vec(),
        ));
        let hidden = doc.add_object(dictionary! {
            "Type" => "OCG", "Name" => Object::string_literal("Hidden paint")
        });
        let resources = dictionary! {
            "Font" => dictionary! { "F1" => font },
            "XObject" => dictionary! { "Im" => image, "Form" => form },
            "Properties" => dictionary! { "Hidden" => hidden },
            "ExtGState" => dictionary! {
                "NoFill" => dictionary! { "ca" => 0, "CA" => 1 },
                "NoStroke" => dictionary! { "ca" => 1, "CA" => 0 },
                "NoPaint" => dictionary! { "ca" => 0, "CA" => 0 },
                "Opaque" => dictionary! { "ca" => 1, "CA" => 1, "SMask" => "None" },
                "StrokeStyle" => dictionary! {
                    "LW" => 4, "LC" => 1, "LJ" => 2, "ML" => 9,
                    "D" => vec![Object::Array(vec![1.into(), 2.into()]), 3.into()]
                },
                "Masked" => dictionary! { "SMask" => dictionary! { "S" => "Alpha", "G" => form } }
            }
        };
        let stream = doc.add_object(Stream::new(Dictionary::new(), content.as_bytes().to_vec()));
        let page = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages,
            "MediaBox" => vec![0.into(), 0.into(), 600.into(), 800.into()],
            "Contents" => stream, "Resources" => resources
        });
        doc.objects.insert(
            pages,
            dictionary! {
                "Type" => "Pages", "Kids" => vec![Object::Reference(page)], "Count" => 1
            }
            .into(),
        );
        let catalog = doc.add_object(dictionary! {
            "Type" => "Catalog", "Pages" => pages,
            "OCProperties" => dictionary! {
                "OCGs" => vec![Object::Reference(hidden)],
                "D" => dictionary! { "BaseState" => "ON", "OFF" => vec![Object::Reference(hidden)] }
            }
        });
        doc.trailer.set("Root", catalog);
        Self {
            doc,
            page,
            image,
            form,
        }
    }

    fn open(mut self) -> PdfEditor {
        let mut bytes = vec![];
        self.doc.save_to(&mut bytes).unwrap();
        PdfEditor::open(&bytes, OpenOptions::default()).unwrap()
    }
}

fn scene(content: &str) -> ObjectScene {
    Fixture::new(content).open().object_scene(0).unwrap()
}

fn hit(object: &PageObject) -> &ObjectHitGeometry {
    object.hit.as_ref().unwrap()
}

fn near<const N: usize>(actual: [f32; N], expected: [f32; N]) {
    for (a, e) in actual.into_iter().zip(expected) {
        assert!((a - e).abs() < 0.001, "{actual:?} != {expected:?}");
    }
}

#[test]
fn precise_metadata_is_opt_in_and_does_not_change_edit_identity_or_document() {
    let editor = Fixture::new(
        "0 0 100 100 re W n BT /F1 10 Tf 10 20 Td (A B) Tj ET /Im Do 30 30 10 10 re B",
    )
    .open();
    let original = editor.save().unwrap();
    let legacy = editor.objects(0).unwrap();
    assert!(legacy.iter().all(|object| object.hit.is_none()));
    assert!(serde_json::to_value(&legacy).unwrap()[0]
        .get("hit")
        .is_none());
    let scene = editor.object_scene(0).unwrap();
    assert_eq!(scene.clips.len(), 1);
    assert_eq!(scene.objects.len(), legacy.len());
    for (legacy, mut precise) in legacy.iter().zip(scene.objects) {
        assert!(precise.hit.take().is_some());
        assert_eq!(
            serde_json::to_value(legacy).unwrap(),
            serde_json::to_value(precise).unwrap()
        );
    }
    assert_eq!(editor.save().unwrap(), original);
}

#[test]
fn image_quads_keep_pdf_space_under_crop_rotation_and_user_unit() {
    let mut fixture = Fixture::new("q 20 10 -5 30 40 60 cm /Im Do Q");
    let page = fixture
        .doc
        .get_object_mut(fixture.page)
        .unwrap()
        .as_dict_mut()
        .unwrap();
    page.set(
        "CropBox",
        vec![10.into(), 20.into(), 500.into(), 700.into()],
    );
    page.set("Rotate", 90);
    page.set("UserUnit", 2.);
    let editor = fixture.open();
    let scene = editor.object_scene(0).unwrap();
    let object = &scene.objects[0];
    near(object.matrix, [20., 10., -5., 30., 40., 60.]);
    near(object.bounds, [35., 60., 60., 100.]);
    assert_eq!(
        hit(object).quads,
        vec![[[40., 60.], [60., 70.], [55., 100.], [35., 90.]]]
    );
    assert!(!hit(object).approximate);
    assert!(
        scene.clips.is_empty(),
        "the display CropBox must not alter editable object geometry"
    );
}

#[test]
fn text_quads_exclude_whitespace_spacing_and_tj_positioning_gaps() {
    let scene = scene("BT /F1 10 Tf 2 Tc 1 0 0 1 10 20 Tm [(A ) -2000 (B)] TJ ET");
    let object = &scene.objects[0];
    assert_eq!(object.text.as_deref(), Some("A B"));
    let hit = hit(object);
    assert_eq!(hit.quads.len(), 2);
    assert!(hit.approximate, "font metrics are not glyph outlines");
    assert!(!hit.truncated);
    near(hit.quads[0][0], [10., 18.]);
    near(hit.quads[0][2], [16., 28.]);
    near(hit.quads[1][0], [42.5, 18.]);
    near(hit.quads[1][2], [48.5, 28.]);
}

#[test]
fn text_geometry_obeys_render_mode_opacity_and_optional_content() {
    let scene = scene(
        "BT /F1 10 Tf 10 20 Td 3 Tr (A) Tj 0 Tr (B) Tj ET
        q /NoPaint gs BT /F1 10 Tf 10 40 Td (C) Tj ET Q
        /OC /Hidden BDC BT /F1 10 Tf 10 60 Td (D) Tj ET EMC
        BT /F1 10 Tf 10 80 Td (   ) Tj ET
        q /NoFill gs BT /F1 10 Tf 1 Tr 10 100 Td (E) Tj ET Q",
    );
    assert_eq!(scene.objects.len(), 5);
    let mixed = &scene.objects[0];
    assert!(mixed.visible);
    assert_eq!(hit(mixed).quads.len(), 1);
    near(hit(mixed).quads[0][0], [16., 18.]);
    for object in &scene.objects[1..4] {
        assert!(!object.visible);
        assert!(hit(object).quads.is_empty());
    }
    assert!(
        scene.objects[1].editable,
        "transparent paint can still be restyled through the inspector"
    );
    assert!(
        !scene.objects[2].editable,
        "existing hidden-layer edit guards are retained"
    );
    assert!(scene.objects[4].visible, "stroke-only text uses CA, not ca");
    assert_eq!(hit(&scene.objects[4]).quads.len(), 1);
}

#[test]
fn stroke_metrics_preserve_paint_time_ctm_caps_joins_and_dashes() {
    let scene = scene(
        "q 2 0 1 3 10 20 cm 5 w 2 J 2 j 7 M [2 3] 1 d 0 0 m 10 0 l S Q
        q /StrokeStyle gs 0 0 m 10 0 l S Q
        0 0 m 10 0 l 3 0 0 2 0 0 cm 4 w S",
    );
    let hit0 = hit(&scene.objects[0]);
    assert!(!hit0.fill);
    assert!(!hit0.approximate);
    let stroke = hit0.stroke.as_ref().unwrap();
    near(stroke.matrix, [2., 0., 1., 3., 10., 20.]);
    assert_eq!(
        (stroke.width, stroke.cap, stroke.join, stroke.miter_limit),
        (5., 2, 2, 7.)
    );
    assert_eq!(stroke.dash, vec![2., 3.]);
    assert_eq!(stroke.dash_phase, 1.);
    assert_eq!(
        scene.objects[0].path.as_ref().unwrap().segments,
        vec![
            PathSegment::Move { to: [10., 20.] },
            PathSegment::Line { to: [30., 20.] }
        ]
    );
    let gs = hit(&scene.objects[1]).stroke.as_ref().unwrap();
    assert_eq!((gs.width, gs.cap, gs.join, gs.miter_limit), (4., 1, 2, 9.));
    assert_eq!(gs.dash, vec![1., 2.]);
    assert_eq!(gs.dash_phase, 3.);
    let after_path = &scene.objects[2];
    near(
        hit(after_path).stroke.as_ref().unwrap().matrix,
        [3., 0., 0., 2., 0., 0.],
    );
    assert_eq!(
        after_path.path.as_ref().unwrap().segments,
        vec![
            PathSegment::Move { to: [0., 0.] },
            PathSegment::Line { to: [10., 0.] }
        ]
    );
}

#[test]
fn fill_and_stroke_alpha_are_independent_and_q_restores_them() {
    let scene = scene(
        "q /NoFill gs 10 10 10 10 re B Q
        q /NoPaint gs 30 10 10 10 re B /Im Do Q
        50 10 10 10 re B",
    );
    assert!(scene.objects[0].visible);
    assert!(!hit(&scene.objects[0]).fill);
    assert!(hit(&scene.objects[0]).stroke.is_some());
    assert!(!scene.objects[1].visible);
    assert!(scene.objects[1].editable);
    assert!(!hit(&scene.objects[1]).fill);
    assert!(hit(&scene.objects[1]).stroke.is_none());
    assert!(!scene.objects[2].visible);
    assert!(scene.objects[2].editable);
    assert!(scene.objects[3].visible);
    assert!(hit(&scene.objects[3]).fill);
    assert!(hit(&scene.objects[3]).stroke.is_some());
}

#[test]
fn transparency_groups_apply_outer_alpha_and_reset_internal_alpha_constants() {
    let mut fixture = Fixture::new("q /NoFill gs /Form Do Q q /NoStroke gs /Form Do Q");
    let form = fixture
        .doc
        .get_object_mut(fixture.form)
        .unwrap()
        .as_stream_mut()
        .unwrap();
    form.dict
        .set("Group", dictionary! { "S" => "Transparency", "I" => true });
    form.set_content(b"0 0 10 10 re B".to_vec());
    let scene = fixture.open().object_scene(0).unwrap();
    assert_eq!(scene.objects.len(), 4);
    assert!(!scene.objects[0].visible);
    assert!(!scene.objects[1].visible);
    assert!(
        scene.objects[0].editable,
        "an invisible group's existing edit capabilities remain available"
    );
    assert!(scene.objects[2].visible);
    assert!(scene.objects[3].visible);
    assert!(hit(&scene.objects[3]).fill);
    assert!(
        hit(&scene.objects[3]).stroke.is_some(),
        "CA resets to one inside the group"
    );
}

#[test]
fn pooled_clip_graph_retains_even_odd_holes_and_graphics_state_restoration() {
    let scene = scene(
        "0 0 100 100 re 25 25 50 50 re W* n
        q 0 0 40 100 re W n 0 0 100 100 re f /Im Do Q
        0 0 100 100 re f*",
    );
    assert_eq!(scene.clips.len(), 2);
    assert!(scene.clips[0].even_odd);
    assert_eq!(scene.clips[0].segments.len(), 10);
    assert_eq!(scene.clips[0].parent, None);
    assert!(!scene.clips[1].even_odd);
    assert_eq!(scene.clips[1].parent, Some(0));
    assert_eq!(hit(&scene.objects[0]).clip_id, Some(1));
    assert_eq!(hit(&scene.objects[1]).clip_id, Some(1));
    assert_eq!(hit(&scene.objects[2]).clip_id, Some(0));
    assert!(scene.objects.iter().all(|o| !hit(o).approximate));
    assert_eq!(
        scene.objects[2].path.as_ref().unwrap().paint,
        PathPaint::FillEvenOdd
    );
}

#[test]
fn simultaneous_stroke_does_not_expand_the_following_clip() {
    let scene = scene("20 w 0 0 10 10 re W S q 20 0 0 20 -5 -5 cm /Im Do Q");
    assert_eq!(scene.clips.len(), 1);
    assert_eq!(
        hit(&scene.objects[0]).clip_id,
        None,
        "W applies after the simultaneous paint"
    );
    assert!(
        !scene.objects[0].editable,
        "the clipping path edit guard remains active"
    );
    assert_eq!(hit(&scene.objects[1]).clip_id, Some(0));
    near(scene.objects[1].bounds, [0., 0., 10., 10.]);
    assert_eq!(
        scene.clips[0].segments,
        vec![
            PathSegment::Move { to: [0., 0.] },
            PathSegment::Line { to: [10., 0.] },
            PathSegment::Line { to: [10., 10.] },
            PathSegment::Line { to: [0., 10.] },
            PathSegment::Close,
        ]
    );
}

#[test]
fn form_bbox_is_a_transformed_clip_and_normal_groups_have_no_painted_bbox() {
    let scene = scene("0 0 100 100 re W n q 2 0 0 2 20 30 cm /Form Do Q");
    assert_eq!(scene.objects.len(), 2);
    assert_eq!(scene.objects[0].kind, "form");
    assert_eq!(scene.objects[1].kind, "path");
    assert!(!hit(&scene.objects[0]).fill);
    assert!(hit(&scene.objects[0]).quads.is_empty());
    assert_eq!(hit(&scene.objects[0]).clip_id, Some(0));
    assert_eq!(hit(&scene.objects[1]).clip_id, Some(1));
    assert_eq!(scene.clips[1].parent, Some(0));
    assert_eq!(
        scene.clips[1].segments,
        vec![
            PathSegment::Move { to: [20., 30.] },
            PathSegment::Line { to: [40., 40.] },
            PathSegment::Line { to: [40., 60.] },
            PathSegment::Line { to: [20., 50.] },
            PathSegment::Close,
        ]
    );
    assert!(!hit(&scene.objects[1]).approximate);
}

#[test]
fn masks_are_explicit_approximations_without_decoding_image_pixels() {
    let mut fixture = Fixture::new("/Im Do q /Masked gs 10 10 10 10 re f Q 30 10 10 10 re f");
    let mask = fixture.doc.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => 2, "Height" => 2,
            "ColorSpace" => "DeviceGray", "BitsPerComponent" => 8, "Filter" => "FlateDecode"
        },
        b"deliberately invalid compressed image samples".to_vec(),
    ));
    fixture
        .doc
        .get_object_mut(fixture.image)
        .unwrap()
        .as_stream_mut()
        .unwrap()
        .dict
        .set("SMask", mask);
    let scene = fixture.open().object_scene(0).unwrap();
    assert!(hit(&scene.objects[0]).approximate);
    assert_eq!(hit(&scene.objects[0]).quads.len(), 1);
    assert!(hit(&scene.objects[1]).approximate);
    assert!(!hit(&scene.objects[2]).approximate);
}

#[test]
fn text_clip_remains_explicitly_approximate_and_keeps_movement_guards() {
    let scene = scene("BT /F1 20 Tf 7 Tr 10 20 Td (A) Tj ET 0 0 50 50 re f");
    assert_eq!(
        scene.objects.len(),
        1,
        "clipping-only text paints no selectable ink"
    );
    let object = &scene.objects[0];
    assert!(hit(object).approximate);
    assert!(object.clipped);
    assert!(!object.capabilities.copy);
    assert!(!object.capabilities.duplicate);
    assert!(!object.capabilities.arrange);
}

#[test]
fn clip_metadata_depth_budget_is_bounded_and_falls_back_explicitly() {
    let mut content = "0 0 100 100 re W n ".repeat(140);
    content.push_str("10 10 20 20 re f 40 10 20 20 re f");
    let scene = scene(&content);
    assert_eq!(scene.clips.len(), 128);
    assert_eq!(scene.clips.last().unwrap().parent, Some(126));
    assert!(scene
        .objects
        .iter()
        .all(|o| hit(o).clip_id == Some(127) && hit(o).approximate));
}

#[test]
fn glyph_budget_is_shared_across_text_objects_and_signals_incomplete_coverage() {
    let source = format!(
        "BT /F1 0.001 Tf ({}) Tj ET BT /F1 10 Tf 10 20 Td (B) Tj ET",
        "A".repeat(200_001)
    );
    let scene = scene(&source);
    assert_eq!(scene.objects.len(), 2);
    assert_eq!(hit(&scene.objects[0]).quads.len(), 200_000);
    assert!(hit(&scene.objects[0]).truncated);
    assert!(hit(&scene.objects[1]).quads.is_empty());
    assert!(hit(&scene.objects[1]).truncated);
    assert!(scene.objects.iter().all(|object| object.visible));
}

#[test]
fn empty_clip_records_cannot_bypass_the_scene_metadata_budget() {
    let content = format!("{} 0 0 100 100 re W n /Im Do", "q W n Q ".repeat(16_384));
    let scene = scene(&content);
    assert_eq!(scene.clips.len(), 16_384);
    assert!(scene.clips.iter().all(|clip| clip.segments.is_empty()));
    assert!(hit(&scene.objects[0]).approximate);
    assert_eq!(hit(&scene.objects[0]).clip_id, None);
    assert!(scene.objects[0].visible);
}

#[test]
fn oversized_path_geometry_requests_a_bounds_fallback_instead_of_an_empty_path() {
    let scene = scene(&format!("0 0 m {} S", "1 1 l ".repeat(10_000)));
    assert_eq!(scene.objects.len(), 1);
    let object = &scene.objects[0];
    assert!(object.path.is_none());
    assert!(object.editable);
    assert!(!object.capabilities.edit_path);
    assert!(hit(object).truncated);
    assert!(hit(object).approximate);
    assert!(hit(object).stroke.is_some());
}

#[test]
fn many_paints_share_one_clip_record_and_empty_clips_hide_content() {
    let scene = scene(&format!(
        "0 0 100 100 re W n {} W n /Im Do",
        "1 1 2 2 re f ".repeat(100)
    ));
    assert_eq!(scene.clips.len(), 2);
    assert!(scene.clips[1].segments.is_empty());
    assert_eq!(scene.objects.len(), 101);
    assert!(scene.objects[..100]
        .iter()
        .all(|o| hit(o).clip_id == Some(0)));
    assert!(!scene.objects[100].visible);
    assert_eq!(hit(&scene.objects[100]).clip_id, Some(1));
}

#[test]
fn recursive_forms_keep_an_explicit_atomic_approximation() {
    let mut fixture = Fixture::new("/Form Do");
    let form = fixture
        .doc
        .get_object_mut(fixture.form)
        .unwrap()
        .as_stream_mut()
        .unwrap();
    form.dict.set(
        "Resources",
        dictionary! { "XObject" => dictionary! { "Self" => fixture.form } },
    );
    form.set_content(b"/Self Do".to_vec());
    let scene = fixture.open().object_scene(0).unwrap();
    assert_eq!(scene.objects.len(), 2);
    assert!(hit(&scene.objects[0]).quads.is_empty());
    let atomic = &scene.objects[1];
    assert_eq!(hit(atomic).quads.len(), 1);
    assert!(hit(atomic).fill);
    assert!(hit(atomic).approximate);
    assert!(atomic
        .unsupported_reason
        .as_deref()
        .unwrap()
        .contains("recursive"));
}

#[test]
fn managed_text_frame_keeps_semantic_quad_instead_of_sparse_glyph_bounds() {
    let mut editor = Fixture::new("").open();
    editor
        .set_default_font(include_bytes!(
            "../../pdf-studio-document/assets/DejaVuSans.ttf"
        ))
        .unwrap();
    let frame = TextFrame {
        rect: [20., 30., 200., 100.],
        runs: vec![RichTextRun {
            text: "A B".into(),
            size: 12.,
            ..Default::default()
        }],
        alignment: TextAlignment::Start,
        direction: TextDirection::Auto,
        writing_mode: WritingMode::Horizontal,
        text_orientation: Default::default(),
        story_link: None,
        line_spacing: 1.2,
        paragraph_spacing: 0.,
        overflow: TextOverflow::Error,
    };
    editor
        .apply(&[Command::AddTextFrame { page: 0, frame }])
        .unwrap();
    let scene = editor.object_scene(0).unwrap();
    assert_eq!(scene.objects.len(), 1);
    let object = &scene.objects[0];
    assert!(object.text_frame.is_some());
    assert!(object.visible);
    assert_eq!(
        hit(object).quads,
        vec![[[20., 30.], [200., 30.], [200., 100.], [20., 100.]]]
    );
    assert!(hit(object).approximate);
}
