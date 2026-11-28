//! Generate a deterministic PDF for independent renderer and text-extraction QA.
//! cargo run -p pdf-studio-document --example validation -- /tmp/validation.pdf
use pdf_studio_document::*;

fn main() -> Result<()> {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "pdf-studio-validation.pdf".into());
    let mut document = Document::new("Pdf Studio • export validation");
    document.metadata.author = "Pdf Studio".into();
    document.metadata.language = "pl-PL".into();
    let (width, height) = (600usize, 800usize);
    let mut pixels = vec![255u8; width * height * 3];
    for y in 0..height {
        for x in 0..width {
            let color = if y < 16 {
                [25, 92, 190]
            } else if (80..=720).contains(&y) && (50..550).contains(&x) && y % 80 == 0 {
                [224, 230, 237]
            } else if x < 10 || x > width - 11 || y > height - 11 {
                [245, 247, 250]
            } else {
                [255; 3]
            };
            pixels[(y * width + x) * 3..(y * width + x) * 3 + 3].copy_from_slice(&color);
        }
    }
    let mut images = vec![];
    for rotation in 0..4 {
        let id = document.append_source(SourceImage {
            key: "generated:validation".into(),
            name: format!("{}° clockwise", u16::from(rotation) * 90),
            width: width as u32,
            height: height as u32,
            mime_type: "image/raw".into(),
        })?;
        let page = document.page_mut(id)?;
        page.rotation = rotation;
        page.layout.orientation = Orientation::Auto;
        page.annotations = vec![
            Annotation::Text { at:Point::new(0.08,0.05), text:"PDF STUDIO".into(), size:24.0, color:[0.06,0.15,0.28] },
            Annotation::Text { at:Point::new(0.08,0.12), text:"Export validation".into(), size:14.0, color:[0.3,0.36,0.44] },
            Annotation::Text { at:Point::new(0.08,0.22), text:"Zażółć gęślą jaźń — Łódź 2026".into(), size:18.0, color:[0.08,0.12,0.16] },
            Annotation::Highlight { bounds:Bounds{x:0.08,y:0.23,width:0.70,height:0.035}, color:[1.0,0.87,0.18], opacity:0.35 },
            Annotation::Text { at:Point::new(0.08,0.34), text:"Unicode text, preserved orientation,\nvector annotations and searchable OCR.".into(), size:14.0, color:[0.13,0.18,0.23] },
            Annotation::Rectangle { bounds:Bounds{x:0.08,y:0.49,width:0.84,height:0.17}, color:[0.1,0.39,0.77], width:1.5, fill:false, opacity:1.0 },
            Annotation::Text { at:Point::new(0.11,0.52), text:"A4 • 300 DPI • PDF 1.7\nEmbedded TrueType + ToUnicode\nLossless raster data + real alpha masks".into(), size:12.0, color:[0.14,0.23,0.36] },
            Annotation::Ink { points:vec![Point::new(0.10,0.78),Point::new(0.15,0.74),Point::new(0.19,0.80),Point::new(0.25,0.73),Point::new(0.31,0.78)], color:[0.04,0.25,0.59], width:2.0, opacity:1.0 },
            Annotation::Text { at:Point::new(0.08,0.85),text:"Original image assets remain unchanged.".into(),size:11.0,color:[0.35,0.4,0.47] },
        ];
        page.ocr = vec![OcrWord {
            text: "Searchable invisible OCR".into(),
            bounds: Bounds {
                x: 0.08,
                y: 0.94,
                width: 0.4,
                height: 0.02,
            },
            confidence: 98.0,
        }];
        images.push(PageImage {
            page_id: id,
            width: width as u32,
            height: height as u32,
            data: ImageData::Rgb(pixels.clone()),
        });
    }
    let bytes = export_pdf(
        &document,
        &images,
        &ExportOptions {
            page_numbers: true,
            ..ExportOptions::default()
        },
    )?;
    std::fs::write(&path, bytes).map_err(|e| DocumentError::InvalidDocument(e.to_string()))?;
    println!("Created {path}");
    Ok(())
}
