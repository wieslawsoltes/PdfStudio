use super::{
    ReviewAnnotation, ReviewBorderStyle, ReviewError, ReviewKind, ReviewLineEnding, ReviewPageSize,
    ReviewPoint, ReviewResult, ReviewTextAlign,
};
use crate::{Annotation, Bounds, Point};

fn point(p: ReviewPoint) -> Point {
    Point::new(p[0] as f32, p[1] as f32)
}
fn bounds(a: ReviewPoint, b: ReviewPoint) -> Bounds {
    Bounds {
        x: a[0].min(b[0]) as f32,
        y: a[1].min(b[1]) as f32,
        width: (a[0] - b[0]).abs() as f32,
        height: (a[1] - b[1]).abs() as f32,
    }
}
impl ReviewAnnotation {
    /// Checked conversion into the existing Rust image-PDF overlay renderer.
    ///
    /// `placement` is the processed image's physical width/height in PDF points,
    /// before any legacy `Page.rotation`. The review records must be expressed
    /// in that unrotated image frame. Use the native browser adapter for full
    /// editable PDF comments; this function deliberately does not discard styles
    /// or turn redaction proposals into recoverable vector rectangles.
    pub fn to_legacy_overlays(&self, placement: ReviewPageSize) -> ReviewResult<Vec<Annotation>> {
        self.validate()?;
        placement.validate()?;
        let unsupported = |reason: &str| ReviewError::UnsupportedFlattening {
            id: self.id.to_string(),
            reason: reason.into(),
        };
        if self.kind == ReviewKind::Redact {
            return Err(unsupported(
                "redaction requires an isolated raster pipeline",
            ));
        }
        if self.hidden {
            return Ok(vec![]);
        }
        if self.style.border_style == ReviewBorderStyle::Dashed {
            return Err(unsupported(
                "dashed strokes require the full appearance writer",
            ));
        }
        if self.style.border_style == ReviewBorderStyle::None
            && !matches!(self.kind, ReviewKind::Rectangle | ReviewKind::Text)
        {
            return Err(unsupported(
                "nonstandard stroke suppression requires the full appearance writer",
            ));
        }
        if self.style.start_ending != ReviewLineEnding::None
            || self.style.end_ending != ReviewLineEnding::None
        {
            return Err(unsupported(
                "line endings require the full appearance writer",
            ));
        }
        let color = self.style.color.rgb()?;
        let basis = self.sizing_basis(placement);
        let width = (self.style.width * basis) as f32;
        let opacity = self.style.opacity as f32;
        let output = match self.kind {
            ReviewKind::Text => {
                if self.style.rotation != 0
                    || self.style.opacity != 1.0
                    || self.style.fill.is_some()
                    || self.style.align != ReviewTextAlign::Left
                {
                    return Err(unsupported(
                        "local text rotation, alignment, alpha or fill requires the full appearance writer",
                    ));
                }
                vec![Annotation::Text {
                    at: point(self.geometry.point.unwrap_or([0.1, 0.1])),
                    text: self.text.clone(),
                    size: (self.style.size * basis) as f32,
                    color,
                }]
            }
            ReviewKind::Rectangle => {
                let rect = bounds(
                    self.geometry.points[0],
                    self.geometry.points[self.geometry.points.len() - 1],
                );
                let mut overlays = vec![];
                if let Some(fill) = &self.style.fill {
                    overlays.push(Annotation::Rectangle {
                        bounds: rect,
                        color: fill.rgb()?,
                        width: width.max(0.01),
                        fill: true,
                        opacity,
                    });
                }
                if self.style.border_style != ReviewBorderStyle::None && width > 0.0 {
                    overlays.push(Annotation::Rectangle {
                        bounds: rect,
                        color,
                        width,
                        fill: false,
                        opacity,
                    });
                }
                overlays
            }
            ReviewKind::Highlight => {
                let mut overlays = vec![];
                for q in self.text_quads() {
                    if (q[0][1] - q[1][1]).abs() > 1e-9
                        || (q[2][1] - q[3][1]).abs() > 1e-9
                        || (q[0][0] - q[3][0]).abs() > 1e-9
                        || (q[1][0] - q[2][0]).abs() > 1e-9
                    {
                        return Err(unsupported(
                            "non-axis-aligned highlight quads require the full appearance writer",
                        ));
                    }
                    overlays.push(Annotation::Highlight {
                        bounds: bounds(q[0], q[2]),
                        color,
                        opacity,
                    });
                }
                overlays
            }
            ReviewKind::Ink => {
                let paths = if self.geometry.paths.is_empty() {
                    vec![&self.geometry.points]
                } else {
                    self.geometry.paths.iter().collect()
                };
                paths
                    .into_iter()
                    .map(|path| Annotation::Ink {
                        points: path.iter().copied().map(point).collect(),
                        color,
                        width,
                        opacity,
                    })
                    .collect()
            }
            ReviewKind::Line | ReviewKind::Polyline => vec![Annotation::Ink {
                points: self.geometry.points.iter().copied().map(point).collect(),
                color,
                width,
                opacity,
            }],
            ReviewKind::Underline | ReviewKind::Strikeout => self
                .text_quads()
                .into_iter()
                .map(|q| {
                    let (a, b) = if self.kind == ReviewKind::Strikeout {
                        (
                            [(q[0][0] + q[3][0]) / 2.0, (q[0][1] + q[3][1]) / 2.0],
                            [(q[1][0] + q[2][0]) / 2.0, (q[1][1] + q[2][1]) / 2.0],
                        )
                    } else {
                        (q[3], q[2])
                    };
                    Annotation::Line {
                        from: point(a),
                        to: point(b),
                        color,
                        width,
                        opacity,
                    }
                })
                .collect(),
            _ => {
                return Err(unsupported(
                    "this review tool requires the full native/flattened appearance writer",
                ))
            }
        };
        for annotation in &output {
            annotation
                .validate()
                .map_err(|error| unsupported(&error.to_string()))?;
        }
        Ok(output)
    }
}
