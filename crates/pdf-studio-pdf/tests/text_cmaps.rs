use lopdf::{dictionary, Dictionary, Document, Object, Stream};
use pdf_studio_pdf::{CMapRegistry, OpenOptions, PdfCMap, PdfCharacterCode, PdfEditor};

const PACKED: &[(&str, &[u8])] = &[
    (
        "90ms-RKSJ-H",
        include_bytes!("fixtures/cmaps/90ms-RKSJ-H.bcmap"),
    ),
    (
        "90ms-RKSJ-V",
        include_bytes!("fixtures/cmaps/90ms-RKSJ-V.bcmap"),
    ),
    (
        "UniJIS-UTF16-H",
        include_bytes!("fixtures/cmaps/UniJIS-UTF16-H.bcmap"),
    ),
    (
        "UniJIS-UTF16-V",
        include_bytes!("fixtures/cmaps/UniJIS-UTF16-V.bcmap"),
    ),
    (
        "Adobe-Japan1-UCS2",
        include_bytes!("fixtures/cmaps/Adobe-Japan1-UCS2.bcmap"),
    ),
];
fn japanese(encoding: &str, bytes: &[u8]) -> Document {
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let descendant=doc.add_object(dictionary!{"Type"=>"Font","Subtype"=>"CIDFontType0","BaseFont"=>"HeiseiMin-W3","CIDSystemInfo"=>dictionary!{"Registry"=>Object::string_literal("Adobe"),"Ordering"=>Object::string_literal("Japan1"),"Supplement"=>6},"DW"=>1000,"DW2"=>vec![880.into(),(-1000).into()]});
    let font=doc.add_object(dictionary!{"Type"=>"Font","Subtype"=>"Type0","BaseFont"=>"HeiseiMin-W3","Encoding"=>Object::Name(encoding.as_bytes().to_vec()),"DescendantFonts"=>vec![Object::Reference(descendant)]});
    let content = lopdf::content::Content {
        operations: vec![
            lopdf::content::Operation::new("BT", vec![]),
            lopdf::content::Operation::new("Tf", vec![Object::Name(b"F1".to_vec()), 12.into()]),
            lopdf::content::Operation::new(
                "Tm",
                vec![
                    1.into(),
                    0.into(),
                    0.into(),
                    1.into(),
                    100.into(),
                    200.into(),
                ],
            ),
            lopdf::content::Operation::new(
                "Tj",
                vec![Object::String(
                    bytes.to_vec(),
                    lopdf::StringFormat::Hexadecimal,
                )],
            ),
            lopdf::content::Operation::new("ET", vec![]),
        ],
    }
    .encode()
    .unwrap();
    let content = doc.add_object(Stream::new(Dictionary::new(), content));
    let page=doc.add_object(dictionary!{"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),400.into(),400.into()],"Resources"=>dictionary!{"Font"=>dictionary!{"F1"=>font}},"Contents"=>content});
    doc.objects.insert(
        pages,
        dictionary! {"Type"=>"Pages","Kids"=>vec![Object::Reference(page)],"Count"=>1}.into(),
    );
    let catalog = doc.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
    doc.trailer.set("Root", catalog);
    doc
}
fn open(mut document: Document) -> PdfEditor {
    let mut bytes = vec![];
    document.save_to(&mut bytes).unwrap();
    PdfEditor::open(&bytes, OpenOptions::default()).unwrap()
}
fn registered() -> CMapRegistry {
    let mut registry = CMapRegistry::default();
    for (name, bytes) in PACKED {
        registry.register(name, bytes).unwrap();
    }
    registry
}

#[test]
fn codespaces_use_byte_components_and_reject_ambiguous_prefixes() {
    let map = PdfCMap::parse(
        b"1 begincodespacerange <8140> <9FFC> endcodespacerange",
        1024,
    )
    .unwrap();
    assert!(map.decode_codes(&[0x82, 0x40]).is_ok());
    assert!(map.decode_codes(&[0x82, 0x00]).is_err());
    assert!(PdfCMap::parse(
        b"2 begincodespacerange <00> <FF> <8100> <81FF> endcodespacerange",
        1024
    )
    .is_err());
}
#[test]
fn registered_named_inheritance_is_exact_and_child_mappings_override_parent() {
    let mut registry = CMapRegistry::default();
    registry
        .register(
            "Child",
            b"/Parent usecmap /WMode 0 def 1 begincidchar <41> 9 endcidchar",
        )
        .unwrap();
    assert!(registry
        .get("Child")
        .unwrap_err()
        .to_string()
        .contains("Parent"));
    registry.register("Parent",b"/WMode 1 def 1 begincodespacerange <00> <FF> endcodespacerange 1 begincidrange <40> <42> 1 endcidrange 1 beginnotdefrange <00> <FF> 0 endnotdefrange").unwrap();
    let map = registry.get("Child").unwrap();
    assert_eq!(map.writing_mode(), 0);
    for (value, expected) in [(0x40, 1), (0x41, 9), (0x42, 3), (0x60, 0)] {
        assert_eq!(
            map.cid(&PdfCharacterCode { length: 1, value }),
            Some(expected)
        );
    }
    registry.register("Parent", b"/Child usecmap").unwrap();
    assert!(registry
        .get("Child")
        .unwrap_err()
        .to_string()
        .contains("cyclic"));
}
#[test]
fn packed_adobe_maps_preserve_japanese_mapping_and_vertical_inheritance() {
    let mut registry = registered();
    let mut names = PACKED
        .iter()
        .map(|(name, _)| name.to_string())
        .collect::<Vec<_>>();
    // Optional exhaustive gate uses exactly the application's pinned PDF.js set.
    if let Some(directory) = std::env::var_os("PDF_STUDIO_ALL_CMAPS") {
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|value| value.to_str()) != Some("bcmap") {
                continue;
            }
            let name = path.file_stem().unwrap().to_str().unwrap();
            registry
                .register(name, &std::fs::read(&path).unwrap())
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            names.push(name.into());
        }
    }
    for name in names {
        registry
            .get(&name)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
    }
    let horizontal = registry.get("UniJIS-UTF16-H").unwrap();
    let vertical = registry.get("UniJIS-UTF16-V").unwrap();
    let collection = registry.get("Adobe-Japan1-UCS2").unwrap();
    assert_eq!(horizontal.writing_mode(), 0);
    assert_eq!(vertical.writing_mode(), 1);
    let bytes = "日本語あいう"
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect::<Vec<_>>();
    for map in [horizontal, vertical] {
        let actual = map
            .decode_codes(&bytes)
            .unwrap()
            .iter()
            .map(|code| {
                let cid = map.cid(code).unwrap();
                collection
                    .unicode(&PdfCharacterCode {
                        length: 2,
                        value: cid,
                    })
                    .unwrap()
                    .unwrap()
            })
            .collect::<String>();
        assert_eq!(actual, "日本語あいう");
    }
    let shift_jis = registry.get("90ms-RKSJ-H").unwrap();
    let text = shift_jis
        .decode_codes(&[0x82, 0xa0, 0x82, 0xa2, 0x82, 0xa4])
        .unwrap()
        .iter()
        .map(|code| {
            collection
                .unicode(&PdfCharacterCode {
                    length: 2,
                    value: shift_jis.cid(code).unwrap(),
                })
                .unwrap()
                .unwrap()
        })
        .collect::<String>();
    assert_eq!(text, "あいう");
}
#[test]
fn missing_resources_are_listed_before_inspection_and_collection_unicode_is_used() {
    let mut editor = open(japanese(
        "90ms-RKSJ-V",
        &[0x82, 0xa0, 0x82, 0xa2, 0x82, 0xa4],
    ));
    assert_eq!(
        editor.required_cmaps().unwrap(),
        vec!["90ms-RKSJ-V", "Adobe-Japan1-UCS2"]
    );
    editor.register_cmap("90ms-RKSJ-V", PACKED[1].1).unwrap();
    assert_eq!(
        editor.required_cmaps().unwrap(),
        vec!["90ms-RKSJ-H", "Adobe-Japan1-UCS2"]
    );
    for (name, bytes) in PACKED {
        editor.register_cmap(name, bytes).unwrap();
    }
    assert!(editor.required_cmaps().unwrap().is_empty());
    let runs = editor.text_runs(0).unwrap();
    assert_eq!(runs[0].text.as_deref(), Some("あいう"));
    let objects = editor.objects(0).unwrap();
    assert_eq!(objects[0].text.as_deref(), Some("あいう"));
    assert!(
        objects[0].bounds[3] - objects[0].bounds[1] > objects[0].bounds[2] - objects[0].bounds[0]
    );
}
#[test]
fn portable_resource_embedding_reopens_without_registry_or_external_cmap() {
    let registry = registered();
    let mut doc = japanese("90ms-RKSJ-V", &[0x82, 0xa0, 0x82, 0xa2, 0x82, 0xa4]);
    registry.embed_into_document(&mut doc).unwrap();
    assert!(CMapRegistry::default().required(&doc).unwrap().is_empty());
    let editor = open(doc);
    assert!(editor.required_cmaps().unwrap().is_empty());
    assert_eq!(
        editor.text_runs(0).unwrap()[0].text.as_deref(),
        Some("あいう")
    );
    assert_eq!(
        editor.objects(0).unwrap()[0].text.as_deref(),
        Some("あいう")
    );
}
#[test]
fn malformed_packed_input_and_resource_names_fail_without_panics() {
    for bytes in [
        vec![],
        vec![2, 0, 1],
        vec![2, 0, 0],
        vec![2, 0x60, 0x80],
        vec![2, 0xc0, 1],
        vec![2, 0xe1, 1, 0x80],
        vec![2, 0x63, 1, 0, 0, 0, 0, 0x80, 0x80, 0x80, 0x80, 0x10, 0],
    ] {
        let mut registry = CMapRegistry::default();
        assert!(registry.register("Broken", &bytes).is_err(), "{bytes:?}");
    }
    for name in ["../path", "a/b", "", "Identity-H", "a\\b"] {
        assert!(CMapRegistry::default()
            .register(name, b"begincmap endcmap")
            .is_err());
    }
}

#[test]
fn cmap_resolution_leaves_opaque_vendor_dictionaries_unchanged() {
    let registry = registered();
    let mut doc = japanese("90ms-RKSJ-V", &[0x82, 0xa0]);
    let private = dictionary! {"Type"=>"VendorData","Subtype"=>"Type0","Encoding"=>"PrivateEncoding","ToUnicode"=>Object::string_literal("An unrelated private value")};
    let id = doc.add_object(private.clone());
    doc.catalog_mut().unwrap().set("VendorExtension", id);
    assert!(registry.required(&doc).unwrap().is_empty());
    registry.embed_into_document(&mut doc).unwrap();
    assert_eq!(doc.get_dictionary(id).unwrap(), &private);
}
