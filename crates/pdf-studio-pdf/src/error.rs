use thiserror::Error;

pub type Result<T> = std::result::Result<T, PdfError>;

#[derive(Debug, Error)]
pub enum PdfError {
    #[error("Invalid PDF operation: {0}")]
    Invalid(String),
    #[error("This operation is not supported for this document: {0}")]
    Unsupported(String),
    #[error("The document changed since the edit was prepared: {0}")]
    Conflict(String),
    #[error("The requested PDF object was not found: {0}")]
    NotFound(String),
    #[error("PDF resource limit exceeded: {0}")]
    Limit(String),
    #[error("Saving edits would invalidate existing digital signatures; reopen with allow_invalidate_signatures explicitly enabled")]
    SignedDocument,
    #[error("Saving edits to an encrypted input would produce an unencrypted PDF; reopen with allow_decrypted_output explicitly enabled")]
    EncryptedDocument,
    #[error("PDF parser/writer: {0}")]
    Pdf(#[from] lopdf::Error),
    #[error("PDF output: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON command: {0}")]
    Json(#[from] serde_json::Error),
}

pub(crate) fn invalid(message: impl Into<String>) -> PdfError {
    PdfError::Invalid(message.into())
}
