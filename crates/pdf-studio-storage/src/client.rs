use crate::http::check_transfer_size;
use crate::*;

/// A reusable asynchronous client. Supply OAuth tokens from your platform's public-client flow.
pub struct Client<T: HttpTransport> {
    pub planner: Planner,
    transport: T,
    token: AccessToken,
}
impl<T: HttpTransport> Client<T> {
    pub fn new(provider: ProviderId, transport: T, token: AccessToken) -> Result<Self> {
        Ok(Self {
            planner: Planner::new(provider)?,
            transport,
            token,
        })
    }
    pub fn set_access_token(&mut self, token: AccessToken) {
        self.token = token;
    }
    pub fn transport(&self) -> &T {
        &self.transport
    }
    pub async fn execute(
        &self,
        request: HttpRequest,
        cancel: &CancellationToken,
    ) -> Result<HttpResponse> {
        self.execute_with_progress(request, cancel, None).await
    }
    pub async fn execute_with_progress(
        &self,
        mut request: HttpRequest,
        cancel: &CancellationToken,
        progress: Option<&dyn Fn(TransferProgress)>,
    ) -> Result<HttpResponse> {
        cancel.check()?;
        self.planner.validate_request(&request)?;
        request
            .headers
            .retain(|key, _| !key.eq_ignore_ascii_case("Authorization"));
        if request.authenticated {
            request = request.header("Authorization", format!("Bearer {}", self.token.value()))?;
        }
        let future = match progress {
            Some(progress) => self.transport.send_with_progress(request, progress),
            None => self.transport.send(request),
        };
        let response = cancel.run(future).await??;
        check_transfer_size(response.body.len() as u64)?;
        Ok(response)
    }
    pub async fn metadata(&self, id: &ObjectId, cancel: &CancellationToken) -> Result<StorageItem> {
        if self.planner.provider == ProviderId::Dropbox && id.value == ROOT {
            self.planner.check_id(id)?;
            return Ok(StorageItem {
                id: id.clone(),
                name: "Dropbox".into(),
                kind: ItemKind::Folder,
                parent_id: None,
                mime_type: String::new(),
                size: 0,
                modified_time: None,
                revision: None,
                web_url: None,
                path: Some(String::new()),
            });
        }
        let plan = self.planner.metadata(id)?;
        self.execute_item(plan, cancel).await
    }
    pub async fn list(
        &self,
        query: &ListQuery,
        cancel: &CancellationToken,
    ) -> Result<Page<StorageItem>> {
        let mut query = query.clone();
        if self.planner.provider == ProviderId::Dropbox
            && query.search.as_ref().is_some_and(|s| !s.is_empty())
            && query.parent.value != ROOT
            && !query.parent.value.starts_with('/')
        {
            query.parent = self.resolved_parent(&query.parent, cancel).await?;
        }
        let plan = self.planner.list(&query)?;
        let response = self.execute(plan.request.clone(), cancel).await?;
        if let StorageResponse::Page(page) = self.planner.decode(&plan, response)? {
            Ok(page)
        } else {
            unreachable!()
        }
    }
    pub async fn read(
        &self,
        id: &ObjectId,
        cancel: &CancellationToken,
        progress: &dyn Fn(TransferProgress),
    ) -> Result<Vec<u8>> {
        let item = self.metadata(id, cancel).await?;
        if item.kind != ItemKind::File {
            return Err(Error::invalid("Folders have no file content"));
        }
        check_transfer_size(item.size)?;
        let request = if self.planner.provider == ProviderId::OneDrive {
            let response = self
                .execute(self.planner.download_metadata(id)?, cancel)
                .await?;
            response.ensure_success()?;
            let data = response.json()?;
            self.planner
                .download_url(
                    data["@microsoft.graph.downloadUrl"]
                        .as_str()
                        .ok_or_else(|| {
                            Error::new(
                                ErrorKind::InvalidResponse,
                                "OneDrive response has no download URL",
                            )
                        })?,
                )?
        } else {
            self.planner.content(&item)?.request
        };
        progress(TransferProgress {
            transferred: 0,
            total: item.size,
        });
        let response = self
            .execute_with_progress(request, cancel, Some(progress))
            .await?;
        response.ensure_success()?;
        progress(TransferProgress {
            transferred: response.body.len() as u64,
            total: response.body.len() as u64,
        });
        Ok(response.body)
    }
    pub async fn create_folder(
        &self,
        parent: &ObjectId,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<StorageItem> {
        let parent = self.resolved_parent(parent, cancel).await?;
        if self.planner.provider == ProviderId::GoogleDrive
            && !self.matching(&parent, name, cancel).await?.is_empty()
        {
            return Err(Error::conflict("A file or folder already has this name"));
        }
        self.execute_item(self.planner.create_folder(&parent, name)?, cancel)
            .await
    }
    pub async fn rename(
        &self,
        id: &ObjectId,
        name: &str,
        expected_revision: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<StorageItem> {
        let item = self.checked(id, expected_revision, cancel).await?;
        if self.planner.provider == ProviderId::GoogleDrive {
            let parent = item
                .parent_id
                .as_ref()
                .ok_or_else(|| Error::invalid("Missing parent metadata"))?;
            if self
                .matching(parent, name, cancel)
                .await?
                .iter()
                .any(|other| other.id != item.id)
            {
                return Err(Error::conflict("The destination name is occupied"));
            }
        }
        self.execute_item(self.planner.rename(&item, name, expected_revision)?, cancel)
            .await
    }
    pub async fn move_item(
        &self,
        id: &ObjectId,
        parent: &ObjectId,
        expected_revision: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<StorageItem> {
        let item = self.checked(id, expected_revision, cancel).await?;
        let parent = self.metadata(parent, cancel).await?;
        self.execute_item(
            self.planner.move_item(&item, &parent, expected_revision)?,
            cancel,
        )
        .await
    }
    pub async fn delete(
        &self,
        id: &ObjectId,
        expected_revision: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let item = self.checked(id, expected_revision, cancel).await?;
        let plan = self.planner.delete(&item, expected_revision)?;
        let response = self.execute(plan.request, cancel).await?;
        response.ensure_success()
    }
    pub async fn write(
        &self,
        mut target: WriteTarget,
        data: &[u8],
        cancel: &CancellationToken,
        progress: &dyn Fn(TransferProgress),
    ) -> Result<StorageItem> {
        target.validate()?;
        check_transfer_size(data.len() as u64)?;
        cancel.check()?;
        target.parent = self.resolved_parent(&target.parent, cancel).await?;
        if let Some(existing) = &target.existing {
            let expected = match &target.condition {
                WriteCondition::MatchRevision(value) => Some(value.as_str()),
                _ => None,
            };
            target.existing = Some(self.checked(&existing.id, expected, cancel).await?);
        } else if self.planner.provider == ProviderId::GoogleDrive {
            let matches = self.matching(&target.parent, &target.name, cancel).await?;
            if !matches.is_empty() {
                if target.condition == WriteCondition::Replace && matches.len() == 1 {
                    target.existing = matches.into_iter().next();
                } else {
                    return Err(Error::conflict("The destination name is occupied"));
                }
            }
        }
        progress(TransferProgress {
            transferred: 0,
            total: data.len() as u64,
        });
        if data.is_empty()
            || (self.planner.provider != ProviderId::OneDrive
                && data.len() <= self.planner.recommended_chunk_size())
        {
            let response = self
                .execute(self.planner.small_upload(&target, data)?, cancel)
                .await?;
            response.ensure_success()?;
            let item = self.planner.decode_item(&response.json()?)?;
            progress(TransferProgress {
                transferred: data.len() as u64,
                total: data.len() as u64,
            });
            return Ok(item);
        }
        let mut session = self.start_upload(target, data.len() as u64, cancel).await?;
        let mut stalled = 0;
        loop {
            cancel.check()?;
            let offset = session.next_offset as usize;
            if offset >= data.len() {
                return Err(Error::new(
                    ErrorKind::InvalidResponse,
                    "Provider did not confirm upload completion",
                ));
            }
            let end = (offset + self.planner.recommended_chunk_size()).min(data.len());
            let response = self
                .execute(
                    self.planner.upload_chunk(&session, &data[offset..end])?,
                    cancel,
                )
                .await?;
            match self.planner.apply_upload_response(
                &mut session,
                (end - offset) as u64,
                &response,
            )? {
                UploadStatus::Complete(item) => {
                    progress(TransferProgress {
                        transferred: session.total_bytes,
                        total: session.total_bytes,
                    });
                    return Ok(item);
                }
                UploadStatus::Pending { next_offset } => {
                    if next_offset <= offset as u64 {
                        stalled += 1;
                        if stalled > 3 {
                            return Err(Error::new(
                                ErrorKind::InvalidResponse,
                                "Upload made no progress",
                            ));
                        }
                    } else {
                        stalled = 0;
                    }
                    progress(TransferProgress {
                        transferred: next_offset,
                        total: session.total_bytes,
                    });
                }
            }
        }
    }
    pub async fn start_upload(
        &self,
        target: WriteTarget,
        total: u64,
        cancel: &CancellationToken,
    ) -> Result<UploadSession> {
        let response = self
            .execute(self.planner.start_upload(&target, total)?, cancel)
            .await?;
        self.planner.upload_session(target, total, &response)
    }
    pub async fn upload_chunk(
        &self,
        session: &mut UploadSession,
        data: &[u8],
        cancel: &CancellationToken,
    ) -> Result<UploadStatus> {
        let response = self
            .execute(self.planner.upload_chunk(session, data)?, cancel)
            .await?;
        self.planner
            .apply_upload_response(session, data.len() as u64, &response)
    }
    pub async fn upload_status(
        &self,
        session: &mut UploadSession,
        cancel: &CancellationToken,
    ) -> Result<UploadStatus> {
        let response = self
            .execute(self.planner.upload_status_request(session)?, cancel)
            .await?;
        if self.planner.provider == ProviderId::OneDrive && response.status == 200 {
            response.ensure_success()?;
            let value = response.json()?;
            if value.get("nextExpectedRanges").is_some() {
                let mut pending = response;
                pending.status = 202;
                return self.planner.apply_upload_response(session, 0, &pending);
            }
        }
        self.planner.apply_upload_response(session, 0, &response)
    }
    pub async fn cancel_upload(
        &self,
        session: &UploadSession,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let response = self
            .execute(self.planner.cancel_upload_request(session)?, cancel)
            .await?;
        response.ensure_success()
    }
    async fn execute_item(
        &self,
        plan: RequestPlan,
        cancel: &CancellationToken,
    ) -> Result<StorageItem> {
        let response = self.execute(plan.request.clone(), cancel).await?;
        if let StorageResponse::Item(item) = self.planner.decode(&plan, response)? {
            Ok(item)
        } else {
            unreachable!()
        }
    }
    async fn checked(
        &self,
        id: &ObjectId,
        expected: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<StorageItem> {
        let item = self.metadata(id, cancel).await?;
        if let Some(expected) = expected {
            if item.revision.as_deref() != Some(expected) {
                return Err(Error::conflict("The file revision changed"));
            }
        }
        Ok(item)
    }
    async fn resolved_parent(&self, id: &ObjectId, cancel: &CancellationToken) -> Result<ObjectId> {
        self.planner.check_id(id)?;
        if self.planner.provider == ProviderId::Dropbox
            && id.value != ROOT
            && !id.value.starts_with('/')
        {
            let parent = self.metadata(id, cancel).await?;
            if parent.kind != ItemKind::Folder {
                return Err(Error::invalid("Destination must be a folder"));
            }
            ObjectId::new(
                self.planner.provider,
                parent
                    .path
                    .ok_or_else(|| Error::invalid("Dropbox folder path is missing"))?,
            )
        } else {
            Ok(id.clone())
        }
    }
    async fn matching(
        &self,
        parent: &ObjectId,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<Vec<StorageItem>> {
        validate_name(name)?;
        let mut query = ListQuery {
            parent: parent.clone(),
            search: Some(name.into()),
            cursor: None,
            page_size: 100,
        };
        let mut found = Vec::new();
        for _ in 0..1000 {
            let page = self.list(&query, cancel).await?;
            found.extend(page.items.into_iter().filter(|item| item.name == name));
            let Some(cursor) = page.cursor else {
                return Ok(found);
            };
            if query.cursor.as_ref() == Some(&cursor) {
                return Err(Error::new(
                    ErrorKind::InvalidResponse,
                    "Provider repeated a listing cursor",
                ));
            }
            query.cursor = Some(cursor);
        }
        Err(Error::new(
            ErrorKind::InvalidResponse,
            "Listing exceeded the paging safety limit",
        ))
    }
}
