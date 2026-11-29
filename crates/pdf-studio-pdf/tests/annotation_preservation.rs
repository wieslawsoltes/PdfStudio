use lopdf::{dictionary, Dictionary, Document, Object, ObjectId};
use pdf_studio_pdf::{Annotation, Command, OpenOptions, PdfEditor};

fn fixture() -> (Document, ObjectId) {
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let page = doc.add_object(dictionary! {
        "Type"=>"Page", "Parent"=>pages, "MediaBox"=>vec![0.into(),0.into(),612.into(),792.into()],
    });
    doc.objects.insert(
        pages,
        dictionary! {"Type"=>"Pages","Kids"=>vec![page.into()],"Count"=>1}.into(),
    );
    let catalog = doc.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
    doc.trailer.set("Root", catalog);
    (doc, page)
}

fn bytes(doc: &mut Document) -> Vec<u8> {
    let mut data = vec![];
    doc.save_to(&mut data).unwrap();
    data
}

fn note(text: &str) -> Dictionary {
    dictionary! {
        "Type"=>"Annot", "Subtype"=>"Text", "Contents"=>Object::string_literal(text),
        "Rect"=>vec![50.into(),60.into(),74.into(),84.into()],
    }
}

#[test]
fn replacement_keeps_flags_popup_vendor_data_review_state_and_reply_identity() {
    for flags in [None, Some(4 | 64 | 128 | 512)] {
        let (mut doc, page) = fixture();
        let root = doc.add_object(note("Original"));
        let popup = doc.add_object(dictionary! {"Type"=>"Annot","Subtype"=>"Popup","Parent"=>root});
        let mut reply = note("Reply");
        reply.set("IRT", root);
        let reply = doc.add_object(reply);
        let node = doc.get_dictionary_mut(root).unwrap();
        node.set("Popup", popup);
        node.set("VendorKey", Object::string_literal("preserve"));
        node.set("State", Object::string_literal("Accepted"));
        node.set("StateModel", Object::string_literal("Review"));
        if let Some(flags) = flags {
            node.set("F", flags);
        }
        doc.get_dictionary_mut(page)
            .unwrap()
            .set("Annots", vec![root.into(), popup.into(), reply.into()]);
        let original_reply = doc.get_object(reply).unwrap().clone();
        let original_popup = doc.get_object(popup).unwrap().clone();
        let mut editor = PdfEditor::open(&bytes(&mut doc), OpenOptions::default()).unwrap();
        editor
            .apply(&[Command::ReplaceAnnotation {
                page: 0,
                index: 0,
                expected_id: Some(root.into()),
                annotation: Annotation {
                    rect: [120., 130., 144., 154.],
                    contents: "Moved and edited".into(),
                    ..Default::default()
                },
            }])
            .unwrap();
        let saved = Document::load_mem(&editor.save().unwrap()).unwrap();
        let node = saved.get_dictionary(root).unwrap();
        assert_eq!(node.get(b"F").ok().and_then(|v| v.as_i64().ok()), flags);
        assert_eq!(node.get(b"Popup").unwrap().as_reference().unwrap(), popup);
        assert_eq!(
            node.get(b"VendorKey").unwrap().as_str().unwrap(),
            b"preserve"
        );
        assert_eq!(node.get(b"State").unwrap().as_str().unwrap(), b"Accepted");
        assert_eq!(
            node.get(b"Contents").unwrap().as_str().unwrap(),
            b"Moved and edited"
        );
        assert_eq!(saved.get_object(reply).unwrap(), &original_reply);
        assert_eq!(saved.get_object(popup).unwrap(), &original_popup);
        assert!(node.has(b"AP"));
    }
}

#[test]
fn replacing_a_reply_preserves_its_parent_when_no_new_parent_is_requested() {
    let (mut doc, page) = fixture();
    let root = doc.add_object(note("Root"));
    let mut reply = note("Reply");
    reply.set("IRT", root);
    reply.set("RT", "R");
    let reply = doc.add_object(reply);
    doc.get_dictionary_mut(page)
        .unwrap()
        .set("Annots", vec![root.into(), reply.into()]);
    let mut editor = PdfEditor::open(&bytes(&mut doc), OpenOptions::default()).unwrap();
    editor
        .apply(&[Command::ReplaceAnnotation {
            page: 0,
            index: 1,
            expected_id: Some(reply.into()),
            annotation: Annotation {
                contents: "Edited reply".into(),
                ..Default::default()
            },
        }])
        .unwrap();
    assert_eq!(
        editor.inspect().unwrap().pages[0].annotations[1].reply_to,
        Some(root.into())
    );
}

#[test]
fn replacement_rejects_self_and_descendant_reply_cycles_atomically() {
    let (mut doc, page) = fixture();
    let root = doc.add_object(note("Root"));
    let mut reply = note("Reply");
    reply.set("IRT", root);
    let reply = doc.add_object(reply);
    doc.get_dictionary_mut(page)
        .unwrap()
        .set("Annots", vec![root.into(), reply.into()]);
    let original = bytes(&mut doc);
    for parent in [root, reply] {
        let mut editor = PdfEditor::open(&original, OpenOptions::default()).unwrap();
        assert!(editor
            .apply(&[
                Command::SetRotation {
                    page: 0,
                    degrees: 90
                },
                Command::ReplaceAnnotation {
                    page: 0,
                    index: 0,
                    expected_id: Some(root.into()),
                    annotation: Annotation {
                        reply_to: Some(parent.into()),
                        ..Default::default()
                    }
                },
            ])
            .is_err());
        assert_eq!(editor.save().unwrap(), original);
    }
}

#[test]
fn adding_to_a_cyclic_source_thread_is_rejected_without_modification() {
    let (mut doc, page) = fixture();
    let first = doc.add_object(note("First"));
    let second = doc.add_object(note("Second"));
    doc.get_dictionary_mut(first).unwrap().set("IRT", second);
    doc.get_dictionary_mut(second).unwrap().set("IRT", first);
    doc.get_dictionary_mut(page)
        .unwrap()
        .set("Annots", vec![first.into(), second.into()]);
    let original = bytes(&mut doc);
    let mut editor = PdfEditor::open(&original, OpenOptions::default()).unwrap();
    assert!(editor
        .apply(&[Command::AddAnnotation {
            page: 0,
            annotation: Annotation {
                reply_to: Some(first.into()),
                ..Default::default()
            }
        }])
        .is_err());
    assert_eq!(editor.save().unwrap(), original);
}

#[test]
fn deleting_a_reverse_ordered_thread_removes_direct_replies_and_popups() {
    let (mut doc, page) = fixture();
    let root = doc.add_object(note("Root"));
    let unrelated = doc.add_object(note("Unrelated"));
    let mut ids = vec![root];
    for _ in 0..1024 {
        let mut reply = note("Long thread");
        reply.set("IRT", *ids.last().unwrap());
        ids.push(doc.add_object(reply));
    }
    let tail = *ids.last().unwrap();
    let mut direct_reply = note("Direct reply");
    direct_reply.set("IRT", tail);
    let direct_popup = dictionary! {"Type"=>"Annot","Subtype"=>"Popup","Parent"=>tail};
    let popup = doc.add_object(dictionary! {"Type"=>"Annot","Subtype"=>"Popup","Parent"=>root});
    let mut entries = vec![
        direct_reply.into(),
        direct_popup.into(),
        popup.into(),
        unrelated.into(),
    ];
    entries.extend(ids.iter().rev().map(|&id| Object::Reference(id)));
    let root_index = entries.len() - 1;
    doc.get_dictionary_mut(page).unwrap().set("Annots", entries);
    let mut editor = PdfEditor::open(&bytes(&mut doc), OpenOptions::default()).unwrap();
    editor
        .apply(&[Command::DeleteAnnotation {
            page: 0,
            index: root_index,
            expected_id: Some(root.into()),
        }])
        .unwrap();
    let annotations = &editor.inspect().unwrap().pages[0].annotations;
    assert_eq!(annotations.len(), 1);
    assert_eq!(annotations[0].object_id, Some(unrelated.into()));
    assert_eq!(annotations[0].contents.as_deref(), Some("Unrelated"));
}
