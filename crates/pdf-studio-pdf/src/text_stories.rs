//! Multi-frame text flow. Every frame is laid out before any mutation. Source
//! offsets are UTF-8 byte boundaries, and overset source is kept in the catalog.
use crate::text_layout::{
    RichTextRun, TextAlignment, TextDirection, TextFrame, TextLayout, TextOrientation,
    TextOverflow, TextStoryLink, WritingMode,
};
use crate::{
    error::invalid,
    font::{self, FontState},
    objects, pages, text_layout, EditOutcome, ObjectEdit, ObjectTarget, PdfError, Rect, Result,
};
use lopdf::{Dictionary, Document, Stream};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const MAX_FRAMES: usize = 128;
const MAX_STORIES: usize = 256;
const CATALOG_KEY: &[u8] = b"PdfStudioTextStories";
const IDENTITY: [f32; 6] = [1., 0., 0., 1., 0., 0.];
fn line_spacing() -> f32 {
    1.2
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum StoryOverflow {
    #[default]
    Error,
    KeepOverset,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextStoryFrame {
    pub page: usize,
    pub rect: Rect,
    #[serde(default)]
    pub matrix: Option<[f32; 6]>,
    #[serde(default)]
    pub target: Option<ObjectTarget>,
    /// Source page of a target being moved; omitted means the destination page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_page: Option<usize>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextStory {
    pub id: String,
    pub runs: Vec<RichTextRun>,
    pub frames: Vec<TextStoryFrame>,
    #[serde(default)]
    pub alignment: TextAlignment,
    #[serde(default)]
    pub direction: TextDirection,
    #[serde(default)]
    pub writing_mode: WritingMode,
    #[serde(default)]
    pub text_orientation: TextOrientation,
    #[serde(default = "line_spacing")]
    pub line_spacing: f32,
    #[serde(default)]
    pub paragraph_spacing: f32,
    #[serde(default)]
    pub overflow: StoryOverflow,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TextStoryFrameLayout {
    pub index: usize,
    pub page: usize,
    pub source_start: usize,
    pub source_end: usize,
    pub matrix: [f32; 6],
    pub target: Option<ObjectTarget>,
    pub target_page: usize,
    pub frame: TextFrame,
    pub layout: TextLayout,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TextStoryLayout {
    pub id: String,
    pub frames: Vec<TextStoryFrameLayout>,
    pub source_length: usize,
    pub overset_start: usize,
    pub overset_text: String,
    pub complete: bool,
    pub warnings: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StoredTextStory {
    pub story: TextStory,
    pub missing_frames: Vec<usize>,
    pub ambiguous_frames: Vec<usize>,
    pub warnings: Vec<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    stories: Vec<TextStory>,
}

fn validate_matrix(matrix: [f32; 6]) -> Result<()> {
    if matrix
        .iter()
        .any(|v| !v.is_finite() || v.abs() > 10_000_000.)
        || (matrix[0] * matrix[3] - matrix[1] * matrix[2]).abs() < 1e-8
    {
        return Err(invalid(
            "text story frame requires a finite, non-singular affine matrix",
        ));
    }
    Ok(())
}
fn slice_runs(runs: &[RichTextRun], start: usize, end: usize) -> Result<Vec<RichTextRun>> {
    let mut offset = 0;
    let mut result = vec![];
    for run in runs {
        let from = start.saturating_sub(offset).min(run.text.len());
        let to = end.saturating_sub(offset).min(run.text.len());
        if from < to {
            let mut part = run.clone();
            part.text = run
                .text
                .get(from..to)
                .ok_or_else(|| invalid("story split is not a UTF-8 boundary"))?
                .into();
            result.push(part);
        }
        offset += run.text.len();
    }
    if result.is_empty() {
        let mut run = runs
            .first()
            .cloned()
            .ok_or_else(|| invalid("text story needs at least one run"))?;
        run.text.clear();
        result.push(run);
    }
    Ok(result)
}
fn frame_for(
    story: &TextStory,
    source: &str,
    index: usize,
    start: usize,
    end: usize,
) -> Result<TextFrame> {
    let initial_direction = if story.direction == TextDirection::Auto && start > 0 {
        let paragraph_start = source[..start]
            .char_indices()
            .rev()
            .find(|(_, ch)| matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
            .map_or(0, |(offset, ch)| offset + ch.len_utf8());
        let paragraph_end = source[start..]
            .char_indices()
            .find(|(_, ch)| matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
            .map_or(source.len(), |(offset, _)| start + offset);
        (paragraph_start < start).then(|| {
            if unicode_bidi::ParagraphBidiInfo::new(&source[paragraph_start..paragraph_end], None)
                .paragraph_level
                .is_rtl()
            {
                TextDirection::Rtl
            } else {
                TextDirection::Ltr
            }
        })
    } else {
        None
    };
    Ok(TextFrame {
        rect: story.frames[index].rect,
        runs: slice_runs(&story.runs, start, end)?,
        alignment: story.alignment,
        direction: story.direction,
        writing_mode: story.writing_mode,
        text_orientation: story.text_orientation,
        line_spacing: story.line_spacing,
        paragraph_spacing: story.paragraph_spacing,
        overflow: TextOverflow::Clip,
        story_link: Some(TextStoryLink {
            story_id: story.id.clone(),
            frame_index: index,
            frame_count: story.frames.len(),
            source_start: start,
            source_end: end,
            initial_direction,
        }),
    })
}
fn fits(bounds: Rect, rect: Rect) -> bool {
    bounds[0] >= rect[0] - 0.001
        && bounds[1] >= rect[1] - 0.001
        && bounds[2] <= rect[2] + 0.001
        && bounds[3] <= rect[3] + 0.001
}

pub(crate) fn layout(
    doc: &Document,
    fonts: &FontState,
    story: &TextStory,
    limit: usize,
    max_pages: usize,
) -> Result<TextStoryLayout> {
    if story.id.trim().is_empty() || story.id.len() > 128 || story.id.chars().any(char::is_control)
    {
        return Err(invalid("story id must be one to 128 non-control bytes"));
    }
    if story.frames.is_empty() || story.frames.len() > MAX_FRAMES {
        return Err(PdfError::Limit(
            "text story requires one to 128 frames".into(),
        ));
    }
    if story.runs.is_empty()
        || story.runs.len() > 1024
        || story
            .runs
            .iter()
            .map(|run| run.text.len())
            .try_fold(0usize, |total, bytes| total.checked_add(bytes))
            .is_none_or(|total| total > crate::util::MAX_TEXT)
    {
        return Err(PdfError::Limit(
            "text story source bytes or styled-run count".into(),
        ));
    }
    text_layout::validate(&TextFrame {
        rect: story.frames[0].rect,
        runs: story.runs.clone(),
        alignment: story.alignment,
        direction: story.direction,
        writing_mode: story.writing_mode,
        text_orientation: story.text_orientation,
        line_spacing: story.line_spacing,
        paragraph_spacing: story.paragraph_spacing,
        overflow: TextOverflow::Clip,
        story_link: None,
    })?;
    let page_ids = pages::list(doc, max_pages)?;
    let source = story
        .runs
        .iter()
        .map(|run| run.text.as_str())
        .collect::<String>();
    crate::util::validate_text(&source)?;
    let mut inventory = BTreeMap::new();
    let mut selected = BTreeSet::new();
    let mut output = TextStoryLayout {
        id: story.id.clone(),
        frames: vec![],
        source_length: source.len(),
        overset_start: 0,
        overset_text: String::new(),
        complete: false,
        warnings: vec![],
    };
    let mut offset = 0usize;
    let mut work = 0usize;
    for (index, slot) in story.frames.iter().enumerate() {
        page_ids
            .get(slot.page)
            .ok_or_else(|| PdfError::NotFound(format!("page {}", slot.page)))?;
        let target_page = slot.target_page.unwrap_or(slot.page);
        let page = *page_ids
            .get(target_page)
            .ok_or_else(|| PdfError::NotFound(format!("target page {target_page}")))?;
        let mut matrix = slot.matrix.unwrap_or(IDENTITY);
        if let Some(target) = &slot.target {
            if !selected.insert((target_page, target.id.clone())) {
                return Err(invalid(
                    "story frames must target distinct paint occurrences",
                ));
            }
            if !inventory.contains_key(&target_page) {
                inventory.insert(
                    target_page,
                    objects::inspect(doc, page, limit, &fonts.cmaps)?,
                );
            }
            let object = inventory[&target_page]
                .iter()
                .find(|object| object.id == target.id)
                .ok_or_else(|| PdfError::NotFound(format!("story frame object {}", target.id)))?;
            if object.fingerprint != target.fingerprint {
                return Err(invalid(
                    "story frame fingerprint is stale; inspect the document again",
                ));
            }
            if target_page != slot.page && !object.capabilities.delete {
                return Err(PdfError::Unsupported(
                    "moving a story frame requires safely removable source paint".into(),
                ));
            }
            if !object.capabilities.reflow_text {
                return Err(PdfError::Unsupported(
                    object
                        .unsupported_reason
                        .clone()
                        .unwrap_or_else(|| "story frame target cannot be reflowed exactly".into()),
                ));
            }
            if slot.matrix.is_none() {
                matrix = object.text_frame_matrix.unwrap_or(IDENTITY);
            }
        }
        validate_matrix(matrix)?;
        work = work.saturating_add(source.len() - offset);
        if work > 16 * 1024 * 1024 {
            return Err(PdfError::Limit("linked story layout work".into()));
        }
        let trial = frame_for(story, &source, index, offset, source.len())?;
        let measured = text_layout::layout(doc, fonts, &trial, limit)?;
        let mut consumed = 0;
        for line in &measured.lines {
            if !fits(line.bounds, trial.rect) {
                break;
            }
            consumed = line.source_end;
        }
        let end = offset
            .checked_add(consumed)
            .ok_or_else(|| invalid("story offset overflow"))?
            .min(source.len());
        let mut frame = frame_for(story, &source, index, offset, end)?;
        let layout = text_layout::layout(doc, fonts, &frame, limit)?;
        // A linked frame has no invisible painted overflow. Any source beyond
        // its consumed range is recorded in the next frame or the manifest.
        frame.overflow = TextOverflow::Clip;
        output.warnings.extend(layout.warnings.iter().cloned());
        if end == offset && offset < source.len() {
            output.warnings.push(format!(
                "Frame {} fits no complete text line; flow continues to the next frame.",
                index + 1
            ));
        }
        output.frames.push(TextStoryFrameLayout {
            index,
            page: slot.page,
            source_start: offset,
            source_end: end,
            matrix,
            target: slot.target.clone(),
            target_page,
            frame,
            layout,
        });
        offset = end;
    }
    output.overset_start = offset;
    output.overset_text = source[offset..].into();
    output.complete = offset == source.len();
    if !output.complete {
        output.warnings.push(format!(
            "{} UTF-8 source bytes remain overset and are retained in the story.",
            source.len() - offset
        ));
    }
    output.warnings.sort();
    output.warnings.dedup();
    Ok(output)
}

fn load(doc: &Document, limit: usize) -> Result<Vec<TextStory>> {
    let Ok(value) = doc.catalog()?.get(CATALOG_KEY) else {
        return Ok(vec![]);
    };
    let bytes = crate::util::resolve(doc, value)?
        .as_stream()?
        .get_plain_content_with_limit(limit)?;
    let manifest: Manifest = serde_json::from_slice(&bytes)?;
    if manifest.version != 1 {
        return Err(PdfError::Unsupported(
            "unknown text-story manifest version".into(),
        ));
    }
    if manifest.stories.len() > MAX_STORIES {
        return Err(PdfError::Limit("stored text-story count".into()));
    }
    if manifest.stories.iter().any(|story| {
        story.frames.is_empty()
            || story.frames.len() > MAX_FRAMES
            || story.runs.is_empty()
            || story.runs.len() > 1024
            || story.id.len() > 128
    }) {
        return Err(PdfError::Limit(
            "stored text-story frame, run or identity count".into(),
        ));
    }
    Ok(manifest.stories)
}
fn persist(
    doc: &mut Document,
    story: TextStory,
    font_resources: Vec<lopdf::ObjectId>,
    limit: usize,
) -> Result<()> {
    let mut stories = load(doc, limit)?;
    if let Some(existing) = stories.iter_mut().find(|value| value.id == story.id) {
        *existing = story;
    } else {
        if stories.len() >= MAX_STORIES {
            return Err(PdfError::Limit("stored text-story count".into()));
        }
        stories.push(story);
    }
    let used_fonts = stories
        .iter()
        .flat_map(|story| story.runs.iter().filter_map(|run| run.font.clone()))
        .collect::<BTreeSet<_>>();
    let bytes = serde_json::to_vec(&Manifest {
        version: 1,
        stories,
    })?;
    if bytes.len() > limit {
        return Err(PdfError::Limit("text story manifest bytes".into()));
    }
    let mut dictionary = Dictionary::new();
    let mut retained = doc
        .catalog()?
        .get(CATALOG_KEY)
        .ok()
        .and_then(|value| crate::util::resolve(doc, value).ok())
        .and_then(|value| value.as_stream().ok())
        .and_then(|stream| stream.dict.get(b"PdfStudioStoryFonts").ok())
        .and_then(|value| value.as_array().ok())
        .cloned()
        .unwrap_or_default();
    retained.extend(font_resources.into_iter().map(lopdf::Object::Reference));
    let retained = retained
        .into_iter()
        .filter_map(|value| value.as_reference().ok())
        .filter(|id| {
            doc.get_dictionary(*id)
                .ok()
                .and_then(|font| font.get(b"PdfStudioFontKey").ok())
                .and_then(|value| value.as_str().ok())
                .is_some_and(|key| used_fonts.contains(String::from_utf8_lossy(key).as_ref()))
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(lopdf::Object::Reference)
        .collect::<Vec<_>>();
    // Keep fonts needed only by overset source reachable during dirty-save pruning.
    dictionary.set("PdfStudioStoryFonts", retained);
    let mut stream = Stream::new(dictionary, bytes);
    stream.compress()?;
    let id = doc.add_object(stream);
    let root = doc.trailer.get(b"Root")?.as_reference()?;
    doc.get_dictionary_mut(root)?.set(CATALOG_KEY, id);
    Ok(())
}

/// Runs within the editor's cloned-document command transaction. Preflight is
/// complete before the first content change, including stale-target checks.
pub(crate) fn apply(
    doc: &mut Document,
    fonts: &mut FontState,
    story: &TextStory,
    limit: usize,
    max_pages: usize,
) -> Result<EditOutcome> {
    let plan = layout(doc, fonts, story, limit, max_pages)?;
    if !plan.complete && story.overflow == StoryOverflow::Error {
        return Err(invalid("text story has overset source; add a frame, enlarge a frame, or explicitly keep overset"));
    }
    let page_ids = pages::list(doc, max_pages)?;
    let mut order = vec![];
    let mut selected = BTreeSet::new();
    let mut inventories = BTreeMap::new();
    for (page, id) in page_ids.iter().enumerate() {
        inventories.insert(page, objects::inspect(doc, *id, limit, &fonts.cmaps)?);
    }
    for frame in &plan.frames {
        if let Some(target) = &frame.target {
            let rank = inventories[&frame.target_page]
                .iter()
                .position(|o| o.id == target.id)
                .unwrap();
            selected.insert((frame.target_page, target.id.clone()));
            order.push((
                frame.target_page,
                rank,
                Some(frame.index),
                target.id.clone(),
            ));
        }
    }
    // Replacing the complete story also retires frames omitted from the new
    // ordered chain. Never leave an old, duplicated linkage painting stale text.
    for (&page, inventory) in &inventories {
        for (rank, object) in inventory.iter().enumerate() {
            if object
                .text_frame
                .as_ref()
                .and_then(|frame| frame.story_link.as_ref())
                .is_some_and(|link| link.story_id == story.id)
                && !selected.contains(&(page, object.id.clone()))
            {
                if !object.capabilities.delete {
                    return Err(PdfError::Unsupported(
                        "a retired linked frame cannot be safely removed".into(),
                    ));
                }
                order.push((page, rank, None, object.id.clone()));
            }
        }
    }
    order.sort_by(|a, b| b.cmp(a));
    let mut warnings = plan.warnings.clone();
    for (source_page, _, index, id) in order {
        let current = objects::inspect(doc, page_ids[source_page], limit, &fonts.cmaps)?;
        let object = current
            .iter()
            .find(|o| o.id == id)
            .ok_or_else(|| invalid("story target identity changed during the transaction"))?;
        let target = ObjectTarget {
            id: object.id.clone(),
            fingerprint: object.fingerprint.clone(),
        };
        if let Some(index) = index {
            let frame = &plan.frames[index];
            if source_page != frame.page {
                // Recreate the authored frame after all old targets have been
                // removed. CopyToPage would wrap it in a Form and introduce a
                // new parent identity, although the entire paint is replaced.
                let removed = objects::edit(
                    doc,
                    fonts,
                    page_ids[source_page],
                    &[target],
                    &ObjectEdit::Delete,
                    limit,
                    max_pages,
                    None,
                )?;
                warnings.extend(removed.warnings);
                continue;
            }
            let result = objects::edit(
                doc,
                fonts,
                page_ids[frame.page],
                &[target],
                &ObjectEdit::ReplaceTextFrame {
                    frame: frame.frame.clone(),
                    matrix: Some(frame.matrix),
                },
                limit,
                max_pages,
                None,
            )?;
            warnings.extend(result.warnings);
        } else {
            objects::edit(
                doc,
                fonts,
                page_ids[source_page],
                &[target],
                &ObjectEdit::Delete,
                limit,
                max_pages,
                None,
            )?;
        }
    }
    for frame in plan
        .frames
        .iter()
        .filter(|frame| frame.target.is_none() || frame.target_page != frame.page)
    {
        let added = objects::add_text_frame(doc, fonts, page_ids[frame.page], &frame.frame, limit)?;
        warnings.extend(added.warnings);
        if frame.matrix != IDENTITY {
            let objects = objects::inspect(doc, page_ids[frame.page], limit, &fonts.cmaps)?;
            let targets = objects
                .iter()
                .filter(|object| added.object_ids.contains(&object.id))
                .map(|object| ObjectTarget {
                    id: object.id.clone(),
                    fingerprint: object.fingerprint.clone(),
                })
                .collect::<Vec<_>>();
            let result = objects::edit(
                doc,
                fonts,
                page_ids[frame.page],
                &targets,
                &ObjectEdit::Transform {
                    matrix: frame.matrix,
                },
                limit,
                max_pages,
                None,
            )?;
            warnings.extend(result.warnings);
        }
    }
    let mut saved = story.clone();
    // Persist content-addressed font keys; registration names are session-local.
    let mut font_resources = BTreeMap::new();
    for run in &mut saved.runs {
        let resolved = font::resolve_font(
            doc,
            fonts,
            run.font.as_deref(),
            run.weight,
            run.italic,
            limit,
        )?;
        let key = font::portable_key(&resolved);
        if !font_resources.contains_key(&key) {
            let existing = doc.objects.iter().find_map(|(&id, value)| {
                value
                    .as_dict()
                    .ok()
                    .and_then(|font| font.get(b"PdfStudioFontKey").ok())
                    .and_then(|value| value.as_str().ok())
                    .filter(|stored| *stored == key.as_bytes())
                    .map(|_| id)
            });
            let id = match existing {
                Some(id) => id,
                None => font::encode_shaped(doc, &resolved, &[], false)?.id,
            };
            font_resources.insert(key.clone(), id);
        }
        run.font = Some(key);
    }
    let mut object_ids = vec![];
    for (page_index, page) in page_ids.iter().enumerate() {
        for object in objects::inspect(doc, *page, limit, &fonts.cmaps)? {
            if let Some(link) = object
                .text_frame
                .as_ref()
                .and_then(|frame| frame.story_link.as_ref())
                .filter(|link| link.story_id == story.id)
            {
                if let Some(frame) = saved.frames.get_mut(link.frame_index) {
                    frame.page = page_index;
                    frame.target_page = None;
                    frame.matrix = object.text_frame_matrix;
                    frame.target = Some(ObjectTarget {
                        id: object.id.clone(),
                        fingerprint: object.fingerprint,
                    });
                    object_ids.push(object.id);
                }
            }
        }
    }
    persist(doc, saved, font_resources.into_values().collect(), limit)?;
    warnings.sort();
    warnings.dedup();
    Ok(EditOutcome {
        object_id: None,
        object_ids,
        warnings,
    })
}

pub(crate) fn list(
    doc: &Document,
    fonts: &FontState,
    limit: usize,
    max_pages: usize,
) -> Result<Vec<StoredTextStory>> {
    let mut stories = load(doc, limit)?
        .into_iter()
        .map(|story| StoredTextStory {
            story,
            missing_frames: vec![],
            ambiguous_frames: vec![],
            warnings: vec![],
        })
        .collect::<Vec<_>>();
    if stories.is_empty() {
        return Ok(stories);
    }
    let mut seen = BTreeMap::<(String, usize), Vec<(usize, crate::PageObject)>>::new();
    for (page_index, page) in pages::list(doc, max_pages)?.into_iter().enumerate() {
        for object in objects::inspect(doc, page, limit, &fonts.cmaps)? {
            if let Some(link) = object
                .text_frame
                .as_ref()
                .and_then(|frame| frame.story_link.as_ref())
            {
                seen.entry((link.story_id.clone(), link.frame_index))
                    .or_default()
                    .push((page_index, object));
            }
        }
    }
    for stored in &mut stories {
        for (index, frame) in stored.story.frames.iter_mut().enumerate() {
            match seen
                .get(&(stored.story.id.clone(), index))
                .map(Vec::as_slice)
                .unwrap_or(&[])
            {
                [(page, object)] => {
                    frame.page = *page;
                    frame.target_page = None;
                    frame.target = Some(ObjectTarget {
                        id: object.id.clone(),
                        fingerprint: object.fingerprint.clone(),
                    });
                    frame.matrix = object.text_frame_matrix;
                }
                [] => {
                    stored.missing_frames.push(index);
                    frame.target = None;
                }
                _ => {
                    stored.ambiguous_frames.push(index);
                    frame.target = None;
                }
            }
        }
        if !stored.missing_frames.is_empty() {
            stored.warnings.push(
                "One or more linked frames were removed; source remains in the story manifest."
                    .into(),
            );
        }
        if !stored.ambiguous_frames.is_empty() {
            stored.warnings.push("Copied frames have duplicate linkage; choose the intended occurrence before reflow.".into());
        }
    }
    Ok(stories)
}
