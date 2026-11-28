use crate::{ImageError, RgbaImage};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilterMode {
    #[default]
    Original,
    Color,
    Grayscale,
    BlackWhite,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Adjustments {
    pub brightness: f32,
    pub contrast: f32,
    pub exposure: f32,
    pub gamma: f32,
    pub saturation: f32,
    pub temperature: f32,
    pub tint: f32,
    pub shadows: f32,
    pub highlights: f32,
    pub sharpness: f32,
    pub denoise: u8,
    pub illumination: f32,
    pub auto_levels: bool,
    /// Blend of bounded luminance CLAHE, 0 preserves the existing recipe.
    pub local_contrast: f32,
    /// Strength of robust bright-paper white balancing.
    pub white_balance: f32,
}

impl Default for Adjustments {
    fn default() -> Self {
        Self {
            brightness: 0.0,
            contrast: 1.0,
            exposure: 0.0,
            gamma: 1.0,
            saturation: 1.0,
            temperature: 0.0,
            tint: 0.0,
            shadows: 0.0,
            highlights: 0.0,
            sharpness: 0.0,
            denoise: 0,
            illumination: 0.0,
            auto_levels: false,
            local_contrast: 0.0,
            white_balance: 0.0,
        }
    }
}

impl Adjustments {
    pub fn validate(&self) -> Result<(), ImageError> {
        for (name, v, min, max) in [
            ("brightness", self.brightness, -1.0, 1.0),
            ("contrast", self.contrast, 0.0, 3.0),
            ("exposure", self.exposure, -4.0, 4.0),
            ("gamma", self.gamma, 0.1, 5.0),
            ("saturation", self.saturation, 0.0, 3.0),
            ("temperature", self.temperature, -1.0, 1.0),
            ("tint", self.tint, -1.0, 1.0),
            ("shadows", self.shadows, -1.0, 1.0),
            ("highlights", self.highlights, -1.0, 1.0),
            ("sharpness", self.sharpness, 0.0, 3.0),
            ("illumination", self.illumination, 0.0, 1.0),
            ("local_contrast", self.local_contrast, 0.0, 1.0),
            ("white_balance", self.white_balance, 0.0, 1.0),
        ] {
            if !v.is_finite() || v < min || v > max {
                return Err(ImageError::InvalidParameter(name));
            }
        }
        if self.denoise > 2 {
            return Err(ImageError::InvalidParameter("denoise"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SauvolaOptions {
    /// Odd local window, in output pixels, between 3 and 501.
    pub window_size: u32,
    pub k: f64,
    pub dynamic_range: f64,
    /// Added to the threshold (negative preserves faint text less aggressively).
    pub bias: f64,
}
impl Default for SauvolaOptions {
    fn default() -> Self {
        Self {
            window_size: 31,
            k: 0.2,
            dynamic_range: 128.0,
            bias: 0.0,
        }
    }
}

/// Sauvola adaptive binarization with exact sliding first/second moments.
/// Runtime is O(width*height), with O(width) statistics storage, independent
/// of the chosen window size. It avoids two full 64-bit integral images.
pub fn sauvola(image: &RgbaImage, options: SauvolaOptions) -> Result<RgbaImage, ImageError> {
    if options.window_size < 3
        || options.window_size > 501
        || options.window_size.is_multiple_of(2)
        || !options.k.is_finite()
        || !(0.0..=1.0).contains(&options.k)
        || !options.dynamic_range.is_finite()
        || options.dynamic_range <= 0.0
        || options.dynamic_range > 255.0
        || !options.bias.is_finite()
        || options.bias.abs() > 255.0
    {
        return Err(ImageError::InvalidParameter("Sauvola threshold"));
    }
    let w = image.width() as usize;
    let h = image.height() as usize;
    let r = options.window_size as usize / 2;
    let gray = image.gray();
    let mut result = image.clone();
    let mut sum = vec![0u64; w];
    let mut squares = vec![0u64; w];
    for yy in 0..=r.min(h - 1) {
        for x in 0..w {
            let v = gray[yy * w + x] as u64;
            sum[x] += v;
            squares[x] += v * v;
        }
    }
    for y in 0..h {
        if y > 0 {
            if let Some(yy) = y.checked_sub(r + 1) {
                for x in 0..w {
                    let v = gray[yy * w + x] as u64;
                    sum[x] -= v;
                    squares[x] -= v * v;
                }
            }
            if y + r < h {
                let yy = y + r;
                for x in 0..w {
                    let v = gray[yy * w + x] as u64;
                    sum[x] += v;
                    squares[x] += v * v;
                }
            }
        }
        let rows = ((y + r).min(h - 1) - y.saturating_sub(r) + 1) as f64;
        let mut s = sum[..=r.min(w - 1)].iter().sum::<u64>();
        let mut ss = squares[..=r.min(w - 1)].iter().sum::<u64>();
        for x in 0..w {
            if x > 0 {
                if let Some(xx) = x.checked_sub(r + 1) {
                    s -= sum[xx];
                    ss -= squares[xx];
                }
                if x + r < w {
                    s += sum[x + r];
                    ss += squares[x + r];
                }
            }
            let n = rows * ((x + r).min(w - 1) - x.saturating_sub(r) + 1) as f64;
            let mean = s as f64 / n;
            let std = (ss as f64 / n - mean * mean).max(0.0).sqrt();
            let threshold =
                mean * (1.0 + options.k * (std / options.dynamic_range - 1.0)) + options.bias;
            let value = if gray[y * w + x] as f64 > threshold {
                255
            } else {
                0
            };
            let i = (y * w + x) * 4;
            result.pixels_mut()[i..i + 3].fill(value);
        }
    }
    Ok(result)
}

/// Estimate paper illumination on a coarse grid from each block's upper
/// luminance percentile, smooth the grid, and apply bounded multiplicative
/// gains. Text does not bleed into a full-resolution blur of the background.
/// This assumes predominantly plain paper; turn it off for photographic pages.
pub fn normalize_illumination(image: &RgbaImage, strength: f32) -> Result<RgbaImage, ImageError> {
    if !strength.is_finite() || !(0.0..=1.0).contains(&strength) {
        return Err(ImageError::InvalidParameter("illumination"));
    }
    if strength == 0.0 {
        return Ok(image.clone());
    }
    let w = image.width() as usize;
    let h = image.height() as usize;
    let block = ((w.min(h) / 12).clamp(16, 96)).max(1);
    let gw = w.div_ceil(block);
    let gh = h.div_ceil(block);
    let gray = image.gray();
    let mut grid = vec![0f32; gw * gh];
    let mut global = [0u64; 256];
    for (by, row) in grid.chunks_exact_mut(gw).enumerate() {
        for (bx, item) in row.iter_mut().enumerate() {
            let mut hist = [0u64; 256];
            let mut count = 0;
            for y in by * block..((by + 1) * block).min(h) {
                for x in bx * block..((bx + 1) * block).min(w) {
                    hist[gray[y * w + x] as usize] += 1;
                    count += 1;
                }
            }
            *item = quantile(&hist, (count as f64 * 0.85) as u64) as f32;
            for i in 0..256 {
                global[i] += hist[i];
            }
        }
    }
    let reference = quantile(&global, (w as f64 * h as f64 * 0.90) as u64).max(64) as f32;
    for _ in 0..2 {
        let input = grid.clone();
        for y in 0..gh {
            for x in 0..gw {
                let mut sum = 0.0;
                let mut weight = 0.0;
                for dy in -1i32..=1 {
                    for dx in -1i32..=1 {
                        let xx = (x as i32 + dx).clamp(0, gw as i32 - 1) as usize;
                        let yy = (y as i32 + dy).clamp(0, gh as i32 - 1) as usize;
                        let ww = if dx == 0 { 2.0 } else { 1.0 } * if dy == 0 { 2.0 } else { 1.0 };
                        sum += input[yy * gw + xx] * ww;
                        weight += ww;
                    }
                }
                grid[y * gw + x] = sum / weight;
            }
        }
    }
    let mut out = image.clone();
    for y in 0..h {
        for x in 0..w {
            let gx = ((x as f32 + 0.5) / block as f32 - 0.5).clamp(0.0, (gw - 1) as f32);
            let gy = ((y as f32 + 0.5) / block as f32 - 0.5).clamp(0.0, (gh - 1) as f32);
            let x0 = gx.floor() as usize;
            let y0 = gy.floor() as usize;
            let x1 = (x0 + 1).min(gw - 1);
            let y1 = (y0 + 1).min(gh - 1);
            let fx = gx - x0 as f32;
            let fy = gy - y0 as f32;
            let background = (grid[y0 * gw + x0] * (1.0 - fx) + grid[y0 * gw + x1] * fx)
                * (1.0 - fy)
                + (grid[y1 * gw + x0] * (1.0 - fx) + grid[y1 * gw + x1] * fx) * fy;
            let gain = (reference / background.max(16.0)).clamp(0.5, 4.0);
            let i = (y * w + x) * 4;
            for c in 0..3 {
                let original = image.pixels()[i + c] as f32;
                out.pixels_mut()[i + c] = (original + (original * gain - original) * strength)
                    .clamp(0.0, 255.0)
                    .round() as u8;
            }
        }
    }
    Ok(out)
}

pub fn adjust(
    image: &RgbaImage,
    settings: &Adjustments,
    mode: FilterMode,
) -> Result<RgbaImage, ImageError> {
    settings.validate()?;
    if *settings == Adjustments::default()
        && matches!(mode, FilterMode::Original | FilterMode::Color)
    {
        return Ok(image.clone());
    }
    let mut result = image.clone();
    for _ in 0..settings.denoise {
        result = median3(&result)?;
    }
    if settings.white_balance > 0.0 {
        result = crate::enhancement::balance_paper(&result, settings.white_balance)?;
    }
    if settings.illumination > 0.0 {
        result = normalize_illumination(&result, settings.illumination)?;
    }
    if settings.local_contrast > 0.0 {
        result = crate::enhancement::local_contrast(&result, settings.local_contrast)?;
    }
    let (black, white) = if settings.auto_levels {
        let gray = result.gray();
        let mut histogram = [0u64; 256];
        for value in &gray {
            histogram[*value as usize] += 1;
        }
        let b = quantile(&histogram, (gray.len() as f64 * 0.005) as u64) as f32 / 255.0;
        let w = quantile(&histogram, (gray.len() as f64 * 0.995) as u64) as f32 / 255.0;
        if w - b > 0.02 { (b, w) } else { (0.0, 1.0) }
    } else {
        (0.0, 1.0)
    };
    let exposure = 2f32.powf(settings.exposure);
    let mut gamma_lut = [0u8; 4096];
    for (i, v) in gamma_lut.iter_mut().enumerate() {
        *v = ((i as f32 / 4095.0).powf(1.0 / settings.gamma) * 255.0).round() as u8;
    }
    for px in result.pixels_mut().as_chunks_mut::<4>().0 {
        let mut rgb = [
            px[0] as f32 / 255.0,
            px[1] as f32 / 255.0,
            px[2] as f32 / 255.0,
        ];
        let lum = rgb[0] * 0.2126 + rgb[1] * 0.7152 + rgb[2] * 0.0722;
        let tone = settings.shadows * (1.0 - lum).powi(3) * 0.35
            + settings.highlights * lum.powi(3) * 0.35;
        for c in &mut rgb {
            *c = ((*c - black) / (white - black) * exposure + settings.brightness + tone - 0.5)
                * settings.contrast
                + 0.5;
        }
        rgb[0] += settings.temperature * 0.08;
        rgb[2] -= settings.temperature * 0.08;
        rgb[1] += settings.tint * 0.06;
        let lum = rgb[0] * 0.2126 + rgb[1] * 0.7152 + rgb[2] * 0.0722;
        for c in 0..3 {
            let value = if matches!(mode, FilterMode::Grayscale | FilterMode::BlackWhite) {
                lum
            } else {
                lum + (rgb[c] - lum) * settings.saturation
            };
            px[c] = gamma_lut[(value.clamp(0.0, 1.0) * 4095.0).round() as usize];
        }
    }
    if settings.sharpness > 0.0 {
        result = unsharp(&result, settings.sharpness)?;
    }
    Ok(result)
}

fn median3(image: &RgbaImage) -> Result<RgbaImage, ImageError> {
    let mut result = image.clone();
    let w = image.width() as i32;
    let h = image.height() as i32;
    for y in 0..h {
        for x in 0..w {
            for c in 0..3 {
                let mut values = [0u8; 9];
                let mut n = 0;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let xx = (x + dx).clamp(0, w - 1);
                        let yy = (y + dy).clamp(0, h - 1);
                        values[n] =
                            image.pixels()[(yy as usize * w as usize + xx as usize) * 4 + c];
                        n += 1;
                    }
                }
                values.select_nth_unstable(4);
                result.pixels_mut()[(y as usize * w as usize + x as usize) * 4 + c] = values[4];
            }
        }
    }
    Ok(result)
}

fn unsharp(image: &RgbaImage, amount: f32) -> Result<RgbaImage, ImageError> {
    let mut result = image.clone();
    let w = image.width() as i32;
    let h = image.height() as i32;
    for y in 0..h {
        for x in 0..w {
            for c in 0..3 {
                let mut sum = 0f32;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let xx = (x + dx).clamp(0, w - 1);
                        let yy = (y + dy).clamp(0, h - 1);
                        let weight = if dx == 0 { 2 } else { 1 } * if dy == 0 { 2 } else { 1 };
                        sum += image.pixels()[(yy as usize * w as usize + xx as usize) * 4 + c]
                            as f32
                            * weight as f32;
                    }
                }
                let i = (y as usize * w as usize + x as usize) * 4 + c;
                let v = image.pixels()[i] as f32;
                // A small deadband avoids boosting sensor noise in flat paper.
                let delta = v - sum / 16.0;
                result.pixels_mut()[i] = if delta.abs() < 2.0 {
                    image.pixels()[i]
                } else {
                    (v + amount * delta).clamp(0.0, 255.0).round() as u8
                };
            }
        }
    }
    Ok(result)
}

pub(crate) fn quantile(histogram: &[u64; 256], rank: u64) -> u8 {
    let mut sum = 0u64;
    for (i, count) in histogram.iter().enumerate() {
        sum += *count;
        if sum > rank {
            return i as u8;
        }
    }
    255
}

pub(crate) fn otsu(gray: &[u8]) -> u8 {
    let mut hist = [0u64; 256];
    for &v in gray {
        hist[v as usize] += 1;
    }
    let total = gray.len() as f64;
    let sum = hist
        .iter()
        .enumerate()
        .map(|(i, &n)| i as f64 * n as f64)
        .sum::<f64>();
    let mut wb = 0.0;
    let mut sb = 0.0;
    let mut best = -1.0;
    let mut threshold = 127;
    for (i, &n) in hist.iter().enumerate() {
        wb += n as f64;
        sb += i as f64 * n as f64;
        if wb == 0.0 {
            continue;
        }
        let wf = total - wb;
        if wf == 0.0 {
            break;
        }
        let diff = sb / wb - (sum - sb) / wf;
        let variance = wb * wf * diff * diff;
        if variance > best {
            best = variance;
            threshold = i as u8;
        }
    }
    threshold
}
