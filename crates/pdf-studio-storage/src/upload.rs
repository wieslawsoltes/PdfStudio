use crate::http::{ascii_json, check_transfer_size, encode, secure_url};
use crate::planner::{dropbox_commit, graph_item, DRIVE_FIELDS};
use crate::{
    Error, ErrorKind, HttpRequest, HttpResponse, Method, Planner, ProviderId, Result, StorageItem,
    WriteCondition, WriteTarget,
};
use serde_json::json;
use std::{
    fmt,
    sync::atomic::{AtomicU64, Ordering},
};
static BOUNDARY: AtomicU64 = AtomicU64::new(1);
#[derive(Clone)]
pub struct UploadSession {
    pub provider: ProviderId,
    pub total_bytes: u64,
    pub next_offset: u64,
    pub expires_at: Option<String>,
    pub(crate) target: WriteTarget,
    pub(crate) endpoint: String,
}
impl fmt::Debug for UploadSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UploadSession")
            .field("provider", &self.provider)
            .field("total_bytes", &self.total_bytes)
            .field("next_offset", &self.next_offset)
            .field("endpoint", &"[REDACTED]")
            .finish()
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UploadStatus {
    Pending { next_offset: u64 },
    Complete(StorageItem),
}
impl Planner {
    pub fn recommended_chunk_size(&self) -> usize {
        if self.provider == ProviderId::OneDrive {
            10 * 320 * 1024
        } else {
            8 * 1024 * 1024
        }
    }
    pub fn start_upload(&self, target: &WriteTarget, total_bytes: u64) -> Result<HttpRequest> {
        target.validate()?;
        self.check_id(&target.parent)?;
        check_transfer_size(total_bytes)?;
        if total_bytes == 0 {
            return Err(Error::invalid("Use small_upload for empty files"));
        }
        match self.provider {
            ProviderId::GoogleDrive => {
                let suffix = target
                    .existing
                    .as_ref()
                    .map(|item| format!("/{}", encode(&item.id.value)))
                    .unwrap_or_default();
                let method = if target.existing.is_some() {
                    Method::Patch
                } else {
                    Method::Post
                };
                HttpRequest::new(method, format!(
                    "https://www.googleapis.com/upload/drive/v3/files{suffix}?uploadType=resumable&fields={}",
                    encode(DRIVE_FIELDS)
                ))
                .header("X-Upload-Content-Type", &target.mime_type)?
                .header("X-Upload-Content-Length", total_bytes.to_string())?
                .json(google_metadata(target))
            }
            ProviderId::Dropbox => HttpRequest::new(
                Method::Post,
                "https://content.dropboxapi.com/2/files/upload_session/start",
            )
            .header("Dropbox-API-Arg", ascii_json(&json!({"close":false}))?)?
            .header("Content-Type", "application/octet-stream"),
            ProviderId::OneDrive => {
                let path = target
                    .existing
                    .as_ref()
                    .map(|item| graph_item(&item.id))
                    .unwrap_or_else(|| {
                        format!("{}:/{}:", graph_item(&target.parent), encode(&target.name))
                    });
                let name = target
                    .existing
                    .as_ref()
                    .map(|item| item.name.as_str())
                    .unwrap_or(&target.name);
                let behavior = if target.condition == WriteCondition::Create {
                    "fail"
                } else {
                    "replace"
                };
                let mut request = HttpRequest::new(
                    Method::Post,
                    format!("https://graph.microsoft.com/v1.0{path}/createUploadSession"),
                )
                .json(
                    json!({"item": {"name": name, "@microsoft.graph.conflictBehavior": behavior}}),
                )?;
                if let WriteCondition::MatchRevision(revision) = &target.condition {
                    request = request.header("If-Match", revision)?;
                }
                Ok(request)
            }
            _ => Err(Error::new(
                ErrorKind::Unsupported,
                "This provider has no HTTP upload sessions",
            )),
        }
    }
    pub fn upload_session(
        &self,
        target: WriteTarget,
        total_bytes: u64,
        response: &HttpResponse,
    ) -> Result<UploadSession> {
        target.validate()?;
        self.check_id(&target.parent)?;
        response.ensure_success()?;
        check_transfer_size(total_bytes)?;
        if total_bytes == 0 {
            return Err(Error::invalid("Use small_upload for empty files"));
        }
        let (endpoint, expires_at) = match self.provider {
            ProviderId::GoogleDrive => {
                let value = response.header("Location").ok_or_else(|| {
                    Error::new(
                        ErrorKind::InvalidResponse,
                        "Drive upload response has no session location",
                    )
                })?;
                secure_url(value, &["www.googleapis.com"])?;
                (value.into(), None)
            }
            ProviderId::Dropbox => {
                let value = response.json()?;
                let id = value["session_id"]
                    .as_str()
                    .filter(|s| !s.is_empty() && s.len() < 4096)
                    .ok_or_else(|| {
                        Error::new(ErrorKind::InvalidResponse, "Dropbox returned no session ID")
                    })?;
                (id.into(), None)
            }
            ProviderId::OneDrive => {
                let value = response.json()?;
                let url = value["uploadUrl"].as_str().ok_or_else(|| {
                    Error::new(
                        ErrorKind::InvalidResponse,
                        "OneDrive returned no upload URL",
                    )
                })?;
                secure_url(
                    url,
                    &[
                        ".1drv.com",
                        ".1drv.ms",
                        ".sharepoint.com",
                        ".sharepoint-df.com",
                    ],
                )?;
                (
                    url.into(),
                    value["expirationDateTime"].as_str().map(str::to_owned),
                )
            }
            _ => {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    "No cloud upload session for this provider",
                ))
            }
        };
        Ok(UploadSession {
            provider: self.provider,
            total_bytes,
            next_offset: 0,
            target,
            endpoint,
            expires_at,
        })
    }
    pub fn upload_chunk(&self, session: &UploadSession, data: &[u8]) -> Result<HttpRequest> {
        self.check_session(session)?;
        let end = session
            .next_offset
            .checked_add(data.len() as u64)
            .ok_or_else(|| Error::invalid("Upload range overflow"))?;
        if data.is_empty() || end > session.total_bytes {
            return Err(Error::invalid("Invalid upload chunk range"));
        }
        let final_chunk = end == session.total_bytes;
        let alignment = match self.provider {
            ProviderId::GoogleDrive => 256 * 1024,
            ProviderId::OneDrive => 320 * 1024,
            _ => 1,
        };
        if !final_chunk && !data.len().is_multiple_of(alignment) {
            return Err(Error::invalid(
                "Nonfinal upload chunk has invalid provider alignment",
            ));
        }
        let mut request = match self.provider {
            ProviderId::GoogleDrive | ProviderId::OneDrive => {
                let mut request = HttpRequest::new(Method::Put, &session.endpoint)
                    .header("Content-Type", &session.target.mime_type)?
                    .header(
                        "Content-Range",
                        format!(
                            "bytes {}-{}/{}",
                            session.next_offset,
                            end - 1,
                            session.total_bytes
                        ),
                    )?;
                request.authenticated = self.provider == ProviderId::GoogleDrive;
                request
            }
            ProviderId::Dropbox => {
                let cursor = json!({"session_id":session.endpoint,"offset":session.next_offset});
                let (route, arg) = if final_chunk {
                    (
                        "finish",
                        json!({"cursor":cursor,"commit":dropbox_commit(&session.target)?}),
                    )
                } else {
                    ("append_v2", json!({"cursor":cursor,"close":false}))
                };
                HttpRequest::new(
                    Method::Post,
                    format!("https://content.dropboxapi.com/2/files/upload_session/{route}"),
                )
                .header("Dropbox-API-Arg", ascii_json(&arg)?)?
                .header("Content-Type", "application/octet-stream")?
            }
            _ => unreachable!(),
        };
        request.body = data.to_vec();
        Ok(request)
    }
    pub fn upload_status_request(&self, session: &UploadSession) -> Result<HttpRequest> {
        self.check_session(session)?;
        match self.provider {
            ProviderId::GoogleDrive => HttpRequest::new(Method::Put, &session.endpoint)
                .header("Content-Range", format!("bytes */{}", session.total_bytes)),
            ProviderId::OneDrive => {
                let mut request = HttpRequest::new(Method::Get, &session.endpoint);
                request.authenticated = false;
                Ok(request)
            }
            ProviderId::Dropbox => Err(Error::new(
                ErrorKind::Unsupported,
                "Dropbox resumes from append responses or incorrect_offset; it has no upload status endpoint",
            )),
            _ => unreachable!(),
        }
    }
    pub fn cancel_upload_request(&self, session: &UploadSession) -> Result<HttpRequest> {
        self.check_session(session)?;
        if self.provider != ProviderId::OneDrive {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "Stop sending chunks; this provider has no supported session cancellation endpoint",
            ));
        }
        let mut request = HttpRequest::new(Method::Delete, &session.endpoint);
        request.authenticated = false;
        Ok(request)
    }
    pub fn apply_upload_response(
        &self,
        session: &mut UploadSession,
        sent_bytes: u64,
        response: &HttpResponse,
    ) -> Result<UploadStatus> {
        self.check_session(session)?;
        if response.status >= 400 {
            let error = response.error();
            if error.kind == ErrorKind::OffsetMismatch {
                if let Some(offset) = error.correct_offset {
                    if offset <= session.total_bytes {
                        session.next_offset = offset;
                        return Ok(UploadStatus::Pending {
                            next_offset: offset,
                        });
                    }
                }
            }
            return Err(error);
        }
        let pending = match self.provider {
            ProviderId::GoogleDrive if response.status == 308 => {
                Some(match response.header("Range") {
                    None => 0,
                    Some(value) => value
                        .strip_prefix("bytes=0-")
                        .and_then(|v| v.parse::<u64>().ok())
                        .and_then(|v| v.checked_add(1))
                        .ok_or_else(|| {
                            Error::new(
                                ErrorKind::InvalidResponse,
                                "Drive returned an invalid upload range",
                            )
                        })?,
                })
            }
            ProviderId::OneDrive if response.status == 202 => Some(
                response.json()?["nextExpectedRanges"]
                    .get(0)
                    .and_then(|v| v.as_str())
                    .and_then(|v| v.split('-').next())
                    .and_then(|v| v.parse::<u64>().ok())
                    .ok_or_else(|| {
                        Error::new(
                            ErrorKind::InvalidResponse,
                            "OneDrive returned an invalid upload range",
                        )
                    })?,
            ),
            ProviderId::Dropbox
                if session.next_offset + sent_bytes < session.total_bytes
                    && response.status == 200 =>
            {
                Some(session.next_offset + sent_bytes)
            }
            _ => None,
        };
        if let Some(offset) = pending {
            if offset > session.total_bytes {
                return Err(Error::new(
                    ErrorKind::InvalidResponse,
                    "Upload offset exceeds file size",
                ));
            }
            session.next_offset = offset;
            return Ok(UploadStatus::Pending {
                next_offset: offset,
            });
        }
        response.ensure_success()?;
        let item = self.decode_item(&response.json()?)?;
        session.next_offset = session.total_bytes;
        Ok(UploadStatus::Complete(item))
    }
    fn check_session(&self, session: &UploadSession) -> Result<()> {
        if session.provider != self.provider || session.next_offset > session.total_bytes {
            return Err(Error::invalid(
                "Upload session does not match the provider or file size",
            ));
        }
        check_transfer_size(session.total_bytes)
    }
    pub fn small_upload(&self, target: &WriteTarget, data: &[u8]) -> Result<HttpRequest> {
        target.validate()?;
        self.check_id(&target.parent)?;
        check_transfer_size(data.len() as u64)?;
        match self.provider {
            ProviderId::GoogleDrive => {
                let suffix = target
                    .existing
                    .as_ref()
                    .map(|item| format!("/{}", encode(&item.id.value)))
                    .unwrap_or_default();
                let mut boundary = format!(
                    "pdfstudio_boundary_{}",
                    BOUNDARY.fetch_add(1, Ordering::Relaxed)
                );
                while data
                    .windows(boundary.len())
                    .any(|window| window == boundary.as_bytes())
                {
                    boundary.push('_');
                }
                let mut body = format!(
                    "--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{}\r\n--{boundary}\r\nContent-Type: {}\r\n\r\n",
                    google_metadata(target), target.mime_type
                ).into_bytes();
                body.extend_from_slice(data);
                body.extend_from_slice(format!("\r\n--{boundary}--").as_bytes());
                let method = if target.existing.is_some() {
                    Method::Patch
                } else {
                    Method::Post
                };
                let mut request = HttpRequest::new(method, format!(
                    "https://www.googleapis.com/upload/drive/v3/files{suffix}?uploadType=multipart&fields={}",
                    encode(DRIVE_FIELDS)
                )).header("Content-Type", format!("multipart/related; boundary={boundary}"))?;
                request.body = body;
                Ok(request)
            }
            ProviderId::Dropbox => {
                let mut request = HttpRequest::new(
                    Method::Post,
                    "https://content.dropboxapi.com/2/files/upload",
                )
                .header("Content-Type", "application/octet-stream")?
                .header("Dropbox-API-Arg", ascii_json(&dropbox_commit(target)?)?)?;
                request.body = data.to_vec();
                Ok(request)
            }
            ProviderId::OneDrive => {
                let path = target
                    .existing
                    .as_ref()
                    .map(|item| graph_item(&item.id))
                    .unwrap_or_else(|| {
                        format!("{}:/{}:", graph_item(&target.parent), encode(&target.name))
                    });
                let behavior = if target.condition == WriteCondition::Create {
                    "fail"
                } else {
                    "replace"
                };
                let mut request = HttpRequest::new(Method::Put, format!(
                    "https://graph.microsoft.com/v1.0{path}/content?@microsoft.graph.conflictBehavior={behavior}"
                )).header("Content-Type", &target.mime_type)?;
                if let WriteCondition::MatchRevision(revision) = &target.condition {
                    request = request.header("If-Match", revision)?;
                }
                request.body = data.to_vec();
                Ok(request)
            }
            _ => Err(Error::new(
                ErrorKind::Unsupported,
                "This location requires a platform storage adapter",
            )),
        }
    }
}
fn google_metadata(target: &WriteTarget) -> serde_json::Value {
    let mut value = json!({"name":target.existing.as_ref().map(|item|item.name.as_str()).unwrap_or(&target.name),"mimeType":target.mime_type});
    if target.existing.is_none() {
        value["parents"] = json!([target.parent.value]);
    }
    value
}
