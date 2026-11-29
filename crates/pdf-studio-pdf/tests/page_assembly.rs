use lopdf::{
    content::{Content, Operation},
    dictionary, Dictionary, Document, Object, Stream,
};
use pdf_studio_pdf::{Command, OpenOptions, PdfEditor};

fn fixture(label: &str, base_font: &str) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let root = doc.new_object_id();
    let font=doc.add_object(dictionary!{"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>base_font,"Encoding"=>"WinAnsiEncoding"});
    let field = doc.new_object_id();
    let mut page_ids = vec![];
    let mut widgets = vec![];
    for index in 0..2 {
        let page = doc.new_object_id();
        let widget = doc.add_object(dictionary! {
            "Type"=>"Annot","Subtype"=>"Widget","Parent"=>field,"P"=>page,
            "Rect"=>vec![10.into(),10.into(),150.into(),35.into()],"F"=>4,
            "PrivateWidget"=>Object::string_literal(label),
        });
        widgets.push(widget);
        let operations = vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec![Object::Name(b"F0".to_vec()), 12.into()]),
            Operation::new("Td", vec![20.into(), 100.into()]),
            Operation::new(
                "Tj",
                vec![Object::string_literal(format!("{label} page {index}"))],
            ),
            Operation::new("ET", vec![]),
        ];
        let content = doc.add_object(Stream::new(
            Dictionary::new(),
            Content { operations }.encode().unwrap(),
        ));
        doc.objects.insert(page,dictionary!{
            "Type"=>"Page","Parent"=>pages,"Contents"=>content,"Annots"=>vec![Object::Reference(widget)],
            "MediaBox"=>vec![(-20).into(),(-10).into(),300.into(),400.into()],
            "CropBox"=>vec![0.into(),0.into(),280.into(),380.into()],"Rotate"=>index*90,"UserUnit"=>1.25,
            "Resources"=>dictionary!{"Font"=>dictionary!{"F0"=>font}},
        }.into());
        page_ids.push(page);
    }
    doc.objects.insert(
        field,
        dictionary! {
            "FT"=>"Tx","T"=>Object::string_literal("Customer"),"V"=>Object::string_literal(label),
            "Kids"=>widgets.iter().map(|id|Object::Reference(*id)).collect::<Vec<_>>(),
        }
        .into(),
    );
    let form=doc.add_object(dictionary!{"Fields"=>vec![Object::Reference(field)],
        "DR"=>dictionary!{"Font"=>dictionary!{"F0"=>font}},"DA"=>Object::string_literal("/F0 11 Tf 0 g"),
        "CO"=>vec![Object::Reference(field)],"PrivateForm"=>Object::string_literal(label)});
    let attached = doc.add_object(Stream::new(
        dictionary! {"Type"=>"EmbeddedFile"},
        format!("attachment:{label}").into_bytes(),
    ));
    let spec=doc.add_object(dictionary!{"Type"=>"Filespec","F"=>Object::string_literal("evidence.txt"),"EF"=>dictionary!{"F"=>attached}});
    let names = dictionary! {
        "EmbeddedFiles"=>dictionary!{"Names"=>vec![Object::string_literal("evidence.txt"),Object::Reference(spec)]},
        "Dests"=>dictionary!{"Names"=>vec![Object::string_literal("landing"),Object::Array(vec![Object::Reference(page_ids[0]),Object::Name(b"Fit".to_vec())]),
            Object::string_literal("second"),Object::Array(vec![Object::Reference(page_ids[1]),Object::Name(b"Fit".to_vec())])]},
    };
    let link=doc.add_object(dictionary!{"Type"=>"Annot","Subtype"=>"Link","Rect"=>vec![10.into(),50.into(),100.into(),65.into()],
        "Dest"=>Object::string_literal("landing")});
    doc.get_dictionary_mut(page_ids[0]).unwrap().set(
        "Annots",
        vec![Object::Reference(widgets[0]), Object::Reference(link)],
    );
    let outlines = doc.new_object_id();
    let a = doc.new_object_id();
    let b = doc.new_object_id();
    doc.objects.insert(
        a,
        dictionary! {"Title"=>Object::string_literal(format!("{label} first")),"Parent"=>outlines,
        "Dest"=>Object::Name(b"landing".to_vec()),"Next"=>b,"PrivateOutline"=>42}
        .into(),
    );
    doc.objects.insert(
        b,
        dictionary! {"Title"=>Object::string_literal(format!("{label} second")),"Parent"=>outlines,
        "Dest"=>vec![Object::Reference(page_ids[1]),Object::Name(b"Fit".to_vec())],"Prev"=>a}
        .into(),
    );
    doc.objects.insert(
        outlines,
        dictionary! {"Type"=>"Outlines","First"=>a,"Last"=>b,"Count"=>2}.into(),
    );
    doc.objects.insert(pages,dictionary!{"Type"=>"Pages","Kids"=>page_ids.iter().map(|id|Object::Reference(*id)).collect::<Vec<_>>(),"Count"=>2}.into());
    doc.objects.insert(root,dictionary!{"Type"=>"Catalog","Pages"=>pages,"AcroForm"=>form,
        "Names"=>names,"Outlines"=>outlines,"PrivateCatalog"=>Object::string_literal(label),
        "PageLabels"=>dictionary!{"Nums"=>vec![0.into(),Object::Dictionary(dictionary!{"S"=>"R","P"=>Object::string_literal("Part "),"St"=>3}),
            1.into(),Object::Dictionary(dictionary!{"S"=>"D","P"=>Object::string_literal("Body "),"St"=>10})]},
    }.into());
    doc.trailer.set("Root", root);
    let mut bytes = vec![];
    doc.save_to(&mut bytes).unwrap();
    bytes
}

fn dict<'a>(doc: &'a Document, obj: &'a Object) -> &'a Dictionary {
    match obj {
        Object::Reference(id) => doc.get_dictionary(*id).unwrap(),
        other => other.as_dict().unwrap(),
    }
}

#[test]
fn merging_acroforms_preserves_fields_resources_destinations_attachments_and_outlines() {
    let mut editor =
        PdfEditor::open(&fixture("base", "Helvetica"), OpenOptions::default()).unwrap();
    let outcome = editor
        .merge(&fixture("import", "Times-Roman"), &[0], 1)
        .unwrap();
    assert!(outcome
        .warnings
        .iter()
        .any(|message| message.contains("Customer_2")));
    let info = editor.inspect().unwrap();
    assert_eq!(info.pages.len(), 3);
    let field = info
        .fields
        .iter()
        .find(|field| field.name == "Customer_2")
        .unwrap();
    assert_eq!(field.widgets.len(), 1);
    assert_eq!(field.widgets[0].page, Some(1));
    assert_eq!(
        info.fields
            .iter()
            .find(|field| field.name == "Customer")
            .unwrap()
            .widgets
            .len(),
        2
    );
    assert_eq!(info.bookmarks.len(), 3);
    assert!(info.bookmarks.iter().any(|b| b.title == "import first"));
    let bytes = editor.save().unwrap();
    let doc = Document::load_mem(&bytes).unwrap();
    let form = dict(&doc, doc.catalog().unwrap().get(b"AcroForm").unwrap());
    let fonts = dict(
        &doc,
        dict(&doc, form.get(b"DR").unwrap()).get(b"Font").unwrap(),
    );
    assert_eq!(fonts.len(), 2);
    assert!(fonts.has(b"F0_2"));
    let copied = doc.get_dictionary(field.object_id.into()).unwrap();
    assert!(String::from_utf8_lossy(copied.get(b"DA").unwrap().as_str().unwrap()).contains("F0_2"));
    let names = dict(&doc, doc.catalog().unwrap().get(b"Names").unwrap());
    assert_eq!(
        dict(&doc, names.get(b"EmbeddedFiles").unwrap())
            .get(b"Names")
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        4
    );
    let incoming_page = doc.get_dictionary(info.pages[1].object_id.into()).unwrap();
    let annotations = incoming_page.get(b"Annots").unwrap().as_array().unwrap();
    let link = dict(&doc, &annotations[1]);
    assert_eq!(
        link.get(b"Dest").unwrap().as_str().unwrap(),
        b"landing [imported 2]"
    );
    let destinations = dict(&doc, names.get(b"Dests").unwrap())
        .get(b"Names")
        .unwrap()
        .as_array()
        .unwrap();
    let target = destinations
        .chunks_exact(2)
        .find(|pair| pair[0].as_str().unwrap() == b"landing [imported 2]")
        .unwrap();
    assert_eq!(
        target[1].as_array().unwrap()[0].as_reference().unwrap(),
        info.pages[1].object_id.into()
    );
    let labels = dict(&doc, doc.catalog().unwrap().get(b"PageLabels").unwrap())
        .get(b"Nums")
        .unwrap()
        .as_array()
        .unwrap();
    assert_eq!(labels.len(), 6);
    assert_eq!(
        labels[3]
            .as_dict()
            .unwrap()
            .get(b"St")
            .unwrap()
            .as_i64()
            .unwrap(),
        3
    );
    assert_eq!(
        labels[5]
            .as_dict()
            .unwrap()
            .get(b"St")
            .unwrap()
            .as_i64()
            .unwrap(),
        10
    );
    let reloaded = PdfEditor::open(&bytes, OpenOptions::default()).unwrap();
    assert_eq!(reloaded.inspect().unwrap().fields.len(), 2);
}

#[test]
fn page_selection_duplicates_independent_forms_within_the_final_page_limit() {
    let bytes = fixture("base", "Helvetica");
    let options = OpenOptions {
        max_pages: 2,
        ..OpenOptions::default()
    };
    let mut editor = PdfEditor::open(&bytes, options).unwrap();
    editor
        .apply(&[Command::SelectPages { pages: vec![0, 0] }])
        .unwrap();
    let info = editor.inspect().unwrap();
    assert_eq!(info.pages.len(), 2);
    assert_ne!(info.pages[0].object_id, info.pages[1].object_id);
    assert_eq!(info.fields.len(), 2);
    for field in &info.fields {
        assert_eq!(field.widgets.len(), 1);
    }
    assert_eq!(info.bookmarks.len(), 1);
    let doc = Document::load_mem(&editor.save().unwrap()).unwrap();
    for page in &info.pages {
        let node = doc.get_dictionary(page.object_id.into()).unwrap();
        assert_eq!(node.get(b"UserUnit").unwrap().as_float().unwrap(), 1.25);
        assert!(node.has(b"Resources"));
    }
    let labels = dict(&doc, doc.catalog().unwrap().get(b"PageLabels").unwrap())
        .get(b"Nums")
        .unwrap()
        .as_array()
        .unwrap();
    assert_eq!(
        labels[1]
            .as_dict()
            .unwrap()
            .get(b"St")
            .unwrap()
            .as_i64()
            .unwrap(),
        3
    );
    assert_eq!(
        labels[3]
            .as_dict()
            .unwrap()
            .get(b"St")
            .unwrap()
            .as_i64()
            .unwrap(),
        3
    );
}

#[test]
fn extraction_prunes_missing_destinations_but_preserves_unknown_catalog_and_field_data() {
    let mut editor =
        PdfEditor::open(&fixture("base", "Helvetica"), OpenOptions::default()).unwrap();
    editor
        .apply(&[Command::SelectPages { pages: vec![1] }])
        .unwrap();
    let info = editor.inspect().unwrap();
    assert_eq!(info.pages.len(), 1);
    assert_eq!(info.pages[0].rotation, 90);
    assert_eq!(info.fields[0].widgets.len(), 1);
    assert_eq!(info.fields[0].widgets[0].page, Some(0));
    assert_eq!(info.bookmarks.len(), 1);
    assert_eq!(info.bookmarks[0].title, "base second");
    let doc = Document::load_mem(&editor.save().unwrap()).unwrap();
    assert_eq!(
        doc.catalog()
            .unwrap()
            .get(b"PrivateCatalog")
            .unwrap()
            .as_str()
            .unwrap(),
        b"base"
    );
    let names = dict(&doc, doc.catalog().unwrap().get(b"Names").unwrap());
    let dests = dict(&doc, names.get(b"Dests").unwrap())
        .get(b"Names")
        .unwrap()
        .as_array()
        .unwrap();
    assert_eq!(dests.len(), 2);
    assert_eq!(dests[0].as_str().unwrap(), b"second");
}

#[test]
fn malformed_or_out_of_range_page_assembly_rolls_back_exactly() {
    let bytes = fixture("base", "Helvetica");
    let mut editor = PdfEditor::open(&bytes, OpenOptions::default()).unwrap();
    for pages in [vec![], vec![2], vec![0, usize::MAX]] {
        assert!(editor.apply(&[Command::SelectPages { pages }]).is_err());
        assert_eq!(editor.save().unwrap(), bytes);
    }
    let mut invalid = Document::load_mem(&fixture("bad", "Helvetica")).unwrap();
    let mut form = dict(
        &invalid,
        invalid.catalog().unwrap().get(b"AcroForm").unwrap(),
    )
    .clone();
    form.set("XFA", Object::string_literal("incompatible XFA packets"));
    invalid.catalog_mut().unwrap().set("AcroForm", form);
    let mut source = vec![];
    invalid.save_to(&mut source).unwrap();
    assert!(editor.merge(&source, &[0], 0).is_err());
    assert_eq!(editor.save().unwrap(), bytes);
}
