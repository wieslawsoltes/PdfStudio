use super::{
    invalid, DejaVuReviewMetrics, ReplyPatch, ReviewAnnotation, ReviewBounds, ReviewError,
    ReviewId, ReviewPageSize, ReviewPoint, ReviewReply, ReviewResult, ReviewStatus,
    ReviewTextMetrics, ReviewTimestamp,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReviewPage {
    pub id: ReviewId,
    #[serde(default)]
    pub annotations: Vec<ReviewAnnotation>,
}
/// Versioned review-only sidecar. `pages` uses the browser document's page IDs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReviewLayer {
    pub version: u32,
    pub pages: Vec<ReviewPage>,
}
impl ReviewLayer {
    pub fn new(page_ids: impl IntoIterator<Item = ReviewId>) -> ReviewResult<Self> {
        let layer = Self {
            version: 1,
            pages: page_ids
                .into_iter()
                .map(|id| ReviewPage {
                    id,
                    annotations: vec![],
                })
                .collect(),
        };
        layer.validate()?;
        Ok(layer)
    }
    pub fn validate(&self) -> ReviewResult<()> {
        if self.version != 1 || self.pages.len() > 10_000 {
            return Err(invalid("unsupported review layer version or page limit"));
        }
        let mut pages = HashSet::new();
        let mut ids = HashSet::new();
        for page in &self.pages {
            page.id.validate()?;
            if !pages.insert(&page.id) {
                return Err(ReviewError::DuplicateIdentity(page.id.to_string()));
            }
            if page.annotations.len() > 10_000 {
                return Err(invalid("too many annotations on one page"));
            }
            for annotation in &page.annotations {
                annotation.validate()?;
                for id in std::iter::once(&annotation.id)
                    .chain(annotation.replies.iter().map(|reply| &reply.id))
                {
                    if !ids.insert(id) {
                        return Err(ReviewError::DuplicateIdentity(id.to_string()));
                    }
                    if ids.len() > 100_000 {
                        return Err(invalid("review layer exceeds the record limit"));
                    }
                }
            }
        }
        Ok(())
    }
    pub fn page(&self, id: &ReviewId) -> ReviewResult<&ReviewPage> {
        self.pages
            .iter()
            .find(|p| &p.id == id)
            .ok_or_else(|| ReviewError::MissingPage(id.to_string()))
    }
    pub fn annotation(&self, id: &ReviewId) -> ReviewResult<&ReviewAnnotation> {
        self.pages
            .iter()
            .flat_map(|p| &p.annotations)
            .find(|a| &a.id == id)
            .ok_or_else(|| ReviewError::MissingAnnotation(id.to_string()))
    }
    fn location(&self, id: &ReviewId) -> ReviewResult<(usize, usize)> {
        self.pages
            .iter()
            .enumerate()
            .find_map(|(page, p)| {
                p.annotations
                    .iter()
                    .position(|a| &a.id == id)
                    .map(|annotation| (page, annotation))
            })
            .ok_or_else(|| ReviewError::MissingAnnotation(id.to_string()))
    }
    fn page_index(&self, id: &ReviewId) -> ReviewResult<usize> {
        self.pages
            .iter()
            .position(|p| &p.id == id)
            .ok_or_else(|| ReviewError::MissingPage(id.to_string()))
    }
    fn annotation_mut(&mut self, id: &ReviewId) -> ReviewResult<&mut ReviewAnnotation> {
        let (page, annotation) = self.location(id)?;
        Ok(&mut self.pages[page].annotations[annotation])
    }
    /// Apply one operation or a batch atomically. Validation errors leave `self` unchanged.
    pub fn apply(&mut self, command: ReviewCommand, at: ReviewTimestamp) -> ReviewResult<bool> {
        self.validate()?;
        at.validate()?;
        let mut next = self.clone();
        let metrics = DejaVuReviewMetrics::new()?;
        command.apply(&mut next, &at, &metrics, 0)?;
        next.validate()?;
        if next == *self {
            return Ok(false);
        }
        *self = next;
        Ok(true)
    }
    /// Topmost shape under a normalized point. The host chooses pixels or PDF points for tolerance.
    pub fn hit_test(
        &self,
        page_id: &ReviewId,
        point: ReviewPoint,
        page_size: ReviewPageSize,
        metrics: &impl ReviewTextMetrics,
        tolerance: f64,
    ) -> ReviewResult<Option<&ReviewAnnotation>> {
        for annotation in self.page(page_id)?.annotations.iter().rev() {
            if annotation.hit_test(point, page_size, metrics, tolerance)? {
                return Ok(Some(annotation));
            }
        }
        Ok(None)
    }
}

/// Serializable commands have no platform dependency and contain no implicit clock/randomness.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum ReviewCommand {
    Upsert {
        page_id: ReviewId,
        annotation: Box<ReviewAnnotation>,
    },
    Remove {
        id: ReviewId,
    },
    Translate {
        id: ReviewId,
        delta: ReviewPoint,
    },
    Resize {
        id: ReviewId,
        bounds: ReviewBounds,
        page_size: ReviewPageSize,
    },
    RotatePage {
        page_id: ReviewId,
        quarter_turns: i32,
    },
    Reply {
        id: ReviewId,
        reply: ReviewReply,
    },
    RemoveReply {
        id: ReviewId,
        reply_id: ReviewId,
    },
    UpdateReply {
        id: ReviewId,
        reply_id: ReviewId,
        patch: ReplyPatch,
    },
    Resolve {
        id: ReviewId,
        resolved: bool,
    },
    SetStatus {
        id: ReviewId,
        status: ReviewStatus,
    },
    SetLocked {
        id: ReviewId,
        locked: bool,
    },
    Duplicate {
        id: ReviewId,
        page_id: ReviewId,
        new_id: ReviewId,
        reply_ids: Vec<ReviewId>,
    },
    Reorder {
        page_id: ReviewId,
        ids: Vec<ReviewId>,
    },
    Batch {
        commands: Vec<ReviewCommand>,
    },
}
impl ReviewCommand {
    fn apply(
        self,
        layer: &mut ReviewLayer,
        at: &ReviewTimestamp,
        metrics: &impl ReviewTextMetrics,
        depth: usize,
    ) -> ReviewResult<()> {
        if depth > 32 {
            return Err(invalid("review batch nesting exceeds the limit"));
        }
        match self {
            Self::Upsert {
                page_id,
                annotation,
            } => {
                annotation.validate()?;
                let target = layer.page_index(&page_id)?;
                let mut incoming = *annotation;
                match layer.location(&incoming.id) {
                    Ok((page, index)) => {
                        let current = &layer.pages[page].annotations[index];
                        if current.locked
                            && (page != target || !current.allows_locked_replacement(&incoming))
                        {
                            return Err(ReviewError::Locked(current.id.to_string()));
                        }
                        incoming.created_at = current.created_at.clone();
                        incoming.source_annotation_id = current.source_annotation_id.clone();
                        if current == &incoming && page == target {
                            return Ok(());
                        }
                        incoming.modified_at = at.clone();
                        if page == target {
                            layer.pages[page].annotations[index] = incoming;
                        } else {
                            layer.pages[page].annotations.remove(index);
                            layer.pages[target].annotations.push(incoming);
                        }
                    }
                    Err(ReviewError::MissingAnnotation(_)) => {
                        layer.pages[target].annotations.push(incoming);
                    }
                    Err(error) => return Err(error),
                }
            }
            Self::Remove { id } => {
                let (page, index) = layer.location(&id)?;
                layer.pages[page].annotations[index].ensure_unlocked()?;
                layer.pages[page].annotations.remove(index);
            }
            Self::Translate { id, delta } => {
                let current = layer.annotation_mut(&id)?;
                let next = current.translated(delta, at.clone())?;
                if next.geometry != current.geometry {
                    *current = next;
                }
            }
            Self::Resize {
                id,
                bounds,
                page_size,
            } => {
                let current = layer.annotation_mut(&id)?;
                *current = current.resized(bounds, page_size, metrics, at.clone())?;
            }
            Self::RotatePage {
                page_id,
                quarter_turns,
            } => {
                let index = layer.page_index(&page_id)?;
                for annotation in &mut layer.pages[index].annotations {
                    *annotation = annotation.rotated_quarter_turns(quarter_turns)?;
                }
            }
            Self::Reply { id, reply } => {
                let current = layer.annotation_mut(&id)?;
                *current = current.with_reply(reply)?;
            }
            Self::RemoveReply { id, reply_id } => {
                let current = layer.annotation_mut(&id)?;
                *current = current.without_reply(&reply_id, at.clone())?;
            }
            Self::UpdateReply {
                id,
                reply_id,
                patch,
            } => {
                let current = layer.annotation_mut(&id)?;
                *current = current.with_updated_reply(&reply_id, &patch, at.clone())?;
            }
            Self::Resolve { id, resolved } => {
                let current = layer.annotation_mut(&id)?;
                if current.resolved != resolved {
                    *current = current.with_resolution(resolved, at.clone())?;
                }
            }
            Self::SetStatus { id, status } => {
                let current = layer.annotation_mut(&id)?;
                if current.status != status {
                    current.status = status;
                    current.modified_at = at.clone();
                }
            }
            Self::SetLocked { id, locked } => {
                let current = layer.annotation_mut(&id)?;
                if current.locked != locked {
                    current.locked = locked;
                    current.modified_at = at.clone();
                }
            }
            Self::Duplicate {
                id,
                page_id,
                new_id,
                reply_ids,
            } => {
                let target = layer.page_index(&page_id)?;
                let copy = layer
                    .annotation(&id)?
                    .duplicated(new_id, &reply_ids, at.clone())?;
                layer.pages[target].annotations.push(copy);
            }
            Self::Reorder { page_id, ids } => {
                let index = layer.page_index(&page_id)?;
                let page = &mut layer.pages[index];
                let unique: HashSet<_> = ids.iter().collect();
                if ids.len() != page.annotations.len()
                    || unique.len() != ids.len()
                    || page.annotations.iter().any(|a| !unique.contains(&a.id))
                {
                    return Err(invalid(
                        "annotation order must contain each existing identity once",
                    ));
                }
                // Z-order changes affect appearance, so a locked annotation's position is fixed.
                if page
                    .annotations
                    .iter()
                    .zip(&ids)
                    .any(|(a, id)| a.locked && &a.id != id)
                {
                    return Err(invalid(
                        "unlock annotations before changing their stacking position",
                    ));
                }
                let mut records: std::collections::HashMap<_, _> = page
                    .annotations
                    .drain(..)
                    .map(|a| (a.id.clone(), a))
                    .collect();
                page.annotations = ids
                    .into_iter()
                    .map(|id| {
                        records
                            .remove(&id)
                            .expect("validated annotation permutation")
                    })
                    .collect();
            }
            Self::Batch { commands } => {
                if commands.len() > 10_000 {
                    return Err(invalid("review batch exceeds the command limit"));
                }
                for command in commands {
                    command.apply(layer, at, metrics, depth + 1)?;
                }
            }
        }
        Ok(())
    }
}

/// Bounded metadata-only undo/redo for review integrations outside Pdf Studio.
pub struct ReviewEditor {
    current: ReviewLayer,
    past: VecDeque<ReviewLayer>,
    future: Vec<ReviewLayer>,
    capacity: usize,
}
impl ReviewEditor {
    pub fn new(layer: ReviewLayer, capacity: usize) -> ReviewResult<Self> {
        layer.validate()?;
        Ok(Self {
            current: layer,
            past: VecDeque::new(),
            future: vec![],
            capacity,
        })
    }
    pub fn layer(&self) -> &ReviewLayer {
        &self.current
    }
    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }
    pub fn execute(&mut self, command: ReviewCommand, at: ReviewTimestamp) -> ReviewResult<bool> {
        let mut next = self.current.clone();
        if !next.apply(command, at)? {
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
        let Some(previous) = self.past.pop_back() else {
            return false;
        };
        self.future
            .push(std::mem::replace(&mut self.current, previous));
        true
    }
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.future.pop() else {
            return false;
        };
        if self.capacity > 0 {
            self.past
                .push_back(std::mem::replace(&mut self.current, next));
        } else {
            self.current = next;
        }
        true
    }
}
