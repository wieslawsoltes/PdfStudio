//! Host-neutral project catalog projections shared by native UI and browser/database adapters.
//! Original assets and full document snapshots deliberately stay outside catalog responses.

use serde::{Deserialize, Serialize};

/// A small indexed projection of an editable project; no document bytes or credentials.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct ProjectSummary {
    pub id: String,
    pub title: String,
    pub page_count: usize,
    pub created_at: String,
    pub modified_at: String,
    pub opened_at: Option<String>,
    pub favorite: bool,
    pub trashed_at: Option<String>,
}

/// Catalog presentation is independent from the storage location currently being browsed.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct ProjectLibrarySnapshot {
    pub current_id: String,
    pub available: bool,
    pub busy: bool,
    pub view: String,
    pub query: String,
    pub selected_id: Option<String>,
    pub items: Vec<ProjectSummary>,
    pub recent_items: Vec<ProjectSummary>,
    pub can_load_more: bool,
    pub status: String,
    pub error: Option<String>,
    pub persisted: bool,
    /// Origin-wide storage estimates when the host exposes them.
    pub usage: Option<u64>,
    pub quota: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ProjectView {
    #[default]
    Recent,
    All,
    Favorites,
    Trash,
}

impl ProjectView {
    pub fn includes(self, project: &ProjectSummary) -> bool {
        match self {
            Self::Trash => project.trashed_at.is_some(),
            Self::Favorites => project.trashed_at.is_none() && project.favorite,
            Self::Recent | Self::All => project.trashed_at.is_none(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_catalog_projection_roundtrips_without_document_payloads() {
        let value = serde_json::json!({
            "currentId":"project-a", "available":true, "view":"recent",
            "items":[{"id":"project-a","title":"Invoice","pageCount":2,
                "createdAt":"2026-11-29T12:00:00Z","modifiedAt":"2026-11-29T13:00:00Z",
                "openedAt":"2026-11-29T13:05:00Z","favorite":true,"trashedAt":null}],
            "recentItems":[], "canLoadMore":true, "usage":4096, "quota":1048576, "persisted":true
        });
        let snapshot: ProjectLibrarySnapshot = serde_json::from_value(value).unwrap();
        assert_eq!(snapshot.items[0].page_count, 2);
        assert!(ProjectView::Favorites.includes(&snapshot.items[0]));
        let serialized = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(serialized["items"][0]["pageCount"], 2);
        assert_eq!(serialized["canLoadMore"], true);
        assert!(serialized["items"][0].get("assets").is_none());
        assert!(serialized["items"][0].get("document").is_none());
    }

    #[test]
    fn trash_is_exclusive_even_when_a_project_is_favorited() {
        let project = ProjectSummary {
            favorite: true,
            trashed_at: Some("2026-11-29T13:00:00Z".into()),
            ..Default::default()
        };
        assert!(ProjectView::Trash.includes(&project));
        for view in [
            ProjectView::Recent,
            ProjectView::All,
            ProjectView::Favorites,
        ] {
            assert!(!view.includes(&project));
        }
    }
}
