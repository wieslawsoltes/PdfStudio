//! Contextual native paragraph layout and explicitly styled text runs.
//! Run updates are staged together; Apply text frame is the atomic PDF edit.

use super::{
    caption, command, dispatch, field_grid, input, items, option, panel_action_rows, panel_button,
    string, toggle,
};
use crate::state::PdfEditingSnapshot;
use crate::widgets::{expander_heading, select_field};
use ferroui_base::layout::HorizontalAlignment;
use ferroui_base::media::TextWrapping;
use ferroui_controls::TextBox;
use ferroui_controls::primitives::SelectingItemsControl;
use ferroui_view::prelude::*;
use serde_json::json;

fn choice(
    editing: &PdfEditingSnapshot,
    label: &'static str,
    key: &'static str,
    values: &'static [(&'static str, &'static str)],
) -> Element {
    let binding = editing.object_ui_binding(&[key]);
    select_field(
        label,
        format!("pdf-{key}"),
        values,
        &string(&editing["draft"], key),
        move |value| {
            if binding.matches(&crate::snapshot().pdf_editing) {
                option(key, value);
            }
        },
    )
}

pub(super) fn panel(editing: &PdfEditingSnapshot, enabled: bool) -> Element {
    let draft = &editing["draft"];
    let runs = items(&editing["textFrame"]["runs"]);
    let selected = string(draft, "objectRunIndex")
        .parse::<usize>()
        .unwrap_or(0)
        .min(runs.len().saturating_sub(1));
    let first = selected / 128 * 128;
    let choices = runs
        .iter()
        .enumerate()
        .skip(first)
        .take(128)
        .map(|(index, run)| {
            let preview = run["text"]
                .as_str()
                .unwrap_or_default()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(42)
                .collect::<String>();
            combo_box_item()
                .child(format!(
                    "{} · {}",
                    index + 1,
                    if preview.is_empty() {
                        "Empty run"
                    } else {
                        &preview
                    }
                ))
                .into_element()
        })
        .collect::<Vec<_>>();
    let last = first + choices.len();
    let run_count = runs.len();
    let run_binding = editing.object_ui_binding(&["objectRunIndex"]);
    let previous_binding = run_binding.clone();
    let next_binding = run_binding.clone();
    let run_index = if choices.is_empty() {
        -1
    } else {
        (selected - first) as i32
    };
    let default_label = items(&editing["textFonts"])
        .iter()
        .find(|font| font["key"].as_str() == Some("default"))
        .and_then(|font| font["label"].as_str())
        .unwrap_or("Default font")
        .to_owned();
    let mut fonts = vec![("default".to_string(), default_label)];
    fonts.extend(items(&editing["textFonts"]).iter().filter_map(|font| {
        let key = font["key"].as_str()?;
        (!key.is_empty() && key != "default").then(|| {
            (
                key.to_owned(),
                font["label"].as_str().unwrap_or(key).to_owned(),
            )
        })
    }));
    let current_font = string(draft, "objectRunFont");
    if !current_font.is_empty() && !fonts.iter().any(|(key, _)| key == &current_font) {
        let label = current_font
            .strip_prefix("standard:")
            .map(str::to_owned)
            .unwrap_or_else(|| "Current embedded font".to_owned());
        fonts.insert(0, (current_font.clone(), label));
    }
    let font_index = fonts
        .iter()
        .position(|(key, _)| key == &current_font)
        .map_or(-1, |index| index as i32);
    let font_choices = fonts
        .iter()
        .map(|(_, label)| combo_box_item().child(label.clone()).into_element())
        .collect::<Vec<_>>();
    let font_binding = editing.object_ui_binding(&["objectRunIndex", "objectRunFont"]);
    let font_keys = items(&editing["textFonts"])
        .iter()
        .map(|font| string(font, "key"))
        .collect::<Vec<_>>();
    rsx! {Expander{name:"pdf-object-text-frame-section",AutomationProperties.name:Some("Text layout & formatting".into()),header:expander_heading("Text layout & formatting","text"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
        StackPanel{spacing:10.0,margin:(0.0,10.0),is_enabled:enabled,
            {caption("Update each text run after editing its formatting. Apply text frame saves all runs and wraps them to the frame’s size.")}
            Expander{name:"pdf-object-frame-layout-section",AutomationProperties.name:Some("Frame & paragraph layout".into()),header:expander_heading("Frame & paragraph layout","text-box"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                StackPanel{spacing:10.0,margin:(0.0,10.0),
                    {field_grid([input(draft,"X (pt)","objectFrameX"),input(draft,"Y (pt)","objectFrameY"),input(draft,"Frame width (pt)","objectFrameWidth"),input(draft,"Frame height (pt)","objectFrameHeight")],2)}
                    {choice(editing,"Paragraph alignment","objectFrameAlignment",&[("start","Start"),("end","End"),("left","Left"),("center","Center"),("right","Right"),("justify","Justified")])}
                    {choice(editing,"Text direction","objectFrameDirection",&[("auto","Automatic"),("ltr","Left to right"),("rtl","Right to left")])}
                    {choice(editing,"Writing mode","objectFrameWritingMode",&[("horizontal","Horizontal"),("vertical_rl","Vertical · right to left"),("vertical_lr","Vertical · left to right")])}
                    {choice(editing,"Vertical orientation","objectFrameOrientation",&[("upright","Keep glyphs upright"),("mixed","Mixed · rotate Latin"),("sideways","Sideways")])}
                    {field_grid([input(draft,"Line spacing (× font size)","objectFrameLineSpacing"),input(draft,"Paragraph spacing","objectFrameParagraphSpacing")],2)}
                    {choice(editing,"When text exceeds the frame","objectFrameOverflow",&[("error","Report overflow"),("clip","Clip to frame")])}
                }
            }
            Expander{name:"pdf-object-run-section",AutomationProperties.name:Some("Styled text runs".into()),header:expander_heading("Styled text runs","text"),is_expanded:true,horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                StackPanel{spacing:10.0,margin:(0.0,10.0),
                    {caption(format!("{} {}",runs.len(),if runs.len()==1{"text run"}else{"text runs"}))}
                    {combo_box().name("pdf-object-run-list").automation_properties_name(Some("Styled text run".into()))
                        .min_height(44.0).horizontal_alignment(HorizontalAlignment::Stretch).selected_index(run_index)
                        .on_changed(SelectingItemsControl::selected_index_property(),move|index|{
                            if *index<0{return;}
                            let latest=crate::snapshot();
                            if !run_binding.matches(&latest.pdf_editing)||items(&latest.pdf_editing["textFrame"]["runs"]).len()!=run_count{return;}
                            let index=first+(*index as usize);
                            if index<last && latest.pdf_editing["draft"]["objectRunIndex"].as_str()!=Some(index.to_string().as_str()) {
                                dispatch(json!({"type":"pdf-object-run-select","index":index}));
                            }
                        }).children(choices).into_element()}
                    Border{is_visible:runs.len()>128,
                        StackPanel{spacing:8.0,
                            {caption(format!("Runs {}–{} of {}",first+1,last,runs.len()))}
                            {panel_action_rows([
                                panel_button("pdf-object-run-previous","Previous runs","back",first>0,false,move||{
                                    let latest=crate::snapshot();
                                    if previous_binding.matches(&latest.pdf_editing)&&items(&latest.pdf_editing["textFrame"]["runs"]).len()==run_count {dispatch(json!({"type":"pdf-object-run-select","index":first.saturating_sub(128)}));}
                                }),
                                panel_button("pdf-object-run-next","Next runs","forward",last<runs.len(),false,move||{
                                    let latest=crate::snapshot();
                                    if next_binding.matches(&latest.pdf_editing)&&items(&latest.pdf_editing["textFrame"]["runs"]).len()==run_count {dispatch(json!({"type":"pdf-object-run-select","index":last}));}
                                }),
                            ])}
                        }
                    }
                    {panel_action_rows([
                        panel_button("pdf-object-run-add","Add text run","add",enabled,false,||command("pdf-object-run-add")),
                        panel_button("pdf-object-run-delete","Remove run","delete",enabled&&runs.len()>1,false,||command("pdf-object-run-delete")),
                    ])}
                    Border{is_visible:!runs.is_empty(),
                        StackPanel{spacing:10.0,
                            {text_box().name("pdf-objectRunText").automation_properties_name(Some("Text run content".into())).text(string(draft,"objectRunText"))
                                .accepts_return(true).text_wrapping(TextWrapping::Wrap).min_height(100.0).max_height(220.0)
                                .on_changed(TextBox::text_property(),|value|option("objectRunText",value.as_deref().unwrap_or_default())).into_element()}
                            {caption("Font")}
                            {combo_box().name("pdf-objectRunFont").automation_properties_name(Some("Text run font".into())).min_height(44.0)
                                .horizontal_alignment(HorizontalAlignment::Stretch).selected_index(font_index)
                                .on_changed(SelectingItemsControl::selected_index_property(),move|index|{
                                    let latest=crate::snapshot();
                                    if !font_binding.matches(&latest.pdf_editing)||!items(&latest.pdf_editing["textFonts"]).iter().map(|font|font["key"].as_str().unwrap_or_default()).eq(font_keys.iter().map(String::as_str)){return;}
                                    if let Some((key,_))=fonts.get(*index as usize){option("objectRunFont",key);}
                                }).children(font_choices).into_element()}
                            {panel_button("pdf-object-run-font-file","Choose font…","text",enabled,false,||command("pdf-object-font"))}
                            {field_grid([input(draft,"Font size","objectRunSize"),input(draft,"Color (#RRGGBB)","objectRunColor")],2)}
                            {choice(editing,"Font weight","objectRunWeight",&[("100","Thin"),("200","Extra light"),("300","Light"),("400","Regular"),("500","Medium"),("600","Semibold"),("700","Bold"),("800","Extra bold"),("900","Black")])}
                            {field_grid([toggle(draft,"Italic","objectRunItalic"),toggle(draft,"Underline","objectRunUnderline"),toggle(draft,"Strikethrough","objectRunStrike")],2)}
                            {caption("Unavailable font styles retain the selected face. Choose a matching bold or italic font to apply that style.")}
                            Expander{name:"pdf-object-run-spacing-section",AutomationProperties.name:Some("Spacing & language".into()),header:expander_heading("Spacing & language","text"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                                StackPanel{spacing:10.0,margin:(0.0,10.0),
                                    {field_grid([input(draft,"Character spacing","objectRunLetterSpacing"),input(draft,"Word spacing","objectRunWordSpacing")],2)}
                                    {input(draft,"Baseline shift","objectRunBaselineShift")}
                                    {input(draft,"Language (optional)","objectRunLanguage")}
                                }
                            }
                            {panel_button("pdf-object-run-apply","Update text run","accept",enabled,true,||command("pdf-object-run-apply"))}
                        }
                    }
                }
            }
            {panel_button("pdf-object-text-frame","Apply text frame","accept",enabled&&!runs.is_empty(),true,||command("pdf-object-text-frame"))}
        }
    }}
}
