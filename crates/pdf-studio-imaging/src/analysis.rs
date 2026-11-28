//! Reproducible scan diagnostics and conservative automatic recipe selection.
use crate::filters::quantile;
use crate::{
    Adjustments, DetectionOptions, DocumentDetection, ImageError, Point, Quad, RgbaImage,
    SkewEstimate, detect_document, estimate_skew, resize, warp_perspective,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ScanOptions {
    pub detect_page: bool,
    pub aspect_ratio: Option<f64>,
    pub detection: DetectionOptions,
}
impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            detect_page: true,
            aspect_ratio: None,
            detection: DetectionOptions::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScanQuality {
    /// Bright-paper luminance, 0..255, measured on an analysis image.
    pub paper_brightness: f64,
    /// Difference of the 98th and 2nd luminance percentiles, 0..255.
    pub contrast: f64,
    /// Difference of coarse paper-background percentiles divided by 255.
    pub shadow_range: f64,
    pub neutral_fraction: f64,
    pub clipped_highlight_fraction: f64,
    /// Mean squared four-neighbor Laplacian; a diagnostic, not an accuracy score.
    pub edge_energy: f64,
    pub foreground_fraction: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScanAnalysis {
    pub detection: DocumentDetection,
    pub quality: ScanQuality,
    pub skew: SkewEstimate,
    pub recommended: Adjustments,
    pub paper_like: bool,
    pub summary: String,
    pub warnings: Vec<String>,
}

pub fn analyze_scan(image: &RgbaImage, options: &ScanOptions) -> Result<ScanAnalysis, ImageError> {
    if options
        .aspect_ratio
        .is_some_and(|v| !v.is_finite() || !(0.1..=10.0).contains(&v))
    {
        return Err(ImageError::InvalidParameter("scan aspect ratio"));
    }
    let detection = if options.detect_page {
        detect_document(image, &options.detection)?
    } else {
        DocumentDetection {
            quad: None,
            confidence: 0.0,
            reason: "Existing page geometry retained".into(),
            analysis_width: image.width(),
            analysis_height: image.height(),
        }
    };
    let scale = (900.0 / image.width().max(image.height()) as f64).min(1.0);
    let w = (image.width() as f64 * scale).round().max(1.0) as u32;
    let h = (image.height() as f64 * scale).round().max(1.0) as u32;
    let mut analysis = resize(image, w, h)?;
    if let Some(quad) = detection.quad.filter(|_| detection.confidence >= 0.60) {
        let sx = (w - 1) as f64 / (image.width() - 1).max(1) as f64;
        let sy = (h - 1) as f64 / (image.height() - 1).max(1) as f64;
        let quad = Quad {
            points: quad.points.map(|p| Point::new(p.x * sx, p.y * sy)),
        };
        let (nw, nh) = quad.natural_size();
        let ratio = options.aspect_ratio.unwrap_or(nw as f64 / nh.max(1) as f64);
        let area = (nw as f64 * nh as f64).min(900.0 * 900.0);
        let rw = (area * ratio).sqrt().round().max(2.0);
        let rh = (area / ratio).sqrt().round().max(2.0);
        let down = (900.0 / rw.max(rh)).min(1.0);
        analysis = warp_perspective(
            &analysis,
            quad,
            (rw * down).round().max(2.0) as u32,
            (rh * down).round().max(2.0) as u32,
        )?;
    }
    let quality = measure_quality(&analysis);
    // This is a content heuristic, deliberately separate from boundary confidence.
    // Colored photographs retain their color and avoid aggressive paper whitening.
    let paper_like = quality.neutral_fraction > 0.62
        && quality.paper_brightness >= 90.0
        && quality.foreground_fraction < 0.72;
    let mut recommended = Adjustments::default();
    if paper_like {
        recommended.auto_levels = quality.contrast >= 12.0;
        recommended.illumination = (quality.shadow_range * 2.4).clamp(0.0, 0.88) as f32;
        recommended.white_balance = 0.8;
        recommended.local_contrast = if quality.contrast < 70.0 { 0.16 } else { 0.05 };
        recommended.sharpness = if quality.edge_energy < 150.0 {
            0.30
        } else {
            0.12
        };
    } else {
        recommended.local_contrast = if quality.contrast < 110.0 { 0.12 } else { 0.0 };
        recommended.sharpness = 0.10;
    }
    // A constant/blank page must not gain invented texture or extreme tonal changes.
    if quality.contrast < 3.0 && quality.edge_energy < 1.0 {
        recommended = Adjustments::default();
    }
    let skew = estimate_skew(&analysis, 12.0)?;
    let mut warnings = Vec::new();
    if options.detect_page && detection.quad.is_none() {
        warnings.push(
            "No reliable page boundary. Review the full image or set crop corners manually.".into(),
        );
    } else if options.detect_page && detection.confidence < 0.75 {
        warnings.push("The page boundary is tentative. Check every crop corner.".into());
    }
    if quality.paper_brightness < 100.0 {
        warnings.push(
            "The capture is dark. More even light can preserve detail better than correction."
                .into(),
        );
    }
    if quality.contrast < 25.0 {
        warnings.push("Low image contrast. Inspect faint text after enhancement.".into());
    }
    if quality.shadow_range > 0.22 {
        warnings
            .push("Uneven illumination detected. Paper lighting correction is available.".into());
    }
    if quality.clipped_highlight_fraction > 0.08 && quality.shadow_range > 0.25 {
        warnings.push(
            "Some highlights are clipped. Inspect pale marks; missing detail cannot be recovered."
                .into(),
        );
    }
    if quality.edge_energy < 14.0 && quality.foreground_fraction > 0.01 && quality.contrast > 25.0 {
        warnings.push("Fine detail may be soft. Review small text at full size.".into());
    }
    let summary = if paper_like {
        if quality.shadow_range > 0.14 {
            "Paper scan with uneven lighting"
        } else {
            "Paper scan with balanced lighting"
        }
    } else {
        "Photographic or colored content; gentle enhancement recommended"
    }
    .into();
    Ok(ScanAnalysis {
        detection,
        quality,
        skew,
        recommended,
        paper_like,
        summary,
        warnings,
    })
}

fn measure_quality(image: &RgbaImage) -> ScanQuality {
    let (w, h) = (image.width() as usize, image.height() as usize);
    let gray = image.gray();
    let mut histogram = [0u64; 256];
    let (mut count, mut neutral, mut clipped) = (0u64, 0u64, 0u64);
    for (i, px) in image.pixels().chunks_exact(4).enumerate() {
        if px[3] < 224 {
            continue;
        }
        histogram[gray[i] as usize] += 1;
        count += 1;
        let hi = *px[..3].iter().max().unwrap();
        let lo = *px[..3].iter().min().unwrap();
        neutral += u64::from(hi.saturating_sub(lo) <= (hi / 3).max(12));
        clipped += u64::from(px[..3].iter().all(|&c| c >= 252));
    }
    let low = quantile(&histogram, count * 2 / 100);
    let high = quantile(&histogram, count * 98 / 100);
    let paper = quantile(&histogram, count * 85 / 100);
    let foreground = histogram[..(paper as usize).saturating_sub(40)]
        .iter()
        .sum::<u64>();
    let mut backgrounds = Vec::new();
    let (gw, gh) = (w.div_ceil(48).clamp(1, 8), h.div_ceil(48).clamp(1, 8));
    for ty in 0..gh {
        for tx in 0..gw {
            let mut local = [0u64; 256];
            let mut n = 0;
            for y in ty * h / gh..(ty + 1) * h / gh {
                for x in tx * w / gw..(tx + 1) * w / gw {
                    let i = y * w + x;
                    if image.pixels()[i * 4 + 3] >= 224 {
                        local[gray[i] as usize] += 1;
                        n += 1;
                    }
                }
            }
            if n > 0 {
                backgrounds.push(quantile(&local, n * 85 / 100));
            }
        }
    }
    backgrounds.sort_unstable();
    let shadow_range = if backgrounds.len() > 1 {
        (backgrounds[backgrounds.len() * 9 / 10] as f64
            - backgrounds[backgrounds.len() / 10] as f64)
            / 255.0
    } else {
        0.0
    };
    let mut energy = 0.0;
    let mut samples = 0;
    if w > 2 && h > 2 {
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let i = y * w + x;
                if image.pixels()[i * 4 + 3] < 224 {
                    continue;
                }
                let lap = 4.0 * gray[i] as f64
                    - gray[i - 1] as f64
                    - gray[i + 1] as f64
                    - gray[i - w] as f64
                    - gray[i + w] as f64;
                energy += lap * lap;
                samples += 1;
            }
        }
    }
    ScanQuality {
        paper_brightness: if count > 0 { paper as f64 } else { 0.0 },
        contrast: high.saturating_sub(low) as f64,
        shadow_range,
        neutral_fraction: neutral as f64 / count.max(1) as f64,
        clipped_highlight_fraction: clipped as f64 / count.max(1) as f64,
        edge_energy: energy / (samples as f64).max(1.0),
        foreground_fraction: foreground as f64 / count.max(1) as f64,
    }
}
