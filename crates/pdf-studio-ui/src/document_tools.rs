//! Focused document tasks share the same native adaptive inspector. Drafts are
//! transient host state; an explicit action applies one atomic PDF transaction.
use crate::{command, dispatch, state::UiSnapshot, widgets::*};
use ferroui_base::layout::HorizontalAlignment;
use ferroui_base::media::TextWrapping;
use ferroui_controls::{primitives::ToggleButton, TextBox};
use ferroui_view::prelude::*;
use serde_json::{json, Value};

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_owned()
}
fn flag(value: &Value, key: &str) -> bool {
    value[key].as_bool().unwrap_or(false)
}
fn items(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn option(key: &'static str, value: Value) {
    if crate::snapshot().document_tools["draft"][key] != value {
        dispatch(json!({"type":"doc-option","key":key,"value":value}));
    }
}
fn input(draft: &Value, label: &'static str, key: &'static str) -> Element {
    field(label, format!("doc-{key}"), text(draft, key), move |v| {
        option(key, json!(v))
    })
}
fn select(
    draft: &Value,
    label: &'static str,
    key: &'static str,
    choices: &'static [(&'static str, &'static str)],
) -> Element {
    select_field(
        label,
        format!("doc-{key}"),
        choices,
        &text(draft, key),
        move |v| option(key, json!(v)),
    )
}
fn check(draft: &Value, label: &'static str, key: &'static str) -> Element {
    check_box()
        .name(format!("doc-{key}"))
        .automation_properties_name(Some(label.into()))
        .min_height(44.0)
        .is_checked(Some(flag(draft, key)))
        .on_changed(ToggleButton::is_checked_property(), move |v| {
            option(key, json!(v.unwrap_or(false)))
        })
        .child(caption(label))
        .into_element()
}
fn section(title: &'static str, icon: &str, content: Element) -> Element {
    inspector_group(
        format!(
            "doc-section-{}",
            title
                .to_ascii_lowercase()
                .chars()
                .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
                .collect::<String>()
        ),
        title,
        icon,
        content,
    )
}
fn action(name: &'static str, label: &'static str, icon: &str, enabled: bool) -> Element {
    panel_button(name, label, icon, enabled, false, move || command(name))
}
fn header(state: &UiSnapshot, description: &str) -> Element {
    let tools = &state.document_tools;
    let available = flag(tools, "available");
    rsx! {StackPanel{spacing:10.0,
        {caption(description)}
        {items(&tools["data"]["warnings"]).iter().filter_map(Value::as_str).map(caption).collect::<Vec<_>>()}
        {if available {action("doc-tools-inspect",if flag(tools,"loaded"){"Refresh document details"}else{"Inspect PDF"},"refresh",!state.busy)}
        else {action("import","Open PDF","import",!state.busy)}}
        Border{is_visible:flag(tools,"loaded")&&!flag(tools,"editable"),
            {surface(caption("This source is available for inspection. Content editing requires an unsigned PDF with its original page geometry."),10.0)}
        }
    }}
}
fn page_controls(draft: &Value) -> Element {
    rsx! {StackPanel{spacing:8.0,
        {input(draft,"Pages","productionPages")}
        {caption("Leave empty for the current source page, enter 1, 3-5, or all.")}
    }}
}

pub fn production_panel(state: &UiSnapshot) -> Element {
    let tools = &state.document_tools;
    let draft = &tools["draft"];
    let loaded = flag(tools, "loaded") && !state.busy;
    let editable = loaded && flag(tools, "editable");
    let report = &tools["preflight"];
    let findings = items(&report["findings"]);
    let list_page = text(draft, "preflightPage")
        .parse::<usize>()
        .unwrap_or(0)
        .min(findings.len().saturating_sub(1) / 40);
    let rows=findings.iter().skip(list_page*40).take(40).enumerate().map(|(index,item)| {
        let label=format!("{} · {}",text(item,"severity").to_uppercase(),text(item,"code"));
        let page=item["page"].as_u64();
        surface(rsx! {StackPanel{spacing:6.0,
            {heading(label)}
            {caption(text(item,"message"))}
            {if let Some(page)=page {panel_button(format!("doc-finding-page-{index}"),format!("Show page {}",page+1),"pages",!state.busy,false,move || dispatch(json!({"type":"doc-compare-select","page":page})))}else{Element::Empty}}
        }},10.0)
    }).collect::<Vec<_>>();
    let output_intents = items(&tools["data"]["production"]["output_intents"])
        .iter()
        .map(|intent| {
            caption(format!(
                "{} · {} color components",
                text(intent, "identifier"),
                intent["components"].as_i64().unwrap_or(0)
            ))
        })
        .collect::<Vec<_>>();
    rsx! {StackPanel{spacing:14.0,
        {header(state,"Review output readiness, adjust print geometry and remove selected document data.")}
        {icon_heading("Preflight","search")}
        {select(draft,"Checks","preflightProfile",&[("general","General PDF"),("print","Print production"),("archive","Archival prerequisites"),("accessibility","Accessibility prerequisites")])}
        {panel_action_rows([
            action("doc-preflight","Run checks","search",loaded),
            action("doc-preflight-export","Save report","export",!report.is_null()&&!state.busy),
        ])}
        Border{is_visible:!report.is_null(),
            StackPanel{name:"doc-preflight-results",spacing:10.0,
                {heading(format!("{} findings · {} pages checked",findings.len(),report["pages_checked"].as_u64().unwrap_or(0)))}
                {caption(text(report,"scope"))}
                {rows}
                {if findings.len()>40 {panel_action_rows([
                    panel_button("doc-findings-back","Previous findings","previous",list_page>0,false,move || option("preflightPage",json!(list_page.saturating_sub(1).to_string()))),
                    panel_button("doc-findings-next","More findings","next",(list_page+1)*40<findings.len(),false,move || option("preflightPage",json!((list_page+1).to_string()))),
                ])}else{Element::Empty}}
            }
        }
        {section("Page boxes & numbering","pages",rsx!{StackPanel{spacing:10.0,
            {page_controls(draft)}
            {field_grid([
                select(draft,"Box","boxKind",&[("trim","Trim"),("bleed","Bleed"),("crop","Crop"),("art","Art")]),
                input(draft,"Inset (PDF points)","boxInset"),
            ],2)}
            {action("doc-page-boxes","Apply page box","crop",editable)}
            {rule()}
            {select(draft,"Number style","labelStyle",&[("D","1, 2, 3"),("R","I, II, III"),("r","i, ii, iii"),("A","A, B, C"),("a","a, b, c"),("","Prefix only")])}
            {field_grid([input(draft,"Prefix","labelPrefix"),input(draft,"Start number","labelStart")],2)}
            {caption("Starts a numbering range at the first selected page. Existing ranges elsewhere are preserved.")}
            {action("doc-page-labels","Apply page numbering","pages",editable)}
        }})}
        {section("Color output intent","appearance",rsx!{StackPanel{spacing:10.0,
            {caption("Embed the ICC profile supplied by your output provider. The profile describes output intent; this action does not convert existing colors.")}
            {output_intents}
            {action("doc-output-profile","Choose ICC profile","import",editable)}
        }})}
        {section("Print & viewer preferences","settings",rsx!{StackPanel{spacing:10.0,
            {check(draft,"Display document title","displayTitle")}
            {check(draft,"Allow viewer print scaling","printScaling")}
            {select(draft,"Reading direction","readingDirection",&[("L2R","Left to right"),("R2L","Right to left")])}
            {select(draft,"Duplex","duplex",&[("Simplex","One side"),("DuplexFlipLongEdge","Two sides · long edge"),("DuplexFlipShortEdge","Two sides · short edge")])}
            {action("doc-viewer-preferences","Save preferences","save",editable)}
        }})}
        {section("XMP metadata","info",rsx!{StackPanel{spacing:10.0,
            {caption("Edit the XMP XML packet. DTDs and external entities are rejected.")}
            {text_box().name("doc-xmp").automation_properties_name(Some("XMP metadata XML".into()))
                .text(text(draft,"xmp")).accepts_return(true).text_wrapping(TextWrapping::Wrap)
                .min_height(140.0).max_height(280.0)
                .on_changed(TextBox::text_property(),move |v| option("xmp",json!(v.as_deref().unwrap_or_default())))
                .into_element()}
            {action("doc-xmp-apply","Apply XMP","save",editable)}
        }})}
        {section("Remove document data","delete",rsx!{StackPanel{spacing:8.0,
            {caption("Choose exactly what to remove from the current PDF revision. Undo and saved project history still retain earlier versions.")}
            {check(draft,"JavaScript and additional actions","sanitizeJavascript")}
            {check(draft,"External links, launch and submission actions","sanitizeExternal")}
            {check(draft,"Embedded files and collections","sanitizeAttachments")}
            {check(draft,"Document metadata","sanitizeMetadata")}
            {check(draft,"Comments and review markup","sanitizeComments")}
            {check(draft,"Cached thumbnails","sanitizeThumbnails")}
            {check(draft,"Private editing and piece information","sanitizePrivate")}
            {action("doc-sanitize","Remove selected data","delete",editable)}
        }})}
        {section("Optimize PDF","adjust",rsx!{StackPanel{spacing:10.0,
            {caption("Compress unfiltered streams and remove unreachable objects. Existing image resolution and encoded image quality are preserved.")}
            {action("doc-optimize","Optimize document","settings",editable)}
        }})}
    }}
}

pub fn attachments_panel(state: &UiSnapshot) -> Element {
    let tools = &state.document_tools;
    let draft = &tools["draft"];
    let attachments = items(&tools["data"]["production"]["attachments"]);
    let enabled = flag(tools, "editable") && !state.busy;
    let page = text(draft, "attachmentListPage")
        .parse::<usize>()
        .unwrap_or(0)
        .min(attachments.len().saturating_sub(1) / 25);
    let rows=attachments.iter().skip(page*25).take(25).map(|item| {
        let id=text(item,"id"); let selected=text(draft,"attachmentId")==id;
        let select_id=id.clone(); let select_name=text(item,"name"); let extract_id=id.clone(); let delete_id=id.clone();
        surface(rsx!{StackPanel{spacing:8.0,
            {heading(text(item,"name"))}
            {caption(format!("{} · {:.1} KB",text(item,"mime_type"),item["size"].as_u64().unwrap_or(0) as f64/1024.0))}
            {caption(text(item,"description"))}
            {panel_action_rows([
                panel_button(format!("doc-attachment-get-{id}"),"Save file","export",!state.busy,false,move ||dispatch(json!({"type":"doc-attachment-download","id":extract_id}))),
                panel_button(format!("doc-attachment-rename-{id}"),"Rename","rename",enabled,selected,move ||{option("attachmentId",json!(select_id));option("attachmentName",json!(select_name));}),
                panel_button(format!("doc-attachment-remove-{id}"),"Remove","delete",enabled,false,move ||dispatch(json!({"type":"doc-attachment-remove","id":delete_id}))),
            ])}
        }},12.0)
    }).collect::<Vec<_>>();
    let selected = text(draft, "attachmentId");
    let name = text(draft, "attachmentName");
    rsx! {StackPanel{name:"doc-attachments-list",spacing:14.0,
        {header(state,"Manage files embedded in the original PDF.")}
        {action("doc-attachment-add","Add attachment","add",enabled)}
        {caption(format!("{} embedded files",attachments.len()))}
        Border{is_visible:!selected.is_empty(),
            StackPanel{spacing:8.0,
                {input(draft,"Attachment filename","attachmentName")}
                {panel_button("doc-attachment-apply-name","Apply filename","save",enabled&&!name.trim().is_empty(),false,move ||dispatch(json!({"type":"doc-attachment-rename","id":selected,"name":name})))}
            }
        }
        {rows}
        {if attachments.len()>25 {panel_action_rows([
            panel_button("doc-attachment-back","Previous files","previous",page>0,false,move ||option("attachmentListPage",json!(page.saturating_sub(1).to_string()))),
            panel_button("doc-attachment-next","More files","next",(page+1)*25<attachments.len(),false,move ||option("attachmentListPage",json!((page+1).to_string()))),
        ])}else{Element::Empty}}
    }}
}

fn password(state: &UiSnapshot, label: &'static str, key: &'static str) -> Element {
    let epoch = state.document_tools["secretEpoch"].as_u64().unwrap_or(0);
    labeled_control(label,
        text_box().key(format!("secret-{key}-{epoch}")).name(format!("doc-password-{key}"))
            .automation_properties_name(Some(label.into())).password_char('•').text("")
            .min_width(0.0).min_height(44.0).horizontal_alignment(HorizontalAlignment::Stretch)
            .max_length(127).is_enabled(!state.busy)
            .on_changed(TextBox::text_property(),move |value| dispatch(json!({"type":"doc-secret","key":key,"value":value.as_deref().unwrap_or_default()})))
            .into_element(),
    )
}

pub fn protection_panel(state: &UiSnapshot) -> Element {
    let tools = &state.document_tools;
    let draft = &tools["draft"];
    let pending = items(&tools["pendingUnlock"]);
    let open_name = pending.first().map(|v| text(v, "name")).unwrap_or_default();
    rsx! {StackPanel{spacing:14.0,
        Border{is_visible:!pending.is_empty(),
            {surface(rsx!{StackPanel{spacing:10.0,
                {icon_heading("Open protected PDF","shield")}
                {heading(open_name)}
                {caption("Enter the PDF password to create an editable, unencrypted copy in this project. Passwords are used for this operation only.")}
                {password(state,"PDF password","unlock")}
                {panel_action_rows([
                    action("doc-unlock","Open editable copy","open-project",!state.busy),
                    action("doc-unlock-cancel","Cancel import","close",!state.busy),
                ])}
            }},12.0)}
        }
        Border{is_visible:flag(&tools["data"]["document"],"has_signatures"),
            {surface(rsx!{StackPanel{spacing:10.0,
                {icon_heading("Signed document","certificate")}
                {caption("Create an unsigned working copy to edit this PDF. This removes certificate signatures and their widget appearances from the new revision. The original signed source remains available through undo and saved project history.")}
                {action("doc-unsigned-copy","Create unsigned working copy","copy",!state.busy&&flag(tools,"loaded"))}
            }},12.0)}
        }
        {icon_heading("Password protection","shield")}
        {caption("Save the current project as an AES-256 protected PDF. An open password restricts who can read it; a separate owner password controls editing permissions in supporting readers.")}
        {password(state,"Open password (optional)","open")}
        {password(state,"Owner / permissions password","owner")}
        {section("Document permissions","shield",rsx!{StackPanel{spacing:4.0,
            {check(draft,"Print","print")}
            {check(draft,"Print in high quality","highQualityPrint")}
            {check(draft,"Copy content","copy")}
            {check(draft,"Edit content","modify")}
            {check(draft,"Add comments","annotate")}
            {check(draft,"Fill forms","fillForms")}
            {check(draft,"Assemble pages","assemble")}
            {check(draft,"Encrypt metadata","encryptMetadata")}
            {caption("Permission flags are enforced by cooperating PDF readers. Accessibility extraction remains available.")}
        }})}
        {action("doc-protect","Save protected PDF","export",!state.busy&&!state.pages.is_empty()&&!flag(&tools["data"]["document"],"has_signatures"))}
        {rule()}
        {crate::certificate_tools::panel(state)}
    }}
}

pub fn compare_panel(state: &UiSnapshot) -> Element {
    let tools = &state.document_tools;
    let draft = &tools["draft"];
    let report = &tools["comparison"];
    let changes = items(&report["changes"]);
    let page = text(draft, "compareListPage")
        .parse::<usize>()
        .unwrap_or(0)
        .min(changes.len().saturating_sub(1) / 20);
    let rows=changes.iter().skip(page*20).take(20).enumerate().map(|(index,item)| {
        let old=item["before_page"].as_u64(); let new=item["after_page"].as_u64();
        let label=format!("{} · {} → {}",text(item,"kind"),old.map(|p|(p+1).to_string()).unwrap_or_else(||"—".into()),new.map(|p|(p+1).to_string()).unwrap_or_else(||"—".into()));
        surface(rsx!{StackPanel{spacing:8.0,
            {heading(label)}
            {if let Some(old)=old {panel_button(format!("doc-diff-page-{index}"),format!("Show source page {}",old+1),"pages",!state.busy,false,move ||dispatch(json!({"type":"doc-compare-select","page":old})))}else{Element::Empty}}
            {section("Text before & after","compare",rsx!{StackPanel{spacing:8.0,
                {heading("Current PDF")}
                {caption(text(item,"before_text").chars().take(4000).collect::<String>())}
                {rule()}
                {heading("Comparison PDF")}
                {caption(text(item,"after_text").chars().take(4000).collect::<String>())}
            }})}
            {caption(format!("{} current and {} comparison object bounds changed",items(&item["before_bounds"]).len(),items(&item["after_bounds"]).len()))}
        }},12.0)
    }).collect::<Vec<_>>();
    rsx! {StackPanel{spacing:14.0,
        {header(state,"Choose a second PDF to align pages and compare content, resources and annotations.")}
        {panel_action_rows([
            action("doc-compare-open","Choose comparison PDF","import",flag(tools,"loaded")&&!state.busy),
            action("doc-compare-export","Save comparison report","export",!report.is_null()&&!state.busy),
        ])}
        Border{is_visible:!report.is_null(),
            StackPanel{name:"doc-compare-results",spacing:10.0,
                {heading(text(report,"name"))}
                {caption(format!("{} unchanged pages · {} page changes",report["unchanged_pages"].as_u64().unwrap_or(0),changes.len()))}
                {caption(text(report,"scope"))}
                {rows}
                {if changes.len()>20 {panel_action_rows([
                    panel_button("doc-compare-back","Previous changes","previous",page>0,false,move ||option("compareListPage",json!(page.saturating_sub(1).to_string()))),
                    panel_button("doc-compare-next","More changes","next",(page+1)*20<changes.len(),false,move ||option("compareListPage",json!((page+1).to_string()))),
                ])}else{Element::Empty}}
            }
        }
    }}
}

pub fn conversion_panel(state: &UiSnapshot) -> Element {
    let tools = &state.document_tools;
    let draft = &tools["draft"];
    let enabled = flag(tools, "loaded") && !state.busy;
    let preview = &tools["officePreview"];
    let report = &tools["officeReport"];
    let tables = items(&preview["tables"]);
    let selected: Vec<Value> =
        serde_json::from_str(&text(draft, "officeTables")).unwrap_or_default();
    let list_page = text(draft, "officeTablePage")
        .parse::<usize>()
        .unwrap_or(0)
        .min(tables.len().saturating_sub(1) / 20);
    let rows=tables.iter().skip(list_page*20).take(20).enumerate().map(|(index,table)| {
        let page=table["page"].as_u64().unwrap_or(0);let id=text(table,"id");
        let checked=selected.iter().any(|item|item["page"]==table["page"]&&item["id"]==table["id"]);
        let toggle_id=id.clone();
        let sample=items(&table["sample"]).iter().map(|row|items(row).iter().filter_map(Value::as_str).collect::<Vec<_>>().join("  ·  ")).collect::<Vec<_>>().join("\n");
        surface(rsx!{StackPanel{spacing:8.0,
            {heading(format!("Page {} · {} rows × {} columns",page+1,table["rows"].as_u64().unwrap_or(0),table["columns"].as_u64().unwrap_or(0)))}
            {caption(sample)}
            {panel_action_rows([
                panel_button(format!("doc-office-table-{index}"),if checked{"Table selected"}else{"Use as table"},"forms",enabled,checked,move ||dispatch(json!({"type":"doc-office-table-toggle","page":page,"id":toggle_id}))),
                panel_button(format!("doc-office-table-page-{index}"),"Review page","pages",enabled,false,move ||dispatch(json!({"type":"doc-compare-select","page":page}))),
            ])}
            {section("Detection evidence","search",rsx!{StackPanel{spacing:6.0,
                {items(&table["evidence"]).iter().filter_map(Value::as_str).map(caption).collect::<Vec<_>>()}
                {items(&table["limitations"]).iter().filter_map(Value::as_str).map(caption).collect::<Vec<_>>()}
            }})}
        }},12.0)
    }).collect::<Vec<_>>();
    let findings = items(&report["findings"]);
    let report_page = text(draft, "officeReportPage")
        .parse::<usize>()
        .unwrap_or(0)
        .min(findings.len().saturating_sub(1) / 30);
    rsx! {StackPanel{spacing:14.0,
        {header(state,"Create editable Word documents, Excel tables or PowerPoint slides from the source PDF.")}
        {select(draft,"Output format","officeFormat",&[("docx","Word · DOCX"),("xlsx","Excel · XLSX"),("pptx","PowerPoint · PPTX")])}
        {input(draft,"Source PDF pages","officePages")}
        {caption("Use all, a page number, or ranges such as 1, 3-5. Word and PowerPoint preserve editable text; Excel exports the tables you review and select below.")}
        {caption("Office reflows fonts and text. Images, vector artwork and interactive PDF features are listed in the conversion report when they cannot be represented.")}
        {panel_action_rows([
            action("doc-office-preview","Analyze pages","search",enabled),
            action("doc-office-export","Export document","export",enabled&&(text(draft,"officeFormat")!="xlsx"||!selected.is_empty())),
        ])}
        Border{is_visible:!preview.is_null(),StackPanel{name:"doc-office-tables",spacing:10.0,
            {heading(format!("{} text objects · {} proposed tables",preview["text_objects"].as_u64().unwrap_or(0),tables.len()))}
            {caption(format!("{} paint occurrences will be reported as omitted. Select a proposed table only after checking its cells against the PDF.",preview["omitted_objects"].as_u64().unwrap_or(0)))}
            {rows}
            {if tables.len()>20 {panel_action_rows([
                panel_button("doc-office-tables-back","Previous tables","previous",list_page>0,false,move ||option("officeTablePage",json!(list_page.saturating_sub(1).to_string()))),
                panel_button("doc-office-tables-next","More tables","next",(list_page+1)*20<tables.len(),false,move ||option("officeTablePage",json!((list_page+1).to_string()))),
            ])}else{Element::Empty}}
            {items(&preview["warnings"]).iter().take(10).filter_map(Value::as_str).map(caption).collect::<Vec<_>>()}
        }}
        Border{is_visible:!report.is_null(),StackPanel{spacing:10.0,
            {icon_heading("Conversion report","document")}
            {caption(format!("{} pages · {} text objects · {} tables · {} omitted objects",report["pages"].as_u64().unwrap_or(0),report["text_objects"].as_u64().unwrap_or(0),report["tables"].as_u64().unwrap_or(0),report["omitted_objects"].as_u64().unwrap_or(0)))}
            {action("doc-office-report","Save conversion report","export",!state.busy)}
            {findings.iter().skip(report_page*30).take(30).map(|item|surface(rsx!{StackPanel{spacing:4.0,{heading(text(item,"code"))}{caption(text(item,"message"))}}} ,10.0)).collect::<Vec<_>>()}
            {if findings.len()>30 {panel_action_rows([
                panel_button("doc-office-report-back","Previous findings","previous",report_page>0,false,move ||option("officeReportPage",json!(report_page.saturating_sub(1).to_string()))),
                panel_button("doc-office-report-next","More findings","next",(report_page+1)*30<findings.len(),false,move ||option("officeReportPage",json!((report_page+1).to_string()))),
            ])}else{Element::Empty}}
        }}
    }}
}

fn multiline(draft: &Value, label: &'static str, key: &'static str) -> Element {
    labeled_control(
        label,
        text_box()
            .name(format!("doc-{key}"))
            .automation_properties_name(Some(label.into()))
            .text(text(draft, key))
            .accepts_return(true)
            .text_wrapping(TextWrapping::Wrap)
            .min_height(90.0)
            .max_height(200.0)
            .min_width(0.0)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .on_changed(TextBox::text_property(), move |value| {
                option(key, json!(value.as_deref().unwrap_or_default()))
            })
            .into_element(),
    )
}
pub fn forms_advanced_panel(state: &UiSnapshot) -> Element {
    let tools = &state.document_tools;
    let draft = &tools["draft"];
    let forms = &tools["data"]["forms"];
    if forms.is_null() {
        return action(
            "doc-tools-inspect",
            "Load form properties",
            "refresh",
            !state.busy,
        );
    }
    let current = text(&state.pdf_editing["draft"], "fieldName");
    let selected = items(&forms["fields"])
        .iter()
        .find(|item| text(&item["field"], "name") == current);
    let selected_name = current.clone();
    let ready = text(draft, "formField") == current && selected.is_some();
    let enabled = flag(tools, "editable") && !state.busy;
    let field = selected.map(|item| &item["field"]).unwrap_or(&Value::Null);
    let is_text = text(field, "field_type") == "Tx";
    let is_choice = text(field, "field_type") == "Ch";
    let calculations = items(&forms["calculations"]);
    let calculation = calculations
        .iter()
        .find(|item| text(item, "field") == current);
    let xfa = &forms["xfa"];
    let packets=items(&xfa["packets"]).iter().enumerate().map(|(index,packet)|{
        let name=text(packet,"name");
        surface(rsx!{StackPanel{spacing:6.0,
            {heading(format!("{name} · {} bytes",packet["bytes"].as_u64().unwrap_or(0)))}
            {if let Some(error)=packet["error"].as_str(){caption(error)}else{Element::Empty}}
            {panel_button(format!("doc-xfa-packet-{index}"),"Save original packet","export",!state.busy,false,move||dispatch(json!({"type":"doc-xfa-export","index":index})))}
        }},10.0)
    }).collect::<Vec<_>>();
    rsx! {StackPanel{spacing:14.0,
        Border{is_visible:selected.is_some(),StackPanel{spacing:10.0,
            {if !ready {panel_button("doc-form-select","Edit field properties","settings",enabled,false,move||dispatch(json!({"type":"doc-form-select","name":selected_name})))}else{Element::Empty}}
            Border{is_visible:ready,
                {section("Field properties","forms",rsx!{StackPanel{spacing:10.0,is_enabled:enabled,
                    {input(draft,"Field name","formRename")}
                    {panel_action_rows([action("doc-form-rename","Rename field","rename",enabled),action("doc-form-delete","Delete field","delete",enabled)])}
                    {action("doc-form-clear-values","Clear stored values & default","delete",enabled)}
                    {input(draft,"Tooltip & accessible name","formTooltip")}
                    {input(draft,"Data mapping name","formMapping")}
                    {check(draft,"Required","formRequired")}
                    {check(draft,"Read-only","formReadOnly")}
                    {check(draft,"Exclude from data export","formNoExport")}
                    Border{is_visible:is_text,StackPanel{spacing:8.0,
                        {check(draft,"Multiple lines","formMultiline")}
                        {check(draft,"Password display","formPassword")}
                        Border{is_visible:flag(draft,"formPassword"),{caption("Clear stored values and defaults before enabling password display. Password values are transient and cannot be saved into a PDF.")}}
                        {input(draft,"Maximum characters · empty for unlimited","formMaxLength")}
                        Border{is_visible:!flag(draft,"formPassword"),{input(draft,"Default text","formDefaultValue")}}
                        {select(draft,"Text alignment","formAlignment",&[("left","Left"),("center","Center"),("right","Right")])}
                    }}
                    Border{is_visible:is_choice,{multiline(draft,"Choice values and labels","formOptions")}}
                    Border{is_visible:is_text||is_choice,StackPanel{spacing:8.0,
                        {field_grid([input(draft,"Font size (pt)","formFontSize"),input(draft,"Text color (#RRGGBB)","formColor")],2)}
                        {caption("Leave font size and color empty to keep the existing appearance settings.")}
                    }}
                    {action("doc-form-properties","Apply properties","accept",enabled)}
                }})}
            }
            Border{is_visible:ready&&is_text,
                {section("Field calculation","settings",rsx!{StackPanel{spacing:10.0,is_enabled:enabled,
                    {caption(format!("Store the result in {current}. Calculations update after form values are applied."))}
                    {select(draft,"Calculation","formCalculationKind",&[("sum","Sum"),("product","Product"),("minimum","Minimum"),("maximum","Maximum"),("average","Average"),("expression","Arithmetic expression")])}
                    {if text(draft,"formCalculationKind")=="expression" {rsx!{StackPanel{spacing:6.0,
                        {multiline(draft,"Expression","formExpression")}
                        {caption("Example: round([Unit price] * Quantity + Tax, 2). Supports arithmetic, parentheses, sum, product, min, max, average and round.")}
                    }}}else{multiline(draft,"Input field names · one per line","formInputs")}}
                    {input(draft,"Decimal places (0–12)","formPrecision")}
                    {check(draft,"Treat empty input fields as zero","formEmptyZero")}
                    {panel_action_rows([action("doc-form-calculation","Apply calculation","accept",enabled),action("doc-form-calculation-remove","Remove calculation","delete",enabled&&calculation.is_some())])}
                    {if calculation.is_some() {caption(format!("Current calculation: {}",text(draft,"formCurrentRule")))}else{Element::Empty}}
                }})}
            }
        }}
        {section("Form data & reset","forms",rsx!{StackPanel{spacing:10.0,
            {select(draft,"Export / reset scope","formDataScope",&[("all","All fields"),("selected","Selected field")])}
            {select(draft,"Data format","formDataFormat",&[("xfdf","XFDF · XML form values"),("fdf","FDF · PDF form values")])}
            {caption("The scope applies to export and reset. Import updates all matching fields in the selected data file. Passwords, signature values and fields marked NoExport are omitted from exports.")}
            {check(draft,"Ignore unknown imported field names","formDataIgnoreUnknown")}
            {panel_action_rows([
                action("doc-form-data-export","Export field data","export",!state.busy),
                action("doc-form-data-import","Import field data","import",enabled),
                action("doc-form-reset","Reset values to defaults","refresh",enabled),
            ])}
            {caption("Reset and import are undoable. Calculation dependencies are recalculated after all inputs are applied.")}
        }})}
        Border{is_visible:!calculations.is_empty(),StackPanel{spacing:8.0,
            {caption(format!("{} declarative calculations · dependencies are checked for cycles",calculations.len()))}
            {action("doc-form-recalculate","Recalculate all fields","refresh",enabled)}
        }}
        Border{is_visible:flag(xfa,"present"),
            {section("XFA data & native fallback","forms",rsx!{StackPanel{spacing:10.0,
                {caption(if flag(xfa,"dynamic"){"This PDF contains a dynamic XFA template."}else{"This PDF contains XFA packets."})}
                {items(&xfa["limitations"]).iter().filter_map(Value::as_str).map(caption).collect::<Vec<_>>()}
                {caption("Original XML packets remain exportable. Conversion uses existing AcroForm widgets and page appearances; it does not render a new dynamic XFA layout.")}
                {packets}
                {check(draft,"Synchronize matching native field values on import","xfaSynchronize")}
                {panel_action_rows([
                    action("doc-xfa-export","Save datasets XML","export",!state.busy),
                    action("doc-xfa-import","Import datasets XML","import",enabled),
                ])}
                {panel_action_rows([
                    panel_button("doc-xfa-keep","Convert to AcroForm","forms",enabled&&flag(xfa,"can_keep_acroform"),false,||dispatch(json!({"type":"doc-xfa-convert","mode":"keep_acroform"}))),
                    panel_button("doc-xfa-flatten","Flatten native appearances","document",enabled&&flag(xfa,"can_flatten_appearances"),false,||dispatch(json!({"type":"doc-xfa-convert","mode":"flatten_appearances"}))),
                ])}
            }})}
        }
    }}
}
