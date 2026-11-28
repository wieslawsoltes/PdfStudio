use crate::{Error, ErrorKind, Result, TransferProgress, TransportFuture, MAX_TRANSFER_BYTES};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt};
use url::Url;
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}
impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }
}
#[derive(Clone)]
pub struct HttpRequest {
    pub method: Method,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
    pub authenticated: bool,
}
impl fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let host = Url::parse(&self.url)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned));
        f.debug_struct("HttpRequest")
            .field("method", &self.method)
            .field("host", &host)
            .field("headers", &self.headers.keys().collect::<Vec<_>>())
            .field("body_bytes", &self.body.len())
            .field("authenticated", &self.authenticated)
            .finish()
    }
}
impl HttpRequest {
    pub fn new(method: Method, url: impl Into<String>) -> Self {
        Self {
            method,
            url: url.into(),
            headers: BTreeMap::new(),
            body: Vec::new(),
            authenticated: true,
        }
    }
    pub fn json(mut self, value: serde_json::Value) -> Result<Self> {
        self.headers
            .insert("Content-Type".into(), "application/json".into());
        self.body = serde_json::to_vec(&value)?;
        Ok(self)
    }
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Result<Self> {
        let name = name.into();
        let value = value.into();
        if name.is_empty()
            || name.bytes().any(|b| b <= 32 || b >= 127 || b == b':')
            || value.contains(['\r', '\n'])
        {
            return Err(Error::invalid("Invalid HTTP header"));
        }
        self.headers.insert(name, value);
        Ok(self)
    }
}
#[derive(Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}
impl fmt::Debug for HttpResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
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
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
    pub fn json(&self) -> Result<serde_json::Value> {
        if self.body.len() > 16 * 1024 * 1024 {
            return Err(Error::new(
                ErrorKind::InvalidResponse,
                "Provider JSON exceeds 16 MB",
            ));
        }
        Ok(serde_json::from_slice(&self.body)?)
    }
    pub fn ensure_success(&self) -> Result<()> {
        if (200..300).contains(&self.status) {
            Ok(())
        } else {
            Err(self.error())
        }
    }
    pub fn error(&self) -> Error {
        let value = self.json().unwrap_or_default();
        let summary = value["error_summary"].as_str().unwrap_or("");
        let kind = if summary.contains("not_found") {
            ErrorKind::NotFound
        } else if summary.contains("incorrect_offset") {
            ErrorKind::OffsetMismatch
        } else if summary.contains("insufficient_space") {
            ErrorKind::QuotaExceeded
        } else {
            match self.status {
                401 => ErrorKind::AuthenticationRequired,
                403 => ErrorKind::PermissionDenied,
                404 => ErrorKind::NotFound,
                409 | 412 => ErrorKind::Conflict,
                429 => ErrorKind::RateLimited,
                507 => ErrorKind::QuotaExceeded,
                _ => ErrorKind::Network,
            }
        };
        let message = match kind {
            ErrorKind::AuthenticationRequired => "Storage authorization expired",
            ErrorKind::PermissionDenied => "Storage permission denied",
            ErrorKind::NotFound => "Storage object not found",
            ErrorKind::Conflict => {
                "Storage conflict: refresh and save a copy or explicitly replace"
            }
            ErrorKind::RateLimited => "Storage provider rate limit reached",
            ErrorKind::QuotaExceeded => "Storage quota exceeded",
            ErrorKind::OffsetMismatch => "Resumable upload offset mismatch",
            _ => "Storage provider request failed",
        };
        let mut error = Error::new(kind, message);
        error.status = Some(self.status);
        error.retry_after_seconds = self.header("Retry-After").and_then(|v| v.parse().ok());
        error.correct_offset = value
            .pointer("/error/correct_offset")
            .or_else(|| value.pointer("/error/lookup_failed/correct_offset"))
            .and_then(serde_json::Value::as_u64);
        error
    }
}
pub trait HttpTransport {
    fn send(&self, request: HttpRequest) -> TransportFuture<'_, HttpResponse>;
    /// Override to report streaming download progress. The default reports completion.
    fn send_with_progress<'a>(
        &'a self,
        request: HttpRequest,
        progress: &'a dyn Fn(TransferProgress),
    ) -> TransportFuture<'a, HttpResponse> {
        Box::pin(async move {
            let response = self.send(request).await?;
            progress(TransferProgress {
                transferred: response.body.len() as u64,
                total: response.body.len() as u64,
            });
            Ok(response)
        })
    }
}
pub struct AccessToken(String);
impl AccessToken {
    pub fn new(value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        if value.is_empty() || value.contains(['\r', '\n']) {
            return Err(Error::invalid("Invalid access token"));
        }
        Ok(Self(value))
    }
    pub(crate) fn value(&self) -> &str {
        &self.0
    }
}
impl fmt::Debug for AccessToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AccessToken([REDACTED])")
    }
}
pub(crate) fn secure_url(value: &str, hosts: &[&str]) -> Result<Url> {
    let url = Url::parse(value).map_err(|_| Error::invalid("Invalid provider URL"))?;
    let host = url.host_str().unwrap_or("");
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || !hosts.iter().any(|allowed| {
            if allowed.starts_with('.') {
                host.ends_with(allowed)
            } else {
                host == *allowed
            }
        })
    {
        return Err(Error::invalid("Untrusted provider URL"));
    }
    Ok(url)
}
pub(crate) fn encode(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}
pub(crate) fn ascii_json(value: &serde_json::Value) -> Result<String> {
    let mut output = String::new();
    for c in serde_json::to_string(value)?.chars() {
        if c as u32 >= 127 {
            let mut utf16 = [0u16; 2];
            for unit in c.encode_utf16(&mut utf16) {
                use std::fmt::Write;
                write!(&mut output, "\\u{unit:04x}").unwrap();
            }
        } else {
            output.push(c);
        }
    }
    Ok(output)
}
pub(crate) fn check_transfer_size(size: u64) -> Result<()> {
    if size > MAX_TRANSFER_BYTES {
        Err(Error::invalid("Transfer exceeds the 512 MB safety limit"))
    } else {
        Ok(())
    }
}
