use std::fmt;

/// Resource limits apply before allocation, including transformed dimensions.
pub const MAX_PIXELS: u64 = 40_000_000;
pub const MAX_DIMENSION: u32 = 32_768;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImageError {
    InvalidDimensions,
    InvalidBuffer { expected: usize, actual: usize },
    AllocationFailed,
    InvalidQuadrilateral,
    InvalidCrop,
    InvalidParameter(&'static str),
    SingularTransform,
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDimensions => write!(
                f,
                "Image dimensions must be nonzero, at most {MAX_DIMENSION} per axis, and at most {MAX_PIXELS} pixels"
            ),
            Self::InvalidBuffer { expected, actual } => {
                write!(f, "RGBA buffer has {actual} bytes; expected {expected}")
            }
            Self::AllocationFailed => {
                f.write_str("Not enough memory for this image; reduce its resolution")
            }
            Self::InvalidQuadrilateral => f.write_str(
                "Crop corners must form a convex, nondegenerate quadrilateral within the image",
            ),
            Self::InvalidCrop => {
                f.write_str("Crop rectangle must lie inside the image and have positive dimensions")
            }
            Self::InvalidParameter(name) => write!(f, "Invalid image-processing parameter: {name}"),
            Self::SingularTransform => {
                f.write_str("The requested perspective transform is singular or ill-conditioned")
            }
        }
    }
}
impl std::error::Error for ImageError {}

/// Owned, tightly packed sRGB RGBA8 pixels. Alpha is straight, not premultiplied.
/// Fields stay private so every instance is guaranteed to have valid dimensions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaImage {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

impl RgbaImage {
    pub fn new(width: u32, height: u32, data: Vec<u8>) -> Result<Self, ImageError> {
        let expected = byte_len(width, height)?;
        if data.len() != expected {
            return Err(ImageError::InvalidBuffer {
                expected,
                actual: data.len(),
            });
        }
        Ok(Self {
            width,
            height,
            data,
        })
    }

    pub fn solid(width: u32, height: u32, color: [u8; 4]) -> Result<Self, ImageError> {
        let mut data = zeroed(byte_len(width, height)?)?;
        for px in data.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&color);
        }
        Self::new(width, height, data)
    }

    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    pub fn pixels(&self) -> &[u8] {
        &self.data
    }
    pub fn pixels_mut(&mut self) -> &mut [u8] {
        &mut self.data
    }
    pub fn into_pixels(self) -> Vec<u8> {
        self.data
    }

    /// Bounds-checked pixel lookup; returns None for out-of-image coordinates.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = (y as usize * self.width as usize + x as usize) * 4;
        Some(
            self.data[i..i + 4]
                .try_into()
                .expect("validated RGBA image"),
        )
    }

    pub(crate) fn set(&mut self, x: u32, y: u32, px: [u8; 4]) {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        self.data[i..i + 4].copy_from_slice(&px);
    }

    pub(crate) fn gray(&self) -> Vec<u8> {
        self.data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| {
                let value = (54 * p[0] as u32 + 183 * p[1] as u32 + 19 * p[2] as u32 + 128) >> 8;
                // Transparent photographic input is interpreted against white paper.
                ((value * p[3] as u32 + 255 * (255 - p[3] as u32) + 127) / 255) as u8
            })
            .collect()
    }

    pub(crate) fn bilinear(&self, x: f64, y: f64, border: [u8; 4]) -> [u8; 4] {
        if !x.is_finite()
            || !y.is_finite()
            || x < -1e-6
            || y < -1e-6
            || x > self.width as f64 - 1.0 + 1e-6
            || y > self.height as f64 - 1.0 + 1e-6
        {
            return border;
        }
        let x = x.clamp(0.0, self.width as f64 - 1.0);
        let y = y.clamp(0.0, self.height as f64 - 1.0);
        let x0 = x.floor() as u32;
        let y0 = y.floor() as u32;
        let x1 = (x0 + 1).min(self.width - 1);
        let y1 = (y0 + 1).min(self.height - 1);
        let fx = x - x0 as f64;
        let fy = y - y0 as f64;
        let points = [
            (x0, y0, (1.0 - fx) * (1.0 - fy)),
            (x1, y0, fx * (1.0 - fy)),
            (x0, y1, (1.0 - fx) * fy),
            (x1, y1, fx * fy),
        ];
        let mut alpha = 0.0;
        let mut rgb = [0.0; 3];
        for (xx, yy, weight) in points {
            let i = (yy as usize * self.width as usize + xx as usize) * 4;
            let a = self.data[i + 3] as f64;
            alpha += a * weight;
            for (c, value) in rgb.iter_mut().enumerate() {
                *value += self.data[i + c] as f64 * a * weight;
            }
        }
        if alpha < 1e-8 {
            return [0, 0, 0, 0];
        }
        [
            (rgb[0] / alpha).round() as u8,
            (rgb[1] / alpha).round() as u8,
            (rgb[2] / alpha).round() as u8,
            alpha.round() as u8,
        ]
    }
}

pub(crate) fn byte_len(width: u32, height: u32) -> Result<usize, ImageError> {
    let pixels = width as u64 * height as u64;
    if width == 0
        || height == 0
        || width > MAX_DIMENSION
        || height > MAX_DIMENSION
        || pixels > MAX_PIXELS
    {
        return Err(ImageError::InvalidDimensions);
    }
    usize::try_from(pixels * 4).map_err(|_| ImageError::InvalidDimensions)
}

pub(crate) fn zeroed(size: usize) -> Result<Vec<u8>, ImageError> {
    let mut result = Vec::new();
    result
        .try_reserve_exact(size)
        .map_err(|_| ImageError::AllocationFailed)?;
    result.resize(size, 0);
    Ok(result)
}
