use pdf_studio_document::*;

fn fixture() -> (Document, Vec<PageImage>) {
    let mut document = Document::new("Unicode scan — Łódź");
    document.metadata.author = "Wiesław".into();
    document.metadata.language = "pl-PL".into();
    let mut images = vec![];
    for n in 1..=2 {
        let id = document
            .append_source(SourceImage {
                key: format!("test:{n}"),
                name: format!("Page {n}"),
                width: 20,
                height: 30,
                mime_type: "image/png".into(),
            })
            .unwrap();
        images.push(PageImage {
            page_id: id,
            width: 20,
            height: 30,
            data: ImageData::Rgba([42, 120, 210, 200].repeat(600)),
        });
    }
    document.pages[0].annotations.push(Annotation::Text {
        at: Point::new(0.05, 0.05),
        text: "Zażółć gęślą jaźń".into(),
        size: 20.0,
        color: [0.0; 3],
    });
    document.pages[1].ocr.push(OcrWord {
        text: "OCR żółw".into(),
        bounds: Bounds {
            x: 0.1,
            y: 0.1,
            width: 0.7,
            height: 0.1,
        },
        confidence: 99.0,
    });
    document.pages[1].rotation = 1;
    document.pages[1].layout.orientation = Orientation::Landscape;
    (document, images)
}

#[test]
fn exported_pdf_reopens_and_preserves_unicode_text_metadata_and_page_dimensions() {
    let (document, images) = fixture();
    let data = export_pdf(
        &document,
        &images,
        &ExportOptions {
            page_numbers: true,
            ..ExportOptions::default()
        },
    )
    .unwrap();
    assert!(data.starts_with(b"%PDF-1.7"));
    let pdf = lopdf::Document::load_mem(&data).unwrap();
    let pages = pdf.get_pages();
    assert_eq!(pages.len(), 2);
    let text = pdf.extract_text(&[1, 2]).unwrap();
    assert!(text.contains("Zażółć gęślą jaźń"), "{text}");
    assert!(text.contains("OCR żółw"), "{text}");
    assert!(text.contains("1 / 2"), "{text}");
    let first = pdf.get_dictionary(pages[&1]).unwrap();
    let media = first.get(b"MediaBox").unwrap().as_array().unwrap();
    assert!((media[2].as_float().unwrap() - 595.2756).abs() < 0.01);
    assert!((media[3].as_float().unwrap() - 841.8898).abs() < 0.01);
    let second = pdf.get_dictionary(pages[&2]).unwrap();
    let media = second.get(b"MediaBox").unwrap().as_array().unwrap();
    assert!((media[2].as_float().unwrap() - 841.8898).abs() < 0.01);
    let info = pdf
        .get_dictionary(pdf.trailer.get(b"Info").unwrap().as_reference().unwrap())
        .unwrap();
    let title = info.get(b"Title").unwrap().as_str().unwrap();
    assert!(title.starts_with(&[0xfe, 0xff]));
    let decoded = String::from_utf16(
        &title[2..]
            .chunks_exact(2)
            .map(|v| u16::from_be_bytes([v[0], v[1]]))
            .collect::<Vec<_>>(),
    )
    .unwrap();
    assert_eq!(decoded, document.metadata.title);
    let content = pdf.get_page_content(pages[&2]).unwrap();
    assert!(String::from_utf8_lossy(&content).contains("3 Tr"));
    let catalog = pdf.catalog().unwrap();
    assert!(catalog.has(b"Outlines"));
}

#[test]
fn alpha_is_stored_as_grayscale_soft_mask() {
    let (document, images) = fixture();
    let data = export_pdf(&document, &images, &ExportOptions::default()).unwrap();
    let pdf = lopdf::Document::load_mem(&data).unwrap();
    let rgb = pdf
        .objects
        .values()
        .filter_map(|o| o.as_stream().ok())
        .find(|s| s.dict.get(b"SMask").is_ok())
        .unwrap();
    let mask_ref = rgb.dict.get(b"SMask").unwrap().as_reference().unwrap();
    let mask = pdf.get_object(mask_ref).unwrap().as_stream().unwrap();
    assert_eq!(
        mask.dict.get(b"ColorSpace").unwrap().as_name().unwrap(),
        b"DeviceGray"
    );
    assert_eq!(mask.decompressed_content().unwrap(), vec![200; 600]);
}

#[test]
fn image_only_pdfs_do_not_embed_an_unused_font() {
    let (mut document, images) = fixture();
    for page in &mut document.pages {
        page.annotations.clear();
        page.ocr.clear();
    }
    let data = export_pdf(&document, &images, &ExportOptions::default()).unwrap();
    assert!(data.len() < 10_000);
    let pdf = lopdf::Document::load_mem(&data).unwrap();
    assert!(!pdf.objects.values().any(|o| o
        .as_dict()
        .ok()
        .and_then(|d| d.get(b"Type").ok())
        .and_then(|o| o.as_name().ok())
        == Some(b"Font")));
    // Both fixture pages reference the same pixels; one RGB image + one mask.
    assert_eq!(
        pdf.objects
            .values()
            .filter_map(|o| o.as_stream().ok())
            .filter(
                |s| s.dict.get(b"Subtype").ok().and_then(|o| o.as_name().ok()) == Some(b"Image")
            )
            .count(),
        2
    );
}

#[test]
fn export_validates_missing_images_lengths_and_jpeg_payload() {
    let (document, mut images) = fixture();
    assert!(matches!(
        export_pdf(&document, &images[..1], &ExportOptions::default()),
        Err(DocumentError::MissingImage(2))
    ));
    images[0].data = ImageData::Rgb(vec![0; 3]);
    assert!(export_pdf(&document, &images, &ExportOptions::default()).is_err());
    images[0].data = ImageData::Jpeg(vec![0xff, 0xd8, 0xff, 0xd9]);
    assert!(export_pdf(&document, &images, &ExportOptions::default()).is_err());
    assert_eq!(
        export_pdf(&Document::default(), &[], &ExportOptions::default()).unwrap_err(),
        DocumentError::EmptyDocument
    );
}
