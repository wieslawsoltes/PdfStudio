use crate::{js_error, parse_json, MAX_SETTINGS_BYTES};
use pdf_studio_imaging::{
    analyze_scan, detect_document, estimate_skew, process, DetectionOptions, ImageError,
    PipelineSettings, RgbaImage, ScanOptions, MAX_DIMENSION, MAX_PIXELS,
};
use wasm_bindgen::prelude::*;

/// Validate before cloning the input into the owned Rust image. wasm-bindgen
/// already borrowed the typed array in Wasm memory; an invalid buffer must not
/// trigger another large allocation.
pub(crate) fn rgba_image(rgba: &[u8], width: u32, height: u32) -> Result<RgbaImage, JsValue> {
    let pixels = u64::from(width) * u64::from(height);
    if width == 0
        || height == 0
        || width > MAX_DIMENSION
        || height > MAX_DIMENSION
        || pixels > MAX_PIXELS
    {
        return Err(js_error(ImageError::InvalidDimensions));
    }
    let expected = (pixels * 4) as usize;
    if rgba.len() != expected {
        return Err(js_error(ImageError::InvalidBuffer {
            expected,
            actual: rgba.len(),
        }));
    }
    RgbaImage::new(width, height, rgba.to_vec()).map_err(js_error)
}

#[wasm_bindgen]
pub fn detect(rgba: &[u8], width: u32, height: u32, options: &str) -> Result<String, JsValue> {
    let options: DetectionOptions = parse_json(options, MAX_SETTINGS_BYTES, "detection options")?;
    let image = rgba_image(rgba, width, height)?;
    let result = detect_document(&image, &options).map_err(js_error)?;
    serde_json::to_string(&result).map_err(js_error)
}

#[wasm_bindgen]
pub fn skew(rgba: &[u8], width: u32, height: u32, max_degrees: f64) -> Result<String, JsValue> {
    let image = rgba_image(rgba, width, height)?;
    let result = estimate_skew(&image, max_degrees).map_err(js_error)?;
    serde_json::to_string(&result).map_err(js_error)
}

#[wasm_bindgen]
pub fn analyze(rgba: &[u8], width: u32, height: u32, options: &str) -> Result<String, JsValue> {
    let options: ScanOptions = parse_json(options, MAX_SETTINGS_BYTES, "scan analysis options")?;
    let image = rgba_image(rgba, width, height)?;
    let result = analyze_scan(&image, &options).map_err(js_error)?;
    serde_json::to_string(&result).map_err(js_error)
}

#[wasm_bindgen]
pub struct ProcessedImage {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

#[wasm_bindgen]
impl ProcessedImage {
    #[wasm_bindgen(getter)]
    pub fn width(&self) -> u32 {
        self.width
    }

    #[wasm_bindgen(getter)]
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Move out the result once. Further calls return an empty buffer, and the
    /// JS owner can release the wrapper immediately with `.free()`.
    pub fn take_pixels(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.pixels)
    }
}

#[wasm_bindgen]
pub fn process_image(
    rgba: &[u8],
    width: u32,
    height: u32,
    settings: &str,
) -> Result<ProcessedImage, JsValue> {
    let settings: PipelineSettings =
        parse_json(settings, MAX_SETTINGS_BYTES, "processing settings")?;
    let image = rgba_image(rgba, width, height)?;
    let output = process(&image, &settings).map_err(js_error)?;
    Ok(ProcessedImage {
        width: output.width(),
        height: output.height(),
        pixels: output.into_pixels(),
    })
}
