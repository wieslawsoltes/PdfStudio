//! Contextual help that explains application controls without owning their actions.
//!
//! The default feature exposes a validated catalog, deterministic search, bounded
//! navigation history, and viewport-safe placement. Enable `ui` for native
//! FerroUI cards and spotlight overlays. Applications resolve their own control
//! anchors and explicitly handle navigation/action callbacks.

mod catalog;
mod geometry;
mod session;

pub use catalog::{CatalogError, HelpCatalog, HelpSection, HelpShortcut, HelpTopic, SearchHit};
pub use geometry::{
    place_callout, spotlight_regions, AnchorVisibility, CalloutLayout, Placement, PlacementOptions,
    Rect, Size,
};
pub use session::{HelpMode, HelpSession, HelpSessionSnapshot, SessionError};

#[cfg(feature = "ui")]
pub mod ui;
