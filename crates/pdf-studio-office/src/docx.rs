use crate::package::{Package, DECL, OFFICE_REL, REL_NS};
use crate::{
    accepted, alignment, covered, rgb, xml, OfficeAlignment, OfficeConversionReport,
    OfficeDocument, OfficeExportOptions, OfficeRun, OfficeTable, Result,
};
fn content(text: &str) -> String {
    let mut result = String::new();
    let mut part = String::new();
    let mut chars = text.chars().peekable();
    let flush = |result: &mut String, part: &mut String| {
        if !part.is_empty() {
            result.push_str(&format!("<w:t xml:space=\"preserve\">{}</w:t>", xml(part)));
            part.clear();
        }
    };
    while let Some(ch) = chars.next() {
        if matches!(ch, '\n' | '\r' | '\t') {
            flush(&mut result, &mut part);
            if ch == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            result.push_str(if ch == '\t' { "<w:tab/>" } else { "<w:br/>" });
        } else {
            part.push(ch);
        }
    }
    flush(&mut result, &mut part);
    result
}
fn run(value: &OfficeRun) -> String {
    let font = xml(value.font_family.as_deref().unwrap_or("Arial"));
    let size = (value.size * 2.).round() as i64;
    format!("<w:r><w:rPr><w:rFonts w:ascii=\"{font}\" w:hAnsi=\"{font}\" w:eastAsia=\"{font}\" w:cs=\"{font}\"/><w:sz w:val=\"{size}\"/><w:szCs w:val=\"{size}\"/><w:color w:val=\"{}\"/>{}{}{}{}</w:rPr>{}</w:r>",rgb(value.color),if value.bold{"<w:b/><w:bCs/>"}else{""},if value.italic{"<w:i/><w:iCs/>"}else{""},if value.underline{"<w:u w:val=\"single\"/>"}else{""},if value.strike{"<w:strike/>"}else{""},content(&value.text))
}
fn paragraph(runs: &[OfficeRun], align: OfficeAlignment) -> String {
    format!(
        "<w:p><w:pPr><w:jc w:val=\"{}\"/><w:spacing w:after=\"120\"/></w:pPr>{}</w:p>",
        alignment(align),
        runs.iter().map(run).collect::<String>()
    )
}
fn table(table: &OfficeTable) -> String {
    let columns = table.rows[0].len();
    let width = ((table.bounds[2] - table.bounds[0]) * 20.)
        .round()
        .clamp(20., 31680.) as usize;
    let cell_width = (width / columns).max(1);
    let mut result =
        format!("<w:tbl><w:tblPr><w:tblW w:w=\"{width}\" w:type=\"dxa\"/><w:tblBorders>");
    for edge in ["top", "left", "bottom", "right", "insideH", "insideV"] {
        result.push_str(&format!(
            "<w:{edge} w:val=\"single\" w:sz=\"4\" w:color=\"CBD5E1\"/>"
        ));
    }
    result.push_str("</w:tblBorders><w:tblLayout w:type=\"fixed\"/></w:tblPr><w:tblGrid>");
    for _ in 0..columns {
        result.push_str(&format!("<w:gridCol w:w=\"{cell_width}\"/>"));
    }
    result.push_str("</w:tblGrid>");
    for row in &table.rows {
        result.push_str("<w:tr>");
        for cell in row {
            result.push_str(&format!(
                "<w:tc><w:tcPr><w:tcW w:w=\"{cell_width}\" w:type=\"dxa\"/></w:tcPr>{}</w:tc>",
                paragraph(&cell.runs, OfficeAlignment::Left)
            ));
        }
        result.push_str("</w:tr>");
    }
    result.push_str("</w:tbl>");
    result
}
pub(crate) fn export(
    document: &OfficeDocument,
    options: &OfficeExportOptions,
    report: &mut OfficeConversionReport,
) -> Result<Vec<u8>> {
    let mut package = Package::new(
        "word/document.xml",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
        &document.title,
    )?;
    let mut body=format!("{DECL}<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"{OFFICE_REL}\"><w:body>");
    report.finding("docx.flow_layout",None,None,"Text is emitted as editable paragraphs and tables in geometric top-to-bottom order. Original absolute positions, text threading, clipping and visual pagination are not reconstructed.");
    for (page_index, page) in document.pages.iter().enumerate() {
        let covered = covered(page, options);
        let mut blocks = page
            .text
            .iter()
            .enumerate()
            .filter(|(_, text)| !covered.contains(text.id.as_str()))
            .map(|(index, text)| (text.bounds[3], text.bounds[0], false, index))
            .chain(
                page.tables
                    .iter()
                    .enumerate()
                    .filter(|(_, table)| accepted(table, options))
                    .map(|(index, table)| (table.bounds[3], table.bounds[0], true, index)),
            )
            .collect::<Vec<_>>();
        blocks.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.total_cmp(&b.1)));
        for (_, _, is_table, index) in blocks {
            if is_table {
                body.push_str(&table(&page.tables[index]));
                report.tables += 1;
            } else {
                let text = &page.text[index];
                body.push_str(&paragraph(&text.runs, text.alignment));
                report.text_objects += 1;
                if text.rotation_degrees.rem_euclid(360.).abs() > 0.001 {
                    report.finding(
                        "docx.rotation_flattened",
                        Some(page_index),
                        Some(&text.id),
                        "Rotated source text is exported as an upright editable paragraph.",
                    );
                }
            }
        }
        let width = (page.width * 20.).round().clamp(1440., 31680.) as i64;
        let height = (page.height * 20.).round().clamp(1440., 31680.) as i64;
        if (width as f64 / 20. - page.width).abs() > 0.1
            || (height as f64 / 20. - page.height).abs() > 0.1
        {
            report.finding(
                "docx.page_size_clamped",
                Some(page_index),
                None,
                "The page size was bounded to Word's supported practical range (1–22 inches).",
            );
        }
        let section=format!("<w:sectPr><w:type w:val=\"nextPage\"/><w:pgSz w:w=\"{width}\" w:h=\"{height}\"/><w:pgMar w:top=\"360\" w:right=\"360\" w:bottom=\"360\" w:left=\"360\" w:header=\"0\" w:footer=\"0\" w:gutter=\"0\"/></w:sectPr>");
        if page_index + 1 == document.pages.len() {
            body.push_str(&section);
        } else {
            body.push_str(&format!("<w:p><w:pPr>{section}</w:pPr></w:p>"));
        }
    }
    body.push_str("</w:body></w:document>");
    package.add("word/document.xml", &body, None)?;
    package.add("word/_rels/document.xml.rels",&format!("{DECL}<Relationships xmlns=\"{REL_NS}\"><Relationship Id=\"rIdStyles\" Type=\"{OFFICE_REL}/styles\" Target=\"styles.xml\"/></Relationships>"),None)?;
    package.add("word/styles.xml",&format!("{DECL}<w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"Arial\" w:hAnsi=\"Arial\"/><w:sz w:val=\"24\"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after=\"120\"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/></w:style></w:styles>"),Some("application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"))?;
    package.finish()
}
