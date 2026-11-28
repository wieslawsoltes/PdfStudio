use crate::{
    Adjustments, CropRect, FilterMode, ImageError, LensCorrection, MeshWarp, Quad, RgbaImage,
    SauvolaOptions, adjust, correct_lens, crop, estimate_skew, resize, rotate, rotate_quarters,
    sauvola, warp_mesh, warp_perspective,
};
use serde::{Deserialize, Serialize};

/// Serializable, non-destructive recipe. Unspecified JSON fields retain neutral
/// defaults, so project files can evolve without silently changing older pages.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PipelineSettings {
    pub quad: Option<Quad>,
    pub output_size: Option<[u32; 2]>,
    pub crop: Option<CropRect>,
    pub rotation_quarters: u8,
    pub rotation_degrees: f64,
    pub deskew: bool,
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
    pub lens: Option<LensCorrection>,
    pub mesh: Option<MeshWarp>,
    pub adjustments: Adjustments,
    pub filter: FilterMode,
    pub sauvola: SauvolaOptions,
}

pub fn process(image: &RgbaImage, settings: &PipelineSettings) -> Result<RgbaImage, ImageError> {
    settings.adjustments.validate()?;
    if *settings == PipelineSettings::default() {
        return Ok(image.clone());
    }
    if !settings.rotation_degrees.is_finite() || settings.rotation_degrees.abs() > 360.0 {
        return Err(ImageError::InvalidParameter("rotation_degrees"));
    }
    let mut current = if let Some(lens) = settings.lens {
        correct_lens(image, lens)?
    } else {
        image.clone()
    };
    if let Some(quad) = settings.quad {
        let (width, height) = quad.natural_size();
        let [width, height] = settings.output_size.unwrap_or([width, height]);
        current = warp_perspective(&current, quad, width, height)?;
    } else if let Some([width, height]) = settings.output_size {
        current = resize(&current, width, height)?;
    }
    if let Some(mesh) = &settings.mesh {
        current = warp_mesh(&current, mesh, current.width(), current.height())?;
    }
    if let Some(rect) = settings.crop {
        current = crop(&current, rect)?;
    }
    if !settings.rotation_quarters.is_multiple_of(4) {
        current = rotate_quarters(&current, settings.rotation_quarters)?;
    }
    if settings.flip_horizontal || settings.flip_vertical {
        let mut out = RgbaImage::solid(current.width(), current.height(), [255; 4])?;
        for y in 0..current.height() {
            for x in 0..current.width() {
                let xx = if settings.flip_horizontal {
                    current.width() - 1 - x
                } else {
                    x
                };
                let yy = if settings.flip_vertical {
                    current.height() - 1 - y
                } else {
                    y
                };
                out.set(x, y, current.pixel(xx, yy).unwrap());
            }
        }
        current = out;
    }
    let mut angle = settings.rotation_degrees;
    if settings.deskew {
        let estimate = estimate_skew(&current, 12.0)?;
        if estimate.confidence >= 0.15 {
            angle += estimate.degrees;
        }
    }
    if angle.abs() > 0.01 {
        current = rotate(&current, angle)?;
    }
    current = adjust(&current, &settings.adjustments, settings.filter)?;
    if settings.filter == FilterMode::BlackWhite {
        current = sauvola(&current, settings.sauvola)?;
    }
    Ok(current)
}
