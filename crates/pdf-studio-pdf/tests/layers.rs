use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};
use pdf_studio_pdf::{Command, ObjectTarget, OpenOptions, PdfEditor, PdfError};
use std::collections::HashMap;

fn save(doc: &mut Document) -> Vec<u8> {
    let mut bytes = vec![];
    doc.save_to(&mut bytes).unwrap();
    bytes
}
fn fixture(source: bool) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let on = doc.add_object(dictionary! {"Type"=>"OCG","Name"=>Object::string_literal(if source {"Source on"} else {"Destination"})});
    let mut ids = vec![Object::Reference(on)];
    let mut props = dictionary! {"Layer"=>on};
    let mut config = dictionary! {"BaseState"=>"OFF","ON"=>vec![Object::Reference(on)],"Order"=>vec![Object::Reference(on)],"AS"=>vec![Object::Dictionary(dictionary!{"Event"=>"View","Category"=>vec![Object::Name(b"View".to_vec())]})]};
    if source {
        let off = doc.add_object(dictionary! {"Type"=>"OCG","Name"=>Object::string_literal("Source off"),"Usage"=>dictionary!{"View"=>dictionary!{"ViewState"=>"OFF"}}});
        let unused = doc
            .add_object(dictionary! {"Type"=>"OCG","Name"=>Object::string_literal("Not copied")});
        let membership = doc.add_object(dictionary! {"Type"=>"OCMD","OCGs"=>vec![Object::Reference(on),Object::Reference(off)],"P"=>"AllOn","VE"=>vec![Object::Name(b"And".to_vec()),Object::Reference(on),Object::Array(vec![Object::Name(b"Not".to_vec()),Object::Reference(off)])]});
        props.set("Layer", membership);
        ids.extend([Object::Reference(off), Object::Reference(unused)]);
        config.set("OFF", vec![Object::Reference(off)]);
        config.set("Locked", vec![Object::Reference(off)]);
        config.set("RBGroups", vec![Object::Array(ids.clone())]);
        config.set(
            "Order",
            vec![Object::Array(vec![
                Object::string_literal("Source layers"),
                Object::Reference(off),
                Object::Reference(on),
                Object::Reference(unused),
            ])],
        );
    }
    config.set("AS", vec![Object::Dictionary(dictionary! {"Event"=>"View","Category"=>vec![Object::Name(b"View".to_vec())],"OCGs"=>ids.clone()})]);
    let stream = doc.add_object(Stream::new(
        Dictionary::new(),
        b"/OC /Layer BDC 1 0 0 rg 20 30 80 50 re f EMC".to_vec(),
    ));
    let page=doc.add_object(dictionary!{"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),300.into(),400.into()],"Contents"=>stream,"Resources"=>dictionary!{"Properties"=>props}});
    doc.objects.insert(
        pages,
        dictionary! {"Type"=>"Pages","Kids"=>vec![Object::Reference(page)],"Count"=>1}.into(),
    );
    let root=doc.add_object(dictionary!{"Type"=>"Catalog","Pages"=>pages,"OCProperties"=>dictionary!{"OCGs"=>ids,"D"=>config}});
    doc.trailer.set("Root", root);
    save(&mut doc)
}
fn open(bytes: &[u8]) -> PdfEditor {
    PdfEditor::open(bytes, OpenOptions::default()).unwrap()
}
fn targets(editor: &PdfEditor) -> Vec<ObjectTarget> {
    editor
        .objects(0)
        .unwrap()
        .iter()
        .filter(|v| v.depth == 0)
        .map(|v| ObjectTarget {
            id: v.id.clone(),
            fingerprint: v.fingerprint.clone(),
        })
        .collect()
}
fn resolve<'a>(doc: &'a Document, value: &'a Object) -> &'a Object {
    match value {
        Object::Reference(id) => resolve(doc, doc.get_object(*id).unwrap()),
        v => v,
    }
}
fn properties(doc: &Document) -> &Dictionary {
    resolve(doc, doc.catalog().unwrap().get(b"OCProperties").unwrap())
        .as_dict()
        .unwrap()
}
fn default_config(doc: &Document) -> &Dictionary {
    resolve(doc, properties(doc).get(b"D").unwrap())
        .as_dict()
        .unwrap()
}
fn group_ids(doc: &Document) -> HashMap<String, ObjectId> {
    resolve(doc, properties(doc).get(b"OCGs").unwrap())
        .as_array()
        .unwrap()
        .iter()
        .map(|o| {
            let id = o.as_reference().unwrap();
            let name =
                lopdf::decode_text_string(doc.get_dictionary(id).unwrap().get(b"Name").unwrap())
                    .unwrap();
            (name, id)
        })
        .collect()
}
fn ids(doc: &Document, dict: &Dictionary, key: &[u8]) -> Vec<ObjectId> {
    resolve(doc, dict.get(key).unwrap())
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_reference().unwrap())
        .collect()
}

#[test]
fn portable_layers_preserve_effective_visibility_membership_and_usage_scopes() {
    let source_bytes = fixture(true);
    let source = open(&source_bytes);
    let payload = source.export_objects(0, &targets(&source)).unwrap();
    assert_eq!(source.save().unwrap(), source_bytes);
    let exported = Document::load_mem(&payload).unwrap();
    let exported_groups = group_ids(&exported);
    assert_eq!(exported_groups.len(), 2);
    assert!(!exported_groups.contains_key("Not copied"));
    let mut destination = open(&fixture(false));
    let before = Document::load_mem(&destination.save().unwrap()).unwrap();
    let existing = group_ids(&before)["Destination"];
    let outcome = destination
        .import_objects(0, &payload, [1., 0., 0., 1., 30., -20.])
        .unwrap();
    assert_eq!(outcome.object_ids.len(), 1);
    let saved = destination.save().unwrap();
    let doc = Document::load_mem(&saved).unwrap();
    let groups = group_ids(&doc);
    assert_eq!(groups.len(), 3);
    assert_eq!(groups["Destination"], existing);
    let cfg = default_config(&doc);
    assert_eq!(cfg.get(b"BaseState").unwrap().as_name().unwrap(), b"OFF");
    assert_eq!(ids(&doc, cfg, b"ON"), vec![existing, groups["Source on"]]);
    assert_eq!(ids(&doc, cfg, b"OFF"), vec![groups["Source off"]]);
    assert_eq!(ids(&doc, cfg, b"Locked"), vec![groups["Source off"]]);
    let radio = resolve(&doc, cfg.get(b"RBGroups").unwrap())
        .as_array()
        .unwrap();
    assert_eq!(radio.len(), 1);
    assert_eq!(radio[0].as_array().unwrap().len(), 2);
    let order = resolve(&doc, cfg.get(b"Order").unwrap())
        .as_array()
        .unwrap();
    assert_eq!(order[0].as_reference().unwrap(), existing);
    assert_eq!(
        lopdf::decode_text_string(&order[1].as_array().unwrap()[0]).unwrap(),
        "Source layers"
    );
    let apps = resolve(&doc, cfg.get(b"AS").unwrap()).as_array().unwrap();
    assert_eq!(apps.len(), 2);
    assert_eq!(
        ids(&doc, apps[0].as_dict().unwrap(), b"OCGs"),
        vec![existing]
    );
    assert_eq!(
        ids(&doc, apps[1].as_dict().unwrap(), b"OCGs"),
        vec![groups["Source on"], groups["Source off"]]
    );
    let membership = doc
        .objects
        .values()
        .find_map(|o| {
            o.as_dict()
                .ok()
                .filter(|d| d.get(b"Type").and_then(Object::as_name).ok() == Some(b"OCMD"))
        })
        .unwrap();
    assert_eq!(
        ids(&doc, membership, b"OCGs"),
        vec![groups["Source on"], groups["Source off"]]
    );
    assert_eq!(membership.get(b"P").unwrap().as_name().unwrap(), b"AllOn");
    let expression = membership.get(b"VE").unwrap().as_array().unwrap();
    assert_eq!(expression[1].as_reference().unwrap(), groups["Source on"]);
    assert_eq!(
        expression[2].as_array().unwrap()[1].as_reference().unwrap(),
        groups["Source off"]
    );
    let inspected = open(&saved).objects(0).unwrap();
    assert_eq!(inspected.iter().filter(|v| v.depth == 0).count(), 2);
    assert_eq!(inspected.iter().filter(|v| v.kind == "path").count(), 2);
}

#[test]
fn alternative_layer_configurations_preserve_independent_presentations() {
    let source = open(&fixture(true));
    let payload = source.export_objects(0, &targets(&source)).unwrap();
    let mut changed = Document::load_mem(&fixture(false)).unwrap();
    let mut props = properties(&changed).clone();
    props.set(
        "Configs",
        vec![Object::Dictionary(
            dictionary! {"Name"=>Object::string_literal("Alternate"),"BaseState"=>"OFF"},
        )],
    );
    changed.catalog_mut().unwrap().set("OCProperties", props);
    let original = save(&mut changed);
    let mut destination = open(&original);
    destination
        .import_objects(0, &payload, [1., 0., 0., 1., 0., 0.])
        .unwrap();
    let report = destination.layers().unwrap();
    let destination_id = &report
        .layers
        .iter()
        .find(|v| v.name == "Destination")
        .unwrap()
        .id;
    let source_id = &report
        .layers
        .iter()
        .find(|v| v.name == "Source on")
        .unwrap()
        .id;
    assert!(report.configurations[0].states[destination_id]);
    assert!(!report.configurations[1].states[destination_id]);
    assert!(report.configurations[0].states[source_id]);
    assert!(report.configurations[1].states[source_id]);
    let source = open(&original);
    let payload = source.export_objects(0, &targets(&source)).unwrap();
    let mut other = open(&fixture(true));
    other
        .import_objects(0, &payload, [1., 0., 0., 1., 0., 0.])
        .unwrap();
    let report = other.layers().unwrap();
    let imported = &report
        .layers
        .iter()
        .find(|v| v.name == "Destination")
        .unwrap()
        .id;
    let original = &report
        .layers
        .iter()
        .find(|v| v.name == "Source on")
        .unwrap()
        .id;
    assert!(report.configurations[0].states[imported]);
    assert!(!report.configurations[1].states[imported]);
    assert!(report.configurations[1].states[original]);
}

#[test]
fn viewer_dependent_layer_state_and_uncatalogued_groups_are_rejected() {
    let selected = targets(&open(&fixture(true)));
    for mode in ["Unchanged", "Missing"] {
        let mut doc = Document::load_mem(&fixture(true)).unwrap();
        let mut props = properties(&doc).clone();
        let mut cfg = default_config(&doc).clone();
        if mode == "Unchanged" {
            cfg.set("BaseState", "Unchanged");
            cfg.remove(b"ON");
            cfg.remove(b"OFF");
            props.set("D", cfg);
        } else {
            props.set("OCGs", Vec::<Object>::new());
        }
        doc.catalog_mut().unwrap().set("OCProperties", props);
        let source = open(&save(&mut doc));
        // Native object inspection now resolves optional-content visibility,
        // so an invalid visibility graph is detected before clipboard export.
        assert!(source.objects(0).is_err());
        let error = source.export_objects(0, &selected).unwrap_err();
        assert!(error.to_string().contains(if mode == "Unchanged" {
            "Unchanged"
        } else {
            "unlisted"
        }));
    }
}

#[test]
fn duplicated_pages_reuse_optional_content_group_and_membership_identity() {
    let mut editor = open(&fixture(true));
    let before = Document::load_mem(&editor.save().unwrap()).unwrap();
    let original_groups = group_ids(&before);
    let original_membership = before
        .objects
        .iter()
        .find_map(|(id, o)| {
            o.as_dict()
                .ok()
                .filter(|d| d.get(b"Type").and_then(Object::as_name).ok() == Some(b"OCMD"))
                .map(|_| *id)
        })
        .unwrap();
    editor
        .apply(&[Command::SelectPages { pages: vec![0, 0] }])
        .unwrap();
    let after = Document::load_mem(&editor.save().unwrap()).unwrap();
    assert_eq!(group_ids(&after), original_groups);
    assert_eq!(
        after
            .objects
            .values()
            .filter(|o| o
                .as_dict()
                .is_ok_and(|d| d.get(b"Type").and_then(Object::as_name).ok() == Some(b"OCMD")))
            .count(),
        1
    );
    for (_, page) in after.get_pages() {
        let resources = resolve(
            &after,
            after
                .get_dictionary(page)
                .unwrap()
                .get(b"Resources")
                .unwrap(),
        )
        .as_dict()
        .unwrap();
        let properties = resolve(&after, resources.get(b"Properties").unwrap())
            .as_dict()
            .unwrap();
        assert_eq!(
            properties.get(b"Layer").unwrap().as_reference().unwrap(),
            original_membership
        );
    }
}

#[test]
fn cumulative_source_budget_survives_saves_and_failed_transactions() {
    let source = fixture(false);
    let options = OpenOptions {
        max_input_bytes: source.len() * 2 + 1,
        ..Default::default()
    };
    let mut editor = PdfEditor::open(&source, options).unwrap();
    assert!(editor.merge(&source, &[99], 1).is_err());
    editor.merge(&source, &[0], 1).unwrap();
    let saved = editor.save().unwrap();
    let error = editor.merge(&source, &[0], 2).unwrap_err();
    assert!(matches!(error, PdfError::Limit(_)));
    assert!(error
        .to_string()
        .contains("cumulative accepted PDF source bytes"));
    assert_eq!(editor.save().unwrap(), saved);
    let clipboard_source = open(&source);
    let clipboard = clipboard_source
        .export_objects(0, &targets(&clipboard_source))
        .unwrap();
    let options = OpenOptions {
        max_input_bytes: source.len() + clipboard.len() + 1,
        ..Default::default()
    };
    let mut editor = PdfEditor::open(&source, options).unwrap();
    assert!(editor
        .import_objects(99, &clipboard, [1., 0., 0., 1., 0., 0.])
        .is_err());
    editor
        .import_objects(0, &clipboard, [1., 0., 0., 1., 0., 0.])
        .unwrap();
    let saved = editor.save().unwrap();
    assert!(matches!(
        editor.import_objects(0, &clipboard, [1., 0., 0., 1., 0., 0.]),
        Err(PdfError::Limit(_))
    ));
    assert_eq!(editor.save().unwrap(), saved);
}
