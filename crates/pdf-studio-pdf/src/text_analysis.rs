//! Reviewable geometric text candidates. PDF paint order, visual alignment and
//! explicit rich-frame metadata are reported separately from inferred semantics.
use crate::{objects, CMapRegistry, ObjectTarget, PageObject, Rect, Result};
use lopdf::{Document, ObjectId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TextAnalysisSource {
    pub target: ObjectTarget,
    pub paint_index: usize,
    pub text: String,
    pub bounds: Rect,
    pub matrix: [f32; 6],
    pub font_size: Option<f32>,
    pub exact_unicode: bool,
    pub has_authored_frame: bool,
    pub visible: bool,
    pub clipped: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TextCandidateProvenance {
    pub algorithm: String,
    pub evidence: Vec<String>,
    pub limitations: Vec<String>,
    /// Deterministic evidence score, not a calibrated semantic probability.
    pub heuristic_score: f32,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TextParagraphCandidate {
    pub id: String,
    pub targets: Vec<ObjectTarget>,
    pub bounds: Rect,
    pub text: String,
    pub provenance: TextCandidateProvenance,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TextTableCellCandidate {
    pub row: usize,
    pub column: usize,
    pub targets: Vec<ObjectTarget>,
    pub bounds: Rect,
    pub text: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TextTableCandidate {
    pub id: String,
    pub rows: usize,
    pub columns: usize,
    pub bounds: Rect,
    pub cells: Vec<TextTableCellCandidate>,
    pub provenance: TextCandidateProvenance,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TextReadingOrderCandidate {
    pub id: String,
    pub targets: Vec<ObjectTarget>,
    pub provenance: TextCandidateProvenance,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TextPageAnalysis {
    pub page: usize,
    pub sources: Vec<TextAnalysisSource>,
    pub paragraphs: Vec<TextParagraphCandidate>,
    pub tables: Vec<TextTableCandidate>,
    pub reading_orders: Vec<TextReadingOrderCandidate>,
    pub warnings: Vec<String>,
}
fn target(object: &PageObject) -> ObjectTarget {
    ObjectTarget {
        id: object.id.clone(),
        fingerprint: object.fingerprint.clone(),
    }
}
fn union(a: Rect, b: Rect) -> Rect {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}
fn center_y(object: &PageObject) -> f32 {
    (object.bounds[1] + object.bounds[3]) / 2.
}
fn height(object: &PageObject) -> f32 {
    object
        .font_size
        .unwrap_or(object.bounds[3] - object.bounds[1])
        .max(1.)
}
fn horizontal(object: &PageObject) -> bool {
    let m = object
        .text_frame_matrix
        .or(object.text_basis)
        .unwrap_or(object.matrix);
    m[0].abs() > 1e-6 && m[1].abs() / m[0].abs() < 0.05 && m[2].abs() / m[3].abs().max(1e-6) < 0.05
}
fn join(objects: &[&PageObject], separator: &str) -> String {
    objects
        .iter()
        .map(|o| o.text.as_deref().unwrap_or(""))
        .collect::<Vec<_>>()
        .join(separator)
}

pub(crate) fn analyze(
    doc: &Document,
    page_id: ObjectId,
    page: usize,
    limit: usize,
    cmaps: &CMapRegistry,
) -> Result<TextPageAnalysis> {
    let inventory = objects::inspect(doc, page_id, limit, cmaps)?;
    let sources = inventory
        .iter()
        .enumerate()
        .filter(|(_, object)| object.kind == "text")
        .map(|(paint_index, object)| TextAnalysisSource {
            target: target(object),
            paint_index,
            text: object.text.clone().unwrap_or_default(),
            bounds: object.bounds,
            matrix: object
                .text_frame_matrix
                .or(object.text_basis)
                .unwrap_or(object.matrix),
            font_size: object.font_size,
            exact_unicode: object.capabilities.reflow_text,
            has_authored_frame: object.text_frame.is_some(),
            visible: object.visible,
            clipped: object.clipped,
        })
        .collect::<Vec<_>>();
    let mut output = TextPageAnalysis {
        page,
        sources,
        paragraphs: vec![],
        tables: vec![],
        reading_orders: vec![],
        warnings: vec![],
    };
    let mut text = inventory
        .iter()
        .filter(|object| {
            object.kind == "text"
                && object.visible
                && !object.clipped
                && object
                    .text
                    .as_ref()
                    .is_some_and(|text| !text.trim().is_empty())
        })
        .collect::<Vec<_>>();
    let clipped_count = output
        .sources
        .iter()
        .filter(|source| source.clipped)
        .count();
    if clipped_count > 0 {
        output.warnings.push(format!("{clipped_count} text occurrences are clipped or use a nonrectangular clipping region; their full logical source is excluded from paragraph/table inference."));
    }
    if text.len() > 10000 {
        return Err(crate::PdfError::Limit(
            "text-analysis occurrence count".into(),
        ));
    }
    text.sort_by(|a, b| {
        center_y(b)
            .total_cmp(&center_y(a))
            .then_with(|| a.bounds[0].total_cmp(&b.bounds[0]))
            .then_with(|| a.id.cmp(&b.id))
    });
    let excluded = text.iter().filter(|o| !horizontal(o)).count();
    if excluded > 0 {
        output.warnings.push(format!("{excluded} rotated/skewed text occurrences are included in source provenance but excluded from horizontal paragraph/table grouping."));
    }
    let mut rows: Vec<Vec<&PageObject>> = vec![];
    for object in text.iter().copied().filter(|object| horizontal(object)) {
        if let Some(row) = rows.last_mut().filter(|row| {
            (center_y(row[0]) - center_y(object)).abs() <= height(row[0]).min(height(object)) * 0.35
        }) {
            row.push(object);
        } else {
            rows.push(vec![object]);
        }
    }
    for row in &mut rows {
        row.sort_by(|a, b| {
            a.bounds[0]
                .total_cmp(&b.bounds[0])
                .then_with(|| a.id.cmp(&b.id))
        });
    }
    if !text.is_empty() {
        let targets = rows
            .iter()
            .flat_map(|row| row.iter().map(|o| target(o)))
            .chain(text.iter().filter(|o| !horizontal(o)).map(|o| target(o)))
            .collect();
        output.reading_orders.push(TextReadingOrderCandidate { id: "geometric-row-order".into(), targets,
            provenance: TextCandidateProvenance { algorithm: "visual_rows_then_left_to_right_v1".into(),
                evidence: vec!["Grouped horizontal paint bounds by vertical center, then sorted each row by its left edge.".into()],
                limitations: vec!["This is a geometric proposal, not authored logical reading order.".into(), "Columns, RTL passages, footnotes, captions and floating text require review.".into()],
                heuristic_score: 0.45 } });
        output.reading_orders.push(TextReadingOrderCandidate { id: "original-paint-order".into(),
            targets: inventory.iter().filter(|o| o.kind == "text" && o.visible).map(target).collect(),
            provenance: TextCandidateProvenance { algorithm: "pdf_paint_order_v1".into(),
                evidence: vec!["Original depth-first content paint order is preserved exactly.".into()],
                limitations: vec!["Paint order does not establish logical reading order or accessibility conformance.".into()], heuristic_score: 0.3 } });
    }
    // Repeated, non-overlapping cell starts supply stronger table evidence than
    // a single aligned row. Neither spanning cells nor headers are invented.
    let mut table_rows = std::collections::BTreeSet::new();
    let mut index = 0;
    while index < rows.len() {
        let reference = &rows[index];
        let count = reference.len();
        let separated = count >= 2
            && count <= 32
            && reference
                .windows(2)
                .all(|pair| pair[1].bounds[0] - pair[0].bounds[2] > height(pair[0]) * 0.6);
        if !separated {
            index += 1;
            continue;
        }
        let tolerance = reference
            .iter()
            .map(|o| height(o))
            .fold(f32::INFINITY, f32::min)
            * 0.6;
        let mut end = index + 1;
        while end < rows.len()
            && rows[end].len() == count
            && center_y(rows[end - 1][0]) - center_y(rows[end][0]) <= height(rows[end - 1][0]) * 3.
            && rows[end]
                .iter()
                .zip(reference)
                .all(|(cell, anchor)| (cell.bounds[0] - anchor.bounds[0]).abs() <= tolerance)
            && rows[end]
                .windows(2)
                .all(|pair| pair[0].bounds[2] < pair[1].bounds[0])
        {
            end += 1;
        }
        if end - index < 2 {
            index += 1;
            continue;
        }
        let mut cells = vec![];
        let mut bounds = reference[0].bounds;
        for (row_index, row) in rows[index..end].iter().enumerate() {
            table_rows.insert(index + row_index);
            for (column, object) in row.iter().enumerate() {
                bounds = union(bounds, object.bounds);
                cells.push(TextTableCellCandidate {
                    row: row_index,
                    column,
                    targets: vec![target(object)],
                    bounds: object.bounds,
                    text: object.text.clone().unwrap_or_default(),
                });
            }
        }
        output.tables.push(TextTableCandidate { id: format!("table:{}", reference[0].id), rows: end - index, columns: count, bounds, cells,
            provenance: TextCandidateProvenance { algorithm: "repeated_nonoverlapping_column_starts_v1".into(),
                evidence: vec![format!("{} adjacent visual rows repeat {} aligned, non-overlapping cell starts within {:.2} PDF units.", end - index, count, tolerance)],
                limitations: vec!["Parallel text columns can resemble a table; confirm before assigning table semantics.".into(), "Cell spans, headers and data types are not inferred.".into()],
                heuristic_score: (0.5 + (end - index).min(5) as f32 * 0.06).min(0.8) } });
        index = end;
    }
    let mut paragraph_rows: Vec<Vec<&PageObject>> = vec![];
    for (row_index, row) in rows.iter().enumerate() {
        if table_rows.contains(&row_index) {
            continue;
        }
        let mut line = vec![];
        for &object in row {
            if line.last().is_some_and(|previous: &&PageObject| {
                object.bounds[0] - previous.bounds[2] > height(previous) * 1.5
            }) {
                paragraph_rows.push(line);
                line = vec![];
            }
            line.push(object);
        }
        if !line.is_empty() {
            paragraph_rows.push(line);
        }
    }
    let mut groups: Vec<Vec<Vec<&PageObject>>> = vec![];
    for row in paragraph_rows {
        let compatible = groups.last().is_some_and(|group| {
            let previous = group.last().unwrap();
            (previous[0].bounds[0] - row[0].bounds[0]).abs() <= height(row[0]) * 0.6
                && center_y(previous[0]) > center_y(row[0])
                && center_y(previous[0]) - center_y(row[0]) <= height(previous[0]) * 1.8
                && (height(previous[0]) - height(row[0])).abs() <= height(previous[0]) * 0.25
                && previous[0].parent_id == row[0].parent_id
        });
        if compatible {
            groups.last_mut().unwrap().push(row);
        } else {
            groups.push(vec![row]);
        }
    }
    for group in groups {
        let first = group[0][0];
        let members = group.iter().flatten().copied().collect::<Vec<_>>();
        let bounds = members
            .iter()
            .fold(first.bounds, |bounds, object| union(bounds, object.bounds));
        output.paragraphs.push(TextParagraphCandidate { id: format!("paragraph:{}", first.id), targets: members.iter().map(|o| target(o)).collect(), bounds,
            text: group.iter().map(|row| join(row, " ")).collect::<Vec<_>>().join("\n"),
            provenance: TextCandidateProvenance { algorithm: "aligned_visual_lines_v1".into(),
                evidence: vec![format!("{} visual lines have nearby baselines, similar type sizes and aligned left edges.", group.len()), format!("{} original paint occurrences retain their identities and affine matrices in sources.", members.len())],
                limitations: vec!["Inserted spaces and newlines are preview separators, not recovered authoring characters.".into(), "Paragraph and column boundaries require confirmation; original PDF content is not modified by this analysis.".into()],
                heuristic_score: if group.len() > 1 {0.65} else if first.text_frame.is_some() {0.9} else {0.4} } });
    }
    if output.sources.iter().any(|source| !source.exact_unicode) {
        output.warnings.push("Some Unicode text is incomplete or lacks a reusable font mapping; inspect source capability reasons before editing.".into());
    }
    Ok(output)
}
