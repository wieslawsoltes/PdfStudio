use crate::{invalid, Error, Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, future::Future, pin::Pin};

pub type TransportFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + 'a>>;
pub const MAX_RESPONSE_BYTES: usize = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
    Options,
}
impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
            Self::Head => "HEAD",
            Self::Options => "OPTIONS",
        }
    }
}

#[derive(Clone)]
pub struct HttpRequest {
    pub method: Method,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}
impl std::fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let origin = url::Url::parse(&self.url)
            .ok()
            .map(|u| u.origin().ascii_serialization());
        f.debug_struct("HttpRequest")
            .field("method", &self.method)
            .field("origin", &origin)
            .field("body_bytes", &self.body.len())
            .finish()
    }
}
impl HttpRequest {
    pub fn new(method: Method, url: String) -> Self {
        Self {
            method,
            url,
            headers: BTreeMap::new(),
            body: Vec::new(),
        }
    }
    pub fn json(mut self, value: &impl Serialize) -> Result<Self> {
        self.headers
            .insert("Content-Type".into(), "application/json".into());
        self.body = serde_json::to_vec(value)?;
        Ok(self)
    }
    pub fn bearer(mut self, token: &AccessToken) -> Self {
        self.headers
            .retain(|name, _| !name.eq_ignore_ascii_case("Authorization"));
        self.headers
            .insert("Authorization".into(), format!("Bearer {}", token.expose()));
        self
    }
}

#[derive(Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}
impl std::fmt::Debug for HttpResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpResponse")
            .field("status", &self.status)
            .field("body_bytes", &self.body.len())
            .finish()
    }
}
impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
    pub fn ensure_success(&self) -> Result<()> {
        if (200..300).contains(&self.status) {
            return Ok(());
        }
        let json: serde_json::Value = serde_json::from_slice(&self.body).unwrap_or_default();
        Err(Error::Provider {
            status: self.status,
            code: json["errorCode"]
                .as_str()
                .or(json["error"].as_str())
                .unwrap_or("HTTP_ERROR")
                .to_owned(),
            message: json["message"]
                .as_str()
                .or(json["error_description"].as_str())
                .unwrap_or("DocuSign request failed")
                .chars()
                .take(2000)
                .collect(),
            retry_after_seconds: self.header("Retry-After").and_then(|v| v.parse().ok()),
            request_id: self.header("X-DocuSign-TraceToken").map(str::to_owned),
        })
    }
    pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        self.ensure_success()?;
        if self.body.len() > 32 * 1024 * 1024 {
            return Err(invalid("DocuSign JSON response exceeds 32 MiB"));
        }
        Ok(serde_json::from_slice(&self.body)?)
    }
}

/// Implementations must not follow redirects with bearer credentials or log request bodies.
/// Dropping the returned future should cancel transport work. The core imposes no runtime.
pub trait HttpTransport {
    fn send(&self, request: HttpRequest) -> TransportFuture<'_, HttpResponse>;
}

pub struct AccessToken(String);
impl AccessToken {
    pub fn new(value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        if value.is_empty() || value.bytes().any(|b| b <= 32 || b >= 127) {
            return Err(invalid("Invalid bearer token"));
        }
        Ok(Self(value))
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
}
impl std::fmt::Debug for AccessToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AccessToken([redacted])")
    }
}
