use crate::http::{ascii_json, encode, secure_url};
use crate::{
    validate_name, Error, ErrorKind, HttpRequest, HttpResponse, ItemKind, ListQuery, Method,
    ObjectId, Page, ProviderId, Result, StorageItem, WriteCondition, WriteTarget, ROOT,
};
use serde_json::{json, Value};
use url::Url;
const GOOGLE: &str = "https://www.googleapis.com/drive/v3";
const GRAPH: &str = "https://graph.microsoft.com/v1.0";
const DROPBOX: &str = "https://api.dropboxapi.com/2";
pub(crate) const DRIVE_FIELDS: &str =
    "id,name,mimeType,size,modifiedTime,version,parents,webViewLink";
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResponseKind {
    Item,
    Page,
    Binary,
    Empty,
}
#[derive(Clone, Debug)]
pub struct RequestPlan {
    pub request: HttpRequest,
    pub response: ResponseKind,
}
#[derive(Clone, Debug)]
pub enum StorageResponse {
    Item(StorageItem),
    Page(Page<StorageItem>),
    Binary(Vec<u8>),
    Empty,
}
#[derive(Clone, Copy, Debug)]
pub struct Planner {
    pub(crate) provider: ProviderId,
}
impl Planner {
    pub fn provider(&self) -> ProviderId {
        self.provider
    }
    pub fn new(provider: ProviderId) -> Result<Self> {
        if !matches!(
            provider,
            ProviderId::GoogleDrive | ProviderId::Dropbox | ProviderId::OneDrive
        ) {
            return Err(Error::new(ErrorKind::Unsupported,"This location requires the platform Files or workspace adapter; it has no cloud REST endpoint"));
        }
        Ok(Self { provider })
    }
    pub(crate) fn check_id(&self, id: &ObjectId) -> Result<()> {
        if id.provider != self.provider {
            return Err(Error::invalid("Object belongs to a different provider"));
        }
        ObjectId::new(id.provider, id.value.clone()).map(|_| ())
    }
    pub fn metadata(&self, id: &ObjectId) -> Result<RequestPlan> {
        self.check_id(id)?;
        let request = match self.provider {
            ProviderId::GoogleDrive => HttpRequest::new(
                Method::Get,
                format!(
                    "{GOOGLE}/files/{}?fields={}",
                    encode(&id.value),
                    encode(DRIVE_FIELDS)
                ),
            ),
            ProviderId::Dropbox => self.rpc("files/get_metadata", json!({"path":id.value}))?,
            ProviderId::OneDrive => {
                HttpRequest::new(Method::Get, format!("{GRAPH}{}", graph_item(id)))
            }
            _ => unreachable!(),
        };
        Ok(RequestPlan {
            request,
            response: ResponseKind::Item,
        })
    }
    pub fn list(&self, query: &ListQuery) -> Result<RequestPlan> {
        self.check_id(&query.parent)?;
        if query.page_size == 0 || query.page_size > 1000 {
            return Err(Error::invalid("Page size must be 1..1000"));
        }
        let search = query.search.as_deref().unwrap_or("");
        if search.len() > 4000 {
            return Err(Error::invalid("Search query too long"));
        }
        let request = match self.provider {
            ProviderId::GoogleDrive => {
                let mut url = Url::parse(&format!("{GOOGLE}/files")).unwrap();
                let mut q = format!(
                    "trashed = false and '{}' in parents",
                    drive_quote(&query.parent.value)
                );
                if !search.is_empty() {
                    q.push_str(&format!(" and name contains '{}'", drive_quote(search)));
                }
                url.query_pairs_mut()
                    .append_pair("q", &q)
                    .append_pair("pageSize", &query.page_size.to_string())
                    .append_pair("fields", &format!("nextPageToken,files({DRIVE_FIELDS})"))
                    .append_pair("orderBy", "folder,name")
                    .append_pair("spaces", "drive");
                if let Some(cursor) = &query.cursor {
                    url.query_pairs_mut().append_pair("pageToken", cursor);
                }
                HttpRequest::new(Method::Get, url.to_string())
            }
            ProviderId::Dropbox => {
                let path = if query.parent.value == ROOT {
                    ""
                } else {
                    &query.parent.value
                };
                if search.is_empty() {
                    if let Some(cursor) = &query.cursor {
                        self.rpc("files/list_folder/continue", json!({"cursor":cursor}))?
                    } else {
                        self.rpc(
                            "files/list_folder",
                            json!({"path":path,"limit":query.page_size,"include_deleted":false}),
                        )?
                    }
                } else if let Some(cursor) = &query.cursor {
                    self.rpc("files/search/continue_v2", json!({"cursor":cursor}))?
                } else {
                    self.rpc("files/search_v2",json!({"query":search,"options":{"path":path,"max_results":query.page_size.min(100),"filename_only":true}}))?
                }
            }
            ProviderId::OneDrive => {
                let url = if let Some(cursor) = &query.cursor {
                    secure_url(cursor, &["graph.microsoft.com"])?;
                    if !cursor.starts_with(&format!("{GRAPH}/")) {
                        return Err(Error::invalid("Invalid Microsoft Graph paging URL"));
                    }
                    cursor.clone()
                } else {
                    format!(
                        "{GRAPH}{}{}?$top={}",
                        graph_item(&query.parent),
                        if search.is_empty() {
                            "/children".into()
                        } else {
                            format!("/search(q='{}')", encode(&search.replace('\'', "''")))
                        },
                        query.page_size
                    )
                };
                HttpRequest::new(Method::Get, url)
            }
            _ => unreachable!(),
        };
        Ok(RequestPlan {
            request,
            response: ResponseKind::Page,
        })
    }
    pub fn content(&self, item: &StorageItem) -> Result<RequestPlan> {
        self.check_id(&item.id)?;
        if item.kind != ItemKind::File {
            return Err(Error::invalid("Folders have no file content"));
        }
        let request = match self.provider {
            ProviderId::GoogleDrive => HttpRequest::new(
                Method::Get,
                if item.mime_type.starts_with("application/vnd.google-apps.") {
                    format!(
                        "{GOOGLE}/files/{}/export?mimeType=application%2Fpdf",
                        encode(&item.id.value)
                    )
                } else {
                    format!("{GOOGLE}/files/{}?alt=media", encode(&item.id.value))
                },
            ),
            ProviderId::Dropbox => HttpRequest::new(
                Method::Post,
                "https://content.dropboxapi.com/2/files/download",
            )
            .header(
                "Dropbox-API-Arg",
                ascii_json(&json!({"path":item.id.value}))?,
            )?,
            ProviderId::OneDrive => {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    "Get OneDrive download metadata, then use the preauthenticated content URL",
                ))
            }
            _ => unreachable!(),
        };
        Ok(RequestPlan {
            request,
            response: ResponseKind::Binary,
        })
    }
    pub fn download_metadata(&self, id: &ObjectId) -> Result<HttpRequest> {
        self.check_id(id)?;
        if self.provider != ProviderId::OneDrive {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "Only OneDrive uses this download metadata request",
            ));
        }
        Ok(HttpRequest::new(
            Method::Get,
            format!(
                "{GRAPH}{}?$select=id,name,file,size,@microsoft.graph.downloadUrl",
                graph_item(id)
            ),
        ))
    }
    pub fn download_url(&self, value: &str) -> Result<HttpRequest> {
        if self.provider != ProviderId::OneDrive {
            return Err(Error::invalid("Unexpected signed download URL"));
        }
        secure_url(
            value,
            &[
                ".1drv.com",
                ".1drv.ms",
                ".sharepoint.com",
                ".sharepoint-df.com",
            ],
        )?;
        let mut request = HttpRequest::new(Method::Get, value);
        request.authenticated = false;
        Ok(request)
    }
    pub fn create_folder(&self, parent: &ObjectId, name: &str) -> Result<RequestPlan> {
        self.check_id(parent)?;
        validate_name(name)?;
        let request = match self.provider {
            ProviderId::GoogleDrive => HttpRequest::new(
                Method::Post,
                format!("{GOOGLE}/files?fields={}", encode(DRIVE_FIELDS)),
            )
            .json(json!({
                "name": name,
                "mimeType": "application/vnd.google-apps.folder",
                "parents": [parent.value]
            }))?,
            ProviderId::Dropbox => self.rpc(
                "files/create_folder_v2",
                json!({
                    "path": dropbox_child_path(parent, name)?,
                    "autorename": false
                }),
            )?,
            ProviderId::OneDrive => HttpRequest::new(
                Method::Post,
                format!("{GRAPH}{}/children", graph_item(parent)),
            )
            .json(json!({
                "name": name,
                "folder": {},
                "@microsoft.graph.conflictBehavior": "fail"
            }))?,
            _ => unreachable!(),
        };
        Ok(RequestPlan {
            request,
            response: ResponseKind::Item,
        })
    }
    pub fn rename(
        &self,
        item: &StorageItem,
        name: &str,
        revision: Option<&str>,
    ) -> Result<RequestPlan> {
        self.check_id(&item.id)?;
        validate_name(name)?;
        let request = match self.provider {
            ProviderId::GoogleDrive => self.google_update(item, json!({"name":name}), "")?,
            ProviderId::Dropbox => {
                let path = item
                    .path
                    .as_deref()
                    .ok_or_else(|| Error::invalid("Dropbox metadata must include a path"))?;
                let parent = path
                    .rsplit_once('/')
                    .map(|(parent, _)| parent)
                    .unwrap_or("");
                self.rpc("files/move_v2",json!({"from_path":item.id.value,"to_path":format!("{parent}/{name}"),"autorename":false,"allow_shared_folder":false}))?
            }
            ProviderId::OneDrive => self.graph_update(&item.id, json!({"name":name}), revision)?,
            _ => unreachable!(),
        };
        Ok(RequestPlan {
            request,
            response: ResponseKind::Item,
        })
    }
    pub fn move_item(
        &self,
        item: &StorageItem,
        parent: &StorageItem,
        revision: Option<&str>,
    ) -> Result<RequestPlan> {
        self.check_id(&item.id)?;
        self.check_id(&parent.id)?;
        if parent.kind != ItemKind::Folder {
            return Err(Error::invalid("The destination must be a folder"));
        }
        let request = match self.provider {
            ProviderId::GoogleDrive => {
                let previous = item
                    .parent_id
                    .as_ref()
                    .ok_or_else(|| Error::invalid("Missing original parent metadata"))?;
                self.google_update(
                    item,
                    json!({}),
                    &format!(
                        "&addParents={}&removeParents={}",
                        encode(&parent.id.value),
                        encode(&previous.value)
                    ),
                )?
            }
            ProviderId::Dropbox => {
                let path = parent
                    .path
                    .as_deref()
                    .ok_or_else(|| Error::invalid("Dropbox destination path is missing"))?;
                self.rpc(
                    "files/move_v2",
                    json!({
                        "from_path": item.id.value,
                        "to_path": format!("{path}/{}", item.name),
                        "autorename": false,
                        "allow_shared_folder": false
                    }),
                )?
            }
            ProviderId::OneDrive => self.graph_update(
                &item.id,
                json!({"parentReference": {"id": parent.id.value}}),
                revision,
            )?,
            _ => unreachable!(),
        };
        Ok(RequestPlan {
            request,
            response: ResponseKind::Item,
        })
    }
    pub fn delete(&self, item: &StorageItem, revision: Option<&str>) -> Result<RequestPlan> {
        self.check_id(&item.id)?;
        let request = match self.provider {
            ProviderId::GoogleDrive => self.google_update(item, json!({"trashed":true}), "")?,
            ProviderId::Dropbox => {
                let mut json = json!({"path":item.id.value});
                if let Some(revision) = revision {
                    json["parent_rev"] = json!(revision);
                }
                self.rpc("files/delete_v2", json)?
            }
            ProviderId::OneDrive => {
                let request =
                    HttpRequest::new(Method::Delete, format!("{GRAPH}{}", graph_item(&item.id)));
                if let Some(revision) = revision {
                    request.header("If-Match", revision)?
                } else {
                    request
                }
            }
            _ => unreachable!(),
        };
        Ok(RequestPlan {
            request,
            response: ResponseKind::Empty,
        })
    }
    fn rpc(&self, route: &str, json: Value) -> Result<HttpRequest> {
        HttpRequest::new(Method::Post, format!("{DROPBOX}/{route}")).json(json)
    }
    fn google_update(&self, item: &StorageItem, json: Value, query: &str) -> Result<HttpRequest> {
        HttpRequest::new(
            Method::Patch,
            format!(
                "{GOOGLE}/files/{}?fields={}{query}",
                encode(&item.id.value),
                encode(DRIVE_FIELDS)
            ),
        )
        .json(json)
    }
    fn graph_update(
        &self,
        id: &ObjectId,
        json: Value,
        revision: Option<&str>,
    ) -> Result<HttpRequest> {
        let request =
            HttpRequest::new(Method::Patch, format!("{GRAPH}{}", graph_item(id))).json(json)?;
        if let Some(revision) = revision {
            request.header("If-Match", revision)
        } else {
            Ok(request)
        }
    }
    pub fn decode(&self, plan: &RequestPlan, response: HttpResponse) -> Result<StorageResponse> {
        response.ensure_success()?;
        match plan.response {
            ResponseKind::Empty => Ok(StorageResponse::Empty),
            ResponseKind::Binary => Ok(StorageResponse::Binary(response.body)),
            ResponseKind::Item => Ok(StorageResponse::Item(self.decode_item(&response.json()?)?)),
            ResponseKind::Page => Ok(StorageResponse::Page(self.decode_page(&response.json()?)?)),
        }
    }
    pub fn decode_item(&self, value: &Value) -> Result<StorageItem> {
        let value = if self.provider == ProviderId::Dropbox {
            value.get("metadata").unwrap_or(value)
        } else {
            value
        };
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
        let id = text("id").ok_or_else(|| {
            Error::new(
                ErrorKind::InvalidResponse,
                "Provider file metadata has no ID",
            )
        })?;
        let name = text("name").ok_or_else(|| {
            Error::new(
                ErrorKind::InvalidResponse,
                "Provider file metadata has no name",
            )
        })?;
        let (folder, mime, parent, modified, revision, web_url, path) = match self.provider {
            ProviderId::GoogleDrive => (
                text("mimeType").as_deref() == Some("application/vnd.google-apps.folder"),
                text("mimeType").unwrap_or_default(),
                value["parents"]
                    .get(0)
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                text("modifiedTime"),
                text("version").or_else(|| value["version"].as_u64().map(|n| n.to_string())),
                text("webViewLink"),
                None,
            ),
            ProviderId::Dropbox => {
                let path = text("path_display").or_else(|| text("path_lower"));
                let parent = path
                    .as_deref()
                    .and_then(|p| p.rsplit_once('/'))
                    .map(|(p, _)| {
                        if p.is_empty() {
                            ROOT.to_owned()
                        } else {
                            p.to_owned()
                        }
                    });
                (
                    text(".tag").as_deref() == Some("folder"),
                    String::new(),
                    parent,
                    text("server_modified"),
                    text("rev"),
                    None,
                    path,
                )
            }
            ProviderId::OneDrive => (
                value.get("folder").is_some(),
                value["file"]["mimeType"].as_str().unwrap_or("").into(),
                value["parentReference"]["id"].as_str().map(str::to_owned),
                text("lastModifiedDateTime"),
                text("eTag"),
                text("webUrl"),
                None,
            ),
            _ => unreachable!(),
        };
        let size = value["size"]
            .as_u64()
            .or_else(|| value["size"].as_str().and_then(|v| v.parse().ok()))
            .unwrap_or(0);
        Ok(StorageItem {
            id: ObjectId::new(self.provider, id)?,
            name,
            kind: if folder {
                ItemKind::Folder
            } else {
                ItemKind::File
            },
            parent_id: parent
                .map(|value| ObjectId::new(self.provider, value))
                .transpose()?,
            mime_type: mime,
            size,
            modified_time: modified,
            revision,
            web_url,
            path,
        })
    }
    pub fn decode_page(&self, value: &Value) -> Result<Page<StorageItem>> {
        let (values, cursor) = match self.provider {
            ProviderId::GoogleDrive => (value["files"].as_array(), value["nextPageToken"].as_str()),
            ProviderId::OneDrive => (value["value"].as_array(), value["@odata.nextLink"].as_str()),
            ProviderId::Dropbox => (
                value
                    .get("entries")
                    .or_else(|| value.get("matches"))
                    .and_then(Value::as_array),
                if value["has_more"].as_bool().unwrap_or(false) {
                    value["cursor"].as_str()
                } else {
                    None
                },
            ),
            _ => unreachable!(),
        };
        let values = values.ok_or_else(|| {
            Error::new(
                ErrorKind::InvalidResponse,
                "Provider listing has no item array",
            )
        })?;
        let mut items = Vec::with_capacity(values.len());
        for item in values {
            if item[".tag"].as_str() == Some("deleted") {
                continue;
            }
            let item = item.pointer("/metadata/metadata").unwrap_or(item);
            items.push(self.decode_item(item)?);
        }
        Ok(Page {
            items,
            cursor: cursor.map(str::to_owned),
        })
    }
    pub(crate) fn validate_request(&self, request: &HttpRequest) -> Result<()> {
        let hosts: &[&str] = if request.authenticated {
            match self.provider {
                ProviderId::GoogleDrive => &["www.googleapis.com"],
                ProviderId::Dropbox => &["api.dropboxapi.com", "content.dropboxapi.com"],
                ProviderId::OneDrive => &["graph.microsoft.com"],
                _ => {
                    return Err(Error::invalid(
                        "Provider has no authenticated HTTP endpoint",
                    ))
                }
            }
        } else {
            if self.provider != ProviderId::OneDrive {
                return Err(Error::invalid("Unexpected preauthenticated request"));
            }
            &[
                ".1drv.com",
                ".1drv.ms",
                ".sharepoint.com",
                ".sharepoint-df.com",
            ]
        };
        secure_url(&request.url, hosts)?;
        Ok(())
    }
}
pub(crate) fn graph_item(id: &ObjectId) -> String {
    if id.value == ROOT {
        "/me/drive/root".into()
    } else {
        format!("/me/drive/items/{}", encode(&id.value))
    }
}
pub(crate) fn drive_quote(value: &str) -> String {
    value.replace('\\', "\\\\").replace('\'', "\\'")
}
pub(crate) fn dropbox_child_path(parent: &ObjectId, name: &str) -> Result<String> {
    if parent.value == ROOT {
        Ok(format!("/{name}"))
    } else if parent.value.starts_with('/') || parent.value.is_empty() {
        Ok(format!("{}/{name}", parent.value))
    } else {
        Err(Error::invalid(
            "Resolve the Dropbox parent ID to its path before planning a write",
        ))
    }
}
pub(crate) fn dropbox_commit(target: &WriteTarget) -> Result<Value> {
    let path = if let Some(existing) = &target.existing {
        existing
            .path
            .clone()
            .ok_or_else(|| Error::invalid("Dropbox target metadata lacks its path"))?
    } else {
        dropbox_child_path(&target.parent, &target.name)?
    };
    let mode = match &target.condition {
        WriteCondition::Create => json!({".tag":"add"}),
        WriteCondition::Replace => json!({".tag":"overwrite"}),
        WriteCondition::MatchRevision(revision) => json!({".tag":"update","update":revision}),
    };
    Ok(json!({"path":path,"mode":mode,"autorename":false,"strict_conflict":true,"mute":false}))
}
