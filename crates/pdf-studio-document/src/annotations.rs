use crate::{DocumentError, Result};
use serde::{Deserialize, Serialize};

/// Coordinates are normalized to the processed image before page rotation.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
    pub fn validate(&self) -> Result<()> {
        if [self.x, self.y]
            .iter()
            .any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
        {
            Err(DocumentError::InvalidAnnotation(
                "coordinates must be normalized to [0, 1]".into(),
            ))
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Bounds {
    pub fn validate(&self) -> Result<()> {
        Point::new(self.x, self.y).validate()?;
        Point::new(self.x + self.width, self.y + self.height).validate()?;
        if self.width <= 0.0 || self.height <= 0.0 {
            return Err(DocumentError::InvalidAnnotation(
                "bounds must have positive area".into(),
            ));
        }
        Ok(())
    }
}

/// Color channels and opacity are in [0, 1]. Width and font size are PDF points.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Annotation {
    Text {
        at: Point,
        text: String,
        size: f32,
        color: [f32; 3],
    },
    Rectangle {
        bounds: Bounds,
        color: [f32; 3],
        width: f32,
        fill: bool,
        opacity: f32,
    },
    Highlight {
        bounds: Bounds,
        color: [f32; 3],
        opacity: f32,
    },
    Ink {
        points: Vec<Point>,
        color: [f32; 3],
        width: f32,
        opacity: f32,
    },
    Line {
        from: Point,
        to: Point,
        color: [f32; 3],
        width: f32,
        opacity: f32,
    },
}

impl Annotation {
    pub fn validate(&self) -> Result<()> {
        let (color, width, opacity) = match self {
            Self::Text {
                at,
                text,
                size,
                color,
            } => {
                at.validate()?;
                if text.len() > 1_000_000
                    || text
                        .chars()
                        .any(|c| c.is_control() && c != '\n' && c != '\t')
                {
                    return Err(DocumentError::InvalidAnnotation(
                        "text contains unsupported controls or is too long".into(),
                    ));
                }
                (color, *size, 1.0)
            }
            Self::Rectangle {
                bounds,
                color,
                width,
                opacity,
                ..
            } => {
                bounds.validate()?;
                (color, *width, *opacity)
            }
            Self::Highlight {
                bounds,
                color,
                opacity,
            } => {
                bounds.validate()?;
                (color, 1.0, *opacity)
            }
            Self::Ink {
                points,
                color,
                width,
                opacity,
            } => {
                if points.len() < 2 || points.len() > 100_000 {
                    return Err(DocumentError::InvalidAnnotation(
                        "ink needs 2 to 100000 points".into(),
                    ));
                }
                for p in points {
                    p.validate()?;
                }
                (color, *width, *opacity)
            }
            Self::Line {
                from,
                to,
                color,
                width,
                opacity,
            } => {
                from.validate()?;
                to.validate()?;
                (color, *width, *opacity)
            }
        };
        if color
            .iter()
            .any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
            || !opacity.is_finite()
            || !(0.0..=1.0).contains(&opacity)
            || !width.is_finite()
            || !(0.01..=1000.0).contains(&width)
        {
            return Err(DocumentError::InvalidAnnotation(
                "color, opacity, font size or line width is out of range".into(),
            ));
        }
        Ok(())
    }

    pub(crate) fn opacity(&self) -> f32 {
        match self {
            Self::Text { .. } => 1.0,
            Self::Rectangle { opacity, .. }
            | Self::Highlight { opacity, .. }
            | Self::Ink { opacity, .. }
            | Self::Line { opacity, .. } => *opacity,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OcrWord {
    pub text: String,
    pub bounds: Bounds,
    pub confidence: f32,
}

impl OcrWord {
    pub fn validate(&self) -> Result<()> {
        self.bounds.validate()?;
        if self.text.len() > 100_000
            || self.text.chars().any(char::is_control)
            || !self.confidence.is_finite()
            || !(0.0..=100.0).contains(&self.confidence)
        {
            return Err(DocumentError::InvalidAnnotation(
                "invalid OCR word or confidence".into(),
            ));
        }
        Ok(())
    }
}
