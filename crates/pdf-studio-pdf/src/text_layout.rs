//! Explicit, measured text frames. Layout coordinates use PDF default user space.
//! Unicode text is shaped before PDF glyph codes are assigned; rich runs remain
//! separate styling records while line wrapping works across run boundaries.
#[path = "vertical_orientation.rs"]
mod vertical_orientation;

use crate::{
    error::invalid,
    font::{self, FontState, ResolvedFont},
    util, Color, PdfError, Rect, Result,
};
use lopdf::{content::Operation, Dictionary, Document, Object};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    str::FromStr,
};
use unicode_bidi::{Level, ParagraphBidiInfo};
use unicode_script::{Script, UnicodeScript};
use unicode_segmentation::UnicodeSegmentation;

fn font_size() -> f32 {
    12.
}
fn weight() -> u16 {
    400
}
fn line_spacing() -> f32 {
    1.2
}

/// A logical Unicode run. `font` is a registered name, font family, or `pdf:N:G`
/// identifier returned by the editor's font inventory. Omitted font uses the
/// caller's registered default (or the engine's standard Helvetica fallback).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RichTextRun {
    pub text: String,
    #[serde(default)]
    pub font: Option<String>,
    #[serde(default = "font_size")]
    pub size: f32,
    #[serde(default)]
    pub color: Color,
    #[serde(default = "weight")]
    pub weight: u16,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub letter_spacing: f32,
    #[serde(default)]
    pub word_spacing: f32,
    #[serde(default)]
    pub baseline_shift: f32,
    #[serde(default)]
    pub underline: bool,
    #[serde(default)]
    pub strike: bool,
    #[serde(default)]
    pub language: Option<String>,
}
impl Default for RichTextRun {
    fn default() -> Self {
        Self {
            text: String::new(),
            font: None,
            size: font_size(),
            color: [0.; 3],
            weight: weight(),
            italic: false,
            letter_spacing: 0.,
            word_spacing: 0.,
            baseline_shift: 0.,
            underline: false,
            strike: false,
            language: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TextAlignment {
    Left,
    Center,
    Right,
    Justify,
    #[default]
    Start,
    End,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TextDirection {
    #[default]
    Auto,
    Ltr,
    Rtl,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WritingMode {
    #[default]
    Horizontal,
    VerticalRl,
    VerticalLr,
}
/// Vertical glyph orientation. Mixed follows Unicode 17 UAX #50, with
/// font-provided vert/vrt2 substitutions and documented rotated fallbacks.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum TextOrientation {
    #[default]
    Upright,
    Mixed,
    Sideways,
}

/// Stable, document-local linkage; offsets are UTF-8 bytes in the story source.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TextStoryLink {
    pub story_id: String,
    pub frame_index: usize,
    pub frame_count: usize,
    pub source_start: usize,
    pub source_end: usize,
    /// Base direction of a paragraph continued from an earlier frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_direction: Option<TextDirection>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TextOverflow {
    #[default]
    Error,
    Clip,
}

/// A frame reflows its own runs only; it never infers reading-order links to
/// neighboring PDF text objects. Explicit newlines create new paragraphs.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TextFrame {
    pub rect: Rect,
    pub runs: Vec<RichTextRun>,
    #[serde(default)]
    pub alignment: TextAlignment,
    #[serde(default)]
    pub direction: TextDirection,
    #[serde(default)]
    pub writing_mode: WritingMode,
    #[serde(default)]
    pub text_orientation: TextOrientation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub story_link: Option<TextStoryLink>,
    #[serde(default = "line_spacing")]
    pub line_spacing: f32,
    #[serde(default)]
    pub paragraph_spacing: f32,
    #[serde(default)]
    pub overflow: TextOverflow,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TextGlyph {
    pub font: String,
    pub glyph_id: u16,
    /// UTF-8 byte range in the concatenation of logical frame runs.
    pub cluster_start: usize,
    pub cluster_end: usize,
    pub text: String,
    pub position: [f32; 2],
    pub advance: [f32; 2],
    pub size: f32,
    pub color: Color,
    pub run_index: usize,
    pub line_index: usize,
    /// Clockwise rotation in degrees, applied in glyph space before placement.
    #[serde(default)]
    pub rotation_degrees: i16,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TextLine {
    pub start: usize,
    pub end: usize,
    /// Logical source consumed by this line, including trailing whitespace and
    /// a paragraph separator. Unlike end, this is suitable for linked-frame flow.
    #[serde(default)]
    pub source_end: usize,
    pub bounds: Rect,
    pub baseline: [f32; 2],
    pub advance: f32,
    pub rtl: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TextLayout {
    pub lines: Vec<TextLine>,
    pub glyphs: Vec<TextGlyph>,
    pub bounds: Rect,
    pub overflow: bool,
    pub warnings: Vec<String>,
}

const MAX_GLYPHS: usize = 200_000;
const MAX_LAYOUT_WORK: usize = 4_000_000;
#[derive(Clone)]
struct Span {
    range: Range<usize>,
    run: usize,
    font: String,
}
struct Prepared {
    layout: TextLayout,
    fonts: BTreeMap<String, ResolvedFont>,
    frame: TextFrame,
}
struct LineShape {
    glyphs: Vec<TextGlyph>,
    advance: f32,
    ascent: f32,
    descent: f32,
    line_height: f32,
    bounds: Rect,
}
fn include(a: &mut Rect, b: Rect) {
    a[0] = a[0].min(b[0]);
    a[1] = a[1].min(b[1]);
    a[2] = a[2].max(b[2]);
    a[3] = a[3].max(b[3]);
}
fn empty_bounds() -> Rect {
    [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ]
}

pub(crate) fn validate(frame: &TextFrame) -> Result<()> {
    util::validate_rect(frame.rect)?;
    if frame.runs.is_empty() || frame.runs.len() > 1024 {
        return Err(invalid(
            "a text frame requires between one and 1024 styled runs",
        ));
    }
    if !frame.line_spacing.is_finite() || !(0.5..=10.).contains(&frame.line_spacing) {
        return Err(invalid("line spacing must be between 0.5 and 10"));
    }
    if !frame.paragraph_spacing.is_finite() || !(0.0..=10000.).contains(&frame.paragraph_spacing) {
        return Err(invalid("paragraph spacing must be between zero and 10000"));
    }
    let mut bytes = 0usize;
    for run in &frame.runs {
        util::validate_text(&run.text)?;
        bytes = bytes.saturating_add(run.text.len());
        if bytes > util::MAX_TEXT {
            return Err(PdfError::Limit("text frame UTF-8 bytes".into()));
        }
        if !run.size.is_finite() || !(1.0..=1000.).contains(&run.size) {
            return Err(invalid("font size must be between one and 1000"));
        }
        util::validate_color(run.color)?;
        if !(1..=1000).contains(&run.weight) {
            return Err(invalid("font weight must be between one and 1000"));
        }
        for (label, value) in [
            ("letter spacing", run.letter_spacing),
            ("word spacing", run.word_spacing),
            ("baseline shift", run.baseline_shift),
        ] {
            if !value.is_finite() || value.abs() > 10000. {
                return Err(invalid(format!(
                    "{label} must be a finite value between -10000 and 10000"
                )));
            }
        }
        if run.letter_spacing < -run.size / 2. || run.word_spacing < -run.size / 2. {
            return Err(invalid(
                "negative spacing must not exceed half the font size",
            ));
        }
        if run
            .font
            .as_ref()
            .is_some_and(|name| name.len() > 256 || name.chars().any(char::is_control))
        {
            return Err(invalid("invalid font key"));
        }
        if let Some(language) = &run.language {
            if language.len() > 64 || rustybuzz::Language::from_str(language).is_err() {
                return Err(invalid("invalid shaping language"));
            }
        }
    }
    Ok(())
}

fn paragraphs(text: &str) -> Vec<Range<usize>> {
    let mut result = vec![];
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        if matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
            result.push(start..index);
            start = index + ch.len_utf8();
            if ch == '\r' && chars.peek().is_some_and(|(_, next)| *next == '\n') {
                start = chars.next().unwrap().0 + 1;
            }
        }
    }
    result.push(start..text.len());
    result
}
fn script_segments(text: &str, range: Range<usize>) -> Vec<(Range<usize>, Script)> {
    if range.is_empty() {
        return vec![];
    }
    let strong =
        |script: Script| !matches!(script, Script::Common | Script::Inherited | Script::Unknown);
    let mut script = text[range.clone()]
        .chars()
        .map(|ch| ch.script())
        .find(|script| strong(*script))
        .unwrap_or(Script::Latin);
    let mut start = range.start;
    let mut result = vec![];
    for (offset, ch) in text[range.clone()].char_indices() {
        let next = ch.script();
        let index = range.start + offset;
        if strong(next) && next != script {
            if index > start {
                result.push((start..index, script))
            }
            start = index;
            script = next;
        }
    }
    result.push((start..range.end, script));
    result
}
fn glyph_box(font: &ResolvedFont, glyph: u16, size: f32) -> Rect {
    if let Some(data) = &font.data {
        if let Ok(face) = ttf_parser::Face::parse(data, 0) {
            if let Some(bounds) = face.glyph_bounding_box(ttf_parser::GlyphId(glyph)) {
                let scale = size / face.units_per_em() as f32;
                return [
                    bounds.x_min as f32 * scale,
                    bounds.y_min as f32 * scale,
                    bounds.x_max as f32 * scale,
                    bounds.y_max as f32 * scale,
                ];
            }
        }
    }
    [0., -size * 0.25, size, size]
}
fn metrics(font: &ResolvedFont, size: f32) -> (f32, f32) {
    if let Some(data) = &font.data {
        if let Ok(face) = ttf_parser::Face::parse(data, 0) {
            let scale = size / face.units_per_em() as f32;
            return (
                (face.ascender() as f32 * scale).max(0.),
                (-face.descender() as f32 * scale).max(0.),
            );
        }
    }
    (size * 0.8, size * 0.2)
}
fn invisible_control(ch: char) -> bool {
    matches!(ch,'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{fe00}'..='\u{fe0f}'|'\u{feff}')
}

fn shape_piece(
    text: &str,
    range: Range<usize>,
    run_index: usize,
    run: &RichTextRun,
    font: &ResolvedFont,
    rtl: bool,
    vertical: bool,
    script: Script,
    work: &mut usize,
) -> Result<(Vec<TextGlyph>, f32)> {
    *work = work.saturating_add(range.len());
    if *work > MAX_LAYOUT_WORK {
        return Err(PdfError::Limit("text shaping work".into()));
    }
    let input = &text[range.clone()];
    let mut output = vec![];
    let mut cursor = 0.;
    if let Some(data) = &font.data {
        let face =
            rustybuzz::Face::from_slice(data, 0).ok_or_else(|| invalid("invalid shaping font"))?;
        let scale = run.size / face.units_per_em() as f32;
        let mut buffer = rustybuzz::UnicodeBuffer::new();
        for (offset, ch) in input.char_indices() {
            if ch == '\t' {
                for _ in 0..4 {
                    buffer.add(' ', offset as u32)
                }
            } else {
                buffer.add(ch, offset as u32)
            }
        }
        buffer.set_direction(if vertical {
            rustybuzz::Direction::TopToBottom
        } else if rtl {
            rustybuzz::Direction::RightToLeft
        } else {
            rustybuzz::Direction::LeftToRight
        });
        if let Some(script) =
            rustybuzz::Script::from_iso15924_tag(ttf_parser::Tag(script.as_iso15924_tag()))
        {
            buffer.set_script(script)
        }
        if let Some(language) = &run.language {
            buffer.set_language(
                rustybuzz::Language::from_str(language)
                    .map_err(|_| invalid("invalid shaping language"))?,
            )
        }
        buffer.set_cluster_level(rustybuzz::BufferClusterLevel::MonotoneGraphemes);
        buffer.set_pre_context(&text[..range.start]);
        buffer.set_post_context(&text[range.end..]);
        buffer.guess_segment_properties();
        let shaped = rustybuzz::shape(&face, &[], buffer);
        let infos = shaped.glyph_infos();
        let positions = shaped.glyph_positions();
        if infos.len() > MAX_GLYPHS {
            return Err(PdfError::Limit("shaped glyph count".into()));
        }
        let starts = infos
            .iter()
            .map(|info| info.cluster as usize)
            .chain([input.len()])
            .collect::<BTreeSet<_>>();
        let mut assigned = BTreeSet::new();
        for (index, (info, position)) in infos.iter().zip(positions).enumerate() {
            let start = info.cluster as usize;
            let end = *starts
                .range((start + 1)..)
                .next()
                .ok_or_else(|| invalid("invalid shaping cluster"))?;
            if !input.is_char_boundary(start) || !input.is_char_boundary(end) {
                return Err(invalid("shaper returned an invalid UTF-8 cluster"));
            }
            let logical = &input[start..end];
            if info.glyph_id == 0 && !logical.chars().all(invisible_control) {
                return Err(PdfError::Unsupported(format!(
                    "font '{}' has no glyph for text {:?}; register a font covering this script",
                    font.info.name, logical
                )));
            }
            if logical.chars().all(invisible_control) {
                continue;
            }
            let last = infos
                .get(index + 1)
                .is_none_or(|next| next.cluster != info.cluster);
            let extra = if last {
                run.letter_spacing
                    + if logical.chars().all(|ch| ch == ' ' || ch == '\t') {
                        run.word_spacing
                    } else {
                        0.
                    }
            } else {
                0.
            };
            let advance = if vertical {
                (-position.y_advance as f32 * scale + extra).max(0.)
            } else {
                (position.x_advance as f32 * scale + extra).max(0.)
            };
            let glyph = TextGlyph {
                font: font.info.key.clone(),
                glyph_id: u16::try_from(info.glyph_id)
                    .map_err(|_| invalid("invalid shaped glyph ID"))?,
                cluster_start: range.start + start,
                cluster_end: range.start + end,
                text: if assigned.insert(start) {
                    logical.into()
                } else {
                    String::new()
                },
                position: if vertical {
                    [
                        position.x_offset as f32 * scale + run.baseline_shift,
                        -cursor + position.y_offset as f32 * scale,
                    ]
                } else {
                    [
                        cursor + position.x_offset as f32 * scale,
                        position.y_offset as f32 * scale + run.baseline_shift,
                    ]
                },
                advance: if vertical {
                    [0., -advance]
                } else {
                    [advance, 0.]
                },
                size: run.size,
                color: run.color,
                run_index,
                line_index: 0,
                rotation_degrees: 0,
            };
            output.push(glyph);
            cursor += advance;
        }
    } else {
        let mut chars = input.char_indices().collect::<Vec<_>>();
        if rtl && !vertical {
            chars.reverse()
        }
        for (offset, ch) in chars {
            if invisible_control(ch) {
                continue;
            }
            let code =
                font::win_ansi_encode(if ch == '\t' { ' ' } else { ch }).ok_or_else(|| {
                    PdfError::Unsupported(format!(
                        "U+{:04X} requires a registered Unicode TrueType font",
                        ch as u32
                    ))
                })?;
            let width = crate::standard_metrics::width(
                font.info.postscript_name.as_bytes(),
                if ch == '\t' { ' ' } else { ch },
            )
            .ok_or_else(|| PdfError::Unsupported("standard font metrics are unavailable".into()))?
                * run.size;
            let advance = (if vertical {
                run.size
            } else if ch == '\t' {
                width * 4.
            } else {
                width
            } + run.letter_spacing
                + if ch == ' ' || ch == '\t' {
                    run.word_spacing
                } else {
                    0.
                })
            .max(0.);
            output.push(TextGlyph {
                font: font.info.key.clone(),
                glyph_id: u16::from(code),
                cluster_start: range.start + offset,
                cluster_end: range.start + offset + ch.len_utf8(),
                text: ch.to_string(),
                position: if vertical {
                    [-width / 2. + run.baseline_shift, -cursor - run.size * 0.8]
                } else {
                    [cursor, run.baseline_shift]
                },
                advance: if vertical {
                    [0., -advance]
                } else {
                    [advance, 0.]
                },
                size: run.size,
                color: run.color,
                run_index,
                line_index: 0,
                rotation_degrees: 0,
            });
            cursor += advance;
        }
    }
    Ok((output, cursor))
}

fn oriented_pieces(
    text: &str,
    range: Range<usize>,
    script: Script,
    frame: &TextFrame,
    font: &ResolvedFont,
) -> Vec<(Range<usize>, Script, bool)> {
    use vertical_orientation::Orientation;
    let vertical = frame.writing_mode != WritingMode::Horizontal;
    if !vertical || frame.text_orientation == TextOrientation::Upright {
        return vec![(range, script, false)];
    }
    if frame.text_orientation == TextOrientation::Sideways {
        return vec![(range, script, true)];
    }
    let mut result: Vec<(Range<usize>, Script, bool)> = vec![];
    for (offset, grapheme) in text[range.clone()].grapheme_indices(true) {
        let orientation = vertical_orientation::orientation(grapheme.chars().next().unwrap());
        let sideways = match orientation {
            Orientation::Upright | Orientation::TransformUpright => false,
            Orientation::Rotated => true,
            Orientation::TransformRotated => {
                // Tr uses a font's actual vertical alternate. Without one the
                // specified UAX #50 fallback is clockwise rotation, not a guess.
                let alternate = font
                    .data
                    .as_ref()
                    .and_then(|data| rustybuzz::Face::from_slice(data, 0))
                    .is_some_and(|face| {
                        let shape = |direction| {
                            let mut buffer = rustybuzz::UnicodeBuffer::new();
                            buffer.push_str(grapheme);
                            buffer.set_direction(direction);
                            buffer.guess_segment_properties();
                            rustybuzz::shape(&face, &[], buffer)
                                .glyph_infos()
                                .iter()
                                .map(|g| g.glyph_id)
                                .collect::<Vec<_>>()
                        };
                        shape(rustybuzz::Direction::TopToBottom)
                            != shape(rustybuzz::Direction::LeftToRight)
                    });
                !alternate
            }
        };
        let start = range.start + offset;
        let end = start + grapheme.len();
        if let Some((last, _, _)) = result
            .last_mut()
            .filter(|(_, _, previous)| *previous == sideways)
        {
            last.end = end;
        } else {
            result.push((start..end, script, sideways));
        }
    }
    result
}

fn positioned_glyph_box(font: &ResolvedFont, glyph: &TextGlyph) -> Rect {
    let b = glyph_box(font, glyph.glyph_id, glyph.size);
    let b = if glyph.rotation_degrees == 90 {
        [b[1], -b[2], b[3], -b[0]]
    } else {
        b
    };
    [
        b[0] + glyph.position[0],
        b[1] + glyph.position[1],
        b[2] + glyph.position[0],
        b[3] + glyph.position[1],
    ]
}

fn shape_line(
    text: &str,
    paragraph: &Range<usize>,
    range: Range<usize>,
    bidi: &ParagraphBidiInfo<'_>,
    spans: &[Span],
    frame: &TextFrame,
    fonts: &BTreeMap<String, ResolvedFont>,
    work: &mut usize,
) -> Result<LineShape> {
    let vertical = frame.writing_mode != WritingMode::Horizontal;
    let mut glyphs = vec![];
    let mut advance = 0.;
    let mut ascent: f32 = 0.;
    let mut descent: f32 = 0.;
    let mut line_height: f32 = 0.;
    let mut visual = if range.is_empty() {
        vec![]
    } else {
        bidi.visual_runs((range.start - paragraph.start)..(range.end - paragraph.start))
            .1
    };
    if vertical {
        visual.sort_by_key(|range| range.start)
    }
    for directional in visual {
        let directional =
            (paragraph.start + directional.start)..(paragraph.start + directional.end);
        let rtl = bidi.levels[directional.start - paragraph.start].is_rtl();
        let mut pieces = vec![];
        for span in spans {
            let start = span.range.start.max(directional.start);
            let end = span.range.end.min(directional.end);
            if start >= end {
                continue;
            }
            for (piece, script) in script_segments(text, start..end) {
                for (piece, script, sideways) in
                    oriented_pieces(text, piece, script, frame, &fonts[&span.font])
                {
                    pieces.push((piece, script, span, sideways));
                }
            }
        }
        if rtl && !vertical {
            pieces.reverse()
        }
        for (piece, script, span, sideways) in pieces {
            let run = &frame.runs[span.run];
            let font = &fonts[&span.font];
            let (a, d) = metrics(font, run.size);
            ascent = ascent.max(a + run.baseline_shift.max(0.));
            descent = descent.max(d + (-run.baseline_shift).max(0.));
            line_height = line_height.max(run.size * frame.line_spacing);
            let (mut next, width) = shape_piece(
                text,
                piece,
                span.run,
                run,
                font,
                rtl,
                vertical && !sideways,
                script,
                work,
            )?;
            for glyph in &mut next {
                if sideways {
                    let center = (a - d) / 2.;
                    glyph.position = [glyph.position[1] - center, -glyph.position[0]];
                    glyph.advance = [0., -glyph.advance[0]];
                    glyph.rotation_degrees = 90;
                }
                if vertical {
                    glyph.position[1] -= advance
                } else {
                    glyph.position[0] += advance
                }
            }
            advance += width;
            glyphs.extend(next);
        }
    }
    if ascent + descent == 0. {
        let run = &frame.runs[spans
            .iter()
            .find(|span| span.range.start <= range.start && range.start <= span.range.end)
            .map(|span| span.run)
            .unwrap_or(0)];
        ascent = run.size * 0.8;
        descent = run.size * 0.2;
        line_height = run.size * frame.line_spacing;
    }
    let mut bounds = empty_bounds();
    for glyph in &glyphs {
        include(
            &mut bounds,
            positioned_glyph_box(&fonts[&glyph.font], glyph),
        );
    }
    if glyphs.is_empty() {
        bounds = [0., -descent, 0., ascent]
    }
    Ok(LineShape {
        glyphs,
        advance,
        ascent,
        descent,
        line_height: line_height.max(ascent + descent),
        bounds,
    })
}

fn prepare(doc: &Document, state: &FontState, frame: &TextFrame, limit: usize) -> Result<Prepared> {
    validate(frame)?;
    let mut text = String::new();
    let mut spans = vec![];
    let mut fonts = BTreeMap::new();
    let mut matched = BTreeMap::<(Option<String>, u16, bool), ResolvedFont>::new();
    let mut portable_keys = BTreeMap::<String, String>::new();
    let mut font_bytes = 0usize;
    let mut warnings = vec![];
    let mut saved_frame = frame.clone();
    for (index, run) in frame.runs.iter().enumerate() {
        let start = text.len();
        text.push_str(&run.text);
        let request = (run.font.clone(), run.weight, run.italic);
        let font: ResolvedFont = match matched.get(&request) {
            Some(font) => font.clone(),
            None => {
                let font = font::resolve_font(
                    doc,
                    state,
                    run.font.as_deref(),
                    run.weight,
                    run.italic,
                    limit,
                )?;
                matched.insert(request, font.clone());
                font
            }
        };
        if font.info.weight != run.weight || font.info.italic != run.italic {
            warnings.push(format!("Requested weight {}/italic {} uses available face '{}' (weight {}, italic {}). Register the matching face to preserve that style.",run.weight,run.italic,font.info.name,font.info.weight,font.info.italic));
        }
        saved_frame.runs[index].font = Some(
            portable_keys
                .entry(font.info.key.clone())
                .or_insert_with(|| font::portable_key(&font))
                .clone(),
        );
        spans.push(Span {
            range: start..text.len(),
            run: index,
            font: font.info.key.clone(),
        });
        if !fonts.contains_key(&font.info.key) {
            font_bytes = font_bytes.saturating_add(font.data.as_ref().map_or(0, |data| data.len()));
            if font_bytes > 128 * 1024 * 1024 || fonts.len() >= 64 {
                return Err(PdfError::Limit("text frame font resources".into()));
            }
            fonts.insert(font.info.key.clone(), font);
        }
    }
    let vertical = frame.writing_mode != WritingMode::Horizontal;
    let available = if vertical {
        frame.rect[3] - frame.rect[1]
    } else {
        frame.rect[2] - frame.rect[0]
    };
    let level = match frame.direction {
        TextDirection::Auto => None,
        TextDirection::Ltr => Some(Level::ltr()),
        TextDirection::Rtl => Some(Level::rtl()),
    };
    let mut layout = TextLayout {
        lines: vec![],
        glyphs: vec![],
        bounds: empty_bounds(),
        overflow: false,
        warnings: vec![],
    };
    let mut cross = if frame.writing_mode == WritingMode::VerticalLr {
        frame.rect[0]
    } else if vertical {
        frame.rect[2]
    } else {
        frame.rect[3]
    };
    let mut work = 0usize;
    let paragraphs = paragraphs(&text);
    for (paragraph_index, paragraph) in paragraphs.iter().enumerate() {
        if frame.story_link.is_some()
            && paragraph_index > 0
            && paragraph.is_empty()
            && paragraph.end == text.len()
        {
            break;
        }
        let para = &text[paragraph.clone()];
        let initial = if paragraph_index == 0 {
            frame
                .story_link
                .as_ref()
                .and_then(|link| link.initial_direction)
                .and_then(|direction| match direction {
                    TextDirection::Ltr => Some(Level::ltr()),
                    TextDirection::Rtl => Some(Level::rtl()),
                    TextDirection::Auto => None,
                })
        } else {
            None
        };
        let bidi = ParagraphBidiInfo::new(para, initial.or(level));
        let rtl = bidi.paragraph_level.is_rtl();
        let measured = shape_line(
            &text,
            paragraph,
            paragraph.clone(),
            &bidi,
            &spans,
            frame,
            &fonts,
            &mut work,
        )?;
        let mut advances = BTreeMap::<usize, f32>::new();
        for glyph in &measured.glyphs {
            *advances.entry(glyph.cluster_start).or_default() += if vertical {
                -glyph.advance[1]
            } else {
                glyph.advance[0]
            };
        }
        let starts = advances.keys().copied().collect::<Vec<_>>();
        let mut prefix = vec![0.];
        for value in advances.values() {
            prefix.push(prefix.last().unwrap() + value)
        }
        let width = |start: usize, end: usize| {
            prefix[starts.partition_point(|value| *value < end)]
                - prefix[starts.partition_point(|value| *value < start)]
        };
        let breaks = unicode_linebreak::linebreaks(para)
            .map(|(index, _)| paragraph.start + index)
            .collect::<Vec<_>>();
        let graphemes = para
            .grapheme_indices(true)
            .map(|(index, ch)| paragraph.start + index + ch.len())
            .collect::<Vec<_>>();
        let mut start = paragraph.start;
        loop {
            let mut end = breaks
                .iter()
                .copied()
                .filter(|end| *end > start)
                .take_while(|end| width(start, *end) <= available + 0.001)
                .last()
                .unwrap_or(start);
            if end == start {
                end = graphemes
                    .iter()
                    .copied()
                    .filter(|end| *end > start)
                    .take_while(|end| width(start, *end) <= available + 0.001)
                    .last()
                    .or_else(|| graphemes.iter().copied().find(|end| *end > start))
                    .unwrap_or(paragraph.end);
            }
            let mut trimmed = text[start..end].trim_end_matches([' ', '\t']).len() + start;
            let mut shaped = shape_line(
                &text,
                paragraph,
                start..trimmed,
                &bidi,
                &spans,
                frame,
                &fonts,
                &mut work,
            )?;
            while shaped.advance > available + 0.001 {
                let Some(previous) = graphemes
                    .iter()
                    .copied()
                    .filter(|candidate| *candidate > start && *candidate < end)
                    .last()
                else {
                    break;
                };
                end = previous;
                trimmed = text[start..end].trim_end_matches([' ', '\t']).len() + start;
                shaped = shape_line(
                    &text,
                    paragraph,
                    start..trimmed,
                    &bidi,
                    &spans,
                    frame,
                    &fonts,
                    &mut work,
                )?;
            }
            let last = end >= paragraph.end;
            let align = match frame.alignment {
                TextAlignment::Start => {
                    if rtl && !vertical {
                        TextAlignment::Right
                    } else {
                        TextAlignment::Left
                    }
                }
                TextAlignment::End => {
                    if rtl && !vertical {
                        TextAlignment::Left
                    } else {
                        TextAlignment::Right
                    }
                }
                other => other,
            };
            let gap = (available - shaped.advance).max(0.);
            let offset = match align {
                TextAlignment::Center => gap / 2.,
                TextAlignment::Right => gap,
                _ => 0.,
            };
            if align == TextAlignment::Justify && !last {
                let count = shaped
                    .glyphs
                    .iter()
                    .filter(|glyph| glyph.text == " ")
                    .count();
                if count > 0 {
                    let extra = gap / count as f32;
                    let mut shift = 0.;
                    for glyph in &mut shaped.glyphs {
                        if vertical {
                            glyph.position[1] -= shift
                        } else {
                            glyph.position[0] += shift
                        }
                        if glyph.text == " " {
                            if vertical {
                                glyph.advance[1] -= extra
                            } else {
                                glyph.advance[0] += extra
                            }
                            shift += extra;
                        }
                    }
                    shaped.advance += gap;
                }
            }
            let baseline = if vertical {
                let cross_width =
                    (shaped.bounds[2] - shaped.bounds[0]).max(shaped.ascent + shaped.descent);
                let x = if frame.writing_mode == WritingMode::VerticalLr {
                    cross - shaped.bounds[0]
                } else {
                    cross - cross_width - shaped.bounds[0]
                };
                [x, frame.rect[3] - offset]
            } else {
                [frame.rect[0] + offset, cross - shaped.ascent]
            };
            let line_bounds = if vertical {
                let width =
                    (shaped.bounds[2] - shaped.bounds[0]).max(shaped.ascent + shaped.descent);
                let left = if frame.writing_mode == WritingMode::VerticalLr {
                    cross
                } else {
                    cross - width
                };
                [
                    left,
                    frame.rect[3] - offset - shaped.advance,
                    left + width,
                    frame.rect[3] - offset,
                ]
            } else {
                [
                    baseline[0],
                    baseline[1] - shaped.descent,
                    baseline[0] + shaped.advance,
                    baseline[1] + shaped.ascent,
                ]
            };
            if shaped.advance > available + 0.001
                || line_bounds[0] < frame.rect[0] - 0.001
                || line_bounds[1] < frame.rect[1] - 0.001
                || line_bounds[2] > frame.rect[2] + 0.001
                || line_bounds[3] > frame.rect[3] + 0.001
            {
                layout.overflow = true;
            }
            let line_index = layout.lines.len();
            for glyph in &mut shaped.glyphs {
                glyph.position[0] += baseline[0];
                glyph.position[1] += baseline[1];
                glyph.line_index = line_index;
            }
            include(&mut layout.bounds, line_bounds);
            layout.lines.push(TextLine {
                start,
                end: trimmed,
                source_end: if last {
                    paragraphs
                        .get(paragraph_index + 1)
                        .map_or(text.len(), |next| next.start)
                } else {
                    end
                },
                bounds: line_bounds,
                baseline,
                advance: shaped.advance,
                rtl,
            });
            layout.glyphs.extend(shaped.glyphs);
            if layout.lines.len() > 4096 || layout.glyphs.len() > MAX_GLYPHS {
                return Err(PdfError::Limit("text frame layout size".into()));
            }
            if frame.writing_mode == WritingMode::VerticalLr {
                cross += shaped.line_height
            } else {
                cross -= shaped.line_height
            }
            if last {
                break;
            }
            if end <= start {
                return Err(invalid("text layout did not advance"));
            }
            start = end;
        }
        if paragraph_index + 1 < paragraphs.len() {
            if frame.writing_mode == WritingMode::VerticalLr {
                cross += frame.paragraph_spacing
            } else {
                cross -= frame.paragraph_spacing
            }
        }
    }
    warnings.sort();
    warnings.dedup();
    layout.warnings = warnings;
    if layout.lines.is_empty() {
        layout.bounds = frame.rect
    }
    Ok(Prepared {
        layout,
        fonts,
        frame: saved_frame,
    })
}

pub(crate) fn layout(
    doc: &Document,
    fonts: &FontState,
    frame: &TextFrame,
    limit: usize,
) -> Result<TextLayout> {
    Ok(prepare(doc, fonts, frame, limit)?.layout)
}
pub(crate) struct RenderedText {
    pub operations: Vec<Operation>,
    pub layout: TextLayout,
    pub frame: TextFrame,
}
fn op(name: &str) -> Operation {
    Operation::new(name, vec![])
}
fn nums(name: &str, values: &[f32]) -> Operation {
    Operation::new(name, values.iter().copied().map(Object::Real).collect())
}
fn resource(
    doc: &Document,
    res: &mut Dictionary,
    category: &[u8],
    prefix: &str,
    id: lopdf::ObjectId,
) -> Result<Vec<u8>> {
    let mut items = res
        .get(category)
        .ok()
        .map(|value| util::dict(doc, value).cloned())
        .transpose()?
        .unwrap_or_default();
    let mut index = 1usize;
    let name = loop {
        let name = format!("{prefix}{index}").into_bytes();
        if !items.has(&name) {
            break name;
        }
        index += 1;
        if index > 100000 {
            return Err(PdfError::Limit("text resource names".into()));
        }
    };
    items.set(name.clone(), id);
    res.set(category, items);
    Ok(name)
}

pub(crate) fn render(
    doc: &mut Document,
    fonts: &mut FontState,
    frame: &TextFrame,
    resources: &mut Dictionary,
    limit: usize,
) -> Result<RenderedText> {
    let Prepared {
        layout,
        fonts: resolved,
        frame: saved_frame,
    } = prepare(doc, fonts, frame, limit)?;
    if layout.overflow && frame.overflow == TextOverflow::Error {
        return Err(invalid("text overflows its frame; enlarge the frame, reduce the size, or explicitly choose clipped overflow"));
    }
    let vertical = frame.writing_mode != WritingMode::Horizontal;
    let mut encoded = BTreeMap::new();
    let mut names = BTreeMap::new();
    for (key, font) in &resolved {
        let glyphs = layout
            .glyphs
            .iter()
            .filter(|glyph| &glyph.font == key)
            .map(|glyph| (glyph.glyph_id, glyph.text.clone()))
            .collect::<Vec<_>>();
        if glyphs.is_empty() {
            continue;
        }
        let prepared = font::encode_shaped(doc, font, &glyphs, vertical)?;
        fonts.remember_descriptor(&font.info.key, prepared.descriptor);
        let name = resource(doc, resources, b"Font", "PSText", prepared.id)?;
        names.insert(key.clone(), name);
        encoded.insert(key.clone(), prepared);
    }
    let logical = frame
        .runs
        .iter()
        .map(|run| run.text.as_str())
        .collect::<String>();
    let mut operations = vec![op("q")];
    if frame.overflow == TextOverflow::Clip {
        operations.push(nums(
            "re",
            &[
                frame.rect[0],
                frame.rect[1],
                frame.rect[2] - frame.rect[0],
                frame.rect[3] - frame.rect[1],
            ],
        ));
        operations.extend([op("W"), op("n")]);
    }
    operations.push(Operation::new(
        "BDC",
        vec![
            Object::Name(b"Span".to_vec()),
            lopdf::dictionary! {"ActualText"=>lopdf::text_string(&logical)}.into(),
        ],
    ));
    operations.extend([
        op("BT"),
        nums("Tc", &[0.]),
        nums("Tw", &[0.]),
        nums("Tz", &[100.]),
        nums("Ts", &[0.]),
        Operation::new("Tr", vec![Object::Integer(0)]),
    ]);
    let mut active: Option<(String, u32, Color)> = None;
    for glyph in &layout.glyphs {
        let font = &encoded[&glyph.font];
        let code = font.codes[&(glyph.glyph_id, glyph.text.clone())];
        let style = (glyph.font.clone(), glyph.size.to_bits(), glyph.color);
        if active.as_ref() != Some(&style) {
            operations.push(Operation::new(
                "Tf",
                vec![
                    Object::Name(names[&glyph.font].clone()),
                    Object::Real(glyph.size),
                ],
            ));
            operations.push(nums("rg", &glyph.color));
            active = Some(style)
        }
        let mut position = glyph.position;
        if vertical && font.wide {
            if let Some(origin) = font.origins.get(&code) {
                let origin = if glyph.rotation_degrees == 90 {
                    [origin[1], -origin[0]]
                } else {
                    *origin
                };
                position[0] += origin[0] * glyph.size / 1000.;
                position[1] += origin[1] * glyph.size / 1000.;
            }
        }
        let basis = if glyph.rotation_degrees == 90 {
            [0., -1., 1., 0.]
        } else {
            [1., 0., 0., 1.]
        };
        operations.push(nums(
            "Tm",
            &[
                basis[0],
                basis[1],
                basis[2],
                basis[3],
                position[0],
                position[1],
            ],
        ));
        operations.push(Operation::new(
            "Tj",
            vec![Object::String(
                if font.wide {
                    code.to_be_bytes().to_vec()
                } else {
                    vec![code as u8]
                },
                lopdf::StringFormat::Hexadecimal,
            )],
        ));
    }
    operations.extend([op("ET"), op("EMC")]);
    for glyph in &layout.glyphs {
        let run = &frame.runs[glyph.run_index];
        for (enabled, shift) in [(run.underline, -0.12), (run.strike, 0.3)] {
            if !enabled || glyph.advance[0].abs() + glyph.advance[1].abs() <= f32::EPSILON {
                continue;
            }
            operations.push(nums("RG", &glyph.color));
            operations.push(nums("w", &[(run.size / 18.).max(0.3)]));
            let start = if vertical {
                [glyph.position[0] + run.size * shift, glyph.position[1]]
            } else {
                [
                    glyph.position[0],
                    layout.lines[glyph.line_index].baseline[1]
                        + run.baseline_shift
                        + run.size * shift,
                ]
            };
            let end = [start[0] + glyph.advance[0], start[1] + glyph.advance[1]];
            operations.push(nums("m", &start));
            operations.push(nums("l", &end));
            operations.push(op("S"));
        }
    }
    operations.push(op("Q"));
    if (lopdf::content::Content {
        operations: &operations,
    })
    .encode()?
    .len()
        > limit
    {
        return Err(PdfError::Limit("rendered text frame stream bytes".into()));
    }
    Ok(RenderedText {
        operations,
        layout,
        frame: saved_frame,
    })
}
