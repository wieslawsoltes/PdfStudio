use crate::package::{Package, DECL, OFFICE_REL, REL_NS};
use crate::{
    accepted, rgb, xml, OfficeConversionReport, OfficeDocument, OfficeError, OfficeExportOptions,
    OfficeRun, Result,
};
fn column(mut index: usize) -> String {
    let mut output = String::new();
    loop {
        output.insert(0, (b'A' + (index % 26) as u8) as char);
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    output
}
fn run(value: &OfficeRun) -> String {
    format!("<r><rPr><rFont val=\"{}\"/><sz val=\"{}\"/><color rgb=\"FF{}\"/>{}{}{}{}</rPr><t xml:space=\"preserve\">{}</t></r>",xml(value.font_family.as_deref().unwrap_or("Arial")),value.size.min(409.55),rgb(value.color),if value.bold{"<b/>"}else{""},if value.italic{"<i/>"}else{""},if value.underline{"<u/>"}else{""},if value.strike{"<strike/>"}else{""},xml(&value.text))
}
pub(crate) fn export(
    document: &OfficeDocument,
    options: &OfficeExportOptions,
    report: &mut OfficeConversionReport,
) -> Result<Vec<u8>> {
    let tables = document
        .pages
        .iter()
        .enumerate()
        .flat_map(|(page, p)| {
            p.tables
                .iter()
                .enumerate()
                .filter(|(_, t)| accepted(t, options))
                .map(move |(index, t)| (page, index, t))
        })
        .collect::<Vec<_>>();
    if tables.is_empty() {
        return Err(OfficeError::NoReviewedTables);
    }
    if tables.len() > 512 {
        return Err(OfficeError::Limit("workbook worksheet count".into()));
    }
    let mut package = Package::new(
        "xl/workbook.xml",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml",
        &document.title,
    )?;
    let mut workbook=format!("{DECL}<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"{OFFICE_REL}\"><sheets>");
    let mut relationships = format!("{DECL}<Relationships xmlns=\"{REL_NS}\">");
    report.finding("xlsx.literal_cells",None,None,"Each accepted table becomes an editable worksheet. Cells are literal rich strings; numeric types, formulas, merged cells and header semantics are not inferred.");
    for (sheet, (page, index, table)) in tables.iter().enumerate() {
        let id = sheet + 1;
        let rows = table.rows.len();
        let columns = table.rows[0].len();
        if table
            .rows
            .iter()
            .flatten()
            .flat_map(|cell| &cell.runs)
            .any(|run| run.size > 409.55)
        {
            report.finding(
                "xlsx.font_size_clamped",
                Some(*page),
                Some(&table.id),
                "Font sizes above Excel's 409.55-point limit were reduced to that limit.",
            );
        }
        workbook.push_str(&format!(
            "<sheet name=\"Page {} Table {}\" sheetId=\"{id}\" r:id=\"rId{id}\"/>",
            page + 1,
            index + 1
        ));
        relationships.push_str(&format!("<Relationship Id=\"rId{id}\" Type=\"{OFFICE_REL}/worksheet\" Target=\"worksheets/sheet{id}.xml\"/>"));
        let mut worksheet=format!("{DECL}<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><dimension ref=\"A1:{}{}\"/><sheetViews><sheetView workbookViewId=\"0\"/></sheetViews><sheetFormatPr defaultRowHeight=\"18\"/><cols><col min=\"1\" max=\"{columns}\" width=\"24\" customWidth=\"1\"/></cols><sheetData>",column(columns-1),rows);
        for (row_index, row) in table.rows.iter().enumerate() {
            let row_number = row_index + 1;
            worksheet.push_str(&format!("<row r=\"{row_number}\">"));
            for (cell_index, cell) in row.iter().enumerate() {
                if cell
                    .runs
                    .iter()
                    .map(|r| r.text.encode_utf16().count())
                    .sum::<usize>()
                    > 32767
                {
                    return Err(OfficeError::Limit(format!("worksheet {id}, cell {}{row_number} exceeds Excel's 32767 UTF-16 character limit",column(cell_index))));
                }
                worksheet.push_str(&format!(
                    "<c r=\"{}{row_number}\" s=\"1\" t=\"inlineStr\"><is>{}</is></c>",
                    column(cell_index),
                    cell.runs.iter().map(run).collect::<String>()
                ));
            }
            worksheet.push_str("</row>");
        }
        worksheet.push_str("</sheetData></worksheet>");
        package.add(
            &format!("xl/worksheets/sheet{id}.xml"),
            &worksheet,
            Some("application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"),
        )?;
        report.tables += 1;
    }
    for (index, page) in document.pages.iter().enumerate() {
        let covered = crate::covered(page, options);
        let outside = page
            .text
            .iter()
            .filter(|t| !covered.contains(t.id.as_str()))
            .count();
        if outside > 0 {
            report.omitted_objects += outside;
            report.finding("xlsx.non_table_text_omitted",Some(index),None,format!("{outside} text occurrences outside accepted tables are not represented in this workbook."));
        }
    }
    workbook.push_str("</sheets></workbook>");
    relationships.push_str(&format!("<Relationship Id=\"rIdStyles\" Type=\"{OFFICE_REL}/styles\" Target=\"styles.xml\"/></Relationships>"));
    package.add("xl/workbook.xml", &workbook, None)?;
    package.add("xl/_rels/workbook.xml.rels", &relationships, None)?;
    package.add("xl/styles.xml",&format!("{DECL}<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><fonts count=\"1\"><font><sz val=\"12\"/><name val=\"Arial\"/></font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs><cellXfs count=\"2\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyAlignment=\"1\"><alignment vertical=\"top\" wrapText=\"1\"/></xf></cellXfs><cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>"),Some("application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"))?;
    package.finish()
}
