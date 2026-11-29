//! Provider-neutral signing definitions and an external-CMS PDF signing protocol.
//!
//! A drawn signature appearance is not a cryptographic signature. This crate prepares
//! a real PDF signature dictionary incrementally, returns the exact bytes/digest to
//! sign, and embeds caller-provided detached CMS without rewriting signed bytes.
//! Certificate selection, CMS construction, private keys, trust validation and
//! timestamp authorities belong to the caller's explicit signing implementation.

mod model;
mod pdf;
pub use model::*;
pub use pdf::*;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Unsupported(String),
    #[error("PDF processing failed: {0}")]
    Pdf(#[from] lopdf::Error),
    #[error("Could not write PDF: {0}")]
    Io(#[from] std::io::Error),
}
pub type Result<T> = std::result::Result<T, Error>;
pub(crate) fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}
