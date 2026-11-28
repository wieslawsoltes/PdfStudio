//! PDF 1.7 image assembly with Unicode text, alpha, bookmarks and searchable OCR.
//! JPEG data is embedded without recompression. RGB/RGBA/gray buffers use Flate.

mod draw;
mod font;
mod image;

pub use image::{ImageData, PageImage};

use crate::{Annotation, Document, DocumentError, Result};
use font::{FontPlan, FONT_NAME};
use miniz_oxide::deflate::compress_to_vec_zlib;
use pdf_writer::{types::BlendMode, Content, Filter, Finish, Name, Pdf, Rect, Ref, TextStr};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportOptions {
    pub page_numbers: bool,
    pub searchable: bool,
    pub bookmarks: bool,
    /// Deflate compression, 0 through 9. Does not change JPEG quality.
    pub compression_level: u8,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            page_numbers: false,
            searchable: true,
            bookmarks: true,
            compression_level: 6,
        }
    }
}

struct Allocator(i32);
impl Allocator {
    fn next(&mut self) -> Ref {
        let value = Ref::new(self.0);
        self.0 += 1;
        value
    }
}
struct PageRefs {
    page: Ref,
    content: Ref,
    image: Ref,
    mask: Ref,
    bookmark: Ref,
    states: Vec<(Ref, String)>,
}

/// Export an ordered document. Input images are associated by page id, allowing
/// the caller to render pages in any order. Missing/duplicate images are errors.
/// The function never mutates document, images, or their original source assets.
pub fn export_pdf(
    document: &Document,
    images: &[PageImage],
    options: &ExportOptions,
) -> Result<Vec<u8>> {
    document.validate()?;
    if document.pages.is_empty() {
        return Err(DocumentError::EmptyDocument);
    }
    if options.compression_level > 9 {
        return Err(DocumentError::InvalidDocument(
            "compression level must be between 0 and 9".into(),
        ));
    }
    let mut by_id = HashMap::new();
    for image in images {
        image.validate()?;
        if by_id.insert(image.page_id, image).is_some() {
            return Err(DocumentError::InvalidImage(
                "duplicate processed page image".into(),
            ));
        }
    }
    let object_count = document
        .pages
        .iter()
        .try_fold(16usize, |count, p| {
            count.checked_add(5 + p.annotations.len())
        })
        .ok_or_else(|| DocumentError::InvalidDocument("too many PDF objects".into()))?;
    if object_count >= i32::MAX as usize {
        return Err(DocumentError::InvalidDocument(
            "too many PDF objects".into(),
        ));
    }
    for page in &document.pages {
        if !by_id.contains_key(&page.id) {
            return Err(DocumentError::MissingImage(page.id));
        }
    }
    // Reuse identical image XObjects across duplicated pages. The byte equality
    // check after hashing makes hash collisions harmless.
    let page_images: Vec<_> = document.pages.iter().map(|p| by_id[&p.id]).collect();
    let mut candidates: HashMap<u64, Vec<usize>> = HashMap::new();
    let mut image_owners = Vec::with_capacity(page_images.len());
    for (index, image) in page_images.iter().enumerate() {
        let hash = image.fingerprint();
        let entries = candidates.entry(hash).or_default();
        let existing = entries.iter().copied().find(|&other| {
            let previous = page_images[other];
            previous.width == image.width
                && previous.height == image.height
                && previous.data == image.data
        });
        if let Some(owner) = existing {
            image_owners.push(owner);
        } else {
            image_owners.push(index);
            entries.push(index);
        }
    }
    let mut allocator = Allocator(1);
    let catalog = allocator.next();
    let tree = allocator.next();
    let info = allocator.next();
    let outlines = allocator.next();
    let font_refs = std::array::from_fn(|_| allocator.next());
    let refs: Vec<_> = document
        .pages
        .iter()
        .map(|page| PageRefs {
            page: allocator.next(),
            content: allocator.next(),
            image: allocator.next(),
            mask: allocator.next(),
            bookmark: allocator.next(),
            states: page
                .annotations
                .iter()
                .enumerate()
                .map(|(i, _)| (allocator.next(), format!("GS{i}")))
                .collect(),
        })
        .collect();
    let font = FontPlan::new(document)?;
    let has_text = options.page_numbers
        || document.pages.iter().any(|page| {
            page.annotations
                .iter()
                .any(|a| matches!(a, Annotation::Text { text, .. } if !text.is_empty()))
                || (options.searchable && !page.ocr.is_empty())
        });
    let mut pdf = Pdf::new();
    pdf.set_version(1, 7);
    {
        let mut cat = pdf.catalog(catalog);
        cat.pages(tree);
        if options.bookmarks {
            cat.outlines(outlines);
        }
        if !document.metadata.language.is_empty() {
            cat.lang(TextStr(&document.metadata.language));
        }
    }
    pdf.pages(tree)
        .kids(refs.iter().map(|r| r.page))
        .count(document.pages.len() as i32);
    pdf.document_info(info)
        .title(TextStr(&document.metadata.title))
        .author(TextStr(&document.metadata.author))
        .subject(TextStr(&document.metadata.subject))
        .keywords(TextStr(&document.metadata.keywords.join(", ")))
        .creator(TextStr("Pdf Studio"))
        .producer(TextStr("Pdf Studio / pdf-writer"));
    if has_text {
        font.write(&mut pdf, font_refs, options.compression_level);
    }
    if options.bookmarks {
        pdf.outline(outlines)
            .first(refs[0].bookmark)
            .last(refs[refs.len() - 1].bookmark)
            .count(refs.len() as i32);
    }
    for (index, (page, ids)) in document.pages.iter().zip(&refs).enumerate() {
        let image = by_id[&page.id];
        let geometry = page
            .layout
            .geometry(image.width, image.height, page.rotation)?;
        let mut object = pdf.page(ids.page);
        object
            .parent(tree)
            .media_box(Rect::new(0.0, 0.0, geometry.width, geometry.height))
            .contents(ids.content);
        {
            let mut resources = object.resources();
            resources
                .x_objects()
                .pair(Name(b"Im"), refs[image_owners[index]].image);
            if has_text {
                resources.fonts().pair(FONT_NAME, font_refs[0]);
            }
            let mut states = resources.ext_g_states();
            for (id, name) in &ids.states {
                states.pair(Name(name.as_bytes()), *id);
            }
        }
        object.finish();
        if image_owners[index] == index {
            image.write(&mut pdf, ids.image, ids.mask, options.compression_level)?;
        }
        for ((state, _), annotation) in ids.states.iter().zip(&page.annotations) {
            pdf.ext_graphics(*state)
                .non_stroking_alpha(annotation.opacity())
                .stroking_alpha(annotation.opacity())
                .blend_mode(if matches!(annotation, Annotation::Highlight { .. }) {
                    BlendMode::Multiply
                } else {
                    BlendMode::Normal
                });
        }
        let mut content = Content::new();
        let bg = page.layout.background;
        content
            .set_fill_rgb(bg[0], bg[1], bg[2])
            .rect(0.0, 0.0, geometry.width, geometry.height)
            .fill_nonzero();
        // Cover fitting and annotations are clipped to the page's usable area.
        let [cx, cy, cw, ch] = geometry.clip;
        content
            .save_state()
            .rect(cx, cy, cw, ch)
            .clip_nonzero()
            .end_path();
        content
            .save_state()
            .transform(geometry.image_matrix)
            .x_object(Name(b"Im"))
            .restore_state();
        for (annotation, (_, name)) in page.annotations.iter().zip(&ids.states) {
            draw::annotation(
                &mut content,
                &geometry,
                annotation,
                Name(name.as_bytes()),
                &font,
            );
        }
        if options.searchable {
            draw::ocr(&mut content, &geometry, &page.ocr, &font);
        }
        content.restore_state();
        if options.page_numbers {
            draw::page_number(&mut content, &geometry, index, refs.len(), &font);
        }
        let data = compress_to_vec_zlib(&content.finish(), options.compression_level);
        pdf.stream(ids.content, &data).filter(Filter::FlateDecode);
        if options.bookmarks {
            let mut item = pdf.outline_item(ids.bookmark);
            item.title(TextStr(&page.label)).parent(outlines);
            if index > 0 {
                item.prev(refs[index - 1].bookmark);
            }
            if index + 1 < refs.len() {
                item.next(refs[index + 1].bookmark);
            }
            item.dest().page(ids.page).fit();
        }
    }
    Ok(pdf.finish())
}
