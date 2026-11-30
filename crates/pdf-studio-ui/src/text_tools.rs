//! Story composition and exact text matches use the shared Fluent inspector.
//! Lists are paged; only the focused task exposes its detailed controls.
use crate::{command, dispatch, state::UiSnapshot, widgets::*};
use ferroui_base::layout::HorizontalAlignment;
use ferroui_base::media::TextWrapping;
use ferroui_controls::{
    primitives::{SelectingItemsControl, ToggleButton},
    TextBox,
};
use ferroui_view::prelude::*;
use serde_json::{json, Value};

fn items(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn flag(value: &Value, key: &str) -> bool {
    value[key].as_bool().unwrap_or(false)
}
fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_owned()
}
fn option(key: &'static str, value: Value) {
    if crate::snapshot().document_tools["draft"][key] != value {
        dispatch(json!({"type":"doc-option","key":key,"value":value}));
    }
}
fn input(draft: &Value, label: &'static str, key: &'static str) -> Element {
    field(
        label,
        format!("doc-{key}"),
        text(draft, key),
        move |value| option(key, json!(value)),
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
        format!("doc-{key}"),
        values,
        &text(draft, key),
        move |value| option(key, json!(value)),
    )
}
fn section(title: &'static str, icon: &str, content: Element) -> Element {
    let name = format!(
        "text-section-{}",
        title
            .chars()
            .map(|ch| if ch.is_ascii_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                '-'
            })
            .collect::<String>()
    );
    inspector_group(name, title, icon, content)
}
fn action(name: &'static str, label: &'static str, icon: &str, enabled: bool) -> Element {
    panel_button(name, label, icon, enabled, false, move || command(name))
}
fn multiline(draft: &Value, name: &'static str, label: &'static str) -> Element {
    text_box()
        .name(format!("doc-{name}"))
        .automation_properties_name(Some(label.into()))
        .min_width(0.0)
        .text(text(draft, name))
        .accepts_return(true)
        .text_wrapping(TextWrapping::Wrap)
        .min_height(140.0)
        .max_height(260.0)
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .on_changed(TextBox::text_property(), move |value| {
            option(name, json!(value.as_deref().unwrap_or_default()))
        })
        .into_element()
}
fn header(state: &UiSnapshot, description: &str) -> Element {
    let tools = &state.document_tools;
    rsx! {StackPanel{spacing:10.0,
        {caption(description)}
        {if flag(tools,"available") {action("doc-tools-inspect",if flag(tools,"loaded"){"Refresh document details"}else{"Inspect PDF"},"refresh",!state.busy)} else {action("import","Open PDF","import",!state.busy)}}
        Border{is_visible:flag(tools,"loaded")&&!flag(tools,"editable"),
            {caption("This PDF is available for inspection. Content editing requires an editable source revision.")}
        }
    }}
}
fn pager(key: &'static str, page: usize, count: usize, size: usize) -> Element {
    if count <= size {
        return Element::Empty;
    }
    panel_action_rows([
        panel_button(
            format!("doc-{key}-back"),
            "Previous",
            "back",
            page > 0,
            false,
            move || option(key, json!(page.saturating_sub(1).to_string())),
        ),
        panel_button(
            format!("doc-{key}-next"),
            "Next",
            "forward",
            (page + 1) * size < count,
            false,
            move || option(key, json!((page + 1).to_string())),
        ),
    ])
}
fn font_field(state: &UiSnapshot, draft: &Value) -> Element {
    let mut fonts = vec![("default".to_string(), "Default font".to_string())];
    for (key, label) in [
        ("Helvetica", "Helvetica"),
        ("Helvetica-Bold", "Helvetica Bold"),
        ("Times-Roman", "Times"),
        ("Times-Bold", "Times Bold"),
        ("Courier", "Courier"),
    ] {
        fonts.push((format!("standard:{key}"), label.into()));
    }
    for font in items(&state.pdf_editing["textFonts"]) {
        let key = text(font, "key");
        if !key.is_empty() && !fonts.iter().any(|(known, _)| *known == key) {
            fonts.push((key, text(font, "label")));
        }
    }
    let current = text(draft, "storyFont");
    if !current.is_empty() && !fonts.iter().any(|(key, _)| *key == current) {
        fonts.insert(0, (current.clone(), "Current story face".into()));
    }
    let index = fonts
        .iter()
        .position(|(key, _)| *key == current)
        .unwrap_or(0) as i32;
    let children = fonts
        .iter()
        .map(|(_, label)| combo_box_item().child(label.clone()).into_element())
        .collect::<Vec<_>>();
    labeled_control(
        "Font",
        combo_box()
            .name("doc-storyFont")
            .automation_properties_name(Some("Story font".into()))
            .min_width(0.0)
            .min_height(44.0)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .selected_index(index)
            .on_changed(
                SelectingItemsControl::selected_index_property(),
                move |index| {
                    if let Some((key, _)) = fonts.get(*index as usize) {
                        option("storyFont", json!(key));
                    }
                },
            )
            .children(children)
            .into_element(),
    )
}

pub fn stories_panel(state: &UiSnapshot) -> Element {
    let tools = &state.document_tools;
    let draft = &tools["draft"];
    let loaded = flag(tools, "loaded") && !state.busy;
    let editable = loaded && flag(tools, "editable");
    let stories = items(&tools["data"]["stories"]);
    let story_page = text(draft, "storyListPage")
        .parse::<usize>()
        .unwrap_or(0)
        .min(stories.len().saturating_sub(1) / 12);
    let selected = text(draft, "storyId");
    let saved = stories
        .iter()
        .find(|entry| entry["story"]["id"].as_str() == Some(selected.as_str()));
    let story_rows = stories
        .iter()
        .skip(story_page * 12)
        .take(12)
        .enumerate()
        .map(|(index, stored)| {
            let story = &stored["story"];
            let id = text(story, "id");
            let active = id == selected;
            let label = format!("{} · {} frames", id, items(&story["frames"]).len());
            panel_button(
                format!("doc-story-item-{}", story_page * 12 + index),
                label,
                "text",
                loaded,
                active,
                move || dispatch(json!({"type":"doc-story-select","id":id})),
            )
        })
        .collect::<Vec<_>>();
    let preview = &tools["storyPreview"];
    let frames = items(&preview["frames"]);
    let frame_page = text(draft, "storyFramePage")
        .parse::<usize>()
        .unwrap_or(0)
        .min(frames.len().saturating_sub(1) / 20);
    let frame_rows=frames.iter().skip(frame_page*20).take(20).map(|frame| {
        let index=frame["index"].as_u64().unwrap_or(0);let page=frame["page"].as_u64().unwrap_or(0);
        let start=frame["source_start"].as_u64().unwrap_or(0);let end=frame["source_end"].as_u64().unwrap_or(0);
        surface(rsx!{StackPanel{spacing:5.0,
            {heading(format!("Frame {} · page {}",index+1,page+1))}
            {caption(format!("{} lines · source bytes {}–{}",items(&frame["layout"]["lines"]).len(),start,end))}
        }},10.0)
    }).collect::<Vec<_>>();
    let preview_warnings = items(&preview["warnings"])
        .iter()
        .take(12)
        .filter_map(|value| value.as_str())
        .map(caption)
        .collect::<Vec<_>>();
    let stored_warnings = saved
        .map(|entry| {
            items(&entry["warnings"])
                .iter()
                .take(8)
                .filter_map(|value| value.as_str())
                .map(caption)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let analysis = &tools["analysis"];
    let paragraphs = items(&analysis["paragraphs"]);
    let tables = items(&analysis["tables"]);
    let candidates = paragraphs
        .iter()
        .map(|value| ("paragraph", value))
        .chain(tables.iter().map(|value| ("table", value)))
        .collect::<Vec<_>>();
    let candidate_page = text(draft, "textCandidatePage")
        .parse::<usize>()
        .unwrap_or(0)
        .min(candidates.len().saturating_sub(1) / 20);
    let candidate_rows=candidates.iter().skip(candidate_page*20).take(20).enumerate().map(|(index,(kind,candidate))|{
        let kind=(*kind).to_owned();let id=text(candidate,"id");
        let label=if kind=="table" {format!("Table candidate · {} × {}",candidate["rows"].as_u64().unwrap_or(0),candidate["columns"].as_u64().unwrap_or(0))}
            else {let sample=text(candidate,"text").split_whitespace().collect::<Vec<_>>().join(" ").chars().take(72).collect::<String>();format!("Paragraph candidate · {sample}")};
        let evidence=items(&candidate["provenance"]["evidence"]).iter().take(2).filter_map(|v|v.as_str()).map(caption).collect::<Vec<_>>();
        surface(rsx!{StackPanel{spacing:6.0,
            {panel_button(format!("doc-text-candidate-{index}"),label,"select",loaded,false,move ||dispatch(json!({"type":"doc-text-candidate-select","kind":kind,"id":id})))}
            {evidence}
        }},10.0)
    }).collect::<Vec<_>>();
    let has_source = !text(draft, "storySourceJSON").is_empty();
    let preserve = text(draft, "storyLayoutMode") == "preserve";
    rsx! {StackPanel{spacing:14.0,
        {header(state,"Flow styled text through ordered frames. Preview shows exactly where each frame continues and whether source text remains overset.")}
        {panel_action_rows([action("doc-story-new","New story","add",loaded),action("doc-text-analysis","Analyze page text","search",loaded)])}
        {if !stories.is_empty() {section("Saved stories","text",rsx!{StackPanel{spacing:8.0,
            {story_rows}{pager("storyListPage",story_page,stories.len(),12)}
        }})}else{Element::Empty}}
        {stored_warnings}
        {icon_heading("Story source","text")}
        {input(draft,"Story name","storyId")}
        {multiline(draft,"storyText","Story source text")}
        {caption(if has_source {"Existing rich styles are retained. A changed span inherits its insertion style; choose uniform formatting to change all runs."} else {"Write the complete source once. Each frame receives the next complete line."})}
        {section("Frames & pages","pages",rsx!{StackPanel{spacing:10.0,
            {select(draft,"Frame layout","storyLayoutMode",&[("pages","One frame on each selected page"),("preserve","Keep existing linked frames")])}
            Border{is_visible:preserve,
                {caption("Existing frame geometry, rotation, skew and paint identities are retained. Choose a new page layout to rebuild the chain.")}
            }
            Border{is_visible:!preserve,
                StackPanel{spacing:10.0,
                    {input(draft,"Pages in flow order","storyPages")}
                    {caption("Use current, all, or page numbers and ranges such as 1, 3–5. Repeated page numbers create additional frames on that page.")}
                    {field_grid([input(draft,"Left (PDF points)","storyLeft"),input(draft,"Bottom (PDF points)","storyBottom"),input(draft,"Width (PDF points)","storyWidth"),input(draft,"Height (PDF points)","storyHeight")],2)}
                    {caption("The rectangle is in each source page’s PDF coordinates. Existing frames omitted from the new chain are retired when you apply.")}
                }
            }
            {select(draft,"If the last frame is full","storyOverflow",&[("error","Require all text to fit"),("keep_overset","Keep unplaced source for later")])}
        }})}
        {section("Typography & paragraphs","text",rsx!{StackPanel{spacing:10.0,
            {select(draft,"Formatting","storyFormatting",&[("preserve","Preserve rich styles"),("uniform","Use this font and size throughout")])}
            {font_field(state,draft)}
            {field_grid([input(draft,"Font size","storySize"),input(draft,"Line spacing","storyLineSpacing")],2)}
            {action("pdf-object-font","Choose font…","text",loaded)}
            {crate::font_tools::import_panel(&state.pdf_editing,loaded&&!state.busy)}
            {select(draft,"Alignment","storyAlignment",&[("start","Start"),("end","End"),("left","Left"),("center","Center"),("right","Right"),("justify","Justified")])}
            {select(draft,"Text direction","storyDirection",&[("auto","Automatic"),("ltr","Left to right"),("rtl","Right to left")])}
            {select(draft,"Writing mode","storyWritingMode",&[("horizontal","Horizontal"),("vertical_rl","Vertical · right to left"),("vertical_lr","Vertical · left to right")])}
            {select(draft,"Vertical orientation","storyOrientation",&[("upright","Upright"),("mixed","Mixed · rotate Latin"),("sideways","Sideways")])}
            {input(draft,"Space between paragraphs","storyParagraphSpacing")}
        }})}
        {panel_action_rows([action("doc-story-preview","Preview flow","view",loaded),action("doc-story-apply","Apply story","accept",editable)])}
        Border{is_visible:!preview.is_null(),
            StackPanel{spacing:10.0,
                {heading(if flag(preview,"complete"){"All source text fits"}else{"Source remains overset"})}
                {caption(format!("{} frames · {} source bytes placed",frames.len(),preview["overset_start"].as_u64().unwrap_or(0)))}
                {preview_warnings}
                {frame_rows}{pager("storyFramePage",frame_page,frames.len(),20)}
            }
        }
        {if !analysis.is_null() {section("Review detected structure","search",rsx!{StackPanel{spacing:10.0,
            {caption(format!("{} paragraph candidates · {} table candidates",paragraphs.len(),tables.len()))}
            {caption("Candidates come from paint geometry and alignment. Selecting one only selects its source objects; confirm reading order and cell meaning before assigning structure.")}
            {candidate_rows}{pager("textCandidatePage",candidate_page,candidates.len(),20)}
        }})}else{Element::Empty}}
    }}
}
fn excerpt(value: &Value) -> String {
    let text = value["text"].as_str().unwrap_or_default();
    let start = (value["byte_start"].as_u64().unwrap_or(0) as usize).min(text.len());
    let mut from = start.saturating_sub(48);
    while from > 0 && !text.is_char_boundary(from) {
        from -= 1;
    }
    let output = text[from..].chars().take(180).collect::<String>();
    format!(
        "{}{}{}",
        if from > 0 { "…" } else { "" },
        output,
        if from + output.len() < text.len() {
            "…"
        } else {
            ""
        }
    )
}
pub fn find_panel(state: &UiSnapshot) -> Element {
    let tools = &state.document_tools;
    let draft = &tools["draft"];
    let report = &tools["search"];
    let loaded = flag(tools, "loaded") && !state.busy;
    let editable = loaded && flag(tools, "editable");
    let matches = items(&report["matches"]);
    let page = text(draft, "searchResultPage")
        .parse::<usize>()
        .unwrap_or(0)
        .min(matches.len().saturating_sub(1) / 20);
    let check = |label: &'static str, key: &'static str| {
        check_box()
            .name(format!("doc-{key}"))
            .automation_properties_name(Some(label.into()))
            .min_height(44.0)
            .is_checked(Some(flag(draft, key)))
            .on_changed(ToggleButton::is_checked_property(), move |value| {
                option(key, json!(value.unwrap_or(false)))
            })
            .child(caption(label))
            .into_element()
    };
    let rows=matches.iter().enumerate().skip(page*20).take(20).map(|(index,item)| {
        let can_replace=editable&&flag(item,"editable");
        surface(rsx!{StackPanel{spacing:8.0,
            {heading(format!("Match {} · page {}",index+1,item["page"].as_u64().unwrap_or(0)+1))}
            {caption(excerpt(item))}
            {panel_action_rows([
                panel_button(format!("doc-search-select-{index}"),"Show occurrence","focus",loaded,false,move ||dispatch(json!({"type":"doc-search-select","index":index}))),
                panel_button(format!("doc-search-replace-{index}"),"Replace this match","edit",can_replace,false,move ||dispatch(json!({"type":"doc-search-replace","index":index}))),
            ])}
        }},10.0)
    }).collect::<Vec<_>>();
    rsx! {StackPanel{spacing:14.0,
        {header(state,"Find exact text occurrences across this PDF. Review each result and replace only the chosen match.")}
        {input(draft,"Find text","searchText")}
        {field_grid([check("Match case","searchCase"),check("Whole words","searchWholeWord")],2)}
        {action("doc-search","Find in document","search",loaded&&!text(draft,"searchText").is_empty())}
        {section("Replace matching text","edit",rsx!{StackPanel{spacing:8.0,
            {input(draft,"Replacement text","searchReplacement")}
            {caption("An empty replacement removes the match. Rich frames keep styled spans and their affine placement; each replacement is one undoable PDF edit.")}
        }})}
        Border{is_visible:!report.is_null(),
            StackPanel{name:"doc-search-results",spacing:10.0,
                {heading(format!("{} matches · {} pages checked",matches.len(),report["pages_checked"].as_u64().unwrap_or(0)))}
                Border{is_visible:flag(report,"truncated"),{caption("The result limit was reached. Refine the search to inspect the remaining occurrences.")}}
                {rows}{pager("searchResultPage",page,matches.len(),20)}
            }
        }
    }}
}
