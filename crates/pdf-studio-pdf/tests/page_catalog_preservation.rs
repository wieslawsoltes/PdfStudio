//! Catalog regression fixtures distinguish semantic PDF references from opaque
//! extension data. No renderer is needed to verify these graph identities.

use lopdf::{dictionary, Dictionary, Document, Object, ObjectId, Stream};
use pdf_studio_pdf::{Command, OpenOptions, PdfEditor};

struct Fixture {
    doc: Document,
    pages: Vec<ObjectId>,
}

impl Fixture {
    fn new() -> Self {
        let mut doc = Document::with_version("1.7");
        let tree = doc.new_object_id();
        let mut pages = vec![];
        for _ in 0..2 {
            let contents = doc.add_object(Stream::new(Dictionary::new(), b"q Q\n".to_vec()));
            pages.push(doc.add_object(dictionary! {
                "Type" => "Page", "Parent" => tree,
                "MediaBox" => vec![0.into(), 0.into(), 300.into(), 400.into()],
                "Resources" => Dictionary::new(), "Contents" => contents,
                "Annots" => Vec::<Object>::new(),
            }));
        }
        doc.objects.insert(
            tree,
            dictionary! {
                "Type" => "Pages", "Count" => pages.len() as i64,
                "Kids" => pages.iter().copied().map(Object::Reference).collect::<Vec<_>>(),
            }
            .into(),
        );
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
        doc.trailer.set("Root", catalog);
        Self { doc, pages }
    }

    fn bytes(&mut self) -> Vec<u8> {
        let mut bytes = vec![];
        self.doc.save_to(&mut bytes).unwrap();
        bytes
    }

    fn destinations(&mut self, entries: &[(&str, usize)]) {
        let names = entries
            .iter()
            .flat_map(|(name, index)| {
                [
                    Object::string_literal(*name),
                    destination(self.pages[*index]),
                ]
            })
            .collect::<Vec<_>>();
        self.doc.catalog_mut().unwrap().set(
            "Names",
            dictionary! {
                "Dests" => dictionary! { "Names" => names },
            },
        );
    }

    fn link(&mut self, page: usize, label: &str, key: &str, value: Object) -> ObjectId {
        let mut link = dictionary! {
            "Type" => "Annot", "Subtype" => "Link", "P" => self.pages[page],
            "NM" => Object::string_literal(label),
            "Rect" => vec![10.into(), 10.into(), 100.into(), 25.into()],
        };
        link.set(key, value);
        let id = self.doc.add_object(link);
        self.doc
            .get_dictionary_mut(self.pages[page])
            .unwrap()
            .get_mut(b"Annots")
            .unwrap()
            .as_array_mut()
            .unwrap()
            .push(Object::Reference(id));
        id
    }

    fn form(&mut self, name: &str, base_font: &str, indirect: bool, field_da: bool) {
        let font = self.doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => base_font,
            "Encoding" => "WinAnsiEncoding",
        });
        let appearance = Object::string_literal("/F0 12 Tf 0 g");
        let appearance = if indirect {
            Object::Reference(self.doc.add_object(appearance))
        } else {
            appearance
        };
        let mut field = dictionary! {
            "Type" => "Annot", "Subtype" => "Widget", "FT" => "Tx",
            "T" => Object::string_literal(name), "V" => Object::string_literal(name),
            "P" => self.pages[0], "F" => 4,
            "Rect" => vec![10.into(), 40.into(), 140.into(), 65.into()],
        };
        if field_da {
            field.set("DA", appearance.clone());
        }
        let id = self.doc.add_object(field);
        self.doc
            .get_dictionary_mut(self.pages[0])
            .unwrap()
            .get_mut(b"Annots")
            .unwrap()
            .as_array_mut()
            .unwrap()
            .push(Object::Reference(id));
        let form = self.doc.add_object(dictionary! {
            "Fields" => vec![Object::Reference(id)],
            "DR" => dictionary! { "Font" => dictionary! { "F0" => font } },
            "DA" => appearance,
        });
        self.doc.catalog_mut().unwrap().set("AcroForm", form);
    }
}

fn destination(page: ObjectId) -> Object {
    Object::Array(vec![Object::Reference(page), Object::Name(b"Fit".to_vec())])
}

fn resolved<'a>(doc: &'a Document, mut value: &'a Object) -> &'a Object {
    for _ in 0..32 {
        match value {
            Object::Reference(id) => value = doc.get_object(*id).unwrap(),
            _ => return value,
        }
    }
    panic!("fixture reference cycle");
}

fn dict<'a>(doc: &'a Document, value: &'a Object) -> &'a Dictionary {
    resolved(doc, value).as_dict().unwrap()
}

fn named<'a>(doc: &'a Document, raw: &'a Object, name: &[u8]) -> Option<&'a Object> {
    let node = dict(doc, raw);
    if let Ok(entries) = node.get(b"Names") {
        for pair in resolved(doc, entries).as_array().unwrap().chunks_exact(2) {
            if resolved(doc, &pair[0]).as_str().unwrap() == name {
                return Some(&pair[1]);
            }
        }
    }
    if let Ok(kids) = node.get(b"Kids") {
        for kid in resolved(doc, kids).as_array().unwrap() {
            if let Some(value) = named(doc, kid, name) {
                return Some(value);
            }
        }
    }
    None
}

fn destination_page(doc: &Document, value: &Object) -> ObjectId {
    fn visit(doc: &Document, value: &Object, depth: usize) -> ObjectId {
        assert!(depth < 32, "cyclic destination in saved PDF");
        match resolved(doc, value) {
            Object::Array(values) => values[0].as_reference().unwrap(),
            Object::Dictionary(node) => visit(doc, node.get(b"D").unwrap(), depth + 1),
            Object::Name(name) | Object::String(name, _) => {
                let catalog = doc.catalog().unwrap();
                let target = catalog
                    .get(b"Names")
                    .ok()
                    .and_then(|raw| dict(doc, raw).get(b"Dests").ok())
                    .and_then(|root| named(doc, root, name))
                    .or_else(|| {
                        catalog
                            .get(b"Dests")
                            .ok()
                            .and_then(|raw| dict(doc, raw).get(name).ok())
                    })
                    .unwrap_or_else(|| {
                        panic!("unresolved destination {}", String::from_utf8_lossy(name))
                    });
                visit(doc, target, depth + 1)
            }
            other => panic!("invalid saved destination {other:?}"),
        }
    }
    visit(doc, value, 0)
}

fn link<'a>(doc: &'a Document, page: ObjectId, label: &str) -> &'a Dictionary {
    let page = doc.get_dictionary(page).unwrap();
    resolved(doc, page.get(b"Annots").unwrap())
        .as_array()
        .unwrap()
        .iter()
        .map(|raw| dict(doc, raw))
        .find(|node| {
            node.get(b"NM")
                .ok()
                .is_some_and(|value| resolved(doc, value).as_str().unwrap() == label.as_bytes())
        })
        .unwrap_or_else(|| panic!("missing link {label}"))
}

fn link_page(doc: &Document, page: ObjectId, label: &str) -> ObjectId {
    let node = link(doc, page, label);
    let destination = node
        .get(b"Dest")
        .ok()
        .or_else(|| {
            node.get(b"A")
                .ok()
                .and_then(|value| dict(doc, value).get(b"D").ok())
        })
        .unwrap_or_else(|| panic!("{label} lost its destination during page assembly"));
    destination_page(doc, destination)
}

fn merged(dest: &mut Fixture, source: &mut Fixture) -> Document {
    let mut editor = PdfEditor::open(&dest.bytes(), OpenOptions::default()).unwrap();
    editor.merge(&source.bytes(), &[0], 2).unwrap();
    Document::load_mem(&editor.save().unwrap()).unwrap()
}

#[test]
fn duplicate_page_rebinds_self_links_and_keeps_links_to_other_retained_pages() {
    let mut fixture = Fixture::new();
    fixture.destinations(&[("self", 0), ("other", 1)]);
    fixture.link(0, "explicit-self", "Dest", destination(fixture.pages[0]));
    fixture.link(0, "named-self", "Dest", Object::string_literal("self"));
    fixture.link(
        0,
        "explicit-other",
        "A",
        Object::Dictionary(dictionary! {
            "S" => "GoTo", "D" => destination(fixture.pages[1]),
        }),
    );
    fixture.link(
        0,
        "named-other",
        "A",
        Object::Dictionary(dictionary! {
            "S" => "GoTo", "D" => Object::string_literal("other"),
        }),
    );
    let mut editor = PdfEditor::open(&fixture.bytes(), OpenOptions::default()).unwrap();
    editor
        .apply(&[Command::SelectPages {
            pages: vec![0, 1, 0],
        }])
        .unwrap();
    let doc = Document::load_mem(&editor.save().unwrap()).unwrap();
    let pages = doc.get_pages().into_values().collect::<Vec<_>>();
    assert_eq!(pages.len(), 3);
    for label in ["explicit-self", "named-self"] {
        assert_eq!(
            link_page(&doc, pages[0], label),
            pages[0],
            "original {label}"
        );
        assert_eq!(
            link_page(&doc, pages[2], label),
            pages[2],
            "duplicate {label}"
        );
    }
    for label in ["explicit-other", "named-other"] {
        assert_eq!(
            link_page(&doc, pages[0], label),
            pages[1],
            "original {label}"
        );
        assert_eq!(
            link_page(&doc, pages[2], label),
            pages[1],
            "duplicate {label}"
        );
    }
}

#[test]
fn destination_name_collision_follows_indirect_dest_and_goto_d_values() {
    let mut dest = Fixture::new();
    let mut source = Fixture::new();
    dest.destinations(&[("landing", 0)]);
    source.destinations(&[("landing", 0)]);
    let string = source.doc.add_object(Object::string_literal("landing"));
    let name = source.doc.add_object(Object::Name(b"landing".to_vec()));
    source.link(0, "indirect-string", "Dest", Object::Reference(string));
    source.link(0, "indirect-name", "Dest", Object::Reference(name));
    let action = source
        .doc
        .add_object(dictionary! { "S" => "GoTo", "D" => string });
    source.link(0, "indirect-action", "A", Object::Reference(action));
    // The same string is private data too: rewriting a semantic slot must not
    // mutate all owners of a shared indirect string.
    source
        .doc
        .catalog_mut()
        .unwrap()
        .set("PrivateDestinationToken", string);
    let doc = merged(&mut dest, &mut source);
    let pages = doc.get_pages().into_values().collect::<Vec<_>>();
    for label in ["indirect-string", "indirect-name", "indirect-action"] {
        assert_eq!(
            link_page(&doc, pages[2], label),
            pages[2],
            "{label} changed destination document"
        );
    }
    assert_eq!(
        resolved(
            &doc,
            doc.catalog()
                .unwrap()
                .get(b"PrivateDestinationToken")
                .unwrap()
        )
        .as_str()
        .unwrap(),
        b"landing"
    );
}

#[test]
fn indirect_default_appearance_tracks_renamed_form_font_resources() {
    for field_level in [false, true] {
        let mut dest = Fixture::new();
        let mut source = Fixture::new();
        dest.form("Destination", "Helvetica", false, false);
        source.form("Imported", "Times-Roman", true, field_level);
        let doc = merged(&mut dest, &mut source);
        let form = dict(&doc, doc.catalog().unwrap().get(b"AcroForm").unwrap());
        let fields = resolved(&doc, form.get(b"Fields").unwrap())
            .as_array()
            .unwrap();
        let field = fields
            .iter()
            .map(|raw| dict(&doc, raw))
            .find(|node| resolved(&doc, node.get(b"T").unwrap()).as_str().unwrap() == b"Imported")
            .unwrap();
        let da = resolved(&doc, field.get(b"DA").unwrap()).as_str().unwrap();
        let content = lopdf::content::Content::decode(da).unwrap();
        let font_name = content
            .operations
            .iter()
            .find(|op| op.operator == "Tf")
            .unwrap()
            .operands[0]
            .as_name()
            .unwrap();
        let fonts = dict(
            &doc,
            dict(&doc, form.get(b"DR").unwrap()).get(b"Font").unwrap(),
        );
        let font = dict(&doc, fonts.get(font_name).unwrap());
        assert_eq!(
            font.get(b"BaseFont").unwrap().as_name().unwrap(),
            b"Times-Roman",
            "field-level DA: {field_level}"
        );
    }
}

#[test]
fn extraction_does_not_prune_destination_shaped_opaque_catalog_payload() {
    let mut fixture = Fixture::new();
    fixture.destinations(&[("removed", 0), ("retained", 1)]);
    let original_page = fixture.pages[0];
    let payload = fixture.doc.add_object(dictionary! {
        "Dest" => destination(original_page),
        "A" => dictionary! { "S" => "GoTo", "D" => destination(original_page) },
        "VendorPurpose" => Object::string_literal("opaque archive references"),
    });
    fixture
        .doc
        .catalog_mut()
        .unwrap()
        .set("VendorArchive", payload);
    let mut editor = PdfEditor::open(&fixture.bytes(), OpenOptions::default()).unwrap();
    editor
        .apply(&[Command::SelectPages { pages: vec![1] }])
        .unwrap();
    let doc = Document::load_mem(&editor.save().unwrap()).unwrap();
    assert_eq!(doc.get_pages().len(), 1);
    let archive = dict(&doc, doc.catalog().unwrap().get(b"VendorArchive").unwrap());
    assert_eq!(
        destination_page(&doc, archive.get(b"Dest").unwrap()),
        original_page
    );
    assert_eq!(
        destination_page(
            &doc,
            dict(&doc, archive.get(b"A").unwrap()).get(b"D").unwrap()
        ),
        original_page
    );
    assert!(doc.get_dictionary(original_page).unwrap().has_type(b"Page"));
}

#[test]
fn merging_named_destinations_does_not_rewrite_nested_private_payloads() {
    let mut dest = Fixture::new();
    let mut source = Fixture::new();
    dest.destinations(&[("landing", 0)]);
    source.destinations(&[("landing", 0)]);
    let payload = dictionary! {
        "Dest" => Object::string_literal("landing"),
        "Nested" => dictionary! { "Dest" => Object::string_literal("landing") },
        "A" => dictionary! { "S" => "GoTo", "D" => Object::string_literal("landing") },
    };
    source
        .doc
        .catalog_mut()
        .unwrap()
        .set("VendorPayload", payload.clone());
    let doc = merged(&mut dest, &mut source);
    let retained = dict(&doc, doc.catalog().unwrap().get(b"VendorPayload").unwrap());
    assert_eq!(
        retained, &payload,
        "private key names do not establish PDF action semantics"
    );
}

#[test]
fn unknown_names_category_retains_opaque_dictionary_and_payload() {
    let mut dest = Fixture::new();
    let mut source = Fixture::new();
    dest.destinations(&[("landing", 0)]);
    let payload = dictionary! {
        "VendorVersion" => 7,
        "Payload" => Object::string_literal("private index; not a PDF name tree"),
        "Records" => vec![Object::Integer(4), Object::Integer(9)],
    };
    source
        .doc
        .catalog_mut()
        .unwrap()
        .set("Names", dictionary! { "VendorIndex" => payload.clone() });
    let doc = merged(&mut dest, &mut source);
    let names = dict(&doc, doc.catalog().unwrap().get(b"Names").unwrap());
    assert_eq!(dict(&doc, names.get(b"VendorIndex").unwrap()), &payload);
}
