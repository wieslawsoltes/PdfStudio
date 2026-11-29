use lopdf::{
    content::{Content, Operation},
    dictionary, Dictionary, Document, Object, ObjectId, Stream,
};
use pdf_studio_pdf::*;

fn fixture(count: usize) -> (Vec<u8>, ObjectId, ObjectId) {
    let mut document = Document::with_version("1.7");
    let root = document.new_object_id();
    let font=document.add_object(dictionary!{"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"});
    let resources = document.add_object(dictionary! {"Font"=>dictionary!{"F1"=>font}});
    let content = document.add_object(Stream::new(
        Dictionary::new(),
        Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec![Object::Name(b"F1".to_vec()), 12.into()]),
                Operation::new("Td", vec![50.into(), 600.into()]),
                Operation::new("Tj", vec![Object::string_literal("Original vector text")]),
                Operation::new("ET", vec![]),
            ],
        }
        .encode()
        .unwrap(),
    ));
    let ids = (0..count)
        .map(|_| {
            document.add_object(dictionary! {"Type"=>"Page","Parent"=>root,"Contents"=>content})
        })
        .collect::<Vec<_>>();
    document.objects.insert(root,dictionary!{"Type"=>"Pages","Kids"=>ids.iter().map(|&id|Object::Reference(id)).collect::<Vec<_>>(),"Count"=>count as i64,"MediaBox"=>vec![10.into(),20.into(),610.into(),820.into()],"CropBox"=>vec![20.into(),30.into(),600.into(),810.into()],"Resources"=>resources,"Rotate"=>90}.into());
    let private = document.add_object(Stream::new(
        dictionary! {"Vendor"=>"PreserveMe"},
        b"opaque vendor bytes\0\xff".to_vec(),
    ));
    let catalog=document.add_object(dictionary!{"Type"=>"Catalog","Pages"=>root,"PrivateVendorData"=>private,"ViewerPreferences"=>dictionary!{"FitWindow"=>true}});
    let info=document.add_object(dictionary!{"Title"=>Object::string_literal("Before"),"CustomProperty"=>Object::string_literal("keep")});
    document.trailer.set("Root", catalog);
    document.trailer.set("Info", info);
    let mut bytes = vec![];
    document.save_to(&mut bytes).unwrap();
    (bytes, content, private)
}
fn serialize(document: &mut Document) -> Vec<u8> {
    let mut data = vec![];
    document.save_to(&mut data).unwrap();
    data
}
fn editor(count: usize) -> PdfEditor {
    PdfEditor::open(&fixture(count).0, OpenOptions::default()).unwrap()
}
fn command(editor: &mut PdfEditor, command: Command) {
    editor.apply(&[command]).unwrap();
}
fn load(editor: &PdfEditor) -> Document {
    Document::load_mem(&editor.save().unwrap()).unwrap()
}

#[test]
fn no_op_is_byte_exact_even_after_registering_a_font() {
    let (bytes, _, _) = fixture(2);
    let mut editor = PdfEditor::open(&bytes, OpenOptions::default()).unwrap();
    editor
        .set_default_font(include_bytes!(
            "../../pdf-studio-document/assets/DejaVuSans.ttf"
        ))
        .unwrap();
    assert!(!editor.inspect().unwrap().dirty);
    assert_eq!(editor.save().unwrap(), bytes);
}

#[test]
fn failed_batch_rolls_back_all_object_graph_changes() {
    let (bytes, _, _) = fixture(1);
    let mut editor = PdfEditor::open(&bytes, OpenOptions::default()).unwrap();
    let result = editor.apply(&[
        Command::SetMetadata {
            metadata: MetadataPatch {
                title: Some("Must roll back".into()),
                ..Default::default()
            },
        },
        Command::SetCropBox {
            page: 0,
            rect: [0., 0., 100., 100.],
        },
    ]);
    assert!(result.is_err());
    assert_eq!(editor.save().unwrap(), bytes);
    assert_eq!(editor.inspect().unwrap().metadata["Title"], "Before");
}

#[test]
fn changes_preserve_unknown_catalog_data_and_original_stream_bytes() {
    let (bytes, content, private) = fixture(1);
    let original = Document::load_mem(&bytes).unwrap();
    let mut editor = PdfEditor::open(&bytes, OpenOptions::default()).unwrap();
    command(
        &mut editor,
        Command::SetMetadata {
            metadata: MetadataPatch {
                title: Some("Zażółć Ελληνικά".into()),
                ..Default::default()
            },
        },
    );
    let saved = load(&editor);
    assert_eq!(
        saved
            .get_object(content)
            .unwrap()
            .as_stream()
            .unwrap()
            .content,
        original
            .get_object(content)
            .unwrap()
            .as_stream()
            .unwrap()
            .content
    );
    assert_eq!(
        saved
            .get_object(private)
            .unwrap()
            .as_stream()
            .unwrap()
            .content,
        b"opaque vendor bytes\0\xff"
    );
    assert!(saved.catalog().unwrap().has(b"ViewerPreferences"));
    assert_eq!(editor.inspect().unwrap().metadata["CustomProperty"], "keep");
    assert_eq!(
        editor.inspect().unwrap().metadata["Title"],
        "Zażółć Ελληνικά"
    );
}

#[test]
fn page_reorder_materializes_inherited_boxes_resources_and_rotation() {
    let mut editor = editor(3);
    let original = editor.inspect().unwrap();
    command(
        &mut editor,
        Command::ReorderPages {
            order: vec![2, 0, 1],
        },
    );
    let info = editor.inspect().unwrap();
    assert_eq!(info.pages[0].object_id, original.pages[2].object_id);
    assert_eq!(info.pages[0].media_box, [10., 20., 610., 820.]);
    assert_eq!(info.pages[0].crop_box, [20., 30., 600., 810.]);
    assert_eq!(info.pages[0].rotation, 90);
    command(&mut editor, Command::ResetCropBox { page: 0 });
    assert_eq!(
        editor.inspect().unwrap().pages[0].crop_box,
        [10., 20., 610., 820.]
    );
    assert!(load(&editor)
        .extract_text(&[1])
        .unwrap()
        .contains("Original vector text"));
    assert!(editor
        .apply(&[Command::ReorderPages {
            order: vec![0, 0, 2]
        }])
        .is_err());
}

#[test]
fn text_run_replacement_is_copy_on_write_and_conflict_checked() {
    let mut editor = editor(2);
    assert_eq!(
        editor.text_runs(0).unwrap()[0].text.as_deref(),
        Some("Original vector text")
    );
    command(
        &mut editor,
        Command::ReplaceTextRun {
            page: 0,
            run: 0,
            expected_text: "Original vector text".into(),
            text: "Edited vector text".into(),
        },
    );
    let doc = load(&editor);
    assert!(doc
        .extract_text(&[1])
        .unwrap()
        .contains("Edited vector text"));
    assert!(doc
        .extract_text(&[2])
        .unwrap()
        .contains("Original vector text"));
    let before = editor.save().unwrap();
    assert!(editor
        .apply(&[Command::ReplaceTextRun {
            page: 0,
            run: 0,
            expected_text: "stale".into(),
            text: "wrong".into()
        }])
        .is_err());
    assert_eq!(editor.save().unwrap(), before);
}

#[test]
fn unicode_content_has_real_embedded_font_and_reuses_program_after_reopen() {
    let mut editor = editor(1);
    let font = include_bytes!("../../pdf-studio-document/assets/DejaVuSans.ttf");
    editor.set_default_font(font).unwrap();
    command(
        &mut editor,
        Command::AddText {
            page: 0,
            at: [50., 500.],
            text: "Zażółć — Ελληνικά".into(),
            size: 15.,
            color: [0.1, 0.2, 0.3],
        },
    );
    let bytes = editor.save().unwrap();
    let mut editor = PdfEditor::open(&bytes, OpenOptions::default()).unwrap();
    editor.set_default_font(font).unwrap();
    command(
        &mut editor,
        Command::AddText {
            page: 0,
            at: [50., 470.],
            text: "Привет".into(),
            size: 15.,
            color: [0., 0., 0.],
        },
    );
    let doc = load(&editor);
    let text = doc.extract_text(&[1]).unwrap();
    assert!(text.contains("Zażółć — Ελληνικά"), "{text}");
    assert!(text.contains("Привет"), "{text}");
    let programs = doc
        .objects
        .values()
        .filter(|object| object.as_dict().is_ok_and(|dict| dict.has(b"FontFile2")))
        .count();
    assert_eq!(programs, 1);
}

#[test]
fn unsupported_unicode_fails_without_a_font_and_is_atomic() {
    let mut editor = editor(1);
    let original = editor.save().unwrap();
    assert!(editor
        .apply(&[Command::AddText {
            page: 0,
            at: [50., 500.],
            text: "中文".into(),
            size: 12.,
            color: [0., 0., 0.]
        }])
        .is_err());
    assert_eq!(editor.save().unwrap(), original);
}

#[test]
fn native_annotations_have_appearances_and_keep_thread_identity() {
    let mut editor = editor(1);
    let result = editor
        .apply(&[Command::AddAnnotation {
            page: 0,
            annotation: Annotation {
                kind: AnnotationKind::Note,
                rect: [50., 60., 74., 84.],
                contents: "Review this".into(),
                author: "Reviewer".into(),
                ..Default::default()
            },
        }])
        .unwrap();
    let id = result[0].object_id.unwrap();
    command(
        &mut editor,
        Command::AddAnnotation {
            page: 0,
            annotation: Annotation {
                rect: [80., 60., 104., 84.],
                contents: "Reply".into(),
                reply_to: Some(id),
                ..Default::default()
            },
        },
    );
    command(
        &mut editor,
        Command::UpdateAnnotation {
            page: 0,
            index: 0,
            expected_id: Some(id),
            patch: AnnotationPatch {
                contents: Some("Updated comment".into()),
                state: Some(ReviewState::Completed),
                ..Default::default()
            },
        },
    );
    let info = editor.inspect().unwrap();
    let notes = &info.pages[0].annotations;
    assert_eq!(notes.len(), 2);
    assert!(notes[0].has_appearance);
    assert_eq!(notes[0].contents.as_deref(), Some("Updated comment"));
    assert_eq!(notes[1].reply_to, Some(id));
    assert_eq!(notes[0].state.as_deref(), Some("Completed"));
    command(
        &mut editor,
        Command::DeleteAnnotation {
            page: 0,
            index: 0,
            expected_id: Some(id),
        },
    );
    assert!(editor.inspect().unwrap().pages[0].annotations.is_empty());
}

#[test]
fn annotation_comment_patch_preserves_unknown_keys_and_appearance() {
    let (bytes, _, _) = fixture(1);
    let mut doc = Document::load_mem(&bytes).unwrap();
    let page = doc.get_pages()[&1];
    let ap=doc.add_object(Stream::new(dictionary!{"Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),20.into(),20.into()]},b"0 0 20 20 re f".to_vec()));
    let annot=doc.add_object(dictionary!{"Type"=>"Annot","Subtype"=>"Text","Rect"=>vec![20.into(),30.into(),40.into(),50.into()],"Contents"=>Object::string_literal("before"),"VendorPrivate"=>Object::string_literal("keep"),"AP"=>dictionary!{"N"=>ap}});
    doc.get_dictionary_mut(page)
        .unwrap()
        .set("Annots", vec![Object::Reference(annot)]);
    let mut editor = PdfEditor::open(&serialize(&mut doc), OpenOptions::default()).unwrap();
    command(
        &mut editor,
        Command::UpdateAnnotation {
            page: 0,
            index: 0,
            expected_id: Some(annot.into()),
            patch: AnnotationPatch {
                contents: Some("after".into()),
                ..Default::default()
            },
        },
    );
    let saved = load(&editor);
    let node = saved.get_dictionary(annot).unwrap();
    assert_eq!(
        node.get(b"VendorPrivate").unwrap().as_str().unwrap(),
        b"keep"
    );
    assert_eq!(
        node.get(b"AP")
            .unwrap()
            .as_dict()
            .unwrap()
            .get(b"N")
            .unwrap()
            .as_reference()
            .unwrap(),
        ap
    );
}

#[test]
fn form_creation_filling_and_roundtrip_preserve_editable_widgets() {
    let mut editor = editor(2);
    editor
        .set_default_font(include_bytes!(
            "../../pdf-studio-document/assets/DejaVuSans.ttf"
        ))
        .unwrap();
    for (page, field) in [
        (
            0,
            NewField {
                name: "Customer".into(),
                rect: [50., 400., 300., 430.],
                kind: NewFieldKind::Text {
                    multiline: false,
                    value: "Initial".into(),
                },
                required: true,
                read_only: false,
                font_size: 12.,
            },
        ),
        (
            1,
            NewField {
                name: "Approved".into(),
                rect: [50., 400., 70., 420.],
                kind: NewFieldKind::Checkbox { checked: false },
                required: false,
                read_only: false,
                font_size: 12.,
            },
        ),
    ] {
        command(&mut editor, Command::AddField { page, field });
    }
    command(
        &mut editor,
        Command::SetFieldValue {
            name: "Customer".into(),
            value: FieldValue::Text("Łukasz Καλημέρα".into()),
        },
    );
    command(
        &mut editor,
        Command::SetFieldValue {
            name: "Approved".into(),
            value: FieldValue::Checked(true),
        },
    );
    let reopened = PdfEditor::open(&editor.save().unwrap(), OpenOptions::default()).unwrap();
    let info = reopened.inspect().unwrap();
    assert_eq!(info.fields.len(), 2);
    assert_eq!(
        info.fields[0].value,
        FieldValue::Text("Łukasz Καλημέρα".into())
    );
    assert_eq!(info.fields[1].value, FieldValue::Checked(true));
    assert!(info
        .fields
        .iter()
        .all(|field| field.editable && field.widgets.len() == 1));
    command(&mut editor, Command::DeletePages { pages: vec![1] });
    assert_eq!(editor.inspect().unwrap().fields.len(), 1);
}

#[test]
fn hierarchical_fields_inherit_type_and_flags_and_update_only_leaf_value() {
    let (input, _, _) = fixture(1);
    let mut doc = Document::load_mem(&input).unwrap();
    let page = doc.get_pages()[&1];
    let parent = doc.new_object_id();
    let leaf=doc.add_object(dictionary!{"T"=>Object::string_literal("Name"),"Parent"=>parent,"Subtype"=>"Widget","Rect"=>vec![40.into(),40.into(),200.into(),65.into()],"P"=>page});
    doc.objects.insert(parent,dictionary!{"T"=>Object::string_literal("Customer"),"FT"=>"Tx","Ff"=>2,"Kids"=>vec![Object::Reference(leaf)]}.into());
    let form = doc.add_object(dictionary! {"Fields"=>vec![Object::Reference(parent)]});
    doc.catalog_mut().unwrap().set("AcroForm", form);
    doc.get_dictionary_mut(page)
        .unwrap()
        .set("Annots", vec![Object::Reference(leaf)]);
    let mut editor = PdfEditor::open(&serialize(&mut doc), OpenOptions::default()).unwrap();
    assert_eq!(editor.inspect().unwrap().fields[0].name, "Customer.Name");
    assert!(editor.inspect().unwrap().fields[0].required);
    command(
        &mut editor,
        Command::SetFieldValue {
            name: "Customer.Name".into(),
            value: FieldValue::Text("Alice".into()),
        },
    );
    let saved = load(&editor);
    assert!(!saved.get_dictionary(parent).unwrap().has(b"V"));
    assert_eq!(
        saved
            .get_dictionary(leaf)
            .unwrap()
            .get(b"V")
            .unwrap()
            .as_str()
            .unwrap(),
        b"Alice"
    );
}

#[test]
fn readonly_and_choice_validation_are_transactional() {
    let mut editor = editor(1);
    command(
        &mut editor,
        Command::AddField {
            page: 0,
            field: NewField {
                name: "Country".into(),
                rect: [30., 100., 200., 130.],
                kind: NewFieldKind::Choice {
                    options: vec![
                        ChoiceOption {
                            export: "pl".into(),
                            display: "Poland".into(),
                        },
                        ChoiceOption {
                            export: "uk".into(),
                            display: "United Kingdom".into(),
                        },
                    ],
                    selected: vec!["pl".into()],
                    multi_select: false,
                    combo: true,
                },
                required: false,
                read_only: false,
                font_size: 12.,
            },
        },
    );
    let before = editor.save().unwrap();
    assert!(editor
        .apply(&[Command::SetFieldValue {
            name: "Country".into(),
            value: FieldValue::Text("unknown".into())
        }])
        .is_err());
    assert_eq!(editor.save().unwrap(), before);
    command(
        &mut editor,
        Command::AddField {
            page: 0,
            field: NewField {
                name: "Locked".into(),
                rect: [30., 50., 200., 80.],
                kind: NewFieldKind::Text {
                    multiline: false,
                    value: "fixed".into(),
                },
                required: false,
                read_only: true,
                font_size: 12.,
            },
        },
    );
    assert!(editor
        .apply(&[Command::SetFieldValue {
            name: "Locked".into(),
            value: FieldValue::Text("changed".into())
        }])
        .is_err());
}

#[test]
fn outlines_use_stable_page_objects_after_reorder() {
    let mut editor = editor(2);
    command(
        &mut editor,
        Command::SetBookmarks {
            bookmarks: vec![Bookmark {
                title: "Chapter α".into(),
                page: 0,
                open: true,
                children: vec![Bookmark {
                    title: "Details".into(),
                    page: 1,
                    open: false,
                    children: vec![],
                }],
            }],
        },
    );
    command(&mut editor, Command::ReorderPages { order: vec![1, 0] });
    let info = editor.inspect().unwrap();
    assert_eq!(info.bookmarks[0].page, Some(1));
    assert_eq!(info.bookmarks[0].children[0].page, Some(0));
}

#[test]
fn merging_preserves_inherited_source_resources() {
    let mut editor = editor(1);
    let source = fixture(2).0;
    editor.merge(&source, &[1], 1).unwrap();
    let info = editor.inspect().unwrap();
    assert_eq!(info.pages.len(), 2);
    assert_eq!(info.pages[1].rotation, 90);
    assert_eq!(info.pages[1].media_box, [10., 20., 610., 820.]);
    assert!(load(&editor)
        .extract_text(&[2])
        .unwrap()
        .contains("Original vector text"));
}

#[test]
fn signature_edit_requires_explicit_opt_in_but_no_op_is_exact() {
    let (input, _, _) = fixture(1);
    let mut doc = Document::load_mem(&input).unwrap();
    doc.add_object(dictionary!{"Type"=>"Sig","ByteRange"=>vec![0.into(),1.into(),2.into(),3.into()],"Contents"=>Object::string_literal("signature-placeholder")});
    let data = serialize(&mut doc);
    let mut editor = PdfEditor::open(&data, OpenOptions::default()).unwrap();
    assert_eq!(editor.save().unwrap(), data);
    assert!(matches!(
        editor.apply(&[Command::SetRotation {
            page: 0,
            degrees: 0
        }]),
        Err(PdfError::SignedDocument)
    ));
    let mut editor = PdfEditor::open(
        &data,
        OpenOptions {
            allow_invalidate_signatures: true,
            ..Default::default()
        },
    )
    .unwrap();
    command(
        &mut editor,
        Command::SetRotation {
            page: 0,
            degrees: 0,
        },
    );
    assert!(editor.inspect().unwrap().has_signatures);
}

#[test]
fn invalid_coordinates_limits_and_json_are_rejected() {
    let mut editor = editor(1);
    assert!(editor
        .apply(&[Command::SetRotation {
            page: 0,
            degrees: 45
        }])
        .is_err());
    assert!(editor
        .apply(&[Command::SetCropBox {
            page: 0,
            rect: [20., 30., f32::NAN, 500.]
        }])
        .is_err());
    assert!(editor
        .apply_json(r#"[{"type":"set_rotation","page":0,"degrees":90,"unexpected":true}]"#)
        .is_err());
    assert!(PdfEditor::open(
        &fixture(1).0,
        OpenOptions {
            max_input_bytes: 10,
            ..Default::default()
        }
    )
    .is_err());
}
