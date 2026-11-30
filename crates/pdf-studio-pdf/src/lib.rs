//! Reusable editing of existing PDF files without converting their pages to images.
//!
//! All command batches are atomic. Unmodified saves return the input byte-for-byte.
//! Explicit saves rewrite the reachable graph. Internal working checkpoints may
//! append a bounded incremental revision; sanitization and destructive removals
//! always rewrite. These APIs do not claim signature preservation or redaction.
mod annotations;
mod checkpoint;
mod checkpoint_policy;
pub use checkpoint::{CheckpointDelta, CheckpointKind};
mod clipboard;
mod document_analysis;
mod text_analysis;
mod text_cmap;
mod text_layout;
mod text_stories;
pub use document_analysis::{
    ComparisonPage, ComparisonReport, SearchMatch, SearchQuery, SearchReport,
};
pub use font::{
    extract_font_face, inspect_font_container, FontContainerInfo, FontFaceInfo, PdfFontInfo,
};
pub use text_analysis::{
    TextAnalysisSource, TextCandidateProvenance, TextPageAnalysis, TextParagraphCandidate,
    TextReadingOrderCandidate, TextTableCandidate, TextTableCellCandidate,
};
pub use text_cmap::{CMapRegistry, PdfCMap, PdfCharacterCode};
pub use text_layout::{
    RichTextRun, TextAlignment, TextDirection, TextFrame, TextGlyph, TextLayout, TextLine,
    TextOrientation, TextOverflow, TextStoryLink, WritingMode,
};
pub use text_stories::{
    StoredTextStory, StoryOverflow, TextStory, TextStoryFrame, TextStoryFrameLayout,
    TextStoryLayout,
};
mod content;
mod error;
mod font;
pub mod form_workflows;
mod forms;
pub use form_workflows::{
    CalculationExpression, FieldCalculation, FieldProperties, FieldPropertiesPatch, FormDataFormat,
    FormWorkflowCommand, FormWorkflowReport, RadioWidget, XfaConversionMode, XfaInfo,
    XfaPacketData, XfaPacketInfo,
};
pub mod layer_tools;
mod layers;
pub use layer_tools::{LayerCommand, LayerConfiguration, LayerDocument, LayerInfo, LayerOrder};
pub mod accessibility;
pub use accessibility::{
    AccessibilityCommand, AccessibilityIssue, AccessibilityReport, StructureContent, StructureNode,
    StructurePatch,
};
mod model;
mod objects;
mod outlines;
mod pages;
pub mod production;
mod protection;
pub use production::{
    AttachmentInfo, AttachmentOptions, PageBoxes, PageLabelRange, PreflightFinding,
    PreflightProfile, PreflightReport, ProductionCommand, ProductionInfo, SanitizationOptions,
};
pub use protection::ProtectionOptions;
mod standard_metrics;
mod util;
mod vector;
pub use vector::{PathGeometry, PathPaint, PathSegment};

pub use error::{PdfError, Result};
use lopdf::{Document, LoadOptions, Object};
pub use model::*;

pub struct PdfEditor {
    original: checkpoint::SourceSnapshot,
    accepted_source_bytes: usize,
    document: Document,
    // Validated once per committed graph. Page-local inspection must not walk
    // the complete page tree on every hit test or visible-page request.
    page_ids: Vec<lopdf::ObjectId>,
    options: OpenOptions,
    fonts: font::FontState,
    dirty: bool,
    encrypted_input: bool,
    signed_input: bool,
    warnings: Vec<String>,
    // The previous committed graph is moved here on the first dirty edit,
    // without an extra clone. Stream payloads share immutable source slices.
    checkpoint_base: Option<Document>,
    rewrite_required: bool,
}

impl PdfEditor {
    pub fn open(bytes: &[u8], options: OpenOptions) -> Result<Self> {
        if bytes.len() > options.max_input_bytes {
            return Err(PdfError::Limit("input PDF bytes".into()));
        }
        Self::open_owned(bytes.to_vec(), options)
    }

    /// Consume an input allocation. The parsed streams and unchanged source
    /// snapshot share its immutable bytes without an additional payload copy.
    pub fn open_owned(bytes: Vec<u8>, mut options: OpenOptions) -> Result<Self> {
        if bytes.len() > options.max_input_bytes {
            return Err(PdfError::Limit("input PDF bytes".into()));
        }
        if options.max_stream_bytes == 0
            || options.max_objects == 0
            || options.max_pages == 0
            || options.max_commands == 0
        {
            return Err(error::invalid("resource limits must be positive"));
        }
        let bytes = std::sync::Arc::new(bytes);
        let mut document = Document::load_shared_with_options(
            bytes.clone(),
            LoadOptions {
                password: options.password.take(),
                strict: options.strict,
                max_decompressed_size: Some(options.max_stream_bytes),
                ..Default::default()
            },
        )?;
        // Incremental PDFs can raise their effective version in the catalog
        // while keeping the original file header unchanged (ISO 32000, 7.7.2).
        let catalog_version = document
            .catalog()
            .ok()
            .and_then(|catalog| catalog.get(b"Version").ok())
            .and_then(|version| version.as_name().ok())
            .and_then(|version| std::str::from_utf8(version).ok())
            .map(str::to_owned);
        if let Some(version) = catalog_version {
            if matches!(
                version.as_str(),
                "1.0" | "1.1" | "1.2" | "1.3" | "1.4" | "1.5" | "1.6" | "1.7" | "2.0"
            ) {
                util::ensure_version(&mut document, &version);
            }
        }
        if document.is_encrypted() {
            return Err(PdfError::Unsupported(
                "PDF could not be decrypted with the supplied password".into(),
            ));
        }
        if document.objects.len() > options.max_objects {
            return Err(PdfError::Limit("PDF object count".into()));
        }
        let page_ids = pages::list(&document, options.max_pages)?;
        let encrypted_input = document.encryption_state.is_some();
        let signed_input = has_signatures(&document);
        let mut warnings = vec![];
        if document.xref_recovery.is_some() {
            warnings.push("The parser repaired the input cross-reference table.".into());
        }
        if signed_input {
            warnings.push("The document contains digital signature objects. Editing requires explicit permission to invalidate signatures.".into());
        }
        if encrypted_input {
            warnings.push("The input was decrypted. Edited output is unencrypted only when explicitly permitted.".into());
        }
        Ok(Self {
            original: checkpoint::SourceSnapshot::new(bytes.clone()),
            accepted_source_bytes: bytes.len(),
            document,
            page_ids,
            options,
            fonts: Default::default(),
            dirty: false,
            encrypted_input,
            signed_input,
            warnings,
            checkpoint_base: None,
            rewrite_required: encrypted_input || signed_input,
        })
    }

    /// Register an embeddable TrueType font for new content and regenerated appearances.
    /// This alone never marks a document modified. Fonts are embedded on first use.
    pub fn set_default_font(&mut self, bytes: &[u8]) -> Result<()> {
        self.fonts.set(bytes)
    }

    pub fn register_font_face(&mut self, name: &str, bytes: &[u8], face_index: u32) -> Result<()> {
        self.fonts.register_face(name, bytes, face_index)
    }

    pub fn layers(&self) -> Result<LayerDocument> {
        layer_tools::inspect(&self.document)
    }

    pub fn accessibility(&self) -> Result<AccessibilityReport> {
        accessibility::inspect(&self.document, self.options.max_pages)
    }

    pub fn search(&self, query: &SearchQuery) -> Result<SearchReport> {
        document_analysis::search(
            &self.document,
            &self.fonts.cmaps,
            query,
            self.options.max_stream_bytes,
            self.options.max_pages,
        )
    }

    pub fn analyze_text(&self, page: usize) -> Result<TextPageAnalysis> {
        text_analysis::analyze(
            &self.document,
            self.page_id(page)?,
            page,
            self.options.max_stream_bytes,
            &self.fonts.cmaps,
        )
    }

    pub fn compare(&self, other: &PdfEditor) -> Result<ComparisonReport> {
        document_analysis::compare(
            &self.document,
            &other.document,
            &self.fonts.cmaps,
            self.options.max_pages.min(other.options.max_pages),
            self.options
                .max_stream_bytes
                .min(other.options.max_stream_bytes),
        )
    }

    pub fn layout_text_story(&self, story: &TextStory) -> Result<TextStoryLayout> {
        text_stories::layout(
            &self.document,
            &self.fonts,
            story,
            self.options.max_stream_bytes,
            self.options.max_pages,
        )
    }

    pub fn stories(&self) -> Result<Vec<StoredTextStory>> {
        text_stories::list(
            &self.document,
            &self.fonts,
            self.options.max_stream_bytes,
            self.options.max_pages,
        )
    }

    pub fn production(&self) -> Result<ProductionInfo> {
        production::inspect(
            &self.document,
            self.options.max_pages,
            self.options.max_stream_bytes,
        )
    }
    pub fn form_workflows(&self) -> Result<FormWorkflowReport> {
        form_workflows::inspect(
            &self.document,
            self.options.max_stream_bytes,
            self.options.max_pages,
        )
    }
    pub fn xfa_packets(&self) -> Result<Vec<XfaPacketData>> {
        form_workflows::export_xfa_packets(&self.document, self.options.max_stream_bytes)
    }
    pub fn xfa_datasets(&self) -> Result<Option<Vec<u8>>> {
        form_workflows::export_xfa_datasets(&self.document, self.options.max_stream_bytes)
    }
    pub fn export_form_data(&self, format: FormDataFormat, fields: &[String]) -> Result<Vec<u8>> {
        form_workflows::export_form_data(
            &self.document,
            format,
            fields,
            self.options.max_stream_bytes,
            self.options.max_pages,
        )
    }

    pub fn preflight(&self, profile: PreflightProfile) -> Result<PreflightReport> {
        production::preflight(
            &self.document,
            profile,
            self.options.max_pages,
            self.options.max_stream_bytes,
        )
    }

    pub fn attachment(&self, id: &str) -> Result<Vec<u8>> {
        production::attachment_bytes(&self.document, id, self.options.max_stream_bytes)
    }

    pub fn add_attachment(
        &mut self,
        options: &AttachmentOptions,
        bytes: &[u8],
    ) -> Result<EditOutcome> {
        self.may_modify()?;
        let accepted = self.accept_source_bytes(bytes.len())?;
        let mut document = self.document.clone();
        let outcome =
            production::attach(&mut document, options, bytes, self.options.max_stream_bytes)?;
        self.commit_binary_edit(document, &outcome)?;
        self.accepted_source_bytes = accepted;
        Ok(outcome)
    }

    pub fn set_output_intent(&mut self, identifier: &str, profile: &[u8]) -> Result<EditOutcome> {
        self.may_modify()?;
        let accepted = self.accept_source_bytes(profile.len())?;
        let mut document = self.document.clone();
        let outcome = production::set_output_intent(&mut document, identifier, profile)?;
        self.commit_binary_edit(document, &outcome)?;
        self.accepted_source_bytes = accepted;
        Ok(outcome)
    }

    /// Produce an explicitly requested decrypted copy, even when no content was
    /// changed. The ordinary save path still returns untouched originals.
    pub fn save_decrypted(&self) -> Result<Vec<u8>> {
        self.may_modify()?;
        let mut document = self.document.clone();
        document.encryption_state = None;
        document.trailer.remove(b"Encrypt");
        document.trailer = checkpoint::plain_trailer(&document.trailer);
        document.prune_objects();
        let mut bytes = Vec::with_capacity(checkpoint::serialized_len(&mut document)?);
        document.save_to(&mut bytes)?;
        Ok(bytes)
    }

    pub fn save_protected(
        &self,
        options: &ProtectionOptions,
        user_password: &str,
        owner_password: &str,
    ) -> Result<Vec<u8>> {
        self.may_modify()?;
        protection::save(&self.document, options, user_password, owner_password)
    }

    pub fn inspect(&self) -> Result<DocumentInfo> {
        let ids = &self.page_ids;
        let mut pages = Vec::with_capacity(ids.len());
        for (index, &id) in ids.iter().enumerate() {
            pages.push(PageInfo {
                index,
                object_id: id.into(),
                media_box: pages::media_box(&self.document, id)?,
                crop_box: pages::crop_box(&self.document, id)?,
                rotation: pages::rotation(&self.document, id)?,
                user_unit: pages::user_unit(&self.document, id)?,
                annotations: annotations::inspect(&self.document, id)?,
            });
        }
        let mut metadata = std::collections::BTreeMap::new();
        if let Ok(info) = self.document.trailer.get(b"Info") {
            for (key, value) in util::dict(&self.document, info)?.iter() {
                if let Some(value) = util::text(&self.document, value) {
                    metadata.insert(String::from_utf8_lossy(key).into_owned(), value);
                }
            }
        }
        Ok(DocumentInfo {
            version: self.document.version.clone(),
            original_bytes: self.original.len(),
            dirty: self.dirty,
            encrypted_input: self.encrypted_input,
            has_signatures: has_signatures(&self.document),
            has_xfa: forms::has_xfa(&self.document),
            tagged: self.document.catalog()?.has(b"StructTreeRoot"),
            metadata,
            pages,
            fields: forms::inspect(&self.document, self.options.max_pages)?,
            bookmarks: outlines::inspect(&self.document, ids)?,
            warnings: self.warnings.clone(),
        })
    }

    pub fn text_runs(&self, page: usize) -> Result<Vec<TextRun>> {
        content::inspect(
            &self.document,
            self.page_id(page)?,
            self.options.max_stream_bytes,
            &self.fonts.cmaps,
        )
    }

    /// Inspect image XObjects in the page's effective resource dictionary.
    /// Images nested in Form XObjects remain opaque and are not flattened.
    pub fn images(&self, page: usize) -> Result<Vec<ImageInfo>> {
        content::images(&self.document, self.page_id(page)?)
    }

    pub fn image_placements(&self, page: usize) -> Result<Vec<ImagePlacement>> {
        content::image_placements(
            &self.document,
            self.page_id(page)?,
            self.options.max_stream_bytes,
        )
    }

    /// Inspect actual page-content paint occurrences, including nested Forms.
    pub fn objects(&self, page: usize) -> Result<Vec<PageObject>> {
        objects::inspect(
            &self.document,
            self.page_id(page)?,
            self.options.max_stream_bytes,
            &self.fonts.cmaps,
        )
    }

    /// Inspect an editing page with bounded precise-picking geometry and a
    /// shared clipping graph. This does not decode image pixels or rasterize.
    pub fn object_scene(&self, page: usize) -> Result<ObjectScene> {
        objects::inspect_scene(
            &self.document,
            self.page_id(page)?,
            self.options.max_stream_bytes,
            &self.fonts.cmaps,
        )
    }
    pub fn register_font(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        self.fonts.register(name, bytes)
    }
    pub fn register_cmap(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        self.fonts.cmaps.register(name, bytes)
    }
    pub fn required_cmaps(&self) -> Result<Vec<String>> {
        self.fonts.cmaps.required(&self.document)
    }
    pub fn fonts(&self) -> Result<Vec<PdfFontInfo>> {
        font::inventory(&self.document, &self.fonts)
    }
    pub fn layout_text(&self, frame: &TextFrame) -> Result<TextLayout> {
        text_layout::layout(
            &self.document,
            &self.fonts,
            frame,
            self.options.max_stream_bytes,
        )
    }
    pub fn layout_text_frame(&self, frame: &TextFrame) -> Result<TextLayout> {
        self.layout_text(frame)
    }

    /// Portable selected paint/resource closure in the original page coordinates.
    /// Inspection/export never changes the source PDF's dirty state or bytes.
    pub fn export_objects(&self, page: usize, targets: &[ObjectTarget]) -> Result<Vec<u8>> {
        objects::export_objects(
            &self.document,
            self.page_id(page)?,
            targets,
            self.options.max_stream_bytes,
            self.options.max_input_bytes,
            self.options.max_objects,
            &self.fonts.cmaps,
        )
    }

    /// Import a portable clipboard PDF, applying a delta from its original
    /// source-page coordinate basis. All graph copying is transactional.
    pub fn import_objects(
        &mut self,
        page: usize,
        bytes: &[u8],
        matrix: [f32; 6],
    ) -> Result<EditOutcome> {
        self.may_modify()?;
        let accepted_source_bytes = self.accept_source_bytes(bytes.len())?;
        let mut options = self.options.clone();
        options.password = None;
        options.max_pages = 2;
        let source = Self::open(bytes, options)?;
        let mut document = self.document.clone();
        let page = self.page_id(page)?;
        let outcome = objects::import_objects(
            &mut document,
            page,
            &source.document,
            matrix,
            self.options.max_stream_bytes,
            self.options.max_input_bytes,
            self.options.max_objects,
            &self.fonts.cmaps,
        )?;
        self.commit_binary_edit(document, &outcome)?;
        self.accepted_source_bytes = accepted_source_bytes;
        Ok(outcome)
    }

    pub fn add_rgba(
        &mut self,
        page: usize,
        rect: Rect,
        width: u32,
        height: u32,
        bytes: &[u8],
    ) -> Result<EditOutcome> {
        self.may_modify()?;
        let mut document = self.document.clone();
        let id = self.page_id(page)?;
        let outcome = objects::add_rgba(
            &mut document,
            id,
            width,
            height,
            bytes,
            rect,
            self.options.max_stream_bytes,
            &self.fonts.cmaps,
        )?;
        self.commit_binary_edit(document, &outcome)?;
        Ok(outcome)
    }

    /// Replace only the selected paint occurrence, including inside a shared Form.
    pub fn replace_object_jpeg(
        &mut self,
        page: usize,
        target: &ObjectTarget,
        bytes: &[u8],
    ) -> Result<EditOutcome> {
        self.may_modify()?;
        let mut document = self.document.clone();
        let id = self.page_id(page)?;
        let image = content::jpeg_object(&mut document, bytes, self.options.max_stream_bytes)?;
        let outcome = objects::edit(
            &mut document,
            &mut self.fonts.clone(),
            id,
            std::slice::from_ref(target),
            &ObjectEdit::Transform {
                matrix: [1., 0., 0., 1., 0., 0.],
            },
            self.options.max_stream_bytes,
            self.options.max_pages,
            Some(image),
        )?;
        self.commit_binary_edit(document, &outcome)?;
        Ok(outcome)
    }

    pub fn replace_object_rgba(
        &mut self,
        page: usize,
        target: &ObjectTarget,
        width: u32,
        height: u32,
        bytes: &[u8],
    ) -> Result<EditOutcome> {
        self.may_modify()?;
        let mut document = self.document.clone();
        let id = self.page_id(page)?;
        let image = objects::rgba_image(
            &mut document,
            width,
            height,
            bytes,
            self.options.max_stream_bytes,
        )?;
        let outcome = objects::edit(
            &mut document,
            &mut self.fonts.clone(),
            id,
            std::slice::from_ref(target),
            &ObjectEdit::Transform {
                matrix: [1., 0., 0., 1., 0., 0.],
            },
            self.options.max_stream_bytes,
            self.options.max_pages,
            Some(image),
        )?;
        self.commit_binary_edit(document, &outcome)?;
        Ok(outcome)
    }

    /// Add a JPEG at a PDF user-space rectangle. Original JPEG bytes are embedded
    /// directly, so image quality is not changed by another encoding pass.
    pub fn add_jpeg(&mut self, page: usize, rect: Rect, bytes: &[u8]) -> Result<EditOutcome> {
        self.may_modify()?;
        let mut document = self.document.clone();
        let id = self.page_id(page)?;
        let outcome = content::add_jpeg(
            &mut document,
            id,
            rect,
            bytes,
            self.options.max_stream_bytes,
        )?;
        self.commit_binary_edit(document, &outcome)?;
        Ok(outcome)
    }

    /// Replace all uses of one page-local image resource without changing its
    /// drawing matrices. A shared image on another page is left untouched.
    pub fn replace_jpeg(
        &mut self,
        page: usize,
        resource_name: &str,
        bytes: &[u8],
    ) -> Result<EditOutcome> {
        self.may_modify()?;
        let mut document = self.document.clone();
        let id = self.page_id(page)?;
        let outcome = content::replace_jpeg(
            &mut document,
            id,
            resource_name,
            bytes,
            self.options.max_stream_bytes,
        )?;
        self.commit_binary_edit(document, &outcome)?;
        Ok(outcome)
    }

    fn commit_binary_edit(&mut self, document: Document, outcome: &EditOutcome) -> Result<()> {
        if document.objects.len() > self.options.max_objects {
            return Err(PdfError::Limit("PDF object count after edit".into()));
        }
        let mut document = document;
        util::ensure_version(&mut document, "1.7");
        self.commit_graph(document);
        self.dirty = true;
        self.warnings.extend(outcome.warnings.clone());
        Ok(())
    }

    fn may_modify(&self) -> Result<()> {
        if self.signed_input && !self.options.allow_invalidate_signatures {
            return Err(PdfError::SignedDocument);
        }
        if self.encrypted_input && !self.options.allow_decrypted_output {
            return Err(PdfError::EncryptedDocument);
        }
        Ok(())
    }

    fn commit_graph(&mut self, document: Document) {
        let previous = std::mem::replace(&mut self.document, document);
        if self.checkpoint_base.is_none() {
            self.checkpoint_base = Some(previous);
        }
    }

    fn page_id(&self, index: usize) -> Result<lopdf::ObjectId> {
        page_at(&self.page_ids, index)
    }

    /// Apply a whole batch against a cloned object graph and commit only if every
    /// command succeeds. Page indices refer to the state after preceding commands.
    pub fn apply(&mut self, commands: &[Command]) -> Result<Vec<EditOutcome>> {
        if commands.is_empty() {
            return Ok(vec![]);
        }
        if commands.len() > self.options.max_commands {
            return Err(PdfError::Limit("command count".into()));
        }
        self.may_modify()?;
        let mut document = self.document.clone();
        let mut fonts = self.fonts.clone();
        // Ordinary content edits preserve page identities and their order. Only
        // structural commands need a new index; avoid cloning and revalidating
        // every page of a large document for a one-page transaction.
        let mut page_ids = std::borrow::Cow::Borrowed(self.page_ids.as_slice());
        let mut outcomes = Vec::with_capacity(commands.len());
        let mut rewrite_required = self.rewrite_required;
        for command in commands {
            rewrite_required |= checkpoint_policy::requires_rewrite(
                command,
                &document,
                &page_ids,
                self.options.max_stream_bytes,
            );
            outcomes.push(execute(
                &mut document,
                &mut fonts,
                command,
                &self.options,
                &page_ids,
            )?);
            if document.objects.len() > self.options.max_objects {
                return Err(PdfError::Limit("PDF object count after edit".into()));
            }
            if changes_page_tree(command) {
                // Later commands address the page order produced by this one.
                // Keep this working index transactional with the cloned graph.
                page_ids = std::borrow::Cow::Owned(pages::list(&document, self.options.max_pages)?);
            }
        }
        if commands
            .iter()
            .any(|command| matches!(command, Command::SetFieldValue { .. }))
        {
            let calculated =
                form_workflows::recalculate(&mut document, &mut fonts, self.options.max_pages)?;
            if let Some(outcome) = outcomes.last_mut() {
                outcome.object_ids.extend(calculated.object_ids);
                outcome.warnings.extend(calculated.warnings);
            }
            if document.objects.len() > self.options.max_objects {
                return Err(PdfError::Limit(
                    "PDF object count after form calculation".into(),
                ));
            }
        }
        util::ensure_version(&mut document, "1.7");
        let updated_page_ids = match page_ids {
            std::borrow::Cow::Owned(page_ids) => Some(page_ids),
            std::borrow::Cow::Borrowed(_) => None,
        };
        self.commit_graph(document);
        if let Some(page_ids) = updated_page_ids {
            self.page_ids = page_ids;
        }
        self.fonts = fonts;
        self.dirty = true;
        self.rewrite_required = rewrite_required;
        for outcome in &outcomes {
            self.warnings.extend(outcome.warnings.clone());
        }
        self.warnings.sort();
        self.warnings.dedup();
        Ok(outcomes)
    }

    pub fn apply_json(&mut self, commands: &str) -> Result<String> {
        if commands.len() > 16 * 1024 * 1024 {
            return Err(PdfError::Limit("command JSON bytes".into()));
        }
        let commands: Vec<Command> = serde_json::from_str(commands)?;
        Ok(serde_json::to_string(&self.apply(&commands)?)?)
    }

    /// Merge selected pages and reconcile supported AcroForm/catalog resources.
    /// Both source and destination encryption/signature policy is checked first.
    pub fn merge(
        &mut self,
        bytes: &[u8],
        selected: &[usize],
        insert_at: usize,
    ) -> Result<EditOutcome> {
        self.may_modify()?;
        let accepted_source_bytes = self.accept_source_bytes(bytes.len())?;
        let source = Self::open(bytes, self.options.clone())?;
        if source.signed_input && !self.options.allow_invalidate_signatures {
            return Err(PdfError::SignedDocument);
        }
        if source.encrypted_input && !self.options.allow_decrypted_output {
            return Err(PdfError::EncryptedDocument);
        }
        let mut document = self.document.clone();
        let outcome = pages::merge(
            &mut document,
            &source.document,
            selected,
            insert_at,
            self.options.max_pages,
        )?;
        util::ensure_version(&mut document, &source.document.version);
        util::ensure_version(&mut document, "1.7");
        if document.objects.len() > self.options.max_objects {
            return Err(PdfError::Limit("merged PDF object count".into()));
        }
        let page_ids = pages::list(&document, self.options.max_pages)?;
        self.commit_graph(document);
        self.page_ids = page_ids;
        self.accepted_source_bytes = accepted_source_bytes;
        self.dirty = true;
        self.warnings.extend(outcome.warnings.clone());
        Ok(outcome)
    }

    fn accept_source_bytes(&self, incoming: usize) -> Result<usize> {
        self.accepted_source_bytes
            .checked_add(incoming)
            .filter(|total| *total <= self.options.max_input_bytes)
            .ok_or_else(|| PdfError::Limit("cumulative accepted PDF source bytes".into()))
    }

    pub fn save(&self) -> Result<Vec<u8>> {
        if !self.dirty {
            return Ok(self.original.to_vec());
        }
        self.serialize_modified().map(|(_, output)| output)
    }

    /// Save and retain the saved working graph for further edits, without
    /// parsing the just-written PDF again. This is the checkpoint equivalent of
    /// saving and opening the result with the same options and registered fonts.
    ///
    /// Object numbers and occurrence fingerprints remain valid across reopening
    /// the returned bytes. Font programs and CMaps remain registered. The new
    /// source is clean, and subsequent unchanged saves return these exact bytes.
    /// A serialization failure leaves the editor and its source snapshot intact.
    pub fn save_checkpoint(&mut self) -> Result<Vec<u8>> {
        self.save_checkpoint_bounded(None)
    }

    fn save_checkpoint_bounded(&mut self, max_output: Option<usize>) -> Result<Vec<u8>> {
        if !self.dirty {
            return Ok(self.original.to_vec());
        }
        self.may_modify()?;
        let max_id = if matches!(
            self.document.reference_table.cross_reference_type,
            lopdf::xref::XrefType::CrossReferenceStream
        ) {
            // The generated xref stream is not installed in lopdf's graph, but
            // reopening consumes its number. Reserve it so later edits allocate
            // the same object numbers as a freshly opened checkpoint would.
            self.document
                .max_id
                .checked_add(1)
                .ok_or_else(|| PdfError::Limit("PDF object identifiers".into()))?
        } else {
            self.document.max_id
        };
        let mut writer = with_checkpoint_graph(&mut self.document, |document| {
            let capacity = checkpoint::serialized_len(document)?;
            if max_output.is_some_and(|limit| capacity > limit) {
                return Err(PdfError::Limit("checkpoint PDF bytes".into()));
            }
            let mut writer = checkpoint::SnapshotWriter::new(document, capacity);
            document.save_to(&mut writer)?;
            Ok(writer)
        })?;
        let source = std::sync::Arc::new(std::mem::take(&mut writer.bytes));
        writer.rebind(&mut self.document, source.clone());
        let document = &mut self.document;
        document.max_id = max_id;
        document.encryption_state = None;
        document.xref_recovery = None;
        document.linearization = None;
        document.xref_section_count = 1;
        document.xref_start = checkpoint::saved_xref(&source)?;
        document.trailer.set("Size", i64::from(max_id) + 1);
        let signed_input = has_signatures(document);
        let warnings = if signed_input {
            vec!["The document contains digital signature objects. Editing requires explicit permission to invalidate signatures.".into()]
        } else {
            vec![]
        };
        self.original = checkpoint::SourceSnapshot::new(source.clone());
        self.accepted_source_bytes = source.len();
        self.dirty = false;
        self.encrypted_input = false;
        self.signed_input = signed_input;
        self.warnings = warnings;
        self.checkpoint_base = None;
        self.rewrite_required = signed_input;
        Ok(source.as_ref().clone())
    }

    /// Export the current reachable graph as one clean PDF revision, including
    /// when the working checkpoint currently contains appended history.
    pub fn save_compacted(&self) -> Result<Vec<u8>> {
        if !self.dirty && self.document.xref_section_count <= 1 {
            return Ok(self.original.to_vec());
        }
        self.serialize_modified().map(|(_, output)| output)
    }

    /// Save a bounded working revision without copying unchanged source bytes.
    /// Existing saves still return a complete PDF; callers using this additive
    /// protocol compose an immutable prefix and append, or replace the source.
    pub fn save_checkpoint_delta(&mut self) -> Result<CheckpointDelta> {
        let base_length = self.original.len();
        if !self.dirty {
            return Ok(CheckpointDelta {
                kind: CheckpointKind::Unchanged,
                base_length,
                bytes: Vec::new(),
                length: base_length,
                changed_objects: 0,
            });
        }
        self.may_modify()?;
        let budget = (!self.rewrite_required)
            .then(|| {
                self.original
                    .append_budget(&self.document, self.options.max_input_bytes)
            })
            .flatten();
        if let Some(budget) = budget {
            if let Some(baseline) = &self.checkpoint_base {
                if let Some(output) =
                    checkpoint::incremental_output(&self.document, baseline, base_length, budget)?
                {
                    if let Some((id, catalog)) = output.catalog_version {
                        self.document.objects.insert(id, catalog);
                    }
                    let kind = if output.bytes.is_empty() {
                        CheckpointKind::Unchanged
                    } else {
                        CheckpointKind::Append
                    };
                    if kind == CheckpointKind::Append {
                        self.original.append(output.bytes.clone());
                        self.document.xref_start = output.xref_start;
                        self.document.xref_section_count += 1;
                        self.document.reference_table.cross_reference_type =
                            lopdf::xref::XrefType::CrossReferenceTable;
                        self.document.trailer = checkpoint::plain_trailer(&self.document.trailer);
                        self.document
                            .trailer
                            .set("Size", i64::from(self.document.max_id) + 1);
                    }
                    self.dirty = false;
                    self.checkpoint_base = None;
                    self.accepted_source_bytes = self.original.len();
                    self.signed_input = has_signatures(&self.document);
                    self.rewrite_required = self.signed_input;
                    self.warnings = if self.signed_input {
                        vec!["The document contains digital signature objects. Editing requires explicit permission to invalidate signatures.".into()]
                    } else {
                        vec![]
                    };
                    return Ok(CheckpointDelta {
                        kind,
                        base_length,
                        bytes: output.bytes,
                        length: self.original.len(),
                        changed_objects: output.changed_objects,
                    });
                }
            }
        }
        let changed_objects = self.document.objects.len();
        let bytes = self.save_checkpoint_bounded(Some(self.options.max_input_bytes))?;
        Ok(CheckpointDelta {
            kind: CheckpointKind::Replace,
            base_length,
            length: bytes.len(),
            bytes,
            changed_objects,
        })
    }

    fn serialize_modified(&self) -> Result<(Document, Vec<u8>)> {
        self.may_modify()?;
        let mut document = self.document.clone();
        // Parsed encrypted inputs are already decrypted. Permission to emit
        // this unencrypted working copy was checked above.
        document.encryption_state = None;
        document.trailer.remove(b"Encrypt");
        document.trailer = checkpoint::plain_trailer(&document.trailer);
        document.prune_objects();
        let mut output = Vec::with_capacity(checkpoint::serialized_len(&mut document)?);
        document.save_to(&mut output)?;
        Ok((document, output))
    }
}

// Pruning only moves discarded objects into an undo list. All live image/font
// buffers stay in place, avoiding a second full graph clone after an atomic
// edit. lopdf 0.47's plain writer leaves objects/trailer/max_id untouched; its
// only graph mutation is raising the PDF version for an xref stream.
#[cfg(test)]
fn write_checkpoint(document: &mut Document, target: &mut impl std::io::Write) -> Result<()> {
    with_checkpoint_graph(document, |document| {
        document.save_to(target)?;
        Ok(())
    })
}

fn with_checkpoint_graph<T>(
    document: &mut Document,
    write: impl FnOnce(&mut Document) -> Result<T>,
) -> Result<T> {
    let original_trailer = document.trailer.clone();
    let original_encryption = document.encryption_state.take();
    document.trailer = checkpoint::plain_trailer(&document.trailer);
    document.trailer.remove(b"Encrypt");
    let reachable = document
        .traverse_objects(|_| {})
        .into_iter()
        .collect::<std::collections::HashSet<_>>();
    let removed_ids = document
        .objects
        .iter()
        .filter(|(id, object)| {
            !reachable.contains(id)
                || matches!(object.type_name(), Ok(b"ObjStm" | b"XRef" | b"Linearized"))
        })
        .map(|(&id, _)| id)
        .collect::<Vec<_>>();
    let removed = removed_ids
        .into_iter()
        .filter_map(|id| document.objects.remove(&id).map(|object| (id, object)))
        .collect::<Vec<_>>();
    let version = document.version.clone();
    match write(document) {
        Ok(value) => Ok(value),
        Err(error) => {
            document.objects.extend(removed);
            document.version = version;
            document.trailer = original_trailer;
            document.encryption_state = original_encryption;
            Err(error)
        }
    }
}

fn page_at(page_ids: &[lopdf::ObjectId], index: usize) -> Result<lopdf::ObjectId> {
    page_ids
        .get(index)
        .copied()
        .ok_or_else(|| PdfError::NotFound(format!("page {index}")))
}

// Keep this exhaustive: a newly added command must explicitly declare whether
// it can invalidate the page index used by the rest of its transaction.
fn changes_page_tree(command: &Command) -> bool {
    match command {
        Command::SelectPages { .. }
        | Command::ReorderPages { .. }
        | Command::DeletePages { .. }
        | Command::InsertBlankPage { .. } => true,
        Command::FormWorkflow { .. }
        | Command::Accessibility { .. }
        | Command::ApplyTextStory { .. }
        | Command::Production { .. }
        | Command::Layers { .. }
        | Command::AddTextFrame { .. }
        | Command::EditObjects { .. }
        | Command::SetRotation { .. }
        | Command::SetCropBox { .. }
        | Command::ResetCropBox { .. }
        | Command::SetMetadata { .. }
        | Command::AddAnnotation { .. }
        | Command::UpdateAnnotation { .. }
        | Command::ReplaceAnnotation { .. }
        | Command::DeleteAnnotation { .. }
        | Command::SetFieldValue { .. }
        | Command::AddField { .. }
        | Command::SetBookmarks { .. }
        | Command::AddBookmark { .. }
        | Command::AddText { .. }
        | Command::ReplaceTextRun { .. }
        | Command::SetImageTransform { .. }
        | Command::DeleteImage { .. } => false,
    }
}

fn has_signatures(doc: &Document) -> bool {
    doc.objects.values().any(|object| {
        object.as_dict().is_ok_and(|node| {
            node.get(b"Type").and_then(Object::as_name).ok() == Some(b"Sig")
                || (node.has(b"ByteRange") && node.has(b"Contents"))
                || (node.get(b"FT").and_then(Object::as_name).ok() == Some(b"Sig")
                    && node.has(b"V"))
        })
    }) || doc.catalog().is_ok_and(|catalog| catalog.has(b"Perms"))
}

fn execute(
    doc: &mut Document,
    fonts: &mut font::FontState,
    command: &Command,
    options: &OpenOptions,
    page_ids: &[lopdf::ObjectId],
) -> Result<EditOutcome> {
    let page = |index| page_at(page_ids, index);
    match command {
        Command::Layers { command } => {
            return layer_tools::apply_with_limits(
                doc,
                command,
                options.max_stream_bytes,
                options.max_pages,
            )
        }
        Command::Accessibility { command } => {
            return accessibility::apply(
                doc,
                command,
                options.max_stream_bytes,
                options.max_pages,
                &fonts.cmaps,
            )
        }
        Command::Production { command } => {
            if matches!(command, ProductionCommand::RemoveSignatures)
                && !options.allow_invalidate_signatures
            {
                return Err(PdfError::SignedDocument);
            }
            return production::apply(doc, command, options.max_pages);
        }
        Command::FormWorkflow { command } => {
            return form_workflows::apply_with_fonts(
                doc,
                fonts,
                command,
                options.max_stream_bytes,
                options.max_pages,
            )
        }
        Command::ApplyTextStory { story } => {
            return text_stories::apply(
                doc,
                fonts,
                story,
                options.max_stream_bytes,
                options.max_pages,
            )
        }
        Command::AddTextFrame { page: index, frame } => {
            return objects::add_text_frame(
                doc,
                fonts,
                page(*index)?,
                frame,
                options.max_stream_bytes,
            )
        }
        Command::EditObjects {
            page: index,
            targets,
            edit,
        } => {
            let id = page(*index)?;
            return objects::edit(
                doc,
                fonts,
                id,
                targets,
                edit,
                options.max_stream_bytes,
                options.max_pages,
                None,
            );
        }
        Command::SetRotation {
            page: index,
            degrees,
        } => {
            let id = page(*index)?;
            pages::set_rotation(doc, id, *degrees)?;
        }
        Command::SetCropBox { page: index, rect } => {
            let id = page(*index)?;
            pages::set_crop(doc, id, *rect)?;
        }
        Command::ResetCropBox { page: index } => {
            let id = page(*index)?;
            let media = pages::media_box(doc, id)?;
            pages::set_crop(doc, id, media)?;
        }
        Command::SelectPages { pages: indices } => {
            return pages::select(doc, indices, options.max_pages)
        }
        Command::ReorderPages { order } => return pages::reorder(doc, order, options.max_pages),
        Command::DeletePages { pages: indices } => {
            return pages::delete(doc, indices, options.max_pages)
        }
        Command::InsertBlankPage {
            index,
            width,
            height,
        } => return pages::insert_blank(doc, *index, *width, *height, options.max_pages),
        Command::SetMetadata { metadata } => return set_metadata(doc, metadata),
        Command::AddAnnotation {
            page: index,
            annotation,
        } => {
            let id = page(*index)?;
            return annotations::add(doc, fonts, id, annotation);
        }
        Command::UpdateAnnotation {
            page: index,
            index: annotation,
            expected_id,
            patch,
        } => {
            let id = page(*index)?;
            return annotations::update(doc, id, *annotation, *expected_id, patch);
        }
        Command::ReplaceAnnotation {
            page: index,
            index: annotation,
            expected_id,
            annotation: data,
        } => {
            let id = page(*index)?;
            return annotations::replace(doc, fonts, id, *annotation, *expected_id, data);
        }
        Command::DeleteAnnotation {
            page: index,
            index: annotation,
            expected_id,
        } => {
            let id = page(*index)?;
            return annotations::delete(doc, id, *annotation, *expected_id);
        }
        Command::SetFieldValue { name, value } => {
            return forms::set_value(doc, fonts, name, value, options.max_pages)
        }
        Command::AddField { page: index, field } => {
            let id = page(*index)?;
            return forms::add(doc, fonts, id, field, options.max_pages);
        }
        Command::SetBookmarks { bookmarks } => {
            return outlines::replace(doc, bookmarks, options.max_pages)
        }
        Command::AddBookmark { bookmark } => {
            return outlines::append(doc, bookmark, options.max_pages)
        }
        Command::AddText {
            page: index,
            at,
            text,
            size,
            color,
        } => {
            let id = page(*index)?;
            return content::add_text(doc, fonts, id, *at, text, *size, *color);
        }
        Command::ReplaceTextRun {
            page: index,
            run,
            expected_text,
            text,
        } => {
            let id = page(*index)?;
            return content::replace(doc, id, *run, expected_text, text, options.max_stream_bytes);
        }
        Command::SetImageTransform {
            page: index,
            operation,
            expected_resource,
            expected_matrix,
            matrix,
        } => {
            let id = page(*index)?;
            return content::edit_image_placement(
                doc,
                id,
                *operation,
                expected_resource,
                *expected_matrix,
                Some(*matrix),
                options.max_stream_bytes,
            );
        }
        Command::DeleteImage {
            page: index,
            operation,
            expected_resource,
            expected_matrix,
        } => {
            let id = page(*index)?;
            return content::edit_image_placement(
                doc,
                id,
                *operation,
                expected_resource,
                *expected_matrix,
                None,
                options.max_stream_bytes,
            );
        }
    }
    Ok(EditOutcome::default())
}

fn set_metadata(doc: &mut Document, patch: &MetadataPatch) -> Result<EditOutcome> {
    let mut info = match doc.trailer.get(b"Info") {
        Ok(value) => util::dict(doc, value)?.clone(),
        Err(_) => lopdf::Dictionary::new(),
    };
    for (key, value) in [
        ("Title", &patch.title),
        ("Author", &patch.author),
        ("Subject", &patch.subject),
        ("Keywords", &patch.keywords),
        ("Creator", &patch.creator),
        ("Producer", &patch.producer),
    ] {
        if let Some(value) = value {
            util::validate_text(value)?;
            info.set(key, lopdf::text_string(value));
        }
    }
    let id = match doc.trailer.get(b"Info").and_then(Object::as_reference) {
        Ok(id) => {
            doc.objects.insert(id, info.into());
            id
        }
        Err(_) => doc.add_object(info),
    };
    doc.trailer.set("Info", id);
    Ok(EditOutcome {
        object_ids: vec![],
        object_id: Some(id.into()),
        warnings: if doc.catalog()?.has(b"Metadata") {
            vec!["The document information dictionary was updated. Existing XMP metadata is retained and is not synchronized automatically.".into()]
        } else {
            vec![]
        },
    })
}

#[cfg(test)]
mod checkpoint_tests {
    use super::*;
    use lopdf::{dictionary, Dictionary, Stream};
    use std::io::{Error, Write};

    struct FailingWriter(usize);
    impl Write for FailingWriter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if self.0 == 0 {
                return Err(Error::other("injected output failure"));
            }
            let count = bytes.len().min(self.0);
            self.0 -= count;
            Ok(count)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn failed_checkpoint_restores_pruned_objects_and_writer_version_changes() {
        let mut document = Document::with_version("1.4");
        let live = document.add_object(Stream::new(Dictionary::new(), vec![42; 16_384]));
        let root = document.add_object(dictionary! {"Type"=>"Catalog", "PrivateData"=>live});
        document.trailer.set("Root", root);
        document.add_object(Stream::new(Dictionary::new(), vec![7; 4096]));
        document.add_object(Stream::new(dictionary! {"Type"=>"XRef"}, vec![0; 128]));
        let objects = document.objects.clone();
        let trailer = document.trailer.clone();
        let max_id = document.max_id;
        for fail_after in [0, 64, 8192, 16_500] {
            assert!(write_checkpoint(&mut document, &mut FailingWriter(fail_after)).is_err());
            assert_eq!(document.objects, objects);
            assert_eq!(document.trailer, trailer);
            assert_eq!(document.max_id, max_id);
            assert_eq!(document.version, "1.4");
        }
        let stream_pointer = document
            .get_object(live)
            .unwrap()
            .as_stream()
            .unwrap()
            .content
            .as_ptr();
        let mut output = Vec::new();
        write_checkpoint(&mut document, &mut output).unwrap();
        assert_eq!(document.objects.len(), 2);
        assert_eq!(
            document
                .get_object(live)
                .unwrap()
                .as_stream()
                .unwrap()
                .content
                .as_ptr(),
            stream_pointer
        );
        assert!(Document::load_mem(&output).is_ok());
    }
}
