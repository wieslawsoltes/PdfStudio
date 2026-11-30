//! Task-based electronic signing over the host's reusable provider adapter.
//! Native review acknowledgement belongs to a particular account, envelope and
//! recipient list; editing a composer never authorizes sending another envelope.

use crate::{command, dispatch, state::UiSnapshot, widgets::*};
use ferroui_base::layout::HorizontalAlignment;
use ferroui_base::media::{FontWeight, TextWrapping};
use ferroui_controls::primitives::{SelectingItemsControl, ToggleButton};
use ferroui_controls::TextBox;
use ferroui_view::prelude::*;
use serde_json::{json, Value};

#[path = "signing_composer.rs"]
mod composer;
#[path = "signing_operations.rs"]
mod operations;

fn string(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_string()
}

fn flag(value: &Value, key: &str) -> bool {
    value[key].as_bool().unwrap_or(false)
}

fn items(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn option(key: &'static str, value: &str) {
    if crate::snapshot().signing["draft"][key].as_str() != Some(value) {
        dispatch(json!({"type":"signing-option","key":key,"value":value}));
    }
}

fn input(draft: &Value, label: &'static str, key: &'static str) -> Element {
    field(
        label,
        format!("signing-{key}"),
        string(draft, key),
        move |value| option(key, value),
    )
}

fn multiline(draft: &Value, label: &'static str, key: &'static str) -> Element {
    labeled_control(
        label,
        text_box()
            .name(format!("signing-{key}"))
            .automation_properties_name(Some(label.into()))
            .text(string(draft, key))
            .accepts_return(true)
            .text_wrapping(TextWrapping::Wrap)
            .min_width(0.0)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .min_height(80.0)
            .max_height(144.0)
            .on_changed(TextBox::text_property(), move |value| {
                option(key, value.as_deref().unwrap_or_default())
            })
            .into_element(),
    )
}

fn status_label(status: &str) -> &str {
    match status {
        "created" => "Draft",
        "sent" => "Sent",
        "delivered" => "Viewed",
        "signed" => "Signed",
        "completed" => "Completed",
        "declined" => "Declined",
        "voided" => "Voided",
        "deleted" => "Deleted",
        other => other,
    }
}

fn role_label(role: &str) -> &str {
    match role {
        "signers" => "Signer",
        "carbonCopies" => "Copy recipient",
        "inPersonSigners" => "In-person signer",
        "certifiedDeliveries" => "Certified delivery",
        "editors" => "Editor",
        "agents" => "Agent",
        "witnesses" => "Witness",
        "notaries" => "Notary",
        other => other,
    }
}

fn selected(signing: &Value) -> Option<&Value> {
    let id = signing["selectedEnvelopeId"]
        .as_str()
        .filter(|id| !id.is_empty())?;
    items(&signing["envelopes"])
        .iter()
        .find(|item| item["envelopeId"].as_str() == Some(id))
}

/// Bind an acknowledgement to the current remote data, not the local composer.
/// Including the account/environment also invalidates it after reconnection.
fn review_fingerprint(signing: &Value) -> Option<String> {
    let envelope = selected(signing)?;
    let recipients = items(&signing["selectedRecipients"]);
    if recipients.is_empty() {
        return None;
    }
    Some(
        json!({
            "environment":signing["environment"], "accountId":signing["accountId"],
            "id":envelope["envelopeId"], "subject":envelope["subject"],
            "status":envelope["status"], "recipients":recipients,
        })
        .to_string(),
    )
}

fn send_allowed(signing: &Value, busy: bool, reviewed: Option<&str>) -> bool {
    !busy
        && flag(signing, "connected")
        && !flag(signing, "connecting")
        && selected(signing).is_some_and(|item| item["status"].as_str() == Some("created"))
        && review_fingerprint(signing)
            .is_some_and(|fingerprint| Some(fingerprint.as_str()) == reviewed)
}

fn connection(signing: &Value, available: bool) -> Element {
    let draft = &signing["draft"];
    let connected = flag(signing, "connected");
    let configured = flag(signing, "configured");
    let connecting = flag(signing, "connecting");
    let environment = signing["environment"].as_str().unwrap_or("demo");
    let accounts = items(&signing["accounts"]);
    let ids = accounts
        .iter()
        .map(|account| string(account, "accountId"))
        .collect::<Vec<_>>();
    let selected_account = ids
        .iter()
        .position(|id| Some(id.as_str()) == signing["accountId"].as_str())
        .map_or(-1, |index| index as i32);
    let account_choices = accounts
        .iter()
        .map(|account| {
            combo_box_item()
                .child(string(account, "name"))
                .into_element()
        })
        .collect::<Vec<_>>();
    rsx! {StackPanel{spacing:10.0,
        {icon_heading("DocuSign","sign")}
        {caption(format!("{} · {}",if environment=="production"{"Production"}else{"Demo"},if connecting{"Connecting…"}else if connected{"Connected"}else{"Not connected"}))}
        {action_grid([
            panel_button("signing-connect",if connected{"Reconnect"}else{"Connect account"},"connect",available&&configured&&!connecting,!connected,||command("signing-connect")),
            if connected{panel_button("signing-disconnect","Disconnect","disconnect",available,false,||command("signing-disconnect"))}else{Element::Empty}
        ],2)}
        Border{is_visible:connected&&accounts.len()>1,
            StackPanel{spacing:5.0,
                {caption("Signing account")}
                {if account_choices.is_empty() { Element::Empty } else { combo_box().name("signing-account").automation_properties_name(Some("DocuSign account".into()))
                    .min_height(44.0).horizontal_alignment(HorizontalAlignment::Stretch)
                    .selected_index(selected_account).is_enabled(available)
                    .on_changed(SelectingItemsControl::selected_index_property(),move |index|{
                        if let Some(id)=ids.get(*index as usize) {
                            if crate::snapshot().signing["accountId"].as_str()!=Some(id.as_str()) {
                                dispatch(json!({"type":"signing-account","id":id}));
                            }
                        }
                    }).children(account_choices).into_element()}}
            }
        }
        Expander{name:"signing-connection-settings",AutomationProperties.name:Some("Connection settings".into()),header:expander_heading("Connection settings","settings"),is_expanded:!configured,
            horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
            StackPanel{spacing:10.0,margin:(0.0,10.0),is_enabled:available&&!connecting,
                {caption("Enter your DocuSign application's public integration key. Account authorization opens with DocuSign.")}
                {input(draft,"Integration key (client ID)","clientId")}
                {select_field("Environment","signing-environment",&[("demo","Demo account"),("production","Production account")],draft["environment"].as_str().unwrap_or("demo"),|value|option("environment",value))}
                {panel_button("signing-configure","Save connection settings","settings",available&&!string(draft,"clientId").trim().is_empty(),false,||command("signing-configure"))}
            }
        }
    }}
}

pub fn panel(state: &UiSnapshot) -> Element {
    rsx! {SigningPanel{signing:state.signing.clone(),busy:state.busy,has_pages:!state.pages.is_empty()}}
}

#[component(rerender)]
fn SigningPanel(signing: Value, busy: bool, has_pages: bool) -> Element {
    // A child component has a stable hook order independent of the active workspace pane.
    let reviewed = use_signal(|| None::<String>);
    let fingerprint = review_fingerprint(&signing);
    let review_identity = (string(&signing, "selectedEnvelopeId"), fingerprint.clone());
    use_effect_with(review_identity, move |_| reviewed.set(None));
    let acknowledgement = reviewed.get();
    let accepted = fingerprint.is_some() && fingerprint.as_deref() == acknowledgement.as_deref();
    let available = !busy && !flag(&signing, "connecting");
    let connected = flag(&signing, "connected");
    let draft = &signing["draft"];
    let envelopes = items(&signing["envelopes"]);
    let envelope = selected(&signing);
    let status = envelope
        .and_then(|item| item["status"].as_str())
        .unwrap_or_default();
    let is_draft = status == "created";
    let active = matches!(status, "sent" | "delivered");
    let completed = status == "completed";
    let can_send = send_allowed(&signing, busy, acknowledgement.as_deref());
    let can_create = available && connected && has_pages && flag(&signing["composer"], "canCreate");
    let selected_index = envelopes
        .iter()
        .position(|item| item["envelopeId"] == signing["selectedEnvelopeId"])
        .map_or(-1, |index| index as i32);
    let ids = envelopes
        .iter()
        .map(|item| string(item, "envelopeId"))
        .collect::<Vec<_>>();
    let choices = envelopes
        .iter()
        .map(|item| {
            combo_box_item()
                .child(format!(
                    "{} · {}",
                    string(item, "subject"),
                    status_label(item["status"].as_str().unwrap_or_default())
                ))
                .into_element()
        })
        .collect::<Vec<_>>();
    let recipients = items(&signing["selectedRecipients"]);
    let recipient_rows=recipients.iter().map(|recipient| {
        let route=recipient["routingOrder"].as_u64().map(|order|order.to_string())
            .or_else(||recipient["routingOrder"].as_str().map(str::to_string)).unwrap_or_default();
        let field_count=recipient["tabs"].as_object().map_or(0,|tabs|tabs.values().map(|values|items(values).len()).sum::<usize>());
        rsx! {StackPanel{spacing:3.0,
            TextBlock{text:string(recipient,"name"),font_weight:FontWeight::SemiBold,text_wrapping:TextWrapping::Wrap}
            TextBlock{text:string(recipient,"email"),text_wrapping:TextWrapping::Wrap}
            {caption(role_label(recipient["role"].as_str().unwrap_or("signers")))}
            {caption(format!("{}{}",if route.is_empty(){String::new()}else{format!("Order {route} · ")},status_label(recipient["status"].as_str().unwrap_or_default())))}
            Border{is_visible:recipient["role"].as_str()==Some("signers"),{caption(format!("{field_count} signing fields · Review final placement in DocuSign"))}}
        }}
    }).collect::<Vec<_>>();
    rsx! {StackPanel{spacing:16.0,
        {section_header("Request signatures","Prepare your document and recipients, review the signing fields, then send through DocuSign.")}
        Expander{name:"signing-account-section",AutomationProperties.name:Some("DocuSign account".into()),header:expander_heading(if connected{"DocuSign account · Connected"}else{"Connect your DocuSign account"},"connect"),is_expanded:!connected,
            horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
            StackPanel{spacing:12.0,margin:(0.0,12.0),{connection(&signing,available)}}
        }
        Border{is_visible:!string(&signing,"status").is_empty(),{caption(string(&signing,"status"))}}
        Border{is_visible:connected,
            StackPanel{spacing:14.0,
                {rule()}
                Expander{name:"signing-create-section",AutomationProperties.name:Some("1. Prepare an agreement".into()),header:expander_heading("1. Prepare an agreement","sign"),is_expanded:envelopes.is_empty(),
                    horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                    StackPanel{spacing:10.0,margin:(0.0,10.0),is_enabled:available,
                        {caption("Attach the current PDF, choose recipients and their signing order, then create a draft for review.")}
                        Border{is_visible:!has_pages,{caption("Open or create a document to attach its PDF.")}}
                        {input(draft,"Subject (optional)","subject")}
                        {multiline(draft,"Message (optional)","message")}
                        {composer::panel(&signing["composer"],available,has_pages)}
                        {panel_button("signing-draft","Create DocuSign draft","sign",can_create,true,||command("signing-draft"))}
                    }
                }
                {section_header("Agreements","Choose an envelope to review its fields, track delivery or download the completed PDF.")}
                {panel_button("signing-refresh","Refresh envelopes","refresh",available,false,||command("signing-refresh"))}
                Border{is_visible:envelopes.is_empty(),{caption("No recent envelopes. Create a draft to begin.")}}
                Border{is_visible:!envelopes.is_empty(),
                    {if choices.is_empty() { Element::Empty } else { combo_box().name("signing-envelope").automation_properties_name(Some("Envelope to manage".into()))
                        .min_height(44.0).horizontal_alignment(HorizontalAlignment::Stretch).is_enabled(available)
                        .selected_index(selected_index)
                        .on_changed(SelectingItemsControl::selected_index_property(),move |index|{
                            if let Some(id)=ids.get(*index as usize) {
                                if crate::snapshot().signing["selectedEnvelopeId"].as_str()!=Some(id.as_str()) {
                                    reviewed.set(None);
                                    dispatch(json!({"type":"signing-select","id":id}));
                                }
                            }
                        }).children(choices).into_element()}}
                }
                Border{is_visible:envelope.is_some(),
                    StackPanel{spacing:12.0,
                        {surface(rsx! {StackPanel{spacing:6.0,
                            TextBlock{text:envelope.map(|item|string(item,"subject")).unwrap_or_default(),font_size:14.0,font_weight:FontWeight::SemiBold,text_wrapping:TextWrapping::Wrap}
                            {caption(format!("Status: {}",status_label(status)))}
                        }},12.0)}
                        Border{is_visible:is_draft,
                            StackPanel{spacing:10.0,
                                {icon_heading("2. Prepare signing fields","forms")}
                                {caption("Open the agreement in DocuSign to place fields and review the signing order.")}
                                {panel_button("signing-prepare","Prepare signing fields","forms",available&&is_draft,false,||command("signing-prepare"))}
                            }
                        }
                        Expander{name:"signing-recipients-section",AutomationProperties.name:Some("Envelope recipients".into()),header:expander_heading("Envelope recipients","sign"),is_expanded:true,
                            horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                            StackPanel{spacing:12.0,margin:(0.0,10.0),
                                {recipient_rows}
                                Border{is_visible:recipients.is_empty(),{caption("Refresh this envelope to load its current recipients before sending.")}}
                                {panel_button("signing-review-refresh","Refresh current envelope","refresh",available&&envelope.is_some(),false,move ||{
                                    reviewed.set(None);
                                    dispatch(json!({"type":"signing-select","id":crate::snapshot().signing["selectedEnvelopeId"]}));
                                })}
                            }
                        }
                        Border{is_visible:is_draft,
                            StackPanel{spacing:10.0,
                                {icon_heading("3. Review and send","send")}
                                {check_box().name("signing-review-confirmation")
                                    .automation_properties_name(Some("I reviewed these recipients and signing fields".into()))
                                    .min_height(44.0).is_enabled(available&&fingerprint.is_some()).is_checked(Some(accepted))
                                    .on_changed(ToggleButton::is_checked_property(),move |value|{
                                        reviewed.set(if value.unwrap_or(false){review_fingerprint(&crate::snapshot().signing)}else{None});
                                    }).child(text_block().text("I reviewed these recipients and signing fields.").text_wrapping(TextWrapping::Wrap)).into_element()}
                                {panel_button("signing-send","Send selected draft","send",can_send,true,move ||{
                                    let current=crate::snapshot();
                                    let acknowledgement=reviewed.get_untracked();
                                    if send_allowed(&current.signing,current.busy,acknowledgement.as_deref()) {
                                        reviewed.set(None);
                                        dispatch(json!({"type":"signing-send",
                                            "id":current.signing["selectedEnvelopeId"],
                                            "reviewedRecipients":current.signing["selectedRecipients"],
                                            "reviewedSubject":selected(&current.signing).map(|item|string(item,"subject")).unwrap_or_default(),
                                        }));
                                    }
                                })}
                            }
                        }
                        {action_grid([
                            panel_button("signing-download","Download PDF","export",available&&envelope.is_some(),false,||command("signing-download")),
                            if completed{panel_button("signing-certificate","Completion certificate","certificate",available,false,||command("signing-certificate"))}else{Element::Empty}
                        ],2)}
                        Expander{name:"signing-manage-section",AutomationProperties.name:Some("Manage delivery".into()),header:expander_heading("Manage delivery","send"),is_visible:active,
                            horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                            StackPanel{spacing:10.0,margin:(0.0,10.0),is_enabled:available,
                                {action_grid([
                                    panel_button("signing-correct","Correct envelope","edit",available&&active,false,||command("signing-correct")),
                                    panel_button("signing-resend","Resend notification","send",available&&active,false,||command("signing-resend"))
                                ],2)}
                                {rule()}
                                {multiline(draft,"Reason to void envelope","voidReason")}
                                {caption("Voiding ends this signing request and notifies its recipients with your reason.")}
                                {panel_button("signing-void","Void selected envelope","close",available&&active&&!string(draft,"voidReason").trim().is_empty(),false,||command("signing-void"))}
                            }
                        }
                    }
                }
            }
        }
        {operations::panel(&signing["operations"],available)}
    }}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> Value {
        json!({
            "connected":true,"environment":"demo","accountId":"account-1",
            "selectedEnvelopeId":"envelope-1",
            "envelopes":[{"envelopeId":"envelope-1","subject":"Agreement","status":"created"}],
            "selectedRecipients":[{"name":"Recipient","email":"recipient@example.test","status":"created","routingOrder":1}],
        })
    }

    #[test]
    fn send_requires_loaded_current_recipients_and_explicit_review() {
        let mut signing = draft();
        let acknowledgement = review_fingerprint(&signing).unwrap();
        assert!(!send_allowed(&signing, false, None));
        assert!(send_allowed(&signing, false, Some(&acknowledgement)));
        assert!(!send_allowed(&signing, true, Some(&acknowledgement)));
        signing["selectedRecipients"] = json!([]);
        assert!(!send_allowed(&signing, false, Some(&acknowledgement)));
        signing["connected"] = json!(false);
        assert!(!send_allowed(&signing, false, Some(&acknowledgement)));
    }

    #[test]
    fn review_is_invalidated_by_account_envelope_or_recipient_changes() {
        let original = draft();
        let acknowledgement = review_fingerprint(&original).unwrap();
        for (key, value) in [
            ("accountId", "another-account"),
            ("environment", "production"),
            ("selectedEnvelopeId", "another-envelope"),
        ] {
            let mut changed = original.clone();
            changed[key] = json!(value);
            assert!(!send_allowed(&changed, false, Some(&acknowledgement)));
        }
        let mut changed = original.clone();
        changed["selectedRecipients"][0]["email"] = json!("different@example.test");
        assert!(!send_allowed(&changed, false, Some(&acknowledgement)));
        changed = original.clone();
        changed["envelopes"][0]["subject"] = json!("Different agreement");
        assert!(!send_allowed(&changed, false, Some(&acknowledgement)));
        changed = original;
        changed["envelopes"][0]["status"] = json!("sent");
        assert!(!send_allowed(&changed, false, Some(&acknowledgement)));
    }
}
