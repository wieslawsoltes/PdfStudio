//! Platform-independent document state and PDF generation.
//!
//! Source images are addressed by immutable keys. Pixel storage belongs to the
//! host (an asset store, IndexedDB, or a native file cache), so undo snapshots do
//! not copy photographs. Export takes processed pixels separately.

mod annotations;
mod error;
pub mod export;
mod history;
mod layout;
mod model;
pub mod review;

pub use annotations::*;
pub use error::{DocumentError, Result};
pub use export::{export_pdf, ExportOptions, ImageData, PageImage};
pub use history::{Command, DocumentEditor};
pub use layout::*;
pub use model::*;
