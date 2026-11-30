//! One recipient and one field editor at a time keeps agreement preparation
//! usable in a narrow drawer. All controls inherit the current WinUI theme.

use super::{flag, items, string};
use crate::{command, dispatch, widgets::*};
use ferroui_base::layout::HorizontalAlignment;
use ferroui_base::media::TextWrapping;
use ferroui_controls::primitives::{SelectingItemsControl, ToggleButton};
use ferroui_view::prelude::*;
use serde_json::{json, Value};

const FIELD_KINDS: &[(&str, &str)] = &[
    ("signature", "Signature"),
    ("initials", "Initials"),
    ("dateSigned", "Date signed"),
    ("name", "Signer name"),
    ("email", "Signer email"),
    ("text", "Text"),
    ("checkbox", "Checkbox"),
    ("company", "Company"),
    ("title", "Title"),
];

fn recipient_option(id: &str, key: &str, value: &str) {
    let current = crate::snapshot();
    if items(&current.signing["composer"]["recipients"])
        .iter()
        .find(|item| item["recipientId"].as_str() == Some(id))
        .is_some_and(|item| item[key].as_str() != Some(value))
    {
        dispatch(json!({"type":"signing-recipient-option","id":id,"key":key,"value":value}));
    }
}

fn recipient_input(recipient: &Value, label: &'static str, key: &'static str) -> Element {
    let id = string(recipient, "recipientId");
    field(
        label,
        format!("signing-compose-recipient-{id}-{key}"),
        string(recipient, key),
        move |value| recipient_option(&id, key, value),
    )
}

fn field_option(recipient_id: &str, id: &str, key: &str, value: Value) {
    let current = crate::snapshot();
    let recipient = items(&current.signing["composer"]["recipients"])
        .iter()
        .find(|item| item["recipientId"].as_str() == Some(recipient_id));
    if recipient
        .and_then(|item| {
            items(&item["fields"])
                .iter()
                .find(|field| field["id"].as_str() == Some(id))
        })
        .is_some_and(|field| field[key] != value)
    {
        dispatch(
            json!({"type":"signing-field-option","recipientId":recipient_id,"id":id,"key":key,"value":value}),
        );
    }
}

fn field_input(recipient: &str, value: &Value, label: &'static str, key: &'static str) -> Element {
    let id = string(value, "id");
    let recipient = recipient.to_owned();
    field(
        label,
        format!("signing-compose-field-{id}-{key}"),
        string(value, key),
        move |value| field_option(&recipient, &id, key, json!(value)),
    )
}

fn field_choice(
    recipient: &str,
    value: &Value,
    label: &'static str,
    key: &'static str,
    choices: &'static [(&'static str, &'static str)],
) -> Element {
    let id = string(value, "id");
    let recipient = recipient.to_owned();
    select_field(
        label,
        format!("signing-compose-field-{id}-{key}"),
        choices,
        value[key].as_str().unwrap_or_default(),
        move |value| field_option(&recipient, &id, key, json!(value)),
    )
}

fn field_editor(recipient_id: &str, value: &Value) -> Element {
    let page_placement = value["placement"].as_str() != Some("anchor");
    let kind = value["kind"].as_str().unwrap_or("signature");
    let variable = matches!(
        kind,
        "signature" | "initials" | "text" | "checkbox" | "company" | "title"
    );
    let editable = matches!(kind, "text" | "company" | "title");
    let id = string(value, "id");
    let recipient = recipient_id.to_owned();
    rsx! {StackPanel{spacing:10.0,
        {field_choice(recipient_id,value,"Field type","kind",FIELD_KINDS)}
        {field_input(recipient_id,value,"Field label (optional)","label")}
        Border{is_visible:variable,
            {check_box().name(format!("signing-compose-field-{id}-required"))
                .automation_properties_name(Some("Required signing field".into()))
                .min_height(44.0).is_checked(Some(flag(value,"required")))
                .on_changed(ToggleButton::is_checked_property(),move |checked|
                    field_option(&recipient,&id,"required",json!(checked.unwrap_or(false))))
                .child("Required field").into_element()}
        }
        {field_choice(recipient_id,value,"Placement","placement",&[("page","Page coordinates"),("anchor","Find text in the PDF")])}
        Border{is_visible:page_placement,StackPanel{spacing:8.0,
            {caption("Positions are in PDF points (72 per inch), from the top-left of the exported page.")}
            {field_input(recipient_id,value,"Page number","page")}
            {field_grid([
                field_input(recipient_id,value,"X position","x"),
                field_input(recipient_id,value,"Y position","y")
            ],2)}
            Expander{name:"signing-compose-field-size",AutomationProperties.name:Some("Field size".into()),header:expander_heading("Field size","crop"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                StackPanel{spacing:8.0,margin:(0.0,8.0),
                    {field_grid([
                        field_input(recipient_id,value,"Width (optional)","width"),
                        field_input(recipient_id,value,"Height (optional)","height")
                    ],2)}
                }
            }
        }}
        Border{is_visible:!page_placement,StackPanel{spacing:8.0,
            {caption("The anchor must exist as searchable PDF text. Offsets are in PDF points; negative values move left or up.")}
            {field_input(recipient_id,value,"Anchor text","anchor")}
            {field_grid([
                field_input(recipient_id,value,"Horizontal offset","xOffset"),
                field_input(recipient_id,value,"Vertical offset","yOffset")
            ],2)}
        }}
        {if editable {
            field_input(recipient_id,value,"Initial value (optional)","value")
        } else if kind=="checkbox" {
            field_choice(recipient_id,value,"Initial selection","value",&[("","Provider default"),("true","Checked"),("false","Unchecked")])
        } else { Element::Empty }}
    }}
}

fn fields(composer: &Value, recipient: &Value, available: bool, has_pages: bool) -> Element {
    let fields = items(&recipient["fields"]);
    let selected = fields
        .iter()
        .position(|field| field["id"] == composer["selectedFieldId"]);
    let remove_id = selected.map(|index| string(&fields[index], "id"));
    let remove_recipient = string(recipient, "recipientId");
    let ids = fields
        .iter()
        .map(|field| string(field, "id"))
        .collect::<Vec<_>>();
    let choices = fields
        .iter()
        .map(|field| {
            let kind = FIELD_KINDS
                .iter()
                .find(|(kind, _)| Some(*kind) == field["kind"].as_str())
                .map_or("Field", |(_, label)| *label);
            let label = string(field, "label");
            let location = if field["placement"].as_str() == Some("anchor") {
                "Anchor".to_owned()
            } else {
                format!("Page {}", string(field, "page"))
            };
            combo_box_item()
                .child(format!(
                    "{} · {location}",
                    if label.is_empty() {
                        kind.to_owned()
                    } else {
                        label
                    }
                ))
                .into_element()
        })
        .collect::<Vec<_>>();
    rsx! {Expander{name:"signing-compose-fields",AutomationProperties.name:Some("Signing fields".into()),header:expander_heading(format!("Signing fields ({})",fields.len()),"forms"),
        horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
        StackPanel{spacing:10.0,margin:(0.0,10.0),is_enabled:available,
            {caption("Add fields here or place them visually in DocuSign after creating the draft. Review final placement before sending.")}
            {if choices.is_empty(){Element::Empty}else{combo_box().name("signing-compose-field").automation_properties_name(Some("Signing field to edit".into()))
                .min_height(44.0).horizontal_alignment(HorizontalAlignment::Stretch).selected_index(selected.map_or(-1,|index|index as i32))
                .on_changed(SelectingItemsControl::selected_index_property(),move |index|{
                    if let Some(id)=ids.get(*index as usize){
                        if crate::snapshot().signing["composer"]["selectedFieldId"].as_str()!=Some(id.as_str()){
                            dispatch(json!({"type":"signing-field-select","id":id}));
                        }
                    }
                }).children(choices).into_element()}}
            {action_grid([
                panel_button("signing-field-add","Add field","add",available&&has_pages,false,||command("signing-field-add")),
                panel_button("signing-field-remove","Remove field","delete",available&&remove_id.is_some(),false,move ||{
                    if let Some(id)=&remove_id{
                        dispatch(json!({"type":"signing-field-remove","recipientId":remove_recipient,"id":id}));
                    }
                })
            ],2)}
            {selected.map_or(Element::Empty,|index|field_editor(&string(recipient,"recipientId"),&fields[index]))}
        }
    }}
}

pub(super) fn panel(composer: &Value, available: bool, has_pages: bool) -> Element {
    let recipients = items(&composer["recipients"]);
    let selected = recipients
        .iter()
        .position(|recipient| recipient["recipientId"] == composer["selectedRecipientId"]);
    let remove_id = selected.map(|index| string(&recipients[index], "recipientId"));
    let ids = recipients
        .iter()
        .map(|recipient| string(recipient, "recipientId"))
        .collect::<Vec<_>>();
    let choices = recipients
        .iter()
        .enumerate()
        .map(|(index, recipient)| {
            let name = string(recipient, "name");
            combo_box_item()
                .child(format!(
                    "{} · Order {}",
                    if name.is_empty() {
                        format!("Recipient {}", index + 1)
                    } else {
                        name
                    },
                    string(recipient, "routingOrder")
                ))
                .into_element()
        })
        .collect::<Vec<_>>();
    let editor = selected.map_or(Element::Empty,|index| {
        let recipient=&recipients[index];
        let id=string(recipient,"recipientId");
        rsx! {StackPanel{spacing:10.0,
            {recipient_input(recipient,"Recipient name","name")}
            {recipient_input(recipient,"Recipient email","email")}
            {select_field("Recipient role","signing-compose-role",&[("signer","Needs to sign"),("carbonCopy","Receives a copy"),("certifiedDelivery","Needs to view")],recipient["role"].as_str().unwrap_or("signer"),move |value|recipient_option(&id,"role",value))}
            {recipient_input(recipient,"Signing order","routingOrder")}
            {caption("Recipients with the same order act in parallel. Higher orders follow after earlier recipients finish.")}
            Border{is_visible:recipient["role"].as_str()==Some("signer"),{fields(composer,recipient,available,has_pages)}}
        }}
    });
    rsx! {StackPanel{spacing:10.0,is_enabled:available,
        {icon_heading(format!("Recipients ({})",recipients.len()),"comments")}
        {if choices.is_empty(){Element::Empty}else{combo_box().name("signing-compose-recipient").automation_properties_name(Some("Recipient to edit".into()))
            .min_height(44.0).horizontal_alignment(HorizontalAlignment::Stretch).selected_index(selected.map_or(-1,|index|index as i32))
            .on_changed(SelectingItemsControl::selected_index_property(),move |index|{
                if let Some(id)=ids.get(*index as usize){
                    if crate::snapshot().signing["composer"]["selectedRecipientId"].as_str()!=Some(id.as_str()){
                        dispatch(json!({"type":"signing-recipient-select","id":id}));
                    }
                }
            }).children(choices).into_element()}}
        {action_grid([
            panel_button("signing-recipient-add","Add recipient","add",available,false,||command("signing-recipient-add")),
            panel_button("signing-recipient-remove","Remove recipient","delete",available&&recipients.len()>1&&remove_id.is_some(),false,move ||{
                if let Some(id)=&remove_id{
                    dispatch(json!({"type":"signing-recipient-remove","id":id}));
                }
            })
        ],2)}
        {editor}
        Border{is_visible:!flag(composer,"canCreate"),
            TextBlock{text:string(composer,"validation"),text_wrapping:TextWrapping::Wrap}
        }
    }}
}
