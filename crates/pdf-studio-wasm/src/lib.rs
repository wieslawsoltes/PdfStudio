//! Browser-worker bridge. All image algorithms live in platform-neutral Rust crates.
use pdf_studio_imaging::{detect_document, estimate_skew, process, DetectionOptions, PipelineSettings, RgbaImage};
use wasm_bindgen::prelude::*;

fn js_error(error: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&error.to_string())
}

#[wasm_bindgen]
pub fn engine_version() -> String { env!("CARGO_PKG_VERSION").to_string() }

#[wasm_bindgen]
pub fn detect(rgba: &[u8], width: u32, height: u32, options: &str) -> Result<String, JsValue> {
    let image = RgbaImage::new(width, height, rgba.to_vec()).map_err(js_error)?;
    let options: DetectionOptions = serde_json::from_str(options).map_err(js_error)?;
    let result = detect_document(&image, &options).map_err(js_error)?;
    serde_json::to_string(&result).map_err(js_error)
}

#[wasm_bindgen]
pub fn skew(rgba: &[u8], width: u32, height: u32, max_degrees: f64) -> Result<String, JsValue> {
    let image = RgbaImage::new(width, height, rgba.to_vec()).map_err(js_error)?;
    let result = estimate_skew(&image, max_degrees).map_err(js_error)?;
    serde_json::to_string(&result).map_err(js_error)
}

/// RGBA pixels and dimensions returned without JSON expansion of pixel data.
#[wasm_bindgen]
pub struct ProcessedImage { width: u32, height: u32, pixels: Vec<u8> }

#[wasm_bindgen]
impl ProcessedImage {
    #[wasm_bindgen(getter)]
    pub fn width(&self) -> u32 { self.width }
    #[wasm_bindgen(getter)]
    pub fn height(&self) -> u32 { self.height }
    pub fn take_pixels(&mut self) -> Vec<u8> { std::mem::take(&mut self.pixels) }
}

#[wasm_bindgen]
pub fn process_image(rgba: &[u8], width: u32, height: u32, settings: &str) -> Result<ProcessedImage, JsValue> {
    let image = RgbaImage::new(width, height, rgba.to_vec()).map_err(js_error)?;
    let settings: PipelineSettings = serde_json::from_str(settings).map_err(js_error)?;
    let output = process(&image, &settings).map_err(js_error)?;
    Ok(ProcessedImage { width: output.width(), height: output.height(), pixels: output.into_pixels() })
}
