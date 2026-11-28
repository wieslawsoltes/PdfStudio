use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fmt,
    future::Future,
    pin::Pin,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    task::{Poll, Waker},
};

pub const ROOT: &str = "root";
pub const MAX_TRANSFER_BYTES: u64 = 512 * 1024 * 1024;
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderId {
    Workspace,
    Local,
    GoogleDrive,
    Dropbox,
    #[serde(rename = "onedrive")]
    OneDrive,
    #[serde(rename = "icloud")]
    IcloudFiles,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectId {
    pub provider: ProviderId,
    pub value: String,
}
impl ObjectId {
    pub fn new(provider: ProviderId, value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        if value.is_empty() || value.len() > 4096 || value.chars().any(char::is_control) {
            return Err(Error::invalid("Invalid storage object identity"));
        }
        Ok(Self { provider, value })
    }
    pub fn root(provider: ProviderId) -> Self {
        Self {
            provider,
            value: ROOT.into(),
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ItemKind {
    File,
    Folder,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageItem {
    pub id: ObjectId,
    pub name: String,
    pub kind: ItemKind,
    pub parent_id: Option<ObjectId>,
    pub mime_type: String,
    pub size: u64,
    pub modified_time: Option<String>,
    pub revision: Option<String>,
    pub web_url: Option<String>,
    pub path: Option<String>,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub list: bool,
    pub search: bool,
    pub read: bool,
    pub write: bool,
    pub create_folder: bool,
    pub rename: bool,
    #[serde(rename = "move")]
    pub move_item: bool,
    pub delete: bool,
    pub conditional_write: bool,
    pub resumable_upload: bool,
}
impl ProviderId {
    pub fn capabilities(self) -> Capabilities {
        match self {
            Self::GoogleDrive | Self::Dropbox | Self::OneDrive => Capabilities {
                list: true,
                search: true,
                read: true,
                write: true,
                create_folder: true,
                rename: true,
                move_item: true,
                delete: true,
                conditional_write: self != Self::GoogleDrive,
                resumable_upload: true,
            },
            Self::Workspace => Capabilities {
                list: true,
                search: true,
                read: true,
                write: true,
                create_folder: true,
                rename: true,
                move_item: true,
                delete: true,
                conditional_write: true,
                resumable_upload: false,
            },
            Self::Local => Capabilities {
                list: true,
                search: true,
                read: true,
                write: true,
                create_folder: true,
                delete: true,
                ..Default::default()
            },
            Self::IcloudFiles => Capabilities {
                read: true,
                write: true,
                ..Default::default()
            },
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListQuery {
    pub parent: ObjectId,
    pub search: Option<String>,
    pub cursor: Option<String>,
    pub page_size: u16,
}
impl ListQuery {
    pub fn root(provider: ProviderId) -> Self {
        Self {
            parent: ObjectId::root(provider),
            search: None,
            cursor: None,
            page_size: 100,
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub cursor: Option<String>,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "revision", rename_all = "camelCase")]
pub enum WriteCondition {
    Create,
    MatchRevision(String),
    Replace,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteTarget {
    pub parent: ObjectId,
    pub name: String,
    pub mime_type: String,
    pub existing: Option<StorageItem>,
    pub condition: WriteCondition,
}
impl WriteTarget {
    pub fn validate(&self) -> Result<()> {
        validate_name(&self.name)?;
        validate_mime(&self.mime_type)?;
        if let Some(existing) = &self.existing {
            if existing.id.provider != self.parent.provider || existing.kind != ItemKind::File {
                return Err(Error::invalid("Invalid replacement target"));
            }
            if self.condition == WriteCondition::Create {
                return Err(Error::conflict("Replacing an existing object requires its revision or an explicit Replace condition"));
            }
        }
        if let WriteCondition::MatchRevision(revision) = &self.condition {
            if revision.is_empty()
                || revision.chars().any(char::is_control)
                || self.existing.is_none()
            {
                return Err(Error::invalid(
                    "A revision condition requires an existing file and nonempty revision",
                ));
            }
        }
        Ok(())
    }
}
pub fn validate_name(name: &str) -> Result<()> {
    if name.trim().is_empty()
        || name.chars().count() > 255
        || name == "."
        || name == ".."
        || name
            .chars()
            .any(|c| c.is_control() || c == '/' || c == '\\')
    {
        Err(Error::invalid(
            "File names cannot be empty or contain path separators or control characters",
        ))
    } else {
        Ok(())
    }
}
pub fn validate_mime(mime: &str) -> Result<()> {
    if mime.is_empty()
        || mime.len() > 255
        || !mime.contains('/')
        || mime.bytes().any(|b| b < 32 || b >= 127)
    {
        Err(Error::invalid("Invalid MIME type"))
    } else {
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ErrorKind {
    InvalidArgument,
    Unsupported,
    AuthenticationRequired,
    PermissionDenied,
    NotFound,
    Conflict,
    RateLimited,
    QuotaExceeded,
    Cancelled,
    Network,
    InvalidResponse,
    OffsetMismatch,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, thiserror::Error)]
#[error("{message}")]
#[serde(rename_all = "camelCase")]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
    pub status: Option<u16>,
    pub retry_after_seconds: Option<u64>,
    pub correct_offset: Option<u64>,
}
pub type Result<T> = std::result::Result<T, Error>;
impl Error {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            status: None,
            retry_after_seconds: None,
            correct_offset: None,
        }
    }
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::InvalidArgument, message)
    }
    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Conflict, message)
    }
    pub fn cancelled() -> Self {
        Self::new(ErrorKind::Cancelled, "Storage operation cancelled")
    }
}
impl From<serde_json::Error> for Error {
    fn from(_: serde_json::Error) -> Self {
        Self::new(ErrorKind::InvalidResponse, "Provider returned invalid JSON")
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferProgress {
    pub transferred: u64,
    pub total: u64,
}
#[derive(Default)]
struct CancellationState {
    cancelled: AtomicBool,
    next_registration: AtomicU64,
    wakers: Mutex<HashMap<u64, Waker>>,
}
struct CancellationRegistration<'a> {
    state: &'a CancellationState,
    id: u64,
}
impl Drop for CancellationRegistration<'_> {
    fn drop(&mut self) {
        self.state.wakers.lock().unwrap().remove(&self.id);
    }
}
/// Cooperative cancellation also races and drops an in-flight transport future.
#[derive(Clone, Default)]
pub struct CancellationToken(Arc<CancellationState>);
impl fmt::Debug for CancellationToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CancellationToken")
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}
impl CancellationToken {
    pub fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Release);
        let wakers = std::mem::take(&mut *self.0.wakers.lock().unwrap());
        for (_, waker) in wakers {
            waker.wake();
        }
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire)
    }
    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(Error::cancelled())
        } else {
            Ok(())
        }
    }
    pub async fn run<F: Future>(&self, future: F) -> Result<F::Output> {
        let registration = CancellationRegistration {
            state: &self.0,
            id: self.0.next_registration.fetch_add(1, Ordering::Relaxed),
        };
        let mut future = std::pin::pin!(future);
        std::future::poll_fn(|cx| {
            if self.is_cancelled() {
                return Poll::Ready(Err(Error::cancelled()));
            }
            match future.as_mut().poll(cx) {
                Poll::Ready(value) => Poll::Ready(Ok(value)),
                Poll::Pending => {
                    let mut wakers = self.0.wakers.lock().unwrap();
                    wakers.insert(registration.id, cx.waker().clone());
                    if self.is_cancelled() {
                        Poll::Ready(Err(Error::cancelled()))
                    } else {
                        Poll::Pending
                    }
                }
            }
        })
        .await
    }
}
pub type TransportFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + 'a>>;
