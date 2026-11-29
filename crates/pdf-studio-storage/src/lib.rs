//! File storage independent of UI, browser globals and any OAuth implementation.
//!
//! [`Planner`] constructs auditable requests. [`Client`] executes them through an
//! injected [`HttpTransport`]. OAuth access tokens are supplied by the host and
//! never serialized. Optional native [`ReqwestTransport`] disables redirects so
//! bearer credentials cannot migrate to an unrelated server.
mod catalog;
mod client;
mod contracts;
mod http;
mod planner;
#[cfg(all(feature = "reqwest-transport", not(target_arch = "wasm32")))]
mod reqwest_transport;
mod upload;
pub use catalog::*;
pub use client::*;
pub use contracts::*;
pub use http::*;
pub use planner::*;
#[cfg(all(feature = "reqwest-transport", not(target_arch = "wasm32")))]
pub use reqwest_transport::*;
pub use upload::*;
