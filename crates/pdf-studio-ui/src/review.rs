//! Annotation tools, selected-object properties and threaded document review.

use crate::{
    dispatch,
    state::{Annotation, UiSnapshot},
    widgets::*,
};
use ferroui_base::layout::HorizontalAlignment;
use ferroui_base::media::TextWrapping;
use ferroui_controls::{primitives::ToggleButton, TextBox};
use ferroui_view::prelude::*;
use serde_json::{json, Value};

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
    stack_panel()
        .spacing(5.0)
        .children([
            caption(label),
            text_box()
                .name(name)
                .key(key)
                .automation_properties_name(Some(label.into()))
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
        ])
        .into_element()
}

pub fn tools_panel(state: &UiSnapshot) -> Element {
    let can_edit = state.selected_id.is_some() && !state.busy && !state.compare_original;
    let picked = selected(state);
    let id = picked.map(|a| a.id.clone());
    let editable = can_edit && !picked.is_some_and(|a| a.locked);
    let selected_id = id.clone();
    let tools = TOOLS
        .iter()
        .map(|(kind, label)| {
            border()
                .margin(2.0)
                .child(tool(label, kind, &state.tool, can_edit))
                .into_element()
        })
        .collect::<Vec<_>>();
    let text_id = id.clone();
    let color_id = id.clone();
    let width_id = id.clone();
    let size_id = id.clone();
    let opacity_id = id.clone();
    let author_id = id.clone();
    let contents_id = id.clone();
    let fill_id = id.clone();
    let text = picked.map_or(state.annotation_text.clone(), |a| a.text.clone());
    let color = picked.map_or(state.annotation_color.clone(), |a| a.color.clone());
    let fill = picked
        .and_then(|a| a.fill.clone())
        .unwrap_or_else(|| state.annotation_fill.clone());
    let color_buttons = [
        "#1a1a1a", "#d13438", "#005fb8", "#107c10", "#8764b8", "#f7630c", "#ffd43b",
    ]
    .into_iter()
    .map(|value| {
        let id = id.clone();
        button()
            .name(format!("annotation-color-{}", &value[1..]))
            .automation_properties_name(Some(format!("Color {value}")))
            .width(32.0)
            .height(32.0)
            .margin(2.0)
            .on_click(move |_| update(id.clone(), "color", json!(value)))
            .child(
                border()
                    .background(value)
                    .width(16.0)
                    .height(16.0)
                    .corner_radius(8.0),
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
        rsx! {
            StackPanel { spacing:8.0,
                {heading(format!("Selected {}{}",label(&annotation.kind).to_lowercase(),if annotation.hidden{" · hidden"}else{""}))}
                WrapPanel {
                    {named_button("annotation-duplicate","Duplicate","duplicate",!locked,false,move ||dispatch(json!({"type":"annotation-duplicate","id":duplicate})))}
                    {named_button("annotation-delete","Delete","delete",!locked,false,move ||dispatch(json!({"type":"annotation-delete","id":delete})))}
                    {named_button("annotation-lock",if locked {"Unlock"} else {"Lock"},"redact",true,false,move ||dispatch(json!({"type":"annotation-update","id":lock,"patch":{"locked":!locked}})))}
                }
                {check_box().name("annotation-hidden").is_checked(Some(annotation.hidden)).is_enabled(!locked)
                    .on_changed(ToggleButton::is_checked_property(),move |value|update(Some(hidden_id.clone()),"hidden",json!(value.unwrap_or(false))))
                    .child("Hide annotation").into_element()}
                {caption("Drag inside the selection to move. Drag a handle to resize. Delete removes it; arrow keys nudge it.")}
            }
        }
    } else {
        rsx! { StackPanel { spacing:7.0,
            {heading("Drawing properties")}
            {caption("Choose a tool, then draw on the page. Use Select to edit an existing mark.")}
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
    let stamp = state.annotation_stamp.clone();
    rsx! {
        StackPanel { spacing:14.0,
            {heading("Annotation tools")}
            WrapPanel { {tools} }
            {caption(if matches!(state.tool.as_str(),"polygon"|"polyline") {
                "Click to add vertices. Double-click or press Enter to finish; Escape cancels."
            } else { "Notes, text and stamps use a click. Other tools use a drag." })}
            {rule()}
            {selection_actions}
            StackPanel { spacing:10.0,is_enabled:editable,
                {field("Text / stamp label","annotation-text",text,move |value|update(text_id.clone(),"text",json!(value)))}
                {select_field("Stamp","annotation-stamp",&[("APPROVED","Approved"),("DRAFT","Draft"),("CONFIDENTIAL","Confidential"),("REVIEWED","Reviewed"),("REJECTED","Rejected")],&stamp,
                    |value|dispatch(json!({"type":"text-option","key":"stamp","value":value})))}
                {value_slider("Text size (pt)","annotation-size",picked.map_or(state.annotation_size,|a|a.size*595.0),6.0,96.0,
                    move |value|update(size_id.clone(),"size",json!(if size_id.is_some(){value/595.0}else{value})))}
                {caption("Stroke and text color")}
                WrapPanel { {color_buttons} }
                {color_field("Custom color","annotation-color",color,color_id,false)}
                {color_field("Fill color or none","annotation-fill",fill,fill_id,true)}
                {value_slider("Stroke width (pt)","annotation-width",picked.map_or(state.annotation_width,|a|a.width*595.0),0.5,12.0,
                    move |value|update(width_id.clone(),"width",json!(if width_id.is_some(){value/595.0}else{value})))}
                {value_slider("Opacity (%)","annotation-opacity",picked.map_or(state.annotation_opacity,|a|a.opacity)*100.0,5.0,100.0,
                    move |value|update(opacity_id.clone(),"opacity",json!(value/100.0)))}
                {line_endings}
                {field("Author","annotation-author",picked.map_or(state.annotation_author.clone(),|a|a.author.clone()),move |value|update(author_id.clone(),"author",json!(value)))}
                {caption("Comment")}
                {text_box().name("annotation-contents").automation_properties_name(Some("Annotation comment".into()))
                    .text(picked.map_or(state.annotation_contents.clone(),|a|a.contents.clone())).accepts_return(true).min_height(76.0)
                    .text_wrapping(TextWrapping::Wrap)
                    .on_changed(TextBox::text_property(),move |value|update(contents_id.clone(),"contents",json!(value))).into_element()}
            }
            {caption("Redactions remove covered content in exported PDFs and images. Editable projects retain source originals.")}
            {rule()}
            Expander { header:"Text recognition",is_expanded:false,
                StackPanel { spacing:10.0,margin:(0.0,12.0),
                    {select_field("OCR language","ocr-option-language",&[("eng","English"),("pol","Polish"),("eng+pol","English + Polish")],&state.ocr_language,
                        |value|dispatch(json!({"type":"ocr-option","key":"language","value":value})))}
                    {action("Recognize text","ocr",can_edit)}
                    TextBox { name:"ocr-text",text:state.ocr_text.clone(),is_read_only:true,accepts_return:true,
                        min_height:100.0,max_height:220.0,text_wrapping:TextWrapping::Wrap,is_visible:!state.ocr_text.is_empty() }
                    {action("Copy recognized text","copy-text",!state.ocr_text.is_empty())}
                }
            }
            {named_button("annotation-deselect","Clear selection","select",selected_id.is_some(),false,||dispatch(json!({"type":"annotation-select","id":null})))}
            {action("Clear all page annotations","remove-annotations",can_edit&&!state.annotations.is_empty())}
        }
    }
}

#[derive(Clone, Copy)]
pub struct CommentInputs {
    pub search: Signal<String>,
    pub filter: Signal<String>,
    pub reply: Signal<String>,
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
                && format!(
                    "{} {} {} {} {}",
                    a.author, a.subject, a.contents, a.text, a.page_name
                )
                .to_lowercase()
                .contains(&query)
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
            .padding(12.0).on_click(move |_|dispatch(json!({"type":"annotation-select","id":id,"pageId":page_id})))
            .child(rsx! {StackPanel {spacing:6.0,
                TextBlock {text:format!("{} · {}",label(&a.kind),if a.author.is_empty(){"You"}else{&a.author}),text_wrapping:TextWrapping::Wrap}
                TextBlock {text:if a.contents.is_empty(){a.text.clone()}else{a.contents.clone()},text_wrapping:TextWrapping::Wrap,max_height:100.0}
                {selection_caption(format!("Page {} · {}{}",a.page_index+1,if a.resolved{"Resolved"}else{"Open"},replies),current)}
            }}).into_element()
    }).collect::<Vec<_>>();
    let picked = source
        .iter()
        .find(|a| Some(&a.id) == state.selected_annotation_id.as_ref());
    let detail = if let Some(a) = picked {
        let id = a.id.clone();
        let resolved_id = a.id.clone();
        let resolved = a.resolved;
        let status_id = a.id.clone();
        let reply_id = a.id.clone();
        let author = state.annotation_author.clone();
        let replies=a.replies.iter().map(|r|surface(rsx! {StackPanel{spacing:5.0,
            {caption(format!("{} · {}",r.author,r.created_at.split('T').next().unwrap_or("")))}
            TextBlock{text:r.contents.clone(),text_wrapping:TextWrapping::Wrap}
        }},10.0)).collect::<Vec<_>>();
        rsx! {StackPanel{spacing:10.0,
            {rule()}
            {heading("Selected comment")}
            {field("Subject","comment-subject",a.subject.clone(),move |value|update(Some(id.clone()),"subject",json!(value)))}
            {select_field("Review status","comment-status",&[("none","No status"),("accepted","Accepted"),("rejected","Rejected"),("cancelled","Cancelled"),("completed","Completed")],&a.status,
                move |value|update(Some(status_id.clone()),"status",json!(value)))}
            {named_button("comment-resolve",if resolved{"Reopen comment"}else{"Resolve comment"},"accept",true,false,
                move ||dispatch(json!({"type":"annotation-resolve","id":resolved_id,"value":!resolved})))}
            {replies}
            {text_box().name("comment-reply").automation_properties_name(Some("Reply to selected comment".into()))
                .text(inputs.reply.get()).placeholder_text("Write a reply…").accepts_return(true).min_height(80.0)
                .text_wrapping(TextWrapping::Wrap).on_changed(TextBox::text_property(),move |value|inputs.reply.set_if_changed(value.clone().unwrap_or_default())).into_element()}
            {named_button("comment-post-reply","Post reply","comments",!inputs.reply.get().trim().is_empty(),true,move ||{
                let contents=inputs.reply.get();
                if !contents.trim().is_empty(){dispatch(json!({"type":"annotation-reply","id":reply_id,"contents":contents,"author":author}));inputs.reply.set(String::new());}
            })}
        }}
    } else {
        caption("Select a comment to read replies, assign a review status, or resolve it.")
    };
    rsx! {StackPanel{spacing:12.0,
        {heading("Document comments")}
        {caption(format!("{} comments across your document",source.len()))}
        WrapPanel {
            {action("Import comments","comments-import",!state.busy&&!state.pages.is_empty())}
            {action("Export comments","comments-export",!state.busy&&!source.is_empty())}
        }
        {field("Search comments","comments-search",inputs.search.get(),move |value|inputs.search.set_if_changed(value.to_string()))}
        {select_field("Show","comments-filter",&[("all","All comments"),("open","Open comments"),("resolved","Resolved comments")],&filter,move |value|inputs.filter.set_if_changed(value.to_string()))}
        {tool("Add a note","note",&state.tool,state.selected_id.is_some()&&!state.busy)}
        {caption(if total==0{"No comments match this view.".to_string()}else if total>200{format!("Showing 200 of {total}. Refine your search to see other comments.")}else{format!("{total} comments")})}
        {rows}
        {detail}
    }}
}
