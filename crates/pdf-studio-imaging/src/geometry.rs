use crate::{ImageError, RgbaImage};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
    pub fn distance(self, other: Self) -> f64 {
        (self.x - other.x).hypot(self.y - other.y)
    }
}

/// Pixel-space corners in clockwise screen order: top-left, top-right,
/// bottom-right, bottom-left. Use `ordered` for unordered input.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Quad {
    pub points: [Point; 4],
}

impl Quad {
    pub fn ordered(mut points: [Point; 4]) -> Result<Self, ImageError> {
        if points.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
            return Err(ImageError::InvalidQuadrilateral);
        }
        let center = Point::new(
            points.iter().map(|p| p.x).sum::<f64>() / 4.0,
            points.iter().map(|p| p.y).sum::<f64>() / 4.0,
        );
        points.sort_by(|a, b| {
            (a.y - center.y)
                .atan2(a.x - center.x)
                .total_cmp(&(b.y - center.y).atan2(b.x - center.x))
        });
        let first = (0..4)
            .min_by(|&a, &b| (points[a].x + points[a].y).total_cmp(&(points[b].x + points[b].y)))
            .unwrap();
        points.rotate_left(first);
        let result = Self { points };
        result.validate_shape()?;
        Ok(result)
    }

    pub fn full_image(width: u32, height: u32) -> Self {
        let x = width.saturating_sub(1) as f64;
        let y = height.saturating_sub(1) as f64;
        Self {
            points: [
                Point::new(0.0, 0.0),
                Point::new(x, 0.0),
                Point::new(x, y),
                Point::new(0.0, y),
            ],
        }
    }

    pub fn area(&self) -> f64 {
        (0..4)
            .map(|i| {
                let a = self.points[i];
                let b = self.points[(i + 1) % 4];
                a.x * b.y - b.x * a.y
            })
            .sum::<f64>()
            .abs()
            * 0.5
    }

    pub fn natural_size(&self) -> (u32, u32) {
        let p = self.points;
        (
            (p[0].distance(p[1]).max(p[3].distance(p[2])).round() as u32).saturating_add(1),
            (p[0].distance(p[3]).max(p[1].distance(p[2])).round() as u32).saturating_add(1),
        )
    }

    pub fn validate(&self, width: u32, height: u32) -> Result<(), ImageError> {
        self.validate_shape()?;
        if self.points.iter().any(|p| {
            p.x < 0.0
                || p.y < 0.0
                || p.x > width.saturating_sub(1) as f64
                || p.y > height.saturating_sub(1) as f64
        }) {
            return Err(ImageError::InvalidQuadrilateral);
        }
        Ok(())
    }

    fn validate_shape(&self) -> Result<(), ImageError> {
        if self
            .points
            .iter()
            .any(|p| !p.x.is_finite() || !p.y.is_finite())
            || self.area() < 1.0
        {
            return Err(ImageError::InvalidQuadrilateral);
        }
        // Positive cross products enforce convex, clockwise screen-space order,
        // rejecting crossed handles and any three collinear vertices.
        for i in 0..4 {
            if cross(
                self.points[i],
                self.points[(i + 1) % 4],
                self.points[(i + 2) % 4],
            ) <= 1e-6
            {
                return Err(ImageError::InvalidQuadrilateral);
            }
        }
        Ok(())
    }
}

pub(crate) fn cross(o: Point, a: Point, b: Point) -> f64 {
    (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CropRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

pub fn crop(image: &RgbaImage, rect: CropRect) -> Result<RgbaImage, ImageError> {
    if rect.width == 0
        || rect.height == 0
        || rect
            .x
            .checked_add(rect.width)
            .is_none_or(|v| v > image.width())
        || rect
            .y
            .checked_add(rect.height)
            .is_none_or(|v| v > image.height())
    {
        return Err(ImageError::InvalidCrop);
    }
    let mut out = RgbaImage::solid(rect.width, rect.height, [255; 4])?;
    let bytes = rect.width as usize * 4;
    for y in 0..rect.height as usize {
        let start = ((rect.y as usize + y) * image.width() as usize + rect.x as usize) * 4;
        out.pixels_mut()[y * bytes..(y + 1) * bytes]
            .copy_from_slice(&image.pixels()[start..start + bytes]);
    }
    Ok(out)
}

/// Solve a normalized destination-to-source homography with partial pivoting.
/// Coordinates are normalized before elimination, avoiding pixel-scale
/// conditioning problems for large images and small crops.
pub fn warp_perspective(
    image: &RgbaImage,
    quad: Quad,
    width: u32,
    height: u32,
) -> Result<RgbaImage, ImageError> {
    quad.validate(image.width(), image.height())?;
    if width < 2 || height < 2 {
        return Err(ImageError::InvalidDimensions);
    }
    let mut out = RgbaImage::solid(width, height, [255; 4])?;
    let norm = image.width().max(image.height()) as f64;
    let mut equations = [[0.0; 9]; 8];
    let dst = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
    for i in 0..4 {
        let (u, v) = dst[i];
        let x = quad.points[i].x / norm;
        let y = quad.points[i].y / norm;
        equations[2 * i] = [u, v, 1.0, 0.0, 0.0, 0.0, -u * x, -v * x, x];
        equations[2 * i + 1] = [0.0, 0.0, 0.0, u, v, 1.0, -u * y, -v * y, y];
    }
    let h = solve(equations)?;
    for y in 0..height {
        let v = y as f64 / (height - 1) as f64;
        for x in 0..width {
            let u = x as f64 / (width - 1) as f64;
            let d = h[6] * u + h[7] * v + 1.0;
            if d.abs() < 1e-10 {
                return Err(ImageError::SingularTransform);
            }
            out.set(
                x,
                y,
                image.bilinear(
                    (h[0] * u + h[1] * v + h[2]) / d * norm,
                    (h[3] * u + h[4] * v + h[5]) / d * norm,
                    [255; 4],
                ),
            );
        }
    }
    Ok(out)
}

fn solve(mut a: [[f64; 9]; 8]) -> Result<[f64; 8], ImageError> {
    for col in 0..8 {
        let pivot = (col..8)
            .max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()))
            .unwrap();
        if a[pivot][col].abs() < 1e-12 {
            return Err(ImageError::SingularTransform);
        }
        a.swap(col, pivot);
        let div = a[col][col];
        for value in a[col].iter_mut().skip(col) {
            *value /= div;
        }
        for row in 0..8 {
            if row != col {
                let factor = a[row][col];
                for j in col..9 {
                    a[row][j] -= factor * a[col][j];
                }
            }
        }
    }
    Ok(std::array::from_fn(|i| a[i][8]))
}

/// Area integration for reduction; alpha-correct bilinear interpolation for
/// enlargement. A reduction is not a nearest-neighbor preview.
pub fn resize(image: &RgbaImage, width: u32, height: u32) -> Result<RgbaImage, ImageError> {
    let mut out = RgbaImage::solid(width, height, [255; 4])?;
    let sx = image.width() as f64 / width as f64;
    let sy = image.height() as f64 / height as f64;
    if sx >= 1.0 && sy >= 1.0 {
        for y in 0..height {
            let y0 = y as f64 * sy;
            let y1 = (y + 1) as f64 * sy;
            for x in 0..width {
                let x0 = x as f64 * sx;
                let x1 = (x + 1) as f64 * sx;
                let mut rgba = [0.0; 4];
                for yy in y0.floor() as u32..(y1.ceil() as u32).min(image.height()) {
                    let wy = (y1.min((yy + 1) as f64) - y0.max(yy as f64)).max(0.0);
                    for xx in x0.floor() as u32..(x1.ceil() as u32).min(image.width()) {
                        let weight = wy * (x1.min((xx + 1) as f64) - x0.max(xx as f64)).max(0.0);
                        let i = (yy as usize * image.width() as usize + xx as usize) * 4;
                        let a = image.pixels()[i + 3] as f64;
                        for (c, value) in rgba.iter_mut().enumerate().take(3) {
                            *value += image.pixels()[i + c] as f64 * a * weight;
                        }
                        rgba[3] += a * weight;
                    }
                }
                let px = if rgba[3] > 0.0 {
                    [
                        (rgba[0] / rgba[3]).round() as u8,
                        (rgba[1] / rgba[3]).round() as u8,
                        (rgba[2] / rgba[3]).round() as u8,
                        (rgba[3] / (sx * sy)).round() as u8,
                    ]
                } else {
                    [0; 4]
                };
                out.set(x, y, px);
            }
        }
    } else {
        for y in 0..height {
            for x in 0..width {
                out.set(
                    x,
                    y,
                    image.bilinear(
                        ((x as f64 + 0.5) * sx - 0.5).clamp(0.0, image.width() as f64 - 1.0),
                        ((y as f64 + 0.5) * sy - 0.5).clamp(0.0, image.height() as f64 - 1.0),
                        [255; 4],
                    ),
                );
            }
        }
    }
    Ok(out)
}

/// Lossless, clockwise multiples of 90 degrees.
pub fn rotate_quarters(image: &RgbaImage, quarters: u8) -> Result<RgbaImage, ImageError> {
    let q = quarters % 4;
    if q == 0 {
        return Ok(image.clone());
    }
    let (w, h) = if q % 2 == 1 {
        (image.height(), image.width())
    } else {
        (image.width(), image.height())
    };
    let mut out = RgbaImage::solid(w, h, [255; 4])?;
    for y in 0..image.height() {
        for x in 0..image.width() {
            let (xx, yy) = match q {
                1 => (image.height() - 1 - y, x),
                2 => (image.width() - 1 - x, image.height() - 1 - y),
                _ => (y, image.width() - 1 - x),
            };
            out.set(xx, yy, image.pixel(x, y).unwrap());
        }
    }
    Ok(out)
}

/// Clockwise rotation around the center; the expanded output never clips the
/// original. Uncovered pixels are opaque white, suitable for paper documents.
pub fn rotate(image: &RgbaImage, degrees: f64) -> Result<RgbaImage, ImageError> {
    if !degrees.is_finite() {
        return Err(ImageError::InvalidParameter("rotation_degrees"));
    }
    let angle = degrees.rem_euclid(360.0);
    let nearest = (angle / 90.0).round();
    if (angle - nearest * 90.0).abs() < 1e-9 {
        return rotate_quarters(image, nearest as u8);
    }
    let (s, c) = angle.to_radians().sin_cos();
    let width = (((image.width() - 1) as f64 * c.abs() + (image.height() - 1) as f64 * s.abs())
        .ceil() as u32)
        .saturating_add(1);
    let height = (((image.width() - 1) as f64 * s.abs() + (image.height() - 1) as f64 * c.abs())
        .ceil() as u32)
        .saturating_add(1);
    let mut out = RgbaImage::solid(width, height, [255; 4])?;
    let cx = (image.width() - 1) as f64 / 2.0;
    let cy = (image.height() - 1) as f64 / 2.0;
    let ox = (width - 1) as f64 / 2.0;
    let oy = (height - 1) as f64 / 2.0;
    for y in 0..height {
        for x in 0..width {
            let dx = x as f64 - ox;
            let dy = y as f64 - oy;
            out.set(
                x,
                y,
                image.bilinear(c * dx + s * dy + cx, -s * dx + c * dy + cy, [255; 4]),
            );
        }
    }
    Ok(out)
}

/// Brown radial distortion coefficients. They describe the distorted source
/// coordinate from an ideal destination coordinate. Zero coefficients are an
/// exact identity; negative k1 can correct barrel distortion.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LensCorrection {
    pub k1: f64,
    pub k2: f64,
}

pub fn correct_lens(
    image: &RgbaImage,
    correction: LensCorrection,
) -> Result<RgbaImage, ImageError> {
    if !correction.k1.is_finite()
        || !correction.k2.is_finite()
        || correction.k1.abs() > 0.5
        || correction.k2.abs() > 0.25
    {
        return Err(ImageError::InvalidParameter("lens coefficients"));
    }
    if correction.k1 == 0.0 && correction.k2 == 0.0 {
        return Ok(image.clone());
    }
    let mut out = RgbaImage::solid(image.width(), image.height(), [255; 4])?;
    let cx = (image.width() - 1) as f64 / 2.0;
    let cy = (image.height() - 1) as f64 / 2.0;
    let scale = image.width().max(image.height()) as f64 / 2.0;
    // Reject folds: r * (1+k1*r²+k2*r⁴) must remain monotone over this frame.
    let max_r2 = (cx * cx + cy * cy) / (scale * scale);
    for i in 0..=64 {
        let r2 = max_r2 * i as f64 / 64.0;
        if 1.0 + 3.0 * correction.k1 * r2 + 5.0 * correction.k2 * r2 * r2 <= 0.05 {
            return Err(ImageError::InvalidParameter("folding lens correction"));
        }
    }
    for y in 0..image.height() {
        for x in 0..image.width() {
            let nx = (x as f64 - cx) / scale;
            let ny = (y as f64 - cy) / scale;
            let r2 = nx * nx + ny * ny;
            let gain = 1.0 + correction.k1 * r2 + correction.k2 * r2 * r2;
            out.set(
                x,
                y,
                image.bilinear(nx * gain * scale + cx, ny * gain * scale + cy, [255; 4]),
            );
        }
    }
    Ok(out)
}
