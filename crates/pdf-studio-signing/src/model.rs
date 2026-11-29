use crate::{invalid, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SigningDocument {
    pub id: String,
    pub name: String,
    pub mime_type: String,
    /// Raw document bytes. Providers choose their own wire encoding.
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RecipientRole {
    Signer,
    CarbonCopy,
    CertifiedDelivery,
    InPersonSigner,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SigningRecipient {
    pub id: String,
    pub name: String,
    pub email: String,
    pub role: RecipientRole,
    pub routing_order: u32,
    /// An authenticated app identity for embedded signing. Absent means remote signing.
    pub client_user_id: Option<String>,
    #[serde(default)]
    pub fields: Vec<SigningField>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SigningFieldKind {
    Signature,
    Initials,
    DateSigned,
    Name,
    Email,
    Text,
    Checkbox,
    Company,
    Title,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum FieldPlacement {
    /// One-based page; coordinates in PDF points from the top-left of the displayed page.
    Page {
        page: u32,
        x: f32,
        y: f32,
        width: Option<f32>,
        height: Option<f32>,
    },
    /// Provider anchor matching. Points are the unit for both offsets.
    Anchor {
        text: String,
        x_offset: f32,
        y_offset: f32,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SigningField {
    pub document_id: String,
    pub kind: SigningFieldKind,
    pub label: String,
    pub required: bool,
    pub value: Option<String>,
    pub placement: FieldPlacement,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SigningWorkflow {
    pub subject: String,
    #[serde(default)]
    pub message: String,
    pub documents: Vec<SigningDocument>,
    pub recipients: Vec<SigningRecipient>,
}

impl SigningWorkflow {
    pub fn validate(&self) -> Result<()> {
        if self.subject.trim().is_empty() || self.subject.chars().count() > 100 {
            return Err(invalid("The signing subject must contain 1–100 characters"));
        }
        if self.documents.is_empty() || self.recipients.is_empty() {
            return Err(invalid("A signing workflow needs documents and recipients"));
        }
        let mut documents = BTreeSet::new();
        for document in &self.documents {
            if document.id.is_empty()
                || !documents.insert(document.id.as_str())
                || document.name.trim().is_empty()
                || document.bytes.is_empty()
            {
                return Err(invalid(
                    "Documents require unique IDs, names and nonempty content",
                ));
            }
        }
        let mut recipients = BTreeSet::new();
        for recipient in &self.recipients {
            if recipient.id.is_empty()
                || !recipients.insert(recipient.id.as_str())
                || recipient.name.trim().is_empty()
                || !valid_email(&recipient.email)
                || recipient.routing_order == 0
            {
                return Err(invalid("Recipients require unique IDs, names, email addresses and positive routing orders"));
            }
            if recipient
                .client_user_id
                .as_ref()
                .is_some_and(|id| id.trim().is_empty())
            {
                return Err(invalid(
                    "An embedded recipient needs a nonempty authenticated app identity",
                ));
            }
            for field in &recipient.fields {
                if !documents.contains(field.document_id.as_str()) {
                    return Err(invalid("A signing field references an unknown document"));
                }
                match &field.placement {
                    FieldPlacement::Page {
                        page,
                        x,
                        y,
                        width,
                        height,
                    } => {
                        if *page == 0
                            || !x.is_finite()
                            || !y.is_finite()
                            || *x < 0.0
                            || *y < 0.0
                            || width.is_some_and(|w| !w.is_finite() || w <= 0.0)
                            || height.is_some_and(|h| !h.is_finite() || h <= 0.0)
                        {
                            return Err(invalid(
                                "Signing field page coordinates must be finite and nonnegative",
                            ));
                        }
                    }
                    FieldPlacement::Anchor {
                        text,
                        x_offset,
                        y_offset,
                    } => {
                        if text.is_empty() || !x_offset.is_finite() || !y_offset.is_finite() {
                            return Err(invalid("Anchor fields require text and finite offsets"));
                        }
                    }
                }
            }
        }
        if !self.recipients.iter().any(|r| {
            matches!(
                r.role,
                RecipientRole::Signer | RecipientRole::InPersonSigner
            )
        }) {
            return Err(invalid("A signing workflow needs at least one signer"));
        }
        Ok(())
    }
}

pub fn valid_email(value: &str) -> bool {
    let mut parts = value.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && !value.chars().any(char::is_whitespace)
        && !value.chars().any(char::is_control)
}
