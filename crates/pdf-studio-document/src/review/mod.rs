//! Portable, versioned review records and atomic editing independent of any UI.
//!
//! Record JSON is compatible with the browser annotation schema: top-left
//! normalized coordinates, clockwise text angles, and ISO-8601 timestamps.
//! Native editable PDF/XFDF encoding is implemented by the browser adapters;
//! [`ReviewAnnotation::to_legacy_overlays`] is an explicit, checked bridge for
//! the legacy Rust flattened-overlay exporter. Redactions never use that bridge.

mod geometry;
mod layer;
mod legacy;
mod record;

pub use geometry::*;
pub use layer::*;
pub use record::*;

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReviewError {
    Invalid(String),
    MissingPage(String),
    MissingAnnotation(String),
    Locked(String),
    DuplicateIdentity(String),
    UnsupportedFlattening { id: String, reason: String },
}
impl fmt::Display for ReviewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) => write!(f, "Invalid review data: {message}"),
            Self::MissingPage(id) => write!(f, "Review page {id} does not exist"),
            Self::MissingAnnotation(id) => write!(f, "Review annotation {id} does not exist"),
            Self::Locked(id) => write!(
                f,
                "Unlock annotation {id} before changing its geometry or contents"
            ),
            Self::DuplicateIdentity(id) => write!(f, "Duplicate review identity: {id}"),
            Self::UnsupportedFlattening { id, reason } => write!(
                f,
                "Cannot flatten annotation {id} through the legacy exporter: {reason}"
            ),
        }
    }
}
impl std::error::Error for ReviewError {}
pub type ReviewResult<T> = Result<T, ReviewError>;
pub(crate) fn invalid(message: impl Into<String>) -> ReviewError {
    ReviewError::Invalid(message.into())
}
