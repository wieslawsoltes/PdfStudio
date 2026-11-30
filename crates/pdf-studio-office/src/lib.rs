//! Editable Office Open XML export from explicit text and reviewed table models.
//! This crate never guesses original authoring structure, executes formulas,
//! downloads fonts, or embeds a PDF page as a substitute for editable content.
mod docx;
mod package;
mod pptx;
mod xlsx;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, thiserror::Error)]
pub enum OfficeError {
    #[error("invalid Office export model: {0}")]
    Invalid(String),
    #[error("Office export limit: {0}")]
    Limit(String),
    #[error(
        "no reviewed tables are available; review a table or explicitly allow geometric candidates"
    )]
    NoReviewedTables,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Zip(#[from] zip::result::ZipError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}
pub type Result<T> = std::result::Result<T, OfficeError>;
fn invalid(message: impl Into<String>) -> OfficeError {
    OfficeError::Invalid(message.into())
}
fn size() -> f64 {
    12.
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OfficeFormat {
    #[default]
    Docx,
    Xlsx,
    Pptx,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OfficeAlignment {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfficeRun {
    pub text: String,
    #[serde(default)]
    pub font_family: Option<String>,
    #[serde(default = "size")]
    pub size: f64,
    #[serde(default)]
    pub color: [f32; 3],
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub underline: bool,
    #[serde(default)]
    pub strike: bool,
}
impl Default for OfficeRun {
    fn default() -> Self {
        Self {
            text: String::new(),
            font_family: None,
            size: 12.,
            color: [0.; 3],
            bold: false,
            italic: false,
            underline: false,
            strike: false,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfficeText {
    pub id: String,
    pub bounds: [f64; 4],
    /// Counterclockwise rotation in PDF coordinates; OOXML conversion reverses
    /// its sign because Office uses a top-left origin.
    #[serde(default)]
    pub rotation_degrees: f64,
    pub runs: Vec<OfficeRun>,
    #[serde(default)]
    pub alignment: OfficeAlignment,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfficeCell {
    pub runs: Vec<OfficeRun>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfficeTable {
    pub id: String,
    pub bounds: [f64; 4],
    pub rows: Vec<Vec<OfficeCell>>,
    /// Occurrences represented by this table, excluded from duplicate text.
    #[serde(default)]
    pub source_ids: Vec<String>,
    #[serde(default)]
    pub reviewed: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfficeOmittedObject {
    pub id: String,
    pub kind: String,
    pub reason: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfficePage {
    pub width: f64,
    pub height: f64,
    #[serde(default)]
    pub text: Vec<OfficeText>,
    #[serde(default)]
    pub tables: Vec<OfficeTable>,
    #[serde(default)]
    pub omitted_objects: Vec<OfficeOmittedObject>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfficeDocument {
    pub title: String,
    pub pages: Vec<OfficePage>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OfficeExportOptions {
    pub allow_unreviewed_tables: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OfficeConversionFinding {
    pub code: String,
    pub severity: String,
    pub page: Option<usize>,
    pub source_id: Option<String>,
    pub message: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct OfficeConversionReport {
    pub format: OfficeFormat,
    pub pages: usize,
    pub text_objects: usize,
    pub tables: usize,
    pub omitted_objects: usize,
    pub findings: Vec<OfficeConversionFinding>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OfficeExport {
    pub bytes: Vec<u8>,
    pub mime_type: String,
    pub extension: String,
    pub report: OfficeConversionReport,
}
impl OfficeConversionReport {
    fn finding(
        &mut self,
        code: &str,
        page: Option<usize>,
        id: Option<&str>,
        message: impl Into<String>,
    ) {
        self.findings.push(OfficeConversionFinding {
            code: code.into(),
            severity: "review".into(),
            page,
            source_id: id.map(str::to_owned),
            message: message.into(),
        });
    }
}
fn xml_valid(text: &str) -> bool {
    text.chars().all(|ch| {
        matches!(ch, '\t' | '\n' | '\r')
            || (ch >= '\u{20}' && !matches!(ch, '\u{fffe}' | '\u{ffff}'))
    })
}
fn validate_text(text: &str) -> Result<()> {
    if !xml_valid(text) {
        return Err(invalid("text contains a character unavailable in XML 1.0"));
    }
    Ok(())
}
fn bounds(rect: [f64; 4]) -> Result<()> {
    if rect.iter().any(|v| !v.is_finite() || v.abs() > 1e7)
        || rect[2] <= rect[0]
        || rect[3] <= rect[1]
    {
        return Err(invalid(
            "text/table bounds must be finite, positive rectangles",
        ));
    }
    Ok(())
}
const MAX_SOURCE_BYTES: usize = 8 * 1024 * 1024;
const MAX_XML_WORK: usize = 64 * 1024 * 1024;
#[derive(Default)]
struct Budget {
    bytes: usize,
    xml_work: usize,
    runs: usize,
    objects: usize,
    cells: usize,
    references: usize,
}
impl Budget {
    fn text(&mut self, text: &str) -> Result<()> {
        self.bytes = self.bytes.saturating_add(text.len());
        if self.bytes > MAX_SOURCE_BYTES {
            return Err(OfficeError::Limit("source text and metadata bytes".into()));
        }
        validate_text(text)
    }
    fn xml(&mut self, bytes: usize) -> Result<()> {
        self.xml_work = self.xml_work.saturating_add(bytes);
        if self.xml_work > MAX_XML_WORK {
            return Err(OfficeError::Limit("estimated Open XML expansion".into()));
        }
        Ok(())
    }
    fn runs(&mut self, runs: &[OfficeRun]) -> Result<()> {
        self.runs = self.runs.saturating_add(runs.len());
        if self.runs > 100_000 {
            return Err(OfficeError::Limit("styled-run count".into()));
        }
        for run in runs {
            self.text(&run.text)?;
            if !run.size.is_finite()
                || !(1.0..=1000.0).contains(&run.size)
                || run
                    .color
                    .iter()
                    .any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
            {
                return Err(invalid("invalid text size or RGB color"));
            }
            let font_len = run.font_family.as_ref().map_or(0, String::len);
            if let Some(font) = &run.font_family {
                if font.len() > 256 {
                    return Err(OfficeError::Limit("font family name".into()));
                }
                self.text(font)?;
            }
            // Preflight worst-case escaping and paragraph/run expansion before
            // serializers allocate. A newline-heavy source must not amplify
            // a small input into an unbounded DrawingML paragraph stream.
            let newlines = run
                .text
                .bytes()
                .filter(|b| matches!(b, b'\n' | b'\r'))
                .count();
            self.xml(
                run.text
                    .len()
                    .saturating_mul(6)
                    .saturating_add(newlines.saturating_mul(256 + font_len * 24))
                    .saturating_add(font_len * 24)
                    .saturating_add(1200),
            )?;
        }
        Ok(())
    }
}
fn validate(document: &OfficeDocument) -> Result<()> {
    if document.pages.is_empty() || document.pages.len() > 512 {
        return Err(OfficeError::Limit("one to 512 source pages".into()));
    }
    if document.title.len() > 4096 {
        return Err(OfficeError::Limit("document title".into()));
    }
    let mut budget = Budget::default();
    budget.text(&document.title)?;
    for page in &document.pages {
        if !page.width.is_finite()
            || !page.height.is_finite()
            || page.width < 1.
            || page.height < 1.
            || page.width > 1e7
            || page.height > 1e7
        {
            return Err(invalid(
                "page dimensions must be finite and between 1 and 10000000 points",
            ));
        }
        budget.objects = budget
            .objects
            .saturating_add(page.text.len())
            .saturating_add(page.tables.len())
            .saturating_add(page.omitted_objects.len());
        if budget.objects > 50_000 {
            return Err(OfficeError::Limit("source occurrence count".into()));
        }
        budget.xml(8192)?;
        let mut ids = BTreeSet::new();
        for object in &page.text {
            if object.id.is_empty() || object.id.len() > 1024 || !ids.insert(object.id.as_str()) {
                return Err(invalid("text identities must be nonempty, unique within a page, and at most 1024 bytes"));
            }
            budget.text(&object.id)?;
            budget.xml(1500 + object.id.len() * 6)?;
            bounds(object.bounds)?;
            if !object.rotation_degrees.is_finite() {
                return Err(invalid("non-finite text rotation"));
            }
            budget.runs(&object.runs)?;
        }
        let mut table_ids = BTreeSet::new();
        for table in &page.tables {
            if table.id.is_empty() || table.id.len() > 1024 || !table_ids.insert(table.id.as_str())
            {
                return Err(invalid("table identities must be nonempty, unique within a page, and at most 1024 bytes"));
            }
            bounds(table.bounds)?;
            budget.text(&table.id)?;
            budget.xml(1500 + table.id.len() * 6)?;
            budget.references = budget.references.saturating_add(table.source_ids.len());
            if budget.references > 50_000 {
                return Err(OfficeError::Limit("table source identities".into()));
            }
            let mut table_sources = BTreeSet::new();
            for source in &table.source_ids {
                if source.len() > 1024
                    || !table_sources.insert(source.as_str())
                    || !ids.contains(source.as_str())
                {
                    return Err(invalid("table source identities must be unique and refer to text occurrences on the same page"));
                }
                budget.text(source)?;
            }
            if table.rows.is_empty()
                || table.rows[0].is_empty()
                || table.rows[0].len() > 16_384
                || table.rows.len() > 1_048_576
            {
                return Err(invalid("table requires a nonempty rectangular cell grid"));
            }
            let columns = table.rows[0].len();
            let count = table.rows.len().saturating_mul(columns);
            budget.cells = budget.cells.saturating_add(count);
            if budget.cells > 50_000 {
                return Err(OfficeError::Limit("table cell count".into()));
            }
            budget.xml(count.saturating_mul(800).saturating_add(columns * 64))?;
            for row in &table.rows {
                if row.len() != columns {
                    return Err(invalid(
                        "table rows must have the same column count; use explicit empty cells",
                    ));
                }
                for cell in row {
                    budget.runs(&cell.runs)?;
                }
            }
        }
        for object in &page.omitted_objects {
            for value in [&object.id, &object.kind, &object.reason] {
                if value.len() > 4096 {
                    return Err(OfficeError::Limit("omitted-object metadata".into()));
                }
                budget.text(value)?;
            }
        }
    }
    Ok(())
}
fn accepted(table: &OfficeTable, options: &OfficeExportOptions) -> bool {
    table.reviewed || options.allow_unreviewed_tables
}
fn covered<'a>(page: &'a OfficePage, options: &OfficeExportOptions) -> BTreeSet<&'a str> {
    page.tables
        .iter()
        .filter(|t| accepted(t, options))
        .flat_map(|t| t.source_ids.iter().map(String::as_str))
        .collect()
}
fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
fn rgb(color: [f32; 3]) -> String {
    color
        .iter()
        .map(|v| format!("{:02X}", (v * 255.).round() as u8))
        .collect()
}
fn alignment(value: OfficeAlignment) -> &'static str {
    match value {
        OfficeAlignment::Left => "left",
        OfficeAlignment::Center => "center",
        OfficeAlignment::Right => "right",
        OfficeAlignment::Justify => "both",
    }
}
fn emu(value: f64) -> i64 {
    (value * 12700.).round() as i64
}

pub fn export(
    document: &OfficeDocument,
    format: OfficeFormat,
    options: &OfficeExportOptions,
) -> Result<OfficeExport> {
    validate(document)?;
    for page in &document.pages {
        let mut sources = BTreeSet::new();
        for table in page.tables.iter().filter(|table| accepted(table, options)) {
            for id in &table.source_ids {
                if !sources.insert(id) {
                    return Err(invalid(
                        "accepted tables claim the same source text; select a nonoverlapping set",
                    ));
                }
            }
        }
    }
    let mut report = OfficeConversionReport {
        format,
        pages: document.pages.len(),
        ..Default::default()
    };
    report.finding("font.application_rendering",None,None,"Text remains editable. Fonts are named rather than embedded; Office may substitute unavailable fonts and recompute shaping or line breaks.");
    for (page_index, page) in document.pages.iter().enumerate() {
        for object in &page.omitted_objects {
            report.omitted_objects += 1;
            report.finding(
                "object.omitted",
                Some(page_index),
                Some(&object.id),
                format!("{}: {}", object.kind, object.reason),
            );
        }
        for table in &page.tables {
            if !table.reviewed && options.allow_unreviewed_tables {
                report.finding("table.geometric_candidate",Some(page_index),Some(&table.id),"An explicitly allowed geometric table candidate was exported; cell semantics and header roles still require review.");
            } else if !table.reviewed {
                report.finding("table.unreviewed",Some(page_index),Some(&table.id),"Unreviewed table candidate was not converted to table structure; available source text remains separate.");
            }
        }
    }
    let bytes = match format {
        OfficeFormat::Docx => docx::export(document, options, &mut report)?,
        OfficeFormat::Xlsx => xlsx::export(document, options, &mut report)?,
        OfficeFormat::Pptx => pptx::export(document, options, &mut report)?,
    };
    let (extension, mime_type) = match format {
        OfficeFormat::Docx => (
            "docx",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        ),
        OfficeFormat::Xlsx => (
            "xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ),
        OfficeFormat::Pptx => (
            "pptx",
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        ),
    };
    Ok(OfficeExport {
        bytes,
        mime_type: mime_type.into(),
        extension: extension.into(),
        report,
    })
}
