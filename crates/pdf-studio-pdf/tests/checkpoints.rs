use lopdf::{dictionary, xref::XrefType, Dictionary, Document, LoadOptions, Object, Stream};
use pdf_studio_pdf::{
    AccessibilityCommand, Annotation, AnnotationKind, CheckpointDelta, CheckpointKind, Command,
    FieldPropertiesPatch, FieldValue, FormDataFormat, FormWorkflowCommand, MetadataPatch, NewField,
    NewFieldKind, OpenOptions, PdfEditor, ProductionCommand, ProtectionOptions,
    SanitizationOptions, StructurePatch,
};
use std::sync::Arc;

fn fixture(pages: usize, payload_bytes: usize, modern: bool) -> Vec<u8> {
    let mut doc = Document::with_version(if modern { "1.7" } else { "1.4" });
    if !modern {
        doc.reference_table.cross_reference_type = XrefType::CrossReferenceTable;
    }
    let tree = doc.new_object_id();
    let font = doc.add_object(dictionary! {"Type"=>"Font", "Subtype"=>"Type1", "BaseFont"=>"Helvetica", "Encoding"=>"WinAnsiEncoding"});
    let resources = doc.add_object(dictionary! {"Font"=>dictionary! {"F1"=>font}});
    let pages = (0..pages)
        .map(|index| {
            let content = doc.add_object(Stream::new(
                Dictionary::new(),
                format!("BT /F1 12 Tf 20 160 Td (Original page {index}) Tj ET").into_bytes(),
            ));
            doc.add_object(dictionary! {"Type"=>"Page", "Parent"=>tree, "Contents"=>content})
        })
        .collect::<Vec<_>>();
    doc.objects.insert(
        tree,
        dictionary! {"Type"=>"Pages", "Count"=>pages.len() as i64,
        "Kids"=>pages.iter().copied().map(Object::Reference).collect::<Vec<_>>(),
        "Resources"=>resources, "MediaBox"=>vec![0.into(),0.into(),200.into(),200.into()]}
        .into(),
    );
    let payload = doc.add_object(Stream::new(Dictionary::new(), vec![73; payload_bytes]));
    let private = doc.add_object(Stream::new(
        Dictionary::new(),
        b"PRIVATE-REVISION-SECRET".to_vec(),
    ));
    let root = doc.add_object(dictionary! {"Type"=>"Catalog", "Pages"=>tree,
    "RetainedPayload"=>payload, "PdfStudioPrivateSource"=>private});
    doc.trailer.set("Root", root);
    let mut bytes = Vec::new();
    if modern {
        doc.save_modern(&mut bytes).unwrap();
    } else {
        doc.save_to(&mut bytes).unwrap();
    }
    bytes
}

fn compose(bytes: &mut Vec<u8>, delta: &CheckpointDelta) {
    assert_eq!(delta.base_length, bytes.len());
    match delta.kind {
        CheckpointKind::Append => bytes.extend_from_slice(&delta.bytes),
        CheckpointKind::Replace => *bytes = delta.bytes.clone(),
        CheckpointKind::Unchanged => assert!(delta.bytes.is_empty()),
    }
    assert_eq!(bytes.len(), delta.length);
}

fn strict(bytes: &[u8]) -> Document {
    Document::load_mem_with_options(
        bytes,
        LoadOptions {
            strict: true,
            ..Default::default()
        },
    )
    .unwrap()
}

fn contains(bytes: &[u8], text: &[u8]) -> bool {
    bytes.windows(text.len()).any(|window| window == text)
}

fn field_source(password: bool) -> Vec<u8> {
    let mut editor = PdfEditor::open(&fixture(1, 1024, false), OpenOptions::default()).unwrap();
    editor
        .apply(&[Command::AddField {
            page: 0,
            field: NewField {
                name: "private".into(),
                rect: [10., 10., 150., 40.],
                kind: NewFieldKind::Text {
                    multiline: false,
                    value: String::new(),
                },
                required: false,
                read_only: false,
                font_size: 12.,
            },
        }])
        .unwrap();
    let id = editor.inspect().unwrap().fields[0].object_id;
    let mut doc = strict(&editor.save().unwrap());
    let node = doc.get_dictionary_mut((id.number, id.generation)).unwrap();
    if password {
        node.set("Ff", 1 << 13);
    }
    for (key, secret) in [
        ("V", "SOURCE-CURRENT-SECRET"),
        ("DV", "SOURCE-DEFAULT-SECRET"),
        ("RV", "SOURCE-RICH-SECRET"),
    ] {
        node.set(key, Object::string_literal(secret));
    }
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    bytes
}

fn empty_form_import(format: FormDataFormat) -> Command {
    let data = match format {
        FormDataFormat::Xfdf => br#"<xfdf xmlns="http://ns.adobe.com/xfdf/"><fields><field name="private"><value/></field></fields></xfdf>"#.to_vec(),
        FormDataFormat::Fdf => {
            let mut doc = Document::with_version("1.2");
            let field = doc.add_object(dictionary! {"T"=>Object::string_literal("private"), "V"=>Object::string_literal("")});
            let root = doc.add_object(dictionary! {"FDF"=>dictionary! {"Fields"=>vec![Object::Reference(field)]}});
            doc.trailer.set("Root", root);
            let mut bytes = Vec::new();
            doc.save_to(&mut bytes).unwrap();
            bytes[..5].copy_from_slice(b"%FDF-");
            bytes
        }
    };
    Command::FormWorkflow {
        command: FormWorkflowCommand::ImportValues {
            format,
            data,
            ignore_unknown: false,
        },
    }
}

#[test]
fn password_clears_and_empty_form_imports_erase_previous_source_secrets() {
    for command in [
        Command::SetFieldValue {
            name: "private".into(),
            value: FieldValue::Empty,
        },
        Command::SetFieldValue {
            name: "private".into(),
            value: FieldValue::Text(String::new()),
        },
        empty_form_import(FormDataFormat::Fdf),
        empty_form_import(FormDataFormat::Xfdf),
    ] {
        let source = field_source(true);
        assert!(contains(&source, b"SOURCE-CURRENT-SECRET"));
        let mut editor = PdfEditor::open(&source, OpenOptions::default()).unwrap();
        editor.apply(&[command]).unwrap();
        let delta = editor.save_checkpoint_delta().unwrap();
        assert_eq!(delta.kind, CheckpointKind::Replace);
        for secret in [
            b"SOURCE-CURRENT-SECRET".as_slice(),
            b"SOURCE-DEFAULT-SECRET",
            b"SOURCE-RICH-SECRET",
        ] {
            assert!(!contains(&delta.bytes, secret));
        }
        let reopened = PdfEditor::open(&delta.bytes, OpenOptions::default()).unwrap();
        assert_eq!(
            reopened.inspect().unwrap().fields[0].value,
            FieldValue::Empty
        );
        let doc = strict(&delta.bytes);
        let id = reopened.inspect().unwrap().fields[0].object_id;
        let node = doc.get_dictionary((id.number, id.generation)).unwrap();
        assert!(!node.has(b"V") && !node.has(b"DV") && !node.has(b"RV"));
    }
}

#[test]
fn empty_text_and_free_text_annotation_replacements_remove_old_history() {
    let source = fixture(1, 1024, false);
    let mut editor = PdfEditor::open(&source, OpenOptions::default()).unwrap();
    editor
        .apply(&[Command::ReplaceTextRun {
            page: 0,
            run: 0,
            expected_text: "Original page 0".into(),
            text: String::new(),
        }])
        .unwrap();
    let delta = editor.save_checkpoint_delta().unwrap();
    assert_eq!(delta.kind, CheckpointKind::Replace);
    assert!(!contains(&delta.bytes, b"Original page 0"));

    let annotation = Annotation {
        kind: AnnotationKind::FreeText,
        rect: [20., 40., 180., 80.],
        contents: "ANNOTATION-PRIVATE-SECRET".into(),
        author: "Author".into(),
        ..Default::default()
    };
    editor
        .apply(&[Command::AddAnnotation {
            page: 0,
            annotation: annotation.clone(),
        }])
        .unwrap();
    let source = editor.save_checkpoint().unwrap();
    assert!(contains(&source, b"ANNOTATION-PRIVATE-SECRET"));
    editor
        .apply(&[Command::ReplaceAnnotation {
            page: 0,
            index: 0,
            expected_id: None,
            annotation: Annotation {
                contents: String::new(),
                ..annotation
            },
        }])
        .unwrap();
    let delta = editor.save_checkpoint_delta().unwrap();
    assert_eq!(delta.kind, CheckpointKind::Replace);
    assert!(!contains(&delta.bytes, b"ANNOTATION-PRIVATE-SECRET"));
    assert_eq!(
        PdfEditor::open(&delta.bytes, OpenOptions::default())
            .unwrap()
            .inspect()
            .unwrap()
            .pages[0]
            .annotations[0]
            .contents
            .as_deref(),
        Some("")
    );
}

#[test]
fn blank_drawing_geometry_replacements_still_append_and_failed_clears_do_not_commit() {
    let mut editor = PdfEditor::open(&fixture(1, 1024, false), OpenOptions::default()).unwrap();
    let mut annotation = Annotation {
        kind: AnnotationKind::Rectangle,
        rect: [20., 30., 80., 90.],
        ..Default::default()
    };
    editor
        .apply(&[Command::AddAnnotation {
            page: 0,
            annotation: annotation.clone(),
        }])
        .unwrap();
    let mut bytes = editor.save_checkpoint().unwrap();
    assert!(editor
        .apply(&[
            Command::ReplaceTextRun {
                page: 0,
                run: 0,
                expected_text: "Original page 0".into(),
                text: String::new()
            },
            Command::SetRotation {
                page: 99,
                degrees: 90
            },
        ])
        .is_err());
    annotation.rect = [30., 40., 90., 100.];
    editor
        .apply(&[Command::ReplaceAnnotation {
            page: 0,
            index: 0,
            expected_id: None,
            annotation,
        }])
        .unwrap();
    let delta = editor.save_checkpoint_delta().unwrap();
    assert_eq!(delta.kind, CheckpointKind::Append);
    compose(&mut bytes, &delta);
    let reopened = PdfEditor::open(&bytes, OpenOptions::default()).unwrap();
    assert_eq!(
        reopened.inspect().unwrap().pages[0].annotations[0].rect,
        Some([30., 40., 90., 100.])
    );
    assert_eq!(
        reopened.text_runs(0).unwrap()[0].text.as_deref(),
        Some("Original page 0")
    );
}

#[test]
fn explicit_default_value_and_accessibility_property_clears_compact() {
    let mut editor = PdfEditor::open(&field_source(false), OpenOptions::default()).unwrap();
    editor
        .apply(&[Command::FormWorkflow {
            command: FormWorkflowCommand::PatchField {
                name: "private".into(),
                patch: FieldPropertiesPatch {
                    clear: vec!["default_value".into()],
                    ..Default::default()
                },
            },
        }])
        .unwrap();
    let delta = editor.save_checkpoint_delta().unwrap();
    assert_eq!(delta.kind, CheckpointKind::Replace);
    assert!(!contains(&delta.bytes, b"SOURCE-DEFAULT-SECRET"));

    editor
        .apply(&[Command::Accessibility {
            command: AccessibilityCommand::CreateNode {
                parent: None,
                index: 0,
                role: "Sect".into(),
                page: Some(0),
            },
        }])
        .unwrap();
    let id = editor.accessibility().unwrap().nodes[0].id.clone();
    editor
        .apply(&[Command::Accessibility {
            command: AccessibilityCommand::PatchNode {
                id: id.clone(),
                patch: StructurePatch {
                    alt_text: Some("STRUCTURE-PRIVATE-SECRET".into()),
                    ..Default::default()
                },
            },
        }])
        .unwrap();
    let source = editor.save_checkpoint().unwrap();
    assert!(contains(&source, b"STRUCTURE-PRIVATE-SECRET"));
    editor
        .apply(&[Command::Accessibility {
            command: AccessibilityCommand::PatchNode {
                id,
                patch: StructurePatch {
                    clear: vec!["alt_text".into()],
                    ..Default::default()
                },
            },
        }])
        .unwrap();
    let delta = editor.save_checkpoint_delta().unwrap();
    assert_eq!(delta.kind, CheckpointKind::Replace);
    assert!(!contains(&delta.bytes, b"STRUCTURE-PRIVATE-SECRET"));
    assert!(PdfEditor::open(&delta.bytes, OpenOptions::default())
        .unwrap()
        .accessibility()
        .unwrap()
        .nodes[0]
        .alt_text
        .is_none());
}

#[test]
fn replacing_xfa_datasets_removes_old_packet_and_native_value_history() {
    let mut doc = strict(&field_source(false));
    let form_id = doc
        .catalog()
        .unwrap()
        .get(b"AcroForm")
        .unwrap()
        .as_reference()
        .unwrap();
    let dataset = doc.add_object(Stream::new(Dictionary::new(), br#"<xfa:datasets xmlns:xfa="http://www.xfa.org/schema/xfa-data/1.0/"><xfa:data><form><private>XFA-PRIVATE-SECRET</private></form></xfa:data></xfa:datasets>"#.to_vec()));
    doc.get_dictionary_mut(form_id).unwrap().set(
        "XFA",
        vec![
            Object::string_literal("datasets"),
            Object::Reference(dataset),
        ],
    );
    let mut source = Vec::new();
    doc.save_to(&mut source).unwrap();
    let mut editor = PdfEditor::open(&source, OpenOptions::default()).unwrap();
    editor.apply(&[Command::FormWorkflow { command: FormWorkflowCommand::ImportXfaDatasets {
        xml: r#"<xfa:datasets xmlns:xfa="http://www.xfa.org/schema/xfa-data/1.0/"><xfa:data><form><private/></form></xfa:data></xfa:datasets>"#.into(), synchronize_acroform: true,
    } }]).unwrap();
    let delta = editor.save_checkpoint_delta().unwrap();
    assert_eq!(delta.kind, CheckpointKind::Replace);
    assert!(!contains(&delta.bytes, b"XFA-PRIVATE-SECRET"));
    assert!(!contains(&delta.bytes, b"SOURCE-CURRENT-SECRET"));
    let reopened = PdfEditor::open(&delta.bytes, OpenOptions::default()).unwrap();
    assert!(match &reopened.inspect().unwrap().fields[0].value {
        FieldValue::Empty => true,
        FieldValue::Text(value) => value.is_empty(),
        _ => false,
    });
    assert_eq!(reopened.form_workflows().unwrap().xfa.data[0].value, "");
}

#[test]
fn shared_source_parsing_and_graph_clones_do_not_copy_large_streams() {
    let bytes = Arc::new(fixture(3, 2 * 1024 * 1024, false));
    let original = bytes.clone();
    let doc = Document::load_shared_with_options(bytes.clone(), LoadOptions::default()).unwrap();
    let id = doc
        .catalog()
        .unwrap()
        .get(b"RetainedPayload")
        .unwrap()
        .as_reference()
        .unwrap();
    let data = &doc.get_object(id).unwrap().as_stream().unwrap().content;
    assert_eq!(data.len(), 2 * 1024 * 1024);
    assert!((data.as_ptr() as usize) >= bytes.as_ptr() as usize);
    assert!((data.as_ptr() as usize + data.len()) <= bytes.as_ptr() as usize + bytes.len());
    let mut cloned = doc.clone();
    assert!(data.shares_storage(&cloned.get_object(id).unwrap().as_stream().unwrap().content));
    cloned
        .get_object_mut(id)
        .unwrap()
        .as_stream_mut()
        .unwrap()
        .content[0] = 2;
    assert_eq!(data[0], 73);
    assert_eq!(
        cloned.get_object(id).unwrap().as_stream().unwrap().content[0],
        2
    );
    assert_eq!(bytes, original);
}

#[test]
fn incremental_replacements_reopen_across_table_and_object_stream_sources() {
    for modern in [false, true] {
        let mut bytes = fixture(3, 2 * 1024 * 1024, modern);
        let source = bytes.clone();
        let mut editor = PdfEditor::open_owned(bytes.clone(), OpenOptions::default()).unwrap();
        for index in 0..4 {
            let previous = editor.text_runs(0).unwrap()[0].text.clone().unwrap();
            let text = format!("Changed revision {index}");
            editor
                .apply(&[Command::ReplaceTextRun {
                    page: 0,
                    run: 0,
                    expected_text: previous,
                    text: text.clone(),
                }])
                .unwrap();
            let delta = editor.save_checkpoint_delta().unwrap();
            assert_eq!(delta.kind, CheckpointKind::Append);
            assert!(
                delta.bytes.len() < 16 * 1024,
                "unchanged payload was copied into a checkpoint"
            );
            assert!(delta.changed_objects < 8);
            compose(&mut bytes, &delta);
            assert!(bytes.starts_with(&source));
            let parsed = strict(&bytes);
            assert_eq!(parsed.get_pages().len(), 3);
            assert_eq!(parsed.xref_section_count, index + 2);
            let reopened = PdfEditor::open(&bytes, OpenOptions::default()).unwrap();
            assert_eq!(
                reopened.inspect().unwrap().version,
                editor.inspect().unwrap().version
            );
            assert_eq!(
                reopened.text_runs(0).unwrap()[0].text.as_deref(),
                Some(text.as_str())
            );
            assert_eq!(
                reopened.text_runs(2).unwrap()[0].text.as_deref(),
                Some("Original page 2")
            );
            assert_eq!(editor.save().unwrap(), bytes);
            assert_eq!(editor.save_checkpoint().unwrap(), bytes);
        }
        let compact = editor.save_compacted().unwrap();
        assert_eq!(strict(&compact).xref_section_count, 1);
        assert!(!compact
            .windows(b"Original page 0".len())
            .any(|part| part == b"Original page 0"));
        assert!(!compact
            .windows(b"Changed revision 0".len())
            .any(|part| part == b"Changed revision 0"));
        assert_eq!(
            PdfEditor::open(&compact, OpenOptions::default())
                .unwrap()
                .text_runs(0)
                .unwrap()[0]
                .text
                .as_deref(),
            Some("Changed revision 3")
        );
    }
}

#[test]
fn failed_batch_preserves_original_and_dirty_incremental_baseline() {
    let mut bytes = fixture(2, 1024 * 1024, false);
    let mut editor = PdfEditor::open(&bytes, OpenOptions::default()).unwrap();
    editor
        .apply(&[Command::ReplaceTextRun {
            page: 0,
            run: 0,
            expected_text: "Original page 0".into(),
            text: "Committed first change".into(),
        }])
        .unwrap();
    let before = editor.save().unwrap();
    assert!(editor
        .apply(&[
            Command::ReplaceTextRun {
                page: 0,
                run: 0,
                expected_text: "Committed first change".into(),
                text: "Must roll back".into()
            },
            Command::SetRotation {
                page: 99,
                degrees: 90
            },
        ])
        .is_err());
    assert_eq!(editor.save().unwrap(), before);
    compose(&mut bytes, &editor.save_checkpoint_delta().unwrap());
    assert_eq!(
        PdfEditor::open(&bytes, OpenOptions::default())
            .unwrap()
            .text_runs(0)
            .unwrap()[0]
            .text
            .as_deref(),
        Some("Committed first change")
    );
    assert!(editor
        .apply(&[Command::SetRotation {
            page: 99,
            degrees: 90
        }])
        .is_err());
    assert_eq!(
        editor.save_checkpoint_delta().unwrap().kind,
        CheckpointKind::Unchanged
    );
    assert_eq!(editor.save().unwrap(), bytes);
}

#[test]
fn sanitization_and_page_deletion_replace_the_complete_source() {
    for delete_page in [false, true] {
        let mut bytes = fixture(3, 1024, false);
        let mut editor = PdfEditor::open(&bytes, OpenOptions::default()).unwrap();
        editor
            .apply(&[Command::SetMetadata {
                metadata: MetadataPatch {
                    title: Some("Working revision".into()),
                    ..Default::default()
                },
            }])
            .unwrap();
        compose(&mut bytes, &editor.save_checkpoint_delta().unwrap());
        let command = if delete_page {
            Command::DeletePages { pages: vec![0] }
        } else {
            Command::Production {
                command: ProductionCommand::Sanitize {
                    options: SanitizationOptions {
                        private_data: true,
                        ..Default::default()
                    },
                },
            }
        };
        editor.apply(&[command]).unwrap();
        let delta = editor.save_checkpoint_delta().unwrap();
        assert_eq!(delta.kind, CheckpointKind::Replace);
        compose(&mut bytes, &delta);
        assert_eq!(strict(&bytes).xref_section_count, 1);
        let removed: &[u8] = if delete_page {
            b"Original page 0"
        } else {
            b"PRIVATE-REVISION-SECRET"
        };
        assert!(!bytes.windows(removed.len()).any(|part| part == removed));
        assert_eq!(
            strict(&bytes).get_pages().len(),
            if delete_page { 2 } else { 3 }
        );
        // Following safe edits can append to the freshly compacted checkpoint.
        editor
            .apply(&[Command::SetRotation {
                page: 0,
                degrees: 90,
            }])
            .unwrap();
        let next = editor.save_checkpoint_delta().unwrap();
        assert_eq!(next.kind, CheckpointKind::Append);
        compose(&mut bytes, &next);
        assert_eq!(strict(&bytes).xref_section_count, 2);
    }
}

#[test]
fn incremental_history_is_compacted_at_a_bounded_chain_length() {
    let mut bytes = fixture(1, 1024, false);
    let mut editor = PdfEditor::open(&bytes, OpenOptions::default()).unwrap();
    let mut replacements = 0;
    for index in 0..70 {
        editor
            .apply(&[Command::SetRotation {
                page: 0,
                degrees: (((index + 1) % 4) * 90) as i32,
            }])
            .unwrap();
        let delta = editor.save_checkpoint_delta().unwrap();
        replacements += usize::from(delta.kind == CheckpointKind::Replace);
        compose(&mut bytes, &delta);
        let doc = strict(&bytes);
        assert!(doc.xref_section_count <= 64);
    }
    assert_eq!(replacements, 1);
    assert_eq!(editor.inspect().unwrap().pages[0].rotation, 180);
}

#[test]
fn source_with_leading_bytes_rewrites_before_incremental_use() {
    let mut bytes = b"leading bytes\n".to_vec();
    bytes.extend(fixture(1, 1024, false));
    let mut editor = PdfEditor::open(&bytes, OpenOptions::default()).unwrap();
    editor
        .apply(&[Command::SetRotation {
            page: 0,
            degrees: 90,
        }])
        .unwrap();
    let delta = editor.save_checkpoint_delta().unwrap();
    assert_eq!(delta.kind, CheckpointKind::Replace);
    compose(&mut bytes, &delta);
    assert!(bytes.starts_with(b"%PDF-"));
    assert_eq!(strict(&bytes).xref_section_count, 1);
}

#[test]
fn decrypted_input_forces_a_clean_checkpoint_and_resets_policy() {
    let source = PdfEditor::open(&fixture(2, 1024, false), OpenOptions::default())
        .unwrap()
        .save_protected(
            &ProtectionOptions::default(),
            "user-password",
            "owner-password",
        )
        .unwrap();
    let options = OpenOptions {
        password: Some("user-password".into()),
        allow_decrypted_output: true,
        ..Default::default()
    };
    let mut editor = PdfEditor::open(&source, options).unwrap();
    assert_eq!(
        editor.save_checkpoint_delta().unwrap().kind,
        CheckpointKind::Unchanged
    );
    assert_eq!(editor.save().unwrap(), source);
    editor
        .apply(&[Command::SetRotation {
            page: 0,
            degrees: 90,
        }])
        .unwrap();
    let delta = editor.save_checkpoint_delta().unwrap();
    assert_eq!(delta.kind, CheckpointKind::Replace);
    let reopened = PdfEditor::open(&delta.bytes, OpenOptions::default()).unwrap();
    assert!(!reopened.inspect().unwrap().encrypted_input);
    assert_eq!(
        serde_json::to_value(editor.inspect().unwrap()).unwrap(),
        serde_json::to_value(reopened.inspect().unwrap()).unwrap()
    );
    editor
        .apply(&[Command::SetRotation {
            page: 1,
            degrees: 180,
        }])
        .unwrap();
    assert_eq!(
        editor.save_checkpoint_delta().unwrap().kind,
        CheckpointKind::Append
    );
}

#[test]
fn repaired_source_rewrites_before_incremental_use() {
    let original = fixture(2, 1024, false);
    let position = original
        .windows(9)
        .rposition(|part| part == b"startxref")
        .unwrap();
    let mut bytes = original[..position].to_vec();
    bytes.extend_from_slice(b"startxref\n1\n%%EOF");
    let mut editor = PdfEditor::open(
        &bytes,
        OpenOptions {
            strict: false,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(editor
        .inspect()
        .unwrap()
        .warnings
        .iter()
        .any(|warning| warning.contains("repaired")));
    editor
        .apply(&[Command::SetRotation {
            page: 0,
            degrees: 90,
        }])
        .unwrap();
    let delta = editor.save_checkpoint_delta().unwrap();
    assert_eq!(delta.kind, CheckpointKind::Replace);
    assert_eq!(strict(&delta.bytes).xref_section_count, 1);
    assert!(strict(&delta.bytes).xref_recovery.is_none());
}

#[test]
fn crossing_the_input_admission_limit_compacts_or_fails_atomically() {
    let source = fixture(1, 1024, false);
    let options = OpenOptions {
        max_input_bytes: source.len() + 200,
        ..Default::default()
    };
    let mut editor = PdfEditor::open(&source, options.clone()).unwrap();
    editor
        .apply(&[Command::SetRotation {
            page: 0,
            degrees: 90,
        }])
        .unwrap();
    let delta = editor.save_checkpoint_delta().unwrap();
    assert_eq!(delta.kind, CheckpointKind::Replace);
    assert!(delta.bytes.len() <= options.max_input_bytes);
    PdfEditor::open(&delta.bytes, options).unwrap();

    let mut editor = PdfEditor::open(
        &source,
        OpenOptions {
            max_input_bytes: source.len() + 200,
            ..Default::default()
        },
    )
    .unwrap();
    editor
        .apply(&[Command::AddText {
            page: 0,
            at: [10., 20.],
            text: "A".repeat(2048),
            size: 12.,
            color: [0., 0., 0.],
        }])
        .unwrap();
    let model = serde_json::to_value(editor.inspect().unwrap()).unwrap();
    let complete = editor.save().unwrap();
    assert!(matches!(
        editor.save_checkpoint_delta(),
        Err(pdf_studio_pdf::PdfError::Limit(_))
    ));
    assert_eq!(
        serde_json::to_value(editor.inspect().unwrap()).unwrap(),
        model
    );
    assert_eq!(editor.save().unwrap(), complete);
    assert_eq!(editor.inspect().unwrap().original_bytes, source.len());
}

#[test]
fn cold_reopened_incremental_sources_export_clean_decrypted_and_protected_files() {
    let mut bytes = fixture(2, 1024, false);
    let mut editor = PdfEditor::open(&bytes, OpenOptions::default()).unwrap();
    for index in 0..3 {
        editor
            .apply(&[Command::SetRotation {
                page: 0,
                degrees: (index + 1) * 90,
            }])
            .unwrap();
        compose(&mut bytes, &editor.save_checkpoint_delta().unwrap());
    }
    let reopened = PdfEditor::open(&bytes, OpenOptions::default()).unwrap();
    let decrypted = reopened.save_decrypted().unwrap();
    assert_eq!(strict(&decrypted).xref_section_count, 1);
    assert_eq!(
        PdfEditor::open(&decrypted, OpenOptions::default())
            .unwrap()
            .inspect()
            .unwrap()
            .pages[0]
            .rotation,
        270
    );
    let protected = reopened
        .save_protected(&ProtectionOptions::default(), "open", "owner")
        .unwrap();
    let checked = PdfEditor::open(
        &protected,
        OpenOptions {
            password: Some("open".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(checked.inspect().unwrap().pages[0].rotation, 270);
    assert!(checked.inspect().unwrap().encrypted_input);
}
