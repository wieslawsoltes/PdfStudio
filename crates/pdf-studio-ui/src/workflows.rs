//! Native, modeless workflow workspace. The host owns execution and persistence;
//! this view binds the current run/step to every mutation and keeps manual tools
//! available without copying their forms or document state.

use crate::{design, dispatch, icons, state::UiSnapshot, widgets::*};
use ferroui_base::layout::{HorizontalAlignment, VerticalAlignment};
use ferroui_base::media::{FontWeight, TextTrimming, TextWrapping};
use ferroui_controls::primitives::{ScrollBarVisibility, SelectingItemsControl, ToggleButton};
use ferroui_controls::{Border, TextBox};
use ferroui_view::prelude::*;
use serde_json::{json, Value};
use std::rc::Rc;

const PAGE_SIZE: usize = 24;

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_owned()
}
fn items(value: &Value, key: &str) -> Vec<Value> {
    value[key].as_array().cloned().unwrap_or_default()
}
fn yes(value: &Value, key: &str) -> bool {
    value[key].as_bool().unwrap_or(false)
}
fn count(value: &Value, key: &str) -> usize {
    value[key].as_u64().unwrap_or(0) as usize
}
fn field_text(value: &Value) -> String {
    value.as_str().map(str::to_owned).unwrap_or_else(|| {
        if value.is_null() {
            String::new()
        } else {
            value.to_string()
        }
    })
}
fn status_label(status: &str) -> &str {
    match status {
        "pending" => "Not started",
        "ready" => "Ready",
        "running" => "In progress",
        "waiting" | "waiting-input" | "waiting-for-input" => "Your input is needed",
        "paused" => "Paused",
        "completed" | "succeeded" => "Complete",
        "failed" => "Needs attention",
        "needs_attention" => "Review interrupted operation",
        "waiting_retry" => "Waiting to retry",
        "cancelling" => "Stopping after current operation",
        "cancelled" | "canceled" => "Stopped",
        "skipped" => "Skipped",
        _ => status,
    }
}
fn status_icon(status: &str) -> &'static str {
    match status {
        "completed" | "succeeded" => "check",
        "failed" | "needs_attention" => "warning",
        "paused" => "pause",
        "running" => "refresh",
        _ => "guide",
    }
}

pub fn open() {
    dispatch(json!({"type":"workflow","action":"open"}));
}
fn show_current() {
    dispatch(json!({"type":"workflow","action":"close"}));
}
pub fn start_tool(id: &str) {
    dispatch(json!({"type":"workflow","action":"start","templateId":format!("tool:{id}")}));
}
pub fn has_run(state: &UiSnapshot) -> bool {
    state.workflow["active"]["id"]
        .as_str()
        .is_some_and(|id| !id.is_empty())
}
pub fn companion_available(state: &UiSnapshot) -> bool {
    has_run(state)
        && !matches!(
            state.workflow["active"]["status"].as_str(),
            Some("completed" | "succeeded" | "cancelled" | "canceled")
        )
}

pub(crate) fn camera_action_present(state: &UiSnapshot, operation: &str) -> bool {
    state.camera_open
        && has_run(state)
        && !yes(&state.workflow, "library")
        && !matches!(
            state.workflow["active"]["status"].as_str(),
            Some("completed" | "cancelled" | "canceled")
        )
        && state.workflow["active"]["current"]["actions"]
            .as_array()
            .is_some_and(|actions| {
                actions
                    .iter()
                    .any(|item| item["id"].as_str() == Some(operation))
            })
}

pub(crate) fn camera_action_available(state: &UiSnapshot, operation: &str) -> bool {
    camera_action_present(state, operation)
        && state.workflow["active"]["current"]["actions"]
            .as_array()
            .is_some_and(|actions| {
                actions.iter().any(|item| {
                    item["id"].as_str() == Some(operation)
                        && item["enabled"].as_bool().unwrap_or(true)
                })
            })
}

pub(crate) fn camera_button(
    state: &UiSnapshot,
    name: &str,
    operation: &str,
    label: &str,
    icon: &str,
    primary: bool,
) -> Element {
    let run = text(&state.workflow["active"], "id");
    let step = text(&state.workflow["active"]["current"], "id");
    let operation = operation.to_owned();
    let enabled = !state.busy && camera_action_available(state, &operation);
    panel_button(name, label, icon, enabled, primary, move || {
        action(&run, &step, "execute", json!({"operationId":operation}))
    })
}

pub fn focus_target(state: &UiSnapshot) -> String {
    if !has_run(state) || yes(&state.workflow, "library") {
        return "workflow-search".into();
    }
    let current = &state.workflow["active"]["current"];
    if let Some(field) = current["fields"]
        .as_array()
        .and_then(|fields| fields.first())
    {
        return format!("workflow-field-{}", text(field, "key"));
    }
    if let Some(action) = current["actions"].as_array().and_then(|actions| {
        actions
            .iter()
            .find(|action| action["enabled"].as_bool().unwrap_or(true))
    }) {
        return format!("workflow-execute-{}", text(action, "id"));
    }
    if yes(current, "canAdvance") {
        return "workflow-advance".into();
    }
    if !text(current, "destination").is_empty() {
        return "workflow-show-tool".into();
    }
    "workflow-library-return".into()
}

/// A control surviving reconciliation must not edit a new run or a replacement
/// step. The host validates the same identity and remains authoritative.
fn live(run: &str, step: &str) -> bool {
    crate::SNAPSHOT.with(|slot| {
        let snapshot = slot.borrow();
        let active = &snapshot.workflow["active"];
        active["id"].as_str() == Some(run)
            && (step.is_empty() || active["current"]["id"].as_str() == Some(step))
    })
}
fn action(run: &str, step: &str, action: &str, mut payload: Value) {
    if !live(run, step) {
        return;
    }
    payload["type"] = json!("workflow");
    payload["action"] = json!(action);
    payload["runId"] = json!(run);
    payload["stepId"] = json!(step);
    dispatch(payload);
}

fn update_field(run: &str, step: &str, key: &str, value: Value) {
    if !live(run, step) {
        return;
    }
    let unchanged = crate::SNAPSHOT.with(|slot| {
        let state = slot.borrow();
        (key == "recipeName" && value.as_str() == state.workflow["active"]["recipeName"].as_str())
            || state.workflow["active"]["current"]["fields"]
                .as_array()
                .and_then(|fields| {
                    fields
                        .iter()
                        .find(|field| field["key"].as_str() == Some(key))
                })
                .is_some_and(|field| {
                    field["value"] == value
                        || (!matches!(
                            field["type"].as_str(),
                            Some("select" | "toggle" | "boolean")
                        ) && value
                            .as_str()
                            .is_some_and(|value| field_text(&field["value"]) == value))
                })
    });
    if !unchanged {
        action(run, step, "configure", json!({"key":key,"value":value}));
    }
}

fn workflow_field(run: &str, step: &str, field: &Value, editable: bool) -> Element {
    let run = run.to_owned();
    let step = step.to_owned();
    let key = text(field, "key");
    let label = text(field, "label");
    let name = format!("workflow-field-{key}");
    let value = field["value"].clone();
    let enabled = editable && !yes(field, "readOnly");
    let control = match field["type"].as_str().unwrap_or("text") {
        "toggle" | "boolean" => check_box()
            .name(name)
            .key(format!("{run}:{step}:{key}"))
            .automation_properties_name(Some(label.clone()))
            .min_height(design::CONTROL_MIN)
            .is_enabled(enabled)
            .is_checked(Some(value.as_bool().unwrap_or(false)))
            .on_changed(ToggleButton::is_checked_property(), move |value| {
                update_field(&run, &step, &key, json!(value.unwrap_or(false)));
            })
            .child(caption(label.clone()))
            .into_element(),
        "select" => {
            let options = items(field, "options");
            let selected = options
                .iter()
                .position(|option| option["value"] == value)
                .map_or(-1, |index| index as i32);
            let signature = serde_json::to_string(&options).unwrap_or_default();
            let choices = options
                .iter()
                .map(|option| combo_box_item().child(text(option, "label")).into_element())
                .collect::<Vec<_>>();
            combo_box()
                .name(name)
                .key(format!("{run}:{step}:{key}:{signature}"))
                .automation_properties_name(Some(label.clone()))
                .min_width(0.0)
                .min_height(design::CONTROL_MIN)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .is_enabled(enabled)
                .selected_index(selected)
                .on_changed(
                    SelectingItemsControl::selected_index_property(),
                    move |index| {
                        if let Some(option) = options.get(*index as usize) {
                            update_field(&run, &step, &key, option["value"].clone());
                        }
                    },
                )
                .children(choices)
                .into_element()
        }
        _ => {
            let value = field_text(&value);
            text_box()
                .name(name)
                .key(format!("{run}:{step}:{key}"))
                .automation_properties_name(Some(label.clone()))
                .placeholder_text(text(field, "placeholder"))
                .min_width(0.0)
                .min_height(design::CONTROL_MIN)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .is_enabled(enabled)
                .text(value)
                .on_changed(TextBox::text_property(), move |value| {
                    update_field(
                        &run,
                        &step,
                        &key,
                        json!(value.as_deref().unwrap_or_default()),
                    );
                })
                .into_element()
        }
    };
    let control = if matches!(field["type"].as_str(), Some("toggle" | "boolean")) {
        control
    } else {
        labeled_control(label, control)
    };
    stack_panel()
        .min_width(0.0)
        .spacing(design::FIELD_GAP)
        .children([
            control,
            if text(field, "description").is_empty() {
                Element::Empty
            } else {
                caption(text(field, "description"))
            },
            if text(field, "error").is_empty() {
                Element::Empty
            } else {
                caption(text(field, "error"))
            },
        ])
        .into_element()
}

fn step_summary(run: &Value) -> Element {
    let current = text(run, "currentStepId");
    let rows = items(run, "steps").iter().enumerate().map(|(index, step)| {
        let status = text(step, "status");
        let active = text(step, "id") == current;
        border().key(text(step, "id")).padding(10.0).corner_radius(6.0)
            .border_thickness(if active { 1.0 } else { 0.0 })
            .dynamic_resource(Border::border_brush_property(), "AccentFillColorDefaultBrush")
            .child(rsx! {Grid{column_definitions:"20,*",column_spacing:8.0,
                Border{vertical_alignment:VerticalAlignment::Top,{icons::icon(status_icon(&status),18.0)}}
                StackPanel{Grid.column:1,spacing:4.0,
                    TextBlock{text:format!("{}. {}",index+1,text(step,"title")),
                        font_weight:if active{FontWeight::SemiBold}else{FontWeight::Normal},
                        text_wrapping:TextWrapping::Wrap}
                    {caption(status_label(&status))}
                }
            }}).into_element()
    }).collect::<Vec<_>>();
    surface(
        stack_panel()
            .spacing(4.0)
            .children([
                heading("Workflow steps"),
                stack_panel().spacing(2.0).children(rows).into_element(),
            ])
            .into_element(),
        12.0,
    )
}

#[component(rerender)]
fn PreviewPages(run_id: String, step_id: String, pages: Vec<Value>, window: Value) -> Element {
    let page = use_signal(|| 0usize);
    let remote = window["totalPages"].as_u64().is_some();
    let total = if remote {
        count(&window, "totalPages")
    } else {
        pages.len()
    };
    let offset = if remote {
        count(&window, "pageOffset")
    } else {
        0
    };
    let page_count = if remote { total } else { pages.len() }
        .div_ceil(PAGE_SIZE)
        .max(1);
    let index = page.get().min(page_count - 1);
    let current_index = if remote { offset / PAGE_SIZE } else { index };
    let previous = if remote {
        yes(&window, "hasPrevious")
    } else {
        index > 0
    };
    let next = if remote {
        yes(&window, "hasNext")
    } else {
        index + 1 < page_count
    };
    let previous_run = run_id.clone();
    let previous_step = step_id.clone();
    let next_run = run_id.clone();
    let next_step = step_id.clone();
    let rows = pages
        .iter()
        .skip(if remote { 0 } else { index * PAGE_SIZE })
        .take(PAGE_SIZE)
        .enumerate()
        .map(|(row_index, item)| {
            let run = run_id.clone();
            let step = step_id.clone();
            let id = text(item, "id");
            let thumbnail =
                crate::pages::thumbnail_card(&id, offset + index * PAGE_SIZE + row_index + 1);
            let name = text(item, "name");
            let mut notes = items(item, "issues")
                .iter()
                .filter_map(|issue| issue.as_str().or_else(|| issue["message"].as_str()))
                .map(str::to_owned)
                .collect::<Vec<_>>();
            for (flag, label) in [
                ("blank", "Possible blank page"),
                ("duplicate", "Possible duplicate"),
                ("lowConfidence", "Check page edges and text"),
            ] {
                if yes(item, flag) {
                    notes.push(label.into());
                }
            }
            let issues = notes.join(" · ");
            button()
                .name(format!("workflow-page-{id}"))
                .key(id.clone())
                .automation_properties_name(Some(format!("Review {name}")))
                .class(if yes(item, "selected") { "accent" } else { "" })
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .horizontal_content_alignment(HorizontalAlignment::Stretch)
                .min_height(88.0)
                .padding(8.0)
                .on_click(move |_| action(&run, &step, "select-page", json!({"pageId":id})))
                .child(rsx! {Grid{column_definitions:"56,*",column_spacing:12.0,
                    Border{vertical_alignment:VerticalAlignment::Center,{thumbnail}}
                    StackPanel{Grid.column:1,spacing:3.0,
                        TextBlock{text:name,text_wrapping:TextWrapping::Wrap}
                        {if issues.is_empty(){Element::Empty}else{caption(issues)}}
                    }
                }})
                .into_element()
        })
        .collect::<Vec<_>>();
    rsx! {StackPanel{name:"workflow-page-review",spacing:8.0,
        {heading(format!("Page review · {total} pages"))}
        {caption("Open a page to inspect or correct it with the normal editing tools. Return to this workflow when ready.")}
        {stack_panel().spacing(4.0).children(rows).into_element()}
        Border{is_visible:page_count>1,
            {action_grid([
                panel_button("workflow-pages-previous","Previous pages","back",previous,false,
                    move ||if remote {action(&previous_run,&previous_step,"page-window",json!({"page":current_index.saturating_sub(1)}));}
                        else {page.set(index.saturating_sub(1));}),
                panel_button("workflow-pages-next","Next pages","forward",next,false,
                    move ||if remote {action(&next_run,&next_step,"page-window",json!({"page":current_index+1}));}
                        else {page.set((index+1).min(page_count-1));}),
            ],2)}
        }
        {caption(format!("Page list {} of {}",current_index+1,page_count))}
    }}
}

#[component(rerender)]
fn OutputRows(
    run: String,
    step: String,
    documents: Vec<Value>,
    window: Value,
    open: bool,
) -> Element {
    let page = use_signal(|| 0usize);
    let (total_key, offset_key, previous_key, next_key, window_action, control_prefix) = if open {
        (
            "resultTotal",
            "resultOffset",
            "hasPreviousResults",
            "hasNextResults",
            "result-window",
            "workflow-results",
        )
    } else {
        (
            "documentTotal",
            "documentOffset",
            "hasPreviousDocuments",
            "hasNextDocuments",
            "document-window",
            "workflow-documents",
        )
    };
    let remote = window[total_key].is_u64();
    let total = if remote {
        count(&window, total_key)
    } else {
        documents.len()
    };
    let page_count = total.div_ceil(PAGE_SIZE).max(1);
    let index = page.get().min(page_count - 1);
    let offset = if remote {
        count(&window, offset_key)
    } else {
        index * PAGE_SIZE
    };
    let current_index = offset / PAGE_SIZE;
    let previous = if remote {
        yes(&window, previous_key)
    } else {
        index > 0
    };
    let next = if remote {
        yes(&window, next_key)
    } else {
        index + 1 < page_count
    };
    let previous_run = run.clone();
    let previous_step = step.clone();
    let next_run = run.clone();
    let next_step = step.clone();
    let rows = documents.iter().skip(if remote {0} else {offset}).take(PAGE_SIZE).map(|document| {
        let run = run.to_owned();
        let id = text(document,"id");
        let title = document["name"].as_str().or_else(||document["title"].as_str()).unwrap_or_default().to_owned();
        let detail = format!("{} pages{}",count(document,"pageCount"),
            if text(document,"message").is_empty(){String::new()}else{format!(" · {}",text(document,"message"))});
        let content = rsx! {Grid{column_definitions:"22,*",column_spacing:8.0,
            Border{vertical_alignment:VerticalAlignment::Center,{icons::icon("document",20.0)}}
            StackPanel{Grid.column:1,spacing:4.0,
                TextBlock{text:title.clone(),text_wrapping:TextWrapping::Wrap,font_weight:FontWeight::SemiBold}
                {caption(detail)}
            }
        }};
        if open {
            button().name(format!("workflow-result-{id}")).key(id.clone())
                .automation_properties_name(Some(format!("Open {title}")))
                .min_height(56.0).padding(10.0)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .horizontal_content_alignment(HorizontalAlignment::Stretch)
                .on_click(move |_|action(&run,"","open-result",json!({"resultId":id})))
                .child(content).into_element()
        } else {
            border().key(id).padding(10.0).child(content).into_element()
        }
    }).collect::<Vec<_>>();
    rsx! {StackPanel{spacing:8.0,
        {stack_panel().spacing(4.0).children(rows).into_element()}
        Border{is_visible:page_count>1,
            StackPanel{spacing:6.0,
                {caption(format!("Documents {}–{} of {}",offset+1,(offset+PAGE_SIZE).min(total),total))}
                {action_grid([
                    panel_button(&format!("{control_prefix}-previous"),"Previous documents","back",previous,false,move|| {
                        if remote {action(&previous_run,&previous_step,window_action,json!({"page":current_index.saturating_sub(1)}));}
                        else {page.set(index.saturating_sub(1));}
                    }),
                    panel_button(&format!("{control_prefix}-next"),"Next documents","forward",next,false,move|| {
                        if remote {action(&next_run,&next_step,window_action,json!({"page":current_index+1}));}
                        else {page.set((index+1).min(page_count-1));}
                    }),
                ],2)}
            }
        }
    }}
}
fn document_outputs(run: &Value, documents: &[Value], open: bool) -> Element {
    let source = if open {
        run
    } else {
        &run["current"]["preview"]
    };
    let keys = if open {
        [
            "resultTotal",
            "resultOffset",
            "hasPreviousResults",
            "hasNextResults",
        ]
    } else {
        [
            "documentTotal",
            "documentOffset",
            "hasPreviousDocuments",
            "hasNextDocuments",
        ]
    };
    let window = Value::Object(
        keys.into_iter()
            .map(|key| (key.to_owned(), source[key].clone()))
            .collect(),
    );
    rsx! {OutputRows{
        run:text(run,"id"),step:if open {String::new()} else {text(&run["current"],"id")},
        documents:documents.to_vec(),window:window,open:open
    }}
}

fn preview(run: &Value) -> Element {
    let value = &run["current"]["preview"];
    let warnings = items(value, "warnings");
    let documents = items(value, "documents");
    let pages = items(value, "pages");
    let recipe_steps = items(value, "steps");
    if value.is_null() {
        return Element::Empty;
    }
    surface(
        rsx! {StackPanel{name:"workflow-preview",spacing:12.0,
            {icon_heading("Preview & review","view")}
            {caption(text(value,"summary"))}
            {stack_panel().spacing(6.0).children(warnings.iter().map(|warning| {
                caption(warning.as_str().unwrap_or_default())
            }).collect::<Vec<_>>()).into_element()}
            {document_outputs(run,&documents,false)}
            {if recipe_steps.is_empty(){Element::Empty}else{stack_panel().spacing(6.0).children(
                recipe_steps.iter().enumerate().map(|(index,step)| {
                    caption(format!("{}. {}",index+1,step.as_str().unwrap_or_else(||step["title"].as_str().unwrap_or("Workflow step"))))
                }).collect::<Vec<_>>()).into_element()}}
            {if pages.is_empty(){
                if text(&run["current"],"id")=="quality" {
                    caption("No pages match this review filter. Choose All pages to inspect the full stack, or Check pages again after changing a scan.")
                } else {Element::Empty}
            }else{rsx! {PreviewPages{
                run_id:text(run,"id"),step_id:text(&run["current"],"id"),pages:pages,window:value.clone()}}}}
        }},
        16.0,
    )
}

fn run_controls(run: &Value) -> Element {
    let id = text(run, "id");
    let controls = [
        ("pause", "Pause", "pause", yes(run, "canPause")),
        ("resume", "Resume", "play", yes(run, "canResume")),
        (
            "retry",
            "Retry failed step",
            "refresh",
            yes(run, "canRetry"),
        ),
        (
            "cancel",
            "Stop workflow",
            "stop",
            !matches!(
                run["status"].as_str(),
                Some("completed" | "succeeded" | "cancelled" | "canceled")
            ),
        ),
    ]
    .into_iter()
    .filter(|(_, _, _, visible)| *visible)
    .map(|(key, label, icon, _)| {
        let id = id.clone();
        panel_button(
            format!("workflow-{key}"),
            label,
            icon,
            true,
            false,
            move || action(&id, "", key, json!({})),
        )
    })
    .collect::<Vec<_>>();
    action_grid(controls, 2)
}

fn current_step(run: &Value, width: f64, busy: bool) -> Element {
    let current = &run["current"];
    let run_id = text(run, "id");
    let step_id = text(current, "id");
    let editable = !busy
        && !yes(current, "readOnly")
        && !matches!(
            run["status"].as_str(),
            Some("cancelled" | "canceled" | "completed" | "succeeded")
        );
    let fields = items(current, "fields")
        .iter()
        .map(|field| workflow_field(&run_id, &step_id, field, editable))
        .collect::<Vec<_>>();
    let actions = items(current, "actions")
        .iter()
        .map(|item| {
            let run = run_id.clone();
            let step = step_id.clone();
            let operation = text(item, "id");
            let icon = if text(item, "icon").is_empty() {
                "play".into()
            } else {
                text(item, "icon")
            };
            panel_button(
                format!("workflow-execute-{operation}"),
                text(item, "label"),
                &icon,
                item["enabled"].as_bool().unwrap_or(true) && !busy,
                yes(item, "primary"),
                move || action(&run, &step, "execute", json!({"operationId":operation})),
            )
        })
        .collect::<Vec<_>>();
    let requirements = items(current,"requirements").iter().map(|requirement| {
        rsx! {Grid{column_definitions:"18,*",column_spacing:6.0,
            Border{vertical_alignment:VerticalAlignment::Top,{icons::icon(if yes(requirement,"met"){"check"}else{"warning"},16.0)}}
            Border{Grid.column:1,{caption(text(requirement,"label"))}}
        }}
    }).collect::<Vec<_>>();
    let next_run = run_id.clone();
    let next_step = step_id.clone();
    let show_run = run_id.clone();
    let show_step = step_id.clone();
    let next_label = current["advanceLabel"].as_str().unwrap_or("Continue");
    let destination = text(current, "destination");
    let tool_title = crate::workspace::Pane::from_key(&destination)
        .map(|pane| pane.title())
        .unwrap_or_else(|| match destination.as_str() {
            "home" => "Home",
            "files" => "Files",
            "projects" => "Projects",
            "settings" => "Settings",
            "tools" => "All tools",
            "document" => "Document",
            _ => "manual tools",
        });
    surface(
        rsx! {StackPanel{name:"workflow-current-step",spacing:16.0,
            StackPanel{spacing:6.0,
                {icon_heading(text(current,"title"),"guide")}
                {caption(text(current,"instructions"))}
                {if text(current,"expectedResult").is_empty(){Element::Empty}
                    else{caption(format!("Expected result: {}",text(current,"expectedResult")))}}
                {if text(current,"resultMessage").is_empty(){Element::Empty}
                    else{caption(format!("Last result: {}",text(current,"resultMessage")))}}
            }
            {stack_panel().spacing(6.0).children(requirements).into_element()}
            {field_grid(fields,if width>=650.0{2}else{1})}
            {action_grid(actions,if width>=450.0{2}else{1})}
            {action_grid([
                if !destination.is_empty() && destination!="workflows" {
                    panel_button("workflow-show-tool",format!("Open {tool_title}"),&destination,!busy,false,
                        move ||action(&show_run,&show_step,"show-tool",json!({})))
                } else { Element::Empty },
                if !step_id.is_empty() {
                    panel_button("workflow-advance",next_label,"forward",yes(current,"canAdvance")&&!busy,true,
                        move ||action(&next_run,&next_step,"advance",json!({})))
                } else { Element::Empty },
            ],if width>=450.0{2}else{1})}
            {if text(current,"blockedReason").is_empty(){Element::Empty}else{caption(text(current,"blockedReason"))}}
        }},
        16.0,
    )
}

fn run_view(state: &UiSnapshot, width: f64) -> Element {
    let run = &state.workflow["active"];
    let id = text(run, "id");
    let completed = count(&run["progress"], "completed");
    let total = count(&run["progress"], "total");
    let progress = if total > 0 {
        100.0 * completed as f64 / total as f64
    } else {
        0.0
    };
    let status = text(run, "status");
    let sidebar = stack_panel().spacing(16.0).children([
        if width >= 860.0 { run_controls(run) } else { Element::Empty },
        step_summary(run),
        if run["recipeName"].is_string() && !items(&run["current"], "fields").iter().any(|field| field["key"] == "recipeName") {
            workflow_field(&id,&text(&run["current"],"id"),&json!({
                "key":"recipeName","label":"Saved workflow name","value":run["recipeName"],
                "description":"Save the settings and steps as a named workflow you can use with another document."
            }),!state.busy)
        } else { Element::Empty },
        panel_button("workflow-save-template","Save as reusable workflow","save",!state.busy,false,{
            let id=id.clone(); move ||action(&id,"","save-template",json!({}))
        }),
        panel_button("workflow-export-recipe","Export workflow recipe","export",!state.busy,false,{
            let id=id.clone(); move ||action(&id,"","export-recipe",json!({}))
        }),
        caption("You can use manual tools between steps. Stopping leaves completed changes in the document; document edits remain in normal undo history."),
    ]).into_element();
    let results = items(run, "results");
    let details = stack_panel()
        .spacing(16.0)
        .children([
            if run["current"].is_object() {
                current_step(
                    run,
                    if width >= 860.0 { width - 300.0 } else { width },
                    state.busy,
                )
            } else {
                Element::Empty
            },
            preview(run),
            if results.is_empty() {
                Element::Empty
            } else {
                surface(
                    rsx! {StackPanel{spacing:10.0,
                        {icon_heading("Finished documents","check")}
                        {document_outputs(run,&results,true)}
                    }},
                    16.0,
                )
            },
            if text(run, "report").is_empty() {
                Element::Empty
            } else {
                caption(text(run, "report"))
            },
        ])
        .into_element();
    let body = if width >= 860.0 {
        rsx! {Grid{column_definitions:"264,*",column_spacing:20.0,
            Border{vertical_alignment:VerticalAlignment::Top,{sidebar}}
            Border{Grid.column:1,vertical_alignment:VerticalAlignment::Top,{details}}
        }}
    } else {
        stack_panel()
            .spacing(16.0)
            .children([details, sidebar])
            .into_element()
    };
    rsx! {StackPanel{name:"workflow-run",spacing:16.0,
        {page_header(text(run,"title"),status_label(&status))}
        {caption(text(&run["progress"],"label"))}
        ProgressBar{name:"workflow-progress",minimum:0.0,maximum:100.0,value:progress,
            is_indeterminate:status=="running"&&total==0,height:4.0}
        {if width<860.0{run_controls(run)}else{Element::Empty}}
        {body}
    }}
}

#[component(rerender)]
fn Library(data: Rc<Value>, busy: bool, camera_open: bool, width: f64) -> Element {
    let search = use_signal(String::new);
    let category = use_signal(String::new);
    let page = use_signal(|| 0usize);
    let history_page = use_signal(|| 0usize);
    let query = search.get().trim().to_lowercase();
    let templates = data["templates"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut categories = templates
        .iter()
        .map(|item| text(item, "category"))
        .filter(|v| !v.is_empty())
        .collect::<Vec<_>>();
    categories.sort();
    categories.dedup();
    categories.insert(0, String::new());
    let selected_category = category.get();
    let category_index = categories
        .iter()
        .position(|v| v == &selected_category)
        .unwrap_or(0) as i32;
    let category_items = categories
        .iter()
        .map(|value| {
            combo_box_item()
                .child(if value.is_empty() {
                    "All categories".into()
                } else {
                    value.clone()
                })
                .into_element()
        })
        .collect::<Vec<_>>();
    let category_key = categories.join("|");
    let matching = templates
        .iter()
        .filter(|item| {
            let haystack = format!(
                "{} {} {} {}",
                text(item, "title"),
                text(item, "description"),
                text(item, "category"),
                text(item, "keywords")
            )
            .to_lowercase();
            (selected_category.is_empty() || text(item, "category") == selected_category)
                && query.split_whitespace().all(|term| haystack.contains(term))
        })
        .collect::<Vec<_>>();
    let page_count = matching.len().div_ceil(PAGE_SIZE).max(1);
    let index = page.get().min(page_count - 1);
    let cards=matching.iter().skip(index*PAGE_SIZE).take(PAGE_SIZE).map(|item| {
        let id=text(item,"id");
        button().name(format!("workflow-template-{id}")).key(id.clone())
            .automation_properties_name(Some(format!("Start {}",text(item,"title"))))
            .min_height(112.0).padding(16.0).is_enabled(!busy&&!camera_open)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .vertical_alignment(VerticalAlignment::Stretch)
            .horizontal_content_alignment(HorizontalAlignment::Stretch)
            .on_click(move |_|dispatch(json!({"type":"workflow","action":"start","templateId":id})))
            .child(rsx! {Grid{column_definitions:"24,*",column_spacing:12.0,
                Border{vertical_alignment:VerticalAlignment::Top,{icons::icon(&text(item,"icon"),22.0)}}
                StackPanel{Grid.column:1,spacing:6.0,
                    {caption(text(item,"category"))}
                    TextBlock{text:text(item,"title"),font_size:16.0,font_weight:FontWeight::SemiBold,text_wrapping:TextWrapping::Wrap}
                    {caption(text(item,"description"))}
                }
            }}).into_element()
    }).collect::<Vec<_>>();
    let history = data["history"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let history_count = history.len().div_ceil(4).max(1);
    let history_index = history_page.get().min(history_count - 1);
    let history_rows = history
        .iter()
        .skip(history_index * 4)
        .take(4)
        .map(|run| {
            let id = text(run, "id");
            panel_button(
                format!("workflow-history-{id}"),
                format!(
                    "{} · {}",
                    text(run, "title"),
                    status_label(&text(run, "status"))
                ),
                status_icon(&text(run, "status")),
                !busy,
                false,
                move || dispatch(json!({"type":"workflow","action":"restore","runId":id})),
            )
        })
        .collect::<Vec<_>>();
    rsx! {StackPanel{name:"workflow-library",spacing:20.0,
        {page_header("Choose a workflow","Capture a stack, organize documents, or finish a task with the right tools and a review at each stage.")}
        {if !text(&data["active"],"id").is_empty(){panel_button("workflow-library-current","Continue current workflow","workflows",true,true,show_current)}else{Element::Empty}}
        {if history_rows.is_empty(){Element::Empty}else{surface(rsx!{StackPanel{spacing:10.0,
            {icon_heading("Recent workflows","history")}
            {caption("Resume saved progress in its original project. A recovered operation is checked before it can run again.")}
            {action_grid(history_rows,if width>=650.0{2}else{1})}
            Border{is_visible:history_count>1,
                {action_grid([
                    panel_button("workflow-history-previous","Newer workflows","back",history_index>0,false,
                        move||history_page.set(history_index.saturating_sub(1))),
                    panel_button("workflow-history-next","Older workflows","forward",history_index+1<history_count,false,
                        move||history_page.set((history_index+1).min(history_count-1))),
                ],2)}
            }
        }},16.0)}}
        {field_grid([
        labeled_control("Search workflows",text_box().name("workflow-search").key("workflow-search")
            .automation_properties_name(Some("Search workflows".into()))
            .placeholder_text("Search scanning, duplex, organize, text, forms…")
            .min_height(44.0).text(search.get())
            .on_changed(TextBox::text_property(),move|value|{search.set_if_changed(value.clone().unwrap_or_default());page.set_if_changed(0);})
            .into_element()),
        labeled_control("Category",combo_box().name("workflow-category").key(category_key)
            .automation_properties_name(Some("Workflow category".into())).min_width(0.0).min_height(44.0)
            .horizontal_alignment(HorizontalAlignment::Stretch).selected_index(category_index)
            .on_changed(SelectingItemsControl::selected_index_property(),move|index| {
                if let Some(value)=categories.get(*index as usize){category.set_if_changed(value.clone());page.set_if_changed(0);}
            }).children(category_items).into_element()),
        ],if width>=650.0{2}else{1})}
        {caption(format!("{} workflows · Choose a task to review its steps before making changes.",matching.len()))}
        {action_grid(cards,if width>=860.0{3}else if width>=520.0{2}else{1})}
        {if matching.is_empty(){caption("No matching workflows. Try scan, pages, edit, forms, or export.")}else{Element::Empty}}
        Border{is_visible:page_count>1,
            {action_grid([
                panel_button("workflow-library-previous","Previous workflows","back",index>0,false,move||page.set(index.saturating_sub(1))),
                panel_button("workflow-library-next","More workflows","forward",index+1<page_count,false,move||page.set((index+1).min(page_count-1))),
            ],2)}
        }
        {panel_button("workflow-import-recipe","Import workflow recipe","import",!busy,false,
            ||dispatch(json!({"type":"workflow","action":"import-recipe"})))}
        {caption("Recipes contain settings and steps. Source documents and account credentials are kept separately.")}
    }}
}

pub fn view(state: &UiSnapshot, width: f64) -> Element {
    let content_width = design::page_content_width(width);
    let message = text(&state.workflow, "message");
    let error = text(&state.workflow, "error");
    rsx! {ScrollViewer{name:"workflows-scroll",
        horizontal_scroll_bar_visibility:ScrollBarVisibility::Disabled,
        vertical_scroll_bar_visibility:ScrollBarVisibility::Auto,
        StackPanel{spacing:16.0,margin:design::page_gutter(width),max_width:design::PAGE_MAX_WIDTH,
            {if message.is_empty(){Element::Empty}else{caption(message)}}
            {if error.is_empty(){Element::Empty}else{surface(rsx!{StackPanel{spacing:6.0,
                {icon_heading("Needs attention","warning")}{caption(error)}
            }},12.0)}}
            {if has_run(state)&&!yes(&state.workflow,"library"){run_view(state,content_width)}else{rsx!{Library{data:Rc::new(state.workflow.clone()),busy:state.busy,camera_open:state.camera_open,width:content_width}}}}
            {if has_run(state)&&!yes(&state.workflow,"library"){panel_button("workflow-library-return","Workflow library","workflows",!state.busy,false,open)}else{Element::Empty}}
            {if has_run(state)&&yes(&state.workflow,"library"){panel_button("workflow-resume-current","Return to current workflow","workflows",true,true,show_current)}else{Element::Empty}}
        }
    }}
}

/// A single compact return point while working on the retained document canvas.
/// It does not cover the page, capture input, or replace a normal tool drawer.
pub fn companion(state: &UiSnapshot, width: f64) -> Element {
    if !companion_available(state) {
        return Element::Empty;
    }
    let run = &state.workflow["active"];
    let title = format!(
        "{} · {}",
        text(run, "title"),
        text(&run["current"], "title")
    );
    let label = if width < 500.0 {
        "Workflow"
    } else {
        "Return to workflow"
    };
    border().name("workflow-companion").padding((12.0,6.0)).border_thickness((0.0,0.0,0.0,1.0))
        .dynamic_resource(Border::border_brush_property(),"CardStrokeColorDefaultBrush")
        .child(rsx! {Grid{column_definitions:"*,Auto",column_spacing:8.0,
            StackPanel{spacing:3.0,vertical_alignment:VerticalAlignment::Center,
                TextBlock{text:title,font_weight:FontWeight::SemiBold,font_size:13.0,
                    text_trimming:<dyn TextTrimming>::character_ellipsis()}
                {caption(status_label(&text(run,"status")))}
            }
            Border{Grid.column:1,{panel_button("workflow-return",label,"workflows",true,false,show_current)}}
        }}).into_element()
}
