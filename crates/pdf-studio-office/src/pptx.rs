use crate::package::{Package, DECL, OFFICE_REL, REL_NS};
use crate::{
    accepted, covered, emu, rgb, xml, OfficeAlignment, OfficeConversionReport, OfficeDocument,
    OfficeError, OfficeExportOptions, OfficeRun, OfficeTable, OfficeText, Result,
};
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const TREE:&str="<p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>";
const COLOR_MAP:&str="accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" bg1=\"lt1\" bg2=\"lt2\" folHlink=\"folHlink\" hlink=\"hlink\" tx1=\"dk1\" tx2=\"dk2\"";
fn run(value: &OfficeRun, text: &str, scale: f64) -> String {
    let font = xml(value.font_family.as_deref().unwrap_or("Arial"));
    let size = (value.size * scale * 100.).round().clamp(100., 400000.) as i64;
    format!("<a:r><a:rPr lang=\"en-US\" sz=\"{size}\" b=\"{}\" i=\"{}\" u=\"{}\" strike=\"{}\" dirty=\"0\"><a:solidFill><a:srgbClr val=\"{}\"/></a:solidFill><a:latin typeface=\"{font}\"/><a:ea typeface=\"{font}\"/><a:cs typeface=\"{font}\"/></a:rPr><a:t>{}</a:t></a:r>",u8::from(value.bold),u8::from(value.italic),if value.underline{"sng"}else{"none"},if value.strike{"sngStrike"}else{"noStrike"},rgb(value.color),xml(text))
}
fn paragraphs(runs: &[OfficeRun], alignment: OfficeAlignment, scale: f64) -> String {
    let alignment = match alignment {
        OfficeAlignment::Left => "l",
        OfficeAlignment::Center => "ctr",
        OfficeAlignment::Right => "r",
        OfficeAlignment::Justify => "just",
    };
    let start = format!("<a:p><a:pPr algn=\"{alignment}\"/>");
    let end = "<a:endParaRPr lang=\"en-US\"/></a:p>";
    let mut result = start.clone();
    for value in runs {
        let normalized = value.text.replace("\r\n", "\n").replace('\r', "\n");
        for (index, line) in normalized.split('\n').enumerate() {
            if index > 0 {
                result.push_str(end);
                result.push_str(&start);
            }
            if !line.is_empty() {
                result.push_str(&run(value, line, scale));
            }
        }
    }
    result.push_str(end);
    result
}
fn transform(
    bounds: [f64; 4],
    height: f64,
    scale: f64,
    offset: [f64; 2],
) -> Result<(i64, i64, i64, i64)> {
    let values = [
        bounds[0] * scale + offset[0],
        (height - bounds[3]) * scale + offset[1],
        (bounds[2] - bounds[0]) * scale,
        (bounds[3] - bounds[1]) * scale,
    ];
    // Keep coordinates interoperable with PowerPoint's signed 32-bit EMU
    // implementation limits. Check before the float-to-integer conversion.
    if values
        .iter()
        .any(|v| !v.is_finite() || (v * 12700.).abs() > i32::MAX as f64)
    {
        return Err(OfficeError::Limit(
            "slide shape coordinates exceed the supported PowerPoint EMU range".into(),
        ));
    }
    Ok((
        emu(values[0]),
        emu(values[1]),
        emu(values[2]).max(1),
        emu(values[3]).max(1),
    ))
}
fn text_shape(
    value: &OfficeText,
    id: usize,
    height: f64,
    scale: f64,
    offset: [f64; 2],
) -> Result<String> {
    let (x, y, width, height) = transform(value.bounds, height, scale, offset)?;
    let rotation = ((-value.rotation_degrees).rem_euclid(360.) * 60000.).round() as i64;
    Ok(format!("<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{}\"/><p:cNvSpPr txBox=\"1\"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm rot=\"{rotation}\"><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{width}\" cy=\"{height}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/><a:ln><a:noFill/></a:ln></p:spPr><p:txBody><a:bodyPr wrap=\"square\" lIns=\"0\" tIns=\"0\" rIns=\"0\" bIns=\"0\" anchor=\"t\"><a:noAutofit/></a:bodyPr><a:lstStyle/>{}</p:txBody></p:sp>",xml(&value.id),paragraphs(&value.runs,value.alignment,scale)))
}
fn table_shape(
    value: &OfficeTable,
    id: usize,
    height: f64,
    scale: f64,
    offset: [f64; 2],
) -> Result<String> {
    let (x, y, width, height) = transform(value.bounds, height, scale, offset)?;
    let columns = value.rows[0].len();
    let mut result=format!("<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"{id}\" name=\"{}\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{width}\" cy=\"{height}\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\"><a:tbl><a:tblPr firstRow=\"0\" bandRow=\"0\"/><a:tblGrid>",xml(&value.id));
    for column in 0..columns {
        let previous = width * column as i64 / columns as i64;
        let next = width * (column + 1) as i64 / columns as i64;
        result.push_str(&format!("<a:gridCol w=\"{}\"/>", (next - previous).max(1)));
    }
    result.push_str("</a:tblGrid>");
    for (row_index, row) in value.rows.iter().enumerate() {
        let previous = height * row_index as i64 / value.rows.len() as i64;
        let next = height * (row_index + 1) as i64 / value.rows.len() as i64;
        result.push_str(&format!("<a:tr h=\"{}\">", (next - previous).max(1)));
        for cell in row {
            result.push_str(&format!(
                "<a:tc><a:txBody><a:bodyPr/><a:lstStyle/>{}</a:txBody><a:tcPr>",
                paragraphs(&cell.runs, OfficeAlignment::Left, scale)
            ));
            for edge in ["L", "R", "T", "B"] {
                result.push_str(&format!("<a:ln{edge} w=\"6350\"><a:solidFill><a:srgbClr val=\"CBD5E1\"/></a:solidFill></a:ln{edge}>"));
            }
            result.push_str("</a:tcPr></a:tc>");
        }
        result.push_str("</a:tr>");
    }
    result.push_str("</a:tbl></a:graphicData></a:graphic></p:graphicFrame>");
    Ok(result)
}
fn theme() -> String {
    let mut result=format!("{DECL}<a:theme xmlns:a=\"{A}\" name=\"PdfStudio\"><a:themeElements><a:clrScheme name=\"PdfStudio\">");
    for (key, color) in [
        ("dk1", "000000"),
        ("lt1", "FFFFFF"),
        ("dk2", "1F2937"),
        ("lt2", "F9FAFB"),
        ("accent1", "2563EB"),
        ("accent2", "059669"),
        ("accent3", "D97706"),
        ("accent4", "7C3AED"),
        ("accent5", "DB2777"),
        ("accent6", "0891B2"),
        ("hlink", "0563C1"),
        ("folHlink", "954F72"),
    ] {
        result.push_str(&format!("<a:{key}><a:srgbClr val=\"{color}\"/></a:{key}>"));
    }
    result.push_str("</a:clrScheme><a:fontScheme name=\"PdfStudio\"><a:majorFont><a:latin typeface=\"Arial\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:majorFont><a:minorFont><a:latin typeface=\"Arial\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:minorFont></a:fontScheme><a:fmtScheme name=\"PdfStudio\"><a:fillStyleLst>");
    for _ in 0..3 {
        result.push_str("<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>");
    }
    result.push_str("</a:fillStyleLst><a:lnStyleLst>");
    for width in [6350, 12700, 19050] {
        result.push_str(&format!("<a:ln w=\"{width}\" cap=\"flat\" cmpd=\"sng\" algn=\"ctr\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:prstDash val=\"solid\"/></a:ln>"));
    }
    result.push_str("</a:lnStyleLst><a:effectStyleLst>");
    for _ in 0..3 {
        result.push_str("<a:effectStyle><a:effectLst/></a:effectStyle>");
    }
    result.push_str("</a:effectStyleLst><a:bgFillStyleLst>");
    for _ in 0..3 {
        result.push_str("<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>");
    }
    result.push_str("</a:bgFillStyleLst></a:fmtScheme></a:themeElements><a:objectDefaults/><a:extraClrSchemeLst/></a:theme>");
    result
}
pub(crate) fn export(
    document: &OfficeDocument,
    options: &OfficeExportOptions,
    report: &mut OfficeConversionReport,
) -> Result<Vec<u8>> {
    let mut package = Package::new(
        "ppt/presentation.xml",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml",
        &document.title,
    )?;
    let canvas_width = document.pages[0].width.clamp(72., 4032.);
    let canvas_height = document.pages[0].height.clamp(72., 4032.);
    let mut presentation=format!("{DECL}<p:presentation xmlns:a=\"{A}\" xmlns:r=\"{OFFICE_REL}\" xmlns:p=\"{P}\"><p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rIdMaster\"/></p:sldMasterIdLst><p:sldIdLst>");
    let mut relationships=format!("{DECL}<Relationships xmlns=\"{REL_NS}\"><Relationship Id=\"rIdMaster\" Type=\"{OFFICE_REL}/slideMaster\" Target=\"slideMasters/slideMaster1.xml\"/><Relationship Id=\"rIdProps\" Type=\"{OFFICE_REL}/presProps\" Target=\"presProps.xml\"/>");
    report.finding("pptx.editable_geometry",None,None,"Text and accepted tables are editable slide shapes. PDF clipping, skew, glyph-level placement and text metrics can differ; Office lays out text using available fonts.");
    for (page_index, page) in document.pages.iter().enumerate() {
        let id = page_index + 1;
        presentation.push_str(&format!(
            "<p:sldId id=\"{}\" r:id=\"rIdSlide{id}\"/>",
            256 + page_index
        ));
        relationships.push_str(&format!("<Relationship Id=\"rIdSlide{id}\" Type=\"{OFFICE_REL}/slide\" Target=\"slides/slide{id}.xml\"/>"));
        let scale = (canvas_width / page.width).min(canvas_height / page.height);
        let offset = [
            (canvas_width - page.width * scale) / 2.,
            (canvas_height - page.height * scale) / 2.,
        ];
        if (scale - 1.).abs() > 1e-6 || offset.iter().any(|v| v.abs() > 0.001) {
            report.finding(
                "pptx.page_fitted",
                Some(page_index),
                None,
                "This source page was uniformly fitted to the presentation's common slide size.",
            );
        }
        let covered = covered(page, options);
        let mut next = 2usize;
        let mut slide=format!("{DECL}<p:sld xmlns:a=\"{A}\" xmlns:r=\"{OFFICE_REL}\" xmlns:p=\"{P}\"><p:cSld><p:spTree>{TREE}");
        for value in page
            .text
            .iter()
            .filter(|value| !covered.contains(value.id.as_str()))
        {
            slide.push_str(&text_shape(value, next, page.height, scale, offset)?);
            next += 1;
            report.text_objects += 1;
            if value.rotation_degrees.rem_euclid(360.).abs() > 0.001 {
                report.finding("pptx.rotated_bounds",Some(page_index),Some(&value.id),"Text rotation is retained on the editable bounding box; exact source glyph placement can differ.");
            }
        }
        for table in page.tables.iter().filter(|table| accepted(table, options)) {
            slide.push_str(&table_shape(table, next, page.height, scale, offset)?);
            next += 1;
            report.tables += 1;
        }
        slide.push_str(
            "</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>",
        );
        package.add(
            &format!("ppt/slides/slide{id}.xml"),
            &slide,
            Some("application/vnd.openxmlformats-officedocument.presentationml.slide+xml"),
        )?;
        package.add(&format!("ppt/slides/_rels/slide{id}.xml.rels"),&format!("{DECL}<Relationships xmlns=\"{REL_NS}\"><Relationship Id=\"rIdLayout\" Type=\"{OFFICE_REL}/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/></Relationships>"),None)?;
    }
    presentation.push_str(&format!("</p:sldIdLst><p:sldSz cx=\"{}\" cy=\"{}\" type=\"custom\"/><p:notesSz cx=\"6858000\" cy=\"9144000\"/><p:defaultTextStyle><a:defPPr><a:defRPr lang=\"en-US\"/></a:defPPr></p:defaultTextStyle></p:presentation>",emu(canvas_width),emu(canvas_height)));
    relationships.push_str("</Relationships>");
    package.add("ppt/presentation.xml", &presentation, None)?;
    package.add("ppt/_rels/presentation.xml.rels", &relationships, None)?;
    package.add(
        "ppt/presProps.xml",
        &format!(
            "{DECL}<p:presentationPr xmlns:a=\"{A}\" xmlns:r=\"{OFFICE_REL}\" xmlns:p=\"{P}\"/>"
        ),
        Some("application/vnd.openxmlformats-officedocument.presentationml.presProps+xml"),
    )?;
    package.add("ppt/slideMasters/slideMaster1.xml",&format!("{DECL}<p:sldMaster xmlns:a=\"{A}\" xmlns:r=\"{OFFICE_REL}\" xmlns:p=\"{P}\"><p:cSld name=\"PdfStudio\"><p:spTree>{TREE}</p:spTree></p:cSld><p:clrMap {COLOR_MAP}/><p:sldLayoutIdLst><p:sldLayoutId id=\"2147483649\" r:id=\"rIdLayout\"/></p:sldLayoutIdLst><p:txStyles><p:titleStyle/><p:bodyStyle/><p:otherStyle/></p:txStyles></p:sldMaster>"),Some("application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"))?;
    package.add("ppt/slideMasters/_rels/slideMaster1.xml.rels",&format!("{DECL}<Relationships xmlns=\"{REL_NS}\"><Relationship Id=\"rIdLayout\" Type=\"{OFFICE_REL}/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/><Relationship Id=\"rIdTheme\" Type=\"{OFFICE_REL}/theme\" Target=\"../theme/theme1.xml\"/></Relationships>"),None)?;
    package.add("ppt/slideLayouts/slideLayout1.xml",&format!("{DECL}<p:sldLayout xmlns:a=\"{A}\" xmlns:r=\"{OFFICE_REL}\" xmlns:p=\"{P}\" type=\"blank\" preserve=\"1\"><p:cSld name=\"Blank\"><p:spTree>{TREE}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"),Some("application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"))?;
    package.add("ppt/slideLayouts/_rels/slideLayout1.xml.rels",&format!("{DECL}<Relationships xmlns=\"{REL_NS}\"><Relationship Id=\"rIdMaster\" Type=\"{OFFICE_REL}/slideMaster\" Target=\"../slideMasters/slideMaster1.xml\"/></Relationships>"),None)?;
    package.add(
        "ppt/theme/theme1.xml",
        &theme(),
        Some("application/vnd.openxmlformats-officedocument.theme+xml"),
    )?;
    package.finish()
}
