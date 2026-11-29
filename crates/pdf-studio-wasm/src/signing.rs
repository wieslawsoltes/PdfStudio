use crate::{js_error, parse_json};
use pdf_studio_signing::{prepare_pdf_signature, PreparedPdfSignature, SignatureOptions};
use wasm_bindgen::prelude::*;

/// Worker-owned signing reservation. The application supplies detached DER CMS from
/// its chosen certificate signer; this session never receives or retains private keys.
#[wasm_bindgen]
pub struct PdfSigningSession {
    prepared: Option<PreparedPdfSignature>,
}

#[wasm_bindgen]
impl PdfSigningSession {
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: &[u8], options_json: &str) -> Result<Self, JsValue> {
        if bytes.is_empty() || bytes.len() > 128 * 1024 * 1024 {
            return Err(js_error("Browser signing accepts PDFs up to 128 MiB"));
        }
        let options: SignatureOptions = parse_json(options_json, 64 * 1024, "signature options")?;
        Ok(Self {
            prepared: Some(prepare_pdf_signature(bytes, options).map_err(js_error)?),
        })
    }
    pub fn digest(&self) -> Result<Vec<u8>, JsValue> {
        Ok(self.live()?.sha256_digest().to_vec())
    }
    #[wasm_bindgen(js_name = byteRange)]
    pub fn byte_range(&self) -> Result<String, JsValue> {
        serde_json::to_string(&self.live()?.byte_range()).map_err(js_error)
    }
    /// Optional access for external signers that require streaming the signed content.
    #[wasm_bindgen(js_name = preparedBytes)]
    pub fn prepared_bytes(&self) -> Result<Vec<u8>, JsValue> {
        Ok(self.live()?.as_bytes().to_vec())
    }
    #[wasm_bindgen(js_name = reservedBytes)]
    pub fn reserved_bytes(&self) -> Result<usize, JsValue> {
        Ok(self.live()?.cms_capacity())
    }
    /// A completion attempt consumes the reservation even when the CMS is rejected.
    pub fn complete(&mut self, cms_bytes: &[u8]) -> Result<Vec<u8>, JsValue> {
        self.prepared
            .take()
            .ok_or_else(|| js_error("Signing session is already completed or cancelled"))?
            .complete(cms_bytes)
            .map_err(js_error)
    }
    pub fn cancel(&mut self) {
        self.prepared = None;
    }
}
impl PdfSigningSession {
    fn live(&self) -> Result<&PreparedPdfSignature, JsValue> {
        self.prepared
            .as_ref()
            .ok_or_else(|| js_error("Signing session is already completed or cancelled"))
    }
}
