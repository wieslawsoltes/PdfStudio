use crate::{DocumentError, Result};
use serde::{Deserialize, Serialize};

pub const POINTS_PER_MM: f32 = 72.0 / 25.4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PaperSize {
    #[default]
    A4,
    A3,
    A5,
    Letter,
    Legal,
    Tabloid,
    Image,
    Custom {
        width_mm: f32,
        height_mm: f32,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Orientation {
    #[default]
    Portrait,
    Landscape,
    Auto,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageFit {
    #[default]
    Contain,
    Cover,
    Stretch,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Margins {
    pub top_mm: f32,
    pub right_mm: f32,
    pub bottom_mm: f32,
    pub left_mm: f32,
}

impl Default for Margins {
    fn default() -> Self {
        Self::uniform(8.0)
    }
}

impl Margins {
    pub const fn uniform(mm: f32) -> Self {
        Self {
            top_mm: mm,
            right_mm: mm,
            bottom_mm: mm,
            left_mm: mm,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageLayout {
    pub paper: PaperSize,
    pub orientation: Orientation,
    pub margins: Margins,
    pub fit: ImageFit,
    /// Used to determine physical size with PaperSize::Image, not to resample.
    pub dpi: f32,
    pub background: [f32; 3],
}

impl Default for PageLayout {
    fn default() -> Self {
        Self {
            paper: PaperSize::A4,
            orientation: Orientation::Portrait,
            margins: Margins::default(),
            fit: ImageFit::Contain,
            dpi: 300.0,
            background: [1.0; 3],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageGeometry {
    pub width: f32,
    pub height: f32,
    /// Image placement in PDF points, measured from bottom-left.
    pub image: [f32; 4],
    /// Content clipping rectangle, measured from bottom-left.
    pub clip: [f32; 4],
    /// Maps the unrotated image's unit square (bottom-left origin) into PDF space.
    pub image_matrix: [f32; 6],
}

impl PageGeometry {
    /// Convert normalized image coordinates with a top-left origin into PDF points.
    pub fn point(&self, x: f32, y: f32) -> [f32; 2] {
        let [a, b, c, d, e, f] = self.image_matrix;
        [a * x + c * (1.0 - y) + e, b * x + d * (1.0 - y) + f]
    }
}

impl PageLayout {
    pub fn geometry(&self, width_px: u32, height_px: u32, rotation: u8) -> Result<PageGeometry> {
        if width_px == 0 || height_px == 0 || rotation > 3 {
            return Err(DocumentError::InvalidLayout(
                "image dimensions and quarter turns must be valid".into(),
            ));
        }
        if !self.dpi.is_finite() || !(36.0..=2400.0).contains(&self.dpi) {
            return Err(DocumentError::InvalidLayout(
                "DPI must be between 36 and 2400".into(),
            ));
        }
        if self
            .background
            .iter()
            .any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
        {
            return Err(DocumentError::InvalidLayout(
                "background channels must be in [0, 1]".into(),
            ));
        }
        let m = self.margins;
        if [m.top_mm, m.right_mm, m.bottom_mm, m.left_mm]
            .iter()
            .any(|v| !v.is_finite() || *v < 0.0)
        {
            return Err(DocumentError::InvalidLayout(
                "margins must be finite and nonnegative".into(),
            ));
        }
        let (iw, ih) = if rotation % 2 == 0 {
            (width_px as f32, height_px as f32)
        } else {
            (height_px as f32, width_px as f32)
        };
        let (mut w, mut h) = match self.paper {
            PaperSize::A4 => (210.0 * POINTS_PER_MM, 297.0 * POINTS_PER_MM),
            PaperSize::A3 => (297.0 * POINTS_PER_MM, 420.0 * POINTS_PER_MM),
            PaperSize::A5 => (148.0 * POINTS_PER_MM, 210.0 * POINTS_PER_MM),
            PaperSize::Letter => (612.0, 792.0),
            PaperSize::Legal => (612.0, 1008.0),
            PaperSize::Tabloid => (792.0, 1224.0),
            PaperSize::Custom {
                width_mm,
                height_mm,
            } => (width_mm * POINTS_PER_MM, height_mm * POINTS_PER_MM),
            PaperSize::Image => (
                iw / self.dpi * 72.0 + (m.left_mm + m.right_mm) * POINTS_PER_MM,
                ih / self.dpi * 72.0 + (m.top_mm + m.bottom_mm) * POINTS_PER_MM,
            ),
        };
        // Image-size paper is already oriented according to the processed image.
        if self.paper != PaperSize::Image {
            let landscape = match self.orientation {
                Orientation::Portrait => false,
                Orientation::Landscape => true,
                Orientation::Auto => iw > ih,
            };
            if (w > h) != landscape {
                std::mem::swap(&mut w, &mut h);
            }
        }
        if !w.is_finite()
            || !h.is_finite()
            || !(1.0..=14400.0).contains(&w)
            || !(1.0..=14400.0).contains(&h)
        {
            return Err(DocumentError::InvalidLayout(
                "page dimensions must be finite, positive and at most 200 inches".into(),
            ));
        }
        let left = m.left_mm * POINTS_PER_MM;
        let bottom = m.bottom_mm * POINTS_PER_MM;
        let aw = w - left - m.right_mm * POINTS_PER_MM;
        let ah = h - bottom - m.top_mm * POINTS_PER_MM;
        if aw <= 0.0 || ah <= 0.0 {
            return Err(DocumentError::InvalidLayout(
                "margins leave no usable page area".into(),
            ));
        }
        let (pw, ph) = match self.fit {
            ImageFit::Stretch => (aw, ah),
            ImageFit::Contain => {
                let s = (aw / iw).min(ah / ih);
                (iw * s, ih * s)
            }
            ImageFit::Cover => {
                let s = (aw / iw).max(ah / ih);
                (iw * s, ih * s)
            }
        };
        let x = left + (aw - pw) * 0.5;
        let y = bottom + (ah - ph) * 0.5;
        let image_matrix = match rotation {
            0 => [pw, 0.0, 0.0, ph, x, y],
            1 => [0.0, -ph, pw, 0.0, x, y + ph],
            2 => [-pw, 0.0, 0.0, -ph, x + pw, y + ph],
            3 => [0.0, ph, -pw, 0.0, x + pw, y],
            _ => unreachable!(),
        };
        Ok(PageGeometry {
            width: w,
            height: h,
            image: [x, y, pw, ph],
            clip: [left, bottom, aw, ah],
            image_matrix,
        })
    }
}
