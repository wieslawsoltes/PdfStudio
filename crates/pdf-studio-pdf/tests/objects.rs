use lopdf::{content::Content, dictionary, Dictionary, Document, Object, ObjectId, Stream};
use pdf_studio_pdf::*;

fn bytes(doc: &mut Document) -> Vec<u8> {
    let mut bytes = vec![];
    doc.save_to(&mut bytes).unwrap();
    bytes
}
fn fixture(content: &str) -> (Vec<u8>, ObjectId, ObjectId) {
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let font=doc.add_object(dictionary!{"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"});
    let image=doc.add_object(Stream::new(dictionary!{"Type"=>"XObject","Subtype"=>"Image","Width"=>2,"Height"=>2,"ColorSpace"=>"DeviceRGB","BitsPerComponent"=>8},vec![255,0,0,0,255,0,0,0,255,255,255,0]));
    let inner=doc.add_object(Stream::new(dictionary!{"Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),20.into(),20.into()],"Resources"=>Dictionary::new()},b"0.2 0.3 0.8 rg 0 0 20 20 re f".to_vec()));
    let form=doc.add_object(Stream::new(dictionary!{"Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),100.into(),100.into()],"Resources"=>dictionary!{"XObject"=>dictionary!{"Inner"=>inner,"Im"=>image}}},b"q 1 0 0 1 10 10 cm /Inner Do Q q 40 0 0 30 50 50 cm /Im Do Q".to_vec()));
    let resources=doc.add_object(dictionary!{"Font"=>dictionary!{"F1"=>font},"XObject"=>dictionary!{"Im"=>image,"Group"=>form}});
    let stream = doc.add_object(Stream::new(Dictionary::new(), content.as_bytes().to_vec()));
    let first=doc.add_object(dictionary!{"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),600.into(),800.into()],"Contents"=>stream,"Resources"=>resources});
    let second_stream = doc.add_object(Stream::new(
        Dictionary::new(),
        b"q 50 0 0 40 200 200 cm /Im Do Q".to_vec(),
    ));
    let second=doc.add_object(dictionary!{"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![(-20).into(),(-10).into(),580.into(),790.into()],"Contents"=>second_stream,"Resources"=>resources,"Rotate"=>90,"UserUnit"=>1.25});
    doc.objects.insert(pages,dictionary!{"Type"=>"Pages","Kids"=>vec![Object::Reference(first),Object::Reference(second)],"Count"=>2}.into());
    let catalog=doc.add_object(dictionary!{"Type"=>"Catalog","Pages"=>pages,"VendorData"=>Object::string_literal("keep opaque catalog data")});
    doc.trailer.set("Root", catalog);
    (bytes(&mut doc), image, form)
}
fn open(content: &str) -> PdfEditor {
    PdfEditor::open(&fixture(content).0, OpenOptions::default()).unwrap()
}
fn target(object: &PageObject) -> ObjectTarget {
    ObjectTarget {
        id: object.id.clone(),
        fingerprint: object.fingerprint.clone(),
    }
}
fn apply(editor: &mut PdfEditor, objects: &[PageObject], edit: ObjectEdit) -> EditOutcome {
    editor
        .apply(&[Command::EditObjects {
            page: 0,
            targets: objects.iter().map(target).collect(),
            edit,
        }])
        .unwrap()
        .remove(0)
}
fn selected(editor: &PdfEditor, outcome: &EditOutcome) -> Vec<PageObject> {
    editor
        .objects(0)
        .unwrap()
        .into_iter()
        .filter(|o| outcome.object_ids.contains(&o.id))
        .collect()
}
fn near(actual: Rect, expected: Rect) {
    for (a, e) in actual.into_iter().zip(expected) {
        assert!((a - e).abs() < 0.05, "{actual:?} != {expected:?}");
    }
}
fn load(editor: &PdfEditor) -> Document {
    Document::load_mem(&editor.save().unwrap()).unwrap()
}

#[test]
fn inventory_uses_paint_occurrences_and_expands_shared_forms() {
    let editor=open("BT /F1 20 Tf 1 0 0 1 50 700 Tm (First) Tj ET q 80 0 0 60 40 500 cm /Im Do Q q 80 0 0 60 200 500 cm /Im Do Q 0.2 0.4 0.7 rg 50 300 100 60 re f q 1 0 0 1 300 200 cm /Group Do Q q 1 0 0 1 300 400 cm /Group Do Q");
    let objects = editor.objects(0).unwrap();
    let images = objects
        .iter()
        .filter(|o| o.kind == "image" && o.depth == 0)
        .collect::<Vec<_>>();
    assert_eq!(images.len(), 2);
    assert_ne!(images[0].id, images[1].id);
    near(images[0].bounds, [40., 500., 120., 560.]);
    near(images[1].bounds, [200., 500., 280., 560.]);
    assert_eq!(objects.iter().filter(|o| o.kind == "text").count(), 1);
    assert_eq!(
        objects
            .iter()
            .filter(|o| o.depth == 2 && o.kind == "path")
            .count(),
        2
    );
    assert!(objects.iter().all(|o| o.editable));
    assert!(objects
        .iter()
        .all(|o| o.bounds[0] < o.bounds[2] && o.bounds[1] < o.bounds[3]));
}

#[test]
fn transforms_are_simultaneous_and_return_exact_new_selections() {
    let mut editor = open("q 80 0 0 60 40 500 cm /Im Do Q q 80 0 0 60 200 500 cm /Im Do Q");
    let original = editor.objects(0).unwrap();
    let second_page = editor.objects(1).unwrap()[0].bounds;
    let transforms = original
        .iter()
        .enumerate()
        .map(|(i, o)| ObjectTransform {
            id: o.id.clone(),
            matrix: [1., 0., 0., 1., 10. + i as f32 * 20., -25.],
        })
        .collect();
    let outcome = apply(
        &mut editor,
        &original,
        ObjectEdit::TransformEach { transforms },
    );
    let selection = selected(&editor, &outcome);
    assert_eq!(selection.len(), 2);
    near(selection[0].bounds, [50., 475., 130., 535.]);
    near(selection[1].bounds, [230., 475., 310., 535.]);
    near(editor.objects(1).unwrap()[0].bounds, second_page);
    assert!(editor
        .apply(&[Command::EditObjects {
            page: 0,
            targets: vec![target(&original[0])],
            edit: ObjectEdit::Delete
        }])
        .is_err());
    let reopened = PdfEditor::open(&editor.save().unwrap(), OpenOptions::default()).unwrap();
    assert_eq!(
        reopened
            .objects(0)
            .unwrap()
            .iter()
            .map(|o| &o.id)
            .collect::<Vec<_>>(),
        editor
            .objects(0)
            .unwrap()
            .iter()
            .map(|o| &o.id)
            .collect::<Vec<_>>()
    );
}

#[test]
fn moving_and_deleting_text_preserves_following_inherited_font_state() {
    let source="BT /F1 24 Tf 1 0 0 1 50 700 Tm [(First) -80 ( block)] TJ ET BT 1 0 0 1 50 650 Tm (Second block) Tj ET";
    let mut editor = open(source);
    let old = editor.objects(0).unwrap();
    let outcome = apply(
        &mut editor,
        &[old[0].clone()],
        ObjectEdit::Transform {
            matrix: [1., 0., 0., 1., 40., -20.],
        },
    );
    let after = editor.objects(0).unwrap();
    assert_eq!(after.len(), 2);
    near(after[1].bounds, old[1].bounds);
    assert_eq!(after[1].font_size, Some(24.));
    assert_eq!(
        selected(&editor, &outcome)[0].text.as_deref(),
        Some("First block")
    );
    let moved = selected(&editor, &outcome);
    apply(&mut editor, &moved, ObjectEdit::Delete);
    let remaining = editor.objects(0).unwrap();
    assert_eq!(remaining.len(), 1);
    near(remaining[0].bounds, old[1].bounds);
    assert_eq!(remaining[0].font_size, Some(24.));
    let extracted = load(&editor).extract_text(&[1]).unwrap();
    assert!(!extracted.contains("First"));
    assert!(extracted.contains("Second block"));
}

#[test]
fn replacement_embeds_unicode_font_and_retains_other_text_positions() {
    let mut editor=open("BT /F1 18 Tf 1 0 0 1 50 700 Tm (Replace this) Tj ET BT 1 0 0 1 50 650 Tm (Keep this) Tj ET");
    editor
        .set_default_font(include_bytes!(
            "../../pdf-studio-document/assets/DejaVuSans.ttf"
        ))
        .unwrap();
    let old = editor.objects(0).unwrap();
    let outcome = apply(
        &mut editor,
        &[old[0].clone()],
        ObjectEdit::ReplaceText {
            text: "Zażółć gęślą\nSecond line".into(),
            size: 22.,
            color: [0.1, 0.2, 0.8],
        },
    );
    let selected = selected(&editor, &outcome);
    assert_eq!(selected.len(), 1);
    assert_eq!(
        selected[0].text.as_deref(),
        Some("Zażółć gęślą\nSecond line")
    );
    let all = editor.objects(0).unwrap();
    near(all.last().unwrap().bounds, old[1].bounds);
    assert_eq!(all.last().unwrap().font_size, Some(18.));
    let extracted = load(&editor).extract_text(&[1]).unwrap();
    assert!(extracted.contains("Zażółć"));
    assert!(extracted.contains("Keep this"));
    assert!(!extracted.contains("Replace this"));
}

#[test]
fn a_nested_form_child_edit_clones_only_its_occurrence() {
    let (source, _, form_id) =
        fixture("q 1 0 0 1 50 200 cm /Group Do Q q 1 0 0 1 300 200 cm /Group Do Q");
    let original = Document::load_mem(&source)
        .unwrap()
        .get_object(form_id)
        .unwrap()
        .as_stream()
        .unwrap()
        .content
        .clone();
    let mut editor = PdfEditor::open(&source, OpenOptions::default()).unwrap();
    let nodes = editor.objects(0).unwrap();
    let leaves = nodes
        .iter()
        .filter(|o| o.depth == 2 && o.kind == "path")
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(leaves.len(), 2);
    let second = leaves[1].bounds;
    let outcome = apply(
        &mut editor,
        &[leaves[0].clone()],
        ObjectEdit::Transform {
            matrix: [1., 0., 0., 1., 8., 7.],
        },
    );
    let result = selected(&editor, &outcome);
    assert_eq!(result.len(), 1);
    near(result[0].bounds, [68., 217., 80., 230.]);
    let remaining = editor.objects(0).unwrap();
    assert!(remaining.iter().any(|o| o.depth == 2 && o.bounds == second));
    assert_eq!(
        load(&editor)
            .get_object(form_id)
            .unwrap()
            .as_stream()
            .unwrap()
            .content,
        original
    );
}

#[test]
fn rgba_replacement_keeps_alpha_and_other_image_occurrences() {
    let (source, image_id, _) =
        fixture("q 80 0 0 60 40 500 cm /Im Do Q q 80 0 0 60 200 500 cm /Im Do Q");
    let mut editor = PdfEditor::open(&source, OpenOptions::default()).unwrap();
    let objects = editor.objects(0).unwrap();
    let old_second = editor.objects(1).unwrap()[0].bounds;
    let result = editor
        .replace_object_rgba(0, &target(&objects[0]), 1, 1, &[20, 120, 220, 100])
        .unwrap();
    assert_eq!(selected(&editor, &result).len(), 1);
    let all = editor.objects(0).unwrap();
    assert_eq!(all.len(), 2);
    near(all[0].bounds, objects[0].bounds);
    near(all[1].bounds, objects[1].bounds);
    near(editor.objects(1).unwrap()[0].bounds, old_second);
    let document = load(&editor);
    assert_eq!(
        document
            .get_object(image_id)
            .unwrap()
            .as_stream()
            .unwrap()
            .content,
        vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0]
    );
    let mask = document
        .objects
        .values()
        .filter_map(|o| o.as_stream().ok())
        .find(|s| s.dict.get(b"ColorSpace").and_then(Object::as_name).ok() == Some(b"DeviceGray"))
        .unwrap();
    assert_eq!(mask.get_plain_content().unwrap(), vec![100]);
}

#[test]
fn duplicate_offsets_selected_content_and_keeps_extraction_unique() {
    let mut editor =
        open("BT /F1 16 Tf 1 0 0 1 50 700 Tm (One) Tj ET BT 1 0 0 1 50 650 Tm (Two) Tj ET");
    let first = editor.objects(0).unwrap()[0].clone();
    let outcome = apply(
        &mut editor,
        &[first.clone()],
        ObjectEdit::Duplicate {
            matrix: [1., 0., 0., 1., 100., -50.],
        },
    );
    let result = selected(&editor, &outcome);
    assert_eq!(result.len(), 1);
    near(
        result[0].bounds,
        [
            first.bounds[0] + 100.,
            first.bounds[1] - 50.,
            first.bounds[2] + 100.,
            first.bounds[3] - 50.,
        ],
    );
    assert_eq!(editor.objects(0).unwrap().len(), 3);
    let text = load(&editor).extract_text(&[1]).unwrap();
    assert_eq!(text.matches("One").count(), 2);
    assert_eq!(text.matches("Two").count(), 1);
}

#[test]
fn arrange_preserves_colors_clips_and_does_not_repeat_invisible_text() {
    let mut editor=open("BT /F1 16 Tf 1 0 0 1 50 700 Tm (Text once) Tj ET q 0 0 200 200 re W n 1 0 0 rg 20 20 100 100 re f Q q 0 0 1 rg 70 70 100 100 re f Q");
    let original = editor.objects(0).unwrap();
    let target = original.iter().find(|o| o.kind == "path").unwrap().clone();
    let outcome = apply(
        &mut editor,
        &[target.clone()],
        ObjectEdit::Arrange {
            position: ObjectOrder::Front,
        },
    );
    let all = editor.objects(0).unwrap();
    assert_eq!(all.len(), 3);
    near(all.last().unwrap().bounds, target.bounds);
    assert_eq!(all.last().unwrap().fill, Some([1., 0., 0.]));
    assert_eq!(selected(&editor, &outcome).len(), 1);
    let text = load(&editor).extract_text(&[1]).unwrap();
    assert_eq!(text.matches("Text once").count(), 1);
}

#[test]
fn clip_is_scoped_to_the_selected_image() {
    let mut editor = open("q 100 0 0 100 20 20 cm /Im Do Q q 100 0 0 100 200 20 cm /Im Do Q");
    let old = editor.objects(0).unwrap();
    let outcome = apply(
        &mut editor,
        &[old[0].clone()],
        ObjectEdit::Clip {
            rect: [40., 30., 80., 90.],
        },
    );
    near(selected(&editor, &outcome)[0].bounds, [40., 30., 80., 90.]);
    near(editor.objects(0).unwrap()[1].bounds, old[1].bounds);
}

#[test]
fn copying_nested_content_keeps_its_ancestral_state_and_only_that_leaf() {
    let mut editor = open("q 1 0 0 1 50 200 cm /Group Do Q");
    let objects = editor.objects(0).unwrap();
    let leaf = objects
        .iter()
        .find(|o| o.depth == 2 && o.kind == "path")
        .unwrap()
        .clone();
    let outcome = apply(
        &mut editor,
        &[leaf.clone()],
        ObjectEdit::CopyToPage {
            page: 1,
            matrix: [1., 0., 0., 1., 100., 50.],
            remove_original: false,
        },
    );
    let copied = editor.objects(1).unwrap();
    assert_eq!(outcome.object_ids.len(), 1);
    let paths = copied
        .iter()
        .filter(|o| o.kind == "path")
        .collect::<Vec<_>>();
    assert_eq!(paths.len(), 1);
    near(paths[0].bounds, [160., 260., 180., 280.]);
    assert_eq!(copied.iter().filter(|o| o.kind == "image").count(), 1);
    assert_eq!(editor.objects(0).unwrap().len(), objects.len());
    assert_eq!(
        load(&editor)
            .catalog()
            .unwrap()
            .get(b"VendorData")
            .unwrap()
            .as_str()
            .unwrap(),
        b"keep opaque catalog data"
    );
}

#[test]
fn moving_between_pages_removes_only_the_source_occurrence() {
    let mut editor = open("q 100 0 0 100 20 20 cm /Im Do Q q 100 0 0 100 200 20 cm /Im Do Q");
    let original = editor.objects(0).unwrap();
    apply(
        &mut editor,
        &[original[0].clone()],
        ObjectEdit::CopyToPage {
            page: 1,
            matrix: [1., 0., 0., 1., 0., 0.],
            remove_original: true,
        },
    );
    assert_eq!(editor.objects(0).unwrap().len(), 1);
    assert_eq!(
        editor
            .objects(1)
            .unwrap()
            .iter()
            .filter(|o| o.kind == "image")
            .count(),
        2
    );
}

#[test]
fn failed_multi_command_and_bad_transform_are_atomic() {
    let mut editor = open("0 0 100 80 re f 200 0 100 80 re f");
    let original = editor.objects(0).unwrap();
    let before = editor.save().unwrap();
    let bad = ObjectEdit::TransformEach {
        transforms: vec![
            ObjectTransform {
                id: original[0].id.clone(),
                matrix: [1., 0., 0., 1., 10., 0.],
            },
            ObjectTransform {
                id: original[1].id.clone(),
                matrix: [0., 0., 0., 0., 0., 0.],
            },
        ],
    };
    assert!(editor
        .apply(&[Command::EditObjects {
            page: 0,
            targets: original.iter().map(target).collect(),
            edit: bad
        }])
        .is_err());
    assert_eq!(editor.save().unwrap(), before);
    assert!(editor
        .apply(&[
            Command::EditObjects {
                page: 0,
                targets: vec![target(&original[0])],
                edit: ObjectEdit::Delete
            },
            Command::EditObjects {
                page: 0,
                targets: vec![target(&original[1])],
                edit: ObjectEdit::Delete
            }
        ])
        .is_err());
    assert_eq!(editor.save().unwrap(), before);
}

#[test]
fn text_clipping_and_ancestor_overlap_are_explicitly_rejected() {
    let mut editor = open("BT /F1 20 Tf 4 Tr 1 0 0 1 20 20 Tm (Clip) Tj ET 0 0 200 200 re f");
    let objects = editor.objects(0).unwrap();
    assert!(!objects[0].editable);
    let before = editor.save().unwrap();
    assert!(editor
        .apply(&[Command::EditObjects {
            page: 0,
            targets: vec![target(&objects[0])],
            edit: ObjectEdit::Delete
        }])
        .is_err());
    assert_eq!(editor.save().unwrap(), before);
    let mut editor = open("/Group Do");
    let objects = editor.objects(0).unwrap();
    assert!(editor
        .apply(&[Command::EditObjects {
            page: 0,
            targets: vec![target(&objects[0]), target(&objects[1])],
            edit: ObjectEdit::Delete
        }])
        .is_err());
}

#[test]
fn standard_bold_times_and_courier_fonts_have_real_metrics() {
    for name in [
        "Helvetica-Bold",
        "Times-Roman",
        "Times-Italic",
        "Courier-Bold",
    ] {
        let (source, _, _) = fixture("BT /F1 20 Tf 1 0 0 1 20 20 Tm (Wi) Tj ET");
        let mut doc = Document::load_mem(&source).unwrap();
        let font = doc
            .objects
            .values_mut()
            .find_map(|o| {
                o.as_dict_mut()
                    .ok()
                    .filter(|d| d.get(b"Type").and_then(Object::as_name).ok() == Some(b"Font"))
            })
            .unwrap();
        font.set("BaseFont", Object::Name(name.as_bytes().to_vec()));
        let editor = PdfEditor::open(&bytes(&mut doc), OpenOptions::default()).unwrap();
        let object = &editor.objects(0).unwrap()[0];
        assert!(object.editable, "{name}: {:?}", object.unsupported_reason);
        assert!(object.bounds[2] > object.bounds[0] + 10.);
    }
}

#[test]
fn thin_stroked_lines_and_bezier_hulls_have_finite_nonzero_bounds() {
    let editor = open("2 w 10 20 m 100 20 l S 30 40 m 30 80 l S 10 10 m 30 200 100 -50 130 40 c S");
    let objects = editor.objects(0).unwrap();
    assert_eq!(objects.len(), 3);
    near(objects[0].bounds, [9., 19., 101., 21.]);
    near(objects[1].bounds, [29., 39., 31., 81.]);
    assert!(objects[2].bounds.iter().all(|n| n.is_finite()));
    assert!(objects[2].bounds[1] <= -51. && objects[2].bounds[3] >= 201.);
}

#[test]
fn opacity_patch_overrides_internal_gs_and_leaves_later_objects_unchanged() {
    let (source, _, _) =
        fixture("BT /F1 20 Tf 1 0 0 1 20 20 Tm /Half gs (Text) Tj ET 100 100 20 20 re f");
    let mut doc = Document::load_mem(&source).unwrap();
    let page = doc.get_pages()[&1];
    let res = doc
        .get_dictionary(page)
        .unwrap()
        .get(b"Resources")
        .unwrap()
        .as_reference()
        .unwrap();
    doc.get_dictionary_mut(res).unwrap().set(
        "ExtGState",
        dictionary! {"Half"=>dictionary!{"ca"=>0.5,"CA"=>0.5}},
    );
    let mut editor = PdfEditor::open(&bytes(&mut doc), OpenOptions::default()).unwrap();
    let old = editor.objects(0).unwrap();
    let out = apply(
        &mut editor,
        &[old[0].clone()],
        ObjectEdit::Style {
            fill: None,
            stroke: None,
            stroke_width: None,
            opacity: Some(0.8),
        },
    );
    assert!((selected(&editor, &out)[0].opacity - 0.8).abs() < 0.01);
    assert!((editor.objects(0).unwrap()[1].opacity - 0.5).abs() < 0.01);
    let page = load(&editor);
    let data = page.get_page_content(page.get_pages()[&1]);
    assert!(Content::decode_strict(&data).is_ok());
}

#[test]
fn added_rgba_image_is_an_editable_transparent_content_object() {
    let mut editor = open("");
    let outcome = editor
        .add_rgba(0, [20., 30., 80., 90.], 1, 1, &[20, 30, 40, 128])
        .unwrap();
    let object = &selected(&editor, &outcome)[0];
    near(object.bounds, [20., 30., 80., 90.]);
    assert!(object.capabilities.replace_image);
    assert!(editor
        .add_rgba(0, [0., 0., 1., 1.], 1, 1, &[0, 0, 0])
        .is_err());
}

#[test]
fn moving_a_cropped_object_moves_its_own_clipping_path() {
    let mut editor = open("q 100 0 0 100 20 20 cm /Im Do Q");
    let first = editor.objects(0).unwrap()[0].clone();
    let cropped = apply(
        &mut editor,
        &[first],
        ObjectEdit::Clip {
            rect: [40., 30., 80., 90.],
        },
    );
    let selected = selected(&editor, &cropped);
    let moved = apply(
        &mut editor,
        &selected,
        ObjectEdit::Transform {
            matrix: [1., 0., 0., 1., 100., 50.],
        },
    );
    let after = editor.objects(0).unwrap();
    assert_eq!(moved.object_ids.len(), 1);
    assert_eq!(after.len(), 1);
    near(after[0].bounds, [140., 80., 180., 140.]);
    let rotated = apply(
        &mut editor,
        &after,
        ObjectEdit::Transform {
            matrix: [0., 1., -1., 0., 300., 0.],
        },
    );
    let after = editor.objects(0).unwrap();
    assert_eq!(rotated.object_ids.len(), 1);
    near(after[0].bounds, [160., 140., 220., 180.]);
}

#[test]
fn fully_clipped_paint_is_not_an_interactive_target() {
    let editor = open("0 0 20 20 re W n 100 100 20 20 re f");
    let object = &editor.objects(0).unwrap()[0];
    assert!(!object.visible);
    assert!(!object.editable);
    assert!(!object.capabilities.transform);
    assert!(object
        .unsupported_reason
        .as_deref()
        .unwrap()
        .contains("clipping"));
}

#[test]
fn replacing_a_transformed_cropped_image_retains_its_geometry_and_clip() {
    let mut editor = open("q 100 0 0 100 20 20 cm /Im Do Q");
    let first = editor.objects(0).unwrap()[0].clone();
    let cropped = apply(
        &mut editor,
        &[first],
        ObjectEdit::Clip {
            rect: [40., 30., 80., 90.],
        },
    );
    let chosen = selected(&editor, &cropped);
    let moved = apply(
        &mut editor,
        &chosen,
        ObjectEdit::Transform {
            matrix: [1., 0., 0., 1., 100., 50.],
        },
    );
    let selected_before = selected(&editor, &moved);
    let result = editor
        .replace_object_rgba(0, &target(&selected_before[0]), 1, 1, &[0, 255, 0, 200])
        .unwrap();
    let after = selected(&editor, &result);
    assert_eq!(after.len(), 1);
    near(after[0].bounds, selected_before[0].bounds);
}

#[test]
fn replacing_cropped_text_retains_its_owned_clip() {
    let mut editor = open("BT /F1 20 Tf 1 0 0 1 20 100 Tm (Long text) Tj ET");
    let first = editor.objects(0).unwrap()[0].clone();
    let clipped = apply(
        &mut editor,
        &[first],
        ObjectEdit::Clip {
            rect: [20., 90., 60., 120.],
        },
    );
    let before = selected(&editor, &clipped);
    let result = apply(
        &mut editor,
        &before,
        ObjectEdit::ReplaceText {
            text: "Changed text".into(),
            size: 20.,
            color: [0., 0., 0.],
        },
    );
    near(selected(&editor, &result)[0].bounds, [20., 95., 60., 120.]);
}

#[test]
fn transformed_duplicates_remain_independently_editable_and_deletable() {
    for content in [
        "BT /F1 20 Tf 1 0 0 1 20 100 Tm (One object) Tj ET",
        "q 100 0 0 100 20 20 cm /Im Do Q",
        "20 20 100 100 re f",
    ] {
        let mut editor = open(content);
        let original = editor.objects(0).unwrap();
        let moved = apply(
            &mut editor,
            &original,
            ObjectEdit::Transform {
                matrix: [1., 0., 0., 1., 30., 40.],
            },
        );
        let moved = selected(&editor, &moved);
        let original_bounds = moved[0].bounds;
        let duplicate = apply(
            &mut editor,
            &moved,
            ObjectEdit::Duplicate {
                matrix: [1., 0., 0., 1., 150., 0.],
            },
        );
        let duplicated = selected(&editor, &duplicate);
        assert_eq!(duplicated.len(), 1);
        assert_eq!(editor.objects(0).unwrap().len(), 2);
        let edited_duplicate = apply(
            &mut editor,
            &duplicated,
            ObjectEdit::Transform {
                matrix: [1., 0., 0., 1., 0., 50.],
            },
        );
        let remaining_original = editor
            .objects(0)
            .unwrap()
            .into_iter()
            .filter(|object| !edited_duplicate.object_ids.contains(&object.id))
            .collect::<Vec<_>>();
        assert_eq!(remaining_original.len(), 1);
        near(remaining_original[0].bounds, original_bounds);
        apply(&mut editor, &remaining_original, ObjectEdit::Delete);
        let survivor = editor.objects(0).unwrap();
        assert_eq!(survivor.len(), 1);
        near(
            survivor[0].bounds,
            [
                original_bounds[0] + 150.,
                original_bounds[1] + 50.,
                original_bounds[2] + 150.,
                original_bounds[3] + 50.,
            ],
        );
        let reopened = PdfEditor::open(&editor.save().unwrap(), OpenOptions::default()).unwrap();
        assert_eq!(reopened.objects(0).unwrap().len(), 1);
        apply(&mut editor, &survivor, ObjectEdit::Delete);
        assert!(editor.objects(0).unwrap().is_empty());
    }
}

#[test]
fn forms_inherit_resolved_fonts_even_when_local_resources_shadow_the_name() {
    for shadow in [false, true] {
        let (input, _, form_id) = fixture("/F1 20 Tf /Group Do");
        let mut doc = Document::load_mem(&input).unwrap();
        let courier = doc.add_object(dictionary! {
            "Type"=>"Font", "Subtype"=>"Type1", "BaseFont"=>"Courier",
            "Encoding"=>"WinAnsiEncoding"
        });
        let mut form = doc
            .get_object(form_id)
            .unwrap()
            .as_stream()
            .unwrap()
            .clone();
        form.content = b"BT 1 0 0 1 10 20 Tm (MMMM) Tj ET".to_vec().into();
        form.dict.set("Length", form.content.len() as i64);
        form.dict.set(
            "Resources",
            if shadow {
                dictionary! {"Font"=>dictionary! {"F1"=>courier}}
            } else {
                Dictionary::new()
            },
        );
        doc.objects.insert(form_id, form.into());
        let mut editor = PdfEditor::open(&bytes(&mut doc), OpenOptions::default()).unwrap();
        let text = editor
            .objects(0)
            .unwrap()
            .into_iter()
            .find(|object| object.kind == "text")
            .unwrap();
        near(text.bounds, [10., 15., 76.64, 40.]);
        let moved = apply(
            &mut editor,
            &[text],
            ObjectEdit::Transform {
                matrix: [1., 0., 0., 1., 5., 5.],
            },
        );
        let text = selected(&editor, &moved);
        assert_eq!(text.len(), 1);
        near(text[0].bounds, [15., 20., 81.64, 45.]);
    }
}

#[test]
fn extgstate_font_objects_are_inherited_and_outlined_text_width_is_editable() {
    let (input, _, _) = fixture(
        "/GS gs BT 1 Tr 1 0 0 1 20 100 Tm (Outline) Tj ET BT 1 0 0 1 20 50 Tm (Keep) Tj ET",
    );
    let mut doc = Document::load_mem(&input).unwrap();
    let page = doc.get_pages()[&1];
    let res_id = doc
        .get_dictionary(page)
        .unwrap()
        .get(b"Resources")
        .unwrap()
        .as_reference()
        .unwrap();
    let font = doc
        .get_dictionary(res_id)
        .unwrap()
        .get(b"Font")
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"F1")
        .unwrap()
        .clone();
    let gs =
        doc.add_object(dictionary! {"Type"=>"ExtGState", "Font"=>vec![font, 20.into()], "LW"=>2});
    doc.get_dictionary_mut(res_id)
        .unwrap()
        .set("ExtGState", dictionary! {"GS"=>gs});
    let mut editor = PdfEditor::open(&bytes(&mut doc), OpenOptions::default()).unwrap();
    let before = editor.objects(0).unwrap();
    assert_eq!(before[0].font_size, Some(20.));
    let styled = apply(
        &mut editor,
        &[before[0].clone()],
        ObjectEdit::Style {
            fill: None,
            stroke: None,
            stroke_width: Some(7.),
            opacity: None,
        },
    );
    assert_eq!(selected(&editor, &styled)[0].stroke_width, 7.);
    let after = editor.objects(0).unwrap();
    assert_eq!(after[1].stroke_width, 2.);
    near(after[1].bounds, before[1].bounds);
}

#[test]
fn an_unsupported_inline_image_prevents_rewriting_unrelated_paints() {
    let input = fixture("20 20 100 100 re f q BI /W 1 /H 1 /BPC 1 /CS /G /F /CCF ID abc EI Q").0;
    let editor = PdfEditor::open(&input, OpenOptions::default()).unwrap();
    let error = editor.objects(0).unwrap_err().to_string();
    assert!(error.contains("inline image"), "{error}");
    assert_eq!(editor.save().unwrap(), input);
}

#[test]
fn transformed_form_duplicates_remain_separate_occurrences() {
    let mut editor = open("q 1 0 0 1 40 100 cm /Group Do Q");
    let root = editor
        .objects(0)
        .unwrap()
        .into_iter()
        .filter(|o| o.depth == 0)
        .collect::<Vec<_>>();
    let moved = apply(
        &mut editor,
        &root,
        ObjectEdit::Transform {
            matrix: [1., 0., 0., 1., 20., 30.],
        },
    );
    let moved = selected(&editor, &moved);
    let duplicate = apply(
        &mut editor,
        &moved,
        ObjectEdit::Duplicate {
            matrix: [1., 0., 0., 1., 200., 0.],
        },
    );
    let duplicate = selected(&editor, &duplicate);
    assert_eq!(duplicate.len(), 1);
    assert_eq!(
        editor
            .objects(0)
            .unwrap()
            .iter()
            .filter(|o| o.depth == 0)
            .count(),
        2
    );
    apply(&mut editor, &duplicate, ObjectEdit::Delete);
    let after = editor.objects(0).unwrap();
    assert_eq!(after.iter().filter(|o| o.depth == 0).count(), 1);
    assert_eq!(after.iter().filter(|o| o.kind == "image").count(), 1);
    near(after[0].bounds, moved[0].bounds);
}

#[test]
fn copied_small_images_and_text_have_paint_bounds_without_tightening_form_bbox() {
    for content in [
        "q 40 0 0 30 20 40 cm /Im Do Q",
        "BT /F1 20 Tf 1 0 0 1 20 100 Tm (Small text) Tj ET",
    ] {
        let mut editor = open(content);
        let source = editor.objects(0).unwrap()[0].clone();
        let outcome = apply(
            &mut editor,
            &[source.clone()],
            ObjectEdit::CopyToPage {
                page: 1,
                matrix: [1., 0., 0., 1., 35., 25.],
                remove_original: false,
            },
        );
        let copies = editor.objects(1).unwrap();
        let copy = copies
            .iter()
            .find(|o| outcome.object_ids.contains(&o.id))
            .unwrap();
        assert_eq!(copy.kind, "form");
        near(
            copy.bounds,
            [
                source.bounds[0] + 35.,
                source.bounds[1] + 25.,
                source.bounds[2] + 35.,
                source.bounds[3] + 25.,
            ],
        );
        let child = copies
            .iter()
            .find(|o| o.parent_id.as_deref() == Some(&copy.id))
            .unwrap();
        near(copy.bounds, child.bounds);
        let saved = load(&editor);
        let page = saved.get_dictionary(saved.get_pages()[&2]).unwrap();
        let resources = page.get(b"Resources").unwrap().as_dict().unwrap();
        let objects = resources.get(b"XObject").unwrap().as_dict().unwrap();
        let form_id = objects
            .get(copy.resource_name.as_ref().unwrap().as_bytes())
            .unwrap()
            .as_reference()
            .unwrap();
        let form = saved.get_object(form_id).unwrap().as_stream().unwrap();
        // This stays a generous source-page clip. Selection geometry must not
        // become a new destructive clipping box around estimated glyph bounds.
        assert_eq!(
            form.dict.get(b"BBox").unwrap(),
            &Object::Array(vec![
                Object::Real(0.),
                Object::Real(0.),
                Object::Real(600.),
                Object::Real(800.)
            ])
        );
        let reopened = PdfEditor::open(&editor.save().unwrap(), OpenOptions::default()).unwrap();
        let after = reopened.objects(1).unwrap();
        let after = after.iter().find(|o| o.id == copy.id).unwrap();
        near(after.bounds, copy.bounds);
        near(editor.objects(0).unwrap()[0].bounds, source.bounds);
    }
}

#[test]
fn nested_form_bounds_use_visible_descendants_and_retain_ancestor_clips() {
    let (input, _, form_id) = fixture("q 1 0 0 1 50 200 cm /Group Do Q");
    let mut doc = Document::load_mem(&input).unwrap();
    let form = doc
        .get_object_mut(form_id)
        .unwrap()
        .as_stream_mut()
        .unwrap();
    let bbox = Object::Array(vec![0.into(), 0.into(), 70.into(), 70.into()]);
    form.dict.set("BBox", bbox.clone());
    let content = form.content.clone();
    let input = bytes(&mut doc);
    let mut editor = PdfEditor::open(&input, OpenOptions::default()).unwrap();
    let objects = editor.objects(0).unwrap();
    let group = objects.iter().find(|o| o.depth == 0).unwrap();
    near(group.bounds, [60., 210., 120., 270.]);
    let nested = objects
        .iter()
        .find(|o| o.depth == 1 && o.kind == "form")
        .unwrap();
    near(nested.bounds, [60., 210., 80., 230.]);
    let image = objects.iter().find(|o| o.kind == "image").unwrap();
    near(image.bounds, [100., 250., 120., 270.]);
    assert_eq!(editor.save().unwrap(), input);
    let outcome = apply(
        &mut editor,
        &[group.clone()],
        ObjectEdit::Transform {
            matrix: [1., 0., 0., 1., 20., 30.],
        },
    );
    near(
        selected(&editor, &outcome)[0].bounds,
        [80., 240., 140., 300.],
    );
    let saved = load(&editor);
    let form = saved.get_object(form_id).unwrap().as_stream().unwrap();
    assert_eq!(form.dict.get(b"BBox").unwrap(), &bbox);
    assert_eq!(form.content, content);
}

#[test]
fn form_bounds_retain_bbox_for_uncertain_or_unexpanded_content() {
    for source in [
        "10 10 5 5 re f VendorPaint",
        "BT /Unknown 10 Tf 1 0 0 1 10 20 Tm (Unknown metrics) Tj ET",
    ] {
        let (input, _, form_id) = fixture("/Group Do");
        let mut doc = Document::load_mem(&input).unwrap();
        let font = doc.add_object(dictionary! {
            "Type"=>"Font", "Subtype"=>"Type1", "BaseFont"=>"NoKnownMetrics",
            "Encoding"=>"WinAnsiEncoding"
        });
        let form = doc
            .get_object_mut(form_id)
            .unwrap()
            .as_stream_mut()
            .unwrap();
        form.content = source.as_bytes().to_vec().into();
        form.dict.set("Length", form.content.len() as i64);
        form.dict.set(
            "Resources",
            dictionary! {"Font"=>dictionary! {"Unknown"=>font}},
        );
        let input = bytes(&mut doc);
        let editor = PdfEditor::open(&input, OpenOptions::default()).unwrap();
        near(editor.objects(0).unwrap()[0].bounds, [0., 0., 100., 100.]);
        assert_eq!(editor.save().unwrap(), input);
    }
    let (input, _, form_id) = fixture("/Group Do");
    let mut doc = Document::load_mem(&input).unwrap();
    let mut next = doc.add_object(Stream::new(dictionary! {
        "Type"=>"XObject", "Subtype"=>"Form", "BBox"=>vec![0.into(),0.into(),100.into(),100.into()],
        "Resources"=>Dictionary::new()
    }, b"10 10 5 5 re f".to_vec()));
    // Group + 23 wrappers + leaf reaches the 24-level inspection cutoff while
    // remaining within the independent resource-reference nesting limit.
    for _ in 0..23 {
        next = doc.add_object(Stream::new(dictionary! {
            "Type"=>"XObject", "Subtype"=>"Form", "BBox"=>vec![0.into(),0.into(),100.into(),100.into()],
            "Resources"=>dictionary! {"XObject"=>dictionary! {"Next"=>next}}
        }, b"/Next Do".to_vec()));
    }
    let form = doc
        .get_object_mut(form_id)
        .unwrap()
        .as_stream_mut()
        .unwrap();
    form.content = b"/Next Do".to_vec().into();
    form.dict.set("Length", form.content.len() as i64);
    form.dict.set(
        "Resources",
        dictionary! {"XObject"=>dictionary! {"Next"=>next}},
    );
    let input = bytes(&mut doc);
    let editor = PdfEditor::open(&input, OpenOptions::default()).unwrap();
    let objects = editor.objects(0).unwrap();
    near(objects[0].bounds, [0., 0., 100., 100.]);
    assert!(objects.iter().any(|o| o
        .unsupported_reason
        .as_deref()
        .is_some_and(|r| r.contains("depth"))));
    assert_eq!(editor.save().unwrap(), input);
}

#[test]
fn fully_scanned_empty_forms_are_not_interactive() {
    let (input, _, form_id) = fixture("/Group Do");
    let mut doc = Document::load_mem(&input).unwrap();
    let form = doc
        .get_object_mut(form_id)
        .unwrap()
        .as_stream_mut()
        .unwrap();
    form.content = b"q 0.5 0.2 0.1 rg Q".to_vec().into();
    form.dict.set("Length", form.content.len() as i64);
    let input = bytes(&mut doc);
    let editor = PdfEditor::open(&input, OpenOptions::default()).unwrap();
    let objects = editor.objects(0).unwrap();
    assert_eq!(objects.len(), 1);
    assert!(!objects[0].visible);
    assert!(!objects[0].editable);
    assert!(!objects[0].capabilities.transform);
    assert_eq!(editor.save().unwrap(), input);
}

#[test]
fn graphics_restore_keeps_live_text_and_text_line_matrices() {
    for (block, expected) in [
        (
            "BT /F1 20 Tf 1 0 0 1 20 100 Tm (A) Tj q (B) Tj Q (C) Tj ET",
            [20., 95., 61.12, 120.],
        ),
        (
            "BT /F1 20 Tf 1 0 0 1 20 100 Tm (A) Tj q /F1 40 Tf (B) Tj Q (C) Tj ET",
            [20., 90., 74.46, 140.],
        ),
        (
            "BT /F1 20 Tf 24 TL 1 0 0 1 20 100 Tm (A) Tj q 10 -30 Td (B) Tj Q T* (C) Tj ET",
            [20., 41., 44.44, 120.],
        ),
    ] {
        let content = format!("{block} BT 1 0 0 1 100 200 Tm (Untouched) Tj ET");
        let input = fixture(&content).0;
        let mut editor = PdfEditor::open(&input, OpenOptions::default()).unwrap();
        let before = editor.objects(0).unwrap();
        near(before[0].bounds, expected);
        assert_eq!(before[1].font_size, Some(20.));
        assert_eq!(editor.save().unwrap(), input);
        let moved = apply(
            &mut editor,
            &[before[0].clone()],
            ObjectEdit::Transform {
                matrix: [1., 0., 0., 1., 10., 5.],
            },
        );
        near(
            selected(&editor, &moved)[0].bounds,
            [
                expected[0] + 10.,
                expected[1] + 5.,
                expected[2] + 10.,
                expected[3] + 5.,
            ],
        );
        near(editor.objects(0).unwrap()[1].bounds, before[1].bounds);
        let saved = load(&editor);
        let operations = Content::decode_strict(&saved.get_page_content(saved.get_pages()[&1]))
            .unwrap()
            .operations;
        assert_eq!(operations.iter().filter(|o| o.operator == "Tj").count(), 4);
    }
}

#[test]
fn shading_uses_page_clip_fallback_without_shrinking_off_crop_object_geometry() {
    let source = "/Sh sh q 20 20 30 40 re W n /Sh sh Q q 40 0 0 30 550 700 cm /Im Do Q /Group Do";
    let (input, _, form_id) = fixture(source);
    let mut doc = Document::load_mem(&input).unwrap();
    let function = doc.add_object(dictionary! {
        "FunctionType"=>2, "Domain"=>vec![0.into(), 1.into()],
        "C0"=>vec![0.into(),0.into(),0.into()], "C1"=>vec![1.into(),1.into(),1.into()], "N"=>1
    });
    let shading = doc.add_object(dictionary! {
        "ShadingType"=>2, "ColorSpace"=>"DeviceRGB", "Coords"=>vec![0.into(),0.into(),600.into(),800.into()],
        "Function"=>function, "Extend"=>vec![true.into(),true.into()]
    });
    let shading_before = doc.get_object(shading).unwrap().clone();
    let page_id = doc.get_pages()[&1];
    let page = doc.get_dictionary_mut(page_id).unwrap();
    page.set(
        "CropBox",
        vec![(-20).into(), 30.into(), 500.into(), 900.into()],
    );
    let content_id = page.get(b"Contents").unwrap().as_reference().unwrap();
    let resource_id = page.get(b"Resources").unwrap().as_reference().unwrap();
    doc.get_dictionary_mut(resource_id)
        .unwrap()
        .set("Shading", dictionary! {"Sh"=>shading});
    let form = doc
        .get_object_mut(form_id)
        .unwrap()
        .as_stream_mut()
        .unwrap();
    form.content = b"/Sh sh".to_vec().into();
    form.dict.set("Length", form.content.len() as i64);
    form.dict.set(
        "Resources",
        dictionary! {"Shading"=>dictionary! {"Sh"=>shading}},
    );
    let input = bytes(&mut doc);
    let mut editor = PdfEditor::open(&input, OpenOptions::default()).unwrap();
    let before = editor.objects(0).unwrap();
    let top = before
        .iter()
        .filter(|o| o.kind == "shading" && o.depth == 0)
        .collect::<Vec<_>>();
    near(top[0].bounds, [0., 30., 500., 800.]);
    near(top[1].bounds, [20., 20., 50., 60.]);
    let nested = before
        .iter()
        .find(|o| o.kind == "shading" && o.depth == 1)
        .unwrap();
    near(nested.bounds, [0., 0., 100., 100.]);
    let image = before.iter().find(|o| o.kind == "image").unwrap();
    near(image.bounds, [550., 700., 590., 730.]);
    assert!(image.visible && image.editable);
    assert_eq!(editor.save().unwrap(), input);
    apply(
        &mut editor,
        &[top[0].clone()],
        ObjectEdit::Transform {
            matrix: [1., 0., 0., 1., 10., 5.],
        },
    );
    let after = editor.objects(0).unwrap();
    near(
        after.iter().find(|o| o.kind == "image").unwrap().bounds,
        image.bounds,
    );
    let saved = load(&editor);
    assert_eq!(saved.get_object(shading).unwrap(), &shading_before);
    assert!(
        !saved.objects.contains_key(&content_id),
        "obsolete content is pruned from edited output"
    );
    assert_eq!(
        saved
            .get_object(form_id)
            .unwrap()
            .as_stream()
            .unwrap()
            .content,
        b"/Sh sh"
    );
    let operations = Content::decode_strict(&saved.get_page_content(page_id))
        .unwrap()
        .operations;
    assert_eq!(operations.iter().filter(|o| o.operator == "sh").count(), 2);
    assert_eq!(operations.iter().filter(|o| o.operator == "W").count(), 1);
}

#[test]
fn replacement_text_render_mode_remains_integer_after_state_replay() {
    let mut editor = open("BT /F1 20 Tf 1 0 0 1 20 100 Tm (Original) Tj ET");
    let original = editor.objects(0).unwrap();
    let replacement = apply(
        &mut editor,
        &original,
        ObjectEdit::ReplaceText {
            text: "Replacement".into(),
            size: 22.,
            color: [0.2, 0.3, 0.4],
        },
    );
    let replacement = selected(&editor, &replacement);
    let moved = apply(
        &mut editor,
        &replacement,
        ObjectEdit::Transform {
            matrix: [1., 0., 0., 1., 10., 20.],
        },
    );
    let moved = selected(&editor, &moved);
    apply(
        &mut editor,
        &moved,
        ObjectEdit::Style {
            fill: None,
            stroke: None,
            stroke_width: None,
            opacity: Some(0.8),
        },
    );
    let saved = load(&editor);
    let content = Content::decode_strict(&saved.get_page_content(saved.get_pages()[&1])).unwrap();
    let modes = content
        .operations
        .iter()
        .filter(|o| o.operator == "Tr")
        .collect::<Vec<_>>();
    assert!(modes.len() >= 3, "exercise painted and replayed text state");
    for operation in modes {
        assert!(
            matches!(operation.operands.as_slice(), [Object::Integer(0)]),
            "{:?}",
            operation.operands
        );
    }
}

#[test]
fn path_nodes_are_page_space_cubics_and_replace_preserves_owned_crop() {
    let mut editor=open("q 2 0.5 0.25 1 20 30 cm 0 0 m 10 0 10 10 20 10 c 30 20 40 0 v 50 10 60 0 y h f Q q 30 0 0 20 200 200 cm /Im Do Q");
    let original = editor.objects(0).unwrap();
    let path = &original[0];
    assert!(path.capabilities.edit_path);
    let geometry = path.path.as_ref().unwrap();
    assert_eq!(geometry.segments[0], PathSegment::Move { to: [20., 30.] });
    assert!(matches!(geometry.segments[2], PathSegment::Cubic { .. }));
    let cropped = apply(
        &mut editor,
        &[path.clone()],
        ObjectEdit::Clip {
            rect: [15., 25., 160., 80.],
        },
    );
    let before = selected(&editor, &cropped)[0].clone();
    let geometry = PathGeometry {
        segments: vec![
            PathSegment::Move { to: [40., 35.] },
            PathSegment::Cubic {
                control1: [65., 65.],
                control2: [85., 40.],
                to: [110., 60.],
            },
            PathSegment::Line { to: [100., 35.] },
            PathSegment::Close,
        ],
        paint: PathPaint::FillEvenOdd,
    };
    let result = apply(
        &mut editor,
        &[before],
        ObjectEdit::ReplacePath {
            path: geometry.clone(),
        },
    );
    let after = selected(&editor, &result);
    assert_eq!(after.len(), 1);
    let actual = after[0].path.as_ref().unwrap();
    assert_eq!(actual.paint, PathPaint::FillEvenOdd);
    assert_eq!(actual.segments.len(), geometry.segments.len());
    if let PathSegment::Move { to } = actual.segments[0] {
        near([to[0], to[1], 0., 0.], [40., 35., 0., 0.]);
    } else {
        panic!("expected move")
    }
    near(editor.objects(0).unwrap()[1].bounds, original[1].bounds);
    let saved = load(&editor);
    let ops = Content::decode_strict(&saved.get_page_content(saved.get_pages()[&1]))
        .unwrap()
        .operations;
    assert!(ops.iter().any(|o| o.operator == "W"));
    assert!(ops.iter().any(|o| o.operator == "f*"));
    let reopened = PdfEditor::open(&editor.save().unwrap(), OpenOptions::default()).unwrap();
    assert!(reopened.objects(0).unwrap()[0].capabilities.edit_path);
}

#[test]
fn invalid_path_node_replacement_rolls_back() {
    let mut editor = open("20 20 100 100 re f");
    let original = editor.objects(0).unwrap();
    let before = editor.save().unwrap();
    for segments in [
        vec![PathSegment::Line { to: [0., 0.] }],
        vec![
            PathSegment::Move { to: [0., 0.] },
            PathSegment::Line { to: [f32::NAN, 1.] },
        ],
        vec![PathSegment::Move { to: [0., 0.] }; 10001],
    ] {
        assert!(editor
            .apply(&[Command::EditObjects {
                page: 0,
                targets: vec![target(&original[0])],
                edit: ObjectEdit::ReplacePath {
                    path: PathGeometry {
                        segments,
                        paint: PathPaint::Stroke
                    }
                }
            }])
            .is_err());
        assert_eq!(editor.save().unwrap(), before);
    }
}

#[test]
fn grouping_and_ungrouping_preserve_member_paints_and_frontmost_selected_order() {
    let mut editor=open("1 0 0 rg 20 20 60 60 re f 0 1 0 rg 40 40 60 60 re f 0 0 1 rg 60 60 60 60 re f 0 0 0 rg 80 80 60 60 re f");
    let before = editor.objects(0).unwrap();
    let grouped = apply(
        &mut editor,
        &[before[0].clone(), before[2].clone()],
        ObjectEdit::Group,
    );
    let inventory = editor.objects(0).unwrap();
    let roots = inventory
        .iter()
        .filter(|o| o.depth == 0)
        .collect::<Vec<_>>();
    assert_eq!(
        roots.iter().map(|o| o.kind.as_str()).collect::<Vec<_>>(),
        vec!["path", "form", "path"]
    );
    near(roots[0].bounds, before[1].bounds);
    near(roots[2].bounds, before[3].bounds);
    let group = selected(&editor, &grouped);
    assert_eq!(group.len(), 1);
    assert!(group[0].capabilities.ungroup);
    let children = inventory
        .iter()
        .filter(|o| o.parent_id.as_deref() == Some(group[0].id.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(children.len(), 2);
    near(children[0].bounds, before[0].bounds);
    near(children[1].bounds, before[2].bounds);
    let expanded = apply(&mut editor, &group, ObjectEdit::Ungroup);
    let children = selected(&editor, &expanded);
    assert_eq!(children.len(), 2);
    assert!(children.iter().all(|o| o.kind == "path" && o.depth == 0));
    let after = editor.objects(0).unwrap();
    assert_eq!(after.len(), 4);
    near(after[0].bounds, before[1].bounds);
    near(after[1].bounds, before[0].bounds);
    near(after[2].bounds, before[2].bounds);
    near(after[3].bounds, before[3].bounds);
    let moved = apply(
        &mut editor,
        &[children[0].clone()],
        ObjectEdit::Transform {
            matrix: [1., 0., 0., 1., 10., 15.],
        },
    );
    assert_eq!(selected(&editor, &moved).len(), 1);
    assert_eq!(
        PdfEditor::open(&editor.save().unwrap(), OpenOptions::default())
            .unwrap()
            .objects(0)
            .unwrap()
            .len(),
        4
    );
}

#[test]
fn ungroup_shared_form_remaps_local_fonts_without_changing_other_occurrences() {
    let (input,_,form_id)=fixture("BT /F1 20 Tf 1 0 0 1 20 300 Tm (MMMM) Tj ET q 1 0 0 1 100 100 cm /Group Do Q q 1 0 0 1 300 100 cm /Group Do Q");
    let mut doc = Document::load_mem(&input).unwrap();
    let font=doc.add_object(dictionary!{"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Courier","Encoding"=>"WinAnsiEncoding"});
    let form = doc
        .get_object_mut(form_id)
        .unwrap()
        .as_stream_mut()
        .unwrap();
    form.content = b"BT /F1 20 Tf 1 0 0 1 10 20 Tm (MMMM) Tj ET"
        .to_vec()
        .into();
    form.dict.set("Length", form.content.len() as i64);
    form.dict
        .set("Resources", dictionary! {"Font"=>dictionary!{"F1"=>font}});
    let original_stream = form.content.clone();
    let mut editor = PdfEditor::open(&bytes(&mut doc), OpenOptions::default()).unwrap();
    let before = editor.objects(0).unwrap();
    let group = before.iter().find(|o| o.kind == "form").unwrap();
    let source_child = before
        .iter()
        .find(|o| o.parent_id.as_deref() == Some(group.id.as_str()))
        .unwrap();
    let result = apply(&mut editor, &[group.clone()], ObjectEdit::Ungroup);
    let expanded = selected(&editor, &result);
    assert_eq!(expanded.len(), 1);
    assert_eq!(expanded[0].kind, "text");
    near(expanded[0].bounds, source_child.bounds);
    let after = editor.objects(0).unwrap();
    near(after[0].bounds, before[0].bounds);
    assert_eq!(after.iter().filter(|o| o.kind == "form").count(), 1);
    assert_eq!(
        load(&editor)
            .get_object(form_id)
            .unwrap()
            .as_stream()
            .unwrap()
            .content,
        original_stream
    );
}

#[test]
fn ungroup_refuses_transparency_group_without_changing_bytes() {
    let (input, _, form_id) = fixture("/Group Do");
    let mut doc = Document::load_mem(&input).unwrap();
    doc.get_object_mut(form_id)
        .unwrap()
        .as_stream_mut()
        .unwrap()
        .dict
        .set("Group", dictionary! {"S"=>"Transparency","I"=>true});
    let input = bytes(&mut doc);
    let mut editor = PdfEditor::open(&input, OpenOptions::default()).unwrap();
    let group = editor.objects(0).unwrap()[0].clone();
    assert!(!group.capabilities.ungroup);
    assert!(group.capabilities.transform);
    assert!(editor
        .apply(&[Command::EditObjects {
            page: 0,
            targets: vec![target(&group)],
            edit: ObjectEdit::Ungroup
        }])
        .is_err());
    assert_eq!(editor.save().unwrap(), input);
}

#[test]
fn raw_inline_image_promotes_to_xobject_without_losing_pixels_or_geometry() {
    let mut editor = open("q 40 0 0 30 20 50 cm BI /W 1 /H 1 /BPC 8 /CS /RGB ID abc\nEI Q");
    let original = editor.objects(0).unwrap();
    assert!(original[0].capabilities.promote_inline_image);
    let result = apply(&mut editor, &original, ObjectEdit::PromoteInlineImage);
    let after = selected(&editor, &result);
    assert_eq!(after.len(), 1);
    near(after[0].bounds, original[0].bounds);
    assert!(after[0].resource_name.is_some());
    assert!(!after[0].capabilities.promote_inline_image);
    let saved = load(&editor);
    let image = saved
        .objects
        .values()
        .filter_map(|o| o.as_stream().ok())
        .find(|s| {
            s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image")
                && s.content == b"abc"
        })
        .unwrap();
    assert_eq!(
        image.dict.get(b"ColorSpace").unwrap().as_name().unwrap(),
        b"DeviceRGB"
    );
    assert_eq!(image.dict.get(b"Width").unwrap().as_i64().unwrap(), 1);
    let replaced = editor
        .replace_object_rgba(0, &target(&after[0]), 1, 1, &[0, 255, 0, 128])
        .unwrap();
    near(selected(&editor, &replaced)[0].bounds, original[0].bounds);
}

#[test]
fn portable_clipboard_imports_resources_into_unrelated_pdf_and_survives_reopening() {
    let source = open(
        "BT /F1 20 Tf 1 0 0 1 20 300 Tm (Do not copy this) Tj ET q 60 0 0 40 100 150 cm /Im Do Q",
    );
    let original_bytes = source.save().unwrap();
    let image = source
        .objects(0)
        .unwrap()
        .into_iter()
        .find(|o| o.kind == "image")
        .unwrap();
    let payload = source.export_objects(0, &[target(&image)]).unwrap();
    assert_eq!(source.save().unwrap(), original_bytes);
    let parsed = Document::load_mem(&payload).unwrap();
    assert_eq!(parsed.get_pages().len(), 1);
    assert!(!parsed.catalog().unwrap().has(b"VendorData"));
    assert!(!parsed.extract_text(&[1]).unwrap().contains("Do not copy"));
    let mut destination = open(
        "BT /F1 30 Tf 1 0 0 1 20 600 Tm (Keep destination) Tj ET q 20 0 0 20 300 100 cm /Im Do Q",
    );
    let before = destination.objects(0).unwrap();
    let result = destination
        .import_objects(0, &payload, [1., 0., 0., 1., 40., 25.])
        .unwrap();
    let imported = selected(&destination, &result);
    assert_eq!(imported.len(), 1);
    near(imported[0].bounds, [140., 175., 200., 215.]);
    let after = destination.objects(0).unwrap();
    near(after[0].bounds, before[0].bounds);
    near(after[1].bounds, before[1].bounds);
    assert_eq!(after.iter().filter(|o| o.kind == "image").count(), 2);
    let save = destination.save().unwrap();
    let reopened = PdfEditor::open(&save, OpenOptions::default()).unwrap();
    assert!(reopened
        .objects(0)
        .unwrap()
        .iter()
        .any(|o| result.object_ids.contains(&o.id)));
    let second = destination
        .import_objects(0, &payload, [1., 0., 0., 1., 100., 0.])
        .unwrap();
    assert_ne!(second.object_ids, result.object_ids);
}

#[test]
fn portable_clipboard_rejects_active_resource_closures_and_invalid_import_atomically() {
    let (input, _, _) = fixture("20 20 100 100 re f");
    let mut doc = Document::load_mem(&input).unwrap();
    let page = doc.get_pages()[&1];
    let resources = doc
        .get_dictionary(page)
        .unwrap()
        .get(b"Resources")
        .unwrap()
        .as_reference()
        .unwrap();
    let action = doc.add_object(
        dictionary! {"S"=>"JavaScript","JS"=>Object::string_literal("app.alert('unsafe')")},
    );
    doc.get_dictionary_mut(resources)
        .unwrap()
        .set("Properties", dictionary! {"Private"=>action});
    let input = bytes(&mut doc);
    let source = PdfEditor::open(&input, OpenOptions::default()).unwrap();
    let object = source.objects(0).unwrap()[0].clone();
    assert!(source.export_objects(0, &[target(&object)]).is_err());
    assert_eq!(source.save().unwrap(), input);
    let mut destination = open("20 20 40 40 re f");
    let before = destination.save().unwrap();
    assert!(destination
        .import_objects(0, &input, [1., 0., 0., 1., 0., 0.])
        .is_err());
    assert_eq!(destination.save().unwrap(), before);
    assert!(destination
        .import_objects(0, b"%PDF broken", [1., 0., 0., 1., 0., 0.])
        .is_err());
    assert_eq!(destination.save().unwrap(), before);
}

#[test]
fn dirty_save_prunes_unreachable_objects_but_keeps_unknown_referenced_data() {
    let (input, _, _) = fixture("20 20 100 100 re f");
    let mut doc = Document::load_mem(&input).unwrap();
    let orphan = doc.add_object(Stream::new(
        Dictionary::new(),
        b"unreferenced prior content".to_vec(),
    ));
    let retained = doc.add_object(Stream::new(
        Dictionary::new(),
        b"referenced vendor payload".to_vec(),
    ));
    let root = doc.trailer.get(b"Root").unwrap().as_reference().unwrap();
    doc.get_dictionary_mut(root)
        .unwrap()
        .set("VendorPayload", retained);
    let input = bytes(&mut doc);
    let mut editor = PdfEditor::open(&input, OpenOptions::default()).unwrap();
    assert_eq!(editor.save().unwrap(), input);
    let objects = editor.objects(0).unwrap();
    apply(
        &mut editor,
        &objects,
        ObjectEdit::Transform {
            matrix: [1., 0., 0., 1., 10., 20.],
        },
    );
    let saved = load(&editor);
    assert!(!saved.objects.contains_key(&orphan));
    assert_eq!(
        saved
            .get_object(retained)
            .unwrap()
            .as_stream()
            .unwrap()
            .content,
        b"referenced vendor payload"
    );
    let objects = editor.objects(0).unwrap();
    apply(
        &mut editor,
        &objects,
        ObjectEdit::Transform {
            matrix: [1., 0., 0., 1., 5., 5.],
        },
    );
    assert_eq!(editor.objects(0).unwrap().len(), 1);
}

#[test]
fn logical_styled_frames_reflow_after_transforms_reopen_and_portable_import() {
    let mut source = open("BT /F1 20 Tf 1 0 0 1 20 700 Tm (Unchanged) Tj ET");
    source
        .set_default_font(include_bytes!(
            "../../pdf-studio-document/assets/DejaVuSans.ttf"
        ))
        .unwrap();
    let frame = TextFrame {
        rect: [40., 450., 260., 600.],
        runs: vec![
            RichTextRun {
                text: "Styled Greek αβ ".into(),
                size: 20.,
                color: [0.2, 0.3, 0.7],
                underline: true,
                ..Default::default()
            },
            RichTextRun {
                text: "second smaller run".into(),
                size: 14.,
                color: [0.7, 0.2, 0.1],
                ..Default::default()
            },
        ],
        alignment: TextAlignment::Start,
        direction: TextDirection::Auto,
        writing_mode: WritingMode::Horizontal,
        text_orientation: Default::default(),
        story_link: None,
        line_spacing: 1.2,
        paragraph_spacing: 0.,
        overflow: TextOverflow::Error,
    };
    let before = source.objects(0).unwrap();
    let result = source
        .apply(&[Command::AddTextFrame {
            page: 0,
            frame: frame.clone(),
        }])
        .unwrap()
        .remove(0);
    let added = selected(&source, &result);
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].kind, "text");
    near(added[0].bounds, frame.rect);
    assert_eq!(added[0].text_runs.len(), 2);
    assert!(added[0].text_frame.as_ref().unwrap().runs.iter().all(|r| r
        .font
        .as_deref()
        .is_some_and(|f| f.starts_with("embedded:"))));
    let matrix = [0.8660254, 0.5, -0.5, 0.8660254, 450., -60.];
    let moved = apply(&mut source, &added, ObjectEdit::Transform { matrix });
    let moved = selected(&source, &moved);
    assert_eq!(moved.len(), 1);
    for (a, e) in moved[0].text_frame_matrix.unwrap().iter().zip(matrix) {
        assert!((*a - e).abs() < 0.01);
    }
    near(moved[0].text_frame.as_ref().unwrap().rect, frame.rect);
    let mut source = PdfEditor::open(&source.save().unwrap(), OpenOptions::default()).unwrap();
    let object = source
        .objects(0)
        .unwrap()
        .into_iter()
        .find(|o| o.text_frame.is_some())
        .unwrap();
    let mut updated = object.text_frame.clone().unwrap();
    updated.runs[0].text = "Updated Greek αβ ".into();
    let changed = apply(
        &mut source,
        &[object.clone()],
        ObjectEdit::ReplaceTextFrame {
            frame: updated.clone(),
            matrix: object.text_frame_matrix,
        },
    );
    let changed = selected(&source, &changed);
    assert_eq!(changed.len(), 1);
    assert_eq!(
        changed[0].text.as_deref(),
        Some("Updated Greek αβ second smaller run")
    );
    near(source.objects(0).unwrap()[0].bounds, before[0].bounds);
    let snapshot = source.save().unwrap();
    let clipboard = source.export_objects(0, &[target(&changed[0])]).unwrap();
    assert_eq!(source.save().unwrap(), snapshot);
    let mut target_doc = open("20 20 50 50 re f");
    let imported = target_doc
        .import_objects(0, &clipboard, [1., 0., 0., 1., -100., -50.])
        .unwrap();
    assert_eq!(imported.object_ids.len(), 1);
    let imported = target_doc
        .objects(0)
        .unwrap()
        .into_iter()
        .find(|o| o.text_frame.is_some())
        .unwrap();
    assert_eq!(imported.text_runs.len(), 2);
    assert_eq!(
        imported.text_frame.as_ref().unwrap().runs[0].color,
        frame.runs[0].color
    );
    let mut imported_frame = imported.text_frame.clone().unwrap();
    imported_frame.runs[1].text = "edited after import".into();
    let result = apply(
        &mut target_doc,
        &[imported.clone()],
        ObjectEdit::ReplaceTextFrame {
            frame: imported_frame,
            matrix: imported.text_frame_matrix,
        },
    );
    assert_eq!(selected(&target_doc, &result).len(), 1);
    let reopened = PdfEditor::open(&target_doc.save().unwrap(), OpenOptions::default()).unwrap();
    let frames = reopened
        .objects(0)
        .unwrap()
        .into_iter()
        .filter(|o| o.text_frame.is_some())
        .collect::<Vec<_>>();
    assert_eq!(frames.len(), 1);
    assert!(frames[0]
        .text
        .as_ref()
        .unwrap()
        .contains("edited after import"));
    let parsed = load(&target_doc);
    // lopdf's page extractor does not descend into Form XObjects. Inspect every
    // actual invoked Form with its own Resources as a synthetic page, retaining
    // the ToUnicode/glyph program assertion independently of our frame metadata.
    fn extract_forms(doc: &Document, page: ObjectId, depth: usize) -> String {
        assert!(depth <= 32);
        let mut result = doc.extract_text(&[1]).unwrap();
        let page_dict = doc.get_dictionary(page).unwrap();
        let resources = match page_dict.get(b"Resources").unwrap() {
            Object::Reference(id) => doc.get_dictionary(*id).unwrap(),
            Object::Dictionary(dict) => dict,
            _ => panic!("invalid fixture resources"),
        };
        let objects = match resources.get(b"XObject") {
            Ok(Object::Reference(id)) => doc.get_dictionary(*id).unwrap(),
            Ok(Object::Dictionary(dict)) => dict,
            _ => return result,
        };
        let content = Content::decode(&doc.get_page_content(page)).unwrap();
        for draw in content.operations.iter().filter(|op| op.operator == "Do") {
            let object = objects.get(draw.operands[0].as_name().unwrap()).unwrap();
            let Object::Reference(id) = object else {
                continue;
            };
            let form = doc.get_object(*id).unwrap().as_stream().unwrap();
            if form.dict.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Form") {
                continue;
            }
            let mut nested = doc.clone();
            let dict = nested.get_dictionary_mut(page).unwrap();
            dict.set("Contents", *id);
            if let Ok(value) = form.dict.get(b"Resources") {
                dict.set("Resources", value.clone());
            }
            result.push_str(&extract_forms(&nested, page, depth + 1));
        }
        result
    }
    let page = *parsed.get_pages().get(&1).unwrap();
    let text = extract_forms(&parsed, page, 0);
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        normalized.contains("edited after import"),
        "Extracted text: {text:?}"
    );
    if let Ok(path) = std::env::var("PDF_STUDIO_FRAME_TEST_OUTPUT") {
        std::fs::write(path, target_doc.save().unwrap()).unwrap();
    }
}

#[test]
fn source_vertical_w2_arrays_ranges_and_leading_tj_have_correct_page_geometry() {
    let input = fixture("BT /F1 20 Tf 150 Tz 2 Tc 1 0 0 1 100 700 Tm [200 <0001> -100 <00020003>] TJ ET 10 10 20 20 re f").0;
    let mut document = Document::load_mem(&input).unwrap();
    let unicode = document.add_object(Stream::new(Dictionary::new(), b"/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapType 2 def 1 begincodespacerange <0000> <FFFF> endcodespacerange 3 beginbfchar <0001> <0041> <0002> <0042> <0003> <0043> endbfchar endcmap CMapName currentdict /CMap defineresource pop end end".to_vec()));
    let descendant = document.add_object(dictionary! {
        "Type"=>"Font","Subtype"=>"CIDFontType2","BaseFont"=>"VerticalFixture",
        "CIDSystemInfo"=>dictionary!{"Registry"=>Object::string_literal("Adobe"),"Ordering"=>Object::string_literal("Identity"),"Supplement"=>0},
        "DW"=>1000,"W"=>vec![1.into(),Object::Array(vec![600.into(),700.into(),800.into()])],
        "DW2"=>vec![880.into(),(-1000).into()],
        "W2"=>vec![1.into(),Object::Array(vec![(-900).into(),300.into(),850.into()]),2.into(),3.into(),(-1100).into(),400.into(),900.into()]
    });
    let font_id = document
        .objects
        .iter()
        .find_map(|(id, value)| {
            value
                .as_dict()
                .ok()
                .filter(|dict| {
                    dict.get(b"BaseFont").and_then(Object::as_name).ok() == Some(b"Helvetica")
                })
                .map(|_| *id)
        })
        .unwrap();
    document.objects.insert(font_id, dictionary!{"Type"=>"Font","Subtype"=>"Type0","BaseFont"=>"VerticalFixture","Encoding"=>"Identity-V","DescendantFonts"=>vec![Object::Reference(descendant)],"ToUnicode"=>unicode}.into());
    let mut editor = PdfEditor::open(&bytes(&mut document), OpenOptions::default()).unwrap();
    let objects = editor.objects(0).unwrap();
    assert_eq!(objects[0].text.as_deref(), Some("ABC"));
    assert!(objects[0].capabilities.transform);
    assert!(objects[0].capabilities.reflow_text);
    // Vertical TJ uses the font size, not the 150% horizontal scaling. W2
    // origin offsets affect x/y bounds; its displacement controls later glyphs.
    near(objects[0].bounds, [88., 639., 112., 699.]);
    let moved = apply(
        &mut editor,
        &[objects[0].clone()],
        ObjectEdit::Transform {
            matrix: [1., 0., 0., 1., 7., -11.],
        },
    );
    near(selected(&editor, &moved)[0].bounds, [95., 628., 119., 688.]);
    near(editor.objects(0).unwrap()[1].bounds, objects[1].bounds);
    let reopened = PdfEditor::open(&editor.save().unwrap(), OpenOptions::default()).unwrap();
    near(
        reopened.objects(0).unwrap()[0].bounds,
        [95., 628., 119., 688.],
    );
    assert_eq!(reopened.objects(0).unwrap()[0].text.as_deref(), Some("ABC"));
}

#[test]
fn frame_replacement_returns_font_style_match_warnings_to_the_host() {
    let mut editor = open("BT /F1 12 Tf 1 0 0 1 20 700 Tm (Original) Tj ET");
    let selected = editor.objects(0).unwrap();
    let frame: TextFrame = serde_json::from_value(serde_json::json!({
        "rect": [20, 600, 400, 720],
        "runs": [{"text":"Uses the requested actual face", "font":"standard:Helvetica", "weight":900}]
    })).unwrap();
    let outcome = apply(
        &mut editor,
        &selected,
        ObjectEdit::ReplaceTextFrame {
            frame,
            matrix: None,
        },
    );
    assert!(
        outcome.warnings.iter().any(
            |warning| warning.contains("Requested weight 900") && warning.contains("Helvetica")
        ),
        "{:?}",
        outcome.warnings
    );
    assert!(editor
        .inspect()
        .unwrap()
        .warnings
        .iter()
        .any(|warning| warning.contains("Requested weight 900")));
    let reopened = PdfEditor::open(&editor.save().unwrap(), OpenOptions::default()).unwrap();
    assert_eq!(
        reopened.objects(0).unwrap()[0].text.as_deref(),
        Some("Uses the requested actual face")
    );
}

fn calibrated_rgb(gamma: f32) -> Object {
    Object::Array(vec![
        Object::Name(b"CalRGB".to_vec()),
        Object::Dictionary(dictionary! {
            "WhitePoint"=>vec![1.into(),1.into(),1.into()],
            "Gamma"=>vec![Object::Real(gamma),Object::Real(gamma),Object::Real(gamma)]
        }),
    ])
}

fn scoped_colors(
    parent_default: Option<Object>,
    child_default: Option<Object>,
    named: bool,
) -> (Document, ObjectId, ObjectId) {
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let resource_space = if named {
        calibrated_rgb(3.)
    } else {
        Object::Name(b"DeviceRGB".to_vec())
    };
    let image=doc.add_object(Stream::new(dictionary!{"Type"=>"XObject","Subtype"=>"Image","Width"=>1,"Height"=>1,"BitsPerComponent"=>8,"ColorSpace"=>resource_space.clone()},vec![64,128,191]));
    let shading=doc.add_object(dictionary!{"ShadingType"=>2,"ColorSpace"=>resource_space,"Coords"=>vec![0.into(),0.into(),150.into(),0.into()],"Function"=>dictionary!{"FunctionType"=>2,"Domain"=>vec![0.into(),1.into()],"C0"=>vec![0.into(),0.into(),0.into()],"C1"=>vec![1.into(),1.into(),1.into()],"N"=>1},"Extend"=>vec![true.into(),true.into()]});
    let mut child_colors = Dictionary::new();
    if let Some(space) = child_default {
        child_colors.set("DefaultRGB", space);
    }
    if named {
        child_colors.set("CustomRGB", calibrated_rgb(3.));
    }
    let paint = if named {
        "/CustomRGB cs 0.25 0.5 0.75 sc"
    } else {
        "0.25 0.5 0.75 rg"
    };
    let child=doc.add_object(Stream::new(dictionary!{"Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),150.into(),100.into()],"Resources"=>dictionary!{"ColorSpace"=>child_colors,"XObject"=>dictionary!{"Image"=>image},"Shading"=>dictionary!{"Shade"=>shading}}},format!("q {paint} 10 10 80 80 re f Q q 20 0 0 20 100 10 cm /Image Do Q q 100 40 30 40 re W n /Shade sh Q").into_bytes()));
    let mut parent_colors = Dictionary::new();
    if let Some(space) = parent_default {
        parent_colors.set("DefaultRGB", space);
    }
    let stream = doc.add_object(Stream::new(Dictionary::new(), b"/Form Do".to_vec()));
    let page=doc.add_object(dictionary!{"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),200.into(),150.into()],"Resources"=>dictionary!{"ColorSpace"=>parent_colors,"XObject"=>dictionary!{"Form"=>child}},"Contents"=>stream});
    doc.objects.insert(
        pages,
        dictionary! {"Type"=>"Pages","Kids"=>vec![Object::Reference(page)],"Count"=>1}.into(),
    );
    let root = doc.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
    doc.trailer.set("Root", root);
    (doc, page, child)
}

fn retain_color_artifacts(name: &str, before: &[u8], after: &[u8]) {
    if let Ok(directory) = std::env::var("PDF_STUDIO_COLOR_TEST_ARTIFACT_DIR") {
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            std::path::Path::new(&directory).join(format!("{name}-before.pdf")),
            before,
        )
        .unwrap();
        std::fs::write(
            std::path::Path::new(&directory).join(format!("{name}-after.pdf")),
            after,
        )
        .unwrap();
    }
}

#[test]
fn incompatible_default_color_scope_is_capability_gated_and_rejected_atomically() {
    for parent in [None, Some(calibrated_rgb(1.))] {
        let (mut document, _, _) = scoped_colors(parent, Some(calibrated_rgb(3.)), false);
        let original = bytes(&mut document);
        let mut editor = PdfEditor::open(&original, OpenOptions::default()).unwrap();
        let form = editor
            .objects(0)
            .unwrap()
            .into_iter()
            .find(|o| o.depth == 0)
            .unwrap();
        assert!(form.capabilities.transform);
        assert!(!form.capabilities.ungroup);
        assert!(form
            .unsupported_reason
            .as_ref()
            .unwrap()
            .contains("default-color scope"));
        let error = editor
            .apply(&[Command::EditObjects {
                page: 0,
                targets: vec![target(&form)],
                edit: ObjectEdit::Ungroup,
            }])
            .unwrap_err();
        assert!(error.to_string().contains("default-color scope"));
        assert_eq!(editor.save().unwrap(), original);
        retain_color_artifacts("default-conflict", &original, &editor.save().unwrap());
    }
}

#[test]
fn identical_inherited_and_identity_default_color_scopes_can_ungroup() {
    for (name, parent, child) in [
        (
            "default-same",
            Some(calibrated_rgb(3.)),
            Some(calibrated_rgb(3.)),
        ),
        ("default-inherited", Some(calibrated_rgb(3.)), None),
        (
            "default-identity",
            None,
            Some(Object::Name(b"DeviceRGB".to_vec())),
        ),
    ] {
        let (mut document, _, _) = scoped_colors(parent, child, false);
        let original = bytes(&mut document);
        let mut editor = PdfEditor::open(&original, OpenOptions::default()).unwrap();
        let form = editor
            .objects(0)
            .unwrap()
            .into_iter()
            .find(|o| o.depth == 0)
            .unwrap();
        assert!(
            form.capabilities.ungroup,
            "{name}: {:?}",
            form.unsupported_reason
        );
        let outcome = apply(&mut editor, &[form], ObjectEdit::Ungroup);
        assert_eq!(outcome.object_ids.len(), 3);
        assert!(editor.objects(0).unwrap().iter().all(|o| o.depth == 0));
        let saved = editor.save().unwrap();
        retain_color_artifacts(name, &original, &saved);
        let reopened = PdfEditor::open(&saved, OpenOptions::default()).unwrap();
        assert_eq!(reopened.objects(0).unwrap().len(), 3);
    }
}

#[test]
fn grouping_keeps_reserved_default_color_names_and_can_ungroup_again() {
    let (mut document, page, _) = scoped_colors(Some(calibrated_rgb(3.)), None, false);
    let stream = document.add_object(Stream::new(
        Dictionary::new(),
        b"0.25 0.5 0.75 rg 10 10 80 80 re f 0.75 0.25 0.5 rg 110 10 60 80 re f".to_vec(),
    ));
    document
        .get_dictionary_mut(page)
        .unwrap()
        .set("Contents", stream);
    let original = bytes(&mut document);
    let mut editor = PdfEditor::open(&original, OpenOptions::default()).unwrap();
    let selected_objects = editor.objects(0).unwrap();
    let outcome = apply(&mut editor, &selected_objects, ObjectEdit::Group);
    let group = selected(&editor, &outcome);
    assert_eq!(group.len(), 1);
    assert!(group[0].capabilities.ungroup);
    retain_color_artifacts("default-group", &original, &editor.save().unwrap());
    let parsed = load(&editor);
    let found = parsed
        .objects
        .values()
        .filter_map(|o| o.as_stream().ok())
        .filter(|s| s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Form"))
        .any(|s| {
            s.dict
                .get(b"Resources")
                .and_then(Object::as_dict)
                .ok()
                .and_then(|r| r.get(b"ColorSpace").ok())
                .and_then(|c| c.as_dict().ok())
                .is_some_and(|c| c.get(b"DefaultRGB").ok() == Some(&calibrated_rgb(3.)))
        });
    assert!(found);
    apply(&mut editor, &group, ObjectEdit::Ungroup);
    assert_eq!(
        editor
            .objects(0)
            .unwrap()
            .iter()
            .filter(|o| o.kind == "path")
            .count(),
        2
    );
    retain_color_artifacts("default-group-ungroup", &original, &editor.save().unwrap());
}

#[test]
fn named_color_spaces_remain_scoped_alongside_images_and_shadings_after_ungroup() {
    for conflict in [false, true] {
        let (mut document, page, _) = scoped_colors(None, None, true);
        if conflict {
            let resources = document
                .get_dictionary_mut(page)
                .unwrap()
                .get_mut(b"Resources")
                .unwrap()
                .as_dict_mut()
                .unwrap();
            resources.set("ColorSpace", dictionary! {"CustomRGB"=>calibrated_rgb(1.)});
        }
        let original = bytes(&mut document);
        let mut editor = PdfEditor::open(&original, OpenOptions::default()).unwrap();
        let form = editor
            .objects(0)
            .unwrap()
            .into_iter()
            .find(|o| o.depth == 0)
            .unwrap();
        assert_eq!(form.capabilities.ungroup, !conflict);
        if conflict {
            let error = editor
                .apply(&[Command::EditObjects {
                    page: 0,
                    targets: vec![target(&form)],
                    edit: ObjectEdit::Ungroup,
                }])
                .unwrap_err();
            assert!(error.to_string().contains("named color-space scope"));
            assert_eq!(editor.save().unwrap(), original);
        } else {
            apply(&mut editor, &[form], ObjectEdit::Ungroup);
            let saved = editor.save().unwrap();
            retain_color_artifacts("named-colors", &original, &saved);
            let parsed = load(&editor);
            let resources = parsed
                .get_dictionary(page)
                .unwrap()
                .get(b"Resources")
                .unwrap()
                .as_dict()
                .unwrap();
            assert_eq!(
                resources
                    .get(b"ColorSpace")
                    .unwrap()
                    .as_dict()
                    .unwrap()
                    .get(b"CustomRGB")
                    .unwrap(),
                &calibrated_rgb(3.)
            );
            let image = parsed
                .objects
                .values()
                .filter_map(|v| v.as_stream().ok())
                .find(|s| s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image"))
                .unwrap();
            assert_eq!(image.dict.get(b"ColorSpace").unwrap(), &calibrated_rgb(3.));
        }
    }
}

#[test]
fn nested_inherited_default_color_scope_remains_compatible_after_copy_on_write() {
    let (mut document, page, inner) =
        scoped_colors(Some(calibrated_rgb(3.)), Some(calibrated_rgb(3.)), false);
    let outer=document.add_object(Stream::new(dictionary!{"Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),150.into(),100.into()],"Resources"=>dictionary!{"ColorSpace"=>Dictionary::new(),"XObject"=>dictionary!{"Inner"=>inner}}},b"/Inner Do".to_vec()));
    document
        .get_dictionary_mut(page)
        .unwrap()
        .get_mut(b"Resources")
        .unwrap()
        .as_dict_mut()
        .unwrap()
        .set("XObject", dictionary! {"Form"=>outer});
    let original = bytes(&mut document);
    let mut editor = PdfEditor::open(&original, OpenOptions::default()).unwrap();
    let selected_form = editor
        .objects(0)
        .unwrap()
        .into_iter()
        .find(|o| o.kind == "form" && o.depth == 1)
        .unwrap();
    assert!(
        selected_form.capabilities.ungroup,
        "{:?}",
        selected_form.unsupported_reason
    );
    apply(&mut editor, &[selected_form], ObjectEdit::Ungroup);
    let saved = editor.save().unwrap();
    retain_color_artifacts("default-nested", &original, &saved);
    let reopened = PdfEditor::open(&saved, OpenOptions::default()).unwrap();
    assert_eq!(
        reopened
            .objects(0)
            .unwrap()
            .iter()
            .filter(|o| o.kind == "form")
            .count(),
        1
    );
}

#[test]
fn grouping_different_owners_keeps_each_effective_default_color_scope() {
    for (name, parent_default) in [
        ("default-mixed", None),
        ("default-mixed-inherited", Some(calibrated_rgb(3.))),
    ] {
        let (mut document, page, first) =
            scoped_colors(parent_default, Some(calibrated_rgb(3.)), false);
        let mut second = document
            .get_object(first)
            .unwrap()
            .as_stream()
            .unwrap()
            .clone();
        second
            .dict
            .get_mut(b"Resources")
            .unwrap()
            .as_dict_mut()
            .unwrap()
            .set("ColorSpace", Dictionary::new());
        let second = document.add_object(second);
        let content = document.add_object(Stream::new(
            Dictionary::new(),
            b"/Form Do q 1 0 0 1 170 0 cm /Other Do Q".to_vec(),
        ));
        let page_dict = document.get_dictionary_mut(page).unwrap();
        page_dict.set("MediaBox", vec![0.into(), 0.into(), 400.into(), 150.into()]);
        page_dict.set("Contents", content);
        page_dict
            .get_mut(b"Resources")
            .unwrap()
            .as_dict_mut()
            .unwrap()
            .set("XObject", dictionary! {"Form"=>first,"Other"=>second});
        let original = bytes(&mut document);
        let mut editor = PdfEditor::open(&original, OpenOptions::default()).unwrap();
        let paths = editor
            .objects(0)
            .unwrap()
            .into_iter()
            .filter(|o| o.depth == 1 && o.kind == "path")
            .collect::<Vec<_>>();
        assert_eq!(paths.len(), 2);
        let outcome = apply(&mut editor, &paths, ObjectEdit::Group);
        assert_eq!(outcome.object_ids.len(), 1);
        assert!(outcome
            .warnings
            .iter()
            .any(|w| w.contains("front of the page")));
        let saved = editor.save().unwrap();
        retain_color_artifacts(name, &original, &saved);
        let reopened = PdfEditor::open(&saved, OpenOptions::default()).unwrap();
        assert_eq!(
            reopened
                .objects(0)
                .unwrap()
                .iter()
                .filter(|o| o.kind == "path")
                .count(),
            2
        );
    }
}
