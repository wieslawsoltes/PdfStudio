//! Annotation tools, selected-object properties and threaded document review.

use crate::{
    dispatch,
    state::{Annotation, AnnotationReply, UiSnapshot},
    widgets::*,
};
use ferroui_base::input::Key;
use ferroui_base::layout::HorizontalAlignment;
use ferroui_base::media::{TextTrimming, TextWrapping};
use ferroui_controls::{
    primitives::{SelectingItemsControl, ToggleButton},
    Button, TextBox,
};
use ferroui_view::prelude::*;
use serde_json::{json, Value};
use std::{cell::Cell, rc::Rc};

pub const TOOLS: &[(&str, &str)] = &[
    ("note", "Note"),
    ("text", "Text"),
    ("text-box", "Text box"),
    ("callout", "Callout"),
    ("ink", "Ink"),
    ("highlight", "Highlight"),
    ("underline", "Underline"),
    ("strikeout", "Strikeout"),
    ("squiggly", "Squiggly"),
    ("line", "Line"),
    ("arrow", "Arrow"),
    ("rectangle", "Rectangle"),
    ("ellipse", "Ellipse"),
    ("polygon", "Polygon"),
    ("polyline", "Polyline"),
    ("stamp", "Stamp"),
    ("redact", "Redact"),
];

pub fn label(kind: &str) -> &str {
    TOOLS
        .iter()
        .find(|(value, _)| *value == kind)
        .map_or(kind, |(_, label)| *label)
}

fn update(id: Option<String>, key: &'static str, value: Value) {
    if let Some(id) = id {
        dispatch(json!({"type":"annotation-update","id":id,"patch":{(key):value}}));
    } else {
        dispatch(json!({"type":"text-option","key":key,"value":value}));
    }
}

fn selected(state: &UiSnapshot) -> Option<&Annotation> {
    state
        .annotations
        .iter()
        .find(|a| Some(&a.id) == state.selected_annotation_id.as_ref())
}

/// TextBox retains an incomplete local draft. Only complete colors cross the
/// document boundary, so typing '#12' never raises a model-validation banner.
fn color_field(
    label: &'static str,
    name: &'static str,
    value: String,
    id: Option<String>,
    fill: bool,
) -> Element {
    let key = format!("{name}-{}", id.as_deref().unwrap_or("draft"));
    labeled_control(
        label,
        text_box()
            .name(name)
            .key(key)
            .automation_properties_name(Some(label.into()))
            .min_width(0.0)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .min_height(44.0)
            .text(value)
            .placeholder_text(if fill { "#RRGGBB or none" } else { "#RRGGBB" })
            .on_changed(TextBox::text_property(), move |value| {
                let value = value.as_deref().unwrap_or_default().trim();
                let valid = value.len() == 7
                    && value.starts_with('#')
                    && value[1..].bytes().all(|b| b.is_ascii_hexdigit());
                if valid {
                    update(
                        id.clone(),
                        if fill { "fill" } else { "color" },
                        json!(value),
                    );
                } else if fill && value.eq_ignore_ascii_case("none") {
                    update(id.clone(), "fill", Value::Null);
                }
            })
            .into_element(),
    )
}

/// A categorized catalog shared by the properties panel and the All tools view.
pub fn tool_catalog(state: &UiSnapshot) -> Element {
    let can_edit = state.selected_id.is_some() && !state.busy && !state.compare_original;
    let group = |title: &'static str, kinds: &[&str]| {
        let tools = TOOLS
            .iter()
            .filter(|(kind, _)| kinds.contains(kind))
            .map(|(kind, label)| {
                panel_button(
                    format!("tool-{kind}"),
                    *label,
                    kind,
                    can_edit,
                    state.tool == *kind,
                    move || dispatch(json!({"type":"tool","tool":kind})),
                )
            })
            .collect::<Vec<_>>();
        rsx! {StackPanel{spacing:8.0,{heading(title)}{action_grid(tools,2)}}}
    };
    rsx! {StackPanel{spacing:13.0,
        {group("Text & notes",&["note","text","text-box","callout"])}
        {group("Text markup",&["highlight","underline","strikeout","squiggly"])}
        {group("Drawing",&["ink","line","arrow","rectangle","ellipse","polygon","polyline"])}
        {group("Stamps & redaction",&["stamp","redact"])}
    }}
}

fn tool_picker(state: &UiSnapshot, enabled: bool) -> Element {
    let active = if selected(state).is_some() {
        "select"
    } else {
        state.tool.as_str()
    };
    let index = TOOLS
        .iter()
        .position(|(kind, _)| *kind == active)
        .map_or(0, |index| index + 1);
    let choices = std::iter::once(("select", "Select annotations"))
        .chain(TOOLS.iter().copied())
        .map(|(kind, label)| {
            combo_box_item()
                .child(button_content(label, kind))
                .into_element()
        })
        .collect::<Vec<_>>();
    let quick = [
        ("note", "Note"),
        ("highlight", "Highlight"),
        ("ink", "Ink"),
        ("select", "Select"),
    ]
    .into_iter()
    .map(|(kind, label)| {
        panel_button(
            format!("annotation-quick-{kind}"),
            label,
            kind,
            enabled,
            active == kind,
            move || dispatch(json!({"type":"tool","tool":kind})),
        )
    })
    .collect::<Vec<_>>();
    rsx! {StackPanel{spacing:12.0,
        {section_header("Markup tools","Choose a tool, then work directly on the page.")}
        {combo_box().name("annotation-tool").automation_properties_name(Some("Annotation tool".into()))
            .horizontal_alignment(HorizontalAlignment::Stretch).min_height(44.0).is_enabled(enabled)
            .selected_index(index as i32)
            .on_changed(SelectingItemsControl::selected_index_property(),|index| {
                let kind = if *index == 0 { Some("select") } else {
                    usize::try_from(*index - 1).ok().and_then(|index|TOOLS.get(index).map(|(kind,_)|*kind))
                };
                if let Some(kind) = kind {
                    let current = crate::snapshot();
                    let active = if selected(&current).is_some() {
                        "select"
                    } else {
                        current.tool.as_str()
                    };
                    if active != kind {
                        dispatch(json!({"type":"tool","tool":kind}));
                    }
                }
            }).children(choices).into_element()}
        {action_grid(quick,2)}
        Expander{name:"annotation-tool-catalog",AutomationProperties.name:Some("All drawing and markup tools".into()),header:expander_heading("All drawing and markup tools","annotate"),
            horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
            StackPanel{spacing:12.0,margin:(0.0,12.0),{tool_catalog(state)}}
        }
        {caption(if matches!(state.tool.as_str(),"polygon"|"polyline") {
            "Click to add vertices. Double-click or press Enter to finish; Escape cancels."
        } else { "Notes, text and stamps use a click. Other tools use a drag. Select an existing mark to edit its properties." })}
    }}
}

pub fn tools_panel(state: &UiSnapshot) -> Element {
    let can_edit = state.selected_id.is_some() && !state.busy && !state.compare_original;
    let picked = selected(state);
    let kind = picked.map_or(state.tool.as_str(), |a| a.kind.as_str());
    let text_tool = matches!(kind, "text" | "text-box" | "callout" | "stamp");
    let stamp_tool = kind == "stamp";
    let note_tool = kind == "note";
    let fill_tool = matches!(
        kind,
        "text-box" | "callout" | "rectangle" | "ellipse" | "polygon"
    );
    let stroke_tool = matches!(
        kind,
        "ink"
            | "line"
            | "arrow"
            | "rectangle"
            | "ellipse"
            | "polygon"
            | "polyline"
            | "callout"
            | "text-box"
    );
    let id = picked.map(|a| a.id.clone());
    let editable = can_edit && !picked.is_some_and(|a| a.locked);
    let text_id = id.clone();
    let color_id = id.clone();
    let width_id = id.clone();
    let size_id = id.clone();
    let opacity_id = id.clone();
    let author_id = id.clone();
    let contents_id = id.clone();
    let fill_id = id.clone();
    let text = picked.map_or_else(
        || {
            if stamp_tool {
                state.annotation_stamp.clone()
            } else {
                state.annotation_text.clone()
            }
        },
        |a| a.text.clone(),
    );
    let color = picked.map_or(state.annotation_color.clone(), |a| a.color.clone());
    let fill = picked.map_or_else(
        || state.annotation_fill.clone(),
        |a| a.fill.clone().unwrap_or_else(|| "none".into()),
    );
    let color_buttons = [
        "#1a1a1a", "#d13438", "#005fb8", "#107c10", "#8764b8", "#f7630c", "#ffd43b",
    ]
    .into_iter()
    .map(|value| {
        let id = id.clone();
        button()
            .name(format!("annotation-color-{}", &value[1..]))
            .automation_properties_name(Some(format!("Color {value}")))
            .min_width(44.0)
            .height(44.0)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .class(if color.eq_ignore_ascii_case(value) {
                "accent"
            } else {
                ""
            })
            .on_click(move |_| update(id.clone(), "color", json!(value)))
            .child(
                border()
                    .background(value)
                    .width(20.0)
                    .height(20.0)
                    .corner_radius(10.0),
            )
            .into_element()
    })
    .collect::<Vec<_>>();
    let selection_actions = if let Some(annotation) = picked {
        let duplicate = annotation.id.clone();
        let delete = annotation.id.clone();
        let lock = annotation.id.clone();
        let locked = annotation.locked;
        let hidden_id = annotation.id.clone();
        let copy = annotation.id.clone();
        let cut = annotation.id.clone();
        let front = annotation.id.clone();
        let back = annotation.id.clone();
        rsx! {
            StackPanel { spacing:8.0,
                {heading(format!("Selected {}{}",label(&annotation.kind).to_lowercase(),if annotation.hidden{" · hidden"}else{""}))}
                {action_grid([
                    panel_button("annotation-duplicate","Duplicate","duplicate",can_edit&&!locked,false,move ||dispatch(json!({"type":"annotation-duplicate","id":duplicate}))),
                    panel_button("annotation-delete","Delete","delete",can_edit&&!locked,false,move ||dispatch(json!({"type":"annotation-delete","id":delete}))),
                    panel_button("annotation-lock",if locked {"Unlock"} else {"Lock"},if locked{"unlock"}else{"lock"},can_edit,false,move ||dispatch(json!({"type":"annotation-update","id":lock,"patch":{"locked":!locked}}))),
                    panel_button("annotation-deselect","Deselect","select",true,false,||dispatch(json!({"type":"annotation-select","id":null})))
                ],2)}
                {check_box().name("annotation-hidden").min_height(44.0).is_checked(Some(annotation.hidden)).is_enabled(can_edit&&!locked)
                    .on_changed(ToggleButton::is_checked_property(),move |value|update(Some(hidden_id.clone()),"hidden",json!(value.unwrap_or(false))))
                    .child("Hide annotation").into_element()}
                {caption("Drag inside the selection to move. Drag a handle to resize. Delete removes it; arrow keys nudge it.")}
                Expander{name:"annotation-arrangement",AutomationProperties.name:Some("Clipboard & arrangement".into()),header:expander_heading("Clipboard & arrangement","paste"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                    StackPanel{spacing:8.0,margin:(0.0,10.0),
                        {action_grid([
                            panel_button("annotation-copy","Copy","copy",can_edit,false,move ||dispatch(json!({"type":"annotation-copy","id":copy}))),
                            panel_button("annotation-cut","Cut","cut",can_edit&&!locked,false,move ||dispatch(json!({"type":"annotation-cut","id":cut}))),
                            panel_button("annotation-paste","Paste","paste",can_edit&&state.can_paste_annotation,false,||crate::command("annotation-paste"))
                        ],3)}
                        {action_grid([
                            panel_button("annotation-front","Bring to front","up",can_edit&&!locked,false,move ||dispatch(json!({"type":"annotation-layer","id":front,"direction":"front"}))),
                            panel_button("annotation-back","Send to back","down",can_edit&&!locked,false,move ||dispatch(json!({"type":"annotation-layer","id":back,"direction":"back"})))
                        ],2)}
                        {caption("Copy, cut, and paste work between pages in this workspace. Use Ctrl/Cmd+C, X, or V.")}
                    }}
            }
        }
    } else {
        rsx! { StackPanel { spacing:7.0,
            {heading("Drawing properties")}
            {caption("Choose a tool, then draw on the page. Use Select to edit an existing mark.")}
            {panel_button("annotation-paste","Paste annotation","paste",can_edit&&state.can_paste_annotation,false,||crate::command("annotation-paste"))}
        } }
    };
    let line_endings = if let Some(annotation) =
        picked.filter(|a| matches!(a.kind.as_str(), "line" | "arrow" | "polyline" | "callout"))
    {
        let start_id = annotation.id.clone();
        let end_id = annotation.id.clone();
        rsx! {
            StackPanel { spacing:8.0,
                {select_field("Start ending","annotation-start-ending",&[("none","None"),("open-arrow","Open arrow"),("closed-arrow","Filled arrow"),("circle","Circle"),("square","Square"),("diamond","Diamond")],&annotation.start_ending,
                    move |value|update(Some(start_id.clone()),"startEnding",json!(value)))}
                {select_field("End ending","annotation-end-ending",&[("none","None"),("open-arrow","Open arrow"),("closed-arrow","Filled arrow"),("circle","Circle"),("square","Square"),("diamond","Diamond")],&annotation.end_ending,
                    move |value|update(Some(end_id.clone()),"endEnding",json!(value)))}
            }
        }
    } else {
        Element::Empty
    };
    let stamp = picked.map_or(state.annotation_stamp.clone(), |a| a.text.clone());
    let stamp_id = id.clone();
    rsx! {
        StackPanel { spacing:16.0,
            {if picked.is_none(){tool_picker(state,can_edit)}else{Element::Empty}}
            {if picked.is_none(){rule()}else{Element::Empty}}
            {selection_actions}
            StackPanel { spacing:10.0,is_enabled:editable,
                StackPanel{spacing:10.0,is_visible:text_tool,
                    {field(if stamp_tool{"Stamp label"}else{"Text"},"annotation-text",text,move |value|{
                        if stamp_tool&&text_id.is_none(){dispatch(json!({"type":"text-option","key":"stamp","value":value}));}
                        else{update(text_id.clone(),"text",json!(value));}
                    })}
                }
                Border{is_visible:kind=="stamp",
                    {select_field("Stamp","annotation-stamp",&[("APPROVED","Approved"),("DRAFT","Draft"),("CONFIDENTIAL","Confidential"),("REVIEWED","Reviewed"),("REJECTED","Rejected")],&stamp,
                        move |value|{
                            if stamp_id.is_some(){update(stamp_id.clone(),"text",json!(value));}
                            else{dispatch(json!({"type":"text-option","key":"stamp","value":value}));}
                        })}
                }
                Border{is_visible:text_tool||note_tool,
                    {value_slider(if note_tool{"Note size (pt)"}else{"Text size (pt)"},"annotation-size",picked.map_or(state.annotation_size,|a|a.size*595.0),6.0,96.0,
                        move |value|update(size_id.clone(),"size",json!(if size_id.is_some(){value/595.0}else{value})))}
                }
                {heading("Appearance")}
                {action_grid(color_buttons,4)}
                {color_field("Custom color","annotation-color",color,color_id,false)}
                Border{is_visible:fill_tool,{color_field("Fill color or none","annotation-fill",fill,fill_id,true)}}
                Border{is_visible:stroke_tool,
                    {value_slider("Stroke width (pt)","annotation-width",picked.map_or(state.annotation_width,|a|a.width*595.0),0.5,12.0,
                        move |value|update(width_id.clone(),"width",json!(if width_id.is_some(){value/595.0}else{value})))}
                }
                {value_slider("Opacity (%)","annotation-opacity",picked.map_or(state.annotation_opacity,|a|a.opacity)*100.0,5.0,100.0,
                    move |value|update(opacity_id.clone(),"opacity",json!(value/100.0)))}
                {line_endings}
                Expander{horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,name:"annotation-comment-group",AutomationProperties.name:Some("Comment details".into()),header:expander_heading("Comment details","comments"),is_expanded:note_tool,
                    StackPanel{spacing:10.0,margin:(0.0,10.0),
                        {field("Author","annotation-author",picked.map_or(state.annotation_author.clone(),|a|a.author.clone()),move |value|update(author_id.clone(),"author",json!(value)))}
                        {caption("Comment")}
                        {text_box().name("annotation-contents").automation_properties_name(Some("Annotation comment".into()))
                            .text(picked.map_or(state.annotation_contents.clone(),|a|a.contents.clone())).accepts_return(true).min_height(76.0)
                            .text_wrapping(TextWrapping::Wrap)
                            .on_changed(TextBox::text_property(),move |value|update(contents_id.clone(),"contents",json!(value))).into_element()}
                    }
                }
            }
            Border{is_visible:kind=="redact",
                {caption("Redactions remove covered content in exported PDFs and images. Editable projects retain source originals.")}
            }
            {rule()}
            Expander{name:"annotation-page-actions",AutomationProperties.name:Some("Page annotation actions".into()),header:expander_heading("Page annotation actions","annotate"),is_visible:!state.annotations.is_empty(),
                horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                StackPanel{spacing:12.0,margin:(0.0,12.0),
                    {caption("These actions apply to every annotation on the current page.")}
                    {panel_button("remove-annotations","Clear page annotations","delete",can_edit&&!state.annotations.is_empty(),false,||crate::command("remove-annotations"))}
                }
            }
            {if picked.is_some(){rule()}else{Element::Empty}}
            {if picked.is_some(){tool_picker(state,can_edit)}else{Element::Empty}}
        }
    }
}

#[derive(Clone, Copy)]
pub struct CommentInputs {
    pub search: Signal<String>,
    pub filter: Signal<String>,
    pub reply: Signal<String>,
}

#[derive(Clone, PartialEq)]
struct ReplyDraft {
    original: AnnotationReply,
    author: String,
    contents: String,
    submitted: bool,
}

impl ReplyDraft {
    fn new(reply: AnnotationReply) -> Self {
        Self {
            author: reply.author.clone(),
            contents: reply.contents.clone(),
            original: reply,
            submitted: false,
        }
    }

    fn valid(&self) -> bool {
        let valid_text = |value: &str, maximum| {
            value.encode_utf16().count() <= maximum
                && !value
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        };
        !self.contents.trim().is_empty()
            && valid_text(&self.author, 1000)
            && valid_text(&self.contents, 100_000)
    }

    fn conflicts(&self, reply: &AnnotationReply) -> bool {
        self.original.author != reply.author
            || self.original.contents != reply.contents
            || self.original.modified_at != reply.modified_at
    }
}

fn edit_reply_draft(draft: Signal<Option<ReplyDraft>>, key: &str, value: String) {
    let mut next = draft.get_untracked();
    if let Some(current) = &mut next {
        if key == "author" {
            current.author = value;
        } else {
            current.contents = value;
        }
    }
    draft.set_if_changed(next);
}

fn save_reply_draft(annotation_id: &str, reply_id: &str, draft: Signal<Option<ReplyDraft>>) {
    let Some(mut current) = draft.get_untracked() else {
        return;
    };
    if !current.valid() || current.submitted {
        return;
    }
    let command = json!({
        "type":"annotation-reply-update", "id":annotation_id, "replyId":reply_id,
        "patch":{"author":current.author,"contents":current.contents},
        "expected":{"author":current.original.author,"contents":current.original.contents,
                    "modifiedAt":current.original.modified_at},
        "coalesce":false,
    });
    current.submitted = true;
    draft.set(Some(current));
    dispatch(command);
}

/// Each keyed reply owns its draft; typing never writes document history.
#[component(rerender)]
fn ReplyCard(
    annotation_id: String,
    reply: AnnotationReply,
    busy: bool,
    error: Option<String>,
) -> Element {
    let draft = use_signal(|| None::<ReplyDraft>);
    let editor = use_hook(NodeRef::<TextBox>::new);
    let edit_button = use_hook(NodeRef::<Button>::new);
    let was_editing = use_hook(|| Rc::new(Cell::new(false)));
    use_effect_with((reply.clone(), error), move |(reply, error)| {
        let Some(mut current) = draft.get_untracked() else {
            return;
        };
        if current.submitted {
            if current.author == reply.author && current.contents == reply.contents {
                draft.set(None);
            } else if error.is_some() || current.conflicts(reply) {
                // Keep a rejected draft available instead of discarding typed text.
                current.submitted = false;
                draft.set(Some(current));
            }
        }
    });
    let value = draft.get();
    let editing = value.is_some();
    use_effect_with(editing, move |editing| {
        if was_editing.replace(*editing) && !*editing {
            if let Some(button) = edit_button.get_untracked() {
                button.focus();
            }
        }
    });
    let edited = reply.modified_at != reply.created_at;
    let edit_reply = reply.clone();
    let delete_root = annotation_id.clone();
    let delete_reply = reply.id.clone();
    let editor_view = if let Some(value) = value {
        let conflicts = value.conflicts(&reply);
        let changed = value.author != reply.author || value.contents != reply.contents;
        let valid = value.valid();
        let pending = value.submitted;
        let save_root = annotation_id.clone();
        let save_reply = reply.id.clone();
        rsx! {StackPanel{spacing:8.0,
            Border{is_enabled:!busy&&!pending,
                {field("Author",format!("comment-reply-author-{}",reply.id),value.author,
                    move |value|edit_reply_draft(draft,"author",value.to_string()))}}
            {text_box().name(format!("comment-reply-editor-{}",reply.id)).node_ref(editor)
                .automation_properties_name(Some("Edit reply text".into()))
                .text(value.contents).accepts_return(true).min_height(80.0).max_height(180.0)
                .text_wrapping(TextWrapping::Wrap).is_enabled(!busy&&!pending)
                .on_loaded(move |_|{if let Some(editor)=editor.get_untracked(){editor.focus();}})
                .on_changed(TextBox::text_property(),move |value|edit_reply_draft(draft,"contents",value.clone().unwrap_or_default()))
                .on_key_down(move |event|{if event.key==Key::Escape{event.set_handled(true);draft.set(None);}})
                .into_element()}
            Border{is_visible:conflicts,{caption("This reply changed while you were editing. Cancel to load its latest text.")}}
            Border{is_visible:!valid,{caption("Enter reply text before saving (up to 100,000 characters).")}}
            {action_grid([
                panel_button(format!("comment-reply-save-{}",reply.id),if pending{"Saving…"}else{"Save reply"},"accept",
                    !busy&&!pending&&!conflicts&&changed&&valid,true,
                    move ||save_reply_draft(&save_root,&save_reply,draft)),
                panel_button(format!("comment-reply-cancel-{}",reply.id),"Cancel","close",true,false,move ||draft.set(None))
            ],2)}
        }}
    } else {
        Element::Empty
    };
    surface(
        rsx! {StackPanel{spacing:6.0,
            StackPanel{spacing:2.0,
                {caption(if reply.author.is_empty(){"You".to_string()}else{reply.author.clone()})}
                {caption(format!("{}{}",reply.created_at.split('T').next().unwrap_or(""),if edited{" · edited"}else{""}))}
            }
            TextBlock{is_visible:!editing,text:reply.contents.clone(),text_wrapping:TextWrapping::Wrap}
            Border{is_visible:!editing,
                {action_grid([
                    button().name(format!("comment-reply-edit-{}",reply.id)).node_ref(edit_button)
                        .automation_properties_name(Some("Edit reply".into()))
                        .tool_tip_tip(Some(Rc::new("Edit reply".to_string()) as ferroui_base::BoxedValue))
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .vertical_alignment(ferroui_base::layout::VerticalAlignment::Stretch)
                        .horizontal_content_alignment(HorizontalAlignment::Stretch)
                        .min_width(44.0).min_height(44.0).is_enabled(!busy)
                        .on_click(move |_|draft.set(Some(ReplyDraft::new(edit_reply.clone()))))
                        .child(button_content("Edit reply","edit")).into_element(),
                    button().name(format!("comment-reply-delete-{}",reply.id))
                        .automation_properties_name(Some("Delete reply and nested replies".into()))
                        .tool_tip_tip(Some(Rc::new("Delete reply and nested replies".to_string()) as ferroui_base::BoxedValue))
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .vertical_alignment(ferroui_base::layout::VerticalAlignment::Stretch)
                        .horizontal_content_alignment(HorizontalAlignment::Stretch)
                        .min_width(44.0).min_height(44.0).is_enabled(!busy)
                        .on_click(move |_|dispatch(json!({"type":"annotation-reply-delete","id":delete_root,"replyId":delete_reply})))
                        .child(button_content("Delete reply","delete")).into_element()
                ],2)}
            }
            {editor_view}
        }},
        10.0,
    )
}

pub fn comments_panel(state: &UiSnapshot, inputs: CommentInputs) -> Element {
    let source = if state.comments.is_empty() {
        &state.annotations
    } else {
        &state.comments
    };
    let query = inputs.search.get().to_lowercase();
    let filter = inputs.filter.get();
    let filtered = source
        .iter()
        .filter(|a| {
            let matches_status = match filter.as_str() {
                "open" => !a.resolved,
                "resolved" => a.resolved,
                _ => true,
            };
            matches_status
                && (query.is_empty()
                    || [&a.author, &a.subject, &a.contents, &a.text, &a.page_name]
                        .iter()
                        .any(|value| value.to_lowercase().contains(&query))
                    || a.replies.iter().any(|reply| {
                        reply.author.to_lowercase().contains(&query)
                            || reply.contents.to_lowercase().contains(&query)
                    }))
        })
        .collect::<Vec<_>>();
    let total = filtered.len();
    let rows=filtered.into_iter().take(200).map(|a|{
        let id=a.id.clone();let page_id=a.page_id.clone();
        let current=state.selected_annotation_id.as_deref()==Some(&a.id);
        let replies=match a.replies.len(){0=>String::new(),1=>" · 1 reply".into(),count=>format!(" · {count} replies")};
        button().name(format!("comment-{}",a.id)).key(a.id.clone())
            .automation_properties_name(Some(format!("{} by {}, page {}",label(&a.kind),a.author,a.page_index+1)))
            .class(if current{"accent"}else{""}).horizontal_alignment(HorizontalAlignment::Stretch)
            .horizontal_content_alignment(HorizontalAlignment::Stretch).min_height(44.0)
            .padding(12.0).on_click(move |_|dispatch(json!({"type":"annotation-select","id":id,"pageId":page_id})))
            .child(rsx! {StackPanel {spacing:6.0,
                {button_content(format!("{} · {}",label(&a.kind),if a.author.is_empty(){"You"}else{&a.author}),&a.kind)}
                TextBlock {text:if a.contents.is_empty(){a.text.clone()}else{a.contents.clone()},text_wrapping:TextWrapping::Wrap,max_lines:3,text_trimming:<dyn TextTrimming>::character_ellipsis()}
                {selection_caption(format!("Page {} · {}{}",a.page_index+1,if a.resolved{"Resolved"}else{"Open"},replies),current)}
            }}).into_element()
    }).collect::<Vec<_>>();
    let picked = source
        .iter()
        .find(|a| Some(&a.id) == state.selected_annotation_id.as_ref());
    let body = if let Some(a) = picked {
        let id = a.id.clone();
        let resolved_id = a.id.clone();
        let resolved = a.resolved;
        let status_id = a.id.clone();
        let contents_id = a.id.clone();
        let reply_id = a.id.clone();
        let author = state.annotation_author.clone();
        let replies=a.replies.iter().map(|r|rsx! {ReplyCard{key:format!("{}:{}",a.id,r.id),
            annotation_id:a.id.clone(),reply:r.clone(),busy:state.busy,error:state.error.clone()
        }}).collect::<Vec<_>>();
        rsx! {StackPanel{name:"comment-thread",spacing:12.0,
            {panel_button("comment-back","Back to comments","back",true,false,||dispatch(json!({"type":"annotation-select","id":null})))}
            TextBlock{text:format!("{} · {}",label(&a.kind),if a.author.is_empty(){"You"}else{&a.author}),font_size:16.0,text_wrapping:TextWrapping::Wrap}
            {caption(format!("Page {} · {}",a.page_index+1,if a.resolved{"Resolved"}else{"Open"}))}
            StackPanel{spacing:10.0,is_enabled:!a.locked&&!state.busy,
                {field("Subject","comment-subject",a.subject.clone(),move |value|update(Some(id.clone()),"subject",json!(value)))}
                {caption("Comment")}
                {text_box().name("comment-contents").automation_properties_name(Some("Comment text".into()))
                    .text(a.contents.clone()).accepts_return(true).min_height(80.0).text_wrapping(TextWrapping::Wrap)
                    .on_changed(TextBox::text_property(),move |value|update(Some(contents_id.clone()),"contents",json!(value))).into_element()}
            }
            {select_field("Review status","comment-status",&[("none","No status"),("accepted","Accepted"),("rejected","Rejected"),("cancelled","Cancelled"),("completed","Completed")],&a.status,
                move |value|update(Some(status_id.clone()),"status",json!(value)))}
            {panel_button("comment-resolve",if resolved{"Reopen comment"}else{"Resolve comment"},"accept",!state.busy,false,
                move ||dispatch(json!({"type":"annotation-resolve","id":resolved_id,"value":!resolved})))}
            {rule()}
            {heading(if a.replies.len()==1{"1 reply".into()}else{format!("{} replies",a.replies.len())})}
            {replies}
            {text_box().name("comment-reply").automation_properties_name(Some("Reply to selected comment".into()))
                .text(inputs.reply.get()).placeholder_text("Write a reply…").accepts_return(true).min_height(80.0)
                .text_wrapping(TextWrapping::Wrap).on_changed(TextBox::text_property(),move |value|inputs.reply.set_if_changed(value.clone().unwrap_or_default())).into_element()}
            {panel_button("comment-post-reply","Post reply","comments",!inputs.reply.get().trim().is_empty()&&!state.busy,true,move ||{
                let contents=inputs.reply.get();
                if !contents.trim().is_empty(){dispatch(json!({"type":"annotation-reply","id":reply_id,"contents":contents,"author":author}));inputs.reply.set(String::new());}
            })}
        }}
    } else {
        rsx! {StackPanel{spacing:12.0,
            {caption(format!("{} comments across your document",source.len()))}
            {field("Search comments","comments-search",inputs.search.get(),move |value|inputs.search.set_if_changed(value.to_string()))}
            {select_field("Show","comments-filter",&[("all","All comments"),("open","Open comments"),("resolved","Resolved comments")],&filter,move |value|inputs.filter.set_if_changed(value.to_string()))}
            {panel_button("tool-note","Add a note","note",state.selected_id.is_some()&&!state.busy,state.tool=="note",||dispatch(json!({"type":"tool","tool":"note"})))}
            {caption(if total==0{"No comments match this view.".to_string()}else if total>200{format!("Showing 200 of {total}. Refine your search to see other comments.")}else{format!("{total} comments")})}
            {rows}
        }}
    };
    rsx! {StackPanel{name:"comments-panel",spacing:12.0,
        {body}
        {rule()}
        {icon_heading("Review files","comments")}
        {action_grid([
            panel_button("comments-import","Import comments","comments-import",!state.busy&&!state.pages.is_empty(),false,||crate::command("comments-import")),
            panel_button("comments-export","Export comments","comments-export",!state.busy&&!source.is_empty(),false,||crate::command("comments-export"))
        ],2)}
        {caption("Import or export annotations and replies as XFDF.")}
    }}
}
