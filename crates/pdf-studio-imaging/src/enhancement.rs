//! Bounded, alpha-preserving document enhancement primitives.
use crate::filters::quantile;
use crate::{ImageError, RgbaImage};

fn strength(value: f32, name: &'static str) -> Result<(), ImageError> {
    if !value.is_finite() || !(0.0..=1.0).contains(&value) {
        return Err(ImageError::InvalidParameter(name));
    }
    Ok(())
}

/// Estimate neutral paper from bright, low-chroma, nontransparent samples.
/// Median channel estimates reject a few colored highlights; bounded gains
/// keep the operation useful on a warm scan without neutralizing colored art.
pub fn balance_paper(image: &RgbaImage, amount: f32) -> Result<RgbaImage, ImageError> {
    strength(amount, "white_balance")?;
    if amount == 0.0 {
        return Ok(image.clone());
    }
    let gray = image.gray();
    let mut hist = [0u64; 256];
    let mut count = 0u64;
    for (i, px) in image.pixels().chunks_exact(4).enumerate() {
        if px[3] >= 224 {
            hist[gray[i] as usize] += 1;
            count += 1;
        }
    }
    if count == 0 {
        return Ok(image.clone());
    }
    let cutoff = quantile(&hist, count * 65 / 100).max(80);
    let mut channels = [[0u64; 256]; 3];
    let mut samples = 0u64;
    for (i, px) in image.pixels().chunks_exact(4).enumerate() {
        let hi = *px[..3].iter().max().unwrap();
        let lo = *px[..3].iter().min().unwrap();
        if px[3] < 224 || gray[i] < cutoff || hi < 80 || hi - lo > hi / 3 {
            continue;
        }
        for c in 0..3 {
            channels[c][px[c] as usize] += 1;
        }
        samples += 1;
    }
    if samples < count.div_ceil(100).max(4) {
        return Ok(image.clone());
    }
    let whites = channels.map(|h| quantile(&h, samples / 2) as f32);
    let target = whites.iter().sum::<f32>() / 3.0;
    let gain = whites.map(|v| (target / v.max(32.0)).clamp(0.75, 1.35));
    let mut out = image.clone();
    for px in out.pixels_mut().chunks_exact_mut(4) {
        if px[3] == 0 {
            continue;
        }
        for c in 0..3 {
            px[c] = (px[c] as f32 * (1.0 + (gain[c] - 1.0) * amount))
                .round()
                .clamp(0.0, 255.0) as u8;
        }
    }
    Ok(out)
}

/// Luminance CLAHE with clipped tile histograms and bilinear LUT interpolation.
/// At most 8x8x256 LUT entries are retained. Uniform tiles keep an identity LUT,
/// avoiding artificial noise and tint in empty paper. Color is retained with
/// one bounded luminance gain per pixel; alpha is never changed.
pub fn local_contrast(image: &RgbaImage, amount: f32) -> Result<RgbaImage, ImageError> {
    strength(amount, "local_contrast")?;
    if amount == 0.0 {
        return Ok(image.clone());
    }
    let (w, h) = (image.width() as usize, image.height() as usize);
    let (gw, gh) = (w.div_ceil(48).clamp(1, 8), h.div_ceil(48).clamp(1, 8));
    let gray = image.gray();
    let mut maps = vec![[0u8; 256]; gw * gh];
    for ty in 0..gh {
        for tx in 0..gw {
            let lut = &mut maps[ty * gw + tx];
            for (i, v) in lut.iter_mut().enumerate() {
                *v = i as u8;
            }
            let mut hist = [0u64; 256];
            let mut count = 0u64;
            for y in ty * h / gh..(ty + 1) * h / gh {
                for x in tx * w / gw..(tx + 1) * w / gw {
                    let i = y * w + x;
                    if image.pixels()[i * 4 + 3] >= 224 {
                        hist[gray[i] as usize] += 1;
                        count += 1;
                    }
                }
            }
            if count == 0
                || quantile(&hist, count * 99 / 100).saturating_sub(quantile(&hist, count / 100))
                    < 5
            {
                continue;
            }
            let limit = (count * 2 / 256).max(1);
            let mut excess = 0;
            for v in &mut hist {
                if *v > limit {
                    excess += *v - limit;
                    *v = limit;
                }
            }
            let base = excess / 256;
            let remainder = excess % 256;
            for v in &mut hist {
                *v += base;
            }
            // Evenly distribute the remainder instead of favoring dark bins.
            for i in 0..remainder {
                hist[(i * 256 / remainder) as usize] += 1;
            }
            let mut cdf = 0u64;
            for (i, v) in lut.iter_mut().enumerate() {
                cdf += hist[i];
                *v = ((cdf * 255 + count / 2) / count).min(255) as u8;
            }
        }
    }
    let mut out = image.clone();
    for y in 0..h {
        let gy = ((y as f32 + 0.5) * gh as f32 / h as f32 - 0.5).clamp(0.0, (gh - 1) as f32);
        let y0 = gy.floor() as usize;
        let y1 = (y0 + 1).min(gh - 1);
        let fy = gy - y0 as f32;
        for x in 0..w {
            let i = y * w + x;
            if image.pixels()[i * 4 + 3] == 0 {
                continue;
            }
            let gx = ((x as f32 + 0.5) * gw as f32 / w as f32 - 0.5).clamp(0.0, (gw - 1) as f32);
            let x0 = gx.floor() as usize;
            let x1 = (x0 + 1).min(gw - 1);
            let fx = gx - x0 as f32;
            let v = gray[i] as usize;
            let upper =
                maps[y0 * gw + x0][v] as f32 * (1.0 - fx) + maps[y0 * gw + x1][v] as f32 * fx;
            let lower =
                maps[y1 * gw + x0][v] as f32 * (1.0 - fx) + maps[y1 * gw + x1][v] as f32 * fx;
            let mapped = upper * (1.0 - fy) + lower * fy;
            let original = gray[i] as f32;
            let target = original + (mapped - original) * amount;
            let gain = (target / original.max(1.0)).clamp(0.5, 2.0);
            for c in 0..3 {
                out.pixels_mut()[i * 4 + c] = (image.pixels()[i * 4 + c] as f32 * gain)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
        }
    }
    Ok(out)
}
