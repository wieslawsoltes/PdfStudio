//! Stateful, bounded bridge to the original-document editor. The worker owns
//! sessions and frees them on success and on failure; byte arrays never use JSON.
use crate::{js_error, parse_json};
use pdf_studio_pdf::{CheckpointDelta, CheckpointKind, Command, OpenOptions, PdfEditor};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct PdfEditorSession {
    editor: PdfEditor,
}

/// A checkpoint transfers only its new bytes. The caller composes append bytes
/// with the immutable base; binary data is never encoded into JSON arrays.
#[wasm_bindgen]
pub struct PdfCheckpointArtifact {
    checkpoint: CheckpointDelta,
}

#[wasm_bindgen]
impl PdfCheckpointArtifact {
    pub fn kind(&self) -> String {
        match self.checkpoint.kind {
            CheckpointKind::Append => "append",
            CheckpointKind::Replace => "replace",
            CheckpointKind::Unchanged => "unchanged",
        }
        .into()
    }

    #[wasm_bindgen(js_name = baseLength)]
    pub fn base_length(&self) -> usize {
        self.checkpoint.base_length
    }

    pub fn length(&self) -> usize {
        self.checkpoint.length
    }

    #[wasm_bindgen(js_name = changedObjects)]
    pub fn changed_objects(&self) -> usize {
        self.checkpoint.changed_objects
    }

    #[wasm_bindgen(js_name = takeBytes)]
    pub fn take_bytes(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.checkpoint.bytes)
    }
}

#[wasm_bindgen]
impl PdfEditorSession {
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: Vec<u8>, options: &str) -> Result<Self, JsValue> {
        let options: OpenOptions = parse_json(options, 8192, "PDF open options")?;
        Ok(Self {
            editor: PdfEditor::open_owned(bytes, options).map_err(js_error)?,
        })
    }
    #[wasm_bindgen(js_name = setFont)]
    pub fn set_font(&mut self, bytes: &[u8]) -> Result<(), JsValue> {
        self.editor.set_default_font(bytes).map_err(js_error)
    }
    pub fn inspect(&self) -> Result<String, JsValue> {
        serde_json::to_string(&self.editor.inspect().map_err(js_error)?).map_err(js_error)
    }
    #[wasm_bindgen(js_name = analyzeOffice)]
    pub fn analyze_office(&self, options: &str) -> Result<String, JsValue> {
        crate::conversion::preview(&self.editor, options)
    }
    #[wasm_bindgen(js_name = exportOffice)]
    pub fn export_office(&self, options: &str) -> Result<crate::OfficeExportArtifact, JsValue> {
        crate::conversion::export_document(&self.editor, options)
    }
    #[wasm_bindgen(js_name = documentTools)]
    pub fn document_tools(&self) -> Result<String, JsValue> {
        let mut warnings = Vec::new();
        fn section<T: serde::Serialize>(
            label: &str,
            result: pdf_studio_pdf::Result<T>,
            warnings: &mut Vec<String>,
        ) -> serde_json::Value {
            match result {
                Ok(value) => serde_json::to_value(value).unwrap_or(serde_json::Value::Null),
                Err(error) => {
                    warnings.push(format!("{label}: {error}"));
                    serde_json::Value::Null
                }
            }
        }
        serde_json::to_string(&serde_json::json!({
            "document": section("Document",self.editor.inspect(),&mut warnings),
            "layers": section("Layers",self.editor.layers(),&mut warnings),
            "accessibility": section("Accessibility",self.editor.accessibility(),&mut warnings),
            "production": section("Production",self.editor.production(),&mut warnings),
            "forms": section("Form workflows",self.editor.form_workflows(),&mut warnings),
            "stories": section("Text stories",self.editor.stories(),&mut warnings),
            "warnings": warnings,
        }))
        .map_err(js_error)
    }
    pub fn preflight(&self, profile: &str) -> Result<String, JsValue> {
        let profile: pdf_studio_pdf::PreflightProfile =
            parse_json(profile, 1024, "preflight profile")?;
        serde_json::to_string(&self.editor.preflight(profile).map_err(js_error)?).map_err(js_error)
    }
    #[wasm_bindgen(js_name = findText)]
    pub fn find_text(&self, query: &str) -> Result<String, JsValue> {
        let query = parse_json(query, 64 * 1024, "search query")?;
        serde_json::to_string(&self.editor.search(&query).map_err(js_error)?).map_err(js_error)
    }
    #[wasm_bindgen(js_name = analyzeText)]
    pub fn analyze_text(&self, page: usize) -> Result<String, JsValue> {
        serde_json::to_string(&self.editor.analyze_text(page).map_err(js_error)?).map_err(js_error)
    }
    #[wasm_bindgen(js_name = compareWith)]
    pub fn compare_with(&self, bytes: &[u8], options: &str) -> Result<String, JsValue> {
        let options = parse_json(options, 8192, "comparison PDF options")?;
        let other = PdfEditor::open(bytes, options).map_err(js_error)?;
        serde_json::to_string(&self.editor.compare(&other).map_err(js_error)?).map_err(js_error)
    }
    #[wasm_bindgen(js_name = layoutTextStory)]
    pub fn layout_text_story(&self, story: &str) -> Result<String, JsValue> {
        let story = parse_json(story, 8 * 1024 * 1024, "text story")?;
        serde_json::to_string(&self.editor.layout_text_story(&story).map_err(js_error)?)
            .map_err(js_error)
    }
    #[wasm_bindgen(js_name = saveProtected)]
    pub fn save_protected(
        &self,
        options: &str,
        user_password: &str,
        owner_password: &str,
    ) -> Result<Vec<u8>, JsValue> {
        let options = parse_json(options, 8192, "protection options")?;
        self.editor
            .save_protected(&options, user_password, owner_password)
            .map_err(js_error)
    }
    #[wasm_bindgen(js_name = saveDecrypted)]
    pub fn save_decrypted(&self) -> Result<Vec<u8>, JsValue> {
        self.editor.save_decrypted().map_err(js_error)
    }
    pub fn attachment(&self, id: &str) -> Result<Vec<u8>, JsValue> {
        self.editor.attachment(id).map_err(js_error)
    }
    #[wasm_bindgen(js_name = xfaDatasets)]
    pub fn xfa_datasets(&self) -> Result<Vec<u8>, JsValue> {
        self.editor
            .xfa_datasets()
            .map_err(js_error)?
            .ok_or_else(|| js_error("This PDF has no XFA datasets packet."))
    }
    #[wasm_bindgen(js_name = xfaPacket)]
    pub fn xfa_packet(&self, index: usize) -> Result<Vec<u8>, JsValue> {
        self.editor
            .xfa_packets()
            .map_err(js_error)?
            .into_iter()
            .nth(index)
            .map(|packet| packet.bytes)
            .ok_or_else(|| js_error("The XFA packet is no longer available."))
    }
    #[wasm_bindgen(js_name = exportFormData)]
    pub fn export_form_data(&self, format: &str, fields: &str) -> Result<Vec<u8>, JsValue> {
        let format = parse_json(format, 32, "form data format")?;
        let fields: Vec<String> = parse_json(fields, 1024 * 1024, "form data field selection")?;
        self.editor
            .export_form_data(format, &fields)
            .map_err(js_error)
    }
    #[wasm_bindgen(js_name = importFormData)]
    pub fn import_form_data(
        &mut self,
        format: &str,
        bytes: &[u8],
        ignore_unknown: bool,
    ) -> Result<String, JsValue> {
        if bytes.len() > 16 * 1024 * 1024 {
            return Err(js_error("Form data input exceeds 16 MiB."));
        }
        let format = parse_json(format, 32, "form data format")?;
        let result = self
            .editor
            .apply(&[Command::FormWorkflow {
                command: pdf_studio_pdf::FormWorkflowCommand::ImportValues {
                    format,
                    data: bytes.to_vec(),
                    ignore_unknown,
                },
            }])
            .map_err(js_error)?;
        serde_json::to_string(&result).map_err(js_error)
    }
    #[wasm_bindgen(js_name = addAttachment)]
    pub fn add_attachment(&mut self, options: &str, bytes: &[u8]) -> Result<String, JsValue> {
        let options = parse_json(options, 64 * 1024, "attachment options")?;
        serde_json::to_string(
            &self
                .editor
                .add_attachment(&options, bytes)
                .map_err(js_error)?,
        )
        .map_err(js_error)
    }
    #[wasm_bindgen(js_name = setOutputIntent)]
    pub fn set_output_intent(&mut self, identifier: &str, bytes: &[u8]) -> Result<String, JsValue> {
        serde_json::to_string(
            &self
                .editor
                .set_output_intent(identifier, bytes)
                .map_err(js_error)?,
        )
        .map_err(js_error)
    }
    #[wasm_bindgen(js_name = registerFontFace)]
    pub fn register_font_face(
        &mut self,
        name: &str,
        bytes: &[u8],
        index: u32,
    ) -> Result<(), JsValue> {
        self.editor
            .register_font_face(name, bytes, index)
            .map_err(js_error)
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
    #[wasm_bindgen(js_name = objectScene)]
    pub fn object_scene(&self, page: usize) -> Result<String, JsValue> {
        serde_json::to_string(&self.editor.object_scene(page).map_err(js_error)?).map_err(js_error)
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
    /// Commit a saved immutable revision while retaining its parsed graph for
    /// subsequent edits. Inspection after this call matches reopening the bytes.
    #[wasm_bindgen(js_name = saveCheckpoint)]
    pub fn save_checkpoint(&mut self) -> Result<Vec<u8>, JsValue> {
        self.editor.save_checkpoint().map_err(js_error)
    }

    #[wasm_bindgen(js_name = saveCheckpointDelta)]
    pub fn save_checkpoint_delta(&mut self) -> Result<PdfCheckpointArtifact, JsValue> {
        Ok(PdfCheckpointArtifact {
            checkpoint: self.editor.save_checkpoint_delta().map_err(js_error)?,
        })
    }

    #[wasm_bindgen(js_name = saveCompacted)]
    pub fn save_compacted(&self) -> Result<Vec<u8>, JsValue> {
        self.editor.save_compacted().map_err(js_error)
    }
}
