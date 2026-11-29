//! Reusable editing of existing PDF files without converting their pages to images.
//!
//! All command batches are atomic. Unmodified saves return the input byte-for-byte.
//! Edited saves retain the original object graph and perform a full PDF rewrite;
//! they are not incremental signature-preserving updates or secure redaction.
mod annotations;
mod content;
mod error;
mod font;
mod forms;
mod model;
mod objects;
mod outlines;
mod pages;
mod standard_metrics;
mod util;

pub use error::{PdfError, Result};
use lopdf::{Document, LoadOptions, Object};
pub use model::*;

pub struct PdfEditor {
    original: Vec<u8>,
    document: Document,
    options: OpenOptions,
    fonts: font::FontState,
    dirty: bool,
    encrypted_input: bool,
    signed_input: bool,
    warnings: Vec<String>,
}

impl PdfEditor {
    pub fn open(bytes: &[u8], mut options: OpenOptions) -> Result<Self> {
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
        let document = Document::load_mem_with_options(
            bytes,
            LoadOptions {
                password: options.password.take(),
                strict: options.strict,
                max_decompressed_size: Some(options.max_stream_bytes),
                ..Default::default()
            },
        )?;
        if document.is_encrypted() {
            return Err(PdfError::Unsupported(
                "PDF could not be decrypted with the supplied password".into(),
            ));
        }
        if document.objects.len() > options.max_objects {
            return Err(PdfError::Limit("PDF object count".into()));
        }
        pages::list(&document, options.max_pages)?;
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
            original: bytes.to_vec(),
            document,
            options,
            fonts: Default::default(),
            dirty: false,
            encrypted_input,
            signed_input,
            warnings,
        })
    }

    /// Register an embeddable TrueType font for new content and regenerated appearances.
    /// This alone never marks a document modified. Fonts are embedded on first use.
    pub fn set_default_font(&mut self, bytes: &[u8]) -> Result<()> {
        self.fonts.set(bytes)
    }

    pub fn inspect(&self) -> Result<DocumentInfo> {
        let ids = pages::list(&self.document, self.options.max_pages)?;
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
            has_signatures: self.signed_input,
            has_xfa: forms::has_xfa(&self.document),
            tagged: self.document.catalog()?.has(b"StructTreeRoot"),
            metadata,
            pages,
            fields: forms::inspect(&self.document, self.options.max_pages)?,
            bookmarks: outlines::inspect(&self.document, &ids)?,
            warnings: self.warnings.clone(),
        })
    }

    pub fn text_runs(&self, page: usize) -> Result<Vec<TextRun>> {
        content::inspect(
            &self.document,
            pages::at(&self.document, page, self.options.max_pages)?,
            self.options.max_stream_bytes,
        )
    }

    /// Inspect image XObjects in the page's effective resource dictionary.
    /// Images nested in Form XObjects remain opaque and are not flattened.
    pub fn images(&self, page: usize) -> Result<Vec<ImageInfo>> {
        content::images(
            &self.document,
            pages::at(&self.document, page, self.options.max_pages)?,
        )
    }

    pub fn image_placements(&self, page: usize) -> Result<Vec<ImagePlacement>> {
        content::image_placements(
            &self.document,
            pages::at(&self.document, page, self.options.max_pages)?,
            self.options.max_stream_bytes,
        )
    }

    /// Inspect actual page-content paint occurrences, including nested Forms.
    pub fn objects(&self, page: usize) -> Result<Vec<PageObject>> {
        objects::inspect(
            &self.document,
            pages::at(&self.document, page, self.options.max_pages)?,
            self.options.max_stream_bytes,
        )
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
        let id = pages::at(&document, page, self.options.max_pages)?;
        let outcome = objects::add_rgba(
            &mut document,
            id,
            width,
            height,
            bytes,
            rect,
            self.options.max_stream_bytes,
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
        let id = pages::at(&document, page, self.options.max_pages)?;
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
        let id = pages::at(&document, page, self.options.max_pages)?;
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
        let id = pages::at(&document, page, self.options.max_pages)?;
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
        let id = pages::at(&document, page, self.options.max_pages)?;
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
        self.document = document;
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
        let mut outcomes = Vec::with_capacity(commands.len());
        for command in commands {
            outcomes.push(execute(&mut document, &mut fonts, command, &self.options)?);
            if document.objects.len() > self.options.max_objects {
                return Err(PdfError::Limit("PDF object count after edit".into()));
            }
        }
        pages::list(&document, self.options.max_pages)?;
        util::ensure_version(&mut document, "1.7");
        self.document = document;
        self.fonts = fonts;
        self.dirty = true;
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

    /// Merge selected pages from another document. Source AcroForms/XFA are
    /// rejected explicitly; source catalog-wide features are reported separately.
    pub fn merge(
        &mut self,
        bytes: &[u8],
        selected: &[usize],
        insert_at: usize,
    ) -> Result<EditOutcome> {
        self.may_modify()?;
        let source = Self::open(bytes, self.options.clone())?;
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
        self.document = document;
        self.dirty = true;
        self.warnings.extend(outcome.warnings.clone());
        Ok(outcome)
    }

    pub fn save(&self) -> Result<Vec<u8>> {
        if !self.dirty {
            return Ok(self.original.clone());
        }
        self.may_modify()?;
        let mut document = self.document.clone();
        let mut output = Vec::new();
        document.save_to(&mut output)?;
        Ok(output)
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
) -> Result<EditOutcome> {
    let page = |doc: &Document, index| pages::at(doc, index, options.max_pages);
    match command {
        Command::EditObjects {
            page: index,
            targets,
            edit,
        } => {
            let id = page(doc, *index)?;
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
            let id = page(doc, *index)?;
            pages::set_rotation(doc, id, *degrees)?;
        }
        Command::SetCropBox { page: index, rect } => {
            let id = page(doc, *index)?;
            pages::set_crop(doc, id, *rect)?;
        }
        Command::ResetCropBox { page: index } => {
            let id = page(doc, *index)?;
            let media = pages::media_box(doc, id)?;
            pages::set_crop(doc, id, media)?;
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
            let id = page(doc, *index)?;
            return annotations::add(doc, fonts, id, annotation);
        }
        Command::UpdateAnnotation {
            page: index,
            index: annotation,
            expected_id,
            patch,
        } => {
            let id = page(doc, *index)?;
            return annotations::update(doc, id, *annotation, *expected_id, patch);
        }
        Command::ReplaceAnnotation {
            page: index,
            index: annotation,
            expected_id,
            annotation: data,
        } => {
            let id = page(doc, *index)?;
            return annotations::replace(doc, fonts, id, *annotation, *expected_id, data);
        }
        Command::DeleteAnnotation {
            page: index,
            index: annotation,
            expected_id,
        } => {
            let id = page(doc, *index)?;
            return annotations::delete(doc, id, *annotation, *expected_id);
        }
        Command::SetFieldValue { name, value } => {
            return forms::set_value(doc, fonts, name, value, options.max_pages)
        }
        Command::AddField { page: index, field } => {
            let id = page(doc, *index)?;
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
            let id = page(doc, *index)?;
            return content::add_text(doc, fonts, id, *at, text, *size, *color);
        }
        Command::ReplaceTextRun {
            page: index,
            run,
            expected_text,
            text,
        } => {
            let id = page(doc, *index)?;
            return content::replace(doc, id, *run, expected_text, text, options.max_stream_bytes);
        }
        Command::SetImageTransform {
            page: index,
            operation,
            expected_resource,
            expected_matrix,
            matrix,
        } => {
            let id = page(doc, *index)?;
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
            let id = page(doc, *index)?;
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
