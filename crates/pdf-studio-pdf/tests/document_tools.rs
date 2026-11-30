use lopdf::{
    content::{Content, Operation},
    dictionary, Dictionary, Document, Object, Stream,
};
use pdf_studio_pdf::*;

fn fixture(texts: &[&str]) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let tree = doc.new_object_id();
    let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" });
    let mut pages = Vec::new();
    for text in texts {
        let content = Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec![Object::Name(b"F1".to_vec()), 12.into()]),
                Operation::new("Td", vec![40.into(), 700.into()]),
                Operation::new("Tj", vec![Object::string_literal(*text)]),
                Operation::new("ET", vec![]),
            ],
        }
        .encode()
        .unwrap();
        let stream = doc.add_object(Stream::new(Dictionary::new(), content));
        pages.push(doc.add_object(dictionary! { "Type" => "Page", "Parent" => tree, "MediaBox" => vec![0.into(),0.into(),600.into(),800.into()], "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } }, "Contents" => stream }));
    }
    doc.objects.insert(tree, dictionary! { "Type" => "Pages", "Kids" => pages.iter().copied().map(Object::Reference).collect::<Vec<_>>(), "Count" => texts.len() as i64 }.into());
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
    doc.trailer.set("Root", catalog);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    bytes
}
fn editor(texts: &[&str]) -> PdfEditor {
    PdfEditor::open(&fixture(texts), OpenOptions::default()).unwrap()
}

#[test]
fn unsigned_working_copy_requires_opt_in_is_atomic_and_clears_only_certificate_representations() {
    for direct_signature in [false, true] {
        let mut doc = Document::load_mem(&fixture(&["Original page content survives"])).unwrap();
        let root = doc.trailer.get(b"Root").unwrap().as_reference().unwrap();
        let page = *doc.get_pages().values().next().unwrap();
        let signature = dictionary! {"Type"=>"Sig","Contents"=>Object::string_literal("OLD-CMS-CERTIFICATE-BYTES"),"ByteRange"=>vec![0.into(),1.into(),2.into(),3.into()]};
        let signature = if direct_signature {
            Object::Dictionary(signature)
        } else {
            Object::Reference(doc.add_object(signature))
        };
        let field = doc.new_object_id();
        let appearance = doc.add_object(Stream::new(dictionary!{"Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),100.into(),20.into()]},b"OLD-CERTIFICATE-BADGE".to_vec()));
        let widget = doc.add_object(dictionary!{"Type"=>"Annot","Subtype"=>"Widget","Parent"=>field,"P"=>page,"Rect"=>vec![0.into(),0.into(),100.into(),20.into()],"AP"=>dictionary!{"N"=>appearance},"AS"=>"Signed"});
        doc.objects.insert(field,dictionary!{"FT"=>"Sig","T"=>Object::string_literal("Approval"),"V"=>signature.clone(),"Kids"=>vec![Object::Reference(widget)],"Lock"=>dictionary!{"Type"=>"SigFieldLock","Action"=>"All"}}.into());
        let ink = doc.add_object(dictionary!{"Type"=>"Annot","Subtype"=>"Ink","Rect"=>vec![0.into(),40.into(),100.into(),60.into()],"Contents"=>Object::string_literal("Ordinary drawn signature"),"InkList"=>vec![Object::Array(vec![0.into(),40.into(),100.into(),60.into()])]});
        doc.get_dictionary_mut(page).unwrap().set(
            "Annots",
            vec![Object::Reference(widget), Object::Reference(ink)],
        );
        let form =
            doc.add_object(dictionary! {"Fields"=>vec![Object::Reference(field)],"SigFlags"=>3});
        doc.get_dictionary_mut(root).unwrap().set("AcroForm", form);
        doc.get_dictionary_mut(root).unwrap().set(
            "Perms",
            dictionary! {"DocMDP"=>signature.clone(),"UR3"=>signature},
        );
        doc.get_dictionary_mut(root)
            .unwrap()
            .set("DSS", dictionary! {"Certs"=>Vec::<Object>::new()});
        doc.get_dictionary_mut(root).unwrap().set("Timestamp",dictionary!{"Type"=>"DocTimeStamp","Contents"=>Object::string_literal("OLD-TIMESTAMP-TOKEN"),"ByteRange"=>vec![0.into(),1.into(),2.into(),3.into()]});
        let mut original = Vec::new();
        doc.save_to(&mut original).unwrap();
        let mut guarded = PdfEditor::open(&original, OpenOptions::default()).unwrap();
        assert!(matches!(
            guarded.apply(&[Command::Production {
                command: ProductionCommand::RemoveSignatures
            }]),
            Err(PdfError::SignedDocument)
        ));
        assert_eq!(guarded.save().unwrap(), original);
        let mut editable = PdfEditor::open(
            &original,
            OpenOptions {
                allow_invalidate_signatures: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(editable
            .apply(&[
                Command::Production {
                    command: ProductionCommand::RemoveSignatures
                },
                Command::Production {
                    command: ProductionCommand::SetPageLabels {
                        ranges: vec![PageLabelRange {
                            page: 999,
                            style: "D".into(),
                            prefix: String::new(),
                            start: 1
                        }]
                    }
                }
            ])
            .is_err());
        assert_eq!(editable.save().unwrap(), original);
        editable
            .apply(&[Command::Production {
                command: ProductionCommand::RemoveSignatures,
            }])
            .unwrap();
        let unsigned = editable.save_checkpoint().unwrap();
        assert!(!editable.inspect().unwrap().has_signatures);
        assert!(!editable.inspect().unwrap().dirty);
        for marker in [
            b"OLD-CMS-CERTIFICATE-BYTES".as_slice(),
            b"OLD-CERTIFICATE-BADGE",
            b"OLD-TIMESTAMP-TOKEN",
        ] {
            assert!(!unsigned.windows(marker.len()).any(|bytes| bytes == marker));
        }
        let reopened = PdfEditor::open(&unsigned, OpenOptions::default()).unwrap();
        assert!(!reopened.inspect().unwrap().has_signatures);
        assert_eq!(
            reopened.text_runs(0).unwrap()[0].text.as_deref(),
            Some("Original page content survives")
        );
        let raw = Document::load_mem(&unsigned).unwrap();
        let catalog = raw.catalog().unwrap();
        assert!(!catalog.has(b"Perms"));
        assert!(!catalog.has(b"DSS"));
        assert!(!catalog.has(b"Timestamp"));
        assert!(!catalog
            .get_deref(b"AcroForm", &raw)
            .unwrap()
            .as_dict()
            .unwrap()
            .has(b"SigFlags"));
        let field = raw.get_dictionary(field).unwrap();
        assert!(!field.has(b"V"));
        assert!(!field.has(b"Lock"));
        assert_eq!(field.get(b"FT").unwrap().as_name().unwrap(), b"Sig");
        let widget = raw.get_dictionary(widget).unwrap();
        assert!(!widget.has(b"AP"));
        assert!(!widget.has(b"AS"));
        assert_eq!(
            raw.get_dictionary(ink)
                .unwrap()
                .get(b"Contents")
                .unwrap()
                .as_str()
                .unwrap(),
            b"Ordinary drawn signature"
        );
    }
}

#[test]
fn attachment_bytes_names_and_association_survive_roundtrip_and_remove() {
    let mut pdf = editor(&["Evidence"]);
    let options = AttachmentOptions {
        name: "résumé.txt".into(),
        description: "Author supplied evidence".into(),
        mime_type: "text/plain".into(),
        relationship: "Data".into(),
    };
    pdf.add_attachment(&options, b"untouched binary\0\xff")
        .unwrap();
    let mut pdf = PdfEditor::open(&pdf.save().unwrap(), OpenOptions::default()).unwrap();
    let entry = pdf.production().unwrap().attachments.remove(0);
    assert_eq!(entry.name, "résumé.txt");
    assert_eq!(
        pdf.attachment(&entry.id).unwrap(),
        b"untouched binary\0\xff"
    );
    pdf.apply(&[Command::Production {
        command: ProductionCommand::RenameAttachment {
            id: entry.id.clone(),
            name: "Reviewed.txt".into(),
            description: Some("Checked".into()),
        },
    }])
    .unwrap();
    assert_eq!(
        pdf.production().unwrap().attachments[0].name,
        "Reviewed.txt"
    );
    pdf.apply(&[Command::Production {
        command: ProductionCommand::RemoveAttachment { id: entry.id },
    }])
    .unwrap();
    let saved = Document::load_mem(&pdf.save().unwrap()).unwrap();
    assert!(pdf.production().unwrap().attachments.is_empty());
    assert!(
        !saved.objects.values().any(|o| o.as_stream().is_ok_and(|s| s
            .dict
            .get(b"Type")
            .and_then(Object::as_name)
            .ok()
            == Some(b"EmbeddedFile")))
    );
}

#[test]
fn direct_and_unnamed_attachments_are_editable_and_removal_clears_all_live_references() {
    for direct in [false, true] {
        for named in [false, true] {
            let mut doc = Document::load_mem(&fixture(&["Attachment references"])).unwrap();
            let stream = doc.add_object(Stream::new(
                dictionary! {"Type"=>"EmbeddedFile"},
                b"UNIQUE-ATTACHMENT-PAYLOAD".to_vec(),
            ));
            let spec = dictionary! {"Type"=>"Filespec","F"=>Object::string_literal("evidence.txt"),"EF"=>dictionary!{"F"=>stream}};
            let value = if direct {
                Object::Dictionary(spec)
            } else {
                Object::Reference(doc.add_object(spec))
            };
            let root = doc.trailer.get(b"Root").unwrap().as_reference().unwrap();
            if named {
                doc.get_dictionary_mut(root).unwrap().set("Names",dictionary!{"EmbeddedFiles"=>dictionary!{"Names"=>vec![Object::string_literal("entry"),value.clone()]}});
            }
            let annotation = doc.add_object(dictionary!{"Type"=>"Annot","Subtype"=>"FileAttachment","Rect"=>vec![0.into(),0.into(),10.into(),10.into()],"FS"=>value.clone()});
            let alias = doc.add_object(Object::Reference(annotation));
            let page = *doc.get_pages().values().next().unwrap();
            doc.get_dictionary_mut(page).unwrap().set("Annots",vec![Object::Reference(alias),Object::Dictionary(dictionary!{"Type"=>"Annot","Subtype"=>"FileAttachment","Rect"=>vec![20.into(),0.into(),30.into(),10.into()],"FS"=>value.clone()})]);
            let associated = doc.add_object(vec![value.clone()]);
            doc.get_dictionary_mut(root).unwrap().set("AF", associated);
            doc.get_dictionary_mut(page).unwrap().set(
                "PrivateData",
                dictionary! {"Nested"=>dictionary!{"AF"=>vec![value]}},
            );
            let mut bytes = Vec::new();
            doc.save_to(&mut bytes).unwrap();
            let mut pdf = PdfEditor::open(&bytes, OpenOptions::default()).unwrap();
            let entries = pdf.production().unwrap().attachments;
            assert_eq!(entries.len(), 1, "direct={direct}, named={named}");
            assert_eq!(
                pdf.attachment(&entries[0].id).unwrap(),
                b"UNIQUE-ATTACHMENT-PAYLOAD"
            );
            pdf.apply(&[Command::Production {
                command: ProductionCommand::RenameAttachment {
                    id: entries[0].id.clone(),
                    name: "renamed.txt".into(),
                    description: None,
                },
            }])
            .unwrap();
            let entries = pdf.production().unwrap().attachments;
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].name, "renamed.txt");
            pdf.apply(&[Command::Production {
                command: ProductionCommand::RemoveAttachment {
                    id: entries[0].id.clone(),
                },
            }])
            .unwrap();
            assert!(pdf.production().unwrap().attachments.is_empty());
            let bytes = pdf.save().unwrap();
            assert!(!bytes
                .windows(b"UNIQUE-ATTACHMENT-PAYLOAD".len())
                .any(|window| window == b"UNIQUE-ATTACHMENT-PAYLOAD"));
            let saved = Document::load_mem(&bytes).unwrap();
            assert!(!saved
                .objects
                .values()
                .any(|value| value.as_stream().is_ok_and(|stream| stream
                    .dict
                    .get(b"Type")
                    .and_then(Object::as_name)
                    .ok()
                    == Some(b"EmbeddedFile"))));
            assert!(saved
                .get_dictionary(page)
                .unwrap()
                .get(b"Annots")
                .unwrap()
                .as_array()
                .unwrap()
                .is_empty());
        }
    }
}

#[test]
fn invalid_production_batch_does_not_mutate_document_or_fonts() {
    let mut pdf = editor(&["Atomic"]);
    let original = pdf.save().unwrap();
    assert!(pdf
        .apply(&[
            Command::Production {
                command: ProductionCommand::SetPageLabels {
                    ranges: vec![PageLabelRange {
                        page: 0,
                        style: "r".into(),
                        prefix: "Annex ".into(),
                        start: 2
                    }]
                }
            },
            Command::Production {
                command: ProductionCommand::SetPageBoxes {
                    pages: vec![0],
                    crop: None,
                    bleed: None,
                    trim: Some([-1., 0., 599., 799.]),
                    art: None
                }
            },
        ])
        .is_err());
    assert_eq!(pdf.save().unwrap(), original);
}

#[test]
fn page_labels_xmp_boxes_and_print_preferences_survive_reopen() {
    let mut pdf = editor(&["one", "two"]);
    let xml = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"/></x:xmpmeta>";
    pdf.apply(&[
        Command::Production {
            command: ProductionCommand::SetPageLabels {
                ranges: vec![PageLabelRange {
                    page: 0,
                    style: "R".into(),
                    prefix: "Appendix ".into(),
                    start: 3,
                }],
            },
        },
        Command::Production {
            command: ProductionCommand::SetXmp { xml: xml.into() },
        },
        Command::Production {
            command: ProductionCommand::SetPageBoxes {
                pages: vec![0, 1],
                crop: None,
                bleed: Some([5., 5., 595., 795.]),
                trim: Some([10., 10., 590., 790.]),
                art: None,
            },
        },
        Command::Production {
            command: ProductionCommand::SetViewerPreferences {
                display_title: true,
                reading_direction: "R2L".into(),
                print_scaling: false,
                duplex: "DuplexFlipLongEdge".into(),
            },
        },
    ])
    .unwrap();
    let pdf = PdfEditor::open(&pdf.save().unwrap(), OpenOptions::default()).unwrap();
    let info = pdf.production().unwrap();
    assert_eq!(info.xmp.as_deref(), Some(xml));
    assert_eq!(info.page_labels[0].start, 3);
    assert_eq!(info.page_boxes[1].trim, Some([10., 10., 590., 790.]));
    let report = pdf.preflight(PreflightProfile::Print).unwrap();
    assert!(!report.certification);
    assert!(report
        .findings
        .iter()
        .any(|f| f.code == "font.not_embedded"));
    assert!(!report.findings.iter().any(|f| f.code == "page.no_trim"));
}

#[test]
fn xml_dtd_and_incomplete_xml_are_rejected_without_change() {
    let mut pdf = editor(&["safe"]);
    let before = pdf.save().unwrap();
    for xml in [
        "<!DOCTYPE x SYSTEM 'file:///etc/passwd'><x/>",
        "<x>",
        "<x/><y/>",
        "<x></y>",
        "outside<x/>",
        "<x/>outside",
        "<![CDATA[outside]]><x/>",
        "<x>&unknown;</x>",
        "<x>&#0;</x>",
        "<x a='&#0;'/>",
        "<x a='&unknown;'/>",
        "<x a='1' a='2'/>",
        "<x a=unquoted/>",
        "<x a='<'/>",
        "<x a='1'b='2'/>",
        "<x>]]></x>",
        "<x><!-- invalid -- comment --></x>",
        "<x><1invalid/></x>",
        "<x unbound:a='1'/>",
        "<unbound:x/>",
        "<x xmlns:a='urn:test' xmlns:b='urn:test' a:z='1' b:z='2'/>",
        "<x xmlns:a='urn:test&amp;x' xmlns:b='urn:test&#38;x' a:z='1' b:z='2'/>",
        "<?xml version='1.1'?><x/>",
        "<?xml version='1.0' encoding='UTF-16'?><x/>",
        "<x><?xml version='1.0'?></x>",
        " <?xml version='1.0'?><x/>",
        "<x>\u{1}</x>",
    ] {
        assert!(
            pdf.apply(&[Command::Production {
                command: ProductionCommand::SetXmp { xml: xml.into() }
            }])
            .is_err(),
            "{xml}"
        );
        assert_eq!(pdf.save().unwrap(), before);
    }
    for xml in [
        "<?xml version='1.0' encoding='utf-8'?><x a='&amp;'>&#x1f642;&lt;<![CDATA[<text>]]></x>",
        "<?xpacket begin='\u{feff}'?><x xmlns='urn:x' xmlns:p='urn:p' p:a='1'/><?xpacket end='w'?>",
        "<é:élément xmlns:é='urn:test'/>",
    ] {
        pdf.apply(&[Command::Production {
            command: ProductionCommand::SetXmp { xml: xml.into() },
        }])
        .unwrap();
    }
}

#[test]
fn aes256_export_requires_password_and_permissions_survive() {
    let pdf = editor(&["Confidential original text"]);
    let options = ProtectionOptions {
        copy: false,
        print: true,
        modify: false,
        ..Default::default()
    };
    let first = pdf
        .save_protected(&options, "open-secret", "owner-secret")
        .unwrap();
    let second = pdf
        .save_protected(&options, "open-secret", "owner-secret")
        .unwrap();
    assert_ne!(
        first, second,
        "each export must use fresh random file encryption key and IVs"
    );
    assert!(!first
        .windows(26)
        .any(|v| v == b"Confidential original text"));
    assert!(PdfEditor::open(&first, OpenOptions::default()).is_err());
    assert!(PdfEditor::open(
        &first,
        OpenOptions {
            password: Some("wrong".into()),
            ..Default::default()
        }
    )
    .is_err());
    let protected = PdfEditor::open(
        &first,
        OpenOptions {
            password: Some("open-secret".into()),
            allow_decrypted_output: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(protected.inspect().unwrap().encrypted_input);
    assert_eq!(
        protected.text_runs(0).unwrap()[0].text.as_deref(),
        Some("Confidential original text")
    );
    let unlocked = protected.save_decrypted().unwrap();
    assert!(
        !PdfEditor::open(&unlocked, OpenOptions::default())
            .unwrap()
            .inspect()
            .unwrap()
            .encrypted_input
    );
    let raw = Document::load_mem_with_options(
        &first,
        lopdf::LoadOptions {
            password: Some("open-secret".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let permissions = raw.encryption_state.unwrap().permissions();
    assert!(permissions.contains(lopdf::Permissions::PRINTABLE));
    assert!(!permissions.contains(lopdf::Permissions::COPYABLE));
    assert!(pdf.save_protected(&options, "same", "same").is_err());
    assert!(
        pdf.save_protected(&options, "open", "\u{ad}").is_err(),
        "owner password cannot normalize to empty"
    );
    assert!(
        pdf.save_protected(&options, "\u{ad}", "owner").is_err(),
        "a nonempty open password cannot silently become empty"
    );
    assert!(
        pdf.save_protected(&options, "IX", "\u{2168}").is_err(),
        "SASLprep-equivalent credentials must remain distinct"
    );
    let unicode = pdf
        .save_protected(&options, "文書を開く", "owner-秘密")
        .unwrap();
    assert!(PdfEditor::open(
        &unicode,
        OpenOptions {
            password: Some("文書を開く".into()),
            ..Default::default()
        }
    )
    .is_ok());
}

#[test]
fn checkpoints_preserve_untouched_encryption_and_reset_edited_source_policy() {
    let source = editor(&["Original encrypted source"])
        .save_protected(
            &ProtectionOptions::default(),
            "checkpoint-user",
            "checkpoint-owner",
        )
        .unwrap();
    let options = OpenOptions {
        password: Some("checkpoint-user".into()),
        allow_decrypted_output: true,
        ..Default::default()
    };
    let mut editor = PdfEditor::open(&source, options).unwrap();
    assert_eq!(editor.save_checkpoint().unwrap(), source);
    assert!(editor.inspect().unwrap().encrypted_input);
    editor
        .apply(&[Command::SetMetadata {
            metadata: MetadataPatch {
                title: Some("Decrypted working copy".into()),
                ..Default::default()
            },
        }])
        .unwrap();
    let output = editor.save_checkpoint().unwrap();
    let reopened = PdfEditor::open(&output, OpenOptions::default()).unwrap();
    assert!(!editor.inspect().unwrap().encrypted_input);
    assert_eq!(
        serde_json::to_value(editor.inspect().unwrap()).unwrap(),
        serde_json::to_value(reopened.inspect().unwrap()).unwrap()
    );
    assert_eq!(editor.save().unwrap(), output);
}

#[test]
fn search_reports_native_occurrences_and_word_boundaries() {
    let pdf = editor(&["Cat catalog CAT", "Second cat"]);
    let result = pdf
        .search(&SearchQuery {
            text: "cat".into(),
            whole_word: true,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(result.matches.len(), 3);
    assert_eq!(result.matches[1].byte_start, 12);
    assert_eq!(result.matches[2].page, 1);
    let capped = pdf
        .search(&SearchQuery {
            text: "cat".into(),
            max_results: 1,
            ..Default::default()
        })
        .unwrap();
    assert!(capped.truncated);
    assert!(!pdf.inspect().unwrap().dirty);
}

#[test]
fn comparison_aligns_inserted_pages_and_ignores_object_numbering() {
    let first = editor(&["Alpha", "Beta", "Gamma"]);
    let next = editor(&["Alpha", "Inserted", "Beta", "Gamma"]);
    let result = first.compare(&next).unwrap();
    assert_eq!(result.unchanged_pages, 3);
    assert_eq!(result.changes.len(), 1);
    assert_eq!(result.changes[0].kind, "added");
    assert_eq!(result.changes[0].after_page, Some(1));
    let changed = editor(&["Alpha", "Edited Beta", "Gamma"]);
    let result = first.compare(&changed).unwrap();
    assert_eq!(result.unchanged_pages, 2);
    assert_eq!(result.changes[0].kind, "changed");
    assert_eq!(result.changes[0].before_text, "Beta");
    assert_eq!(result.changes[0].after_text, "Edited Beta");
    assert!(!result.changes[0].after_bounds.is_empty());
}

#[test]
fn selected_occurrences_can_join_a_layer_and_follow_visibility() {
    let mut pdf = editor(&["Layered text"]);
    pdf.apply(&[Command::Layers {
        command: LayerCommand::Create {
            name: "Review overlay".into(),
            visible: true,
        },
    }])
    .unwrap();
    let layer = pdf.layers().unwrap().layers[0].id.clone();
    let object = pdf.objects(0).unwrap().remove(0);
    let before = object.bounds;
    pdf.apply(&[Command::EditObjects {
        page: 0,
        targets: vec![ObjectTarget {
            id: object.id,
            fingerprint: object.fingerprint,
        }],
        edit: ObjectEdit::AssignLayer { id: layer.clone() },
    }])
    .unwrap();
    assert_eq!(pdf.objects(0).unwrap()[0].bounds, before);
    pdf.apply(&[Command::Layers {
        command: LayerCommand::SetVisibility {
            id: layer.clone(),
            visible: false,
            configuration: None,
        },
    }])
    .unwrap();
    assert!(!pdf.objects(0).unwrap()[0].visible);
    assert!(!pdf.objects(0).unwrap()[0].capabilities.transform);
    let mut pdf = PdfEditor::open(&pdf.save().unwrap(), OpenOptions::default()).unwrap();
    pdf.apply(&[Command::Layers {
        command: LayerCommand::SetVisibility {
            id: layer,
            visible: true,
            configuration: None,
        },
    }])
    .unwrap();
    assert!(pdf.objects(0).unwrap()[0].visible);
    assert_eq!(
        pdf.objects(0).unwrap()[0].text.as_deref(),
        Some("Layered text")
    );
}

#[test]
fn invisible_optional_content_still_updates_subsequent_graphics_state() {
    let mut doc = Document::load_mem(&fixture(&["placeholder"])).unwrap();
    let layer =
        doc.add_object(dictionary! {"Type"=>"OCG","Name"=>Object::string_literal("hidden")});
    let catalog = doc.trailer.get(b"Root").unwrap().as_reference().unwrap();
    doc.get_dictionary_mut(catalog).unwrap().set("OCProperties",dictionary!{"OCGs"=>vec![Object::Reference(layer)],"D"=>dictionary!{"BaseState"=>"ON","OFF"=>vec![Object::Reference(layer)]}});
    let page = *doc.get_pages().values().next().unwrap();
    let resources = doc
        .get_dictionary(page)
        .unwrap()
        .get(b"Resources")
        .unwrap()
        .as_dict()
        .unwrap()
        .clone();
    let mut resources = resources;
    resources.set("Properties", dictionary! {"Hidden"=>layer});
    doc.get_dictionary_mut(page)
        .unwrap()
        .set("Resources", resources);
    let content=doc.add_object(Stream::new(Dictionary::new(),b"/OC /Hidden BDC\n2 0 0 2 10 20 cm\n0 0 8 8 re f\nEMC\nBT /F1 12 Tf 40 100 Td (Visible after hidden state) Tj ET\n".to_vec()));
    doc.get_dictionary_mut(page)
        .unwrap()
        .set("Contents", content);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    let pdf = PdfEditor::open(&bytes, OpenOptions::default()).unwrap();
    let objects = pdf.objects(0).unwrap();
    assert!(!objects.iter().find(|o| o.kind == "path").unwrap().visible);
    let visible = objects.iter().find(|o| o.kind == "text").unwrap();
    assert!(visible.visible);
    assert_eq!(visible.matrix, [2., 0., 0., 2., 10., 20.]);
    assert!(visible.bounds[0] >= 89. && visible.bounds[0] <= 91.);
}
