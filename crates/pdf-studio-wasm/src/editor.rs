//! Stateful, bounded bridge to the original-document editor. The worker owns
//! sessions and frees them on success and on failure; byte arrays never use JSON.
use crate::{js_error, parse_json};
use pdf_studio_pdf::{Command, OpenOptions, PdfEditor};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct PdfEditorSession {
    editor: PdfEditor,
}

#[wasm_bindgen]
impl PdfEditorSession {
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: &[u8], options: &str) -> Result<Self, JsValue> {
        let options: OpenOptions = parse_json(options, 8192, "PDF open options")?;
        Ok(Self {
            editor: PdfEditor::open(bytes, options).map_err(js_error)?,
        })
    }
    #[wasm_bindgen(js_name = setFont)]
    pub fn set_font(&mut self, bytes: &[u8]) -> Result<(), JsValue> {
        self.editor.set_default_font(bytes).map_err(js_error)
    }
    pub fn inspect(&self) -> Result<String, JsValue> {
        serde_json::to_string(&self.editor.inspect().map_err(js_error)?).map_err(js_error)
    }
    #[wasm_bindgen(js_name = textRuns)]
    pub fn text_runs(&self, page: usize) -> Result<String, JsValue> {
        serde_json::to_string(&self.editor.text_runs(page).map_err(js_error)?).map_err(js_error)
    }
    pub fn images(&self, page: usize) -> Result<String, JsValue> {
        serde_json::to_string(&self.editor.images(page).map_err(js_error)?).map_err(js_error)
    }
    pub fn objects(&self, page: usize) -> Result<String, JsValue> {
        serde_json::to_string(&self.editor.objects(page).map_err(js_error)?).map_err(js_error)
    }
    #[wasm_bindgen(js_name = exportObjects)]
    pub fn export_objects(&self, page: usize, targets: &str) -> Result<Vec<u8>, JsValue> {
        let targets: Vec<pdf_studio_pdf::ObjectTarget> =
            parse_json(targets, 4 * 1024 * 1024, "PDF object clipboard targets")?;
        self.editor.export_objects(page, &targets).map_err(js_error)
    }
    #[wasm_bindgen(js_name = importObjects)]
    pub fn import_objects(
        &mut self,
        page: usize,
        bytes: &[u8],
        matrix: &str,
    ) -> Result<String, JsValue> {
        let matrix: [f32; 6] = parse_json(matrix, 1024, "PDF object clipboard placement")?;
        serde_json::to_string(
            &self
                .editor
                .import_objects(page, bytes, matrix)
                .map_err(js_error)?,
        )
        .map_err(js_error)
    }
    #[wasm_bindgen(js_name = registerFont)]
    pub fn register_font(&mut self, name: &str, bytes: &[u8]) -> Result<(), JsValue> {
        self.editor.register_font(name, bytes).map_err(js_error)
    }
    pub fn fonts(&self) -> Result<String, JsValue> {
        serde_json::to_string(&self.editor.fonts().map_err(js_error)?).map_err(js_error)
    }
    #[wasm_bindgen(js_name = registerCMap)]
    pub fn register_cmap(&mut self, name: &str, bytes: &[u8]) -> Result<(), JsValue> {
        self.editor.register_cmap(name, bytes).map_err(js_error)
    }
    #[wasm_bindgen(js_name = requiredCMaps)]
    pub fn required_cmaps(&self) -> Result<String, JsValue> {
        serde_json::to_string(&self.editor.required_cmaps().map_err(js_error)?).map_err(js_error)
    }
    #[wasm_bindgen(js_name = layoutTextFrame)]
    pub fn layout_text_frame(&self, frame: &str) -> Result<String, JsValue> {
        let frame: pdf_studio_pdf::TextFrame =
            parse_json(frame, 4 * 1024 * 1024, "PDF text frame")?;
        serde_json::to_string(&self.editor.layout_text_frame(&frame).map_err(js_error)?)
            .map_err(js_error)
    }
    #[wasm_bindgen(js_name = addRgba)]
    pub fn add_rgba(
        &mut self,
        page: usize,
        rect: &str,
        width: u32,
        height: u32,
        bytes: &[u8],
    ) -> Result<String, JsValue> {
        let rect: pdf_studio_pdf::Rect = parse_json(rect, 1024, "image rectangle")?;
        serde_json::to_string(
            &self
                .editor
                .add_rgba(page, rect, width, height, bytes)
                .map_err(js_error)?,
        )
        .map_err(js_error)
    }
    #[wasm_bindgen(js_name = replaceObjectJpeg)]
    pub fn replace_object_jpeg(
        &mut self,
        page: usize,
        target: &str,
        bytes: &[u8],
    ) -> Result<String, JsValue> {
        let target: pdf_studio_pdf::ObjectTarget = parse_json(target, 8192, "image occurrence")?;
        serde_json::to_string(
            &self
                .editor
                .replace_object_jpeg(page, &target, bytes)
                .map_err(js_error)?,
        )
        .map_err(js_error)
    }
    #[wasm_bindgen(js_name = replaceObjectRgba)]
    pub fn replace_object_rgba(
        &mut self,
        page: usize,
        target: &str,
        width: u32,
        height: u32,
        bytes: &[u8],
    ) -> Result<String, JsValue> {
        let target: pdf_studio_pdf::ObjectTarget = parse_json(target, 8192, "image occurrence")?;
        serde_json::to_string(
            &self
                .editor
                .replace_object_rgba(page, &target, width, height, bytes)
                .map_err(js_error)?,
        )
        .map_err(js_error)
    }
    #[wasm_bindgen(js_name = imagePlacements)]
    pub fn image_placements(&self, page: usize) -> Result<String, JsValue> {
        serde_json::to_string(&self.editor.image_placements(page).map_err(js_error)?)
            .map_err(js_error)
    }
    #[wasm_bindgen(js_name = addJpeg)]
    pub fn add_jpeg(&mut self, page: usize, rect: &str, bytes: &[u8]) -> Result<String, JsValue> {
        let rect: pdf_studio_pdf::Rect = parse_json(rect, 1024, "image rectangle")?;
        serde_json::to_string(&self.editor.add_jpeg(page, rect, bytes).map_err(js_error)?)
            .map_err(js_error)
    }
    #[wasm_bindgen(js_name = replaceJpeg)]
    pub fn replace_jpeg(
        &mut self,
        page: usize,
        resource_name: &str,
        bytes: &[u8],
    ) -> Result<String, JsValue> {
        serde_json::to_string(
            &self
                .editor
                .replace_jpeg(page, resource_name, bytes)
                .map_err(js_error)?,
        )
        .map_err(js_error)
    }
    pub fn merge(
        &mut self,
        bytes: &[u8],
        pages: &str,
        insert_at: usize,
    ) -> Result<String, JsValue> {
        let pages: Vec<usize> = parse_json(pages, 128 * 1024, "merge page indices")?;
        serde_json::to_string(
            &self
                .editor
                .merge(bytes, &pages, insert_at)
                .map_err(js_error)?,
        )
        .map_err(js_error)
    }
    pub fn apply(&mut self, commands: &str) -> Result<String, JsValue> {
        let commands: Vec<Command> = parse_json(commands, 4 * 1024 * 1024, "PDF edit commands")?;
        serde_json::to_string(&self.editor.apply(&commands).map_err(js_error)?).map_err(js_error)
    }
    pub fn save(&mut self) -> Result<Vec<u8>, JsValue> {
        self.editor.save().map_err(js_error)
    }
}
