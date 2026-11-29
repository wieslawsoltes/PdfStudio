use crate::{invalid, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use pdf_studio_signing::{FieldPlacement, RecipientRole, SigningFieldKind, SigningWorkflow};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Extension maps preserve every provider field beyond the strongly typed common API.
pub type Extensions = BTreeMap<String, Value>;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvelopeDefinition {
    pub email_subject: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub email_blurb: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub documents: Vec<Document>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipients: Option<Recipients>,
    #[serde(default = "draft_status")]
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub template_roles: Vec<TemplateRole>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub composite_templates: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notification: Option<Notification>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transaction_id: Option<String>,
    #[serde(flatten)]
    pub extra: Extensions,
}
fn draft_status() -> String {
    "created".into()
}
impl EnvelopeDefinition {
    pub fn validate(&self) -> Result<()> {
        reject_collisions(
            &self.extra,
            &[
                "emailSubject",
                "emailBlurb",
                "documents",
                "recipients",
                "status",
                "templateId",
                "templateRoles",
                "compositeTemplates",
                "notification",
                "transactionId",
            ],
        )?;
        if self.email_subject.trim().is_empty() || self.email_subject.chars().count() > 100 {
            return Err(invalid("Envelope subject must contain 1–100 characters"));
        }
        if self.documents.is_empty()
            && self.template_id.as_deref().unwrap_or_default().is_empty()
            && self.composite_templates.is_empty()
        {
            return Err(invalid(
                "Envelope needs documents, a template, or composite templates",
            ));
        }
        let mut ids = BTreeSet::new();
        for document in &self.documents {
            reject_collisions(
                &document.extra,
                &["documentId", "name", "fileExtension", "documentBase64"],
            )?;
            if document.document_id.is_empty()
                || !ids.insert(&document.document_id)
                || document.name.trim().is_empty()
                || document.document_base64.is_empty()
            {
                return Err(invalid(
                    "Envelope documents need unique IDs, names and content",
                ));
            }
        }
        if let Some(recipients) = &self.recipients {
            recipients.validate()?;
        }
        for role in &self.template_roles {
            reject_collisions(&role.extra, &["roleName", "name", "email"])?;
        }
        // Drafts may intentionally omit recipients: sender view can add them later.
        Ok(())
    }
    pub fn from_workflow(workflow: &SigningWorkflow) -> Result<Self> {
        workflow.validate()?;
        let documents = workflow
            .documents
            .iter()
            .map(|d| Document {
                document_id: d.id.clone(),
                name: d.name.clone(),
                document_base64: STANDARD.encode(&d.bytes),
                file_extension: d
                    .name
                    .rsplit_once('.')
                    .map(|(_, extension)| extension.to_lowercase())
                    .unwrap_or_else(|| "pdf".into()),
                extra: Extensions::new(),
            })
            .collect();
        let mut recipients = Recipients::default();
        for recipient in &workflow.recipients {
            let mut signer = Recipient {
                recipient_id: recipient.id.clone(),
                name: recipient.name.clone(),
                email: recipient.email.clone(),
                routing_order: recipient.routing_order.to_string(),
                client_user_id: recipient.client_user_id.clone(),
                ..Default::default()
            };
            let mut tabs = Tabs::default();
            for field in &recipient.fields {
                let mut tab = json!({"documentId":field.document_id,"recipientId":recipient.id,"tabLabel":field.label});
                match field.kind {
                    SigningFieldKind::Signature | SigningFieldKind::Initials => {
                        tab["optional"] = json!((!field.required).to_string());
                    }
                    SigningFieldKind::Text
                    | SigningFieldKind::Checkbox
                    | SigningFieldKind::Company
                    | SigningFieldKind::Title => {
                        tab["required"] = json!(field.required.to_string());
                    }
                    _ => {}
                }
                if matches!(
                    field.kind,
                    SigningFieldKind::Text
                        | SigningFieldKind::Checkbox
                        | SigningFieldKind::Company
                        | SigningFieldKind::Title
                ) {
                    if let Some(value) = &field.value {
                        tab[if field.kind == SigningFieldKind::Checkbox {
                            "selected"
                        } else {
                            "value"
                        }] = json!(value);
                    }
                }
                match &field.placement {
                    FieldPlacement::Page {
                        page,
                        x,
                        y,
                        width,
                        height,
                    } => {
                        tab["pageNumber"] = json!(page.to_string());
                        tab["xPosition"] = json!(x.round().to_string());
                        tab["yPosition"] = json!(y.round().to_string());
                        if let Some(w) = width {
                            tab["width"] = json!(w.round().max(1.0).to_string());
                        }
                        if let Some(h) = height {
                            tab["height"] = json!(h.round().max(1.0).to_string());
                        }
                    }
                    FieldPlacement::Anchor {
                        text,
                        x_offset,
                        y_offset,
                    } => {
                        tab["anchorString"] = json!(text);
                        // Explicit physical units avoid anchor drift with document DPI.
                        // https://developers.docusign.com/docs/esign-rest-api/esign101/concepts/tabs/auto-place
                        tab["anchorUnits"] = json!("inches");
                        tab["anchorXOffset"] = json!((x_offset / 72.0).to_string());
                        tab["anchorYOffset"] = json!((y_offset / 72.0).to_string());
                        tab["anchorIgnoreIfNotPresent"] = json!("false");
                    }
                }
                let kind = match field.kind {
                    SigningFieldKind::Signature => "signHereTabs",
                    SigningFieldKind::Initials => "initialHereTabs",
                    SigningFieldKind::DateSigned => "dateSignedTabs",
                    SigningFieldKind::Name => "fullNameTabs",
                    SigningFieldKind::Email => "emailAddressTabs",
                    SigningFieldKind::Text => "textTabs",
                    SigningFieldKind::Checkbox => "checkboxTabs",
                    SigningFieldKind::Company => "companyTabs",
                    SigningFieldKind::Title => "titleTabs",
                };
                tabs.0.entry(kind.into()).or_default().push(tab);
            }
            if !tabs.0.is_empty() {
                signer.tabs = Some(tabs);
            }
            match recipient.role {
                RecipientRole::Signer => recipients.signers.push(signer),
                RecipientRole::CarbonCopy => recipients.carbon_copies.push(signer),
                RecipientRole::CertifiedDelivery => recipients.certified_deliveries.push(signer),
                RecipientRole::InPersonSigner => return Err(invalid("In-person signing requires provider-specific host identity; use Recipients.extra.inPersonSigners")),
            }
        }
        Ok(Self {
            email_subject: workflow.subject.clone(),
            email_blurb: workflow.message.clone(),
            documents,
            recipients: Some(recipients),
            status: draft_status(),
            ..Default::default()
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub document_id: String,
    pub name: String,
    pub file_extension: String,
    pub document_base64: String,
    #[serde(flatten)]
    pub extra: Extensions,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recipients {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub signers: Vec<Recipient>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub carbon_copies: Vec<Recipient>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub certified_deliveries: Vec<Recipient>,
    #[serde(flatten)]
    pub extra: Extensions,
}
impl Recipients {
    pub fn validate(&self) -> Result<()> {
        reject_collisions(
            &self.extra,
            &["signers", "carbonCopies", "certifiedDeliveries"],
        )?;
        let mut ids = BTreeSet::new();
        for recipient in self
            .signers
            .iter()
            .chain(&self.carbon_copies)
            .chain(&self.certified_deliveries)
        {
            reject_collisions(
                &recipient.extra,
                &[
                    "recipientId",
                    "name",
                    "email",
                    "routingOrder",
                    "clientUserId",
                    "tabs",
                    "accessCode",
                    "identityVerification",
                ],
            )?;
            if recipient.name.trim().is_empty()
                || !pdf_studio_signing::valid_email(&recipient.email)
                || recipient.recipient_id.is_empty()
                || !ids.insert(&recipient.recipient_id)
                || recipient.routing_order.parse::<u32>().unwrap_or(0) == 0
            {
                return Err(invalid("Recipients need names, email addresses, unique IDs and positive routing orders"));
            }
        }
        Ok(())
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recipient {
    pub recipient_id: String,
    pub name: String,
    pub email: String,
    pub routing_order: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_user_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tabs: Option<Tabs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity_verification: Option<Value>,
    #[serde(flatten)]
    pub extra: Extensions,
}

/// All tab families (including formula, payment, notary and specialized ID fields)
/// remain representable without dropping unknown provider properties.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Tabs(pub BTreeMap<String, Vec<Value>>);

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateRole {
    pub role_name: String,
    pub name: String,
    pub email: String,
    #[serde(flatten)]
    pub extra: Extensions,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notification {
    pub use_account_defaults: String,
    pub reminders: Reminders,
    pub expirations: Expirations,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reminders {
    pub reminder_enabled: String,
    pub reminder_delay: String,
    pub reminder_frequency: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Expirations {
    pub expire_enabled: String,
    pub expire_after: String,
    pub expire_warn: String,
}
impl Notification {
    pub fn custom(
        remind_after_days: u32,
        remind_every_days: u32,
        expire_after_days: u32,
        warn_days: u32,
    ) -> Result<Self> {
        if remind_every_days == 0
            || expire_after_days == 0
            || warn_days >= expire_after_days
            || remind_after_days >= expire_after_days
        {
            return Err(invalid(
                "Reminder and warning times must precede expiry; repeat interval must be positive",
            ));
        }
        Ok(Self {
            use_account_defaults: "false".into(),
            reminders: Reminders {
                reminder_enabled: "true".into(),
                reminder_delay: remind_after_days.to_string(),
                reminder_frequency: remind_every_days.to_string(),
            },
            expirations: Expirations {
                expire_enabled: "true".into(),
                expire_after: expire_after_days.to_string(),
                expire_warn: warn_days.to_string(),
            },
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipientViewRequest {
    pub return_url: String,
    pub user_name: String,
    pub email: String,
    pub client_user_id: String,
    pub authentication_method: String,
    #[serde(flatten)]
    pub extra: Extensions,
}
impl RecipientViewRequest {
    pub fn validate(&self) -> Result<()> {
        reject_collisions(
            &self.extra,
            &[
                "returnUrl",
                "userName",
                "email",
                "clientUserId",
                "authenticationMethod",
            ],
        )?;
        crate::api::validate_return_url(&self.return_url)?;
        if self.user_name.trim().is_empty()
            || !pdf_studio_signing::valid_email(&self.email)
            || self.client_user_id.is_empty()
            || self.authentication_method.is_empty()
        {
            return Err(invalid("Embedded signing needs the authenticated recipient's name, email, client user ID and authentication method"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvelopeSummary {
    pub envelope_id: String,
    pub status: String,
    #[serde(default)]
    pub status_date_time: Option<String>,
    #[serde(default)]
    pub uri: Option<String>,
    #[serde(flatten)]
    pub extra: Extensions,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewUrl {
    pub url: String,
}

fn reject_collisions(extra: &Extensions, reserved: &[&str]) -> Result<()> {
    if let Some(name) = reserved.iter().find(|name| extra.contains_key(**name)) {
        return Err(invalid(format!(
            "Provider extension may not override typed property {name}"
        )));
    }
    Ok(())
}
