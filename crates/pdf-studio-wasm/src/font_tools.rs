//! Font-file inspection and explicit face extraction independent of a PDF session.
use crate::js_error;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(js_name = inspectFontContainer)]
pub fn inspect_font_container(bytes: &[u8]) -> Result<String, JsValue> {
    let information = pdf_studio_pdf::inspect_font_container(bytes).map_err(js_error)?;
    serde_json::to_string(&information).map_err(js_error)
}

#[wasm_bindgen(js_name = extractFontFace)]
pub fn extract_font_face(bytes: &[u8], index: u32) -> Result<Vec<u8>, JsValue> {
    pdf_studio_pdf::extract_font_face(bytes, index).map_err(js_error)
}
