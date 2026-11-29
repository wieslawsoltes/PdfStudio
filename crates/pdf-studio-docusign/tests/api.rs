use pdf_studio_docusign::*;
use serde_json::json;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    future::Future,
    pin::pin,
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
};

#[test]
fn all_official_operations_plan_with_their_declared_parameters() {
    let catalog = api_catalog();
    assert_eq!(catalog.operation_count, 414);
    assert_eq!(catalog.operations.len(), 414);
    assert_eq!(catalog.schemas.len(), 619);
    let api = DocuSignApi::new("https://demo.docusign.net", "account").unwrap();
    for (id, operation) in &catalog.operations {
        let mut input = OperationInput::default().body(json!({})).unwrap();
        for parameter in &operation.parameters {
            if parameter.location == "path" {
                input.path.insert(parameter.name.clone(), "fixture".into());
            }
            if parameter.location == "query" && parameter.required {
                input.query.insert(parameter.name.clone(), "fixture".into());
            }
        }
        let request = api
            .operation(id, input)
            .unwrap_or_else(|error| panic!("{id}: {error}"));
        assert_eq!(request.method, operation.method);
        assert!(request
            .url
            .starts_with("https://demo.docusign.net/restapi/"));
        assert!(!request.url.contains('{'));
    }
}

#[test]
fn public_pkce_matches_rfc7636_vector_and_contains_no_secret() {
    let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    assert_eq!(
        pkce_challenge(verifier).unwrap(),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
    let config = OAuthConfig {
        client_id: "public-client".into(),
        redirect_uri: "https://example.test/oauth-callback.html".into(),
        environment: Environment::Demo,
    };
    let url = config
        .authorization_url("unpredictable-state-at-least-32-bytes", verifier)
        .unwrap();
    assert_eq!(url.host_str(), Some("account-d.docusign.com"));
    assert!(url
        .query_pairs()
        .any(|(key, value)| key == "scope" && value == "signature cors"));
    let exchange = config.exchange_code("code", verifier).unwrap();
    let body = String::from_utf8(exchange.body).unwrap();
    assert!(!body.contains("client_secret"));
    assert!(body.contains("code_verifier="));
    assert!(config.authorization_url("short", verifier).is_err());
    assert!(pkce_challenge("short").is_err());
}

#[test]
fn typed_workflows_use_correct_routes_and_keep_send_explicit() {
    let api = DocuSignApi::new("https://na4.docusign.net/restapi/", "account").unwrap();
    let draft: EnvelopeDefinition = serde_json::from_value(
        json!({ "emailSubject":"Review", "status":"sent", "templateId":"template" }),
    )
    .unwrap();
    let request = api.create_draft(&draft).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&request.body).unwrap()["status"],
        "created"
    );
    let send = api.send_draft("draft").unwrap();
    assert_eq!(send.method, Method::Put);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&send.body).unwrap()["status"],
        "sent"
    );
    assert!(api
        .recipient_tabs("envelope", "recipient")
        .unwrap()
        .url
        .ends_with("/recipients/recipient/tabs"));
    assert!(api
        .update_recipient_tabs("envelope", "recipient", &Tabs::default())
        .is_ok());
    assert!(api
        .create_sender_view("envelope", "https://example.test/")
        .is_ok());
    assert!(api
        .create_correct_view("envelope", "https://example.test/")
        .is_ok());
    assert!(api.download_document("envelope", "certificate").is_ok());
    assert!(api.void_envelope("envelope", "").is_err());
    assert!(Notification::custom(2, 3, 30, 5).is_ok());
    assert!(Notification::custom(2, 0, 30, 5).is_err());
}

#[test]
fn planner_rejects_untrusted_destinations_and_encodes_path_segments() {
    for uri in [
        "http://demo.docusign.net",
        "https://docusign.net.evil.test",
        "https://demo.docusign.net:8443",
        "https://demo.docusign.net/path",
        "https://user@demo.docusign.net",
    ] {
        assert!(DocuSignApi::new(uri, "a").is_err(), "{uri}");
    }
    let api = DocuSignApi::new("https://demo.docusign.net", "a/b").unwrap();
    let request = api.get_envelope("x?y#z").unwrap();
    assert!(request.url.ends_with("/accounts/a%2Fb/envelopes/x%3Fy%23z"));
    assert!(api.get_envelope("..").is_err());
    assert!(api
        .operation("Unknown_Operation", OperationInput::default())
        .is_err());
}

#[test]
fn extension_fields_cannot_override_draft_status_or_recipient_identity() {
    let api = DocuSignApi::new("https://demo.docusign.net", "account").unwrap();
    let mut draft: EnvelopeDefinition =
        serde_json::from_value(json!({"emailSubject":"Review","templateId":"template"})).unwrap();
    draft.extra.insert("status".into(), json!("sent"));
    assert!(api.create_draft(&draft).is_err());
    let mut recipients: Recipients = serde_json::from_value(json!({"signers":[{"recipientId":"1","name":"Intended signer","email":"signer@example.test","routingOrder":"1"}]})).unwrap();
    recipients.signers[0]
        .extra
        .insert("email".into(), json!("other@example.test"));
    assert!(recipients.validate().is_err());
    assert!(api.update_recipients("envelope", &recipients).is_err());
}

#[test]
fn neutral_workflow_maps_anchor_points_to_explicit_physical_units() {
    use pdf_studio_signing::*;
    let mut workflow = SigningWorkflow {
        subject: "Review".into(),
        message: String::new(),
        documents: vec![SigningDocument {
            id: "1".into(),
            name: "Contract.pdf".into(),
            mime_type: "application/pdf".into(),
            bytes: b"%PDF-1.7\nfixture".to_vec(),
        }],
        recipients: vec![SigningRecipient {
            id: "1".into(),
            name: "Signer".into(),
            email: "signer@example.test".into(),
            role: RecipientRole::Signer,
            routing_order: 1,
            client_user_id: None,
            fields: vec![SigningField {
                document_id: "1".into(),
                kind: SigningFieldKind::Signature,
                label: "approval".into(),
                required: true,
                value: None,
                placement: FieldPlacement::Anchor {
                    text: "/sign-here/".into(),
                    x_offset: 72.0,
                    y_offset: -18.0,
                },
            }],
        }],
    };
    let envelope = EnvelopeDefinition::from_workflow(&workflow).unwrap();
    let tab = &envelope.recipients.as_ref().unwrap().signers[0]
        .tabs
        .as_ref()
        .unwrap()
        .0["signHereTabs"][0];
    assert_eq!(tab["anchorUnits"], "inches");
    assert_eq!(tab["anchorXOffset"], "1");
    assert_eq!(tab["anchorYOffset"], "-0.25");
    workflow.recipients[0].fields[0].document_id = "unknown".into();
    assert!(EnvelopeDefinition::from_workflow(&workflow).is_err());
}

#[test]
fn neutral_field_conversion_preserves_optional_signatures_and_checkbox_selection() {
    use pdf_studio_signing::*;
    let signature = SigningField {
        document_id: "1".into(),
        kind: SigningFieldKind::Signature,
        label: "optional approval".into(),
        required: false,
        value: None,
        placement: FieldPlacement::Page {
            page: 1,
            x: 72.0,
            y: 144.0,
            width: None,
            height: None,
        },
    };
    let mut checkbox = signature.clone();
    checkbox.kind = SigningFieldKind::Checkbox;
    checkbox.value = Some("true".into());
    checkbox.required = true;
    checkbox.placement = FieldPlacement::Page {
        page: 1,
        x: 72.0,
        y: 180.0,
        width: Some(0.1),
        height: Some(12.0),
    };
    let mut automatic = signature.clone();
    automatic.kind = SigningFieldKind::DateSigned;
    let workflow = SigningWorkflow {
        subject: "Agreement".into(),
        message: String::new(),
        documents: vec![SigningDocument {
            id: "1".into(),
            name: "Agreement.pdf".into(),
            mime_type: "application/pdf".into(),
            bytes: b"%PDF-fixture".to_vec(),
        }],
        recipients: vec![SigningRecipient {
            id: "recipient".into(),
            name: "Signer".into(),
            email: "signer@example.test".into(),
            role: RecipientRole::Signer,
            routing_order: 1,
            client_user_id: None,
            fields: vec![signature, checkbox, automatic],
        }],
    };
    let envelope = EnvelopeDefinition::from_workflow(&workflow).unwrap();
    let tabs = &envelope.recipients.as_ref().unwrap().signers[0]
        .tabs
        .as_ref()
        .unwrap()
        .0;
    assert_eq!(tabs["signHereTabs"][0]["optional"], "true");
    assert!(tabs["signHereTabs"][0].get("required").is_none());
    assert_eq!(tabs["checkboxTabs"][0]["selected"], "true");
    assert_eq!(tabs["checkboxTabs"][0]["required"], "true");
    assert_eq!(tabs["checkboxTabs"][0]["width"], "1");
    assert!(tabs["checkboxTabs"][0].get("value").is_none());
    assert!(tabs["dateSignedTabs"][0].get("required").is_none());
    assert_eq!(envelope.status, "created");
}

struct FixtureTransport {
    requests: RefCell<Vec<HttpRequest>>,
    status: u16,
}
impl HttpTransport for FixtureTransport {
    fn send(&self, request: HttpRequest) -> TransportFuture<'_, HttpResponse> {
        self.requests.borrow_mut().push(request);
        Box::pin(async {
            Ok(HttpResponse {
                status: self.status,
                headers: BTreeMap::from([
                    ("Retry-After".into(), "120".into()),
                    ("X-DocuSign-TraceToken".into(), "trace-fixture".into()),
                ]),
                body: br#"{"errorCode":"RATE_LIMIT","message":"Wait"}"#.to_vec(),
            })
        })
    }
}
fn ready<T>(future: impl Future<Output = T>) -> T {
    struct Noop;
    impl Wake for Noop {
        fn wake(self: Arc<Self>) {}
    }
    let waker = Waker::from(Arc::new(Noop));
    let mut cx = Context::from_waker(&waker);
    let mut future = pin!(future);
    match future.as_mut().poll(&mut cx) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("Fixture unexpectedly waited on IO"),
    }
}

#[test]
fn injectable_transport_redacts_tokens_and_never_retries_writes() {
    let client = DocuSignClient::new(
        DocuSignApi::new("https://demo.docusign.net", "account").unwrap(),
        FixtureTransport {
            requests: RefCell::new(vec![]),
            status: 429,
        },
        AccessToken::new("fixture-secret").unwrap(),
    );
    let result = ready(client.execute(client.api.send_draft("draft").unwrap()));
    match result.unwrap_err() {
        Error::Provider {
            status,
            retry_after_seconds,
            request_id,
            ..
        } => {
            assert_eq!(status, 429);
            assert_eq!(retry_after_seconds, Some(120));
            assert_eq!(request_id.as_deref(), Some("trace-fixture"));
        }
        other => panic!("{other}"),
    }
    assert_eq!(client.transport.requests.borrow().len(), 1);
    let debug = format!("{:?}", client.transport.requests.borrow()[0]);
    assert!(!debug.contains("fixture-secret"));
    let malicious = HttpRequest::new(
        Method::Get,
        "https://attacker.test/restapi/v2.1/accounts".into(),
    );
    assert!(ready(client.execute(malicious)).is_err());
    assert_eq!(client.transport.requests.borrow().len(), 1);
}
