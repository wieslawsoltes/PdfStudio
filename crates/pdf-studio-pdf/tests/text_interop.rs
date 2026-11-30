use lopdf::{dictionary, Dictionary, Document, Object, Stream};
use pdf_studio_pdf::*;
const CFF: &[u8] = include_bytes!("fixtures/fonts/fixture-cff.otf");
const CID: &[u8] = include_bytes!("fixtures/fonts/fixture-cid.otf");
const WOFF: &[u8] = include_bytes!("fixtures/fonts/fixture-cff.woff");
const WOFF2: &[u8] = include_bytes!("fixtures/fonts/fixture-cff.woff2");
const TTC: &[u8] = include_bytes!("fixtures/fonts/fixture-cff.ttc");
fn fixture(content: &[u8]) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let font = doc.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"});
    let mut kids = vec![];
    for _ in 0..2 {
        let stream = doc.add_object(Stream::new(Dictionary::new(), content.to_vec()));
        kids.push(Object::Reference(doc.add_object(dictionary! {"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),600.into(),800.into()],"Resources"=>dictionary!{"Font"=>dictionary!{"F1"=>font}},"Contents"=>stream})));
    }
    doc.objects.insert(
        pages,
        dictionary! {"Type"=>"Pages","Count"=>2,"Kids"=>kids}.into(),
    );
    let root = doc.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
    doc.trailer.set("Root", root);
    let mut bytes = vec![];
    doc.save_to(&mut bytes).unwrap();
    bytes
}
fn editor() -> PdfEditor {
    PdfEditor::open(&fixture(b""), OpenOptions::default()).unwrap()
}
fn frame(text: &str) -> TextFrame {
    serde_json::from_value(serde_json::json!({"rect":[20,20,560,760],"runs":[{"text":text,"font":"registered:fixture","size":24}]})).unwrap()
}
fn story(text: &str) -> TextStory {
    serde_json::from_value(
        serde_json::json!({"id":"article-1","runs":[{"text":text,"size":12}],"frames":[
        {"page":0,"rect":[20,20,220,48]}, {"page":1,"rect":[20,20,220,48]}]}),
    )
    .unwrap()
}
fn artifact(name: &str, bytes: &[u8]) {
    if let Some(directory) = std::env::var_os("PDF_STUDIO_TEXT_ARTIFACT_DIR") {
        let directory = std::path::PathBuf::from(directory);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join(name), bytes).unwrap();
    }
}
#[test]
fn cff_collections_and_web_wrappers_select_real_faces_and_reopen() {
    let info = inspect_font_container(TTC).unwrap();
    assert_eq!(info.faces.len(), 2);
    assert_ne!(info.faces[0].name, info.faces[1].name);
    let selected = extract_font_face(TTC, 1).unwrap();
    let selected_info = inspect_font_container(&selected).unwrap();
    assert_eq!(selected_info.faces.len(), 1);
    assert_eq!(selected_info.faces[0].name, info.faces[1].name);
    assert!(extract_font_face(TTC, 99).is_err());
    for (name, bytes) in [
        ("cff", CFF),
        ("cid", CID),
        ("woff", WOFF),
        ("woff2", WOFF2),
        ("ttc", TTC),
    ] {
        let mut editor = editor();
        editor
            .register_font_face("fixture", bytes, if name == "ttc" { 1 } else { 0 })
            .unwrap();
        let layout = editor.layout_text_frame(&frame("ABC ABC")).unwrap();
        assert!(layout.glyphs.iter().all(|glyph| glyph.glyph_id != 0));
        editor
            .apply(&[Command::AddTextFrame {
                page: 0,
                frame: frame("ABC ABC"),
            }])
            .unwrap();
        let bytes = editor.save().unwrap();
        artifact(&format!("interop-{name}.pdf"), &bytes);
        let document = Document::load_mem(&bytes).unwrap();
        let descendant = document
            .objects
            .values()
            .filter_map(|value| value.as_dict().ok())
            .find(|d| d.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"CIDFontType0"))
            .unwrap();
        assert!(!descendant.has(b"CIDToGIDMap"));
        let reopened = PdfEditor::open(&bytes, OpenOptions::default()).unwrap();
        let object = reopened
            .objects(0)
            .unwrap()
            .into_iter()
            .find(|o| o.kind == "text")
            .unwrap();
        assert_eq!(object.text.as_deref(), Some("ABC ABC"));
        assert!(object.capabilities.reflow_text);
        let mut edited = object.text_frame.unwrap();
        edited.runs[0].text = "CAB".into();
        assert_eq!(reopened.layout_text_frame(&edited).unwrap().glyphs.len(), 3);
    }
}
#[test]
fn cid_keyed_cff_encoding_uses_charset_cids_instead_of_glyph_indices() {
    let mut editor = editor();
    editor.register_font("fixture", CID).unwrap();
    editor
        .apply(&[Command::AddTextFrame {
            page: 0,
            frame: frame("AB"),
        }])
        .unwrap();
    let document = Document::load_mem(&editor.save().unwrap()).unwrap();
    let parent = document
        .objects
        .values()
        .filter_map(|value| value.as_dict().ok())
        .find(|d| d.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Type0"))
        .unwrap();
    let encoding = document
        .get_object(parent.get(b"Encoding").unwrap().as_reference().unwrap())
        .unwrap()
        .as_stream()
        .unwrap()
        .get_plain_content()
        .unwrap();
    let cmap = PdfCMap::parse(&encoding, 1 << 20).unwrap();
    let codes = cmap.decode_codes(&[0, 1, 0, 2]).unwrap();
    assert_eq!(cmap.cid(&codes[0]), Some(10));
    assert_eq!(cmap.cid(&codes[1]), Some(99));
}
#[test]
fn malformed_font_wrappers_and_missing_glyphs_fail_without_registry_changes() {
    let mut editor = editor();
    editor.register_font("fixture", CFF).unwrap();
    let count = editor.fonts().unwrap().len();
    assert!(editor.register_font_face("bad", TTC, 99).is_err());
    let mut malformed = WOFF.to_vec();
    malformed[16..20].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(editor.register_font("bad", &malformed).is_err());
    let mut malformed = WOFF2.to_vec();
    malformed[16..20].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(editor.register_font("bad", &malformed).is_err());
    assert_eq!(editor.fonts().unwrap().len(), count);
    let before = editor.save().unwrap();
    let error = editor
        .apply(&[Command::AddTextFrame {
            page: 0,
            frame: frame("Z"),
        }])
        .unwrap_err()
        .to_string();
    assert!(error.contains("no glyph"));
    assert_eq!(editor.save().unwrap(), before);
}
#[test]
fn mixed_vertical_orients_latin_and_upright_ideographs_with_real_pdf_matrices() {
    let mut editor = editor();
    editor.register_font("fixture", CFF).unwrap();
    let mut frame = frame("AB一C(");
    frame.writing_mode = WritingMode::VerticalRl;
    frame.text_orientation = TextOrientation::Mixed;
    let layout = editor.layout_text_frame(&frame).unwrap();
    assert_eq!(
        layout
            .glyphs
            .iter()
            .find(|g| g.text == "A")
            .unwrap()
            .rotation_degrees,
        90
    );
    assert_eq!(
        layout
            .glyphs
            .iter()
            .find(|g| g.text == "一")
            .unwrap()
            .rotation_degrees,
        0
    );
    editor
        .apply(&[Command::AddTextFrame { page: 0, frame }])
        .unwrap();
    artifact("interop-mixed-vertical.pdf", &editor.save().unwrap());
    let reopened = PdfEditor::open(&editor.save().unwrap(), OpenOptions::default()).unwrap();
    assert_eq!(
        reopened.objects(0).unwrap()[0].text.as_deref(),
        Some("AB一C(")
    );
}
#[test]
fn linked_story_consumes_whitespace_and_paragraphs_once_and_survives_reopen() {
    let mut editor = editor();
    let story = story("First line\nSecond line\nThird line\nFourth line");
    let plan = editor.layout_text_story(&story).unwrap();
    assert!(plan.complete);
    assert_eq!(plan.frames[0].source_end, 23);
    assert_eq!(plan.frames[1].source_start, plan.frames[0].source_end);
    let collected = plan
        .frames
        .iter()
        .flat_map(|frame| frame.frame.runs.iter().map(|run| run.text.as_str()))
        .collect::<String>();
    assert_eq!(collected, story.runs[0].text);
    editor.apply(&[Command::ApplyTextStory { story }]).unwrap();
    let bytes = editor.save().unwrap();
    artifact("interop-linked-story.pdf", &bytes);
    let reopened = PdfEditor::open(&bytes, OpenOptions::default()).unwrap();
    let stored = reopened.stories().unwrap();
    assert_eq!(stored.len(), 1);
    assert!(stored[0].missing_frames.is_empty());
    assert!(stored[0].ambiguous_frames.is_empty());
    assert!(
        reopened
            .layout_text_story(&stored[0].story)
            .unwrap()
            .complete
    );
    assert_eq!(
        stored[0].story.frames[0]
            .target
            .as_ref()
            .unwrap()
            .fingerprint,
        reopened.objects(0).unwrap()[0].fingerprint
    );
}
#[test]
fn overset_is_preserved_and_overflow_errors_are_atomic() {
    let mut editor = editor();
    let mut story = story("One\nTwo\nThree\nFour\nFive");
    let before = editor.save().unwrap();
    let plan = editor.layout_text_story(&story).unwrap();
    assert!(!plan.complete);
    assert_eq!(plan.overset_text, "Five");
    assert!(editor
        .apply(&[Command::ApplyTextStory {
            story: story.clone()
        }])
        .is_err());
    assert_eq!(editor.save().unwrap(), before);
    story.overflow = StoryOverflow::KeepOverset;
    editor.apply(&[Command::ApplyTextStory { story }]).unwrap();
    let reopened = PdfEditor::open(&editor.save().unwrap(), OpenOptions::default()).unwrap();
    let stored = reopened.stories().unwrap();
    assert_eq!(
        reopened
            .layout_text_story(&stored[0].story)
            .unwrap()
            .overset_text,
        "Five"
    );
}
#[test]
fn story_reflows_multiple_occurrences_on_one_page_without_stale_internal_targets() {
    let source =
        fixture(b"BT /F1 12 Tf 20 700 Td (Old one) Tj ET BT /F1 12 Tf 20 600 Td (Old two) Tj ET");
    let mut editor = PdfEditor::open(&source, OpenOptions::default()).unwrap();
    let objects = editor.objects(0).unwrap();
    let mut story = story("One\nTwo\nThree\nFour");
    for (index, frame) in story.frames.iter_mut().enumerate() {
        frame.page = 0;
        frame.rect[1] += index as f32 * 100.;
        frame.rect[3] += index as f32 * 100.;
        frame.target = Some(ObjectTarget {
            id: objects[index].id.clone(),
            fingerprint: objects[index].fingerprint.clone(),
        });
    }
    editor.apply(&[Command::ApplyTextStory { story }]).unwrap();
    let stored = editor.stories().unwrap();
    assert!(stored[0].missing_frames.is_empty());
    let mut again = stored[0].story.clone();
    again.runs[0].text = "Five\nSix\nSeven\nEight".into();
    editor
        .apply(&[Command::ApplyTextStory { story: again }])
        .unwrap();
    assert!(editor.stories().unwrap()[0].missing_frames.is_empty());
    assert_eq!(
        editor
            .objects(0)
            .unwrap()
            .iter()
            .filter(|o| o.kind == "text")
            .count(),
        2
    );
}
#[test]
fn filtered_inline_images_preserve_encoded_samples_and_transform_when_promoted() {
    use std::io::Write;
    let pixels = b"a EI z";
    let mut encoder = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::default());
    encoder.write_all(pixels).unwrap();
    let compressed = encoder.finish().unwrap();
    let cases: Vec<(&str, Vec<u8>, &[u8])> = vec![
        ("AHx", b"61204549207a>".to_vec(), pixels),
        ("Fl", compressed, pixels),
        ("RL", [vec![5], pixels.to_vec(), vec![128]].concat(), pixels),
    ];
    for (filter, data, _) in cases {
        let mut content =
            format!("q 40 0 0 30 20 50 cm BI /W 2 /H 1 /BPC 8 /CS /RGB /F /{filter} ID ")
                .into_bytes();
        content.extend(&data);
        content.extend(b"\nEI Q 300 300 20 20 re f");
        let bytes = fixture(&content);
        let mut editor = PdfEditor::open(&bytes, OpenOptions::default()).unwrap();
        let original = editor.objects(0).unwrap();
        assert_eq!(original.len(), 2);
        assert!(original[0].capabilities.promote_inline_image);
        editor
            .apply(&[Command::EditObjects {
                page: 0,
                targets: vec![ObjectTarget {
                    id: original[0].id.clone(),
                    fingerprint: original[0].fingerprint.clone(),
                }],
                edit: ObjectEdit::PromoteInlineImage,
            }])
            .unwrap();
        let after = editor.objects(0).unwrap();
        assert_eq!(after[0].bounds, original[0].bounds);
        assert_eq!(after[1].bounds, original[1].bounds);
        let document = Document::load_mem(&editor.save().unwrap()).unwrap();
        let image = document
            .objects
            .values()
            .filter_map(|o| o.as_stream().ok())
            .find(|s| s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image"))
            .unwrap();
        assert_eq!(image.content, data);
        assert_eq!(
            image.dict.get(b"ColorSpace").unwrap().as_name().unwrap(),
            b"DeviceRGB"
        );
        artifact(
            &format!("interop-inline-{filter}.pdf"),
            &editor.save().unwrap(),
        );
    }
}

#[test]
fn story_relocation_and_shorter_chains_remove_retired_paint_atomically() {
    let mut editor = editor();
    let mut draft = story("One\nTwo\nThree\nFour");
    let matrix = [1., 0.2, 0.1, 1., 30., 40.];
    draft.frames[0].matrix = Some(matrix);
    editor
        .apply(&[Command::ApplyTextStory { story: draft }])
        .unwrap();
    let mut relocated = editor.stories().unwrap()[0].story.clone();
    relocated.runs[0].text = "Updated one\nUpdated two".into();
    relocated.frames.truncate(1);
    relocated.frames[0].target_page = Some(0);
    relocated.frames[0].page = 1;
    editor
        .apply(&[Command::ApplyTextStory { story: relocated }])
        .unwrap();
    assert!(editor.objects(0).unwrap().is_empty());
    let objects = editor.objects(1).unwrap();
    assert_eq!(objects.len(), 1);
    assert_eq!(objects[0].text.as_deref(), Some("Updated one\nUpdated two"));
    let actual = objects[0].text_frame_matrix.unwrap();
    for (a, b) in actual.into_iter().zip(matrix) {
        assert!((a - b).abs() < 0.0001);
    }
    let stored = editor.stories().unwrap();
    assert!(stored[0].missing_frames.is_empty());
    assert_eq!(stored[0].story.frames[0].page, 1);
    let mut stale = stored[0].story.clone();
    stale.frames[0].target.as_mut().unwrap().fingerprint = "stale".into();
    let before = editor.save().unwrap();
    assert!(editor
        .apply(&[Command::ApplyTextStory { story: stale }])
        .is_err());
    assert_eq!(before, editor.save().unwrap());
}
#[test]
fn story_frames_can_exchange_pages_without_losing_occurrence_identity() {
    let mut editor = editor();
    editor
        .apply(&[Command::ApplyTextStory {
            story: story("One\nTwo\nThree\nFour"),
        }])
        .unwrap();
    let mut swapped = editor.stories().unwrap()[0].story.clone();
    for frame in &mut swapped.frames {
        frame.target_page = Some(frame.page);
        frame.page = 1 - frame.page;
    }
    editor
        .apply(&[Command::ApplyTextStory { story: swapped }])
        .unwrap();
    assert_eq!(
        editor.objects(1).unwrap()[0].text.as_deref(),
        Some("One\nTwo\n")
    );
    assert_eq!(
        editor.objects(0).unwrap()[0].text.as_deref(),
        Some("Three\nFour")
    );
    assert!(editor.stories().unwrap()[0].missing_frames.is_empty());
}
#[test]
fn an_overset_only_font_remains_embedded_and_reusable_after_pruning() {
    let mut editor = editor();
    editor.register_font("fixture", CFF).unwrap();
    let mut draft = story("ABC");
    draft.runs[0].font = Some("registered:fixture".into());
    draft.frames.truncate(1);
    draft.frames[0].rect = [20., 20., 200., 21.];
    draft.overflow = StoryOverflow::KeepOverset;
    assert_eq!(
        editor.layout_text_story(&draft).unwrap().overset_text,
        "ABC"
    );
    editor
        .apply(&[Command::ApplyTextStory { story: draft }])
        .unwrap();
    let bytes = editor.save().unwrap();
    let reopened = PdfEditor::open(&bytes, OpenOptions::default()).unwrap();
    let mut saved = reopened.stories().unwrap()[0].story.clone();
    assert!(saved.runs[0]
        .font
        .as_ref()
        .unwrap()
        .starts_with("embedded:"));
    saved.frames[0].rect = [20., 20., 200., 60.];
    assert!(reopened.layout_text_story(&saved).unwrap().complete);
}
#[test]
fn geometric_text_candidates_preserve_exact_sources_and_report_inference_limits() {
    let content=b"BT /F1 12 Tf 20 730 Td (Paragraph one) Tj ET BT /F1 12 Tf 20 714 Td (Paragraph two) Tj ET BT /F1 12 Tf 20 650 Td (Item) Tj ET BT /F1 12 Tf 200 650 Td (Value) Tj ET BT /F1 12 Tf 20 630 Td (A) Tj ET BT /F1 12 Tf 200 630 Td (B) Tj ET BT /F1 12 Tf 0 1 -1 0 400 400 Tm (Rotated) Tj ET";
    let editor = PdfEditor::open(&fixture(content), OpenOptions::default()).unwrap();
    let before = editor.save().unwrap();
    let analysis = editor.analyze_text(0).unwrap();
    assert_eq!(analysis.sources.len(), 7);
    assert_eq!(analysis.tables.len(), 1);
    assert_eq!(
        (analysis.tables[0].rows, analysis.tables[0].columns),
        (2, 2)
    );
    let paragraph = analysis
        .paragraphs
        .iter()
        .find(|p| p.text.contains("Paragraph one"))
        .unwrap();
    assert_eq!(paragraph.text, "Paragraph one\nParagraph two");
    assert!(!paragraph.provenance.limitations.is_empty());
    assert!(analysis.tables[0].provenance.heuristic_score < 1.);
    assert!(analysis
        .warnings
        .iter()
        .any(|warning| warning.contains("rotated/skewed")));
    for source in &analysis.sources {
        let object = editor
            .objects(0)
            .unwrap()
            .into_iter()
            .find(|object| object.id == source.target.id)
            .unwrap();
        assert_eq!(object.fingerprint, source.target.fingerprint);
    }
    assert_eq!(before, editor.save().unwrap());
}

#[test]
fn font_inspection_reports_embedding_restrictions_before_extraction() {
    let mut bytes = CFF.to_vec();
    let count = u16::from_be_bytes(bytes[4..6].try_into().unwrap()) as usize;
    let offset = (0..count)
        .find_map(|index| {
            let at = 12 + index * 16;
            (&bytes[at..at + 4] == b"OS/2")
                .then(|| u32::from_be_bytes(bytes[at + 8..at + 12].try_into().unwrap()) as usize)
        })
        .unwrap();
    bytes[offset + 8..offset + 10].copy_from_slice(&2u16.to_be_bytes());
    let info = inspect_font_container(&bytes).unwrap();
    assert!(!info.faces[0].embeddable);
    assert!(info.faces[0]
        .reason
        .as_deref()
        .unwrap()
        .contains("embedding flags"));
    assert!(extract_font_face(&bytes, 0)
        .unwrap_err()
        .to_string()
        .contains("embedding flags"));
}

#[test]
fn clipping_provenance_excludes_hidden_logical_text_from_structure_candidates() {
    let content=b"q 20 690 24 30 re W n BT /F1 12 Tf 20 700 Td (Visible and hidden) Tj ET Q q 0 0 m 600 0 l 0 800 l h W n BT /F1 12 Tf 20 650 Td (Uncertain triangle clip) Tj ET Q q 0 0 600 800 re W n BT /F1 12 Tf 20 600 Td (Fully inside rectangle) Tj ET Q";
    let source_editor = PdfEditor::open(&fixture(content), OpenOptions::default()).unwrap();
    let objects = source_editor.objects(0).unwrap();
    assert_eq!(objects.len(), 3);
    assert!(objects[0].clipped);
    assert!(objects[1].clipped);
    assert!(!objects[2].clipped);
    let analysis = source_editor.analyze_text(0).unwrap();
    assert_eq!(
        analysis
            .sources
            .iter()
            .filter(|source| source.clipped)
            .count(),
        2
    );
    assert_eq!(analysis.paragraphs.len(), 1);
    assert_eq!(analysis.paragraphs[0].text, "Fully inside rectangle");
    let mut editor = editor();
    editor.register_font("fixture", CFF).unwrap();
    let mut clipped = frame("A\nB\nC");
    clipped.rect = [20., 20., 200., 40.];
    clipped.overflow = TextOverflow::Clip;
    editor
        .apply(&[Command::AddTextFrame {
            page: 0,
            frame: clipped,
        }])
        .unwrap();
    assert!(editor.objects(0).unwrap()[0].clipped);
}
