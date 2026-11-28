use crate::{Annotation, DocumentError, OcrWord, PageLayout, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub type PageId = u64;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Metadata {
    pub title: String,
    pub author: String,
    pub subject: String,
    pub keywords: Vec<String>,
    pub language: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceImage {
    /// Stable asset-store key; the original bytes must never be overwritten.
    pub key: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub mime_type: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub id: PageId,
    pub source: SourceImage,
    pub label: String,
    #[serde(default)]
    pub layout: PageLayout,
    /// Clockwise quarter turns. The host prepares pixels before this rotation.
    #[serde(default)]
    pub rotation: u8,
    /// Serializable non-destructive imaging pipeline owned by the host adapter.
    #[serde(default)]
    pub processing: serde_json::Value,
    #[serde(default)]
    pub annotations: Vec<Annotation>,
    #[serde(default)]
    pub ocr: Vec<OcrWord>,
}

impl Page {
    pub fn new(id: PageId, source: SourceImage) -> Self {
        Self {
            id,
            label: source.name.clone(),
            source,
            layout: PageLayout::default(),
            rotation: 0,
            processing: serde_json::Value::Null,
            annotations: vec![],
            ocr: vec![],
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.id == 0
            || self.source.key.is_empty()
            || self.source.width == 0
            || self.source.height == 0
            || self.label.len() > 100_000
        {
            return Err(DocumentError::InvalidDocument(
                "page id, source key and image dimensions are required".into(),
            ));
        }
        self.layout
            .geometry(self.source.width, self.source.height, self.rotation)?;
        if self.annotations.len() > 100_000 || self.ocr.len() > 100_000 {
            return Err(DocumentError::InvalidDocument(
                "too many annotations or OCR words on a page".into(),
            ));
        }
        for annotation in &self.annotations {
            annotation.validate()?;
        }
        for word in &self.ocr {
            word.validate()?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub version: u32,
    #[serde(default)]
    pub metadata: Metadata,
    pub pages: Vec<Page>,
    #[serde(default)]
    pub default_layout: PageLayout,
    pub next_id: PageId,
}

impl Default for Document {
    fn default() -> Self {
        Self {
            version: 1,
            metadata: Metadata {
                title: "Untitled document".into(),
                ..Metadata::default()
            },
            pages: vec![],
            default_layout: PageLayout::default(),
            next_id: 1,
        }
    }
}

impl Document {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            metadata: Metadata {
                title: title.into(),
                ..Metadata::default()
            },
            ..Self::default()
        }
    }

    pub fn page(&self, id: PageId) -> Result<&Page> {
        self.pages
            .iter()
            .find(|p| p.id == id)
            .ok_or(DocumentError::MissingPage(id))
    }

    pub fn page_mut(&mut self, id: PageId) -> Result<&mut Page> {
        self.pages
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or(DocumentError::MissingPage(id))
    }

    pub fn append_source(&mut self, source: SourceImage) -> Result<PageId> {
        let id = self.next_id;
        let next = id
            .checked_add(1)
            .ok_or_else(|| DocumentError::InvalidDocument("page id overflow".into()))?;
        let mut page = Page::new(id, source);
        page.layout = self.default_layout.clone();
        page.validate()?;
        self.pages.push(page);
        self.next_id = next;
        Ok(id)
    }

    pub fn validate(&self) -> Result<()> {
        if self.version != 1 || self.pages.len() > 100_000 || self.next_id == 0 {
            return Err(DocumentError::InvalidDocument(
                "unsupported version, invalid next id, or excessive page count".into(),
            ));
        }
        if [
            &self.metadata.title,
            &self.metadata.author,
            &self.metadata.subject,
            &self.metadata.language,
        ]
        .iter()
        .any(|s| s.len() > 1_000_000)
            || self.metadata.keywords.len() > 10_000
        {
            return Err(DocumentError::InvalidDocument(
                "metadata exceeds limits".into(),
            ));
        }
        let mut ids = HashSet::with_capacity(self.pages.len());
        for page in &self.pages {
            page.validate()?;
            if !ids.insert(page.id) || page.id >= self.next_id {
                return Err(DocumentError::InvalidDocument(
                    "page ids must be unique and less than next_id".into(),
                ));
            }
        }
        Ok(())
    }
}
