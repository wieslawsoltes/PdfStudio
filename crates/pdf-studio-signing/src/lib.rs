//! Portable PDF signatures, local certificate identities and offline validation.
//! Trust anchors, verification time and fetched evidence are supplied explicitly by
//! the host. The core performs no network requests and never persists private keys.
//! A drawn signature appearance is separate from a cryptographic signature.

mod certificates;
mod cms_signing;
mod crypto;
mod dss;
mod identity;
mod model;
mod pdf;
mod pfx;
mod revocation;
mod timestamp;
mod validation;
pub use certificates::*;
pub use cms_signing::*;
pub use dss::*;
pub use identity::*;
pub use model::*;
pub use pdf::*;
pub use revocation::*;
pub use timestamp::*;
pub use validation::*;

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
    #[error("Invalid ASN.1 encoding: {0}")]
    Der(#[from] der::Error),
}
pub type Result<T> = std::result::Result<T, Error>;
pub(crate) fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}
