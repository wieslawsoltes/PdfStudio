use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};
use pdf_studio_pdf::{layer_tools, Command, LayerCommand as L, LayerOrder, OpenOptions, PdfEditor};
use std::collections::HashMap;

fn bytes(doc: &mut Document) -> Vec<u8> {
    let mut bytes = vec![];
    doc.save_to(&mut bytes).unwrap();
    bytes
}
fn fixture() -> (Vec<u8>, ObjectId, ObjectId) {
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let one = doc.add_object(dictionary! {"Type"=>"OCG","Name"=>Object::string_literal("Plan")});
    let two = doc.add_object(dictionary! {"Type"=>"OCG","Name"=>Object::string_literal("Review")});
    let stream = doc.add_object(Stream::new(
        Dictionary::new(),
        b"/OC /Layer BDC 10 20 100 40 re f EMC".to_vec(),
    ));
    let page=doc.add_object(dictionary!{"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),300.into(),400.into()],"Contents"=>stream,"Resources"=>dictionary!{"Properties"=>dictionary!{"Layer"=>one}}});
    doc.objects.insert(
        pages,
        dictionary! {"Type"=>"Pages","Kids"=>vec![Object::Reference(page)],"Count"=>1}.into(),
    );
    let props = dictionary! {"OCGs"=>vec![Object::Reference(one),Object::Reference(two)],"D"=>dictionary!{"Name"=>Object::string_literal("Original"),"BaseState"=>"ON","OFF"=>vec![Object::Reference(two)],"Order"=>vec![Object::Reference(one),Object::Reference(two)],"RBGroups"=>vec![Object::Array(vec![Object::Reference(one),Object::Reference(two)])]}};
    let root = doc.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages,"OCProperties"=>props});
    doc.trailer.set("Root", root);
    (bytes(&mut doc), one, two)
}
fn open(bytes: &[u8]) -> PdfEditor {
    PdfEditor::open(bytes, OpenOptions::default()).unwrap()
}
fn apply(editor: &mut PdfEditor, command: L) {
    editor.apply(&[Command::Layers { command }]).unwrap();
}

#[test]
fn radio_visibility_and_locks_are_atomic_and_independent_of_saved_presentations() {
    let (input, one, two) = fixture();
    let mut editor = open(&input);
    let one = format!("{}:{}", one.0, one.1);
    let two = format!("{}:{}", two.0, two.1);
    apply(
        &mut editor,
        L::SaveConfiguration {
            name: "Initial presentation".into(),
            configuration: None,
        },
    );
    apply(
        &mut editor,
        L::SetVisibility {
            id: two.clone(),
            visible: true,
            configuration: None,
        },
    );
    let report = editor.layers().unwrap();
    assert!(!report.configurations[0].states[&one]);
    assert!(report.configurations[0].states[&two]);
    assert!(report.configurations[1].states[&one]);
    assert!(!report.configurations[1].states[&two]);
    apply(
        &mut editor,
        L::SetLocked {
            id: two.clone(),
            locked: true,
            configuration: None,
        },
    );
    let saved = editor.save().unwrap();
    assert!(editor
        .apply(&[
            Command::Layers {
                command: L::Rename {
                    id: one.clone(),
                    name: "Must roll back".into()
                }
            },
            Command::Layers {
                command: L::SetVisibility {
                    id: one.clone(),
                    visible: true,
                    configuration: None
                }
            }
        ])
        .is_err());
    assert_eq!(editor.save().unwrap(), saved);
    apply(
        &mut editor,
        L::ActivateConfiguration {
            id: "config:0".into(),
        },
    );
    assert!(editor.layers().unwrap().configurations[0].states[&one]);
}

#[test]
fn create_hierarchy_usage_and_delete_preserve_page_paint() {
    let (input, one, _) = fixture();
    let mut editor = open(&input);
    let result = editor
        .apply(&[Command::Layers {
            command: L::Create {
                name: "Construction notes".into(),
                visible: false,
            },
        }])
        .unwrap();
    let created = result[0].object_id.unwrap();
    let created = format!("{}:{}", created.number, created.generation);
    apply(
        &mut editor,
        L::Rename {
            id: created.clone(),
            name: "Notes".into(),
        },
    );
    apply(
        &mut editor,
        L::SetUsage {
            id: created.clone(),
            view: Some(false),
            print: Some(true),
            export: Some(false),
        },
    );
    let all = editor
        .layers()
        .unwrap()
        .layers
        .iter()
        .map(|layer| LayerOrder::Layer {
            id: layer.id.clone(),
        })
        .collect();
    apply(
        &mut editor,
        L::SetOrder {
            order: vec![LayerOrder::Group {
                label: Some("Document layers".into()),
                children: all,
            }],
            configuration: None,
        },
    );
    let report = editor.layers().unwrap();
    let notes = report
        .layers
        .iter()
        .find(|layer| layer.id == created)
        .unwrap();
    assert_eq!(notes.view, Some(false));
    assert_eq!(notes.print, Some(true));
    assert_eq!(notes.export, Some(false));
    let saved = editor.save().unwrap();
    assert!(editor
        .apply(&[Command::Layers {
            command: L::DeleteUnused {
                id: format!("{}:{}", one.0, one.1)
            }
        }])
        .is_err());
    assert_eq!(editor.save().unwrap(), saved);
    apply(
        &mut editor,
        L::DeleteUnused {
            id: created.clone(),
        },
    );
    assert!(editor
        .layers()
        .unwrap()
        .layers
        .iter()
        .all(|layer| layer.id != created));
    let saved = Document::load_mem(&editor.save().unwrap()).unwrap();
    let original = Document::load_mem(&input).unwrap();
    let page = *saved.get_pages().values().next().unwrap();
    let stream = saved
        .get_dictionary(page)
        .unwrap()
        .get(b"Contents")
        .unwrap()
        .as_reference()
        .unwrap();
    assert_eq!(
        saved
            .get_object(stream)
            .unwrap()
            .as_stream()
            .unwrap()
            .content,
        original
            .get_object(stream)
            .unwrap()
            .as_stream()
            .unwrap()
            .content
    );
}

#[test]
fn memberships_evaluate_all_policies_and_expression_precedence() {
    let (input, one, two) = fixture();
    let doc = Document::load_mem(&input).unwrap();
    for (policy, expected) in [
        ("AnyOn", true),
        ("AllOn", false),
        ("AnyOff", true),
        ("AllOff", false),
    ] {
        let membership = Object::Dictionary(
            dictionary! {"Type"=>"OCMD","OCGs"=>vec![Object::Reference(one),Object::Reference(two)],"P"=>Object::Name(policy.as_bytes().to_vec())},
        );
        assert_eq!(
            layer_tools::visible(&doc, &membership, None, &HashMap::new()).unwrap(),
            expected
        );
    }
    let expression = Object::Dictionary(
        dictionary! {"Type"=>"OCMD","P"=>"AllOff","OCGs"=>vec![Object::Reference(one)],"VE"=>vec![Object::Name(b"And".to_vec()),Object::Reference(one),Object::Array(vec![Object::Name(b"Not".to_vec()),Object::Reference(two)])]},
    );
    assert!(layer_tools::visible(&doc, &expression, None, &HashMap::new()).unwrap());
    assert!(
        !layer_tools::visible(&doc, &expression, None, &HashMap::from([(one, false)])).unwrap()
    );
    let empty =
        Object::Dictionary(dictionary! {"Type"=>"OCMD","P"=>"AnyOn","OCGs"=>vec![Object::Null]});
    assert!(layer_tools::visible(&doc, &empty, None, &HashMap::new()).unwrap());
}

#[test]
fn invalid_expression_and_hierarchy_fail_without_mutation() {
    let (input, one, _) = fixture();
    let mut doc = Document::load_mem(&input).unwrap();
    let cycle = doc.new_object_id();
    doc.objects.insert(cycle,dictionary!{"Type"=>"OCMD","VE"=>vec![Object::Name(b"Not".to_vec()),Object::Reference(cycle)]}.into());
    assert!(layer_tools::visible(&doc, &Object::Reference(cycle), None, &HashMap::new()).is_err());
    let mut editor = open(&input);
    let layer = format!("{}:{}", one.0, one.1);
    assert!(editor
        .apply(&[Command::Layers {
            command: L::SetOrder {
                order: vec![
                    LayerOrder::Layer { id: layer.clone() },
                    LayerOrder::Layer { id: layer }
                ],
                configuration: None
            }
        }])
        .is_err());
    assert_eq!(editor.save().unwrap(), input);
}

#[test]
fn usage_scopes_and_explicit_visibility_follow_pdf_defaults() {
    let (input, one, _) = fixture();
    let mut doc = Document::load_mem(&input).unwrap();
    doc.get_dictionary_mut(one).unwrap().set(
        "Usage",
        dictionary! {"View"=>dictionary!{"ViewState"=>"OFF"}},
    );
    let mut props = doc
        .catalog()
        .unwrap()
        .get(b"OCProperties")
        .unwrap()
        .as_dict()
        .unwrap()
        .clone();
    let mut config = props.get(b"D").unwrap().as_dict().unwrap().clone();
    config.set(
        "AS",
        vec![Object::Dictionary(
            dictionary! {"Event"=>"View","Category"=>vec![Object::Name(b"View".to_vec())]},
        )],
    );
    props.set("D", config.clone());
    doc.catalog_mut()
        .unwrap()
        .set("OCProperties", props.clone());
    assert!(
        layer_tools::visible(&doc, &Object::Reference(one), None, &HashMap::new()).unwrap(),
        "missing AS/OCGs affects no groups"
    );
    config.set("AS",vec![Object::Dictionary(dictionary!{"Event"=>"View","Category"=>vec![Object::Name(b"View".to_vec())],"OCGs"=>vec![Object::Reference(one)]})]);
    props.set("D", config);
    doc.catalog_mut().unwrap().set("OCProperties", props);
    assert!(!layer_tools::visible(&doc, &Object::Reference(one), None, &HashMap::new()).unwrap());
    let mut editor = open(&bytes(&mut doc));
    let one = format!("{}:{}", one.0, one.1);
    assert!(!editor.layers().unwrap().configurations[0].states[&one]);
    apply(
        &mut editor,
        L::SetVisibility {
            id: one.clone(),
            visible: true,
            configuration: None,
        },
    );
    assert!(editor.layers().unwrap().configurations[0].states[&one]);
    let doc = Document::load_mem(&editor.save().unwrap()).unwrap();
    assert!(layer_tools::visible(
        &doc,
        &Object::Reference((one.split(':').next().unwrap().parse().unwrap(), 0)),
        None,
        &HashMap::new()
    )
    .unwrap());
}

#[test]
fn page_membership_preserves_nested_layers_and_enforces_limits_atomically() {
    let (input, one, two) = fixture();
    let mut editor = open(&input);
    apply(
        &mut editor,
        L::AssignPages {
            pages: vec![0],
            id: format!("{}:{}", two.0, two.1),
        },
    );
    let first = editor.save().unwrap();
    let doc = Document::load_mem(&first).unwrap();
    let page = *doc.get_pages().values().next().unwrap();
    let stream = doc
        .get_dictionary(page)
        .unwrap()
        .get(b"Contents")
        .unwrap()
        .as_reference()
        .unwrap();
    let data = doc
        .get_object(stream)
        .unwrap()
        .as_stream()
        .unwrap()
        .get_plain_content()
        .unwrap();
    let content = lopdf::content::Content::decode(&data).unwrap();
    assert_eq!(
        content
            .operations
            .iter()
            .filter(|op| op.operator == "BDC")
            .count(),
        2
    );
    apply(
        &mut editor,
        L::AssignPages {
            pages: vec![0],
            id: format!("{}:{}", one.0, one.1),
        },
    );
    let doc = Document::load_mem(&editor.save().unwrap()).unwrap();
    let stream_after = doc
        .get_dictionary(page)
        .unwrap()
        .get(b"Contents")
        .unwrap()
        .as_reference()
        .unwrap();
    assert_eq!(stream_after, stream, "reassignment reuses the page wrapper");
    let mut limited = Document::load_mem(&input).unwrap();
    let before = format!("{:?}", limited.objects);
    assert!(layer_tools::apply_with_limits(
        &mut limited,
        &L::AssignPages {
            pages: vec![],
            id: format!("{}:{}", one.0, one.1)
        },
        8,
        100
    )
    .is_err());
    assert_eq!(format!("{:?}", limited.objects), before);
}
