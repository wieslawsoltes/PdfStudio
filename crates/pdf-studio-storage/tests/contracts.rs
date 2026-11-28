use pdf_studio_storage::*;
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, VecDeque},
    future::Future,
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

fn response(status: u16, body: Value) -> HttpResponse {
    HttpResponse {
        status,
        headers: BTreeMap::new(),
        body: serde_json::to_vec(&body).unwrap(),
    }
}
fn drive_file(version: &str) -> Value {
    json!({"id":"g1","name":"résumé.pdf","mimeType":"application/pdf","size":"3","version":version,"parents":["root"]})
}
fn graph_file() -> Value {
    json!({"id":"m1","name":"résumé.pdf","file":{"mimeType":"application/pdf"},"size":3,"eTag":"\"v4\"","parentReference":{"id":"root"}})
}
fn dropbox_file() -> Value {
    json!({".tag":"file","id":"id:file","name":"Łódź 📄.pdf","path_display":"/Łódź 📄.pdf","rev":"revision-4","size":3})
}
fn target(provider: ProviderId) -> WriteTarget {
    WriteTarget {
        parent: ObjectId::root(provider),
        name: "résumé.pdf".into(),
        mime_type: "application/pdf".into(),
        existing: None,
        condition: WriteCondition::Create,
    }
}
fn ready<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("Deterministic transport unexpectedly blocked"),
    }
}
struct MockTransport {
    replies: RefCell<VecDeque<HttpResponse>>,
    requests: RefCell<Vec<HttpRequest>>,
}
impl MockTransport {
    fn new(replies: Vec<HttpResponse>) -> Self {
        Self {
            replies: RefCell::new(replies.into()),
            requests: RefCell::new(Vec::new()),
        }
    }
}
impl HttpTransport for MockTransport {
    fn send(&self, request: HttpRequest) -> TransportFuture<'_, HttpResponse> {
        self.requests.borrow_mut().push(request);
        Box::pin(async {
            Ok(self
                .replies
                .borrow_mut()
                .pop_front()
                .expect("Unexpected HTTP request"))
        })
    }
}
fn client(provider: ProviderId, replies: Vec<HttpResponse>) -> Client<MockTransport> {
    Client::new(
        provider,
        MockTransport::new(replies),
        AccessToken::new("private-test-token").unwrap(),
    )
    .unwrap()
}

#[test]
fn identities_and_capabilities_match_browser_boundary() {
    assert_eq!(
        serde_json::to_value(ProviderId::OneDrive).unwrap(),
        "onedrive"
    );
    assert_eq!(
        serde_json::to_value(ProviderId::IcloudFiles).unwrap(),
        "icloud"
    );
    let capabilities = serde_json::to_value(ProviderId::Dropbox.capabilities()).unwrap();
    assert_eq!(capabilities["move"], true);
    assert!(!ProviderId::GoogleDrive.capabilities().conditional_write);
    assert!(!ProviderId::IcloudFiles.capabilities().list);
    assert_eq!(
        Planner::new(ProviderId::IcloudFiles).unwrap_err().kind,
        ErrorKind::Unsupported
    );
    let planner = Planner::new(ProviderId::GoogleDrive).unwrap();
    assert!(planner
        .metadata(&ObjectId::root(ProviderId::Dropbox))
        .is_err());
    for invalid in ["", "..", "a/b", "a\\b", "header\r\ninjection"] {
        assert!(validate_name(invalid).is_err());
    }
    assert!(validate_mime("application/pdf\r\nX-Test: injected").is_err());
}

#[test]
fn drive_listing_escapes_literals_and_retains_paging_and_revision() {
    let planner = Planner::new(ProviderId::GoogleDrive).unwrap();
    let mut query = ListQuery::root(ProviderId::GoogleDrive);
    query.parent.value = "folder'one".into();
    query.search = Some("O'Brien\\".into());
    query.cursor = Some("page+2".into());
    let plan = planner.list(&query).unwrap();
    let url = url::Url::parse(&plan.request.url).unwrap();
    let params: BTreeMap<_, _> = url.query_pairs().into_owned().collect();
    assert!(params["q"].contains("'folder\\'one' in parents"));
    assert!(params["q"].contains("O\\'Brien\\\\"));
    assert_eq!(params["pageToken"], "page+2");
    let StorageResponse::Page(page) = planner
        .decode(
            &plan,
            response(
                200,
                json!({"files":[drive_file("4")],"nextPageToken":"next"}),
            ),
        )
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(page.cursor.as_deref(), Some("next"));
    assert_eq!(page.items[0].size, 3);
    assert_eq!(page.items[0].revision.as_deref(), Some("4"));
}

#[test]
fn stale_drive_write_is_rejected_before_any_upload() {
    let planner = Planner::new(ProviderId::GoogleDrive).unwrap();
    let mut destination = target(ProviderId::GoogleDrive);
    destination.existing = Some(planner.decode_item(&drive_file("3")).unwrap());
    destination.condition = WriteCondition::MatchRevision("3".into());
    let client = client(
        ProviderId::GoogleDrive,
        vec![response(200, drive_file("4"))],
    );
    let error = ready(client.write(destination, b"pdf", &CancellationToken::default(), &|_| {}))
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Conflict);
    assert_eq!(client.transport().requests.borrow().len(), 1);
    assert_eq!(client.transport().requests.borrow()[0].method, Method::Get);
}

#[test]
fn new_drive_write_refuses_name_collision_without_overwrite() {
    let client = client(
        ProviderId::GoogleDrive,
        vec![response(200, json!({"files":[drive_file("4")]}))],
    );
    let error = ready(client.write(
        target(ProviderId::GoogleDrive),
        b"pdf",
        &CancellationToken::default(),
        &|_| {},
    ))
    .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Conflict);
    assert_eq!(client.transport().requests.borrow().len(), 1);
}

#[test]
fn dropbox_conditional_write_preserves_unicode_in_ascii_header() {
    let planner = Planner::new(ProviderId::Dropbox).unwrap();
    let mut destination = target(ProviderId::Dropbox);
    destination.existing = Some(planner.decode_item(&dropbox_file()).unwrap());
    destination.condition = WriteCondition::MatchRevision("revision-4".into());
    let client = client(
        ProviderId::Dropbox,
        vec![response(200, dropbox_file()), response(200, dropbox_file())],
    );
    ready(client.write(destination, b"pdf", &CancellationToken::default(), &|_| {})).unwrap();
    let requests = client.transport().requests.borrow();
    assert_eq!(
        requests[1].url,
        "https://content.dropboxapi.com/2/files/upload"
    );
    let header = &requests[1].headers["Dropbox-API-Arg"];
    assert!(header.is_ascii());
    let arg: Value = serde_json::from_str(header).unwrap();
    assert_eq!(arg["path"], "/Łódź 📄.pdf");
    assert_eq!(arg["mode"], json!({".tag":"update","update":"revision-4"}));
    assert_eq!(arg["strict_conflict"], true);
    assert_eq!(requests[1].body, b"pdf");
}

#[test]
fn drive_resumable_upload_uses_acknowledged_offsets_and_valid_alignment() {
    let planner = Planner::new(ProviderId::GoogleDrive).unwrap();
    let size = 512 * 1024 + 3;
    let destination = target(ProviderId::GoogleDrive);
    let start = planner.start_upload(&destination, size).unwrap();
    assert!(start.url.contains("uploadType=resumable"));
    let mut response = response(200, json!({}));
    response.headers.insert(
        "Location".into(),
        "https://www.googleapis.com/upload/drive/v3/files?upload_id=private-session".into(),
    );
    let mut session = planner
        .upload_session(destination, size, &response)
        .unwrap();
    assert!(planner.upload_chunk(&session, &[1; 10]).is_err());
    let request = planner
        .upload_chunk(&session, &vec![1; 256 * 1024])
        .unwrap();
    assert_eq!(
        request.headers["Content-Range"],
        format!("bytes 0-262143/{size}")
    );
    let partial = HttpResponse {
        status: 308,
        headers: BTreeMap::from([("Range".into(), "bytes=0-262143".into())]),
        body: Vec::new(),
    };
    assert_eq!(
        planner
            .apply_upload_response(&mut session, 256 * 1024, &partial)
            .unwrap(),
        UploadStatus::Pending {
            next_offset: 256 * 1024
        }
    );
    assert_eq!(
        planner.upload_status_request(&session).unwrap().headers["Content-Range"],
        format!("bytes */{size}")
    );
    assert!(!format!("{session:?}").contains("private-session"));
    let invalid = HttpResponse {
        status: 308,
        headers: BTreeMap::from([("Range".into(), "bytes=0-99999999".into())]),
        body: Vec::new(),
    };
    assert_eq!(
        planner
            .apply_upload_response(&mut session, 1, &invalid)
            .unwrap_err()
            .kind,
        ErrorKind::InvalidResponse
    );
}

#[test]
fn dropbox_resumable_upload_recovers_offset_and_keeps_revision_until_commit() {
    let planner = Planner::new(ProviderId::Dropbox).unwrap();
    let mut destination = target(ProviderId::Dropbox);
    destination.existing = Some(planner.decode_item(&dropbox_file()).unwrap());
    destination.condition = WriteCondition::MatchRevision("revision-4".into());
    let mut session = planner
        .upload_session(
            destination,
            9,
            &response(200, json!({"session_id":"private-session"})),
        )
        .unwrap();
    let pending = response(
        409,
        json!({"error_summary":"incorrect_offset/..", "error":{".tag":"incorrect_offset","correct_offset":6}}),
    );
    assert_eq!(
        planner
            .apply_upload_response(&mut session, 6, &pending)
            .unwrap(),
        UploadStatus::Pending { next_offset: 6 }
    );
    let finish = planner.upload_chunk(&session, b"end").unwrap();
    assert!(finish.url.ends_with("/upload_session/finish"));
    let arg: Value = serde_json::from_str(&finish.headers["Dropbox-API-Arg"]).unwrap();
    assert_eq!(arg["cursor"]["offset"], 6);
    assert_eq!(arg["commit"]["mode"]["update"], "revision-4");
}

#[test]
fn graph_uses_conditional_session_and_no_bearer_on_signed_upload() {
    let planner = Planner::new(ProviderId::OneDrive).unwrap();
    let mut destination = target(ProviderId::OneDrive);
    destination.existing = Some(planner.decode_item(&graph_file()).unwrap());
    destination.condition = WriteCondition::MatchRevision("\"v4\"".into());
    let client = client(
        ProviderId::OneDrive,
        vec![
            response(200, graph_file()),
            response(
                200,
                json!({"uploadUrl":"https://test.up.1drv.com/upload/private-session"}),
            ),
            response(201, graph_file()),
        ],
    );
    ready(client.write(destination, b"pdf", &CancellationToken::default(), &|_| {})).unwrap();
    let requests = client.transport().requests.borrow();
    assert_eq!(requests[1].headers["If-Match"], "\"v4\"");
    assert_eq!(
        requests[1].headers["Authorization"],
        "Bearer private-test-token"
    );
    assert!(!requests[2].headers.contains_key("Authorization"));
    assert_eq!(requests[2].headers["Content-Range"], "bytes 0-2/3");
}

#[test]
fn graph_download_cannot_forward_tokens_or_follow_hostile_paging() {
    let provider = ProviderId::OneDrive;
    let client = client(
        provider,
        vec![
            response(200, graph_file()),
            response(
                200,
                json!({"@microsoft.graph.downloadUrl":"https://tenant.sharepoint.com/download?private-signature=123"}),
            ),
            HttpResponse {
                status: 200,
                headers: BTreeMap::new(),
                body: b"pdf".to_vec(),
            },
        ],
    );
    let values = RefCell::new(Vec::new());
    let bytes = ready(client.read(
        &ObjectId::new(provider, "m1").unwrap(),
        &CancellationToken::default(),
        &|p| values.borrow_mut().push(p.transferred),
    ))
    .unwrap();
    assert_eq!(bytes, b"pdf");
    assert_eq!(values.borrow().first(), Some(&0));
    assert_eq!(values.borrow().last(), Some(&3));
    assert!(!client.transport().requests.borrow()[2]
        .headers
        .contains_key("Authorization"));
    for hostile in [
        "https://graph.microsoft.com.evil.example/v1.0/files",
        "https://graph.microsoft.com@evil.example/v1.0/files",
        "http://graph.microsoft.com/v1.0/files",
    ] {
        let mut query = ListQuery::root(provider);
        query.cursor = Some(hostile.into());
        assert!(client.planner.list(&query).is_err());
    }
    let error = ready(client.execute(
        HttpRequest::new(Method::Get, "https://evil.example/collect"),
        &CancellationToken::default(),
    ))
    .unwrap_err();
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
    assert_eq!(client.transport().requests.borrow().len(), 3);
}

#[test]
fn folder_and_mutation_plans_use_real_provider_semantics() {
    for (provider, file) in [
        (ProviderId::GoogleDrive, drive_file("4")),
        (ProviderId::Dropbox, dropbox_file()),
        (ProviderId::OneDrive, graph_file()),
    ] {
        let planner = Planner::new(provider).unwrap();
        let item = planner.decode_item(&file).unwrap();
        let create = planner
            .create_folder(&ObjectId::root(provider), "Invoices")
            .unwrap();
        let body: Value = serde_json::from_slice(&create.request.body).unwrap();
        match provider {
            ProviderId::GoogleDrive => {
                assert_eq!(body["mimeType"], "application/vnd.google-apps.folder")
            }
            ProviderId::Dropbox => assert_eq!(body["path"], "/Invoices"),
            ProviderId::OneDrive => assert_eq!(body["@microsoft.graph.conflictBehavior"], "fail"),
            _ => unreachable!(),
        }
        let rename = planner
            .rename(&item, "New.pdf", Some("old-revision"))
            .unwrap();
        let delete = planner.delete(&item, Some("old-revision")).unwrap();
        match provider {
            ProviderId::GoogleDrive => assert_eq!(
                serde_json::from_slice::<Value>(&delete.request.body).unwrap()["trashed"],
                true
            ),
            ProviderId::Dropbox => {
                assert!(rename.request.url.ends_with("files/move_v2"));
                assert_eq!(
                    serde_json::from_slice::<Value>(&delete.request.body).unwrap()["parent_rev"],
                    "old-revision"
                );
            }
            ProviderId::OneDrive => {
                assert_eq!(rename.request.headers["If-Match"], "old-revision");
                assert_eq!(delete.request.method, Method::Delete);
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn cancellation_drops_pending_transport_future_and_blocks_new_requests() {
    struct PendingTransport(Rc<Cell<bool>>);
    struct PendingRequest(Rc<Cell<bool>>);
    impl Future for PendingRequest {
        type Output = Result<HttpResponse>;
        fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
            Poll::Pending
        }
    }
    impl Drop for PendingRequest {
        fn drop(&mut self) {
            self.0.set(true);
        }
    }
    impl HttpTransport for PendingTransport {
        fn send(&self, _: HttpRequest) -> TransportFuture<'_, HttpResponse> {
            Box::pin(PendingRequest(self.0.clone()))
        }
    }
    let dropped = Rc::new(Cell::new(false));
    let client = Client::new(
        ProviderId::GoogleDrive,
        PendingTransport(dropped.clone()),
        AccessToken::new("token").unwrap(),
    )
    .unwrap();
    let cancel = CancellationToken::default();
    let mut future = Box::pin(client.execute(
        HttpRequest::new(Method::Get, "https://www.googleapis.com/drive/v3/files"),
        &cancel,
    ));
    assert!(future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
        .is_pending());
    cancel.cancel();
    let Poll::Ready(result) = future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("Cancellation did not wake request")
    };
    assert_eq!(result.unwrap_err().kind, ErrorKind::Cancelled);
    assert!(dropped.get());
    assert_eq!(
        ready(client.metadata(&ObjectId::root(ProviderId::GoogleDrive), &cancel))
            .unwrap_err()
            .kind,
        ErrorKind::Cancelled
    );
}

#[test]
fn errors_are_typed_and_debug_output_never_contains_credentials() {
    assert_eq!(response(412, json!({})).error().kind, ErrorKind::Conflict);
    assert_eq!(
        response(409, json!({"error_summary":"path/not_found/..."}))
            .error()
            .kind,
        ErrorKind::NotFound
    );
    assert_eq!(
        response(409, json!({"error_summary":"path/insufficient_space/..."}))
            .error()
            .kind,
        ErrorKind::QuotaExceeded
    );
    let request = HttpRequest::new(
        Method::Get,
        "https://graph.microsoft.com/v1.0/me?signature=secret-signature",
    )
    .header("Authorization", "Bearer secret-token")
    .unwrap();
    let debug = format!(
        "{request:?} {:?}",
        AccessToken::new("secret-token").unwrap()
    );
    assert!(!debug.contains("secret-token"));
    assert!(!debug.contains("secret-signature"));
    assert!(HttpRequest::new(Method::Get, "https://example.com")
        .header("", "value")
        .is_err());
}
