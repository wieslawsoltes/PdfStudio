//! Shared staged font import for the object inspector and text-story composer.
use crate::{command, dispatch, state::PdfEditingSnapshot, widgets::*};
use ferroui_base::layout::HorizontalAlignment;
use ferroui_controls::primitives::SelectingItemsControl;
use ferroui_view::prelude::*;
use serde_json::{json, Value};

pub(crate) fn import_panel(editing: &PdfEditingSnapshot, enabled: bool) -> Element {
    let pending = &editing["pendingFont"];
    if pending.is_null() {
        return Element::Empty;
    }
    let faces = pending["faces"].as_array().cloned().unwrap_or_default();
    let binding = editing.object_ui_binding(&[]);
    let pending_file = pending["fileName"].clone();
    let pending_format = pending["format"].clone();
    let face_index = pending["faceIndex"].as_u64().unwrap_or(0);
    let selected = faces
        .iter()
        .position(|face| face["index"].as_u64() == Some(face_index))
        .unwrap_or(0);
    let face = faces.get(selected).cloned().unwrap_or(Value::Null);
    let busy = pending["busy"].as_bool().unwrap_or(false);
    let embeddable = face["embeddable"].as_bool().unwrap_or(false);
    let format = match pending["format"].as_str().unwrap_or_default() {
        "collection" => "Font collection",
        "opentype_cff" => "OpenType CFF",
        "truetype" => "TrueType",
        "woff1" => "WOFF",
        "woff2" => "WOFF2",
        _ => "Font file",
    };
    let summary = format!(
        "{} · {} {}",
        format,
        faces.len(),
        if faces.len() == 1 { "face" } else { "faces" }
    );
    let children = faces
        .iter()
        .map(|face| {
            combo_box_item()
                .child(format!(
                    "{} · {}{}{}",
                    face["name"].as_str().unwrap_or("Unnamed face"),
                    face["weight"].as_u64().unwrap_or(400),
                    if face["italic"].as_bool().unwrap_or(false) {
                        " italic"
                    } else {
                        ""
                    },
                    if face["embeddable"].as_bool().unwrap_or(false) {
                        ""
                    } else {
                        " · unavailable"
                    },
                ))
                .into_element()
        })
        .collect::<Vec<_>>();
    let name = editing["draft"]["fontImportName"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let reason = face["reason"].as_str().unwrap_or_default().to_owned();
    let error = pending["error"].as_str().unwrap_or_default().to_owned();
    rsx! {Expander{name:"pdf-font-import-review",AutomationProperties.name:Some("Import font".into()),header:expander_heading("Import font","text"),is_expanded:true,
        horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
        StackPanel{spacing:10.0,margin:(0.0,10.0),
            {icon_heading(summary,"text")}
            {caption(pending["fileName"].as_str().unwrap_or("Font file"))}
            {caption("Choose the actual face to use. Import adds it to this editing session; PDF content changes when you apply the text edit.")}
            {combo_box().name("pdf-font-import-face").automation_properties_name(Some("Font collection face".into()))
                .horizontal_alignment(HorizontalAlignment::Stretch).min_width(0.0).min_height(44.0).is_enabled(enabled&&!busy).selected_index(selected as i32)
                .on_changed(SelectingItemsControl::selected_index_property(),move |index| {
                    let current=crate::snapshot();
                    let pending=&current.pdf_editing["pendingFont"];
                    if !binding.matches(&current.pdf_editing)||pending["faceIndex"].as_u64()!=Some(face_index)
                        ||pending["fileName"]!=pending_file||pending["format"]!=pending_format||pending["faces"].as_array()!=Some(&faces){return;}
                    if let Some(face) = faces.get(*index as usize) {
                        if let Some(index) = face["index"].as_u64() {
                            if pending["faceIndex"].as_u64() != Some(index) {
                                dispatch(json!({"type":"pdf-font-face-select","index":index}));
                            }
                        }
                    }
                }).children(children).into_element()}
            Border{is_enabled:enabled&&!busy,{field("Font library name","pdf-fontImportName",name,|value| {
                if crate::snapshot().pdf_editing["draft"]["fontImportName"].as_str()!=Some(value) {
                    dispatch(json!({"type":"pdf-option","key":"fontImportName","value":value}));
                }
            })}}
            Border{is_visible:!reason.is_empty(),{caption(reason)}}
            Border{is_visible:!error.is_empty(),{caption(error)}}
            Border{is_visible:busy,{caption("Validating and importing the selected face…")}}
            {panel_action_rows([
                panel_button("pdf-font-import","Import selected face","accept",enabled&&!busy&&embeddable,true,||command("pdf-font-import")),
                panel_button("pdf-font-cancel","Cancel import","close",enabled&&!busy,false,||command("pdf-font-cancel")),
            ])}
        }
    }}
}
