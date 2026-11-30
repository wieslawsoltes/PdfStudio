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
    assert_eq!(editor.save_checkpoint().unwrap(), bytes);
}

#[test]
fn page_index_tracks_structural_commands_inside_batches_and_rolls_back() {
    let mut editor = editor(3);
    let original = editor.inspect().unwrap().pages;
    editor
        .apply(&[
            Command::ReorderPages {
                order: vec![2, 0, 1],
            },
            Command::DeletePages { pages: vec![1] },
            Command::InsertBlankPage {
                index: 1,
                width: 600.,
                height: 800.,
            },
            Command::AddText {
                page: 1,
                at: [50., 500.],
                text: "Inserted page".into(),
                size: 12.,
                color: [0., 0., 0.],
            },
            Command::SetRotation {
                page: 2,
                degrees: 270,
            },
        ])
        .unwrap();
    let info = editor.inspect().unwrap();
    assert_eq!(info.pages[0].object_id, original[2].object_id);
    assert_eq!(info.pages[2].object_id, original[1].object_id);
    assert_eq!(info.pages[2].rotation, 270);
    assert_eq!(
        editor.text_runs(1).unwrap()[0].text.as_deref(),
        Some("Inserted page")
    );
    assert_eq!(
        editor.objects(1).unwrap()[0].text.as_deref(),
        Some("Inserted page")
    );
    let before = editor.save().unwrap();
    let before_info = serde_json::to_value(info).unwrap();
    assert!(editor
        .apply(&[
            Command::ReorderPages {
                order: vec![2, 1, 0]
            },
            Command::SetRotation {
                page: 99,
                degrees: 0
            },
        ])
        .is_err());
    assert_eq!(editor.save().unwrap(), before);
    assert_eq!(
        serde_json::to_value(editor.inspect().unwrap()).unwrap(),
        before_info
    );
    assert!(matches!(editor.objects(3), Err(PdfError::NotFound(_))));
    assert!(matches!(editor.text_runs(3), Err(PdfError::NotFound(_))));
    assert!(matches!(editor.images(3), Err(PdfError::NotFound(_))));

    editor.merge(&fixture(1).0, &[0], 1).unwrap();
    assert_eq!(editor.inspect().unwrap().pages.len(), 4);
    assert_eq!(
        editor.text_runs(1).unwrap()[0].text.as_deref(),
        Some("Original vector text")
    );
    assert_eq!(
        editor.text_runs(2).unwrap()[0].text.as_deref(),
        Some("Inserted page")
    );
}

#[test]
fn checkpoint_matches_reopen_occurrences_fonts_forms_and_later_object_allocation() {
    use lopdf::xref::XrefType;
    let font = include_bytes!("../../pdf-studio-document/assets/DejaVuSans.ttf");
    for format in [
        XrefType::CrossReferenceTable,
        XrefType::CrossReferenceStream,
    ] {
        let mut document = Document::load_mem(&fixture(2).0).unwrap();
        document.reference_table.cross_reference_type = format;
        let mut editor =
            PdfEditor::open(&serialize(&mut document), OpenOptions::default()).unwrap();
        editor.set_default_font(font).unwrap();
        editor
            .apply(&[
                Command::AddText {
                    page: 0,
                    at: [50.25, 500.75],
                    text: "Zażółć Ελληνικά".into(),
                    size: 15.125,
                    color: [0.1, 0.2, 0.3],
                },
                Command::AddAnnotation {
                    page: 0,
                    annotation: Annotation {
                        rect: [40., 80., 80., 120.],
                        contents: "Checkpoint note".into(),
                        ..Default::default()
                    },
                },
                Command::AddField {
                    page: 1,
                    field: NewField {
                        name: "Name".into(),
                        rect: [40., 100., 240., 130.],
                        kind: NewFieldKind::Text {
                            value: "Saved form".into(),
                            multiline: false,
                        },
                        required: false,
                        read_only: false,
                        font_size: 12.,
                    },
                },
            ])
            .unwrap();
        let before_objects = serde_json::to_value(editor.objects(0).unwrap()).unwrap();
        let saved = editor.save_checkpoint().unwrap();
        assert!(!editor.inspect().unwrap().dirty);
        assert_eq!(editor.inspect().unwrap().original_bytes, saved.len());
        assert_eq!(editor.save().unwrap(), saved);
        assert_eq!(editor.save_checkpoint().unwrap(), saved);
        let mut reopened = PdfEditor::open(&saved, OpenOptions::default()).unwrap();
        reopened.set_default_font(font).unwrap();
        assert_eq!(
            serde_json::to_value(editor.inspect().unwrap()).unwrap(),
            serde_json::to_value(reopened.inspect().unwrap()).unwrap()
        );
        assert_eq!(
            serde_json::to_value(editor.fonts().unwrap()).unwrap(),
            serde_json::to_value(reopened.fonts().unwrap()).unwrap()
        );
        assert_eq!(
            serde_json::to_value(editor.form_workflows().unwrap()).unwrap(),
            serde_json::to_value(reopened.form_workflows().unwrap()).unwrap()
        );
        assert_eq!(
            serde_json::to_value(editor.accessibility().unwrap()).unwrap(),
            serde_json::to_value(reopened.accessibility().unwrap()).unwrap()
        );
        assert_eq!(
            serde_json::to_value(editor.objects(0).unwrap()).unwrap(),
            before_objects
        );
        for page in 0..2 {
            assert_eq!(
                serde_json::to_value(editor.objects(page).unwrap()).unwrap(),
                serde_json::to_value(reopened.objects(page).unwrap()).unwrap()
            );
            assert_eq!(
                serde_json::to_value(editor.text_runs(page).unwrap()).unwrap(),
                serde_json::to_value(reopened.text_runs(page).unwrap()).unwrap()
            );
            assert_eq!(
                serde_json::to_value(editor.images(page).unwrap()).unwrap(),
                serde_json::to_value(reopened.images(page).unwrap()).unwrap()
            );
        }
        let object = editor
            .objects(0)
            .unwrap()
            .into_iter()
            .find(|object| object.text.as_deref() == Some("Zażółć Ελληνικά"))
            .unwrap();
        let next = [
            Command::EditObjects {
                page: 0,
                targets: vec![ObjectTarget {
                    id: object.id,
                    fingerprint: object.fingerprint,
                }],
                edit: ObjectEdit::Transform {
                    matrix: [1., 0., 0., 1., 5.5, 3.25],
                },
            },
            Command::AddText {
                page: 1,
                at: [60., 400.],
                text: "Next edit".into(),
                size: 14.,
                color: [0., 0., 0.],
            },
        ];
        editor.apply(&next).unwrap();
        reopened.apply(&next).unwrap();
        assert_eq!(editor.save().unwrap(), reopened.save().unwrap());
    }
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
    let saved = load(&editor);
    let node = saved.get_dictionary(id.into()).unwrap();
    let appearance = node
        .get(b"AP")
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"N")
        .unwrap()
        .as_reference()
        .unwrap();
    let operations = Content::decode(
        &saved
            .get_object(appearance)
            .unwrap()
            .as_stream()
            .unwrap()
            .content,
    )
    .unwrap();
    for operation in operations
        .operations
        .iter()
        .filter(|operation| matches!(operation.operator.as_str(), "J" | "j"))
    {
        assert!(
            operation.operands[0].as_i64().is_ok(),
            "PDF line-cap/join operands must be integers for strict renderers"
        );
    }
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
fn page_deletion_prunes_calculation_order_for_a_field_with_separate_widgets() {
    let (input, _, _) = fixture(2);
    let mut doc = Document::load_mem(&input).unwrap();
    let pages = doc.get_pages();
    let group = doc.new_object_id();
    let field = doc.new_object_id();
    let widget = doc.add_object(dictionary! {
        "Type"=>"Annot","Subtype"=>"Widget","Parent"=>field,"P"=>pages[&1],
        "Rect"=>vec![40.into(),50.into(),140.into(),80.into()],
    });
    doc.objects.insert(
        field,
        dictionary! {
            "FT"=>"Tx","T"=>Object::string_literal("Removed"),"Parent"=>group,
            "V"=>Object::string_literal("Original value"),"Kids"=>vec![widget.into()],
        }
        .into(),
    );
    doc.objects.insert(
        group,
        dictionary! {
            "T"=>Object::string_literal("Group"),"Kids"=>vec![field.into()],
        }
        .into(),
    );
    let kept = doc.add_object(dictionary! {
        "Type"=>"Annot","Subtype"=>"Widget","FT"=>"Tx","T"=>Object::string_literal("Retained"),
        "P"=>pages[&2],"Rect"=>vec![40.into(),50.into(),140.into(),80.into()],
    });
    let form = doc.add_object(dictionary! {
        "Fields"=>vec![group.into(),kept.into()],"CO"=>vec![field.into(),kept.into()],
        "VendorData"=>Object::string_literal("unchanged"),
    });
    doc.catalog_mut().unwrap().set("AcroForm", form);
    doc.get_dictionary_mut(pages[&1])
        .unwrap()
        .set("Annots", vec![widget.into()]);
    doc.get_dictionary_mut(pages[&2])
        .unwrap()
        .set("Annots", vec![kept.into()]);
    let mut editor = PdfEditor::open(&serialize(&mut doc), OpenOptions::default()).unwrap();
    command(&mut editor, Command::DeletePages { pages: vec![0] });
    let info = editor.inspect().unwrap();
    assert_eq!(info.fields.len(), 1);
    assert_eq!(info.fields[0].name, "Retained");
    let saved = load(&editor);
    let form = saved.get_dictionary(form).unwrap();
    assert_eq!(
        form.get(b"CO").unwrap().as_array().unwrap(),
        &vec![Object::Reference(kept)]
    );
    assert_eq!(
        form.get(b"VendorData").unwrap().as_str().unwrap(),
        b"unchanged"
    );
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

#[test]
fn jpeg_insertion_replacement_and_transform_preserve_other_content() {
    let mut editor = editor(2);
    let jpeg = include_bytes!("fixtures/quadrants.jpg");
    editor.add_jpeg(0, [50., 300., 150., 400.], jpeg).unwrap();
    let images = editor.images(0).unwrap();
    assert_eq!(images.len(), 1);
    assert_eq!((images[0].width, images[0].height), (8, 8));
    assert!(editor.images(1).unwrap().is_empty());
    let image = editor.image_placements(0).unwrap().remove(0);
    assert_eq!(image.matrix, [100., 0., 0., 100., 50., 300.]);
    command(
        &mut editor,
        Command::SetImageTransform {
            page: 0,
            operation: image.operation,
            expected_resource: image.resource_name.clone(),
            expected_matrix: image.matrix,
            matrix: [0., 180., -140., 0., 350., 200.],
        },
    );
    let moved = editor.image_placements(0).unwrap().remove(0);
    for (actual, expected) in moved.matrix.iter().zip([0., 180., -140., 0., 350., 200.]) {
        assert!((actual - expected).abs() < 0.001);
    }
    let doc = load(&editor);
    assert!(doc
        .extract_text(&[1])
        .unwrap()
        .contains("Original vector text"));
    assert!(doc
        .extract_text(&[2])
        .unwrap()
        .contains("Original vector text"));
    let before = editor.save().unwrap();
    assert!(editor
        .apply(&[Command::DeleteImage {
            page: 0,
            operation: moved.operation,
            expected_resource: "wrong".into(),
            expected_matrix: moved.matrix
        }])
        .is_err());
    assert_eq!(editor.save().unwrap(), before);
    editor.replace_jpeg(0, &moved.resource_name, jpeg).unwrap();
    command(
        &mut editor,
        Command::DeleteImage {
            page: 0,
            operation: moved.operation,
            expected_resource: moved.resource_name,
            expected_matrix: moved.matrix,
        },
    );
    assert!(editor.image_placements(0).unwrap().is_empty());
}

#[test]
fn image_replacement_copies_shared_resource_dictionary() {
    let (input, _, _) = fixture(2);
    let mut source = Document::load_mem(&input).unwrap();
    let pages = source.get_pages();
    let image=source.add_object(Stream::new(dictionary!{"Type"=>"XObject","Subtype"=>"Image","Width"=>1,"Height"=>1,"ColorSpace"=>"DeviceRGB","BitsPerComponent"=>8},vec![255,0,0]));
    let root = source
        .catalog()
        .unwrap()
        .get(b"Pages")
        .unwrap()
        .as_reference()
        .unwrap();
    let resources = source
        .get_dictionary(root)
        .unwrap()
        .get(b"Resources")
        .unwrap()
        .as_reference()
        .unwrap();
    source
        .get_dictionary_mut(resources)
        .unwrap()
        .set("XObject", dictionary! {"OriginalImage"=>image});
    let mut editor = PdfEditor::open(&serialize(&mut source), OpenOptions::default()).unwrap();
    editor
        .replace_jpeg(0, "OriginalImage", include_bytes!("fixtures/quadrants.jpg"))
        .unwrap();
    let saved = load(&editor);
    assert_eq!(editor.images(0).unwrap()[0].width, 8);
    assert_eq!(editor.images(1).unwrap()[0].width, 1);
    assert_eq!(
        saved
            .get_dictionary(pages[&2])
            .unwrap()
            .get(b"Parent")
            .unwrap()
            .as_reference()
            .unwrap(),
        root
    );
}

#[test]
fn text_form_appearance_honors_transparency_alignment_color_and_auto_size() {
    let (input, _, _) = fixture(1);
    let mut doc = Document::load_mem(&input).unwrap();
    let page = doc.get_pages()[&1];
    let field=doc.add_object(dictionary!{"FT"=>"Tx","T"=>Object::string_literal("Aligned"),"Subtype"=>"Widget","Rect"=>vec![40.into(),40.into(),240.into(),75.into()],"P"=>page,"DA"=>Object::string_literal("/Helv 0 Tf 0.2 0.3 0.7 rg"),"Q"=>2});
    let form = doc
        .add_object(dictionary! {"Fields"=>vec![Object::Reference(field)],"NeedAppearances"=>true});
    doc.catalog_mut().unwrap().set("AcroForm", form);
    doc.get_dictionary_mut(page)
        .unwrap()
        .set("Annots", vec![Object::Reference(field)]);
    let mut editor = PdfEditor::open(&serialize(&mut doc), OpenOptions::default()).unwrap();
    command(
        &mut editor,
        Command::SetFieldValue {
            name: "Aligned".into(),
            value: FieldValue::Text("Aligned".into()),
        },
    );
    let doc = load(&editor);
    let widget = doc.get_dictionary(field).unwrap();
    let ap = widget
        .get(b"AP")
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"N")
        .unwrap()
        .as_reference()
        .unwrap();
    let content =
        Content::decode(&doc.get_object(ap).unwrap().as_stream().unwrap().content).unwrap();
    assert!(!content
        .operations
        .iter()
        .any(|operation| operation.operator == "f"));
    let color = content
        .operations
        .iter()
        .find(|operation| operation.operator == "rg")
        .unwrap();
    assert_eq!(
        color
            .operands
            .iter()
            .map(|value| value.as_float().unwrap())
            .collect::<Vec<_>>(),
        vec![0.2, 0.3, 0.7]
    );
    let position = content
        .operations
        .iter()
        .find(|operation| operation.operator == "Tm")
        .unwrap();
    assert!(position.operands[4].as_float().unwrap() > 4.);
    let size = content
        .operations
        .iter()
        .find(|operation| operation.operator == "Tf")
        .unwrap()
        .operands[1]
        .as_float()
        .unwrap();
    assert!(size > 0.);
    assert!(!doc
        .get_dictionary(form)
        .unwrap()
        .get(b"NeedAppearances")
        .unwrap()
        .as_bool()
        .unwrap());
}

#[test]
fn content_edits_preserve_filtered_inline_images_while_replacing_text() {
    let (input, content, _) = fixture(1);
    let mut doc = Document::load_mem(&input).unwrap();
    let stream = doc
        .get_object_mut(content)
        .unwrap()
        .as_stream_mut()
        .unwrap();
    stream
        .content
        .extend_from_slice(b"\nq BI /W 1 /H 1 /BPC 8 /CS /RGB /F /AHx ID ff0000> EI Q\n");
    stream.dict.set("Length", stream.content.len() as i64);
    let input = serialize(&mut doc);
    let mut editor = PdfEditor::open(&input, OpenOptions::default()).unwrap();
    let runs = editor.text_runs(0).unwrap();
    assert!(runs[0].editable);
    editor
        .apply(&[Command::ReplaceTextRun {
            page: 0,
            run: 0,
            expected_text: "Original vector text".into(),
            text: "Changed".into(),
        }])
        .unwrap();
    let saved = editor.save().unwrap();
    let reopened = PdfEditor::open(&saved, OpenOptions::default()).unwrap();
    assert_eq!(
        reopened.text_runs(0).unwrap()[0].text.as_deref(),
        Some("Changed")
    );
    assert_eq!(
        reopened
            .objects(0)
            .unwrap()
            .iter()
            .filter(|object| object.kind == "image")
            .count(),
        1
    );
    let document = Document::load_mem(&saved).unwrap();
    let page = *document.get_pages().get(&1).unwrap();
    let content = document.get_page_content(page);
    assert!(content
        .windows(b"ff0000>".len())
        .any(|bytes| bytes == b"ff0000>"));
}
