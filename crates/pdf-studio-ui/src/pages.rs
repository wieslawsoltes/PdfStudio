//! Page thumbnails and reversible document organization.

use crate::{dispatch, state::UiSnapshot, widgets::*};
use ferroui_base::layout::{HorizontalAlignment, Orientation, VerticalAlignment};
use ferroui_base::media::{Stretch, TextTrimming, TextWrapping};
use ferroui_controls::{
    primitives::{ScrollBarVisibility, ToggleButton},
    TextBox,
};
use ferroui_view::prelude::*;
use serde_json::json;

pub fn pane(state: &UiSnapshot, phone: bool) -> Element {
    let rows=state.pages.iter().enumerate().map(|(index,page)|{
        let id=page.id.clone();let select_id=id.clone();let checked_id=id.clone();
        let current=state.selected_id.as_deref()==Some(&id);
        let source=crate::thumbnail(&id);
        let thumbnail=rsx! {Border{background:"White",width:if phone{74.0}else{124.0},height:if phone{88.0}else{144.0},corner_radius:3.0,
            Grid{
                TextBlock{is_visible:source.is_none(),text:format!("{}",index+1),font_size:24.0,
                    horizontal_alignment:HorizontalAlignment::Center,vertical_alignment:VerticalAlignment::Center}
                Image{source:source,stretch:Stretch::Uniform,margin:4.0}
            }
        }};
        let row=button().name(format!("page-{id}")).key(id.clone())
            .automation_properties_name(Some(format!("Page {}: {}{}",index+1,page.name,if current{", current page"}else{""})))
            .class(if current{"accent"}else{""}).horizontal_alignment(HorizontalAlignment::Stretch)
            .on_click(move |_|dispatch(json!({"type":"select-page","id":select_id})))
            .child(rsx!{StackPanel{orientation:if phone{Orientation::Horizontal}else{Orientation::Vertical},spacing:10.0,
                {thumbnail}
                StackPanel{spacing:4.0,max_width:if phone{220.0}else{130.0},vertical_alignment:VerticalAlignment::Center,
                    TextBlock{text:format!("Page {}",index+1),font_size:12.0}
                    TextBlock{text:page.name.clone(),font_size:11.0,text_wrapping:TextWrapping::Wrap,max_height:40.0,
                        text_trimming:<dyn TextTrimming>::character_ellipsis()}
                    TextBlock{text:format!("{} × {}",page.width,page.height),font_size:10.0}
                }
            }}).into_element();
        stack_panel().key(format!("page-row-{id}")).spacing(3.0).children([
            row,
            check_box().name(format!("select-{id}")).automation_properties_name(Some(format!("Select page {} for batch actions",index+1)))
                .is_checked(Some(page.selected)).on_changed(ToggleButton::is_checked_property(),move |value|{
                    dispatch(json!({"type":"select-page-toggle","id":checked_id,"value":value.unwrap_or(false)}));
                }).child("Select for batch").into_element(),
        ]).into_element()
    }).collect::<Vec<_>>();
    rsx! {Grid{row_definitions:"Auto,*,Auto",margin:12.0,
        StackPanel{spacing:8.0,margin:(0.0,0.0,0.0,12.0),
            {heading(format!("Pages · {}",state.pages.len()))}
            {caption(format!("{} selected",state.selection_count))}
            {action("Select all","select-all",!state.pages.is_empty())}
        }
        ScrollViewer{Grid.row:1,horizontal_scroll_bar_visibility:ScrollBarVisibility::Disabled,vertical_scroll_bar_visibility:ScrollBarVisibility::Auto,
            StackPanel{spacing:12.0,{rows}}
        }
        StackPanel{Grid.row:2,spacing:7.0,margin:(0.0,12.0,0.0,0.0),
            {action("Add pages","import",!state.busy)}
            {action("Blank page","add-blank",!state.busy)}
        }
    }}
}

pub fn properties(state: &UiSnapshot) -> Element {
    let page = state
        .pages
        .iter()
        .find(|p| Some(&p.id) == state.selected_id.as_ref());
    let enabled = page.is_some() && !state.busy;
    let name = page.map_or(String::new(), |p| p.name.clone());
    rsx! {StackPanel{spacing:9.0,
        {text_box().name("page-name").automation_properties_name(Some("Page name".into()))
            .placeholder_text("Select a page").text(name).is_enabled(enabled)
            .on_changed(TextBox::text_property(),|value|dispatch(json!({"type":"rename-page","value":value}))).into_element()}
        WrapPanel{
            {compact_button("page-up","Move page up","up",enabled,false,||dispatch(json!({"type":"move-page","direction":-1})))}
            {compact_button("page-down","Move page down","down",enabled,false,||dispatch(json!({"type":"move-page","direction":1})))}
            {compact_button("duplicate","Duplicate page","duplicate",enabled,false,||crate::command("duplicate"))}
            {compact_button("delete","Delete page","delete",enabled,false,||crate::command("delete"))}
            {compact_button("rotate","Rotate page clockwise","rotate",enabled,false,||dispatch(json!({"type":"rotate","degrees":90})))}
        }
    }}
}
