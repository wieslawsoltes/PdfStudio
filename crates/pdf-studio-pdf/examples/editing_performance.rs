//! Reproducible native editing benchmark; no timers in correctness tests.
//!
//! cargo run --release -p pdf-studio-pdf --example editing_performance -- 3000 500 10 16
//! Arguments: pages, page/font reads, edits, retained PDF payload in MiB.
//! The payload remains reachable from the catalog so full-graph copies and
//! writes pay its real cost. Both editing paths must produce identical bytes.
use lopdf::{dictionary, Dictionary, Document, Object, Stream};
use pdf_studio_pdf::{CheckpointKind, Command, OpenOptions, PdfEditor, RichTextRun, TextFrame};
use serde_json::{json, Value};
use std::{hint::black_box, time::Instant};

const FONT: &[u8] = include_bytes!("../../pdf-studio-document/assets/DejaVuSans.ttf");
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn fixture(pages: usize, payload_mib: usize) -> Result<Vec<u8>> {
    let mut document = Document::with_version("1.7");
    let tree = document.new_object_id();
    let font = document.add_object(dictionary! {
        "Type"=>"Font", "Subtype"=>"Type1", "BaseFont"=>"Helvetica", "Encoding"=>"WinAnsiEncoding",
    });
    let resources = document.add_object(dictionary! {"Font"=>dictionary! {"F1"=>font}});
    let content = document.add_object(Stream::new(
        Dictionary::new(),
        b"BT /F1 12 Tf 50 700 Td (Source text) Tj ET 0.2 0.4 0.6 rg 50 500 100 40 re f".to_vec(),
    ));
    let ids = (0..pages)
        .map(|_| {
            document.add_object(dictionary! {"Type"=>"Page", "Parent"=>tree, "Contents"=>content})
        })
        .collect::<Vec<_>>();
    document.objects.insert(
        tree,
        dictionary! {
            "Type"=>"Pages", "Kids"=>ids.into_iter().map(Object::Reference).collect::<Vec<_>>(),
            "Count"=>pages as i64, "Resources"=>resources,
            "MediaBox"=>vec![0.into(), 0.into(), 600.into(), 800.into()],
        }
        .into(),
    );
    let payload = document.add_object(Stream::new(
        Dictionary::new(),
        vec![42; payload_mib * 1024 * 1024],
    ));
    let root =
        document.add_object(dictionary! {"Type"=>"Catalog", "Pages"=>tree, "PrivateData"=>payload});
    document.trailer.set("Root", root);
    let mut output = Vec::new();
    document.save_to(&mut output)?;
    Ok(output)
}

fn timed(
    rows: &mut Vec<Value>,
    name: &str,
    count: usize,
    mut action: impl FnMut(usize) -> Result<()>,
) -> Result<()> {
    let started = Instant::now();
    for index in 0..count {
        action(index)?;
    }
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.;
    rows.push(json!({"stage":name,"count":count,"elapsed_ms":elapsed_ms,"per_operation_ms":elapsed_ms/count as f64}));
    Ok(())
}

fn edit(index: usize) -> Command {
    Command::AddText {
        page: 0,
        at: [50., 450. - index as f32 * 16.],
        text: format!("Edit {index}: Zażółć Ελληνικά"),
        size: 12.,
        color: [0.1, 0.2, 0.3],
    }
}

fn main() -> Result<()> {
    let args = std::env::args()
        .skip(1)
        .map(|value| value.parse::<usize>())
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let pages = args.first().copied().unwrap_or(3000);
    let reads = args.get(1).copied().unwrap_or(500);
    let edits = args.get(2).copied().unwrap_or(10);
    let payload_mib = args.get(3).copied().unwrap_or(16);
    if pages == 0 || pages > 10_000 || reads == 0 || edits == 0 || payload_mib > 200 {
        return Err(
            "pages must be 1..=10000, reads/edits positive, and payload at most 200 MiB".into(),
        );
    }
    let source = fixture(pages, payload_mib)?;
    let mut rows = Vec::new();
    timed(&mut rows, "open", 3, |_| {
        black_box(PdfEditor::open(&source, OpenOptions::default())?);
        Ok(())
    })?;
    let mut editor = PdfEditor::open(&source, OpenOptions::default())?;
    timed(&mut rows, "page_images", reads, |index| {
        black_box(editor.images(index % pages)?);
        Ok(())
    })?;
    timed(&mut rows, "page_objects", reads, |index| {
        black_box(editor.objects(index % pages)?);
        Ok(())
    })?;
    let frame: TextFrame = serde_json::from_value(json!({
        "rect":[50.,100.,550.,700.],
        "runs":[RichTextRun {text:"Fast canonical font selection".into(), ..Default::default()}],
    }))?;
    timed(&mut rows, "standard_font_layout", reads, |_| {
        black_box(editor.layout_text(&frame)?);
        Ok(())
    })?;
    let commands = (0..reads.min(10_000))
        .map(|index| Command::SetRotation {
            page: index % pages,
            degrees: (index % 4) as i32 * 90,
        })
        .collect::<Vec<_>>();
    timed(&mut rows, "page_edit_batch", 1, |_| {
        black_box(editor.apply(&commands)?);
        Ok(())
    })?;
    editor.set_default_font(FONT)?;
    timed(&mut rows, "unicode_edit", edits, |index| {
        black_box(editor.apply(&[edit(index)])?);
        Ok(())
    })?;
    drop(editor);

    let mut cold_bytes = source.clone();
    timed(&mut rows, "reopen_edit_save", edits, |index| {
        let mut editor = PdfEditor::open(&cold_bytes, OpenOptions::default())?;
        editor.set_default_font(FONT)?;
        editor.apply(&[edit(index)])?;
        cold_bytes = editor.save()?;
        Ok(())
    })?;
    let mut retained = PdfEditor::open(&source, OpenOptions::default())?;
    retained.set_default_font(FONT)?;
    let mut checkpoint_bytes = Vec::new();
    timed(&mut rows, "retained_edit_checkpoint", edits, |index| {
        retained.apply(&[edit(index)])?;
        checkpoint_bytes = retained.save_checkpoint()?;
        Ok(())
    })?;
    assert_eq!(
        checkpoint_bytes, cold_bytes,
        "retained and reopened edit results diverged"
    );
    let mut incremental = PdfEditor::open(&source, OpenOptions::default())?;
    incremental.set_default_font(FONT)?;
    let mut deltas = Vec::new();
    timed(&mut rows, "retained_edit_delta", edits, |index| {
        incremental.apply(&[edit(index)])?;
        deltas.push(incremental.save_checkpoint_delta()?);
        Ok(())
    })?;
    // Reconstruct and independently reopen each returned revision outside the
    // timed region. The measured delta path never copies the immutable prefix.
    let mut assembled =
        Vec::with_capacity(deltas.last().map_or(source.len(), |delta| delta.length));
    assembled.extend_from_slice(&source);
    for (index, delta) in deltas.iter().enumerate() {
        assert_eq!(delta.base_length, assembled.len());
        match delta.kind {
            CheckpointKind::Append => assembled.extend_from_slice(&delta.bytes),
            CheckpointKind::Replace => assembled = delta.bytes.clone(),
            CheckpointKind::Unchanged => assert!(delta.bytes.is_empty()),
        }
        assert_eq!(delta.length, assembled.len());
        let checked = PdfEditor::open(&assembled, OpenOptions::default())?;
        let text = checked.text_runs(0)?;
        assert!(text
            .iter()
            .any(|run| run.text.as_deref()
                == Some(format!("Edit {index}: Zażółć Ελληνικά").as_str())));
        assert_eq!(checked.inspect()?.pages.len(), pages);
        if pages > 1 {
            assert_eq!(
                checked.text_runs(pages - 1)?[0].text.as_deref(),
                Some("Source text")
            );
        }
    }
    assert_eq!(incremental.save()?, assembled);
    let delta_info = json!({
        "appends":deltas.iter().filter(|delta| delta.kind == CheckpointKind::Append).count(),
        "replacements":deltas.iter().filter(|delta| delta.kind == CheckpointKind::Replace).count(),
        "transferred_bytes":deltas.iter().map(|delta|delta.bytes.len()).sum::<usize>(),
        "changed_objects":deltas.iter().map(|delta|delta.changed_objects).collect::<Vec<_>>(),
        "independent_readbacks":deltas.len(),
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "pages":pages, "source_bytes":source.len(), "payload_mib":payload_mib,
            "reads":reads, "edits":edits, "stages":rows, "delta":delta_info,
        }))?
    );
    Ok(())
}
