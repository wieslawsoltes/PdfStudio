use crate::filters::otsu;
use crate::{ImageError, RgbaImage, resize};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SkewEstimate {
    /// Clockwise correction angle, suitable for passing directly to `rotate`.
    pub degrees: f64,
    pub confidence: f64,
}

/// Search the horizontal text projection profile from coarse to fine. The
/// search uses a bounded, downsampled foreground set; applying its result still
/// rotates the original image at full resolution.
pub fn estimate_skew(image: &RgbaImage, max_degrees: f64) -> Result<SkewEstimate, ImageError> {
    if !max_degrees.is_finite() || max_degrees <= 0.0 || max_degrees > 20.0 {
        return Err(ImageError::InvalidParameter("deskew search angle"));
    }
    let scale = (700.0 / image.width().max(image.height()) as f64).min(1.0);
    let w = (image.width() as f64 * scale).round().max(1.0) as u32;
    let h = (image.height() as f64 * scale).round().max(1.0) as u32;
    let preview = if w != image.width() || h != image.height() {
        resize(image, w, h)?
    } else {
        image.clone()
    };
    if w < 30 || h < 30 {
        return Ok(SkewEstimate::default());
    }
    let gray = preview.gray();
    let threshold = otsu(&gray).clamp(32, 200);
    let margin_x = (w / 30).max(1);
    let margin_y = (h / 30).max(1);
    let mut points = Vec::<(f64, f64)>::new();
    let cx = (w - 1) as f64 / 2.0;
    let cy = (h - 1) as f64 / 2.0;
    for y in margin_y..h - margin_y {
        for x in margin_x..w - margin_x {
            if gray[(y * w + x) as usize] <= threshold {
                points.push((x as f64 - cx, y as f64 - cy));
            }
        }
    }
    if points.len() < 100 || points.len() as f64 > 0.45 * (w * h) as f64 {
        return Ok(SkewEstimate::default());
    }
    let step = points.len().div_ceil(40_000);
    let points = points.into_iter().step_by(step).collect::<Vec<_>>();
    let bins = ((w as f64).hypot(h as f64)).ceil() as usize + 4;
    let mut histogram = vec![0.0f64; bins];
    let mut scores = Vec::new();
    let mut best = (0.0, 0.0);
    let steps = (max_degrees * 2.0 / 0.5).ceil() as i32;
    for i in 0..=steps {
        let angle = -max_degrees + 2.0 * max_degrees * i as f64 / steps as f64;
        let value = score(&points, angle, &mut histogram);
        scores.push(value);
        if value > best.1 {
            best = (angle, value);
        }
    }
    let center = best.0;
    for i in -10..=10 {
        let angle = (center + i as f64 * 0.05).clamp(-max_degrees, max_degrees);
        let value = score(&points, angle, &mut histogram);
        if value > best.1 {
            best = (angle, value);
        }
    }
    scores.sort_by(f64::total_cmp);
    let baseline = scores[scores.len() / 2];
    let confidence = if best.1 > 0.0 {
        ((best.1 - baseline) / best.1).clamp(0.0, 1.0)
    } else {
        0.0
    };
    Ok(SkewEstimate {
        degrees: if confidence < 0.10 { 0.0 } else { best.0 },
        confidence,
    })
}

fn score(points: &[(f64, f64)], angle: f64, histogram: &mut [f64]) -> f64 {
    histogram.fill(0.0);
    let (s, c) = angle.to_radians().sin_cos();
    let center = (histogram.len() - 1) as f64 / 2.0;
    for &(x, y) in points {
        let yy = s * x + c * y + center;
        let index = yy.floor() as usize;
        let fraction = yy - index as f64;
        if index + 1 < histogram.len() {
            histogram[index] += 1.0 - fraction;
            histogram[index + 1] += fraction;
        }
    }
    histogram.iter().map(|v| v * v).sum()
}
