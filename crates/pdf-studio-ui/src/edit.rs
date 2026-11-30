//! Original PDF text, page properties and AcroForm tasks. Drafts belong to the host;
//! only an explicit Apply action mutates document content and enters undo history.

use crate::{command, dispatch, state::UiSnapshot, widgets::*};
use ferroui_base::layout::HorizontalAlignment;
use ferroui_base::media::TextWrapping;
use ferroui_controls::primitives::{SelectingItemsControl, ToggleButton};
use ferroui_controls::TextBox;
use ferroui_view::prelude::*;
use serde_json::{json, Value};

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
    let current = crate::snapshot();
    if current.pdf_editing["draft"][key].as_str() != Some(value) {
        dispatch(json!({"type":"pdf-option","key":key,"value":value}));
    }
}

fn input(draft: &Value, label: &'static str, key: &'static str) -> Element {
    field(
        label,
        format!("pdf-{key}"),
        string(draft, key),
        move |value| option(key, value),
    )
}

fn multiline(draft: &Value, label: &'static str, key: &'static str) -> Element {
    labeled_control(
        label,
        text_box()
            .name(format!("pdf-{key}"))
            .automation_properties_name(Some(label.into()))
            .text(string(draft, key))
            .accepts_return(true)
            .min_width(0.0)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .text_wrapping(TextWrapping::Wrap)
            .min_height(88.0)
            .max_height(160.0)
            .on_changed(TextBox::text_property(), move |value| {
                option(key, value.as_deref().unwrap_or_default())
            })
            .into_element(),
    )
}

fn position(draft: &Value) -> Element {
    rsx! {StackPanel{spacing:8.0,
        {field_grid([input(draft,"X position","x"),input(draft,"Y position","y")],2)}
        {caption("Use the original PDF page coordinates. Y increases upward.")}
    }}
}

fn open_pdf() -> Element {
    rsx! {StackPanel{spacing:14.0,
        {icon_heading("Work with an existing PDF","edit")}
        {caption("Open a PDF to edit text, images and graphics, fill form fields, and adjust page properties.")}
        {panel_button("pdf-open","Open PDF","import",true,true,||command("import"))}
    }}
}

fn inspection_header(state: &UiSnapshot, name: &'static str) -> Element {
    let editing = &state.pdf_editing;
    let loaded = flag(editing, "loaded");
    let current = editing["pageIndex"].as_u64().unwrap_or(0) + 1;
    let info = &editing["info"];
    let signed = flag(info, "has_signatures");
    let warnings = items(&info["warnings"])
        .iter()
        .filter_map(Value::as_str)
        .map(caption)
        .collect::<Vec<_>>();
    rsx! {StackPanel{spacing:10.0,
        {caption(if loaded {
            format!("Original PDF · page {current} of {}",items(&info["pages"]).len())
        } else {
            "Inspect this PDF to load its page objects, text and form fields.".to_string()
        })}
        {panel_button(name,if loaded{"Refresh PDF details"}else{"Inspect PDF"},"refresh",!state.busy,!loaded,||command("pdf-inspect"))}
        Border{is_visible:loaded&&!flag(editing,"editable"),
            {surface(caption(if signed {
                "This PDF contains digital signatures. Its content is available for inspection; content changes would invalidate those signatures."
            } else {
                "Restore the original page’s scan settings to edit its PDF content. Use undo to return to the previous appearance."
            }),12.0)}
        }
        Expander{name:format!("{name}-warnings"),AutomationProperties.name:Some("Document notices".into()),header:expander_heading("Document notices","info"),is_visible:!warnings.is_empty(),
            horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
            StackPanel{spacing:8.0,margin:(0.0,10.0),{warnings}}
        }
    }}
}

fn text_runs(state: &UiSnapshot, enabled: bool) -> Element {
    let editing = &state.pdf_editing;
    let draft = &editing["draft"];
    let runs = items(&editing["runs"]);
    let selected = string(draft, "selectedRun");
    let run = runs.iter().find(|run| {
        run["index"]
            .as_u64()
            .is_some_and(|index| index.to_string() == selected)
    });
    let selected_index = runs
        .iter()
        .position(|run| {
            run["index"]
                .as_u64()
                .is_some_and(|index| index.to_string() == selected)
        })
        .map_or(-1, |index| index as i32);
    let choices = runs
        .iter()
        .map(|run| {
            let text = run["text"].as_str().unwrap_or("Text preview unavailable");
            let preview = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let preview = preview.chars().take(100).collect::<String>();
            let label = if flag(run, "editable") {
                preview
            } else {
                format!("{preview} · read-only")
            };
            combo_box_item().child(label).into_element()
        })
        .collect::<Vec<_>>();
    let indices = runs
        .iter()
        .map(|run| run["index"].as_u64().unwrap_or(0))
        .collect::<Vec<_>>();
    let run_binding = editing.object_ui_binding(&["selectedRun"]);
    let can_replace = enabled && run.is_some_and(|run| flag(run, "editable"));
    let reason = run
        .and_then(|run| run["unsupported_reason"].as_str())
        .unwrap_or_default();
    rsx! {StackPanel{spacing:10.0,
        {heading("Edit existing text")}
        {caption(if runs.is_empty(){"No editable text was found on this page. For a scan, use Recognize text to extract its words.".to_string()}else{format!("{} text {} on this page",runs.len(),if runs.len()==1{"segment"}else{"segments"})})}
        Border{is_visible:!runs.is_empty(),
            {if choices.is_empty() { Element::Empty } else { combo_box().name("pdf-text-run").automation_properties_name(Some("Text segment to edit".into()))
                .min_height(44.0).horizontal_alignment(HorizontalAlignment::Stretch)
                .selected_index(selected_index).is_enabled(!state.busy)
                .on_changed(SelectingItemsControl::selected_index_property(),move |index|{
                    if let Some(index)=indices.get(*index as usize) {
                        let current=crate::snapshot();
                        if !run_binding.matches(&current.pdf_editing){return;}
                        if current.pdf_editing["draft"]["selectedRun"].as_str()!=Some(&index.to_string()) {
                            dispatch(json!({"type":"pdf-select-run","index":index}));
                        }
                    }
                }).children(choices).into_element()}}
        }
        Border{is_visible:run.is_some(),
            StackPanel{spacing:10.0,
                Border{is_visible:!reason.is_empty(),{caption(reason)}}
                Border{is_enabled:can_replace,{multiline(draft,"Replacement text","replacement")}}
                {panel_button("pdf-replace-text","Apply text change","accept",can_replace,true,||command("pdf-replace-text"))}
            }
        }
    }}
}

fn image_tools(state: &UiSnapshot, enabled: bool) -> Element {
    if state.tool == "pdf-object" {
        return rsx! {Expander{name:"pdf-images-section",AutomationProperties.name:Some("Add image".into()),header:expander_heading("Add image","image"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
            StackPanel{spacing:10.0,margin:(0.0,10.0),
                {caption("Choose an image to place in the center of this page. Its proportions are preserved; drag it or use Position & size to adjust its placement.")}
                {panel_button("pdf-add-image","Choose image to add…","image",enabled,true,||command("pdf-add-image"))}
            }
        }};
    }
    let editing = &state.pdf_editing;
    let draft = &editing["draft"];
    let images = items(&editing["images"]);
    let selected_name = string(draft, "selectedImage");
    let selected = images
        .iter()
        .find(|image| image["resource_name"].as_str() == Some(selected_name.as_str()));
    let selected_index = images
        .iter()
        .position(|image| image["resource_name"].as_str() == Some(selected_name.as_str()))
        .map_or(-1, |index| index as i32);
    let names = images
        .iter()
        .map(|image| string(image, "resource_name"))
        .collect::<Vec<_>>();
    let image_binding = editing.object_ui_binding(&["selectedImage"]);
    let choices = images
        .iter()
        .map(|image| {
            combo_box_item()
                .child(format!(
                    "{} · {} × {} px",
                    string(image, "resource_name"),
                    image["width"].as_u64().unwrap_or(0),
                    image["height"].as_u64().unwrap_or(0)
                ))
                .into_element()
        })
        .collect::<Vec<_>>();
    let reason = selected
        .and_then(|image| image["unsupported_reason"].as_str())
        .unwrap_or_default();
    let can_replace = enabled
        && selected.is_some_and(|image| image["editable"].as_bool().unwrap_or(true))
        && reason.is_empty();
    rsx! {Expander{name:"pdf-images-section",AutomationProperties.name:Some("Images".into()),header:expander_heading("Images","image"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
        StackPanel{spacing:10.0,margin:(0.0,10.0),
            {caption(if images.is_empty(){"No embedded images were found on this page.".to_string()}else{format!("{} embedded {} on this page",images.len(),if images.len()==1{"image"}else{"images"})})}
            Border{is_visible:!images.is_empty(),
                {if choices.is_empty() { Element::Empty } else { combo_box().name("pdf-image").automation_properties_name(Some("PDF image to replace".into()))
                    .min_height(44.0).horizontal_alignment(HorizontalAlignment::Stretch)
                    .is_enabled(!state.busy).selected_index(selected_index)
                    .on_changed(SelectingItemsControl::selected_index_property(),move |index|{
                        if let Some(name)=names.get(*index as usize) {
                            let current=crate::snapshot();
                            if !image_binding.matches(&current.pdf_editing){return;}
                            if current.pdf_editing["draft"]["selectedImage"].as_str()!=Some(name.as_str()) {
                                dispatch(json!({"type":"pdf-select-image","name":name}));
                            }
                        }
                    }).children(choices).into_element()}}
            }
            Border{is_visible:!reason.is_empty(),{caption(reason)}}
            Border{is_visible:selected.is_some_and(|image|flag(image,"has_soft_mask")),
                {caption("Transparency is preserved when the replacement image includes it.")}
            }
            Border{is_visible:!images.is_empty(),
                {panel_button("pdf-replace-image","Replace selected image…","image",can_replace,false,||command("pdf-replace-image"))}
            }
            {rule()}
            {icon_heading("Add an image","image")}
            StackPanel{spacing:10.0,is_enabled:enabled,
                {field_grid([
                    field("X position","pdf-image-x",string(draft,"x"),|value|option("x",value)),
                    field("Y position","pdf-image-y",string(draft,"y"),|value|option("y",value)),
                    input(draft,"Image width","imageWidth"),input(draft,"Image height","imageHeight")
                ],2)}
                {caption("Position and dimensions use the original PDF page coordinates. Y increases upward.")}
                {panel_button("pdf-add-image","Choose image to add…","image",enabled,true,||command("pdf-add-image"))}
            }
        }
    }}
}

pub fn edit_panel(state: &UiSnapshot) -> Element {
    let editing = &state.pdf_editing;
    if !flag(editing, "available") {
        return open_pdf();
    }
    let loaded = flag(editing, "loaded");
    let enabled = flag(editing, "editable") && !state.busy;
    let draft = &editing["draft"];
    let bookmarks = items(&editing["info"]["bookmarks"])
        .iter()
        .map(|bookmark| {
            caption(format!(
                "{}{}",
                string(bookmark, "title"),
                bookmark["page"]
                    .as_u64()
                    .map(|page| format!(" · page {}", page + 1))
                    .unwrap_or_default()
            ))
        })
        .collect::<Vec<_>>();
    rsx! {StackPanel{spacing:14.0,
        {inspection_header(state,"pdf-inspect-edit")}
        Border{is_visible:loaded,
            StackPanel{spacing:14.0,
                {crate::pdf_objects::panel(state)}
                Expander{name:"pdf-text-segments-section",AutomationProperties.name:Some("Text segments".into()),header:expander_heading("Text segments","text"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                    StackPanel{spacing:10.0,margin:(0.0,10.0),{text_runs(state,enabled)}}
                }
                {rule()}
                Expander{name:"pdf-add-text-section",AutomationProperties.name:Some("Add text".into()),header:expander_heading("Add text","text"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                    StackPanel{spacing:10.0,margin:(0.0,10.0),is_enabled:enabled,
                        {multiline(draft,"New text","text")}
                        {position(draft)}
                        {field_grid([input(draft,"Font size","size"),input(draft,"Color (#RRGGBB)","color")],2)}
                        {panel_button("pdf-add-text","Add text to page","text",enabled&&!string(draft,"text").trim().is_empty(),true,||command("pdf-add-text"))}
                    }
                }
                {image_tools(state,enabled)}
                Expander{name:"pdf-page-box-section",AutomationProperties.name:Some("Page boundaries".into()),header:expander_heading("Page boundaries","crop"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                    StackPanel{spacing:10.0,margin:(0.0,10.0),is_enabled:enabled,
                        {caption("Set insets from the original page box in PDF units. Cropping changes the visible page boundary.")}
                        {field_grid([
                            input(draft,"Left inset","cropLeft"),input(draft,"Right inset","cropRight"),
                            input(draft,"Top inset","cropTop"),input(draft,"Bottom inset","cropBottom")
                        ],2)}
                        {action_grid([
                            panel_button("pdf-crop-page","Apply boundary","crop",enabled,true,||command("pdf-crop-page")),
                            panel_button("pdf-reset-crop","Reset boundary","refresh",enabled,false,||command("pdf-reset-crop"))
                        ],2)}
                    }
                }
                Expander{name:"pdf-metadata-section",AutomationProperties.name:Some("Document properties".into()),header:expander_heading("Document properties","info"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                    StackPanel{spacing:10.0,margin:(0.0,10.0),is_enabled:enabled,
                        {input(draft,"PDF title","metadataTitle")}
                        {input(draft,"Author","metadataAuthor")}
                        {input(draft,"Subject","metadataSubject")}
                        {panel_button("pdf-metadata","Apply properties","document",enabled,true,||command("pdf-metadata"))}
                    }
                }
                Expander{name:"pdf-bookmarks-section",AutomationProperties.name:Some("Bookmarks".into()),header:expander_heading("Bookmarks","bookmark"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                    StackPanel{spacing:10.0,margin:(0.0,10.0),
                        {bookmarks}
                        {input(draft,"Bookmark title","bookmarkTitle")}
                        {panel_button("pdf-bookmark","Bookmark this page","bookmark",enabled&&!string(draft,"bookmarkTitle").trim().is_empty(),false,||command("pdf-bookmark"))}
                    }
                }
                {caption("Apply changes as you work. Save & export creates the updated PDF, and Save project preserves the editable workspace.")}
            }
        }
    }}
}

fn choice_options(field: &Value) -> Vec<(String, String)> {
    let options = items(&field["options"])
        .iter()
        .map(|option| (string(option, "export"), string(option, "display")))
        .collect::<Vec<_>>();
    if !options.is_empty() {
        return options;
    }
    let mut states = items(&field["widgets"])
        .iter()
        .flat_map(|widget| items(&widget["appearance_states"]))
        .filter_map(Value::as_str)
        .filter(|value| *value != "Off")
        .map(str::to_string)
        .collect::<Vec<_>>();
    states.sort();
    states.dedup();
    states
        .into_iter()
        .map(|value| (value.clone(), value))
        .collect()
}

fn field_value(field: &Value, draft: &Value) -> Element {
    let value = string(draft, "fieldValue");
    let flags = field["flags"].as_i64().unwrap_or(0);
    let kind = field["field_type"].as_str().unwrap_or_default();
    if kind == "Btn" && flags & ((1 << 15) | (1 << 16)) == 0 {
        return check_box()
            .name("pdf-field-checked")
            .automation_properties_name(Some("Form field checked".into()))
            .min_height(44.0)
            .is_checked(Some(value == "true"))
            .on_changed(ToggleButton::is_checked_property(), |value| {
                option(
                    "fieldValue",
                    if value.unwrap_or(false) {
                        "true"
                    } else {
                        "false"
                    },
                )
            })
            .child("Checked")
            .into_element();
    }
    if kind == "Tx" && flags & (1 << 13) != 0 {
        return caption("This is a password-entry field. Its value is not saved. Use Field properties to clear a stored value or change the password display setting.");
    }
    let mut options = choice_options(field);
    let multi = flags & (1 << 21) != 0;
    if multi && !options.is_empty() {
        let selected = value.split('\n').collect::<Vec<_>>();
        let choices = options
            .iter()
            .map(|(export, display)| {
                let export = export.clone();
                check_box()
                    .name(format!("pdf-field-choice-{export}"))
                    .automation_properties_name(Some(display.clone()))
                    .min_height(44.0)
                    .is_checked(Some(selected.contains(&export.as_str())))
                    .on_changed(ToggleButton::is_checked_property(), move |checked| {
                        let current = crate::snapshot();
                        let mut values = current.pdf_editing["draft"]["fieldValue"]
                            .as_str()
                            .unwrap_or_default()
                            .lines()
                            .filter(|value| !value.is_empty())
                            .map(str::to_string)
                            .collect::<Vec<_>>();
                        if checked.unwrap_or(false) {
                            if !values.contains(&export) {
                                values.push(export.clone());
                            }
                        } else {
                            values.retain(|value| value != &export);
                        }
                        option("fieldValue", &values.join("\n"));
                    })
                    .child(
                        text_block()
                            .text(display.clone())
                            .text_wrapping(TextWrapping::Wrap),
                    )
                    .into_element()
            })
            .collect::<Vec<_>>();
        return rsx! {StackPanel{spacing:4.0,{caption("Select values")}{choices}}};
    }
    if !options.is_empty() {
        if !flag(field, "required") && (kind == "Ch" || (kind == "Btn" && flags & (1 << 14) == 0)) {
            options.insert(
                0,
                (
                    if kind == "Btn" {
                        "Off".into()
                    } else {
                        String::new()
                    },
                    "No selection".into(),
                ),
            );
        }
        let index = options
            .iter()
            .position(|(export, _)| *export == value)
            .map_or(-1, |index| index as i32);
        let choices = options
            .iter()
            .map(|(_, display)| combo_box_item().child(display.clone()).into_element())
            .collect::<Vec<_>>();
        return rsx! {StackPanel{spacing:5.0,
            {caption("Field value")}
            {combo_box().name("pdf-field-choice").automation_properties_name(Some("Form field value".into()))
                .min_height(44.0).horizontal_alignment(HorizontalAlignment::Stretch).selected_index(index)
                .on_changed(SelectingItemsControl::selected_index_property(),move |index|{
                    if let Some((export,_))=options.get(*index as usize) { option("fieldValue",export); }
                }).children(choices).into_element()}
            Border{is_visible:kind=="Ch"&&flags&(1<<17)!=0&&flags&(1<<18)!=0,
                {input(draft,"Custom field value","fieldValue")}
            }
        }};
    }
    if flags & (1 << 12) != 0 {
        multiline(draft, "Field value", "fieldValue")
    } else {
        input(draft, "Field value", "fieldValue")
    }
}

pub fn forms_panel(state: &UiSnapshot) -> Element {
    let editing = &state.pdf_editing;
    if !flag(editing, "available") {
        return open_pdf();
    }
    let loaded = flag(editing, "loaded");
    let enabled = flag(editing, "editable") && !state.busy;
    let draft = &editing["draft"];
    let fields = items(&editing["info"]["fields"]);
    let name = string(draft, "fieldName");
    let selected = fields
        .iter()
        .find(|field| field["name"].as_str() == Some(name.as_str()));
    let choices = fields
        .iter()
        .map(|field| {
            let label = format!(
                "{}{}",
                string(field, "name"),
                if flag(field, "required") { " *" } else { "" }
            );
            combo_box_item().child(label).into_element()
        })
        .collect::<Vec<_>>();
    let names = fields
        .iter()
        .map(|field| string(field, "name"))
        .collect::<Vec<_>>();
    let field_binding = editing.object_ui_binding(&["fieldName"]);
    let selected_index = names
        .iter()
        .position(|field| *field == name)
        .map_or(-1, |index| index as i32);
    let selected_editor=selected.map(|field| {
        let password=field["field_type"].as_str()==Some("Tx")&&field["flags"].as_u64().unwrap_or(0)&(1<<13)!=0;
        let editable=enabled&&flag(field,"editable")&&!flag(field,"read_only")&&!password;
        let reason=field["unsupported_reason"].as_str().unwrap_or(if flag(field,"read_only"){ "This field is read-only." }else{""});
        rsx! {StackPanel{spacing:10.0,
            {caption(if flag(field,"required"){ "Required field" }else{ "Optional field" })}
            Border{is_visible:!reason.is_empty(),{caption(reason)}}
            Border{is_enabled:editable,{field_value(field,draft)}}
            Border{is_visible:!password,{panel_button("pdf-set-field","Apply field value","accept",editable,true,||command("pdf-set-field"))}}
        }}
    }).unwrap_or(Element::Empty);
    rsx! {StackPanel{spacing:14.0,
        {inspection_header(state,"pdf-inspect-forms")}
        Border{is_visible:loaded,
            StackPanel{spacing:14.0,
                {heading("Fill form fields")}
                {caption(if fields.is_empty(){"This PDF has no interactive form fields. Create a field below to make the page fillable.".to_string()}else{format!("{} {} in this document · * required",fields.len(),if fields.len()==1{"field"}else{"fields"})})}
                Border{is_visible:flag(&editing["info"],"has_xfa"),{caption("This document includes an XFA form. Fields that need the original XFA form engine are shown as read-only.")}}
                Border{is_visible:!fields.is_empty(),
                    {if choices.is_empty() { Element::Empty } else { combo_box().name("pdf-form-field").automation_properties_name(Some("Form field to fill".into()))
                        .min_height(44.0).horizontal_alignment(HorizontalAlignment::Stretch).is_enabled(!state.busy)
                        .selected_index(selected_index)
                        .on_changed(SelectingItemsControl::selected_index_property(),move |index|{
                            if let Some(name)=names.get(*index as usize) {
                                let current=crate::snapshot();
                                if !field_binding.matches(&current.pdf_editing){return;}
                                if current.pdf_editing["draft"]["fieldName"].as_str()!=Some(name.as_str()) {
                                    dispatch(json!({"type":"pdf-select-field","name":name}));
                                }
                            }
                        }).children(choices).into_element()}}
                }
                {selected_editor}
                {rule()}
                Expander{name:"pdf-create-field-section",AutomationProperties.name:Some("Create a form field".into()),header:expander_heading("Create a form field","forms"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                    StackPanel{spacing:10.0,margin:(0.0,10.0),is_enabled:enabled,
                        {input(draft,"Unique field name","fieldName")}
                        {select_field("Field type","pdf-fieldKind",&[("text","Text field"),("multiline","Multiline text"),("checkbox","Checkbox"),("dropdown","Dropdown"),("listbox","List box"),("multiselect","Multiple choice list"),("radio","Radio button group"),("signature","Signature field")],draft["fieldKind"].as_str().unwrap_or("text"),|value|option("fieldKind",value))}
                        Border{is_visible:!matches!(draft["fieldKind"].as_str(),Some("checkbox"|"signature")),
                            {field("Initial field value","pdf-new-field-value",string(draft,"fieldValue"),|value|option("fieldValue",value))}
                        }
                        Border{is_visible:matches!(draft["fieldKind"].as_str(),Some("dropdown"|"listbox"|"multiselect"|"radio")),StackPanel{spacing:6.0,
                            {multiline(draft,"Choices · one value or value = label per line","fieldOptions")}
                            {caption("Initial selections use export values. For a multiple choice list, enter one selected value per line.")}
                            Border{is_visible:draft["fieldKind"].as_str()==Some("radio"),{caption("Radio buttons are stacked down the page with an 8-point gap. The smaller width/height sets their diameter. Add visible option labels with the text tool.")}}
                        }}
                        {check_box().name("pdf-fieldRequired").min_height(44.0).is_checked(Some(string(draft,"fieldRequired")=="true"))
                            .on_changed(ToggleButton::is_checked_property(),|value|option("fieldRequired",if value.unwrap_or(false){"true"}else{"false"})).child(caption("Required field")).into_element()}
                        {position(draft)}
                        {field_grid([input(draft,"Width","fieldWidth"),input(draft,"Height","fieldHeight")],2)}
                        Border{is_visible:selected.is_some(),{caption("Choose a unique name for the new field.")}}
                        {panel_button("pdf-add-field","Create field on this page","add",enabled&&!name.trim().is_empty()&&selected.is_none(),true,||command("pdf-add-field"))}
                    }
                }
                {caption("Apply field values before selecting another field. Export the PDF to save filled values and interactive fields.")}
                {crate::document_tools::forms_advanced_panel(state)}
            }
        }
    }}
}
