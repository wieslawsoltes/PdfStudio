use crate::HelpCatalog;
use serde::{Deserialize, Serialize};
use std::fmt;

const MAX_HISTORY: usize = 64;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelpMode {
    #[default]
    Browse,
    Inspect,
}

/// A persistable navigation snapshot, containing only catalog identities.
/// Restore through `HelpSession::restore` to validate it against the current catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelpSessionSnapshot {
    pub version: u32,
    pub visible: bool,
    pub mode: HelpMode,
    pub current: Option<String>,
    /// `None` represents the help library, which participates in history.
    pub back: Vec<Option<String>>,
    pub forward: Vec<Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionError {
    UnsupportedSnapshotVersion(u32),
}
impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedSnapshotVersion(version) => {
                write!(f, "Unsupported help snapshot version {version}")
            }
        }
    }
}
impl std::error::Error for SessionError {}

/// A help session never executes application commands. Browsing history is
/// bounded independently of a document's size or lifetime.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HelpSession {
    visible: bool,
    mode: HelpMode,
    current: Option<String>,
    back: Vec<Option<String>>,
    forward: Vec<Option<String>>,
}

impl HelpSession {
    pub fn is_visible(&self) -> bool {
        self.visible
    }
    pub fn mode(&self) -> HelpMode {
        self.mode
    }
    pub fn current_id(&self) -> Option<&str> {
        self.current.as_deref()
    }
    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }
    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    /// Unknown topics leave the session entirely unchanged.
    pub fn open(&mut self, catalog: &HelpCatalog, id: &str) -> bool {
        if catalog.get(id).is_none() {
            return false;
        }
        if self.current.as_deref() != Some(id) {
            if self.current.is_some() || self.visible {
                push(&mut self.back, self.current.take());
            }
            self.forward.clear();
            self.current = Some(id.to_owned());
        }
        self.visible = true;
        self.mode = HelpMode::Browse;
        true
    }

    pub fn show_library(&mut self) {
        if self.current.is_some() {
            push(&mut self.back, self.current.take());
            self.forward.clear();
        }
        self.visible = true;
        self.mode = HelpMode::Browse;
    }

    pub fn inspect(&mut self) {
        self.visible = true;
        self.mode = HelpMode::Inspect;
    }

    pub fn inspect_anchor<'a>(
        &mut self,
        catalog: &HelpCatalog,
        anchors: impl IntoIterator<Item = &'a str>,
    ) -> bool {
        let Some(topic) = catalog.resolve_anchor_path(anchors) else {
            return false;
        };
        self.open(catalog, &topic.id);
        self.mode = HelpMode::Inspect;
        true
    }

    pub fn dismiss(&mut self) {
        self.visible = false;
        self.mode = HelpMode::Browse;
    }
    pub fn reopen(&mut self) {
        self.visible = true;
    }

    pub fn back(&mut self, catalog: &HelpCatalog) -> bool {
        self.reconcile(catalog);
        let Some(previous) = self.back.pop() else {
            return false;
        };
        push(
            &mut self.forward,
            std::mem::replace(&mut self.current, previous),
        );
        self.visible = true;
        true
    }

    pub fn forward(&mut self, catalog: &HelpCatalog) -> bool {
        self.reconcile(catalog);
        let Some(next) = self.forward.pop() else {
            return false;
        };
        push(&mut self.back, std::mem::replace(&mut self.current, next));
        self.visible = true;
        true
    }

    /// Reconcile after switching catalogs/plugins. Removed active topics return
    /// to the help library rather than displaying stale content or a false anchor.
    pub fn reconcile(&mut self, catalog: &HelpCatalog) {
        if self
            .current
            .as_deref()
            .is_some_and(|id| catalog.get(id).is_none())
        {
            self.current = None;
        }
        self.back
            .retain(|id| id.as_deref().is_none_or(|id| catalog.get(id).is_some()));
        self.forward
            .retain(|id| id.as_deref().is_none_or(|id| catalog.get(id).is_some()));
    }

    pub fn snapshot(&self) -> HelpSessionSnapshot {
        HelpSessionSnapshot {
            version: 1,
            visible: self.visible,
            mode: self.mode,
            current: self.current.clone(),
            back: self.back.clone(),
            forward: self.forward.clone(),
        }
    }

    pub fn restore(
        snapshot: HelpSessionSnapshot,
        catalog: &HelpCatalog,
    ) -> Result<Self, SessionError> {
        if snapshot.version != 1 {
            return Err(SessionError::UnsupportedSnapshotVersion(snapshot.version));
        }
        let valid_tail = |items: Vec<Option<String>>| {
            let start = items.len().saturating_sub(MAX_HISTORY);
            items
                .into_iter()
                .skip(start)
                .filter(|id| id.as_deref().is_none_or(|id| catalog.get(id).is_some()))
                .collect()
        };
        let mut result = Self {
            visible: snapshot.visible,
            mode: snapshot.mode,
            current: snapshot.current,
            back: valid_tail(snapshot.back),
            forward: valid_tail(snapshot.forward),
        };
        result.reconcile(catalog);
        Ok(result)
    }
}

fn push(history: &mut Vec<Option<String>>, id: Option<String>) {
    if history.last() == Some(&id) {
        return;
    }
    if history.len() == MAX_HISTORY {
        history.remove(0);
    }
    history.push(id);
}
