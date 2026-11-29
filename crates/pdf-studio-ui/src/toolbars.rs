//! Bounded native command surfaces for document work at every viewport size.

use crate::{
    command, dispatch, icons,
    state::UiSnapshot,
    widgets::*,
    workspace::{AdaptiveLayout, Destination, Pane, Workspace},
};
use ferroui_base::layout::{HorizontalAlignment, VerticalAlignment};
use ferroui_base::media::{FontWeight, TextTrimming};
use ferroui_controls::TextBox;
use ferroui_view::prelude::*;
use serde_json::json;

fn mode_toggle(name: &'static str, state: &UiSnapshot) -> Element {
    let advanced = state.workspace_mode == "advanced";
    named_button(
        name,
        if advanced { "Advanced" } else { "Guided" },
        if advanced { "adjust" } else { "auto-prepare" },
        !state.busy,
        advanced,
        move || dispatch(json!({"type":"ui-mode","value":if advanced{"guided"}else{"advanced"}})),
    )
}

fn tool_button(kind: &'static str, label: &'static str, state: &UiSnapshot) -> Element {
    compact_button(
        format!("tool-{kind}"),
        label,
        kind,
        state.selected_id.is_some() && !state.busy && !state.camera_open,
        state.tool == kind,
        move || dispatch(json!({"type":"tool","tool":kind})),
    )
}

pub fn header(state: &UiSnapshot, layout: AdaptiveLayout, workspace: Signal<Workspace>) -> Element {
    let current = workspace.get();
    let navigation = if current.focus {
        compact_button(
            "exit-focus",
            "Exit focus mode",
            "back",
            true,
            false,
            move || workspace.update(Workspace::toggle_focus),
        )
    } else {
        compact_button(
            "toggle-navigation",
            "Navigation",
            "menu",
            true,
            current.navigation_open,
            move || workspace.update(|w| w.navigation_open = !w.navigation_open),
        )
    };
    let title = if layout.phone && (state.pages.is_empty() || state.camera_open) {
        text_block()
            .text(if state.camera_open {
                "Camera scan"
            } else {
                "Pdf Studio"
            })
            .font_size(16.0)
            .font_weight(FontWeight::SemiBold)
            .vertical_alignment(VerticalAlignment::Center)
            .text_trimming(<dyn TextTrimming>::character_ellipsis())
            .into_element()
    } else if layout.phone {
        button().name("document-actions").automation_properties_name(Some(format!("Document actions: {}",state.title)))
            .min_height(44.0).min_width(0.0).padding((8.0,4.0))
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .horizontal_content_alignment(HorizontalAlignment::Stretch)
            .on_click(move |_|workspace.update(|w|w.open(Pane::Document)))
            .child(rsx! {Grid{column_definitions:"*,20",
                TextBlock{text:state.title.clone(),font_weight:FontWeight::SemiBold,
                    text_trimming:<dyn TextTrimming>::character_ellipsis(),vertical_alignment:VerticalAlignment::Center}
                Border{Grid.column:1,vertical_alignment:VerticalAlignment::Center,{icons::icon("more",18.0)}}
            }}).into_element()
    } else {
        text_box()
            .name("document-title")
            .automation_properties_name(Some("Document title".into()))
            .text(state.title.clone())
            .min_height(44.0)
            .min_width(0.0)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .on_changed(TextBox::text_property(), |value| {
                dispatch(json!({"type":"rename-document","value":value}))
            })
            .into_element()
    };
    // Keep one Button and one key across empty, populated and destination states
    // so native focus and the accessibility identity remain stable.
    let export = button()
        .name("export")
        .key("header-export")
        .automation_properties_name(Some("Export PDF".into()))
        .class("accent")
        .min_height(44.0)
        .width(if layout.phone { 44.0 } else { 124.0 })
        .is_enabled(!state.pages.is_empty() && !state.busy)
        .on_click(|_| command("export"))
        .child(if layout.phone {
            icons::icon("export", 18.0)
        } else {
            button_content("Export PDF", "export")
        })
        .into_element();
    rsx! {Grid{name:"document-header",height:layout.header_height,column_definitions:"44,Auto,*,Auto",margin:(6.0,0.0),
        Border{vertical_alignment:VerticalAlignment::Center,{navigation}}
        TextBlock{Grid.column:1,is_visible:layout.width>=1000.0,text:"Pdf Studio",font_size:17.0,font_weight:FontWeight::SemiBold,
            margin:(12.0,0.0,16.0,0.0),vertical_alignment:VerticalAlignment::Center}
        Border{Grid.column:2,margin:(6.0,0.0),vertical_alignment:VerticalAlignment::Center,{title}}
        Border{Grid.column:3,vertical_alignment:VerticalAlignment::Center,{export}}
    }}
}

pub fn commands(
    state: &UiSnapshot,
    layout: AdaptiveLayout,
    _workspace: Signal<Workspace>,
) -> Element {
    let compact = layout.width < 900.0;
    let can_open = !state.busy && !state.camera_open;
    let item = |name: &'static str, label: &'static str, kind: &'static str, enabled: bool| {
        if compact {
            compact_button(name, label, kind, enabled, false, move || command(kind))
        } else {
            named_button(name, label, kind, enabled, false, move || command(kind))
        }
    };
    rsx! {Grid{name:"command-bar",height:48.0,column_definitions:"Auto,Auto,Auto,Auto,Auto,44,44,*,Auto",margin:(6.0,0.0),
        Border{vertical_alignment:VerticalAlignment::Center,margin:(0.0,0.0,4.0,0.0),{item("new-document","New","new-document",can_open)}}
        Border{Grid.column:1,vertical_alignment:VerticalAlignment::Center,margin:(0.0,0.0,4.0,0.0),{item("import","Import","import",can_open)}}
        Border{Grid.column:2,vertical_alignment:VerticalAlignment::Center,margin:(0.0,0.0,4.0,0.0),{item("camera","Camera","camera",can_open)}}
        Border{Grid.column:3,vertical_alignment:VerticalAlignment::Center,margin:(0.0,0.0,4.0,0.0),{item("command-open-project","Open","open-project",can_open)}}
        Border{Grid.column:4,vertical_alignment:VerticalAlignment::Center,margin:(0.0,0.0,8.0,0.0),{item("command-save-project","Save","save-project",!state.busy&&!state.pages.is_empty())}}
        Border{Grid.column:5,vertical_alignment:VerticalAlignment::Center,{compact_button("undo","Undo","undo",state.can_undo&&!state.busy,false,||command("undo"))}}
        Border{Grid.column:6,vertical_alignment:VerticalAlignment::Center,{compact_button("redo","Redo","redo",state.can_redo&&!state.busy,false,||command("redo"))}}
        Border{Grid.column:8,vertical_alignment:VerticalAlignment::Center,{mode_toggle("workspace-mode",state)}}
    }}
}

pub fn context(
    state: &UiSnapshot,
    layout: AdaptiveLayout,
    workspace: Signal<Workspace>,
) -> Element {
    let current = workspace.get();
    let enabled = state.selected_id.is_some() && !state.busy;
    let compare = !state.compare_original;
    let canvas_width = layout.width
        - layout.navigation_width
        - layout.utility_width
        - if layout.docked && current.pane.is_some() {
            layout.panel_width
        } else {
            0.0
        };
    let left = if layout.phone {
        rsx! {Grid{column_definitions:"44,44",
            {tool_button("select","Select annotations",state)}
            Border{Grid.column:1,{tool_button("crop","Crop page",state)}}
        }}
    } else {
        rsx! {Grid{column_definitions:"44,44,44",
            {tool_button("select","Select annotations",state)}
            Border{Grid.column:1,{tool_button("pan","Pan document",state)}}
            Border{Grid.column:2,{tool_button("crop","Crop page",state)}}
        }}
    };
    let inspector = compact_button(
        "toggle-inspector",
        if current.pane.is_some() {
            "Hide panel"
        } else {
            "Show tools"
        },
        "settings",
        true,
        current.pane.is_some(),
        move || workspace.update(|w| w.toggle(w.pane.unwrap_or(w.task))),
    );
    let focus = compact_button(
        "focus-document",
        "Focus on document",
        "focus",
        true,
        current.focus,
        move || workspace.update(Workspace::toggle_focus),
    );
    let right = if layout.phone {
        rsx! {Grid{column_definitions:"44,44,44,44",
            {compact_button("undo","Undo","undo",state.can_undo&&!state.busy,false,||command("undo"))}
            Border{Grid.column:1,{compact_button("redo","Redo","redo",state.can_redo&&!state.busy,false,||command("redo"))}}
            Border{Grid.column:2,{inspector}}
            Border{Grid.column:3,{focus}}
        }}
    } else {
        rsx! {Grid{column_definitions:"44,44,44",
            {compact_button("compare","Compare original","compare",enabled,state.compare_original,move ||dispatch(json!({"type":"compare","value":compare})))}
            Border{Grid.column:1,{inspector}}
            Border{Grid.column:2,{focus}}
        }}
    };
    rsx! {Grid{name:"document-context",height:48.0,column_definitions:"Auto,*,Auto",margin:(6.0,0.0),
        Border{vertical_alignment:VerticalAlignment::Center,{left}}
        TextBlock{Grid.column:1,is_visible:!layout.phone&&canvas_width>=780.0,text:current.task.title(),font_size:12.0,
            margin:(12.0,0.0),text_trimming:<dyn TextTrimming>::character_ellipsis(),vertical_alignment:VerticalAlignment::Center}
        Border{Grid.column:2,vertical_alignment:VerticalAlignment::Center,{right}}
    }}
}

pub fn operation(state: &UiSnapshot, layout: AdaptiveLayout) -> Element {
    if state.camera_open {
        rsx! {Grid{name:"operation-bar",height:56.0,column_definitions:"*,*,*",margin:(6.0,0.0),
            Border{vertical_alignment:VerticalAlignment::Center,{named_button("camera-capture","Capture","camera",!state.busy,true,||command("camera-capture"))}}
            Border{Grid.column:1,vertical_alignment:VerticalAlignment::Center,{named_button("camera-switch","Switch","refresh",!state.busy,false,||command("camera-switch"))}}
            Border{Grid.column:2,vertical_alignment:VerticalAlignment::Center,{named_button("camera-close","Done","accept",true,false,||command("camera-close"))}}
        }}
    } else if state.tool == "crop" {
        rsx! {Grid{name:"operation-bar",height:56.0,column_definitions:"44,44,*,Auto,Auto",margin:(6.0,0.0),
            Border{vertical_alignment:VerticalAlignment::Center,{compact_button("crop-detect","Find page edges","crop",!state.busy,false,||command("auto-crop"))}}
            Border{Grid.column:1,vertical_alignment:VerticalAlignment::Center,{compact_button("crop-reset","Reset to full image","fit",!state.busy,false,||command("crop-reset"))}}
            Border{Grid.column:3,vertical_alignment:VerticalAlignment::Center,{named_button("crop-cancel","Cancel","close",true,false,||command("crop-cancel"))}}
            Border{Grid.column:4,vertical_alignment:VerticalAlignment::Center,margin:(4.0,0.0,0.0,0.0),{named_button("crop-apply",if layout.phone{"Apply"}else{"Apply crop"},"accept",!state.busy,true,crate::apply_crop)}}
        }}
    } else if matches!(state.tool.as_str(), "polygon" | "polyline") {
        rsx! {Grid{name:"operation-bar",height:56.0,column_definitions:"*,Auto,Auto",margin:(6.0,0.0),
            Border{Grid.column:1,vertical_alignment:VerticalAlignment::Center,{named_button("shape-cancel","Cancel","close",true,false,crate::cancel_annotation)}}
            Border{Grid.column:2,vertical_alignment:VerticalAlignment::Center,margin:(4.0,0.0,0.0,0.0),{named_button("shape-finish","Finish","accept",!state.busy,true,crate::finish_annotation)}}
        }}
    } else {
        Element::Empty
    }
}

pub fn taskbar(
    _state: &UiSnapshot,
    _layout: AdaptiveLayout,
    workspace: Signal<Workspace>,
) -> Element {
    let current = workspace.get();
    let items = [
        ("panel-adjust","Scan","adjust",Pane::Scan),
        ("panel-annotate","Annotate","annotate",Pane::Annotate),
        ("toggle-pages","Pages","pages",Pane::Pages),
        ("panel-comments","Comments","comments",Pane::Comments),
        ("open-all-tools","Tools","tools",Pane::Tools),
    ].into_iter().enumerate().map(|(index,(name,label,icon,pane))| {
        let control = button().name(name).automation_properties_name(Some(label.into()))
            .class(if current.pane==Some(pane){"accent"}else{""})
            .min_width(0.0).min_height(44.0).height(56.0).padding((2.0,4.0))
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .on_click(move |_|workspace.update(|w|if pane==Pane::Tools{w.open(Pane::Tools)}else{w.toggle(pane)}))
            .child(rsx! {StackPanel{spacing:2.0,horizontal_alignment:HorizontalAlignment::Center,
                Border{horizontal_alignment:HorizontalAlignment::Center,{icons::icon(icon,18.0)}}
                TextBlock{text:label,font_size:10.0,horizontal_alignment:HorizontalAlignment::Center}
            }}).into_element();
        rsx! {Border{Grid.column:index as i32,{control}}}
    }).collect::<Vec<_>>();
    rsx! {Grid{name:"mobile-taskbar",height:56.0,column_definitions:"*,*,*,*,*",{items}}}
}

pub fn utility(
    _state: &UiSnapshot,
    _layout: AdaptiveLayout,
    workspace: Signal<Workspace>,
) -> Element {
    let current = workspace.get();
    let items = [
        ("toggle-pages", "Organize pages", "pages", Pane::Pages),
        ("panel-comments", "Comments", "comments", Pane::Comments),
        ("panel-export", "Save and export", "export", Pane::Export),
        ("panel-view", "View settings", "view", Pane::View),
    ]
    .into_iter()
    .map(|(name, label, icon, pane)| {
        compact_button(
            name,
            label,
            icon,
            true,
            current.pane == Some(pane),
            move || workspace.update(|w| w.toggle(pane)),
        )
    })
    .collect::<Vec<_>>();
    rsx! {StackPanel{name:"utility-rail",width:48.0,spacing:4.0,horizontal_alignment:HorizontalAlignment::Center,
        vertical_alignment:VerticalAlignment::Top,{items}
    }}
}

pub fn page_navigation(
    state: &UiSnapshot,
    layout: AdaptiveLayout,
    workspace: Signal<Workspace>,
) -> Element {
    let index = state
        .pages
        .iter()
        .position(|p| Some(&p.id) == state.selected_id.as_ref())
        .unwrap_or(0);
    let previous = state.pages.get(index.wrapping_sub(1)).map(|p| p.id.clone());
    let next = state.pages.get(index + 1).map(|p| p.id.clone());
    let enabled = !state.busy && !state.pages.is_empty();
    let zoom = state.zoom;
    let current = workspace.get();
    let canvas_width = layout.width
        - layout.navigation_width
        - layout.utility_width
        - if layout.docked && current.pane.is_some() {
            layout.panel_width
        } else {
            0.0
        };
    let wide = canvas_width >= 680.0;
    let label = match state.page_layout.as_str() {
        "continuous" => "Continuous",
        "facing" => "Facing pages",
        "grid" => "Page grid",
        _ => "Single page",
    };
    rsx! {Grid{name:"page-navigation",height:44.0,column_definitions:"44,*,44,Auto,Auto",margin:(6.0,0.0),
        {compact_button("previous-page","Previous page","back",enabled&&previous.is_some(),false,move ||{if let Some(id)=&previous{dispatch(json!({"type":"select-page","id":id}));}})}
        Border{Grid.column:1,vertical_alignment:VerticalAlignment::Center,horizontal_alignment:HorizontalAlignment::Center,
            {button().name("page-position").automation_properties_name(Some("Page navigation and layout".into())).min_height(44.0).min_width(0.0).padding((6.0,2.0))
                .on_click(move |_|workspace.update(|w|w.open(Pane::View)))
                .child(format!("{} / {}",if state.pages.is_empty(){0}else{index+1},state.pages.len())).into_element()}
        }
        Border{Grid.column:2,{compact_button("next-page","Next page","forward",enabled&&next.is_some(),false,move ||{if let Some(id)=&next{dispatch(json!({"type":"select-page","id":id}));}})}}
        Border{Grid.column:3,
            {if wide {named_button("document-view",label,"view",true,current.pane==Some(Pane::View),move ||workspace.update(|w|w.toggle(Pane::View)))}
            else {compact_button("document-view",format!("View settings: {label}"),"view",true,current.pane==Some(Pane::View),move ||workspace.update(|w|w.toggle(Pane::View)))}}
        }
        Border{Grid.column:4,is_visible:wide,
            Grid{column_definitions:"44,Auto,44",
                {compact_button("page-zoom-out","Zoom out","zoom-out",enabled,false,move ||dispatch(json!({"type":"zoom","value":(zoom/1.25).max(0.25)})))}
                Border{Grid.column:1,{named_button("page-zoom-fit",format!("{:.0}%",zoom*100.0),"fit",enabled,false,||crate::fit_document(false))}}
                Border{Grid.column:2,{compact_button("page-zoom-in","Zoom in","zoom-in",enabled,false,move ||dispatch(json!({"type":"zoom","value":(zoom*1.25).min(8.0)})))}}
            }
        }
    }}
}

pub fn document_actions(
    state: &UiSnapshot,
    _layout: AdaptiveLayout,
    workspace: Signal<Workspace>,
) -> Element {
    let can_open = !state.busy && !state.camera_open;
    rsx! {StackPanel{spacing:14.0,
        {field("Document name","document-name",state.title.clone(),|value|dispatch(json!({"type":"rename-document","value":value})))}
        {heading("Document")}
        WrapPanel{
            {named_button("document-new","New","new-document",can_open,false,||command("new-document"))}
            {named_button("document-open","Open project","open-project",can_open,false,||command("open-project"))}
            {named_button("document-import","Import files","import",can_open,false,||command("import"))}
            {named_button("document-camera","Camera","camera",can_open,false,||command("camera"))}
            {named_button("document-save","Save project","save-project",!state.busy&&!state.pages.is_empty(),false,||command("save-project"))}
        }
        {named_button("document-files","Browse files","files",true,false,move ||workspace.update(|w|w.navigate(Destination::Files)))}
        {named_button("document-view","View settings","view",true,false,move ||workspace.update(|w|w.open(Pane::View)))}
        {rule()}
        {heading("Workspace mode")}
        {mode_toggle("document-workspace-mode",state)}
        {caption("Guided mode keeps common settings visible. Advanced mode opens more scan controls.")}
    }}
}

pub fn view_settings(
    state: &UiSnapshot,
    layout: AdaptiveLayout,
    workspace: Signal<Workspace>,
) -> Element {
    rsx! {ViewSettingsPane{state:state.clone(),layout,workspace}}
}

#[component(rerender)]
fn ViewSettingsPane(
    state: UiSnapshot,
    layout: AdaptiveLayout,
    workspace: Signal<Workspace>,
) -> Element {
    let enabled = state.selected_id.is_some() && !state.busy;
    let zoom = state.zoom;
    let compare = !state.compare_original;
    let current = workspace.get();
    let cover = !state.show_cover;
    let layout_modes=[("single","Single page","page-single"),("continuous","Continuous","page-continuous"),("facing","Facing pages","page-facing"),("grid","Page grid","page-grid")]
        .into_iter().enumerate().map(|(index,(value,label,icon))| rsx! {Border{Grid.row:(index/2) as i32,Grid.column:(index%2) as i32,margin:2.0,
            {button().name(format!("view-layout-{value}")).automation_properties_name(Some(label.into())).class(if state.page_layout==value{"accent"}else{""})
                .is_enabled(enabled).min_height(64.0).min_width(0.0).horizontal_alignment(HorizontalAlignment::Stretch)
                .on_click(move |_|dispatch(json!({"type":"page-layout","value":value})))
                .child(rsx! {StackPanel{spacing:4.0,horizontal_alignment:HorizontalAlignment::Center,
                    Border{horizontal_alignment:HorizontalAlignment::Center,{icons::icon(icon,18.0)}}
                    TextBlock{text:label,font_size:12.0,horizontal_alignment:HorizontalAlignment::Center}
                }}).into_element()}}
        }).collect::<Vec<_>>();
    let page_input = use_signal(String::new);
    rsx! {StackPanel{spacing:14.0,
        {heading("Page display")}
        Grid{column_definitions:"*,*",row_definitions:"Auto,Auto",{layout_modes}}
        {named_button("view-cover","Show cover separately","page-facing",enabled&&state.page_layout=="facing",state.show_cover,move ||dispatch(json!({"type":"view-cover","value":cover})))}
        {caption("Continuous and facing views scroll through the document. Select a page to edit its annotations. Double-click a grid page to open it.")}
        {rule()}
        {heading("Go to page")}
        Grid{column_definitions:"*,Auto",
            {text_box().name("view-page-number").automation_properties_name(Some("Go to page number".into())).text(page_input.get()).placeholder_text("Page number").min_height(44.0)
                .on_changed(TextBox::text_property(),move |value|{page_input.set_if_changed(value.clone().unwrap_or_default());}).into_element()}
            Border{Grid.column:1,margin:(6.0,0.0,0.0,0.0),
                {named_button("view-go-page","Go","forward",enabled,false,move ||{
                    if let Ok(number)=page_input.get().trim().parse::<usize>() {
                        if let Some(page)=crate::snapshot().pages.get(number.saturating_sub(1)).filter(|_|number>0) {
                            dispatch(json!({"type":"select-page","id":page.id}));
                            workspace.update(|w|w.pane=None);
                        }
                    }
                })}
            }
        }
        {rule()}
        {heading(format!("Zoom · {:.0}%",zoom*100.0))}
        Grid{column_definitions:"44,*,44",
            {compact_button("zoom-out","Zoom out","zoom-out",enabled,false,move ||dispatch(json!({"type":"zoom","value":(zoom/1.25).max(0.25)})))}
            Border{Grid.column:1,margin:(6.0,0.0),{named_button("zoom-fit","Fit page","fit",enabled,false,||crate::fit_document(false))}}
            Border{Grid.column:2,{compact_button("zoom-in","Zoom in","zoom-in",enabled,false,move ||dispatch(json!({"type":"zoom","value":(zoom*1.25).min(8.0)})))}}
        }
        {named_button("zoom-fit-width","Fit width","fit",enabled,false,||crate::fit_document(true))}
        {named_button("view-pan","Pan document","pan",enabled,state.tool=="pan",||dispatch(json!({"type":"tool","tool":"pan"})))}
        {named_button("view-compare","Compare original","compare",enabled,state.compare_original,move ||{
            workspace.update(|w|w.show_document(layout.temporary_panes()));
            dispatch(json!({"type":"compare","value":compare}));
        })}
        {named_button("view-focus",if current.focus{"Exit focus mode"}else{"Focus on document"},"focus",true,current.focus,move ||workspace.update(Workspace::toggle_focus))}
        {rule()}
        {caption(if layout.phone{"Pinch with two fingers to zoom. Use Pan to move around the page; use Select to edit an annotation."}else{"Use the wheel to scroll, or zoom while holding Ctrl. Pan moves the page; Select edits annotations. Touch screens also support pinch to zoom."})}
        {rule()}
        {crate::appearance::settings("view-appearance")}
    }}
}
