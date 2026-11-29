use crate::{
    invalid, AccessToken, EnvelopeDefinition, HttpRequest, HttpResponse, HttpTransport, Method,
    Result,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeMap, sync::OnceLock};
use url::Url;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiCatalog {
    pub source: String,
    pub commit: String,
    pub sha256: String,
    pub version: String,
    pub base_path: String,
    pub operation_count: usize,
    pub operations: BTreeMap<String, Operation>,
    pub schemas: BTreeMap<String, Value>,
}
#[derive(Debug, Deserialize)]
pub struct Operation {
    pub method: Method,
    pub path: String,
    pub tags: Vec<String>,
    pub parameters: Vec<Parameter>,
    pub consumes: Vec<String>,
    pub produces: Vec<String>,
    pub responses: BTreeMap<String, Value>,
}
#[derive(Debug, Deserialize)]
pub struct Parameter {
    pub name: String,
    #[serde(rename = "in")]
    pub location: String,
    #[serde(default)]
    pub required: bool,
    #[serde(flatten)]
    pub schema: BTreeMap<String, Value>,
}
pub fn api_catalog() -> &'static ApiCatalog {
    static CATALOG: OnceLock<ApiCatalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!("../api/esignature-v2.1.json"))
            .expect("generated DocuSign catalog must be valid")
    })
}

#[derive(Clone, Default)]
pub struct OperationInput {
    pub path: BTreeMap<String, String>,
    pub query: BTreeMap<String, String>,
    pub body: Option<Value>,
    /// Binary/multipart bodies for operations where JSON is inappropriate.
    pub raw_body: Option<Vec<u8>>,
    pub content_type: Option<String>,
    pub headers: BTreeMap<String, String>,
}
impl OperationInput {
    pub fn path(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.path.insert(name.into(), value.into());
        self
    }
    pub fn query(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.query.insert(name.into(), value.into());
        self
    }
    pub fn body(mut self, value: impl Serialize) -> Result<Self> {
        self.body = Some(serde_json::to_value(value)?);
        Ok(self)
    }
}

/// Inert request planner. The endpoint is obtained from authenticated OAuth UserInfo.
#[derive(Clone, Debug)]
pub struct DocuSignApi {
    base_uri: String,
    pub account_id: String,
}
impl DocuSignApi {
    pub fn new(base_uri: &str, account_id: impl Into<String>) -> Result<Self> {
        let base = validate_base_uri(base_uri)?;
        let account_id = account_id.into();
        if account_id.is_empty() || account_id == "." || account_id == ".." {
            return Err(invalid("A DocuSign account ID is required"));
        }
        Ok(Self {
            base_uri: base,
            account_id,
        })
    }
    pub fn base_uri(&self) -> &str {
        &self.base_uri
    }
    /// Plan every operation in the pinned official eSignature specification.
    /// Binary and multipart operations use raw_body/content_type. No request is retried.
    pub fn operation(&self, operation_id: &str, mut input: OperationInput) -> Result<HttpRequest> {
        let operation = api_catalog()
            .operations
            .get(operation_id)
            .ok_or_else(|| invalid(format!("Unknown DocuSign operation: {operation_id}")))?;
        if input.body.is_some() && input.raw_body.is_some() {
            return Err(invalid("Choose a JSON body or raw body, not both"));
        }
        input
            .path
            .entry("accountId".into())
            .or_insert_with(|| self.account_id.clone());
        let mut path = operation.path.clone();
        for parameter in &operation.parameters {
            match parameter.location.as_str() {
                "path" => {
                    let value = input.path.get(&parameter.name).ok_or_else(|| {
                        invalid(format!("Missing path parameter {}", parameter.name))
                    })?;
                    if value.is_empty()
                        || value == "."
                        || value == ".."
                        || value.chars().any(char::is_control)
                    {
                        return Err(invalid("Invalid API path parameter"));
                    }
                    path = path.replace(&format!("{{{}}}", parameter.name), &encode_segment(value));
                }
                "query" if parameter.required && !input.query.contains_key(&parameter.name) => {
                    return Err(invalid(format!(
                        "Missing query parameter {}",
                        parameter.name
                    )))
                }
                "body"
                    if parameter.required && input.body.is_none() && input.raw_body.is_none() =>
                {
                    return Err(invalid("This operation requires a request body"))
                }
                _ => {}
            }
        }
        if path.contains(['{', '}'])
            || !(path == "/v2.1" || path == "/service_information" || path.starts_with("/v2.1/"))
        {
            return Err(invalid(
                "Operation path is incomplete or outside eSignature v2.1",
            ));
        }
        let mut url = Url::parse(&format!("{}{}", self.base_uri, path))
            .map_err(|_| invalid("Invalid API URL"))?;
        for (key, value) in input.query {
            url.query_pairs_mut().append_pair(&key, &value);
        }
        let mut request = HttpRequest::new(operation.method, url.into());
        request.headers.insert(
            "Accept".into(),
            operation
                .produces
                .first()
                .cloned()
                .unwrap_or_else(|| "application/json".into()),
        );
        if let Some(body) = input.body {
            request = request.json(&body)?;
        }
        if let Some(body) = input.raw_body {
            request.body = body;
        }
        if let Some(content_type) = input.content_type {
            validate_header("Content-Type", &content_type)?;
            request.headers.insert("Content-Type".into(), content_type);
        }
        for (key, value) in input.headers {
            validate_header(&key, &value)?;
            if [
                "authorization",
                "cookie",
                "host",
                "origin",
                "content-length",
            ]
            .contains(&key.to_ascii_lowercase().as_str())
            {
                return Err(invalid(
                    "Authentication and transport headers are managed by the client",
                ));
            }
            request.headers.insert(key, value);
        }
        Ok(request)
    }
    pub fn create_draft(&self, definition: &EnvelopeDefinition) -> Result<HttpRequest> {
        definition.validate()?;
        let mut definition = definition.clone();
        definition.status = "created".into();
        self.operation(
            "Envelopes_PostEnvelopes",
            OperationInput::default().body(definition)?,
        )
    }
    pub fn get_envelope(&self, id: &str) -> Result<HttpRequest> {
        self.operation("Envelopes_GetEnvelope", envelope(id))
    }
    pub fn list_envelopes(&self, from_date: &str) -> Result<HttpRequest> {
        if from_date.trim().is_empty() {
            return Err(invalid("An envelope search start date is required"));
        }
        self.operation(
            "Envelopes_GetEnvelopes",
            OperationInput::default().query("from_date", from_date),
        )
    }
    /// Explicit side effect: sends a previously prepared draft to its recipients.
    pub fn send_draft(&self, id: &str) -> Result<HttpRequest> {
        self.operation(
            "Envelopes_PutEnvelope",
            envelope(id).body(json!({"status":"sent"}))?,
        )
    }
    pub fn void_envelope(&self, id: &str, reason: &str) -> Result<HttpRequest> {
        if reason.trim().is_empty() || reason.chars().count() > 200 {
            return Err(invalid("A void reason must contain 1–200 characters"));
        }
        self.operation(
            "Envelopes_PutEnvelope",
            envelope(id).body(json!({"status":"voided","voidedReason":reason}))?,
        )
    }
    pub fn resend_envelope(&self, id: &str) -> Result<HttpRequest> {
        self.operation(
            "Envelopes_PutEnvelope",
            envelope(id)
                .query("resend_envelope", "true")
                .body(json!({}))?,
        )
    }
    pub fn recipients(&self, id: &str) -> Result<HttpRequest> {
        self.operation("Recipients_GetRecipients", envelope(id))
    }
    pub fn update_recipients(
        &self,
        id: &str,
        recipients: &crate::Recipients,
    ) -> Result<HttpRequest> {
        recipients.validate()?;
        self.operation("Recipients_PutRecipients", envelope(id).body(recipients)?)
    }
    pub fn recipient_tabs(&self, id: &str, recipient: &str) -> Result<HttpRequest> {
        self.operation(
            "Recipients_GetRecipientTabs",
            envelope(id).path("recipientId", recipient),
        )
    }
    pub fn update_recipient_tabs(
        &self,
        id: &str,
        recipient: &str,
        tabs: &crate::Tabs,
    ) -> Result<HttpRequest> {
        self.operation(
            "Recipients_PutRecipientTabs",
            envelope(id).path("recipientId", recipient).body(tabs)?,
        )
    }
    pub fn create_recipient_view(
        &self,
        id: &str,
        view: &crate::RecipientViewRequest,
    ) -> Result<HttpRequest> {
        view.validate()?;
        self.operation("Views_PostEnvelopeRecipientView", envelope(id).body(view)?)
    }
    pub fn create_sender_view(&self, id: &str, return_url: &str) -> Result<HttpRequest> {
        validate_return_url(return_url)?;
        self.operation(
            "Views_PostEnvelopeSenderView",
            envelope(id).body(json!({"returnUrl":return_url}))?,
        )
    }
    pub fn create_correct_view(&self, id: &str, return_url: &str) -> Result<HttpRequest> {
        validate_return_url(return_url)?;
        self.operation(
            "Views_PostEnvelopeCorrectView",
            envelope(id).body(json!({"returnUrl":return_url}))?,
        )
    }
    pub fn list_templates(&self) -> Result<HttpRequest> {
        self.operation("Templates_GetTemplates", OperationInput::default())
    }
    pub fn download_document(&self, id: &str, document_id: &str) -> Result<HttpRequest> {
        self.operation(
            "Documents_GetDocument",
            envelope(id).path("documentId", document_id),
        )
    }
    pub fn audit_events(&self, id: &str) -> Result<HttpRequest> {
        self.operation("AuditEvents_GetAuditEvents", envelope(id))
    }
    pub fn form_data(&self, id: &str) -> Result<HttpRequest> {
        self.operation("FormData_GetFormData", envelope(id))
    }
    pub fn update_notification(
        &self,
        id: &str,
        notification: &crate::Notification,
    ) -> Result<HttpRequest> {
        self.operation(
            "Notification_PutEnvelopesEnvelopeIdNotification",
            envelope(id).body(notification)?,
        )
    }
}

/// A caller-owned authenticated client. Tokens never serialize and Debug redacts them.
/// All API writes require an explicit invoke/execute call; the client never retries them.
pub struct DocuSignClient<T: HttpTransport> {
    pub api: DocuSignApi,
    pub transport: T,
    token: AccessToken,
}
impl<T: HttpTransport> DocuSignClient<T> {
    pub fn new(api: DocuSignApi, transport: T, token: AccessToken) -> Self {
        Self {
            api,
            transport,
            token,
        }
    }
    pub fn replace_token(&mut self, token: AccessToken) {
        self.token = token;
    }
    pub async fn execute(&self, request: HttpRequest) -> Result<HttpResponse> {
        let url = Url::parse(&request.url).map_err(|_| invalid("Invalid request URL"))?;
        let base = Url::parse(self.api.base_uri()).unwrap();
        if url.origin() != base.origin()
            || !(url.path() == "/restapi/v2.1"
                || url.path() == "/restapi/service_information"
                || url.path().starts_with("/restapi/v2.1/"))
            || url.username() != ""
            || url.password().is_some()
        {
            return Err(invalid(
                "Refusing to send a bearer token outside this account's eSignature endpoint",
            ));
        }
        let response = self.transport.send(request.bearer(&self.token)).await?;
        response.ensure_success()?;
        Ok(response)
    }
    pub async fn invoke<R: serde::de::DeserializeOwned>(
        &self,
        operation_id: &str,
        input: OperationInput,
    ) -> Result<R> {
        self.execute(self.api.operation(operation_id, input)?)
            .await?
            .json()
    }
}

fn envelope(id: &str) -> OperationInput {
    OperationInput::default().path("envelopeId", id)
}
pub fn validate_base_uri(value: &str) -> Result<String> {
    let url = Url::parse(value).map_err(|_| invalid("Invalid DocuSign account base URI"))?;
    let host = url.host_str().unwrap_or_default();
    let trusted = host == "docusign.net"
        || host.ends_with(".docusign.net")
        || host == "docusign.com"
        || host.ends_with(".docusign.com");
    if !trusted
        || url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !["", "/", "/restapi", "/restapi/"].contains(&url.path())
    {
        return Err(invalid(
            "Use an HTTPS DocuSign base_uri returned by authenticated UserInfo",
        ));
    }
    Ok(format!("{}/restapi", url.origin().ascii_serialization()))
}
pub(crate) fn validate_return_url(value: &str) -> Result<()> {
    let url = Url::parse(value).map_err(|_| invalid("Invalid signing return URL"))?;
    if (url.scheme() != "https"
        && !(url.scheme() == "http" && matches!(url.host_str(), Some("localhost" | "127.0.0.1"))))
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(invalid(
            "Signing return URL must use HTTPS or loopback HTTP",
        ));
    }
    Ok(())
}
fn validate_header(name: &str, value: &str) -> Result<()> {
    if name.is_empty()
        || name.bytes().any(|b| b <= 32 || b >= 127 || b == b':')
        || value.contains(['\r', '\n'])
    {
        return Err(invalid("Invalid HTTP header"));
    }
    Ok(())
}
fn encode_segment(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
