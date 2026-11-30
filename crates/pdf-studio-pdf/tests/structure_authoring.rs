use lopdf::{content::Content, dictionary, Dictionary, Document, Object, ObjectId, Stream};
use pdf_studio_pdf::{AccessibilityCommand as A, Command, OpenOptions, PdfEditor, StructurePatch};
use std::collections::HashSet;

fn bytes(doc: &mut Document) -> Vec<u8> {
    let mut data = vec![];
    doc.save_to(&mut data).unwrap();
    data
}
fn id(value: &str) -> ObjectId {
    let (n, g) = value.split_once(':').unwrap();
    (n.parse().unwrap(), g.parse().unwrap())
}
fn fixture(count: usize, paint: &[u8]) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let root = doc.new_object_id();
    let font=doc.add_object(dictionary!{"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"});
    let stream = doc.add_object(Stream::new(Dictionary::new(), paint.to_vec()));
    let pages=(0..count).map(|_|doc.add_object(dictionary!{"Type"=>"Page","Parent"=>root,"Contents"=>stream,"MediaBox"=>vec![0.into(),0.into(),300.into(),400.into()],"Resources"=>dictionary!{"Font"=>dictionary!{"F1"=>font}}})).collect::<Vec<_>>();
    doc.objects.insert(root,dictionary!{"Type"=>"Pages","Kids"=>pages.iter().copied().map(Object::Reference).collect::<Vec<_>>(),"Count"=>count as i64}.into());
    let private = doc.add_object(Stream::new(
        dictionary! {"Vendor"=>"Preserve"},
        b"private\0opaque\xff".to_vec(),
    ));
    let catalog =
        doc.add_object(dictionary! {"Type"=>"Catalog","Pages"=>root,"PrivateData"=>private});
    doc.trailer.set("Root", catalog);
    bytes(&mut doc)
}
const PAINT: &[u8] = b"BT /F1 12 Tf 20 320 Td (Native text) Tj ET 1 0 0 rg 30 40 100 60 re f";
fn open(data: &[u8]) -> PdfEditor {
    PdfEditor::open(data, OpenOptions::default()).unwrap()
}
fn apply(editor: &mut PdfEditor, command: A) {
    editor.apply(&[Command::Accessibility { command }]).unwrap();
}
fn tagged(count: usize) -> PdfEditor {
    let mut e = open(&fixture(count, PAINT));
    apply(
        &mut e,
        A::AutoTag {
            pages: vec![],
            language: Some("en-US".into()),
        },
    );
    e
}
fn no_errors(editor: &PdfEditor) {
    let report = editor.accessibility().unwrap();
    assert!(
        report.issues.iter().all(|issue| issue.severity != "error"),
        "{:#?}",
        report.issues
    );
}

#[test]
fn legacy_form_mcid_properties_use_the_original_page_resource_context() {
    let mut doc = Document::load_mem(&fixture(1, b"/Legacy Do")).unwrap();
    let page = *doc.get_pages().values().next().unwrap();
    let stream=doc.add_object(Stream::new(dictionary!{"Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),100.into(),100.into()]},b"/P /TextProperties BDC 0 g 10 10 20 20 re f EMC".to_vec()));
    let mut resources = doc
        .get_dictionary(page)
        .unwrap()
        .get(b"Resources")
        .unwrap()
        .as_dict()
        .unwrap()
        .clone();
    resources.set(
        "Properties",
        dictionary! {"TextProperties"=>dictionary!{"MCID"=>0}},
    );
    resources.set("XObject", dictionary! {"Legacy"=>stream});
    doc.get_dictionary_mut(page)
        .unwrap()
        .set("Resources", resources);
    let root = doc.new_object_id();
    let node=doc.add_object(dictionary!{"Type"=>"StructElem","S"=>"Figure","Alt"=>lopdf::text_string("Legacy vector drawing"),"P"=>root,"Pg"=>page,"K"=>dictionary!{"Type"=>"MCR","Pg"=>page,"Stm"=>stream,"MCID"=>0}});
    doc.objects.insert(
        root,
        dictionary! {"Type"=>"StructTreeRoot","K"=>vec![Object::Reference(node)]}.into(),
    );
    doc.catalog_mut().unwrap().set("StructTreeRoot", root);
    doc.catalog_mut()
        .unwrap()
        .set("MarkInfo", dictionary! {"Marked"=>true});
    let mut e = open(&bytes(&mut doc));
    apply(&mut e, A::RebuildParentTree);
    no_errors(&e);
    let saved = load(&e);
    assert!(saved
        .get_object(stream)
        .unwrap()
        .as_stream()
        .unwrap()
        .dict
        .has(b"StructParents"));
    assert!(!saved
        .get_object(stream)
        .unwrap()
        .as_stream()
        .unwrap()
        .dict
        .has(b"Resources"));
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

#[test]
fn explicit_native_tagging_preserves_paint_and_creates_reverse_associations() {
    let editor = tagged(2);
    no_errors(&editor);
    let report = editor.accessibility().unwrap();
    assert!(report.tagged);
    assert_eq!(report.language.as_deref(), Some("en-US"));
    assert_eq!(report.marked_content_count, 4);
    assert_eq!(
        report.nodes.iter().filter(|node| node.role == "P").count(),
        2
    );
    assert_eq!(
        report
            .issues
            .iter()
            .filter(|issue| issue.code == "alternative_text")
            .count(),
        2
    );
    let doc = load(&editor);
    let mut parent_keys = HashSet::new();
    let original = Content::decode(PAINT).unwrap();
    for (_, page) in doc.get_pages() {
        let page = doc.get_dictionary(page).unwrap();
        assert!(parent_keys.insert(page.get(b"StructParents").unwrap().as_i64().unwrap()));
        let stream = resolve(&doc, page.get(b"Contents").unwrap())
            .as_stream()
            .unwrap();
        let content = Content::decode(&stream.get_plain_content().unwrap()).unwrap();
        let paint = Content {
            operations: content
                .operations
                .into_iter()
                .filter(|op| op.operator != "BDC" && op.operator != "EMC")
                .collect::<Vec<_>>(),
        };
        assert_eq!(paint.encode().unwrap(), original.encode().unwrap());
    }
    assert_eq!(
        resolve(&doc, doc.catalog().unwrap().get(b"PrivateData").unwrap())
            .as_stream()
            .unwrap()
            .content,
        b"private\0opaque\xff"
    );
}

#[test]
fn role_alt_language_and_reading_order_edits_preserve_content_owners() {
    let mut editor = tagged(2);
    let report = editor.accessibility().unwrap();
    let sections = report
        .nodes
        .iter()
        .filter(|node| node.role == "Sect")
        .map(|node| node.id.clone())
        .collect::<Vec<_>>();
    let paragraph = report
        .nodes
        .iter()
        .find(|node| node.role == "P" && node.page == Some(0))
        .unwrap()
        .id
        .clone();
    let figure = report
        .nodes
        .iter()
        .find(|node| node.role == "Figure" && node.page == Some(0))
        .unwrap()
        .id
        .clone();
    apply(
        &mut editor,
        A::PatchNode {
            id: figure.clone(),
            patch: StructurePatch {
                alt_text: Some("Red rectangular swatch".into()),
                language: Some("en-GB".into()),
                ..Default::default()
            },
        },
    );
    apply(
        &mut editor,
        A::PatchNode {
            id: paragraph.clone(),
            patch: StructurePatch {
                role: Some("H1".into()),
                ..Default::default()
            },
        },
    );
    apply(
        &mut editor,
        A::MoveNode {
            id: paragraph.clone(),
            parent: Some(sections[1].clone()),
            index: 0,
        },
    );
    no_errors(&editor);
    let report = editor.accessibility().unwrap();
    let moved = report
        .nodes
        .iter()
        .find(|node| node.id == paragraph)
        .unwrap();
    assert_eq!(moved.page, Some(0));
    assert_eq!(moved.parent.as_deref(), Some(sections[1].as_str()));
    assert_eq!(moved.role, "H1");
    let mut order = report
        .nodes
        .iter()
        .find(|node| node.id == sections[1])
        .unwrap()
        .children
        .clone();
    order.reverse();
    apply(
        &mut editor,
        A::ReorderChildren {
            parent: Some(sections[1].clone()),
            children: order.clone(),
        },
    );
    assert_eq!(
        editor
            .accessibility()
            .unwrap()
            .nodes
            .iter()
            .find(|node| node.id == sections[1])
            .unwrap()
            .children,
        order
    );
    let saved = editor.save().unwrap();
    assert!(editor
        .apply(&[Command::Accessibility {
            command: A::MoveNode {
                id: sections[1].clone(),
                parent: Some(paragraph),
                index: 0
            }
        }])
        .is_err());
    assert_eq!(editor.save().unwrap(), saved);
    apply(&mut editor, A::DeleteNode { id: figure });
    no_errors(&editor);
    assert_eq!(editor.accessibility().unwrap().marked_content_count, 4);
}

#[test]
fn repairs_parent_tree_but_does_not_invent_missing_content() {
    let original = tagged(1);
    let mut doc = load(&original);
    let root = doc
        .catalog()
        .unwrap()
        .get(b"StructTreeRoot")
        .unwrap()
        .as_reference()
        .unwrap();
    doc.get_dictionary_mut(root)
        .unwrap()
        .set("ParentTree", dictionary! {"Nums"=>Object::Array(vec![])});
    let mut broken = open(&bytes(&mut doc));
    assert!(broken
        .accessibility()
        .unwrap()
        .issues
        .iter()
        .any(|issue| issue.code == "parent_tree_mismatch"));
    apply(&mut broken, A::RebuildParentTree);
    no_errors(&broken);
    let paragraph = broken
        .accessibility()
        .unwrap()
        .nodes
        .iter()
        .find(|node| node.role == "P")
        .unwrap()
        .id
        .clone();
    let mut doc = load(&broken);
    doc.get_dictionary_mut(id(&paragraph))
        .unwrap()
        .set("K", 99i64);
    let input = bytes(&mut doc);
    let mut missing = open(&input);
    assert!(missing
        .accessibility()
        .unwrap()
        .issues
        .iter()
        .any(|issue| issue.code == "missing_mcid"));
    assert!(missing
        .apply(&[Command::Accessibility {
            command: A::RebuildParentTree
        }])
        .is_err());
    assert_eq!(missing.save().unwrap(), input);
}

#[test]
fn auto_tag_rejects_existing_and_crossing_scopes_atomically_and_keeps_artifacts() {
    let mut editor = tagged(1);
    let saved = editor.save().unwrap();
    assert!(editor
        .apply(&[Command::Accessibility {
            command: A::AutoTag {
                pages: vec![0],
                language: None
            }
        }])
        .is_err());
    assert_eq!(editor.save().unwrap(), saved);
    let paint = b"/Span BMC BT /F1 12 Tf 20 30 Td (A) Tj EMC ET";
    let input = fixture(1, paint);
    let mut editor = open(&input);
    assert!(editor
        .apply(&[Command::Accessibility {
            command: A::AutoTag {
                pages: vec![],
                language: None
            }
        }])
        .is_err());
    assert_eq!(editor.save().unwrap(), input);
    let mut paint = b"/Artifact BMC 1 0 0 rg 10 10 20 20 re f EMC ".to_vec();
    paint.extend_from_slice(PAINT);
    let mut editor = open(&fixture(1, &paint));
    apply(
        &mut editor,
        A::AutoTag {
            pages: vec![],
            language: None,
        },
    );
    no_errors(&editor);
    assert_eq!(editor.accessibility().unwrap().marked_content_count, 2);
}

#[test]
fn page_duplicate_delete_and_extract_keep_mcid_parent_tree_consistent() {
    let mut editor = tagged(2);
    editor
        .apply(&[Command::SelectPages {
            pages: vec![1, 0, 1],
        }])
        .unwrap();
    no_errors(&editor);
    let report = editor.accessibility().unwrap();
    assert_eq!(report.marked_content_count, 6);
    let doc = load(&editor);
    let parents = doc
        .get_pages()
        .values()
        .map(|id| {
            doc.get_dictionary(*id)
                .unwrap()
                .get(b"StructParents")
                .unwrap()
                .as_i64()
                .unwrap()
        })
        .collect::<HashSet<_>>();
    assert_eq!(parents.len(), 3);
    editor
        .apply(&[Command::DeletePages { pages: vec![1] }])
        .unwrap();
    no_errors(&editor);
    assert_eq!(editor.accessibility().unwrap().marked_content_count, 4);
    editor
        .apply(&[Command::SelectPages { pages: vec![1] }])
        .unwrap();
    no_errors(&editor);
    assert_eq!(editor.accessibility().unwrap().marked_content_count, 2);
}

fn with_custom_structure(mut editor: PdfEditor, role: &str, attribute: i64) -> Vec<u8> {
    let paragraph = editor
        .accessibility()
        .unwrap()
        .nodes
        .iter()
        .find(|node| node.role == "P")
        .unwrap()
        .id
        .clone();
    apply(
        &mut editor,
        A::PatchNode {
            id: paragraph.clone(),
            patch: StructurePatch {
                title: Some(role.into()),
                ..Default::default()
            },
        },
    );
    let mut doc = load(&editor);
    let root = doc
        .catalog()
        .unwrap()
        .get(b"StructTreeRoot")
        .unwrap()
        .as_reference()
        .unwrap();
    doc.get_dictionary_mut(root).unwrap().set(
        "RoleMap",
        dictionary! {"Custom"=>Object::Name(role.as_bytes().to_vec())},
    );
    doc.get_dictionary_mut(root).unwrap().set(
        "ClassMap",
        dictionary! {"Style"=>dictionary!{"O"=>"Layout","SpaceBefore"=>attribute}},
    );
    let node = doc.get_dictionary_mut(id(&paragraph)).unwrap();
    node.set("S", "Custom");
    node.set("C", "Style");
    node.set("ID", Object::string_literal("shared-identifier"));
    bytes(&mut doc)
}

#[test]
fn tagged_merge_disambiguates_global_roles_classes_and_ids() {
    let first = with_custom_structure(tagged(1), "P", 4);
    let second = with_custom_structure(tagged(1), "Figure", 12);
    let mut destination = open(&first);
    destination.merge(&second, &[0], 1).unwrap();
    no_errors(&destination);
    let report = destination.accessibility().unwrap();
    assert_eq!(report.marked_content_count, 4);
    let original = report
        .nodes
        .iter()
        .find(|node| node.title.as_deref() == Some("P"))
        .unwrap();
    let imported = report
        .nodes
        .iter()
        .find(|node| node.title.as_deref() == Some("Figure"))
        .unwrap();
    assert_eq!(original.mapped_role, "P");
    assert_eq!(imported.mapped_role, "Figure");
    assert_ne!(original.role, imported.role);
    let doc = load(&destination);
    let a = doc.get_dictionary(id(&original.id)).unwrap();
    let b = doc.get_dictionary(id(&imported.id)).unwrap();
    assert_ne!(
        a.get(b"ID").unwrap().as_str().unwrap(),
        b.get(b"ID").unwrap().as_str().unwrap()
    );
    assert_ne!(
        a.get(b"C").unwrap().as_name().unwrap(),
        b.get(b"C").unwrap().as_name().unwrap()
    );
}

#[test]
fn failed_multi_command_tagging_does_not_publish_partial_structure() {
    let input = fixture(1, PAINT);
    let mut editor = open(&input);
    assert!(editor
        .apply(&[
            Command::Accessibility {
                command: A::AutoTag {
                    pages: vec![],
                    language: Some("en".into())
                }
            },
            Command::Accessibility {
                command: A::PatchNode {
                    id: "999999:0".into(),
                    patch: StructurePatch::default()
                }
            }
        ])
        .is_err());
    assert_eq!(editor.save().unwrap(), input);
    assert!(!editor.accessibility().unwrap().tagged);
}
