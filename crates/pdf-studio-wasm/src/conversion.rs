//! Editable Office exports use a bounded, explicit transport model. Geometric
//! table proposals are only promoted after the caller selects their identities.
use crate::{js_error, parse_json};
use pdf_studio_office::*;
use pdf_studio_pdf::{PageInfo, PdfEditor, PdfFontInfo, RichTextRun, TextAlignment, TextDirection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::result::Result;
use wasm_bindgen::prelude::*;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ConversionOptions {
    pub format: OfficeFormat,
    pub pages: Vec<usize>,
    pub reviewed_tables: Vec<TableSelection>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TableSelection {
    pub page: usize,
    pub id: String,
}
#[derive(Serialize)]
pub(crate) struct ConversionPreview {
    pages: Vec<usize>,
    text_objects: usize,
    omitted_objects: usize,
    tables: Vec<TablePreview>,
    warnings: Vec<String>,
}
#[derive(Serialize)]
struct TablePreview {
    page: usize,
    id: String,
    rows: usize,
    columns: usize,
    sample: Vec<Vec<String>>,
    reviewed: bool,
    evidence: Vec<String>,
    limitations: Vec<String>,
}

#[wasm_bindgen]
pub struct OfficeExportArtifact {
    export: OfficeExport,
}
#[wasm_bindgen]
impl OfficeExportArtifact {
    pub fn bytes(&self) -> Vec<u8> {
        self.export.bytes.clone()
    }
    #[wasm_bindgen(js_name = mimeType)]
    pub fn mime_type(&self) -> String {
        self.export.mime_type.clone()
    }
    pub fn extension(&self) -> String {
        self.export.extension.clone()
    }
    pub fn report(&self) -> Result<String, JsValue> {
        serde_json::to_string(&self.export.report).map_err(js_error)
    }
}
struct Geometry {
    crop: [f32; 4],
    unit: f64,
    rotation: i32,
}
impl Geometry {
    fn new(page: &PageInfo) -> Result<Self, String> {
        let crop = [
            page.crop_box[0].max(page.media_box[0]),
            page.crop_box[1].max(page.media_box[1]),
            page.crop_box[2].min(page.media_box[2]),
            page.crop_box[3].min(page.media_box[3]),
        ];
        let geometry = Self {
            crop,
            unit: f64::from(page.user_unit),
            rotation: page.rotation.rem_euclid(360),
        };
        let (width, height) = geometry.dimensions();
        if crop.iter().any(|value| !value.is_finite())
            || !geometry.unit.is_finite()
            || geometry.unit <= 0.
            || ![0, 90, 180, 270].contains(&geometry.rotation)
            || !width.is_finite()
            || !height.is_finite()
            || !(1.0..=1e7).contains(&width)
            || !(1.0..=1e7).contains(&height)
        {
            return Err("The visible page must have finite physical dimensions between 1 and 10,000,000 points.".into());
        }
        Ok(geometry)
    }
    fn raw_dimensions(&self) -> (f64, f64) {
        (
            (f64::from(self.crop[2]) - f64::from(self.crop[0])) * self.unit,
            (f64::from(self.crop[3]) - f64::from(self.crop[1])) * self.unit,
        )
    }
    fn dimensions(&self) -> (f64, f64) {
        let (w, h) = self.raw_dimensions();
        if self.rotation == 90 || self.rotation == 270 {
            (h, w)
        } else {
            (w, h)
        }
    }
    fn point(&self, x: f32, y: f32) -> (f64, f64) {
        let x = (f64::from(x) - f64::from(self.crop[0])) * self.unit;
        let y = (f64::from(y) - f64::from(self.crop[1])) * self.unit;
        let (w, h) = self.raw_dimensions();
        match self.rotation {
            90 => (y, w - x),
            180 => (w - x, h - y),
            270 => (h - y, x),
            _ => (x, y),
        }
    }
    fn bounds(&self, rect: [f32; 4]) -> [f64; 4] {
        let points = [
            self.point(rect[0], rect[1]),
            self.point(rect[0], rect[3]),
            self.point(rect[2], rect[1]),
            self.point(rect[2], rect[3]),
        ];
        points.iter().fold(
            [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ],
            |a, (x, y)| [a[0].min(*x), a[1].min(*y), a[2].max(*x), a[3].max(*y)],
        )
    }
    fn contains(&self, rect: [f32; 4]) -> bool {
        rect.iter().all(|value| value.is_finite())
            && rect[0] >= self.crop[0]
            && rect[1] >= self.crop[1]
            && rect[2] <= self.crop[2]
            && rect[3] <= self.crop[3]
    }
}
#[derive(Default)]
struct AdapterBudget {
    bytes: usize,
    runs: usize,
    cells: usize,
}
impl AdapterBudget {
    fn bytes(&mut self, count: usize) -> Result<(), String> {
        self.bytes = self
            .bytes
            .checked_add(count)
            .filter(|bytes| *bytes <= 8 * 1024 * 1024)
            .ok_or_else(|| "Office source text and metadata exceed 8 MiB.".to_owned())?;
        Ok(())
    }
    fn source_runs(&mut self, source: &[RichTextRun]) -> Result<(), String> {
        self.runs = self
            .runs
            .checked_add(source.len())
            .filter(|count| *count <= 100_000)
            .ok_or_else(|| "Office conversion exceeds 100,000 styled runs.".to_owned())?;
        for run in source {
            self.bytes(run.text.len() + run.font.as_ref().map_or(0, String::len))?;
        }
        Ok(())
    }
    fn cell_runs(&mut self, source: &[OfficeRun]) -> Result<(), String> {
        self.runs = self
            .runs
            .checked_add(source.len())
            .filter(|count| *count <= 100_000)
            .ok_or_else(|| "Office conversion exceeds 100,000 styled runs.".to_owned())?;
        for run in source {
            self.bytes(run.text.len() + run.font_family.as_ref().map_or(0, String::len))?;
        }
        Ok(())
    }
    fn table(&mut self, rows: usize, columns: usize) -> Result<(), String> {
        let count = rows
            .checked_mul(columns)
            .filter(|count| *count > 0)
            .ok_or_else(|| "Office table dimensions must be nonempty and bounded.".to_owned())?;
        self.cells = self
            .cells
            .checked_add(count)
            .filter(|cells| *cells <= 50_000)
            .ok_or_else(|| "Office conversion exceeds 50,000 table cells.".to_owned())?;
        Ok(())
    }
}
fn table_identity(table: &pdf_studio_pdf::TextTableCandidate, geometry: &Geometry) -> String {
    let mut digest = Sha256::new();
    digest.update(b"pdf-studio-office-table-v1");
    for value in [table.rows, table.columns] {
        digest.update((value as u64).to_be_bytes());
    }
    for value in geometry.bounds(table.bounds) {
        digest.update(value.to_bits().to_be_bytes());
    }
    for cell in &table.cells {
        digest.update((cell.row as u64).to_be_bytes());
        digest.update((cell.column as u64).to_be_bytes());
        digest.update((cell.text.len() as u64).to_be_bytes());
        digest.update(cell.text.as_bytes());
        for value in geometry.bounds(cell.bounds) {
            digest.update(value.to_bits().to_be_bytes());
        }
        digest.update((cell.targets.len() as u64).to_be_bytes());
        for target in &cell.targets {
            for value in [&target.id, &target.fingerprint] {
                digest.update((value.len() as u64).to_be_bytes());
                digest.update(value.as_bytes());
            }
        }
    }
    format!("table:{:x}", digest.finalize())
}
fn runs(source: &[RichTextRun], fonts: &HashMap<&str, &PdfFontInfo>, scale: f64) -> Vec<OfficeRun> {
    source
        .iter()
        .map(|run| {
            let font = run.font.as_deref().and_then(|name| fonts.get(name));
            OfficeRun {
                text: run.text.clone(),
                font_family: font.map(|font| font.family.clone()).or_else(|| {
                    run.font
                        .clone()
                        .filter(|name| !name.starts_with("pdf:") && !name.starts_with("embedded:"))
                }),
                size: (f64::from(run.size) * scale).clamp(1., 1000.),
                color: run.color,
                bold: run.weight >= 600,
                italic: run.italic,
                underline: run.underline,
                strike: run.strike,
            }
        })
        .collect()
}
pub(crate) fn prepare(
    editor: &PdfEditor,
    options: &ConversionOptions,
) -> Result<(OfficeDocument, ConversionPreview), String> {
    let info = editor.inspect().map_err(|e| e.to_string())?;
    let pages = if options.pages.is_empty() {
        (0..info.pages.len()).collect::<Vec<_>>()
    } else {
        options.pages.clone()
    };
    if pages.is_empty() || pages.len() > 512 || pages.iter().any(|page| *page >= info.pages.len()) {
        return Err("Choose one to 512 valid source PDF pages.".into());
    }
    if options.reviewed_tables.len() > 5000
        || options
            .reviewed_tables
            .iter()
            .any(|table| table.id.len() > 1024)
    {
        return Err("The reviewed-table selection exceeds its bounded size.".into());
    }
    let mut unique = BTreeSet::new();
    if pages.iter().any(|page| !unique.insert(*page)) {
        return Err("Each source page can occur only once in an Office export.".into());
    }
    let fonts = editor.fonts().map_err(|e| e.to_string())?;
    if fonts.len() > 50_000 || fonts.iter().any(|font| font.family.len() > 256) {
        return Err("Office font metadata exceeds its supported count or family-name size.".into());
    }
    let fonts = fonts
        .iter()
        .map(|font| (font.key.as_str(), font))
        .collect::<HashMap<_, _>>();
    let selected = options
        .reviewed_tables
        .iter()
        .map(|table| (table.page, table.id.as_str()))
        .collect::<BTreeSet<_>>();
    if selected.len() != options.reviewed_tables.len() {
        return Err("Each reviewed table can occur only once in an Office export.".into());
    }
    let mut matched = BTreeSet::new();
    let mut preview = ConversionPreview {
        pages: pages.clone(),
        text_objects: 0,
        omitted_objects: 0,
        tables: vec![],
        warnings: vec![],
    };
    let mut output = OfficeDocument {
        title: info
            .metadata
            .get("Title")
            .cloned()
            .unwrap_or_else(|| "Converted document".into()),
        pages: vec![],
    };
    if output.title.len() > 4096 {
        return Err("Office document titles are limited to 4096 bytes.".into());
    }
    let mut budget = AdapterBudget::default();
    budget.bytes(output.title.len())?;
    let mut total_objects = 0usize;
    for page_index in pages {
        let page = &info.pages[page_index];
        let geometry = Geometry::new(page)?;
        let (width, height) = geometry.dimensions();
        let objects = editor.objects(page_index).map_err(|e| e.to_string())?;
        total_objects = total_objects.saturating_add(objects.len());
        if total_objects > 50_000 {
            return Err("Office conversion exceeds 50,000 PDF paint occurrences.".into());
        }
        let mut converted = OfficePage {
            width,
            height,
            text: vec![],
            tables: vec![],
            omitted_objects: vec![],
        };
        for object in &objects {
            if !object.visible {
                continue;
            }
            if object.kind == "form" || object.kind == "group" {
                continue;
            }
            let bounds = geometry.bounds(object.bounds);
            budget.bytes(object.id.len() + object.kind.len())?;
            let outside_crop = !geometry.contains(object.bounds);
            let clipped = outside_crop || object.clipped;
            if object.kind != "text"
                || object.text.as_ref().is_none_or(|text| text.is_empty())
                || bounds[2] <= bounds[0]
                || bounds[3] <= bounds[1]
                || clipped
            {
                let reason = if clipped {
                    "The paint occurrence is clipped by the page or content clipping path; exporting its full text would restore hidden content."
                } else {
                    "This export reconstructs editable text and reviewed tables; this paint occurrence is not represented by the Office text model."
                };
                budget.bytes(reason.len())?;
                if clipped && object.kind == "text" && preview.warnings.len() < 1000 {
                    preview.warnings.push(format!("Page {}: clipped text occurrence {} was omitted; the editable export cannot safely reproduce its visible glyph subset.",page_index+1,object.id));
                }
                converted.omitted_objects.push(OfficeOmittedObject {
                    id: object.id.clone(),
                    kind: object.kind.clone(),
                    reason: reason.into(),
                });
                continue;
            }
            let matrix = object
                .text_frame_matrix
                .or(object.text_basis)
                .unwrap_or(object.matrix);
            let scale = geometry.unit * f64::from(matrix[2].hypot(matrix[3])).max(0.001);
            let fallback;
            let source = if object.text_runs.is_empty() {
                budget.bytes(object.text.as_ref().map_or(0, String::len))?;
                budget.runs = budget
                    .runs
                    .checked_add(1)
                    .filter(|count| *count <= 100_000)
                    .ok_or_else(|| "Office styled-run limit exceeded.".to_owned())?;
                fallback = vec![RichTextRun {
                    text: object.text.clone().unwrap_or_default(),
                    size: object.font_size.unwrap_or(12.),
                    color: object.fill.unwrap_or([0.; 3]),
                    ..Default::default()
                }];
                fallback.as_slice()
            } else {
                budget.source_runs(&object.text_runs)?;
                object.text_runs.as_slice()
            };
            let alignment = match object
                .text_frame
                .as_ref()
                .map(|frame| (frame.alignment, frame.direction))
            {
                Some((TextAlignment::Center, _)) => OfficeAlignment::Center,
                Some((TextAlignment::Right, _))
                | Some((TextAlignment::Start, TextDirection::Rtl))
                | Some((TextAlignment::End, TextDirection::Ltr)) => OfficeAlignment::Right,
                Some((TextAlignment::Justify, _)) => OfficeAlignment::Justify,
                _ => OfficeAlignment::Left,
            };
            if preview.warnings.len() < 1000
                && source.iter().any(|run| {
                    run.baseline_shift != 0. || run.letter_spacing != 0. || run.word_spacing != 0.
                })
            {
                preview.warnings.push(format!(
                    "Page {}: Office will recompute glyph spacing and baseline offsets for {}.",
                    page_index + 1,
                    object.id
                ));
            }
            if preview.warnings.len() < 1000 && !object.capabilities.reflow_text {
                preview.warnings.push(format!(
                    "Page {}: extracted Unicode for {} requires review against the PDF.",
                    page_index + 1,
                    object.id
                ));
            }
            if preview.warnings.len() < 1000
                && source
                    .iter()
                    .any(|run| !(1.0..=1000.0).contains(&(f64::from(run.size) * scale)))
            {
                preview.warnings.push(format!(
                    "Page {}: font sizes for {} are fitted to Office's supported range.",
                    page_index + 1,
                    object.id
                ));
            }
            converted.text.push(OfficeText {
                id: object.id.clone(),
                bounds,
                rotation_degrees: f64::from(matrix[1].atan2(matrix[0]).to_degrees())
                    - f64::from(geometry.rotation),
                runs: runs(source, &fonts, scale),
                alignment,
            });
        }
        let analysis = editor.analyze_text(page_index).map_err(|e| e.to_string())?;
        preview.warnings.extend(
            analysis
                .warnings
                .into_iter()
                .take(1000 - preview.warnings.len())
                .map(|w| format!("Page {}: {w}", page_index + 1)),
        );
        let text_by_id = converted
            .text
            .iter()
            .map(|text| (text.id.as_str(), text))
            .collect::<HashMap<_, _>>();
        for table in analysis.tables {
            if preview.tables.len() >= 5000 {
                return Err("Office conversion exceeds 5,000 proposed tables.".into());
            }
            if !geometry.contains(table.bounds)
                || table.cells.iter().any(|cell| {
                    cell.targets.is_empty()
                        || cell
                            .targets
                            .iter()
                            .any(|target| !text_by_id.contains_key(target.id.as_str()))
                })
            {
                if preview.warnings.len() < 1000 {
                    preview.warnings.push(format!("Page {}: a table candidate includes omitted or clipped text and was not reconstructed.",page_index+1));
                }
                continue;
            }
            budget.table(table.rows, table.columns)?;
            let table_id = table_identity(&table, &geometry);
            let reviewed = selected.contains(&(page_index, table_id.as_str()));
            if reviewed {
                matched.insert((page_index, table_id.clone()));
            }
            let mut rows = vec![vec![OfficeCell { runs: vec![] }; table.columns]; table.rows];
            let mut source_ids = BTreeSet::new();
            let mut populated = BTreeSet::new();
            for cell in &table.cells {
                if cell.row >= table.rows
                    || cell.column >= table.columns
                    || !populated.insert((cell.row, cell.column))
                {
                    return Err(
                        "A table candidate has invalid or duplicate cell coordinates.".into(),
                    );
                }
                let mut cell_runs = Vec::new();
                for target in &cell.targets {
                    if !source_ids.insert(target.id.clone()) {
                        return Err(
                            "A table candidate reuses a source occurrence across cells.".into()
                        );
                    }
                    let text = text_by_id.get(target.id.as_str()).ok_or_else(|| {
                        "A table source occurrence was omitted; analyze the page again.".to_owned()
                    })?;
                    budget.bytes(target.id.len())?;
                    budget.cell_runs(&text.runs)?;
                    cell_runs.extend(text.runs.clone());
                }
                rows[cell.row][cell.column] = OfficeCell { runs: cell_runs };
            }
            preview.tables.push(TablePreview {
                page: page_index,
                id: table_id.clone(),
                rows: table.rows,
                columns: table.columns,
                sample: rows
                    .iter()
                    .take(4)
                    .map(|row| {
                        row.iter()
                            .take(6)
                            .map(|cell| {
                                cell.runs
                                    .iter()
                                    .flat_map(|run| run.text.chars())
                                    .take(160)
                                    .collect()
                            })
                            .collect()
                    })
                    .collect(),
                reviewed,
                evidence: table.provenance.evidence,
                limitations: table.provenance.limitations,
            });
            converted.tables.push(OfficeTable {
                id: table_id,
                bounds: geometry.bounds(table.bounds),
                rows,
                source_ids: source_ids.into_iter().collect(),
                reviewed,
            });
        }
        preview.text_objects += converted.text.len();
        preview.omitted_objects += converted.omitted_objects.len();
        output.pages.push(converted);
    }
    if selected.len() != matched.len() {
        return Err(
            "A reviewed table no longer matches the source PDF. Analyze the document again.".into(),
        );
    }
    preview.warnings.truncate(1000);
    Ok((output, preview))
}
pub(crate) fn preview(editor: &PdfEditor, json: &str) -> Result<String, JsValue> {
    let options: ConversionOptions = parse_json(json, 1024 * 1024, "Office conversion options")?;
    let (_, preview) = prepare(editor, &options).map_err(js_error)?;
    serde_json::to_string(&preview).map_err(js_error)
}
pub(crate) fn export_document(
    editor: &PdfEditor,
    json: &str,
) -> Result<OfficeExportArtifact, JsValue> {
    let options: ConversionOptions = parse_json(json, 1024 * 1024, "Office conversion options")?;
    let (document, preview) = prepare(editor, &options).map_err(js_error)?;
    let mut export =
        export(&document, options.format, &OfficeExportOptions::default()).map_err(js_error)?;
    for warning in preview.warnings {
        export.report.findings.push(OfficeConversionFinding {
            code: "pdf.source_review".into(),
            severity: "review".into(),
            page: None,
            source_id: None,
            message: warning,
        });
    }
    Ok(OfficeExportArtifact { export })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn crop_rotation_and_user_units_use_office_physical_points() {
        let g = Geometry {
            crop: [10., 20., 110., 220.],
            unit: 2.,
            rotation: 90,
        };
        assert_eq!(g.dimensions(), (400., 200.));
        assert_eq!(g.point(10., 20.), (0., 200.));
        assert_eq!(g.bounds([10., 20., 30., 60.]), [0., 160., 80., 200.]);
        assert!(g.contains([10., 20., 30., 60.]));
        assert!(!g.contains([9., 20., 30., 60.]));
        assert!(!g.contains([10., 20., 30., 221.]));
        for (rotation, point, dimensions) in [
            (0, (0., 0.), (200., 400.)),
            (90, (0., 200.), (400., 200.)),
            (180, (200., 400.), (200., 400.)),
            (270, (400., 0.), (400., 200.)),
        ] {
            let geometry = Geometry { rotation, ..g };
            assert_eq!(geometry.point(10., 20.), point);
            assert_eq!(geometry.dimensions(), dimensions);
        }
    }
    #[test]
    fn adapter_budgets_reject_before_table_and_text_allocation() {
        let mut budget = AdapterBudget::default();
        assert!(budget.bytes(8 * 1024 * 1024).is_ok());
        assert!(budget.bytes(1).is_err());
        let mut budget = AdapterBudget::default();
        assert!(budget.table(usize::MAX, 2).is_err());
        assert!(budget.table(1000, 50).is_ok());
        assert!(budget.table(1, 1).is_err());
    }
    #[test]
    fn reviewed_table_identity_changes_with_content_geometry_and_source_fingerprint() {
        use pdf_studio_pdf::{
            ObjectTarget, TextCandidateProvenance, TextTableCandidate, TextTableCellCandidate,
        };
        let mut table = TextTableCandidate {
            id: "geometric:op:0".into(),
            rows: 1,
            columns: 1,
            bounds: [10., 20., 30., 60.],
            cells: vec![TextTableCellCandidate {
                row: 0,
                column: 0,
                targets: vec![ObjectTarget {
                    id: "op:0".into(),
                    fingerprint: "original".into(),
                }],
                bounds: [10., 20., 30., 60.],
                text: "Reviewed cell".into(),
            }],
            provenance: TextCandidateProvenance {
                algorithm: "test".into(),
                evidence: vec![],
                limitations: vec![],
                heuristic_score: 1.,
            },
        };
        let geometry = Geometry {
            crop: [0., 0., 100., 100.],
            unit: 1.,
            rotation: 0,
        };
        let original = table_identity(&table, &geometry);
        table.cells[0].text = "Changed cell".into();
        assert_ne!(original, table_identity(&table, &geometry));
        table.cells[0].text = "Reviewed cell".into();
        table.cells[0].targets[0].fingerprint = "changed".into();
        assert_ne!(original, table_identity(&table, &geometry));
        table.cells[0].targets[0].fingerprint = "original".into();
        assert_ne!(
            original,
            table_identity(
                &table,
                &Geometry {
                    rotation: 90,
                    ..geometry
                }
            )
        );
    }
}
