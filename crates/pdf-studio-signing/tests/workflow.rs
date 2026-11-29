use pdf_studio_signing::*;
use std::collections::BTreeMap;

fn workflow() -> SigningWorkflow {
    SigningWorkflow {
        subject: "Agreement".into(),
        message: String::new(),
        documents: vec![SigningDocument {
            id: "document".into(),
            name: "Agreement.pdf".into(),
            mime_type: "application/pdf".into(),
            bytes: b"%PDF-fixture".to_vec(),
        }],
        recipients: vec![SigningRecipient {
            id: "first".into(),
            name: "First Signer".into(),
            email: "first@example.test".into(),
            role: RecipientRole::Signer,
            routing_order: 1,
            client_user_id: None,
            fields: vec![SigningField {
                document_id: "document".into(),
                kind: SigningFieldKind::Signature,
                label: "approval".into(),
                required: true,
                value: None,
                placement: FieldPlacement::Page {
                    page: 1,
                    x: 72.0,
                    y: 72.0,
                    width: Some(144.0),
                    height: Some(36.0),
                },
            }],
        }],
    }
}

#[test]
fn signing_routes_keep_parallel_recipients_together_before_later_stages() {
    let mut workflow = workflow();
    let mut parallel = workflow.recipients[0].clone();
    parallel.id = "parallel".into();
    let mut copy = parallel.clone();
    copy.id = "archive".into();
    copy.role = RecipientRole::CarbonCopy;
    copy.routing_order = 3;
    copy.fields.clear();
    workflow.recipients.extend([copy, parallel]);
    assert_eq!(
        workflow.routing_stages().unwrap(),
        vec![
            SigningRoutingStage {
                order: 1,
                recipient_ids: vec!["first".into(), "parallel".into()]
            },
            SigningRoutingStage {
                order: 3,
                recipient_ids: vec!["archive".into()]
            },
        ]
    );
}

#[test]
fn final_pdf_layout_validation_rejects_missing_pages_and_off_page_field_rectangles() {
    let mut workflow = workflow();
    let layout = BTreeMap::from([(
        "document".into(),
        vec![SigningPageSize {
            width: 612.0,
            height: 792.0,
        }],
    )]);
    workflow.validate_layouts(&layout).unwrap();
    assert!(workflow.validate_layouts(&BTreeMap::new()).is_err());
    workflow.recipients[0].fields[0].placement = FieldPlacement::Page {
        page: 2,
        x: 72.0,
        y: 72.0,
        width: None,
        height: None,
    };
    assert!(workflow.validate_layouts(&layout).is_err());
    workflow.recipients[0].fields[0].placement = FieldPlacement::Page {
        page: 1,
        x: 600.0,
        y: 72.0,
        width: Some(144.0),
        height: Some(36.0),
    };
    assert!(workflow.validate_layouts(&layout).is_err());
    workflow.recipients[0].fields[0].placement = FieldPlacement::Page {
        page: 1,
        x: 468.0,
        y: 756.0,
        width: Some(144.0),
        height: Some(36.0),
    };
    workflow.validate_layouts(&layout).unwrap();
}

#[test]
fn copied_recipients_cannot_acquire_signing_fields_and_automatic_fields_cannot_impersonate_values()
{
    let mut workflow = workflow();
    let mut copy = workflow.recipients[0].clone();
    copy.id = "copy".into();
    copy.role = RecipientRole::CarbonCopy;
    workflow.recipients.push(copy);
    assert!(workflow
        .validate()
        .unwrap_err()
        .to_string()
        .contains("Only signing recipients"));
    workflow.recipients[1].fields.clear();
    workflow.validate().unwrap();
    workflow.recipients[0].fields[0].value = Some("Pretend signature".into());
    assert!(workflow
        .validate()
        .unwrap_err()
        .to_string()
        .contains("obtain values from the signer"));
    workflow.recipients[0].fields[0].kind = SigningFieldKind::Checkbox;
    assert!(workflow
        .validate()
        .unwrap_err()
        .to_string()
        .contains("true or false"));
    workflow.recipients[0].fields[0].value = Some("true".into());
    workflow.validate().unwrap();
}
