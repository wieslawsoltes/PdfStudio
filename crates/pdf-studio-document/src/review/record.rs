use super::{invalid, ReviewError, ReviewResult};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt,
};

pub type ReviewPoint = [f64; 2];
pub type ReviewQuad = [ReviewPoint; 4];

/// A stable opaque identity. Hosts choose UUIDs or another collision-free scheme.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ReviewId(pub String);
impl ReviewId {
    pub fn new(value: impl Into<String>) -> ReviewResult<Self> {
        let id = Self(value.into());
        id.validate()?;
        Ok(id)
    }
    pub fn validate(&self) -> ReviewResult<()> {
        if self.0.is_empty() || self.0.chars().count() > 200 || self.0.chars().any(char::is_control)
        {
            return Err(invalid(
                "identities must contain 1–200 non-control characters",
            ));
        }
        Ok(())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl fmt::Display for ReviewId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// RFC-3339 timestamp. No wall clock or platform-specific time dependency is used.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ReviewTimestamp(pub String);
impl ReviewTimestamp {
    pub fn new(value: impl Into<String>) -> ReviewResult<Self> {
        let timestamp = Self(value.into());
        timestamp.validate()?;
        Ok(timestamp)
    }
    pub fn validate(&self) -> ReviewResult<()> {
        let value = self.0.as_bytes();
        let bad = || invalid("timestamps must be valid RFC-3339 dates with a timezone");
        if !(20..=40).contains(&value.len())
            || !value.is_ascii()
            || value[4] != b'-'
            || value[7] != b'-'
            || !matches!(value[10], b'T' | b't')
            || value[13] != b':'
            || value[16] != b':'
        {
            return Err(bad());
        }
        let number = |range: std::ops::Range<usize>| -> Option<u32> {
            let part = value.get(range)?;
            if !part.iter().all(u8::is_ascii_digit) {
                return None;
            }
            Some(
                part.iter()
                    .fold(0, |n, digit| n * 10 + u32::from(digit - b'0')),
            )
        };
        let year = number(0..4).ok_or_else(bad)?;
        let month = number(5..7).ok_or_else(bad)?;
        let day = number(8..10).ok_or_else(bad)?;
        let hour = number(11..13).ok_or_else(bad)?;
        let minute = number(14..16).ok_or_else(bad)?;
        let second = number(17..19).ok_or_else(bad)?;
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let days = match month {
            2 if leap => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            _ => 0,
        };
        if year == 0 || day == 0 || day > days || hour > 23 || minute > 59 || second > 59 {
            return Err(bad());
        }
        let mut index = 19;
        if value[index] == b'.' {
            index += 1;
            let start = index;
            while value.get(index).is_some_and(u8::is_ascii_digit) {
                index += 1;
            }
            if index == start || index - start > 9 {
                return Err(bad());
            }
        }
        match value.get(index) {
            Some(b'Z' | b'z') if index + 1 == value.len() => Ok(()),
            Some(b'+' | b'-') if index + 6 == value.len() && value[index + 3] == b':' => {
                if number(index + 1..index + 3).is_some_and(|n| n <= 23)
                    && number(index + 4..index + 6).is_some_and(|n| n <= 59)
                {
                    Ok(())
                } else {
                    Err(bad())
                }
            }
            _ => Err(bad()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewKind {
    Note,
    Text,
    TextBox,
    Callout,
    Ink,
    Line,
    Arrow,
    Rectangle,
    Ellipse,
    Polygon,
    Polyline,
    Highlight,
    Underline,
    Strikeout,
    Squiggly,
    Stamp,
    Redact,
}
impl ReviewKind {
    pub fn is_text(self) -> bool {
        matches!(
            self,
            Self::Text | Self::TextBox | Self::Callout | Self::Stamp
        )
    }
    pub fn is_point(self) -> bool {
        matches!(self, Self::Note | Self::Text | Self::Stamp)
    }
    pub fn is_markup(self) -> bool {
        matches!(
            self,
            Self::Highlight | Self::Underline | Self::Strikeout | Self::Squiggly
        )
    }
    pub fn is_box(self) -> bool {
        matches!(
            self,
            Self::TextBox
                | Self::Callout
                | Self::Rectangle
                | Self::Ellipse
                | Self::Highlight
                | Self::Redact
        )
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewStatus {
    #[default]
    None,
    Accepted,
    Rejected,
    Cancelled,
    Completed,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewSizeAxis {
    #[default]
    Width,
    Height,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewBorderStyle {
    #[default]
    Solid,
    Dashed,
    None,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewTextAlign {
    #[default]
    Left,
    Center,
    Right,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewLineEnding {
    #[default]
    None,
    OpenArrow,
    ClosedArrow,
    Circle,
    Square,
    Diamond,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ReviewColor(pub String);
impl Default for ReviewColor {
    fn default() -> Self {
        Self("#1a1a1a".into())
    }
}
impl ReviewColor {
    pub fn new(value: impl Into<String>) -> ReviewResult<Self> {
        let color = Self(value.into());
        color.validate()?;
        Ok(color)
    }
    pub fn validate(&self) -> ReviewResult<()> {
        if self.0.len() != 7
            || !self.0.starts_with('#')
            || !self.0.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
        {
            return Err(invalid("colors must use #rrggbb"));
        }
        Ok(())
    }
    pub fn rgb(&self) -> ReviewResult<[f32; 3]> {
        self.validate()?;
        let value = u32::from_str_radix(&self.0[1..], 16).map_err(|_| invalid("invalid color"))?;
        Ok([
            ((value >> 16) & 255) as f32 / 255.0,
            ((value >> 8) & 255) as f32 / 255.0,
            (value & 255) as f32 / 255.0,
        ])
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ReviewStyle {
    pub color: ReviewColor,
    pub fill: Option<ReviewColor>,
    pub opacity: f64,
    pub width: f64,
    pub size: f64,
    pub size_axis: ReviewSizeAxis,
    pub rotation: u16,
    pub border_style: ReviewBorderStyle,
    pub align: ReviewTextAlign,
    pub start_ending: ReviewLineEnding,
    pub end_ending: ReviewLineEnding,
}
impl Default for ReviewStyle {
    fn default() -> Self {
        Self {
            color: ReviewColor::default(),
            fill: None,
            opacity: 1.0,
            width: 0.003,
            size: 0.03,
            size_axis: ReviewSizeAxis::Width,
            rotation: 0,
            border_style: ReviewBorderStyle::Solid,
            align: ReviewTextAlign::Left,
            start_ending: ReviewLineEnding::None,
            end_ending: ReviewLineEnding::None,
        }
    }
}
impl ReviewStyle {
    pub fn validate(&self, kind: ReviewKind) -> ReviewResult<()> {
        self.color.validate()?;
        if let Some(fill) = &self.fill {
            fill.validate()?;
        }
        if !self.opacity.is_finite()
            || !(0.0..=1.0).contains(&self.opacity)
            || !self.width.is_finite()
            || !(0.0..=1.0).contains(&self.width)
            || !self.size.is_finite()
            || self.size <= 0.0
            || self.size > 1.0
        {
            return Err(invalid(
                "opacity, stroke width and font/icon size are out of range",
            ));
        }
        if !matches!(self.rotation, 0 | 90 | 180 | 270)
            || (self.rotation != 0 && !kind.is_text() && kind != ReviewKind::Note)
        {
            return Err(invalid(
                "only text and note tools accept quarter-turn local rotation",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ReviewGeometry {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub point: Option<ReviewPoint>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<ReviewPoint>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<Vec<ReviewPoint>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub quads: Vec<ReviewQuad>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub callout: Vec<ReviewPoint>,
}
pub(crate) fn validate_point(point: ReviewPoint) -> ReviewResult<()> {
    if point
        .iter()
        .any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))
    {
        Err(invalid(
            "coordinates must be finite and normalized to [0, 1]",
        ))
    } else {
        Ok(())
    }
}
impl ReviewGeometry {
    pub fn validate(&self, kind: ReviewKind) -> ReviewResult<()> {
        if self.points.len() > 20_000 {
            return Err(invalid("too many path points"));
        }
        if kind.is_point() {
            validate_point(self.point.unwrap_or([0.1, 0.1]))?;
        } else {
            let minimum = if kind == ReviewKind::Polygon { 3 } else { 2 };
            if self.points.len() < minimum || self.points.len() > 20_000 {
                return Err(invalid("incorrect path point count"));
            }
            if matches!(kind, ReviewKind::Line | ReviewKind::Arrow) && self.points.len() != 2 {
                return Err(invalid("lines require exactly two endpoints"));
            }
            if kind.is_box() {
                let (first, last) = (self.points[0], self.points[self.points.len() - 1]);
                if first[0] == last[0] || first[1] == last[1] {
                    return Err(invalid("rectangular annotations require positive area"));
                }
            }
        }
        if self.paths.len() > 1000
            || (!self.paths.is_empty() && kind != ReviewKind::Ink)
            || self.paths.iter().any(|path| path.len() < 2)
            || self.paths.iter().map(Vec::len).sum::<usize>() > 20_000
        {
            return Err(invalid("invalid independent ink strokes"));
        }
        if !self.paths.is_empty() && self.paths[0] != self.points {
            return Err(invalid(
                "the primary ink path must match the first independent stroke",
            ));
        }
        if !self.callout.is_empty()
            && (!(2..=3).contains(&self.callout.len()) || kind != ReviewKind::Callout)
        {
            return Err(invalid("callout leaders require two or three points"));
        }
        if self.quads.len() > 10_000 {
            return Err(invalid("too many text quadrilaterals"));
        }
        for quad in &self.quads {
            let mut sign = 0.0f64;
            for index in 0..4 {
                let (a, b, c) = (quad[index], quad[(index + 1) % 4], quad[(index + 2) % 4]);
                let cross = (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]);
                if cross.abs() <= 1e-12 || (sign != 0.0 && sign.signum() != cross.signum()) {
                    return Err(invalid(
                        "text quadrilaterals must be ordered convex regions with positive area",
                    ));
                }
                sign = cross;
            }
        }
        for point in self.all_points() {
            validate_point(point)?;
        }
        Ok(())
    }
    pub(crate) fn all_points(&self) -> impl Iterator<Item = ReviewPoint> + '_ {
        self.point
            .into_iter()
            .chain(self.points.iter().copied())
            .chain(self.paths.iter().flatten().copied())
            .chain(self.quads.iter().flatten().copied())
            .chain(self.callout.iter().copied())
    }
    pub(crate) fn map(&mut self, mut transform: impl FnMut(ReviewPoint) -> ReviewPoint) {
        if let Some(point) = &mut self.point {
            *point = transform(*point);
        }
        for point in self
            .points
            .iter_mut()
            .chain(self.paths.iter_mut().flatten())
            .chain(self.quads.iter_mut().flatten())
            .chain(self.callout.iter_mut())
        {
            *point = transform(*point);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewReply {
    pub id: ReviewId,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub contents: String,
    pub created_at: ReviewTimestamp,
    pub modified_at: ReviewTimestamp,
    pub in_reply_to: ReviewId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_annotation_id: Option<String>,
    /// Provider/source provenance is opaque to the review editor and survives edits.
    #[serde(default, flatten)]
    pub extensions: BTreeMap<String, serde_json::Value>,
}

/// Only editable reply text belongs in a patch. Identity, creation time, parent
/// links and imported-source provenance are immutable through this API.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct ReplyPatch {
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "reply_patch_text"
    )]
    pub author: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "reply_patch_text"
    )]
    pub contents: Option<String>,
}

fn reply_patch_text<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    // Omitted fields mean no change; explicit null is not a text edit.
    String::deserialize(deserializer).map(Some)
}

impl ReplyPatch {
    pub fn validate(&self) -> ReviewResult<()> {
        if let Some(author) = &self.author {
            validate_text(author, 1000)?;
        }
        if let Some(contents) = &self.contents {
            validate_text(contents, 100_000)?;
            if contents.trim().is_empty() {
                return Err(invalid("a comment reply must contain text"));
            }
        }
        Ok(())
    }
}

impl ReviewReply {
    pub fn new(
        id: ReviewId,
        parent: ReviewId,
        contents: impl Into<String>,
        at: ReviewTimestamp,
    ) -> Self {
        Self {
            id,
            author: String::new(),
            contents: contents.into(),
            created_at: at.clone(),
            modified_at: at,
            in_reply_to: parent,
            source_annotation_id: None,
            extensions: BTreeMap::new(),
        }
    }
    pub fn validate(&self) -> ReviewResult<()> {
        self.id.validate()?;
        self.in_reply_to.validate()?;
        self.created_at.validate()?;
        self.modified_at.validate()?;
        validate_text(&self.author, 1000)?;
        validate_text(&self.contents, 100_000)?;
        if let Some(source) = &self.source_annotation_id {
            validate_text(source, 200)?;
        }
        for key in self.extensions.keys() {
            validate_text(key, 200)?;
            if matches!(
                key.as_str(),
                "id" | "author"
                    | "contents"
                    | "createdAt"
                    | "modifiedAt"
                    | "inReplyTo"
                    | "sourceAnnotationId"
            ) {
                return Err(invalid(
                    "reply provenance cannot shadow a standard record field",
                ));
            }
        }
        Ok(())
    }
    pub fn patched(&self, patch: &ReplyPatch, at: ReviewTimestamp) -> ReviewResult<Self> {
        self.validate()?;
        patch.validate()?;
        at.validate()?;
        let mut next = self.clone();
        if let Some(author) = &patch.author {
            next.author = author.clone();
        }
        if let Some(contents) = &patch.contents {
            next.contents = contents.clone();
        }
        if next == *self {
            return Ok(next);
        }
        next.modified_at = at;
        next.validate()?;
        Ok(next)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewAnnotation {
    pub id: ReviewId,
    pub kind: ReviewKind,
    #[serde(flatten)]
    pub geometry: ReviewGeometry,
    #[serde(flatten)]
    pub style: ReviewStyle,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub contents: String,
    pub created_at: ReviewTimestamp,
    pub modified_at: ReviewTimestamp,
    #[serde(default)]
    pub status: ReviewStatus,
    #[serde(default)]
    pub resolved: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub replies: Vec<ReviewReply>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_annotation_id: Option<String>,
}
pub(crate) fn validate_text(text: &str, maximum: usize) -> ReviewResult<()> {
    if text.len() > maximum * 4
        || text.chars().count() > maximum
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(invalid(
            "review text is too long or contains unsupported controls",
        ));
    }
    Ok(())
}
impl ReviewAnnotation {
    pub fn new(
        id: ReviewId,
        kind: ReviewKind,
        mut geometry: ReviewGeometry,
        at: ReviewTimestamp,
    ) -> ReviewResult<Self> {
        if kind.is_point() && geometry.point.is_none() {
            geometry.point = Some([0.1, 0.1]);
        }
        let mut style = ReviewStyle::default();
        if kind == ReviewKind::Highlight {
            style.color = ReviewColor("#ffd43b".into());
            style.opacity = 0.32;
        }
        if kind == ReviewKind::Arrow {
            style.end_ending = ReviewLineEnding::OpenArrow;
        }
        if matches!(kind, ReviewKind::TextBox | ReviewKind::Callout) {
            style.fill = Some(ReviewColor("#ffffff".into()));
        }
        let annotation = Self {
            id,
            kind,
            geometry,
            style,
            text: if kind == ReviewKind::Stamp {
                "APPROVED".into()
            } else {
                String::new()
            },
            author: String::new(),
            subject: String::new(),
            contents: String::new(),
            created_at: at.clone(),
            modified_at: at,
            status: ReviewStatus::None,
            resolved: false,
            locked: false,
            hidden: false,
            replies: vec![],
            source_annotation_id: None,
        };
        annotation.validate()?;
        Ok(annotation)
    }
    pub fn validate(&self) -> ReviewResult<()> {
        self.id.validate()?;
        self.geometry.validate(self.kind)?;
        self.style.validate(self.kind)?;
        self.created_at.validate()?;
        self.modified_at.validate()?;
        for text in [&self.author, &self.subject] {
            validate_text(text, 1000)?;
        }
        for text in [&self.text, &self.contents] {
            validate_text(text, 100_000)?;
        }
        if let Some(id) = &self.source_annotation_id {
            validate_text(id, 200)?;
        }
        if self.replies.len() > 10_000 {
            return Err(invalid("too many replies"));
        }
        let mut ids = HashSet::from([&self.id]);
        for reply in &self.replies {
            reply.validate()?;
            if !ids.contains(&reply.in_reply_to) {
                return Err(invalid(
                    "reply parents must refer to the root or an earlier reply",
                ));
            }
            if !ids.insert(&reply.id) {
                return Err(ReviewError::DuplicateIdentity(reply.id.to_string()));
            }
        }
        Ok(())
    }
    pub fn ensure_unlocked(&self) -> ReviewResult<()> {
        if self.locked {
            Err(ReviewError::Locked(self.id.to_string()))
        } else {
            Ok(())
        }
    }
    pub fn with_reply(&self, reply: ReviewReply) -> ReviewResult<Self> {
        self.validate()?;
        let mut next = self.clone();
        next.modified_at = reply.modified_at.clone();
        next.replies.push(reply);
        next.validate()?;
        Ok(next)
    }
    /// Edit a reply without changing its identity, creation time, ancestry or
    /// provenance. Locked annotation geometry does not lock its discussion.
    pub fn with_updated_reply(
        &self,
        id: &ReviewId,
        patch: &ReplyPatch,
        at: ReviewTimestamp,
    ) -> ReviewResult<Self> {
        self.validate()?;
        let index = self
            .replies
            .iter()
            .position(|reply| &reply.id == id)
            .ok_or_else(|| ReviewError::MissingAnnotation(id.to_string()))?;
        let updated = self.replies[index].patched(patch, at.clone())?;
        let mut next = self.clone();
        if updated == self.replies[index] {
            return Ok(next);
        }
        next.replies[index] = updated;
        next.modified_at = at;
        next.validate()?;
        Ok(next)
    }
    pub fn without_reply(&self, id: &ReviewId, at: ReviewTimestamp) -> ReviewResult<Self> {
        self.validate()?;
        at.validate()?;
        if !self.replies.iter().any(|reply| &reply.id == id) {
            return Err(ReviewError::MissingAnnotation(id.to_string()));
        }
        let mut next = self.clone();
        let mut removed = HashSet::from([id.clone()]);
        next.replies.retain(|reply| {
            if removed.contains(&reply.id) || removed.contains(&reply.in_reply_to) {
                removed.insert(reply.id.clone());
                false
            } else {
                true
            }
        });
        next.modified_at = at;
        next.validate()?;
        Ok(next)
    }
    pub fn with_resolution(&self, resolved: bool, at: ReviewTimestamp) -> ReviewResult<Self> {
        self.validate()?;
        at.validate()?;
        let mut next = self.clone();
        next.resolved = resolved;
        next.modified_at = at;
        if resolved && next.status == ReviewStatus::None {
            next.status = ReviewStatus::Completed;
        } else if !resolved && next.status == ReviewStatus::Completed {
            next.status = ReviewStatus::None;
        }
        Ok(next)
    }
    /// Fresh identities are supplied by the host; no random generator is hidden in the core.
    pub fn duplicated(
        &self,
        id: ReviewId,
        reply_ids: &[ReviewId],
        at: ReviewTimestamp,
    ) -> ReviewResult<Self> {
        self.validate()?;
        id.validate()?;
        at.validate()?;
        if reply_ids.len() != self.replies.len() {
            return Err(invalid("provide exactly one fresh identity per reply"));
        }
        let original: HashSet<_> = std::iter::once(&self.id)
            .chain(self.replies.iter().map(|r| &r.id))
            .collect();
        let mut fresh = HashSet::new();
        for key in std::iter::once(&id).chain(reply_ids) {
            key.validate()?;
            if original.contains(key) || !fresh.insert(key) {
                return Err(ReviewError::DuplicateIdentity(key.to_string()));
            }
        }
        let map: HashMap<_, _> = std::iter::once((self.id.clone(), id.clone()))
            .chain(
                self.replies
                    .iter()
                    .zip(reply_ids)
                    .map(|(a, b)| (a.id.clone(), b.clone())),
            )
            .collect();
        let mut next = self.clone();
        next.id = id;
        next.created_at = at.clone();
        next.modified_at = at.clone();
        next.locked = false;
        next.source_annotation_id = None;
        for reply in &mut next.replies {
            reply.id = map[&reply.id].clone();
            reply.in_reply_to = map[&reply.in_reply_to].clone();
            reply.created_at = at.clone();
            reply.modified_at = at.clone();
            reply.source_annotation_id = None;
        }
        next.validate()?;
        Ok(next)
    }
    pub(crate) fn allows_locked_replacement(&self, next: &Self) -> bool {
        let mut compare = self.clone();
        compare.status = next.status;
        compare.resolved = next.resolved;
        compare.replies = next.replies.clone();
        compare.modified_at = next.modified_at.clone();
        compare == *next
    }
}
