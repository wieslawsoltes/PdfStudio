//! Opt-in, catalog-driven service access under the existing E-sign workflow.
use super::{flag, items, string};
use crate::{command, dispatch, widgets::*};
use ferroui_base::layout::HorizontalAlignment;
use ferroui_base::media::TextWrapping;
use ferroui_controls::{primitives::SelectingItemsControl, TextBox};
use ferroui_view::prelude::*;
use serde_json::{json, Value};

fn option(key: &'static str, value: &str) {
    if crate::snapshot().signing["operations"]["draft"][key].as_str() != Some(value) {
        dispatch(json!({"type":"signing-ops-option","key":key,"value":value}));
    }
}
fn input(draft: &Value, label: &'static str, key: &'static str) -> Element {
    field(
        label,
        format!("signing-ops-{key}"),
        string(draft, key),
        move |value| option(key, value),
    )
}
fn select(
    draft: &Value,
    label: &'static str,
    key: &'static str,
    values: &'static [(&'static str, &'static str)],
) -> Element {
    select_field(
        label,
        format!("signing-ops-{key}"),
        values,
        &string(draft, key),
        move |value| option(key, value),
    )
}
fn text_area(name: &str, label: &'static str, value: String, read_only: bool) -> Element {
    let mut control = text_box()
        .name(name)
        .automation_properties_name(Some(label.into()))
        .min_width(0.0)
        .text(value)
        .accepts_return(true)
        .text_wrapping(TextWrapping::Wrap)
        .min_height(120.0)
        .max_height(260.0)
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .is_read_only(read_only);
    if !read_only {
        control = control.on_changed(TextBox::text_property(), |value| {
            option("bodyText", value.as_deref().unwrap_or_default())
        });
    }
    control.into_element()
}
fn pager(key: &'static str, page: usize, total: usize) -> Element {
    if total <= 12 {
        return Element::Empty;
    }
    panel_action_rows([
        panel_button(
            format!("signing-ops-{key}-previous"),
            "Previous",
            "back",
            page > 0,
            false,
            move || option(key, &page.saturating_sub(1).to_string()),
        ),
        panel_button(
            format!("signing-ops-{key}-next"),
            "Next",
            "forward",
            (page + 1) * 12 < total,
            false,
            move || option(key, &(page + 1).to_string()),
        ),
    ])
}
fn parameters(selected: &Value, draft: &Value, location: &'static str) -> Element {
    let controls=items(&selected["parameters"]).iter().filter(|parameter|parameter["in"].as_str()==Some(location)&&parameter["name"].as_str()!=Some("accountId")).map(|parameter| {
        let name=string(parameter,"name");let label=format!("{}{}",name,if flag(parameter,"required"){" · required"}else{""});
        let value=draft[location][&name].as_str().unwrap_or_default().to_owned();
        labeled_control(label.clone(),
            text_box().name(format!("signing-ops-{location}-{name}")).automation_properties_name(Some(label))
                .text(value).min_width(0.0).min_height(44.0).horizontal_alignment(HorizontalAlignment::Stretch)
                .on_changed(TextBox::text_property(),move|value| {
                    let value=value.as_deref().unwrap_or_default();
                    if crate::snapshot().signing["operations"]["draft"][location][&name].as_str()!=Some(value) {
                        dispatch(json!({"type":"signing-ops-parameter","location":location,"name":name,"value":value}));
                    }
                }).into_element(),
        )
    }).collect::<Vec<_>>();
    if controls.is_empty() {
        return caption("No additional parameters.");
    }
    field_grid(controls, 2)
}

pub(super) fn panel(state: &Value, available: bool) -> Element {
    let draft = &state["draft"];
    let selected = &state["selected"];
    let preview = &state["preview"];
    let result = &state["result"];
    let connected = flag(state, "connected");
    let busy = flag(state, "busy");
    let editable = available && !busy;
    let selected_id = string(draft, "operationId");
    let page = state["page"].as_u64().unwrap_or(0) as usize;
    let total = state["total"].as_u64().unwrap_or(0) as usize;
    let current_group = string(draft, "group");
    let groups = std::iter::once((String::new(), "All service groups".to_owned()))
        .chain(items(&state["groups"]).iter().map(|group| {
            (
                string(group, "name"),
                format!(
                    "{} ({})",
                    string(group, "label"),
                    group["count"].as_u64().unwrap_or(0)
                ),
            )
        }))
        .collect::<Vec<_>>();
    let group_index = groups
        .iter()
        .position(|(name, _)| name == &current_group)
        .unwrap_or(0) as i32;
    let group_choices = groups
        .iter()
        .map(|(_, label)| combo_box_item().child(label.clone()).into_element())
        .collect::<Vec<_>>();
    let operations=items(&state["operations"]).iter().map(|operation| {
        let id=string(operation,"id");let active=id==selected_id;let method=string(operation,"method");
        rsx! {StackPanel{spacing:3.0,
            {panel_button(format!("signing-ops-operation-{id}"),format!("{method} · {}",string(operation,"label")),if flag(operation,"writes"){"edit"}else{"view"},editable,active,move||dispatch(json!({"type":"signing-ops-select","id":id})))}
            {caption(string(operation,"path"))}
        }}
    }).collect::<Vec<_>>();
    let files=items(&state["files"]).iter().map(|file| {
        let id=string(file,"id");
        rsx! {StackPanel{spacing:4.0,
            {caption(format!("{} · {} bytes · field {}",string(file,"name"),file["size"].as_u64().unwrap_or(0),string(file,"field")))}
            {caption(format!("SHA-256 {}",string(file,"sha256")))}
            {panel_button(format!("signing-ops-file-remove-{id}"),"Remove attached file","delete",editable,false,move||dispatch(json!({"type":"signing-ops-file-remove","id":id})))}
        }}
    }).collect::<Vec<_>>();
    let schema_fields = items(&selected["schemaFields"])
        .iter()
        .map(|field| {
            let name = string(field, "name");
            panel_button(
                format!("signing-ops-schema-{name}"),
                format!(
                    "{} · {}{}",
                    name,
                    string(field, "type"),
                    if flag(field, "required") {
                        " · required"
                    } else {
                        ""
                    }
                ),
                "add",
                editable,
                false,
                move || dispatch(json!({"type":"signing-ops-schema-insert","name":name})),
            )
        })
        .collect::<Vec<_>>();
    let body_mode = string(draft, "bodyMode");
    let has_selected = !selected.is_null();
    let has_preview = !preview.is_null();
    rsx! {Expander{name:"signing-service-tools",AutomationProperties.name:Some("Account & service tools".into()),header:expander_heading("Account & service tools","settings"),is_expanded:false,
        horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
        StackPanel{spacing:12.0,margin:(0.0,12.0),
            {caption(format!("{} operations from the pinned eSignature {} catalog. Choose a task and prepare a request before executing it.",state["catalogCount"].as_u64().unwrap_or(0),string(state,"catalogVersion")))}
            {caption("Availability depends on the connected account’s permissions and enabled DocuSign features.")}
            Border{is_visible:!connected,{caption("Connect an account above to preview and execute requests. The service catalog is available to browse now.")}}
            {input(draft,"Find a service operation","search")}
            {combo_box().name("signing-ops-group").automation_properties_name(Some("Service group".into())).min_height(44.0).is_enabled(editable)
                .horizontal_alignment(HorizontalAlignment::Stretch).selected_index(group_index)
                .on_changed(SelectingItemsControl::selected_index_property(),move|index|if let Some((name,_))=groups.get(*index as usize){option("group",name);})
                .children(group_choices).into_element()}
            {select(draft,"Operation access","access",&[("all","All operations"),("read","Read requests"),("write","Account changes")])}
            {caption(format!("{total} matching operations · page {}",page+1))}
            {operations}{pager("listPage",page,total)}
            Border{is_visible:has_selected,
                StackPanel{spacing:10.0,is_enabled:editable,
                    {rule()}{icon_heading(string(selected,"label"),if flag(selected,"writes"){"edit"}else{"view"})}
                    {caption(format!("{} {}",string(selected,"method"),string(selected,"path")))}
                    {caption(if flag(selected,"writes"){ "This operation can change account data, agreements or delivery. Review its complete request before executing." }else{ "This is a read request." })}
                    {caption(format!("Connected account: {} · {}",string(state,"accountName"),string(state,"accountId")))}
                    {parameters(selected,draft,"path")}
                    Expander{name:"signing-ops-query",AutomationProperties.name:Some("Query parameters".into()),header:expander_heading("Query parameters","settings"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                        StackPanel{spacing:10.0,margin:(0.0,10.0),{parameters(selected,draft,"query")}}
                    }
                    Expander{name:"signing-ops-body",AutomationProperties.name:Some("Request body & files".into()),header:expander_heading("Request body & files","document"),is_expanded:body_mode!="none",horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                        StackPanel{spacing:10.0,margin:(0.0,10.0),
                            {select(draft,"Request body","bodyMode",&[("none","No body"),("json","JSON"),("binary","Binary file"),("multipart","Multipart form")])}
                            Border{is_visible:body_mode=="json"||body_mode=="multipart",
                                StackPanel{spacing:6.0,
                                    {caption(if body_mode=="multipart"{"Multipart text parts: JSON object mapping field names to literal values. Attach file parts separately."}else{"Request JSON. Insert schema properties below as a starting point, then supply their values."})}
                                    {text_area("signing-ops-bodyText","Request body",string(draft,"bodyText"),false)}
                                }
                            }
                            Border{is_visible:body_mode=="binary",{input(draft,"Content type","contentType")}}
                            Border{is_visible:body_mode=="binary"||body_mode=="multipart",
                                StackPanel{spacing:8.0,
                                    Border{is_visible:body_mode=="multipart",{input(draft,"File part name","fileField")}}
                                    {panel_button("signing-ops-file","Attach file…","import",editable,false,||command("signing-ops-file"))}
                                    {files}{caption("Up to eight files, 32 MB total. Binary requests use one file.")}
                                }
                            }
                            Expander{name:"signing-ops-schema",AutomationProperties.name:Some("Request schema properties".into()),header:expander_heading("Request schema properties","info"),is_visible:body_mode=="json"&&!string(selected,"schemaName").is_empty(),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                                StackPanel{spacing:8.0,margin:(0.0,10.0),
                                    {caption(string(selected,"schemaName"))}{input(draft,"Find a request property","schemaSearch")}
                                    {schema_fields}{pager("schemaPage",selected["schemaPage"].as_u64().unwrap_or(0) as usize,selected["schemaTotal"].as_u64().unwrap_or(0) as usize)}
                                }
                            }
                        }
                    }
                    {select(draft,"Response format","responseType",&[("json","JSON response"),("bytes","Downloadable binary response")])}
                    {panel_button("signing-ops-preview","Prepare request preview","view",editable&&connected&&flag(state,"available"),true,||command("signing-ops-preview"))}
                }
            }
            Border{is_visible:has_preview,
                StackPanel{spacing:8.0,
                    {icon_heading("Prepared request","checklist")}
                    {caption(format!("{} · {} · {}",string(preview,"environment"),string(preview,"accountName"),string(preview,"accountId")))}
                    {caption(format!("{} {}",string(preview,"method"),string(preview,"url")))}
                    {caption(format!("{} payload bytes · {}",preview["bodyBytes"].as_u64().unwrap_or(0),string(preview,"contentType")))}
                    {text_area("signing-ops-request-preview","Prepared request body",string(preview,"bodyPreview"),true)}
                    Border{is_visible:flag(preview,"bodyPreviewTruncated"),{caption("Preview shortened. The complete request body remains in the editor above; changing it requires a new preview.")}}
                    {panel_button("signing-ops-execute",if flag(preview,"writes"){"Execute account change"}else{"Run read request"},if flag(preview,"writes"){"edit"}else{"view"},editable&&connected,true,||{
                        let current=crate::snapshot();dispatch(json!({"type":"signing-ops-execute","id":current.signing["operations"]["preview"]["id"]}));
                    })}
                }
            }
            Border{is_visible:busy,
                StackPanel{spacing:8.0,{caption("Service request in progress…")}
                    {panel_button("signing-ops-cancel","Cancel request","close",busy,false,||command("signing-ops-cancel"))}
                }
            }
            Border{is_visible:!string(state,"status").is_empty(),{caption(string(state,"status"))}}
            Border{is_visible:!string(state,"error").is_empty(),{caption(string(state,"error"))}}
            Border{is_visible:!result.is_null(),
                StackPanel{spacing:8.0,
                    {icon_heading("Service result","document")}
                    {caption(format!("{} · {} bytes",string(result,"filename"),result["size"].as_u64().unwrap_or(0)))}
                    {text_area("signing-ops-result","Service response",string(result,"preview"),true)}
                    {caption("The display is bounded and redacts credential fields. Download saves the complete response. Results remain in this session until cleared or the account changes.")}
                    {panel_action_rows([
                        panel_button("signing-ops-download","Download result","export",editable,false,||command("signing-ops-download")),
                        panel_button("signing-ops-clear","Clear result","close",editable,false,||command("signing-ops-clear")),
                    ])}
                }
            }
        }
    }}
}
