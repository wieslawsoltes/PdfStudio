use super::{
    invalid, record::validate_point, ReviewAnnotation, ReviewBorderStyle, ReviewKind,
    ReviewLineEnding, ReviewPoint, ReviewQuad, ReviewResult, ReviewSizeAxis, ReviewTextAlign,
    ReviewTimestamp,
};
use serde::{Deserialize, Serialize};

/// Pixel or point dimensions of the processed image. Use one consistent unit.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReviewPageSize {
    pub width: f64,
    pub height: f64,
}
impl ReviewPageSize {
    pub fn new(width: f64, height: f64) -> ReviewResult<Self> {
        let size = Self { width, height };
        size.validate()?;
        Ok(size)
    }
    pub fn validate(self) -> ReviewResult<()> {
        if [self.width, self.height]
            .iter()
            .any(|n| !n.is_finite() || *n <= 0.0 || *n > 1_000_000_000.0)
        {
            Err(invalid(
                "page dimensions must be positive, finite and at most one billion units",
            ))
        } else {
            Ok(())
        }
    }
    pub fn swapped(self) -> Self {
        Self {
            width: self.height,
            height: self.width,
        }
    }
    fn physical(self, point: ReviewPoint) -> ReviewPoint {
        [point[0] * self.width, point[1] * self.height]
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReviewBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
impl ReviewBounds {
    pub fn validate_target(self) -> ReviewResult<()> {
        validate_point([self.x, self.y])?;
        validate_point([self.x + self.width, self.y + self.height])?;
        if self.width <= 0.0 || self.height <= 0.0 {
            Err(invalid("resize bounds require positive area"))
        } else {
            Ok(())
        }
    }
    pub fn contains(self, point: ReviewPoint) -> bool {
        point[0] >= self.x
            && point[0] <= self.x + self.width
            && point[1] >= self.y
            && point[1] <= self.y + self.height
    }
}
/// Inject a native text shaper when its font metrics differ from the bundled font.
pub trait ReviewTextMetrics {
    fn measure(&self, text: &str, size: f64) -> f64;
}
/// Deterministic glyph advances from the same bundled font used by Rust export.
/// Complex-script shaping is a host responsibility, exposed through the trait.
pub struct DejaVuReviewMetrics {
    face: ttf_parser::Face<'static>,
}
impl DejaVuReviewMetrics {
    pub fn new() -> ReviewResult<Self> {
        let face = ttf_parser::Face::parse(include_bytes!("../../assets/DejaVuSans.ttf"), 0)
            .map_err(|_| invalid("bundled font could not be parsed"))?;
        Ok(Self { face })
    }
}
impl ReviewTextMetrics for DejaVuReviewMetrics {
    fn measure(&self, text: &str, size: f64) -> f64 {
        text.chars()
            .map(|c| {
                self.face
                    .glyph_index(c)
                    .and_then(|id| self.face.glyph_hor_advance(id))
                    .unwrap_or(0) as f64
            })
            .sum::<f64>()
            * size
            / f64::from(self.face.units_per_em())
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct ReviewTextLine {
    pub text: String,
    pub x: f64,
    pub y: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ReviewTextLayout {
    pub anchor: ReviewPoint,
    pub right: ReviewPoint,
    pub down: ReviewPoint,
    pub size: f64,
    pub width: f64,
    pub height: f64,
    pub padding: f64,
    pub lines: Vec<ReviewTextLine>,
}
impl ReviewTextLayout {
    pub fn point(&self, x: f64, y: f64) -> ReviewPoint {
        [
            self.anchor[0] + x * self.right[0] + y * self.down[0],
            self.anchor[1] + x * self.right[1] + y * self.down[1],
        ]
    }
    pub fn corners(&self) -> ReviewQuad {
        [
            self.point(0.0, 0.0),
            self.point(self.width, 0.0),
            self.point(self.width, self.height),
            self.point(0.0, self.height),
        ]
    }
}
fn axes(rotation: u16) -> (ReviewPoint, ReviewPoint) {
    match rotation {
        90 => ([0.0, 1.0], [-1.0, 0.0]),
        180 => ([-1.0, 0.0], [0.0, -1.0]),
        270 => ([0.0, -1.0], [1.0, 0.0]),
        _ => ([1.0, 0.0], [0.0, 1.0]),
    }
}
fn checked_measure(metrics: &impl ReviewTextMetrics, text: &str, size: f64) -> ReviewResult<f64> {
    let width = metrics.measure(text, size);
    if !width.is_finite() || width < 0.0 {
        Err(invalid(
            "text metrics returned a negative or non-finite advance",
        ))
    } else {
        Ok(width)
    }
}
impl ReviewAnnotation {
    pub fn sizing_basis(&self, page: ReviewPageSize) -> f64 {
        match self.style.size_axis {
            ReviewSizeAxis::Width => page.width,
            ReviewSizeAxis::Height => page.height,
        }
    }
    pub fn text_layout(
        &self,
        page: ReviewPageSize,
        metrics: &impl ReviewTextMetrics,
    ) -> ReviewResult<ReviewTextLayout> {
        self.validate()?;
        page.validate()?;
        if !self.kind.is_text() {
            return Err(invalid("this tool has no text layout"));
        }
        let size = self.style.size * self.sizing_basis(page);
        let (right, down) = axes(self.style.rotation);
        let mut anchor = page.physical(self.geometry.point.unwrap_or([0.1, 0.1]));
        let (mut box_width, mut box_height, mut padding) = (f64::INFINITY, f64::INFINITY, 0.0);
        if matches!(self.kind, ReviewKind::TextBox | ReviewKind::Callout) {
            let (a, b) = (
                self.geometry.points[0],
                self.geometry.points[self.geometry.points.len() - 1],
            );
            let (left, top, right_edge, bottom) = (
                a[0].min(b[0]) * page.width,
                a[1].min(b[1]) * page.height,
                a[0].max(b[0]) * page.width,
                a[1].max(b[1]) * page.height,
            );
            anchor = [
                [left, top],
                [right_edge, top],
                [right_edge, bottom],
                [left, bottom],
            ][usize::from(self.style.rotation / 90)];
            (box_width, box_height) = if self.style.rotation % 180 == 0 {
                (right_edge - left, bottom - top)
            } else {
                (bottom - top, right_edge - left)
            };
            padding = (size * 0.25).min(box_width / 8.0).min(box_height / 8.0);
        }
        let mut lines = Vec::<String>::new();
        let text = self
            .text
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .replace('\t', "    ");
        for paragraph in text.split('\n') {
            if !box_width.is_finite() {
                lines.push(paragraph.to_owned());
                continue;
            }
            let mut line = String::new();
            for word in paragraph.split_inclusive(char::is_whitespace) {
                let candidate = format!("{line}{word}");
                if !line.is_empty()
                    && checked_measure(metrics, &candidate, size)?
                        > (box_width - padding * 2.0).max(f64::EPSILON)
                {
                    lines.push(line.trim_end().to_owned());
                    line = word.trim_start().to_owned();
                } else {
                    line = candidate;
                }
            }
            lines.push(line);
        }
        let widths = lines
            .iter()
            .map(|line| checked_measure(metrics, line, size))
            .collect::<ReviewResult<Vec<_>>>()?;
        let mut width = if box_width.is_finite() {
            box_width
        } else {
            widths.iter().copied().fold(size * 0.25, f64::max)
        };
        let mut height = if box_height.is_finite() {
            box_height
        } else {
            size * (1.2 * lines.len().max(1) as f64 + 0.15)
        };
        let mut positioned: Vec<_> = lines
            .into_iter()
            .zip(widths)
            .enumerate()
            .map(|(index, (text, advance))| ReviewTextLine {
                text,
                x: padding
                    + match self.style.align {
                        ReviewTextAlign::Left => 0.0,
                        ReviewTextAlign::Center => (width - 2.0 * padding - advance) / 2.0,
                        ReviewTextAlign::Right => width - 2.0 * padding - advance,
                    },
                y: padding + size * (1.0 + index as f64 * 1.2),
            })
            .collect();
        if self.kind == ReviewKind::Stamp {
            width += size * 0.7;
            height = size * 1.6;
            positioned = vec![ReviewTextLine {
                text: self.text.clone(),
                x: size * 0.35,
                y: size * 1.15,
            }];
        }
        Ok(ReviewTextLayout {
            anchor,
            right,
            down,
            size,
            width,
            height,
            padding,
            lines: positioned,
        })
    }
    pub fn text_quads(&self) -> Vec<ReviewQuad> {
        if !self.geometry.quads.is_empty() {
            return self.geometry.quads.clone();
        }
        let (Some(a), Some(b)) = (self.geometry.points.first(), self.geometry.points.last()) else {
            return vec![];
        };
        let (x, y, right, bottom) = (
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[0].max(b[0]),
            a[1].max(b[1]),
        );
        vec![[[x, y], [right, y], [right, bottom], [x, bottom]]]
    }
    pub fn bounds(
        &self,
        page: ReviewPageSize,
        metrics: &impl ReviewTextMetrics,
    ) -> ReviewResult<ReviewBounds> {
        self.validate()?;
        page.validate()?;
        let basis = self.sizing_basis(page);
        let stroke = if self.style.border_style == ReviewBorderStyle::None {
            0.0
        } else {
            self.style.width * basis
        };
        let mut points: Vec<ReviewPoint> = if self.kind.is_text() {
            self.text_layout(page, metrics)?.corners().into()
        } else if self.kind == ReviewKind::Note {
            let anchor = page.physical(self.geometry.point.unwrap_or([0.1, 0.1]));
            let (right, down) = axes(self.style.rotation);
            let side = self.style.size * basis;
            ReviewTextLayout {
                anchor,
                right,
                down,
                size: side,
                width: side,
                height: side,
                padding: 0.0,
                lines: vec![],
            }
            .corners()
            .into()
        } else if !self.geometry.quads.is_empty() {
            self.geometry
                .quads
                .iter()
                .flatten()
                .map(|p| page.physical(*p))
                .collect()
        } else if !self.geometry.paths.is_empty() {
            self.geometry
                .paths
                .iter()
                .flatten()
                .map(|p| page.physical(*p))
                .collect()
        } else {
            self.geometry
                .points
                .iter()
                .map(|p| page.physical(*p))
                .collect()
        };
        points.extend(self.geometry.callout.iter().map(|p| page.physical(*p)));
        let endings = matches!(self.kind, ReviewKind::Arrow | ReviewKind::Callout)
            || self.style.start_ending != ReviewLineEnding::None
            || self.style.end_ending != ReviewLineEnding::None;
        let margin = if matches!(self.kind, ReviewKind::Redact | ReviewKind::Highlight) {
            0.0
        } else if endings {
            stroke * 5.0
        } else if self.kind == ReviewKind::Squiggly {
            stroke * 1.5
        } else {
            stroke * 0.5
        };
        let (mut left, mut top, mut right, mut bottom) = (
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        );
        for p in points {
            left = left.min(p[0]);
            top = top.min(p[1]);
            right = right.max(p[0]);
            bottom = bottom.max(p[1]);
        }
        Ok(ReviewBounds {
            x: (left - margin) / page.width,
            y: (top - margin) / page.height,
            width: (right - left + margin * 2.0) / page.width,
            height: (bottom - top + margin * 2.0) / page.height,
        })
    }
    pub fn translated(&self, delta: ReviewPoint, at: ReviewTimestamp) -> ReviewResult<Self> {
        self.validate()?;
        self.ensure_unlocked()?;
        at.validate()?;
        if delta.iter().any(|n| !n.is_finite()) {
            return Err(invalid("translation must be finite"));
        }
        let mut next = self.clone();
        if self.kind.is_point() && next.geometry.point.is_none() {
            next.geometry.point = Some([0.1, 0.1]);
        }
        let points: Vec<_> = next.geometry.all_points().collect();
        let mut delta = delta;
        for axis in 0..2 {
            let minimum = points.iter().map(|p| p[axis]).fold(1.0, f64::min);
            let maximum = points.iter().map(|p| p[axis]).fold(0.0, f64::max);
            delta[axis] = delta[axis].clamp(-minimum, 1.0 - maximum);
        }
        next.geometry.map(|p| {
            [
                (p[0] + delta[0]).clamp(0.0, 1.0),
                (p[1] + delta[1]).clamp(0.0, 1.0),
            ]
        });
        next.modified_at = at;
        next.validate()?;
        Ok(next)
    }
    pub fn resized(
        &self,
        target: ReviewBounds,
        page: ReviewPageSize,
        metrics: &impl ReviewTextMetrics,
        at: ReviewTimestamp,
    ) -> ReviewResult<Self> {
        self.validate()?;
        self.ensure_unlocked()?;
        target.validate_target()?;
        at.validate()?;
        let bounds = self.bounds(page, metrics)?;
        if bounds.width <= 0.0 || bounds.height <= 0.0 {
            return Err(invalid("zero-area geometry cannot be resized"));
        }
        let (sx, sy) = (target.width / bounds.width, target.height / bounds.height);
        let mut next = self.clone();
        if self.kind.is_point() && next.geometry.point.is_none() {
            next.geometry.point = Some([0.1, 0.1]);
        }
        next.geometry.map(|p| {
            [
                (target.x + (p[0] - bounds.x) * sx).clamp(0.0, 1.0),
                (target.y + (p[1] - bounds.y) * sy).clamp(0.0, 1.0),
            ]
        });
        if self.kind.is_text() || self.kind == ReviewKind::Note {
            next.style.size = (next.style.size * sx.min(sy)).min(1.0);
        }
        next.modified_at = at;
        next.validate()?;
        Ok(next)
    }
    /// Page rotation intentionally transforms locked records along with their page.
    pub fn rotated_quarter_turns(&self, turns: i32) -> ReviewResult<Self> {
        self.validate()?;
        let turns = turns.rem_euclid(4);
        let mut next = self.clone();
        if turns == 0 {
            return Ok(next);
        }
        if self.kind.is_point() && next.geometry.point.is_none() {
            next.geometry.point = Some([0.1, 0.1]);
        }
        next.geometry.map(|mut p| {
            for _ in 0..turns {
                p = [1.0 - p[1], p[0]];
            }
            p
        });
        if turns % 2 != 0 {
            next.style.size_axis = match next.style.size_axis {
                ReviewSizeAxis::Width => ReviewSizeAxis::Height,
                ReviewSizeAxis::Height => ReviewSizeAxis::Width,
            };
        }
        if self.kind.is_text() || self.kind == ReviewKind::Note {
            next.style.rotation = ((i32::from(next.style.rotation) + turns * 90) % 360) as u16;
        }
        next.validate()?;
        Ok(next)
    }
    pub fn hit_test(
        &self,
        point: ReviewPoint,
        page: ReviewPageSize,
        metrics: &impl ReviewTextMetrics,
        tolerance: f64,
    ) -> ReviewResult<bool> {
        self.validate()?;
        validate_point(point)?;
        page.validate()?;
        if !tolerance.is_finite() || tolerance < 0.0 {
            return Err(invalid("hit-test tolerance must be finite and nonnegative"));
        }
        if self.hidden {
            return Ok(false);
        }
        let bounds = self.bounds(page, metrics)?;
        if point[0] < bounds.x - tolerance / page.width
            || point[0] > bounds.x + bounds.width + tolerance / page.width
            || point[1] < bounds.y - tolerance / page.height
            || point[1] > bounds.y + bounds.height + tolerance / page.height
        {
            return Ok(false);
        }
        let p = page.physical(point);
        let radius = tolerance + self.style.width * self.sizing_basis(page) / 2.0;
        if self.kind == ReviewKind::Note {
            return Ok(true);
        }
        if self.kind.is_text() {
            let layout = self.text_layout(page, metrics)?;
            let offset = [p[0] - layout.anchor[0], p[1] - layout.anchor[1]];
            let x = offset[0] * layout.right[0] + offset[1] * layout.right[1];
            let y = offset[0] * layout.down[0] + offset[1] * layout.down[1];
            if x >= -tolerance
                && x <= layout.width + tolerance
                && y >= -tolerance
                && y <= layout.height + tolerance
            {
                return Ok(true);
            }
            let leader: Vec<_> = self
                .geometry
                .callout
                .iter()
                .map(|p| page.physical(*p))
                .collect();
            return Ok(path_hit(&leader, p, radius, false));
        }
        if self.kind.is_markup() || self.kind == ReviewKind::Redact {
            for quad in self.text_quads() {
                let q = quad.map(|p| page.physical(p));
                if matches!(self.kind, ReviewKind::Highlight | ReviewKind::Redact) {
                    if polygon_contains(&q, p) || path_hit(&q, p, radius, true) {
                        return Ok(true);
                    }
                } else {
                    let (a, b) = if self.kind == ReviewKind::Strikeout {
                        (midpoint(q[0], q[3]), midpoint(q[1], q[2]))
                    } else {
                        (q[3], q[2])
                    };
                    if segment_distance(p, a, b)
                        <= radius
                            + if self.kind == ReviewKind::Squiggly {
                                self.style.width * self.sizing_basis(page)
                            } else {
                                0.0
                            }
                    {
                        return Ok(true);
                    }
                }
            }
            return Ok(false);
        }
        if self.kind == ReviewKind::Ink && !self.geometry.paths.is_empty() {
            return Ok(self.geometry.paths.iter().any(|path| {
                path_hit(
                    &path.iter().map(|p| page.physical(*p)).collect::<Vec<_>>(),
                    p,
                    radius,
                    false,
                )
            }));
        }
        let mut points: Vec<_> = self
            .geometry
            .points
            .iter()
            .map(|p| page.physical(*p))
            .collect();
        if matches!(self.kind, ReviewKind::Ellipse | ReviewKind::Rectangle) {
            let (a, b) = (points[0], points[points.len() - 1]);
            let (left, top, right, bottom) = (
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[0].max(b[0]),
                a[1].max(b[1]),
            );
            if self.kind == ReviewKind::Ellipse {
                let (rx, ry) = ((right - left) / 2.0, (bottom - top) / 2.0);
                let radial =
                    ((p[0] - (left + right) / 2.0) / rx).hypot((p[1] - (top + bottom) / 2.0) / ry);
                return Ok((self.style.fill.is_some() && radial <= 1.0)
                    || (radial - 1.0).abs() * rx.min(ry) <= radius);
            }
            points = vec![[left, top], [right, top], [right, bottom], [left, bottom]];
        }
        let closed = matches!(self.kind, ReviewKind::Rectangle | ReviewKind::Polygon);
        if closed && self.style.fill.is_some() && polygon_contains(&points, p) {
            return Ok(true);
        }
        Ok(path_hit(&points, p, radius, closed))
    }
}
fn midpoint(a: ReviewPoint, b: ReviewPoint) -> ReviewPoint {
    [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]
}
fn segment_distance(p: ReviewPoint, a: ReviewPoint, b: ReviewPoint) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let denominator = dx * dx + dy * dy;
    let t = if denominator == 0.0 {
        0.0
    } else {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / denominator).clamp(0.0, 1.0)
    };
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}
fn path_hit(points: &[ReviewPoint], p: ReviewPoint, radius: f64, closed: bool) -> bool {
    points
        .windows(2)
        .any(|pair| segment_distance(p, pair[0], pair[1]) <= radius)
        || (closed
            && points.len() >= 3
            && segment_distance(p, points[points.len() - 1], points[0]) <= radius)
}
fn polygon_contains(points: &[ReviewPoint], p: ReviewPoint) -> bool {
    let mut inside = false;
    if points.len() < 3 {
        return false;
    }
    let mut previous = points[points.len() - 1];
    for current in points {
        if (current[1] > p[1]) != (previous[1] > p[1])
            && p[0]
                < (previous[0] - current[0]) * (p[1] - current[1]) / (previous[1] - current[1])
                    + current[0]
        {
            inside = !inside;
        }
        previous = *current;
    }
    inside
}
