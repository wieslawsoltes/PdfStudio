use crate::{
    Annotation, Document, DocumentError, Metadata, OcrWord, PageId, PageLayout, Result, SourceImage,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Command {
    Add {
        sources: Vec<SourceImage>,
    },
    Remove {
        ids: Vec<PageId>,
    },
    /// The complete desired order, containing every existing page exactly once.
    Reorder {
        ids: Vec<PageId>,
    },
    Move {
        id: PageId,
        index: usize,
    },
    Duplicate {
        ids: Vec<PageId>,
    },
    Rotate {
        ids: Vec<PageId>,
        quarter_turns: i32,
    },
    SetLayout {
        ids: Vec<PageId>,
        layout: PageLayout,
    },
    SetProcessing {
        ids: Vec<PageId>,
        processing: serde_json::Value,
    },
    SetAnnotations {
        id: PageId,
        annotations: Vec<Annotation>,
    },
    SetOcr {
        id: PageId,
        words: Vec<OcrWord>,
    },
    RenamePage {
        id: PageId,
        label: String,
    },
    SetMetadata {
        metadata: Metadata,
    },
    SetDefaultLayout {
        layout: PageLayout,
    },
    Batch {
        commands: Vec<Command>,
    },
}

impl Command {
    fn apply(self, document: &mut Document, depth: u32) -> Result<()> {
        if depth > 32 {
            return Err(DocumentError::InvalidDocument(
                "nested command limit exceeded".into(),
            ));
        }
        match self {
            Self::Add { sources } => {
                for source in sources {
                    document.append_source(source)?;
                }
            }
            Self::Remove { ids } => {
                for id in &ids {
                    document.page(*id)?;
                }
                let remove: HashSet<_> = ids.into_iter().collect();
                document.pages.retain(|page| !remove.contains(&page.id));
            }
            Self::Reorder { ids } => {
                let unique: HashSet<_> = ids.iter().copied().collect();
                if unique.len() != document.pages.len()
                    || ids.len() != document.pages.len()
                    || document.pages.iter().any(|p| !unique.contains(&p.id))
                {
                    return Err(DocumentError::InvalidDocument(
                        "reorder must contain each page exactly once".into(),
                    ));
                }
                let mut pages: std::collections::HashMap<_, _> =
                    document.pages.drain(..).map(|p| (p.id, p)).collect();
                document.pages = ids
                    .into_iter()
                    .map(|id| pages.remove(&id).expect("validated page order"))
                    .collect();
            }
            Self::Move { id, index } => {
                let from = document
                    .pages
                    .iter()
                    .position(|p| p.id == id)
                    .ok_or(DocumentError::MissingPage(id))?;
                if index >= document.pages.len() {
                    return Err(DocumentError::InvalidDocument(
                        "destination page index is out of range".into(),
                    ));
                }
                let page = document.pages.remove(from);
                document.pages.insert(index, page);
            }
            Self::Duplicate { ids } => {
                let mut seen = HashSet::new();
                for id in ids {
                    if !seen.insert(id) {
                        continue;
                    }
                    let index = document
                        .pages
                        .iter()
                        .position(|p| p.id == id)
                        .ok_or(DocumentError::MissingPage(id))?;
                    let mut copy = document.pages[index].clone();
                    copy.id = document.next_id;
                    document.next_id = document
                        .next_id
                        .checked_add(1)
                        .ok_or_else(|| DocumentError::InvalidDocument("page id overflow".into()))?;
                    copy.label = format!("{} copy", copy.label);
                    document.pages.insert(index + 1, copy);
                }
            }
            Self::Rotate { ids, quarter_turns } => {
                for id in ids.into_iter().collect::<HashSet<_>>() {
                    let page = document.page_mut(id)?;
                    page.rotation =
                        (i64::from(page.rotation) + i64::from(quarter_turns)).rem_euclid(4) as u8;
                }
            }
            Self::SetLayout { ids, layout } => {
                for id in ids {
                    document.page_mut(id)?.layout = layout.clone();
                }
            }
            Self::SetProcessing { ids, processing } => {
                for id in ids {
                    let page = document.page_mut(id)?;
                    page.processing = processing.clone();
                    page.ocr.clear();
                }
            }
            Self::SetAnnotations { id, annotations } => {
                document.page_mut(id)?.annotations = annotations
            }
            Self::SetOcr { id, words } => document.page_mut(id)?.ocr = words,
            Self::RenamePage { id, label } => document.page_mut(id)?.label = label,
            Self::SetMetadata { metadata } => document.metadata = metadata,
            Self::SetDefaultLayout { layout } => {
                layout.geometry(1, 1, 0)?;
                document.default_layout = layout;
            }
            Self::Batch { commands } => {
                for command in commands {
                    command.apply(document, depth + 1)?;
                }
            }
        }
        Ok(())
    }
}

/// Atomic, bounded history. Rejected commands leave state and history untouched.
/// Images are external immutable assets, making snapshots metadata-only.
pub struct DocumentEditor {
    current: Document,
    past: VecDeque<Document>,
    future: Vec<Document>,
    capacity: usize,
}

impl DocumentEditor {
    pub fn new(document: Document, capacity: usize) -> Result<Self> {
        document.validate()?;
        Ok(Self {
            current: document,
            past: VecDeque::new(),
            future: vec![],
            capacity,
        })
    }

    pub fn document(&self) -> &Document {
        &self.current
    }
    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    pub fn execute(&mut self, command: Command) -> Result<bool> {
        let mut next = self.current.clone();
        command.apply(&mut next, 0)?;
        next.validate()?;
        if next == self.current {
            return Ok(false);
        }
        let previous = std::mem::replace(&mut self.current, next);
        if self.capacity > 0 {
            self.past.push_back(previous);
            while self.past.len() > self.capacity {
                self.past.pop_front();
            }
        }
        self.future.clear();
        Ok(true)
    }

    pub fn undo(&mut self) -> bool {
        if let Some(previous) = self.past.pop_back() {
            self.future
                .push(std::mem::replace(&mut self.current, previous));
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        if let Some(next) = self.future.pop() {
            self.past
                .push_back(std::mem::replace(&mut self.current, next));
            true
        } else {
            false
        }
    }
}
