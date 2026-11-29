//! Complete transport-independent DocuSign eSignature v2.1 API routing, typed common
//! workflows, and public PKCE OAuth request planning. No client secrets are required.
//! Requests are inert values until explicitly sent by the caller's transport.

mod api;
mod auth;
mod http;
mod models;
pub use api::*;
pub use auth::*;
pub use http::*;
pub use models::*;
#[cfg(all(feature = "reqwest-transport", not(target_arch = "wasm32")))]
mod reqwest_transport;
#[cfg(all(feature = "reqwest-transport", not(target_arch = "wasm32")))]
pub use reqwest_transport::ReqwestTransport;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Network(String),
    #[error("{code}: {message}")]
    Provider {
        status: u16,
        code: String,
        message: String,
        retry_after_seconds: Option<u64>,
        request_id: Option<String>,
    },
    #[error("Invalid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Signing(#[from] pdf_studio_signing::Error),
}
pub type Result<T> = std::result::Result<T, Error>;
pub(crate) fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}
