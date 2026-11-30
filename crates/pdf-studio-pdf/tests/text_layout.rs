use lopdf::{dictionary, Dictionary, Document, Object, Stream};
use pdf_studio_pdf::*;
const FONT: &[u8] = include_bytes!("../../pdf-studio-document/assets/DejaVuSans.ttf");

fn blank() -> PdfEditor {
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let content = doc.add_object(Stream::new(Dictionary::new(), vec![]));
    let page=doc.add_object(dictionary!{"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),600.into(),800.into()],"Resources"=>Dictionary::new(),"Contents"=>content});
    doc.objects.insert(
        pages,
        dictionary! {"Type"=>"Pages","Kids"=>vec![Object::Reference(page)],"Count"=>1}.into(),
    );
    let catalog = doc.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
    doc.trailer.set("Root", catalog);
    let mut bytes = vec![];
    doc.save_to(&mut bytes).unwrap();
    PdfEditor::open(&bytes, OpenOptions::default()).unwrap()
}
fn frame(text: &str) -> TextFrame {
    TextFrame {
        rect: [50., 100., 550., 750.],
        runs: vec![RichTextRun {
            text: text.into(),
            size: 24.,
            ..Default::default()
        }],
        alignment: TextAlignment::Start,
        direction: TextDirection::Auto,
        writing_mode: WritingMode::Horizontal,
        text_orientation: Default::default(),
        story_link: None,
        line_spacing: 1.2,
        paragraph_spacing: 0.,
        overflow: TextOverflow::Error,
    }
}
fn unicode_editor() -> PdfEditor {
    let mut editor = blank();
    editor.set_default_font(FONT).unwrap();
    editor
}
fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 0.02, "{a} != {b}");
}
fn artifact(name: &str, bytes: &[u8]) {
    if let Some(directory) = std::env::var_os("PDF_STUDIO_TEXT_ARTIFACT_DIR") {
        let directory = std::path::PathBuf::from(directory);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join(name), bytes).unwrap();
    }
}

#[test]
fn arabic_and_latin_ligatures_are_shaped_to_real_glyphs_and_logical_clusters() {
    let editor = unicode_editor();
    let input = frame("office سلام");
    let result = editor.layout_text_frame(&input).unwrap();
    assert!(!result.overflow);
    assert!(result.glyphs.len() < input.runs[0].text.chars().count());
    assert!(result.glyphs.iter().any(|glyph| glyph.text == "ffi"));
    assert!(result.glyphs.iter().any(|glyph| glyph.text == "لا"));
    assert!(result.glyphs.iter().all(|glyph| glyph.glyph_id != 0));
    for glyph in &result.glyphs {
        assert!(input.runs[0].text.is_char_boundary(glyph.cluster_start));
        assert!(input.runs[0].text.is_char_boundary(glyph.cluster_end));
    }
}

#[test]
fn bidi_reorders_visual_runs_without_reversing_latin_or_losing_logical_offsets() {
    let result = unicode_editor()
        .layout_text_frame(&frame("abc אבג xyz"))
        .unwrap();
    assert_eq!(
        result
            .glyphs
            .iter()
            .map(|glyph| glyph.text.as_str())
            .collect::<String>(),
        "abc גבא xyz"
    );
    assert!(result
        .glyphs
        .windows(2)
        .all(|pair| pair[0].position[0] <= pair[1].position[0]));
    let hebrew = result
        .glyphs
        .iter()
        .filter(|glyph| {
            glyph
                .text
                .chars()
                .any(|ch| ('\u{590}'..='\u{5ff}').contains(&ch))
        })
        .collect::<Vec<_>>();
    assert!(hebrew
        .windows(2)
        .all(|pair| pair[0].cluster_start > pair[1].cluster_start));
}

#[test]
fn combining_sequences_and_multilingual_runs_keep_their_original_unicode() {
    let editor = unicode_editor();
    let result = editor
        .layout_text_frame(&frame("e\u{301} Zażółć Ελληνικά Кириллица"))
        .unwrap();
    assert!(result
        .glyphs
        .iter()
        .any(|glyph| glyph.text == "e\u{301}" && glyph.cluster_end - glyph.cluster_start == 3));
    let mut clusters = result
        .glyphs
        .iter()
        .filter(|glyph| !glyph.text.is_empty())
        .map(|glyph| (glyph.cluster_start, glyph.text.clone()))
        .collect::<Vec<_>>();
    clusters.sort_by_key(|(start, _)| *start);
    assert_eq!(
        clusters
            .into_iter()
            .map(|(_, text)| text)
            .collect::<String>(),
        "e\u{301} Zażółć Ελληνικά Кириллица"
    );
}

#[test]
fn wrapping_crosses_style_boundaries_and_retains_each_glyph_style() {
    let mut input = frame("First styled words ");
    input.rect[2] = 210.;
    input.runs[0].color = [0.8, 0.1, 0.1];
    input.runs.push(RichTextRun {
        text: "continue in blue with wrapping and spacing".into(),
        size: 16.,
        color: [0.1, 0.2, 0.9],
        underline: true,
        ..Default::default()
    });
    let result = unicode_editor().layout_text_frame(&input).unwrap();
    assert!(result.lines.len() >= 4);
    assert!(!result.overflow);
    assert!(result.lines.iter().all(|line| line.advance <= 160.01));
    for glyph in &result.glyphs {
        assert_eq!(glyph.color, input.runs[glyph.run_index].color);
        assert_eq!(glyph.size, input.runs[glyph.run_index].size);
    }
    assert!(result.glyphs.iter().any(|glyph| glyph.run_index == 0));
    assert!(result.glyphs.iter().any(|glyph| glyph.run_index == 1));
}

#[test]
fn emergency_wrapping_never_splits_a_combining_grapheme() {
    let mut input = frame("a\u{301}b\u{301}c\u{301}d\u{301}e\u{301}");
    input.rect[2] = 78.;
    let result = unicode_editor().layout_text_frame(&input).unwrap();
    assert!(result.lines.len() > 1);
    for line in &result.lines {
        assert!(!input.runs[0].text[line.start..line.end].starts_with('\u{301}'));
    }
}

#[test]
fn alignment_justification_leading_and_paragraph_spacing_have_measured_effects() {
    let editor = unicode_editor();
    let mut left = frame("Short text");
    left.alignment = TextAlignment::Left;
    let baseline = editor.layout_text_frame(&left).unwrap();
    let width = baseline.lines[0].advance;
    let mut right = left.clone();
    right.alignment = TextAlignment::Right;
    let right = editor.layout_text_frame(&right).unwrap();
    near(right.lines[0].bounds[2], 550.);
    let mut center = left.clone();
    center.alignment = TextAlignment::Center;
    let center = editor.layout_text_frame(&center).unwrap();
    near(center.lines[0].bounds[0], 50. + (500. - width) / 2.);
    let mut paragraphs = frame("One\nTwo");
    paragraphs.paragraph_spacing = 10.;
    paragraphs.line_spacing = 1.5;
    let paragraphs = editor.layout_text_frame(&paragraphs).unwrap();
    near(
        paragraphs.lines[0].baseline[1] - paragraphs.lines[1].baseline[1],
        46.,
    );
    let mut justified = frame("One two three four five six seven eight nine ten");
    justified.rect[2] = 230.;
    justified.alignment = TextAlignment::Justify;
    let result = editor.layout_text_frame(&justified).unwrap();
    assert!(result.lines.len() > 1);
    near(result.lines[0].advance, 180.);
}

#[test]
fn vertical_frames_advance_down_columns_and_follow_the_requested_column_direction() {
    let editor = unicode_editor();
    let mut input = frame("ABCDEFGHIJKLMNO");
    input.rect = [50., 100., 350., 180.];
    input.writing_mode = WritingMode::VerticalRl;
    let right = editor.layout_text_frame(&input).unwrap();
    assert!(right.lines.len() > 1);
    assert!(right
        .glyphs
        .iter()
        .all(|glyph| glyph.advance[0] == 0. && glyph.advance[1] <= 0.));
    assert!(right
        .lines
        .windows(2)
        .all(|pair| pair[0].baseline[0] > pair[1].baseline[0]));
    input.writing_mode = WritingMode::VerticalLr;
    let left = editor.layout_text_frame(&input).unwrap();
    assert!(left
        .lines
        .windows(2)
        .all(|pair| pair[0].baseline[0] < pair[1].baseline[0]));
    assert!(!left.overflow);
}

#[test]
fn overflow_is_reported_without_mutating_the_document() {
    let editor = unicode_editor();
    let before = editor.save().unwrap();
    let mut input = frame("A long sentence that needs several lines in a very short frame");
    input.rect = [10., 10., 80., 30.];
    assert!(editor.layout_text_frame(&input).unwrap().overflow);
    assert_eq!(editor.save().unwrap(), before);
}

#[test]
fn font_inventory_and_matching_use_real_registered_faces_and_exact_keys() {
    let mut editor = blank();
    editor.register_font("Body Unicode", FONT).unwrap();
    let inventory = editor.fonts().unwrap();
    let registered = inventory
        .iter()
        .find(|font| font.key == "registered:Body Unicode")
        .unwrap();
    assert!(registered.registered && registered.reusable);
    assert_eq!(registered.family, "DejaVu Sans");
    let mut input = frame("Registered Zażółć");
    input.runs[0].font = Some(registered.key.clone());
    let result = editor.layout_text_frame(&input).unwrap();
    assert!(result
        .glyphs
        .iter()
        .all(|glyph| glyph.font == registered.key));
    input.runs[0].font = Some("Helvetica".into());
    input.runs[0].weight = 700;
    input.runs[0].text = "Bold metrics".into();
    let result = editor.layout_text_frame(&input).unwrap();
    assert!(result
        .glyphs
        .iter()
        .all(|glyph| glyph.font == "standard:Helvetica-Bold"));
    assert!(result.warnings.is_empty());
}

#[test]
fn missing_glyphs_bad_fonts_and_malformed_layout_are_explicit_errors() {
    let mut editor = unicode_editor();
    assert!(editor.register_font("Bad", b"not a font").is_err());
    assert!(editor.register_font("", FONT).is_err());
    let mut input = frame("\u{10ffff}");
    assert!(editor
        .layout_text_frame(&input)
        .unwrap_err()
        .to_string()
        .contains("no glyph"));
    for update in 0..5 {
        input = frame("Good");
        match update {
            0 => input.rect[2] = input.rect[0],
            1 => input.runs[0].size = 0.,
            2 => input.line_spacing = f32::NAN,
            3 => input.runs[0].letter_spacing = -100.,
            _ => input.runs[0].font = Some("Missing font family".into()),
        };
        assert!(editor.layout_text_frame(&input).is_err());
    }
}

#[test]
fn saved_frames_keep_mixed_runs_shaped_unicode_and_reusable_embedded_font_identity() {
    let mut editor = unicode_editor();
    let mut input = frame("Office e\u{301} سلام ");
    input.runs[0].color = [0.8, 0.1, 0.2];
    input.runs[0].font = Some("default".into());
    input.runs.push(RichTextRun {
        text: "אבג and a second styled line".into(),
        size: 18.,
        underline: true,
        color: [0.1, 0.3, 0.8],
        ..Default::default()
    });
    input.rect[2] = 300.;
    let expected = editor.layout_text_frame(&input).unwrap();
    editor
        .apply(&[Command::AddTextFrame {
            page: 0,
            frame: input.clone(),
        }])
        .unwrap();
    let saved = editor.save().unwrap();
    artifact("rich-text.pdf", &saved);
    let mut reopened = PdfEditor::open(&saved, OpenOptions::default()).unwrap();
    let objects = reopened.objects(0).unwrap();
    assert_eq!(
        objects.len(),
        1,
        "the frame and its underline form one logical object"
    );
    assert_eq!(objects[0].kind, "text");
    let preserved = objects[0].text_frame.as_ref().unwrap();
    assert_eq!(
        preserved
            .runs
            .iter()
            .map(|run| run.text.as_str())
            .collect::<String>(),
        input
            .runs
            .iter()
            .map(|run| run.text.as_str())
            .collect::<String>()
    );
    assert_eq!(preserved.runs[0].color, input.runs[0].color);
    assert!(preserved.runs[1].underline);
    assert!(preserved.runs.iter().all(|run| run
        .font
        .as_deref()
        .is_some_and(|key| key.starts_with("embedded:"))));
    let again = reopened.layout_text_frame(preserved).unwrap();
    assert_eq!(
        again
            .glyphs
            .iter()
            .map(|glyph| glyph.glyph_id)
            .collect::<Vec<_>>(),
        expected
            .glyphs
            .iter()
            .map(|glyph| glyph.glyph_id)
            .collect::<Vec<_>>()
    );
    let mut replacement = preserved.clone();
    replacement.runs[1].color = [0.1, 0.6, 0.2];
    replacement.rect[2] += 50.;
    reopened
        .apply(&[Command::EditObjects {
            page: 0,
            targets: vec![ObjectTarget {
                id: objects[0].id.clone(),
                fingerprint: objects[0].fingerprint.clone(),
            }],
            edit: ObjectEdit::ReplaceTextFrame {
                frame: replacement,
                matrix: None,
            },
        }])
        .unwrap();
    let document = Document::load_mem(&reopened.save().unwrap()).unwrap();
    assert_eq!(
        document
            .objects
            .values()
            .filter_map(|value| value.as_dict().ok())
            .filter(|dictionary| dictionary.has(b"FontFile2"))
            .count(),
        1,
        "reflow reuses the exact embedded TrueType program"
    );
    let page = *document.get_pages().values().next().unwrap();
    let content = lopdf::content::Content::decode(&document.get_page_content(page)).unwrap();
    assert!(content
        .operations
        .iter()
        .filter(|op| op.operator == "Tr")
        .all(|op| op.operands == vec![Object::Integer(0)]));
    let extracted = reopened.objects(0).unwrap();
    assert_eq!(extracted.len(), 1);
    assert_eq!(
        extracted[0].text_frame.as_ref().unwrap().runs[1].color,
        [0.1, 0.6, 0.2]
    );
}

#[test]
fn overflow_error_is_transactional_while_explicit_clip_preserves_logical_text() {
    let mut editor = unicode_editor();
    let before = editor.save().unwrap();
    let mut input = frame("Text that exceeds a small frame and must remain fully recoverable");
    input.rect = [10., 10., 75., 30.];
    assert!(editor
        .apply(&[Command::AddTextFrame {
            page: 0,
            frame: input.clone()
        }])
        .is_err());
    assert_eq!(editor.save().unwrap(), before);
    input.overflow = TextOverflow::Clip;
    editor
        .apply(&[Command::AddTextFrame {
            page: 0,
            frame: input.clone(),
        }])
        .unwrap();
    let reopened = PdfEditor::open(&editor.save().unwrap(), OpenOptions::default()).unwrap();
    assert_eq!(
        reopened.objects(0).unwrap()[0]
            .text_frame
            .as_ref()
            .unwrap()
            .runs[0]
            .text,
        input.runs[0].text
    );
}

#[test]
fn vertical_saved_frames_use_identity_v_and_explicit_vertical_metrics() {
    let mut editor = unicode_editor();
    let mut input = frame("ABCDE FGHIJ");
    input.writing_mode = WritingMode::VerticalRl;
    input.rect = [50., 100., 350., 200.];
    editor
        .apply(&[Command::AddTextFrame {
            page: 0,
            frame: input.clone(),
        }])
        .unwrap();
    let saved = editor.save().unwrap();
    artifact("vertical-text.pdf", &saved);
    let document = Document::load_mem(&saved).unwrap();
    assert!(document
        .objects
        .values()
        .filter_map(|object| object.as_dict().ok())
        .any(
            |dictionary| dictionary.get(b"Encoding").and_then(Object::as_name).ok()
                == Some(b"Identity-V")
        ));
    assert!(document
        .objects
        .values()
        .filter_map(|object| object.as_dict().ok())
        .any(|dictionary| dictionary.has(b"W2") && dictionary.has(b"DW2")));
    let reopened = PdfEditor::open(&saved, OpenOptions::default()).unwrap();
    let object = &reopened.objects(0).unwrap()[0];
    assert_eq!(
        object.text_frame.as_ref().unwrap().writing_mode,
        WritingMode::VerticalRl
    );
    assert_eq!(
        object.text_frame.as_ref().unwrap().runs[0].text,
        input.runs[0].text
    );
    assert!(
        !reopened
            .layout_text_frame(object.text_frame.as_ref().unwrap())
            .unwrap()
            .overflow
    );
}

#[test]
fn font_registry_budget_includes_default_and_rejects_atomically_before_copying() {
    let mut editor = blank();
    let mut padded = FONT.to_vec();
    padded.resize(32 * 1024 * 1024, 0);
    editor.set_default_font(&padded).unwrap();
    for name in ["Face A", "Face B", "Face C"] {
        editor.register_font(name, &padded).unwrap();
    }
    let count = editor.fonts().unwrap().len();
    let failure = editor
        .register_font("Face D", &padded)
        .unwrap_err()
        .to_string();
    assert!(failure.contains("128 MiB"));
    assert_eq!(editor.fonts().unwrap().len(), count);
    editor.register_font("Face A", FONT).unwrap();
    editor.set_default_font(FONT).unwrap();
    editor.register_font("Face D", &padded).unwrap();
}

#[test]
fn exact_font_selection_does_not_require_a_document_wide_inventory() {
    let mut document = Document::load_mem(&blank().save().unwrap()).unwrap();
    let mut unused_fonts = Vec::new();
    for _ in 0..2050 {
        unused_fonts.push(document.add_object(dictionary! {
            "Type"=>"Font", "Subtype"=>"Type1", "BaseFont"=>"Helvetica",
        }));
    }
    let selected = unused_fonts[2049];
    let root = document
        .trailer
        .get(b"Root")
        .unwrap()
        .as_reference()
        .unwrap();
    document.get_dictionary_mut(root).unwrap().set(
        "PrivateFonts",
        unused_fonts
            .into_iter()
            .map(Object::Reference)
            .collect::<Vec<_>>(),
    );
    let mut bytes = Vec::new();
    document.save_to(&mut bytes).unwrap();
    let mut editor = PdfEditor::open(&bytes, OpenOptions::default()).unwrap();
    editor.register_font("Body", FONT).unwrap();
    assert!(matches!(editor.fonts(), Err(PdfError::Limit(_))));
    for key in [
        None,
        Some("default".into()),
        Some("standard:Helvetica".into()),
        Some("registered:Body".into()),
        Some("Body".into()),
        Some(format!("pdf:{}:{}", selected.0, selected.1)),
    ] {
        let mut text = frame("Selected font");
        text.runs[0].font = key;
        assert!(!editor.layout_text(&text).unwrap().overflow);
    }
}

#[test]
fn font_descriptor_reuse_survives_checkpoint_pruning_and_registration_changes() {
    let cff = include_bytes!("fixtures/fonts/fixture-cff.otf");
    let mut editor = unicode_editor();
    editor.register_font("Body", FONT).unwrap();
    editor
        .apply(&[Command::InsertBlankPage {
            index: 1,
            width: 600.,
            height: 800.,
        }])
        .unwrap();
    let mut text = frame("A");
    text.runs[0].font = Some("registered:Body".into());
    editor
        .apply(&[
            Command::AddTextFrame {
                page: 0,
                frame: frame("First"),
            },
            Command::AddTextFrame {
                page: 0,
                frame: text.clone(),
            },
        ])
        .unwrap();
    let count_programs = |bytes: &[u8]| {
        Document::load_mem(bytes)
            .unwrap()
            .objects
            .values()
            .filter(|object| {
                object.as_dict().is_ok_and(|dictionary| {
                    dictionary.has(b"FontFile2") || dictionary.has(b"FontFile3")
                })
            })
            .count()
    };
    assert_eq!(count_programs(&editor.save_checkpoint().unwrap()), 1);
    editor
        .apply(&[
            Command::AddTextFrame {
                page: 0,
                frame: frame("Second"),
            },
            Command::AddTextFrame {
                page: 0,
                frame: text.clone(),
            },
        ])
        .unwrap();
    assert_eq!(count_programs(&editor.save_checkpoint().unwrap()), 1);
    editor
        .apply(&[Command::SelectPages { pages: vec![1] }])
        .unwrap();
    assert_eq!(count_programs(&editor.save_checkpoint().unwrap()), 0);
    editor
        .apply(&[Command::AddTextFrame {
            page: 0,
            frame: text.clone(),
        }])
        .unwrap();
    assert_eq!(count_programs(&editor.save_checkpoint().unwrap()), 1);
    editor.register_font("Body", cff).unwrap();
    editor.set_default_font(cff).unwrap();
    editor
        .apply(&[
            Command::AddTextFrame {
                page: 0,
                frame: text,
            },
            Command::AddTextFrame {
                page: 0,
                frame: frame("A"),
            },
        ])
        .unwrap();
    let output = editor.save_checkpoint().unwrap();
    assert_eq!(count_programs(&output), 2);
    let document = Document::load_mem(&output).unwrap();
    assert!(document.objects.values().any(|object| object
        .as_dict()
        .is_ok_and(|dictionary| dictionary.has(b"FontFile3"))));
}
