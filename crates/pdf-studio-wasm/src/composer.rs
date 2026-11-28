use crate::{imaging::rgba_image, js_error, parse_json};
use pdf_studio_document::{export_pdf, Document, ExportOptions, ImageData, PageImage};
use wasm_bindgen::prelude::*;

const MAX_DOCUMENT_JSON_BYTES: usize = 16 * 1024 * 1024;
const MAX_EXPORT_JSON_BYTES: usize = 64 * 1024;
const MAX_COMPOSER_PAGES: usize = 500;
const MAX_RETAINED_IMAGE_BYTES: usize = 256 * 1024 * 1024;

/// Reusable typed-array PDF bridge. Uses the same document/layout/annotation/OCR
/// core as native hosts, with explicit browser memory and lifecycle bounds.
///
/// Page identifiers are Rust u64 values and therefore JavaScript `bigint`.
/// `finish` consumes retained images only on success; a missing-image error can
/// be corrected by supplying the missing page and calling `finish` again.
#[wasm_bindgen]
pub struct PdfComposer {
    document: Option<Document>,
    options: ExportOptions,
    images: Vec<PageImage>,
    retained_bytes: usize,
    total_pages: usize,
}

#[wasm_bindgen]
impl PdfComposer {
    #[wasm_bindgen(js_name = begin)]
    pub fn begin(document_json: &str, options_json: &str) -> Result<PdfComposer, JsValue> {
        let document: Document = parse_json(document_json, MAX_DOCUMENT_JSON_BYTES, "document")?;
        let options: ExportOptions =
            parse_json(options_json, MAX_EXPORT_JSON_BYTES, "PDF export options")?;
        document.validate().map_err(js_error)?;
        if document.pages.is_empty() {
            return Err(js_error("Add at least one page before exporting"));
        }
        if document.pages.len() > MAX_COMPOSER_PAGES {
            return Err(js_error(format!(
                "Browser PDF composition supports at most {MAX_COMPOSER_PAGES} pages"
            )));
        }
        if options.compression_level > 9 {
            return Err(js_error("PDF compression level must be between 0 and 9"));
        }
        let total_pages = document.pages.len();
        Ok(Self {
            document: Some(document),
            options,
            images: Vec::new(),
            retained_bytes: 0,
            total_pages,
        })
    }

    #[wasm_bindgen(getter, js_name = totalPages)]
    pub fn total_pages(&self) -> usize {
        self.total_pages
    }

    #[wasm_bindgen(getter, js_name = suppliedPages)]
    pub fn supplied_pages(&self) -> usize {
        self.images.len()
    }

    #[wasm_bindgen(getter, js_name = retainedBytes)]
    pub fn retained_bytes(&self) -> usize {
        self.retained_bytes
    }

    /// Processed, straight-alpha sRGB pixels. Page.rotation is applied by the
    /// PDF core, so pass rotation=0 when the host already rotated these pixels.
    #[wasm_bindgen(js_name = pushRgba)]
    pub fn push_rgba(
        &mut self,
        page_id: u64,
        rgba: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), JsValue> {
        self.validate_push(page_id, rgba.len())?;
        let image = rgba_image(rgba, width, height)?;
        self.retain(PageImage {
            page_id,
            width,
            height,
            data: ImageData::Rgba(image.into_pixels()),
        })
    }

    /// Embed an 8-bit RGB/grayscale JPEG without recompression. The declared
    /// dimensions must match its validated JPEG frame header.
    #[wasm_bindgen(js_name = pushJpeg)]
    pub fn push_jpeg(
        &mut self,
        page_id: u64,
        jpeg: &[u8],
        width: u32,
        height: u32,
    ) -> Result<(), JsValue> {
        self.validate_push(page_id, jpeg.len())?;
        self.retain(PageImage {
            page_id,
            width,
            height,
            data: ImageData::Jpeg(jpeg.to_vec()),
        })
    }

    pub fn finish(&mut self) -> Result<Vec<u8>, JsValue> {
        let document = self
            .document
            .as_ref()
            .ok_or_else(|| js_error("This PDF composer has finished; begin a new export"))?;
        let pdf = export_pdf(document, &self.images, &self.options).map_err(js_error)?;
        self.images.clear();
        self.retained_bytes = 0;
        self.document = None;
        Ok(pdf)
    }
}

impl PdfComposer {
    fn validate_push(&self, page_id: u64, bytes: usize) -> Result<(), JsValue> {
        let document = self
            .document
            .as_ref()
            .ok_or_else(|| js_error("This PDF composer has finished; begin a new export"))?;
        document.page(page_id).map_err(js_error)?;
        if self.images.iter().any(|image| image.page_id == page_id) {
            return Err(js_error(format!(
                "Page {page_id} already has a processed image"
            )));
        }
        if self
            .retained_bytes
            .checked_add(bytes)
            .is_none_or(|total| total > MAX_RETAINED_IMAGE_BYTES)
        {
            return Err(js_error("PDF images exceed the 256 MiB browser composition budget; use JPEG or lower resolution"));
        }
        Ok(())
    }

    fn retain(&mut self, image: PageImage) -> Result<(), JsValue> {
        image.validate().map_err(js_error)?;
        let bytes = match &image.data {
            ImageData::Rgba(bytes) | ImageData::Jpeg(bytes) => bytes.len(),
            _ => unreachable!("composer only accepts RGBA or JPEG"),
        };
        self.retained_bytes += bytes;
        self.images.push(image);
        Ok(())
    }
}
