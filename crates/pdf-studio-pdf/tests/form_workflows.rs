use lopdf::{content::Content, dictionary, Dictionary, Document, Object, Stream};
use pdf_studio_pdf::{
    form_workflows::{export_form_data, FormDataFormat, RadioWidget},
    AccessibilityCommand, CalculationExpression as E, ChoiceOption, Command, FieldCalculation,
    FieldPropertiesPatch, FieldValue, FormWorkflowCommand as W, NewField, NewFieldKind,
    OpenOptions, PdfEditor, XfaConversionMode,
};

fn exported(editor: &PdfEditor, format: FormDataFormat, fields: &[&str]) -> Vec<u8> {
    export_form_data(
        &load(editor),
        format,
        &fields
            .iter()
            .map(|name| name.to_string())
            .collect::<Vec<_>>(),
        16 * 1024 * 1024,
        100,
    )
    .unwrap()
}
fn hierarchical_text(editor: &PdfEditor, leaf: &str, parent: &str) -> PdfEditor {
    let info = editor
        .inspect()
        .unwrap()
        .fields
        .into_iter()
        .find(|field| field.name == leaf)
        .unwrap();
    let mut doc = load(editor);
    let id = (info.object_id.number, info.object_id.generation);
    let parent_id = doc.add_object(
        dictionary! {"T"=>lopdf::text_string(parent),"Kids"=>vec![Object::Reference(id)]},
    );
    doc.get_dictionary_mut(id).unwrap().set("Parent", parent_id);
    let mut acroform = form(&doc).clone();
    let mut roots = acroform.get(b"Fields").unwrap().as_array().unwrap().clone();
    for value in &mut roots {
        if value.as_reference().ok() == Some(id) {
            *value = Object::Reference(parent_id);
        }
    }
    acroform.set("Fields", roots);
    let form_id = doc.add_object(acroform);
    doc.catalog_mut().unwrap().set("AcroForm", form_id);
    open(&bytes(&mut doc))
}

#[test]
fn fdf_and_xfdf_round_trip_exact_hierarchical_names_and_native_export_values() {
    let mut e = editor();
    e.set_default_font(include_bytes!(
        "../../pdf-studio-document/assets/DejaVuSans.ttf"
    ))
    .unwrap();
    add_text(&mut e, "name", "Łukasz & <β>", false);
    add_text(&mut e, "private", "do-not-export", false);
    add_text(&mut e, "password", "", false);
    workflow(
        &mut e,
        W::PatchField {
            name: "private".into(),
            patch: FieldPropertiesPatch {
                no_export: Some(true),
                ..Default::default()
            },
        },
    );
    workflow(
        &mut e,
        W::PatchField {
            name: "password".into(),
            patch: FieldPropertiesPatch {
                password: Some(true),
                ..Default::default()
            },
        },
    );
    e.apply(&[Command::AddField {
        page: 0,
        field: NewField {
            name: "colors".into(),
            rect: [300., 50., 480., 125.],
            kind: NewFieldKind::Choice {
                options: vec![
                    ChoiceOption {
                        export: "r".into(),
                        display: "Red".into(),
                    },
                    ChoiceOption {
                        export: "b".into(),
                        display: "Blue".into(),
                    },
                ],
                selected: vec!["r".into(), "b".into()],
                multi_select: true,
                combo: false,
            },
            read_only: false,
            required: false,
            font_size: 12.,
        },
    }])
    .unwrap();
    e.apply(&[Command::AddField {
        page: 0,
        field: NewField {
            name: "consent".into(),
            rect: [300., 150., 320., 170.],
            kind: NewFieldKind::Checkbox { checked: true },
            read_only: false,
            required: false,
            font_size: 12.,
        },
    }])
    .unwrap();
    workflow(
        &mut e,
        W::AddRadioGroup {
            page: 0,
            name: "decision".into(),
            options: vec![
                RadioWidget {
                    value: "Accept".into(),
                    rect: [300., 200., 320., 220.],
                },
                RadioWidget {
                    value: "Decline".into(),
                    rect: [300., 240., 320., 260.],
                },
            ],
            selected: Some("Accept".into()),
            tooltip: None,
        },
    );
    let e = hierarchical_text(&e, "name", "client");
    for format in [FormDataFormat::Fdf, FormDataFormat::Xfdf] {
        let data = exported(&e, format, &[]);
        assert!(!data
            .windows(b"do-not-export".len())
            .any(|value| value == b"do-not-export"));
        let mut target = open(&e.save().unwrap());
        target
            .set_default_font(include_bytes!(
                "../../pdf-studio-document/assets/DejaVuSans.ttf"
            ))
            .unwrap();
        target
            .apply(&[
                Command::SetFieldValue {
                    name: "client.name".into(),
                    value: FieldValue::Text("Changed".into()),
                },
                Command::SetFieldValue {
                    name: "colors".into(),
                    value: FieldValue::Empty,
                },
                Command::SetFieldValue {
                    name: "consent".into(),
                    value: FieldValue::Checked(false),
                },
                Command::SetFieldValue {
                    name: "decision".into(),
                    value: FieldValue::Name("Decline".into()),
                },
            ])
            .unwrap();
        workflow(
            &mut target,
            W::ImportValues {
                format,
                data: data.clone(),
                ignore_unknown: false,
            },
        );
        assert_eq!(
            value(&target, "client.name"),
            FieldValue::Text("Łukasz & <β>".into())
        );
        assert_eq!(
            value(&target, "colors"),
            FieldValue::Choices(vec!["r".into(), "b".into()])
        );
        assert_eq!(value(&target, "consent"), FieldValue::Checked(true));
        assert_eq!(
            value(&target, "decision"),
            FieldValue::Name("Accept".into())
        );
        match format {
            FormDataFormat::Fdf => {
                assert!(data.starts_with(b"%FDF-1.2"));
                let mut pdf = data;
                pdf[..5].copy_from_slice(b"%PDF-");
                let fdf = Document::load_mem(&pdf).unwrap();
                let fields = fdf
                    .catalog()
                    .unwrap()
                    .get(b"FDF")
                    .unwrap()
                    .as_dict()
                    .unwrap()
                    .get(b"Fields")
                    .unwrap()
                    .as_array()
                    .unwrap();
                let named = |name: &[u8]| {
                    fields
                        .iter()
                        .map(|field| field.as_dict().unwrap())
                        .find(|field| field.get(b"T").unwrap().as_str().unwrap() == name)
                        .unwrap()
                };
                assert_eq!(
                    named(b"consent").get(b"V").unwrap().as_name().unwrap(),
                    b"Yes"
                );
                assert!(named(b"client").has(b"Kids"));
                assert_eq!(fields.len(), 4);
            }
            FormDataFormat::Xfdf => {
                let text = String::from_utf8(data).unwrap();
                assert!(text.contains("<field name=\"client\"><field name=\"name\">"));
                assert!(text.contains("<value>r</value><value>b</value>"));
                assert!(text.contains("Łukasz &amp; &lt;β&gt;"));
                assert!(!text.contains("name=\"password\""));
            }
        }
    }
    let subtree = String::from_utf8(exported(&e, FormDataFormat::Xfdf, &["client"])).unwrap();
    assert!(subtree.contains("name=\"name\""));
    assert!(!subtree.contains("consent"));
    assert!(export_form_data(&load(&e), FormDataFormat::Xfdf, &[], 32, 100).is_err());
}

#[test]
fn xrefless_fdf_and_nested_xfdf_import_values_without_importing_actions() {
    let mut native = editor();
    add_text(&mut native, "name", "Before", false);
    let mut e = hierarchical_text(&native, "name", "client");
    let fdf=br#"%FDF-1.2
1 0 obj
<< /FDF << /Fields [ << /T (client) /Kids [ << /T (name) /V (Imported) /AA << /K << /S /JavaScript /JS (must_not_execute) >> >> >> ] >> ] /JavaScript << /Before (must_not_execute) >> >> >>
endobj
trailer
<< /Root 1 0 R >>
%%EOF
"#;
    workflow(
        &mut e,
        W::ImportValues {
            format: FormDataFormat::Fdf,
            data: fdf.to_vec(),
            ignore_unknown: false,
        },
    );
    assert_eq!(
        value(&e, "client.name"),
        FieldValue::Text("Imported".into())
    );
    let saved = e.save().unwrap();
    assert!(!saved
        .windows(b"must_not_execute".len())
        .any(|value| value == b"must_not_execute"));
    let xfdf=br#"<xfdf xmlns="http://ns.adobe.com/xfdf/"><f href="https://example.invalid/never-open"/><fields><field name="client"><field name="name"><value>Unicode &amp; XML</value></field></field></fields><annots><text page="0" rect="1,2,3,4">ignored annotation</text></annots></xfdf>"#;
    workflow(
        &mut e,
        W::ImportValues {
            format: FormDataFormat::Xfdf,
            data: xfdf.to_vec(),
            ignore_unknown: false,
        },
    );
    assert_eq!(
        value(&e, "client.name"),
        FieldValue::Text("Unicode & XML".into())
    );
    assert!(!e
        .save()
        .unwrap()
        .windows(b"never-open".len())
        .any(|value| value == b"never-open"));
}

#[test]
fn data_import_is_atomic_for_unknown_duplicate_readonly_and_unsafe_fields() {
    let mut e = editor();
    add_text(&mut e, "editable", "before", false);
    add_text(&mut e, "fixed", "same", true);
    let packet = |inside: &str| {
        format!("<xfdf xmlns=\"http://ns.adobe.com/xfdf/\"><fields>{inside}</fields></xfdf>")
            .into_bytes()
    };
    let unknown=packet("<field name='editable'><value>after</value></field><field name='absent'><value>unknown</value></field>");
    let mut standalone = load(&e);
    let before = bytes(&mut standalone);
    assert!(pdf_studio_pdf::form_workflows::apply(
        &mut standalone,
        &W::ImportValues {
            format: FormDataFormat::Xfdf,
            data: unknown.clone(),
            ignore_unknown: false
        },
        16 * 1024 * 1024,
        100
    )
    .is_err());
    assert_eq!(
        bytes(&mut standalone),
        before,
        "standalone workflow entry point must remain atomic"
    );
    unchanged(
        &mut e,
        &[Command::FormWorkflow {
            command: W::ImportValues {
                format: FormDataFormat::Xfdf,
                data: unknown.clone(),
                ignore_unknown: false,
            },
        }],
    );
    workflow(
        &mut e,
        W::ImportValues {
            format: FormDataFormat::Xfdf,
            data: unknown,
            ignore_unknown: true,
        },
    );
    assert_eq!(value(&e, "editable"), FieldValue::Text("after".into()));
    for invalid in [
        packet("<field name='editable'><value>partial</value></field><field name='fixed'><value>changed</value></field>"),
        packet("<field name='editable'><value>one</value></field><field name='editable'><value>two</value></field>"),
        packet("<field name='editable'><value><b>rich text must not be flattened silently</b></value></field>"),
        b"<!DOCTYPE xfdf [<!ENTITY payload SYSTEM 'file:///etc/passwd'>]><xfdf xmlns='http://ns.adobe.com/xfdf/'><fields><field name='editable'><value>&payload;</value></field></fields></xfdf>".to_vec(),
    ] {unchanged(&mut e,&[Command::FormWorkflow{command:W::ImportValues{format:FormDataFormat::Xfdf,data:invalid,ignore_unknown:false}}]);}
    let valid = exported(&e, FormDataFormat::Fdf, &[]);
    workflow(
        &mut e,
        W::ImportValues {
            format: FormDataFormat::Fdf,
            data: valid,
            ignore_unknown: false,
        },
    );
    assert_eq!(value(&e, "fixed"), FieldValue::Text("same".into()));
}

#[test]
fn import_and_reset_recalculate_only_after_all_inputs_and_clear_defaults_in_one_step() {
    let mut e = editor();
    for (name, text, readonly) in [("a", "2", false), ("b", "3", false), ("total", "0", true)] {
        add_text(&mut e, name, text, readonly);
    }
    workflow(
        &mut e,
        W::PatchField {
            name: "a".into(),
            patch: FieldPropertiesPatch {
                default_value: Some(FieldValue::Text("4".into())),
                ..Default::default()
            },
        },
    );
    workflow(
        &mut e,
        W::PatchField {
            name: "b".into(),
            patch: FieldPropertiesPatch {
                default_value: Some(FieldValue::Text("5".into())),
                ..Default::default()
            },
        },
    );
    workflow(
        &mut e,
        rule(
            "total",
            E::Sum {
                values: vec![field("a"), field("b")],
            },
        ),
    );
    let data = exported(&e, FormDataFormat::Xfdf, &[]);
    workflow(&mut e, W::ResetValues { fields: vec![] });
    assert_eq!(value(&e, "total"), FieldValue::Text("9.00".into()));
    workflow(
        &mut e,
        W::ImportValues {
            format: FormDataFormat::Xfdf,
            data,
            ignore_unknown: false,
        },
    );
    assert_eq!(value(&e, "total"), FieldValue::Text("5.00".into()));
    workflow(
        &mut e,
        W::ResetValues {
            fields: vec!["a".into()],
        },
    );
    assert_eq!(value(&e, "a"), FieldValue::Text("4".into()));
    assert_eq!(value(&e, "b"), FieldValue::Text("3".into()));
    workflow(&mut e, W::ClearFieldValues { name: "a".into() });
    assert_eq!(value(&e, "a"), FieldValue::Empty);
    assert_eq!(value(&e, "total"), FieldValue::Text("3.00".into()));
    assert!(e
        .form_workflows()
        .unwrap()
        .fields
        .iter()
        .find(|f| f.field.name == "a")
        .unwrap()
        .default_value
        .is_none());
    unchanged(
        &mut e,
        &[Command::FormWorkflow {
            command: W::ClearFieldValues {
                name: "total".into(),
            },
        }],
    );
    workflow(
        &mut e,
        W::RemoveCalculation {
            field: "total".into(),
        },
    );
    workflow(
        &mut e,
        W::PatchField {
            name: "a".into(),
            patch: FieldPropertiesPatch {
                password: Some(true),
                ..Default::default()
            },
        },
    );
    workflow(
        &mut e,
        W::ResetValues {
            fields: vec!["a".into()],
        },
    );
    assert_eq!(value(&e, "a"), FieldValue::Empty);
}

#[test]
fn clear_localizes_shared_inherited_values_and_defaults_without_changing_siblings() {
    let mut e = editor();
    add_text(&mut e, "first", "", false);
    add_text(&mut e, "second", "", false);
    let info = e.inspect().unwrap().fields;
    let ids = info
        .iter()
        .map(|f| (f.object_id.number, f.object_id.generation))
        .collect::<Vec<_>>();
    let mut doc = load(&e);
    let parent=doc.add_object(dictionary!{"T"=>lopdf::text_string("group"),"FT"=>"Tx","V"=>lopdf::text_string("shared"),"DV"=>lopdf::text_string("fallback"),"Kids"=>ids.iter().copied().map(Object::Reference).collect::<Vec<_>>()});
    for id in &ids {
        let node = doc.get_dictionary_mut(*id).unwrap();
        node.remove(b"V");
        node.remove(b"DV");
        node.set("Parent", parent);
    }
    let mut acroform = form(&doc).clone();
    acroform.set("Fields", vec![Object::Reference(parent)]);
    let form_id = doc.add_object(acroform);
    doc.catalog_mut().unwrap().set("AcroForm", form_id);
    let mut e = open(&bytes(&mut doc));
    assert_eq!(value(&e, "group.first"), FieldValue::Text("shared".into()));
    workflow(
        &mut e,
        W::ClearFieldValues {
            name: "group.first".into(),
        },
    );
    assert_eq!(value(&e, "group.first"), FieldValue::Empty);
    assert_eq!(value(&e, "group.second"), FieldValue::Text("shared".into()));
    let report = e.form_workflows().unwrap();
    assert!(report
        .fields
        .iter()
        .find(|f| f.field.name == "group.first")
        .unwrap()
        .default_value
        .is_none());
    assert_eq!(
        report
            .fields
            .iter()
            .find(|f| f.field.name == "group.second")
            .unwrap()
            .default_value,
        Some(FieldValue::Text("fallback".into()))
    );
    workflow(
        &mut e,
        W::PatchField {
            name: "group.first".into(),
            patch: FieldPropertiesPatch {
                password: Some(true),
                ..Default::default()
            },
        },
    );
    workflow(
        &mut e,
        W::ResetValues {
            fields: vec!["group".into()],
        },
    );
    assert_eq!(
        value(&e, "group.second"),
        FieldValue::Text("fallback".into())
    );
    assert_eq!(
        value(&open(&e.save().unwrap()), "group.first"),
        FieldValue::Empty
    );
}

fn bytes(doc: &mut Document) -> Vec<u8> {
    let mut bytes = vec![];
    doc.save_to(&mut bytes).unwrap();
    bytes
}
fn open(bytes: &[u8]) -> PdfEditor {
    PdfEditor::open(bytes, OpenOptions::default()).unwrap()
}
fn load(editor: &PdfEditor) -> Document {
    Document::load_mem(&editor.save().unwrap()).unwrap()
}
fn resolve<'a>(doc: &'a Document, value: &'a Object) -> &'a Object {
    match value {
        Object::Reference(id) => resolve(doc, doc.get_object(*id).unwrap()),
        value => value,
    }
}
fn form(doc: &Document) -> &Dictionary {
    resolve(doc, doc.catalog().unwrap().get(b"AcroForm").unwrap())
        .as_dict()
        .unwrap()
}
fn editor() -> PdfEditor {
    let mut doc = Document::with_version("1.7");
    let root = doc.new_object_id();
    let stream = doc.add_object(Stream::new(
        Dictionary::new(),
        b"0.3 g 30 30 15 15 re f".to_vec(),
    ));
    let page=doc.add_object(dictionary!{"Type"=>"Page","Parent"=>root,"Contents"=>stream,"MediaBox"=>vec![0.into(),0.into(),600.into(),800.into()],"Resources"=>Dictionary::new()});
    doc.objects.insert(
        root,
        dictionary! {"Type"=>"Pages","Kids"=>vec![Object::Reference(page)],"Count"=>1}.into(),
    );
    let catalog=doc.add_object(dictionary!{"Type"=>"Catalog","Pages"=>root,"PrivateVendor"=>Object::string_literal("preserve")});
    doc.trailer.set("Root", catalog);
    open(&bytes(&mut doc))
}
fn workflow(editor: &mut PdfEditor, command: W) {
    editor.apply(&[Command::FormWorkflow { command }]).unwrap();
}
fn add_text(editor: &mut PdfEditor, name: &str, value: &str, read_only: bool) {
    let count = editor.inspect().unwrap().fields.len();
    editor
        .apply(&[Command::AddField {
            page: 0,
            field: NewField {
                name: name.into(),
                rect: [
                    50.,
                    700. - count as f32 * 35.,
                    250.,
                    725. - count as f32 * 35.,
                ],
                kind: NewFieldKind::Text {
                    multiline: false,
                    value: value.into(),
                },
                required: false,
                read_only,
                font_size: 12.,
            },
        }])
        .unwrap();
}
fn value(editor: &PdfEditor, name: &str) -> FieldValue {
    editor
        .inspect()
        .unwrap()
        .fields
        .into_iter()
        .find(|field| field.name == name)
        .unwrap()
        .value
}
fn field(name: &str) -> E {
    E::Field { name: name.into() }
}
fn rule(name: &str, expression: E) -> W {
    W::SetCalculation {
        calculation: FieldCalculation {
            field: name.into(),
            expression,
            precision: 2,
            empty_as_zero: true,
        },
    }
}
fn unchanged(editor: &mut PdfEditor, commands: &[Command]) {
    let before = editor.save().unwrap();
    assert!(editor.apply(commands).is_err());
    assert_eq!(editor.save().unwrap(), before);
}
fn with_xfa(editor: &PdfEditor, packets: &[(&str, &[u8])]) -> PdfEditor {
    let mut doc = load(editor);
    let mut acroform = doc
        .catalog()
        .unwrap()
        .get(b"AcroForm")
        .ok()
        .map(|value| resolve(&doc, value).as_dict().unwrap().clone())
        .unwrap_or_default();
    let array = packets
        .iter()
        .flat_map(|(name, bytes)| {
            let stream = doc.add_object(Stream::new(Dictionary::new(), bytes.to_vec()));
            [lopdf::text_string(name), Object::Reference(stream)]
        })
        .collect::<Vec<_>>();
    acroform.set("XFA", Object::Array(array));
    let id = doc.add_object(acroform);
    doc.catalog_mut().unwrap().set("AcroForm", id);
    open(&bytes(&mut doc))
}
fn with_xdp(editor: &PdfEditor, xdp: &[u8]) -> PdfEditor {
    let mut doc = load(editor);
    let mut acroform = doc
        .catalog()
        .unwrap()
        .get(b"AcroForm")
        .ok()
        .map(|value| resolve(&doc, value).as_dict().unwrap().clone())
        .unwrap_or_default();
    let stream = doc.add_object(Stream::new(Dictionary::new(), xdp.to_vec()));
    acroform.set("XFA", stream);
    let id = doc.add_object(acroform);
    doc.catalog_mut().unwrap().set("AcroForm", id);
    open(&bytes(&mut doc))
}

#[test]
fn calculations_are_ordered_persistent_and_reactive_at_the_batch_boundary() {
    let mut e = editor();
    for (name, value, readonly) in [
        ("price", "3", false),
        ("quantity", "4", false),
        ("total", "0", true),
        ("grand", "0", true),
    ] {
        add_text(&mut e, name, value, readonly);
    }
    workflow(
        &mut e,
        rule(
            "grand",
            E::Multiply {
                left: Box::new(field("total")),
                right: Box::new(E::Number { value: 1.2 }),
            },
        ),
    );
    workflow(
        &mut e,
        rule(
            "total",
            E::Product {
                values: vec![field("price"), field("quantity")],
            },
        ),
    );
    assert_eq!(value(&e, "total"), FieldValue::Text("12.00".into()));
    assert_eq!(value(&e, "grand"), FieldValue::Text("14.40".into()));
    assert_eq!(
        e.form_workflows().unwrap().calculation_order,
        vec!["total", "grand"]
    );
    assert!(e
        .inspect()
        .unwrap()
        .fields
        .iter()
        .filter(|field| matches!(field.name.as_str(), "total" | "grand"))
        .all(|field| field.read_only));
    // Invalid intermediate data is permitted only because the whole batch
    // produces valid final inputs before calculations are evaluated.
    e.apply(&[
        Command::SetFieldValue {
            name: "price".into(),
            value: FieldValue::Text("temporary".into()),
        },
        Command::SetFieldValue {
            name: "price".into(),
            value: FieldValue::Text("5".into()),
        },
        Command::SetFieldValue {
            name: "quantity".into(),
            value: FieldValue::Text("6".into()),
        },
    ])
    .unwrap();
    assert_eq!(value(&e, "grand"), FieldValue::Text("36.00".into()));
    workflow(
        &mut e,
        W::RenameField {
            name: "total".into(),
            new_name: "subtotal".into(),
        },
    );
    let doc = load(&e);
    let order = form(&doc).get(b"CO").unwrap().as_array().unwrap();
    assert_eq!(
        order.len(),
        2,
        "rename must not duplicate calculation identities"
    );
    let mut reopened = open(&e.save().unwrap());
    reopened
        .apply(&[Command::SetFieldValue {
            name: "price".into(),
            value: FieldValue::Text("7".into()),
        }])
        .unwrap();
    assert_eq!(
        value(&reopened, "subtotal"),
        FieldValue::Text("42.00".into())
    );
    assert_eq!(value(&reopened, "grand"), FieldValue::Text("50.40".into()));
    assert_eq!(
        load(&reopened)
            .catalog()
            .unwrap()
            .get(b"PrivateVendor")
            .unwrap()
            .as_str()
            .unwrap(),
        b"preserve"
    );
}

#[test]
fn calculation_cycles_nonfinite_results_missing_dependencies_and_input_deletion_are_atomic() {
    let mut e = editor();
    for (name, value) in [("numerator", "8"), ("denominator", "2"), ("result", "0")] {
        add_text(&mut e, name, value, false);
    }
    workflow(
        &mut e,
        rule(
            "result",
            E::Divide {
                left: Box::new(field("numerator")),
                right: Box::new(field("denominator")),
            },
        ),
    );
    assert_eq!(value(&e, "result"), FieldValue::Text("4.00".into()));
    unchanged(
        &mut e,
        &[Command::SetFieldValue {
            name: "denominator".into(),
            value: FieldValue::Text("0".into()),
        }],
    );
    unchanged(
        &mut e,
        &[Command::FormWorkflow {
            command: rule("denominator", field("result")),
        }],
    );
    unchanged(
        &mut e,
        &[Command::FormWorkflow {
            command: rule("result", field("missing")),
        }],
    );
    unchanged(
        &mut e,
        &[Command::FormWorkflow {
            command: rule(
                "result",
                E::Multiply {
                    left: Box::new(E::Number { value: 1e308 }),
                    right: Box::new(E::Number { value: 1e308 }),
                },
            ),
        }],
    );
    unchanged(
        &mut e,
        &[Command::FormWorkflow {
            command: W::DeleteField {
                name: "numerator".into(),
            },
        }],
    );
    workflow(
        &mut e,
        W::RemoveCalculation {
            field: "result".into(),
        },
    );
    workflow(
        &mut e,
        W::DeleteField {
            name: "numerator".into(),
        },
    );
    assert_eq!(e.inspect().unwrap().fields.len(), 2);
}

#[test]
fn aggregate_expressions_and_rounding_have_explicit_empty_value_semantics() {
    let mut e = editor();
    for (name, value) in [("a", "1.25"), ("b", "2.75"), ("out", "0")] {
        add_text(&mut e, name, value, false);
    }
    for (expression, expected) in [
        (
            E::Sum {
                values: vec![field("a"), field("b")],
            },
            "4.00",
        ),
        (
            E::Average {
                values: vec![field("a"), field("b")],
            },
            "2.00",
        ),
        (
            E::Minimum {
                values: vec![field("a"), field("b")],
            },
            "1.25",
        ),
        (
            E::Maximum {
                values: vec![field("a"), field("b")],
            },
            "2.75",
        ),
        (
            E::Round {
                value: Box::new(E::Negate {
                    value: Box::new(field("b")),
                }),
                digits: 1,
            },
            "-2.80",
        ),
    ] {
        workflow(&mut e, rule("out", expression));
        assert_eq!(value(&e, "out"), FieldValue::Text(expected.into()));
    }
    unchanged(
        &mut e,
        &[Command::FormWorkflow {
            command: rule("out", E::Average { values: vec![] }),
        }],
    );
    workflow(
        &mut e,
        rule(
            "out",
            E::Sum {
                values: vec![field("a"), field("b")],
            },
        ),
    );
    e.apply(&[Command::SetFieldValue {
        name: "b".into(),
        value: FieldValue::Empty,
    }])
    .unwrap();
    assert_eq!(value(&e, "out"), FieldValue::Text("1.25".into()));
    unchanged(
        &mut e,
        &[Command::FormWorkflow {
            command: W::SetCalculation {
                calculation: FieldCalculation {
                    field: "out".into(),
                    expression: field("b"),
                    precision: 2,
                    empty_as_zero: false,
                },
            },
        }],
    );
}

#[test]
fn native_properties_signature_widgets_and_tagged_deletion_round_trip() {
    let mut e = editor();
    add_text(&mut e, "name", "Alice", false);
    workflow(
        &mut e,
        W::PatchField {
            name: "name".into(),
            patch: FieldPropertiesPatch {
                read_only: Some(true),
                required: Some(true),
                no_export: Some(true),
                tooltip: Some("Recipient name".into()),
                mapping_name: Some("recipient_name".into()),
                default_value: Some(FieldValue::Text("Guest".into())),
                max_length: Some(12),
                alignment: Some("center".into()),
                font_size: Some(11.),
                color: Some([0.2, 0.3, 0.5]),
                ..Default::default()
            },
        },
    );
    let report = e.form_workflows().unwrap();
    let f = &report.fields[0];
    assert!(f.field.read_only && f.field.required && f.no_export);
    assert_eq!(f.default_value, Some(FieldValue::Text("Guest".into())));
    assert_eq!(f.tooltip.as_deref(), Some("Recipient name"));
    assert_eq!(f.alignment, "center");
    assert_eq!(value(&e, "name"), FieldValue::Text("Alice".into()));
    unchanged(
        &mut e,
        &[Command::FormWorkflow {
            command: W::PatchField {
                name: "name".into(),
                patch: FieldPropertiesPatch {
                    max_length: Some(3),
                    ..Default::default()
                },
            },
        }],
    );
    workflow(
        &mut e,
        W::AddSignatureField {
            page: 0,
            name: "signature".into(),
            rect: [50., 200., 220., 245.],
            tooltip: Some("Sign the agreement".into()),
        },
    );
    let signature = e
        .inspect()
        .unwrap()
        .fields
        .into_iter()
        .find(|f| f.name == "signature")
        .unwrap();
    assert_eq!(signature.field_type, "Sig");
    assert_eq!(signature.value, FieldValue::Empty);
    let doc = load(&e);
    let id = (signature.object_id.number, signature.object_id.generation);
    let node = doc.get_dictionary(id).unwrap();
    assert!(!node.has(b"V"));
    assert!(node.has(b"AP"));
    assert_eq!(
        form(&doc).get(b"SigFlags").unwrap().as_i64().unwrap() & 1,
        1
    );
    e.apply(&[Command::Accessibility {
        command: AccessibilityCommand::AutoTag {
            pages: vec![0],
            language: Some("en-US".into()),
        },
    }])
    .unwrap();
    assert_eq!(e.accessibility().unwrap().object_reference_count, 2);
    workflow(
        &mut e,
        W::DeleteField {
            name: "name".into(),
        },
    );
    let report = e.accessibility().unwrap();
    assert_eq!(report.object_reference_count, 1);
    assert!(
        report.issues.iter().all(|i| i.severity != "error"),
        "{:?}",
        report.issues
    );
    assert_eq!(open(&e.save().unwrap()).inspect().unwrap().fields.len(), 1);
}

#[test]
fn choice_properties_validate_new_defaults_against_the_new_options() {
    let mut e = editor();
    e.apply(&[Command::AddField {
        page: 0,
        field: NewField {
            name: "color".into(),
            rect: [20., 20., 120., 45.],
            kind: NewFieldKind::Choice {
                options: vec![ChoiceOption {
                    export: "blue".into(),
                    display: "Blue".into(),
                }],
                selected: vec!["blue".into()],
                multi_select: false,
                combo: true,
            },
            required: false,
            read_only: false,
            font_size: 12.,
        },
    }])
    .unwrap();
    workflow(
        &mut e,
        W::PatchField {
            name: "color".into(),
            patch: FieldPropertiesPatch {
                options: Some(vec![
                    ChoiceOption {
                        export: "blue".into(),
                        display: "Azure".into(),
                    },
                    ChoiceOption {
                        export: "green".into(),
                        display: "Green".into(),
                    },
                ]),
                default_value: Some(FieldValue::Choices(vec!["green".into()])),
                ..Default::default()
            },
        },
    );
    assert_eq!(
        e.form_workflows().unwrap().fields[0].default_value,
        Some(FieldValue::Text("green".into()))
    );
    assert_eq!(value(&e, "color"), FieldValue::Text("blue".into()));
}

#[test]
fn radio_groups_have_exclusive_native_states_and_atomic_validation() {
    let mut e = editor();
    let options = vec![
        RadioWidget {
            value: "accept".into(),
            rect: [50., 100., 70., 120.],
        },
        RadioWidget {
            value: "decline".into(),
            rect: [50., 140., 70., 160.],
        },
    ];
    workflow(
        &mut e,
        W::AddRadioGroup {
            page: 0,
            name: "decision".into(),
            options: options.clone(),
            selected: Some("accept".into()),
            tooltip: Some("Choose one decision".into()),
        },
    );
    let info = e.inspect().unwrap().fields[0].clone();
    assert_eq!(info.widgets.len(), 2);
    assert_eq!(info.flags & (1 << 15), 1 << 15);
    assert_eq!(info.value, FieldValue::Name("accept".into()));
    assert!(info.editable);
    e.apply(&[Command::SetFieldValue {
        name: "decision".into(),
        value: FieldValue::Name("decline".into()),
    }])
    .unwrap();
    let doc = load(&e);
    let states = info
        .widgets
        .iter()
        .map(|w| {
            doc.get_dictionary((w.object_id.number, w.object_id.generation))
                .unwrap()
                .get(b"AS")
                .unwrap()
                .as_name()
                .unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(states, vec![b"Off".as_slice(), b"decline".as_slice()]);
    assert_eq!(
        open(&e.save().unwrap()).inspect().unwrap().fields[0].value,
        FieldValue::Name("decline".into())
    );
    let mut duplicate = options.clone();
    duplicate[1].value = "accept".into();
    unchanged(
        &mut e,
        &[Command::FormWorkflow {
            command: W::AddRadioGroup {
                page: 0,
                name: "invalid".into(),
                options: duplicate,
                selected: None,
                tooltip: None,
            },
        }],
    );
    unchanged(
        &mut e,
        &[Command::SetFieldValue {
            name: "decision".into(),
            value: FieldValue::Name("missing".into()),
        }],
    );
    e.apply(&[Command::SetFieldValue {
        name: "decision".into(),
        value: FieldValue::Empty,
    }])
    .unwrap();
    assert_eq!(value(&e, "decision"), FieldValue::Name("Off".into()));
}

const DATA:&[u8]=br#"<xfa:datasets xmlns:xfa="http://www.xfa.org/schema/xfa-data/1.0/"><xfa:data><form><name>Alice</name></form></xfa:data></xfa:datasets>"#;
const TEMPLATE:&[u8]=br#"<template xmlns="http://www.xfa.org/schema/xfa-template/3.3/"><subform layout="tb"><occur max="-1"/><event activity="initialize"><script contentType="application/x-javascript">throw new Error('must never execute')</script></event></subform></template>"#;

#[test]
fn xfa_dataset_exchange_preserves_other_packets_and_synchronizes_native_fields() {
    let mut native = editor();
    add_text(&mut native, "name", "Alice", false);
    native
        .set_default_font(include_bytes!(
            "../../pdf-studio-document/assets/DejaVuSans.ttf"
        ))
        .unwrap();
    let vendor = b"<vendor xmlns='urn:private'><value><![CDATA[opaque <&>]]></value></vendor>";
    let mut e = with_xfa(
        &native,
        &[
            ("template", TEMPLATE),
            ("datasets", DATA),
            ("vendor", vendor),
        ],
    );
    e.set_default_font(include_bytes!(
        "../../pdf-studio-document/assets/DejaVuSans.ttf"
    ))
    .unwrap();
    let before = e.xfa_packets().unwrap();
    let xfa = e.form_workflows().unwrap().xfa;
    assert!(
        xfa.present
            && xfa.dynamic
            && xfa.scripted
            && xfa.can_keep_acroform
            && xfa.can_flatten_appearances
    );
    assert_eq!(xfa.data[0].path, "form[0].name[0]");
    let input="<?xml version=\"1.0\"?><xfa:datasets xmlns:xfa=\"http://www.xfa.org/schema/xfa-data/1.0/\"><xfa:data><form><name>Łukasz &amp; &#x3b2;</name></form></xfa:data></xfa:datasets>";
    workflow(
        &mut e,
        W::ImportXfaDatasets {
            xml: input.into(),
            synchronize_acroform: true,
        },
    );
    let after = e.xfa_packets().unwrap();
    assert_eq!(after[0].bytes, before[0].bytes);
    assert_eq!(after[2].bytes, before[2].bytes);
    assert_eq!(value(&e, "name"), FieldValue::Text("Łukasz & β".into()));
    assert_eq!(e.form_workflows().unwrap().xfa.data[0].value, "Łukasz & β");
    assert!(!String::from_utf8(e.xfa_datasets().unwrap().unwrap())
        .unwrap()
        .contains("<?xml"));
    let retained = e.save().unwrap();
    workflow(
        &mut e,
        W::ConvertXfa {
            mode: XfaConversionMode::KeepAcroform,
        },
    );
    assert!(!e.form_workflows().unwrap().xfa.present);
    assert_eq!(value(&e, "name"), FieldValue::Text("Łukasz & β".into()));
    assert!(e.inspect().unwrap().fields[0].editable);
    assert!(open(&retained).form_workflows().unwrap().xfa.present);
}

#[test]
fn combined_xdp_export_materializes_namespaces_and_import_strips_declaration() {
    let mut native = editor();
    add_text(&mut native, "name", "Alice", false);
    let xdp=br#"<?xml version="1.0"?><xdp:xdp xmlns:xdp="http://ns.adobe.com/xdp/" xmlns:xfa="http://www.xfa.org/schema/xfa-data/1.0/" xmlns:v="urn:vendor"><v:before>opaque</v:before><xfa:datasets><xfa:data><form><name>Alice</name><datasets>ordinary data field</datasets></form></xfa:data></xfa:datasets><v:after keep="yes"/></xdp:xdp>"#;
    let mut e = with_xdp(&native, xdp);
    let exported = String::from_utf8(e.xfa_datasets().unwrap().unwrap()).unwrap();
    assert!(exported.contains("xmlns:xfa=\"http://www.xfa.org/schema/xfa-data/1.0/\""));
    assert_eq!(e.form_workflows().unwrap().xfa.data.len(), 2);
    workflow(
        &mut e,
        W::ImportXfaDatasets {
            xml: format!(
                "<?xml version=\"1.0\"?>{}",
                String::from_utf8(DATA.to_vec())
                    .unwrap()
                    .replace("Alice", "Bob")
            ),
            synchronize_acroform: false,
        },
    );
    let packet = String::from_utf8(e.xfa_packets().unwrap()[0].bytes.clone()).unwrap();
    assert_eq!(packet.matches("<?xml").count(), 1);
    assert!(packet.contains("<v:before>opaque</v:before>"));
    assert!(packet.contains("<v:after keep=\"yes\"/>"));
    assert_eq!(e.form_workflows().unwrap().xfa.data[0].value, "Bob");
    let mut empty = with_xdp(
        &native,
        br#"<xdp:xdp xmlns:xdp="http://ns.adobe.com/xdp/"/>"#,
    );
    workflow(
        &mut empty,
        W::ImportXfaDatasets {
            xml: String::from_utf8(DATA.to_vec()).unwrap(),
            synchronize_acroform: false,
        },
    );
    assert_eq!(empty.form_workflows().unwrap().xfa.data[0].value, "Alice");
}

#[test]
fn xfa_packet_preamble_namespaces_are_preserved_and_missing_data_is_inserted_before_postamble() {
    let native = editor();
    let preamble=br#"<xdp:xdp xmlns:xdp="http://ns.adobe.com/xdp/" xmlns:xfa="http://www.xfa.org/schema/xfa-data/1.0/">"#;
    let data = br#"<xfa:datasets><xfa:data><name>Before</name></xfa:data></xfa:datasets>"#;
    let postamble = b"</xdp:xdp>";
    let e = with_xfa(
        &native,
        &[
            ("preamble", preamble),
            ("datasets", data),
            ("postamble", postamble),
        ],
    );
    let exported = String::from_utf8(e.xfa_datasets().unwrap().unwrap()).unwrap();
    assert!(exported.contains("xmlns:xfa="));
    assert_eq!(e.form_workflows().unwrap().xfa.data[0].value, "Before");
    let mut missing = with_xfa(&native, &[("preamble", preamble), ("postamble", postamble)]);
    workflow(
        &mut missing,
        W::ImportXfaDatasets {
            xml: String::from_utf8(DATA.to_vec()).unwrap(),
            synchronize_acroform: false,
        },
    );
    assert_eq!(
        missing
            .xfa_packets()
            .unwrap()
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>(),
        vec!["preamble", "datasets", "postamble"]
    );
}

#[test]
fn unsafe_invalid_and_oversized_xfa_edits_leave_every_byte_unchanged() {
    let mut e = with_xfa(&editor(), &[("template", TEMPLATE), ("datasets", DATA)]);
    for xml in [
        "<!DOCTYPE datasets [<!ENTITY secret SYSTEM 'file:///etc/passwd'>]><datasets>&secret;</datasets>".to_owned(),
        "<xfa:datasets><xfa:data/></xfa:datasets>".to_owned(),
        "<datasets xmlns='urn:wrong'><data/></datasets>".to_owned(),
        "<xfa:datasets xmlns:xfa='http://www.xfa.org/schema/xfa-data/1.0/'><xfa:data><x>&#0;</x></xfa:data></xfa:datasets>".to_owned(),
        format!("<xfa:datasets xmlns:xfa='http://www.xfa.org/schema/xfa-data/1.0/'>{}{}</xfa:datasets>","<deep>".repeat(130),"</deep>".repeat(130)),
    ] {unchanged(&mut e,&[Command::FormWorkflow{command:W::ImportXfaDatasets{xml,synchronize_acroform:false}}]);}
    unchanged(
        &mut e,
        &[Command::FormWorkflow {
            command: W::ConvertXfa {
                mode: XfaConversionMode::KeepAcroform,
            },
        }],
    );
    let data = e.save().unwrap();
    let mut options = OpenOptions::default();
    options.max_stream_bytes = 1024;
    let mut limited = PdfEditor::open(&data, options).unwrap();
    let xml = String::from_utf8(DATA.to_vec())
        .unwrap()
        .replace("Alice", &"A".repeat(2048));
    unchanged(
        &mut limited,
        &[Command::FormWorkflow {
            command: W::ImportXfaDatasets {
                xml,
                synchronize_acroform: false,
            },
        }],
    );
}

#[test]
fn flattening_native_xfa_fallback_transfers_tagged_widget_ownership_to_page_content() {
    let mut native = editor();
    add_text(&mut native, "name", "Alice", false);
    native
        .apply(&[Command::Accessibility {
            command: AccessibilityCommand::AutoTag {
                pages: vec![0],
                language: Some("en".into()),
            },
        }])
        .unwrap();
    let before = native.accessibility().unwrap();
    assert_eq!(before.object_reference_count, 1);
    let mut e = with_xfa(&native, &[("template", TEMPLATE), ("datasets", DATA)]);
    workflow(
        &mut e,
        W::ConvertXfa {
            mode: XfaConversionMode::FlattenAppearances,
        },
    );
    let report = e.accessibility().unwrap();
    assert_eq!(report.object_reference_count, 0);
    assert_eq!(report.marked_content_count, before.marked_content_count + 1);
    assert!(
        report.issues.iter().all(|i| i.severity != "error"),
        "{:?}",
        report.issues
    );
    assert!(e.inspect().unwrap().fields.is_empty());
    assert!(!e.form_workflows().unwrap().xfa.present);
    let doc = load(&e);
    let page = *doc.get_pages().values().next().unwrap();
    let operations = Content::decode(&doc.get_page_content(page))
        .unwrap()
        .operations;
    assert!(operations.iter().any(|op| op.operator == "Do"));
    assert!(e
        .objects(0)
        .unwrap()
        .iter()
        .any(|object| object.text.as_deref() == Some("Alice")));
    assert!(open(&e.save().unwrap())
        .accessibility()
        .unwrap()
        .issues
        .iter()
        .all(|i| i.severity != "error"));
}

#[test]
fn orphan_widget_fallback_cannot_be_silently_flattened() {
    let mut native = editor();
    add_text(&mut native, "name", "Alice", false);
    let mut doc = load(&native);
    let page = *doc.get_pages().values().next().unwrap();
    doc.get_dictionary_mut(page).unwrap().remove(b"Annots");
    let mut e = with_xfa(&open(&bytes(&mut doc)), &[("datasets", DATA)]);
    assert!(!e.form_workflows().unwrap().xfa.can_flatten_appearances);
    unchanged(
        &mut e,
        &[Command::FormWorkflow {
            command: W::ConvertXfa {
                mode: XfaConversionMode::FlattenAppearances,
            },
        }],
    );
}

#[test]
fn password_fields_never_persist_new_values_or_defaults_and_inspection_does_not_disclose_source_secrets(
) {
    let mut e = editor();
    add_text(&mut e, "password", "", false);
    add_text(&mut e, "calculated", "0", false);
    workflow(
        &mut e,
        W::PatchField {
            name: "password".into(),
            patch: FieldPropertiesPatch {
                password: Some(true),
                ..Default::default()
            },
        },
    );
    unchanged(
        &mut e,
        &[Command::SetFieldValue {
            name: "password".into(),
            value: FieldValue::Text("new-secret".into()),
        }],
    );
    unchanged(
        &mut e,
        &[Command::FormWorkflow {
            command: W::PatchField {
                name: "password".into(),
                patch: FieldPropertiesPatch {
                    default_value: Some(FieldValue::Text("default-secret".into())),
                    ..Default::default()
                },
            },
        }],
    );
    unchanged(
        &mut e,
        &[Command::FormWorkflow {
            command: rule("calculated", field("password")),
        }],
    );
    unchanged(
        &mut e,
        &[Command::FormWorkflow {
            command: rule("password", E::Number { value: 42. }),
        }],
    );
    let info = e
        .inspect()
        .unwrap()
        .fields
        .into_iter()
        .find(|f| f.name == "password")
        .unwrap();
    let id = (info.object_id.number, info.object_id.generation);
    let mut doc = load(&e);
    let node = doc.get_dictionary(id).unwrap();
    assert!(!node.has(b"V"));
    assert!(!node.has(b"DV"));
    // Malformed external inputs may already contain password data. Inspectors
    // never expose it; an explicit clear removes values and normal appearances.
    let node = doc.get_dictionary_mut(id).unwrap();
    node.set("V", lopdf::text_string("external-secret"));
    node.set("DV", lopdf::text_string("external-default"));
    let mut imported = open(&bytes(&mut doc));
    assert_eq!(value(&imported, "password"), FieldValue::Empty);
    assert!(!serde_json::to_string(&imported.form_workflows().unwrap())
        .unwrap()
        .contains("external-"));
    imported
        .apply(&[Command::SetFieldValue {
            name: "password".into(),
            value: FieldValue::Empty,
        }])
        .unwrap();
    let saved = imported.save().unwrap();
    assert!(!saved
        .windows(b"external-secret".len())
        .any(|window| window == b"external-secret"));
    let reopened = open(&saved);
    assert_eq!(value(&reopened, "password"), FieldValue::Empty);
    let doc = load(&reopened);
    let node = doc.get_dictionary(id).unwrap();
    assert!(!node.has(b"V"));
    assert!(!node.has(b"DV"));
    add_text(&mut e, "normal", "already entered", false);
    unchanged(
        &mut e,
        &[Command::FormWorkflow {
            command: W::PatchField {
                name: "normal".into(),
                patch: FieldPropertiesPatch {
                    password: Some(true),
                    ..Default::default()
                },
            },
        }],
    );
}

#[test]
fn flattening_reuses_internally_tagged_appearance_stream_identity() {
    let mut native = editor();
    add_text(&mut native, "name", "Tagged appearance", false);
    let widget = native.inspect().unwrap().fields[0].widgets[0].object_id;
    let mut doc = load(&native);
    let page = *doc.get_pages().values().next().unwrap();
    let appearance = doc
        .get_dictionary((widget.number, widget.generation))
        .unwrap()
        .get(b"AP")
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"N")
        .unwrap()
        .as_reference()
        .unwrap();
    let stream = doc.get_object(appearance).unwrap().as_stream().unwrap();
    let mut operations = Content::decode(&stream.get_plain_content().unwrap())
        .unwrap()
        .operations;
    operations.insert(
        0,
        lopdf::content::Operation::new(
            "BDC",
            vec![
                Object::Name(b"P".to_vec()),
                Object::Dictionary(dictionary! {"MCID"=>0}),
            ],
        ),
    );
    operations.push(lopdf::content::Operation::new("EMC", vec![]));
    let mut rewritten = stream.clone();
    rewritten.set_plain_content(Content { operations }.encode().unwrap());
    doc.objects.insert(appearance, Object::Stream(rewritten));
    let root = doc.new_object_id();
    let paragraph=doc.add_object(dictionary!{"Type"=>"StructElem","S"=>"P","P"=>root,"Pg"=>page,"K"=>dictionary!{"Type"=>"MCR","Pg"=>page,"Stm"=>appearance,"MCID"=>0}});
    doc.objects.insert(
        root,
        dictionary! {"Type"=>"StructTreeRoot","K"=>vec![Object::Reference(paragraph)]}.into(),
    );
    doc.catalog_mut().unwrap().set("StructTreeRoot", root);
    doc.catalog_mut()
        .unwrap()
        .set("MarkInfo", dictionary! {"Marked"=>true});
    let mut native = open(&bytes(&mut doc));
    native
        .apply(&[Command::Accessibility {
            command: AccessibilityCommand::RebuildParentTree,
        }])
        .unwrap();
    let mut e = with_xfa(&native, &[("datasets", DATA)]);
    workflow(
        &mut e,
        W::ConvertXfa {
            mode: XfaConversionMode::FlattenAppearances,
        },
    );
    let doc = load(&e);
    let page = doc.get_dictionary(page).unwrap();
    let resources = resolve(&doc, page.get(b"Resources").unwrap())
        .as_dict()
        .unwrap();
    let xobjects = resolve(&doc, resources.get(b"XObject").unwrap())
        .as_dict()
        .unwrap();
    assert!(
        xobjects
            .iter()
            .any(|(_, value)| value.as_reference().ok() == Some(appearance)),
        "the painted Form must retain the tagged AP's structural identity"
    );
    assert!(doc
        .get_object(appearance)
        .unwrap()
        .as_stream()
        .unwrap()
        .dict
        .has(b"StructParents"));
    let report = e.accessibility().unwrap();
    assert_eq!(report.marked_content_count, 1);
    assert!(
        report.issues.iter().all(|issue| issue.severity != "error"),
        "{:?}",
        report.issues
    );
}
