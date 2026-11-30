//! Browser-worker bridges to the platform-neutral imaging and PDF engines.
//! Pixel and PDF buffers cross the boundary as typed arrays, never JSON arrays.

mod composer;
mod conversion;
mod editor;
mod font_tools;
mod imaging;
mod signing;

pub use composer::PdfComposer;
pub use conversion::OfficeExportArtifact;
pub use editor::{PdfCheckpointArtifact, PdfEditorSession};
pub use font_tools::*;
pub use imaging::{analyze, detect, process_image, skew, ProcessedImage};
pub use signing::*;

use serde::de::DeserializeOwned;
use wasm_bindgen::prelude::*;

const MAX_SETTINGS_BYTES: usize = 1024 * 1024;

pub(crate) fn js_error(error: impl std::fmt::Display) -> JsValue {
    JsError::new(&error.to_string()).into()
}

pub(crate) fn parse_json<T: DeserializeOwned>(
    json: &str,
    limit: usize,
    name: &str,
) -> Result<T, JsValue> {
    if json.len() > limit {
        return Err(js_error(format!(
            "{name} JSON exceeds the {limit}-byte limit"
        )));
    }
    serde_json::from_str(json).map_err(|error| js_error(format!("Invalid {name} JSON: {error}")))
}

#[wasm_bindgen]
pub fn engine_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
