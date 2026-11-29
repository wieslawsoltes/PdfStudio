use lopdf::{dictionary, Document, Object, ObjectId};
use pdf_studio_pdf::{Bookmark, Command, OpenOptions, PdfEditor};

fn fixture() -> Document {
    let mut doc = Document::with_version("1.7");
    let root = doc.new_object_id();
    let pages = (0..2)
        .map(|_| doc.add_object(dictionary! {"Type"=>"Page", "Parent"=>root}))
        .map(Object::Reference)
        .collect::<Vec<_>>();
    doc.objects.insert(
        root,
        dictionary! {
            "Type"=>"Pages", "Kids"=>pages, "Count"=>2,
            "MediaBox"=>vec![0.into(),0.into(),612.into(),792.into()],
        }
        .into(),
    );
    let catalog = doc.add_object(dictionary! {"Type"=>"Catalog", "Pages"=>root});
    doc.trailer.set("Root", catalog);
    doc
}

fn bytes(doc: &mut Document) -> Vec<u8> {
    let mut data = vec![];
    doc.save_to(&mut data).unwrap();
    data
}

fn bookmark(title: &str, page: usize) -> Bookmark {
    Bookmark {
        title: title.into(),
        page,
        open: true,
        children: vec![],
    }
}

fn root(doc: &Document) -> ObjectId {
    doc.catalog()
        .unwrap()
        .get(b"Outlines")
        .unwrap()
        .as_reference()
        .unwrap()
}

#[test]
fn append_creates_an_outline_and_counts_visible_descendants() {
    let mut editor = PdfEditor::open(&bytes(&mut fixture()), OpenOptions::default()).unwrap();
    // Exercise the serialized contract used by the browser and native hosts.
    editor.apply_json(r#"[{"type":"add_bookmark","bookmark":{"title":"Chapter α","page":0,"open":false,"children":[{"title":"Hidden section","page":1,"open":true,"children":[]}]}}]"#).unwrap();
    let mut next = bookmark("Chapter β", 1);
    next.children.push(bookmark("Visible section", 1));
    let result = editor
        .apply(&[Command::AddBookmark { bookmark: next }])
        .unwrap();
    let saved = Document::load_mem(&editor.save().unwrap()).unwrap();
    let outline = saved.get_dictionary(root(&saved)).unwrap();
    assert_eq!(outline.get(b"Count").unwrap().as_i64().unwrap(), 3);
    let first = outline.get(b"First").unwrap().as_reference().unwrap();
    let last = outline.get(b"Last").unwrap().as_reference().unwrap();
    assert_eq!(Some(last.into()), result[0].object_id);
    assert_eq!(
        saved
            .get_dictionary(first)
            .unwrap()
            .get(b"Count")
            .unwrap()
            .as_i64()
            .unwrap(),
        -1
    );
    assert_eq!(
        saved
            .get_dictionary(last)
            .unwrap()
            .get(b"Prev")
            .unwrap()
            .as_reference()
            .unwrap(),
        first
    );
    let info = PdfEditor::open(&editor.save().unwrap(), OpenOptions::default())
        .unwrap()
        .inspect()
        .unwrap();
    assert_eq!(info.bookmarks.len(), 2);
    assert_eq!(info.bookmarks[0].title, "Chapter α");
    assert_eq!(info.bookmarks[1].children[0].page, Some(1));
}

#[test]
fn append_preserves_original_destinations_styles_actions_and_extension_keys() {
    let mut doc = fixture();
    let page = doc.get_pages()[&1];
    let outline = doc.new_object_id();
    let first = doc.new_object_id();
    let child = doc.new_object_id();
    let tail = doc.new_object_id();
    doc.objects.insert(first, dictionary! {
        "Title"=>Object::string_literal("Original view"), "Parent"=>outline,
        "Next"=>tail, "First"=>child,"Last"=>child,"Count"=>-1,
        "Dest"=>vec![page.into(),Object::Name(b"XYZ".to_vec()),40.into(),700.into(),Object::Null],
        "C"=>vec![0.2f32.into(),0.4f32.into(),0.6f32.into()],"F"=>3,
        "PrivateStyle"=>dictionary!{"Keep"=>Object::string_literal("untouched")},
    }.into());
    doc.objects.insert(
        child,
        dictionary! {
            "Title"=>Object::string_literal("Named destination"), "Parent"=>first,
            "Dest"=>Object::string_literal("chapter-one"),
        }
        .into(),
    );
    doc.objects.insert(tail, dictionary! {
        "Title"=>Object::string_literal("Remote file"), "Parent"=>outline, "Prev"=>first,
        "A"=>dictionary!{"S"=>"GoToR","F"=>Object::string_literal("other.pdf"),"D"=>Object::string_literal("external")},
    }.into());
    doc.objects.insert(
        outline,
        dictionary! {
            "Type"=>"Outlines","First"=>first,"Last"=>tail,"Count"=>2,
            "VendorOutlineData"=>Object::string_literal("retain root extension"),
        }
        .into(),
    );
    doc.catalog_mut().unwrap().set("Outlines", outline);
    let original_first = doc.get_object(first).unwrap().clone();
    let original_child = doc.get_object(child).unwrap().clone();
    let original_tail = doc.get_dictionary(tail).unwrap().clone();
    let mut editor = PdfEditor::open(&bytes(&mut doc), OpenOptions::default()).unwrap();
    editor
        .apply(&[Command::AddBookmark {
            bookmark: bookmark("Appended", 1),
        }])
        .unwrap();
    let saved = Document::load_mem(&editor.save().unwrap()).unwrap();
    assert_eq!(root(&saved), outline);
    assert_eq!(saved.get_object(first).unwrap(), &original_first);
    assert_eq!(saved.get_object(child).unwrap(), &original_child);
    let mut changed_tail = saved.get_dictionary(tail).unwrap().clone();
    changed_tail.remove(b"Next");
    assert_eq!(changed_tail, original_tail);
    let root = saved.get_dictionary(outline).unwrap();
    assert_eq!(root.get(b"Count").unwrap().as_i64().unwrap(), 3);
    assert_eq!(
        root.get(b"VendorOutlineData").unwrap().as_str().unwrap(),
        b"retain root extension"
    );
    editor
        .apply(&[Command::ReorderPages { order: vec![1, 0] }])
        .unwrap();
    let info = editor.inspect().unwrap();
    assert_eq!(info.bookmarks[0].page, Some(1));
    assert_eq!(info.bookmarks[0].children[0].page, None);
    assert_eq!(info.bookmarks[1].page, None);
    assert_eq!(info.bookmarks[2].page, Some(0));
}

#[test]
fn append_rejects_broken_links_and_rolls_back_the_whole_batch() {
    for broken in ["parent", "prev", "last", "cycle", "shared"] {
        let mut doc = fixture();
        let outline = doc.new_object_id();
        let first = doc.new_object_id();
        let last = doc.new_object_id();
        doc.objects.insert(
            first,
            dictionary! {
                "Title"=>Object::string_literal("First"),"Parent"=>outline,"Next"=>last,
            }
            .into(),
        );
        doc.objects.insert(
            last,
            dictionary! {
                "Title"=>Object::string_literal("Last"),"Parent"=>outline,"Prev"=>first,
            }
            .into(),
        );
        doc.objects.insert(
            outline,
            dictionary! {"Type"=>"Outlines","First"=>first,"Last"=>last,"Count"=>2}.into(),
        );
        match broken {
            "parent" => doc.get_dictionary_mut(last).unwrap().set("Parent", first),
            "prev" => doc.get_dictionary_mut(last).unwrap().set("Prev", last),
            "last" => doc.get_dictionary_mut(outline).unwrap().set("Last", first),
            "cycle" => doc.get_dictionary_mut(last).unwrap().set("Next", first),
            "shared" => {
                let node = doc.get_dictionary_mut(first).unwrap();
                node.set("First", last);
                node.set("Last", last);
                node.set("Count", 1);
            }
            _ => unreachable!(),
        }
        doc.catalog_mut().unwrap().set("Outlines", outline);
        let original = bytes(&mut doc);
        let mut editor = PdfEditor::open(&original, OpenOptions::default()).unwrap();
        assert!(
            editor
                .apply(&[
                    Command::SetRotation {
                        page: 0,
                        degrees: 90
                    },
                    Command::AddBookmark {
                        bookmark: bookmark("Do not commit", 0)
                    },
                ])
                .is_err(),
            "{broken}"
        );
        assert_eq!(editor.save().unwrap(), original, "{broken}");
    }
}

#[test]
fn append_invalid_new_destination_preserves_original_bytes() {
    let original = bytes(&mut fixture());
    let mut editor = PdfEditor::open(&original, OpenOptions::default()).unwrap();
    assert!(editor
        .apply(&[Command::AddBookmark {
            bookmark: bookmark("Missing page", 5)
        }])
        .is_err());
    assert_eq!(editor.save().unwrap(), original);
}
