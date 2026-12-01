//! Bounded native command surfaces for document work at every viewport size.

use crate::{
    command, dispatch, icons,
    page_layout::ReadingPosition,
    state::UiSnapshot,
    widgets::*,
    workflows,
    workspace::{AdaptiveLayout, Destination, Pane, Workspace},
};
use ferroui_base::layout::{HorizontalAlignment, VerticalAlignment};
use ferroui_base::media::{FontWeight, TextTrimming};
use ferroui_controls::TextBox;
use ferroui_view::prelude::*;
use serde_json::json;
use std::cell::Cell;
use std::rc::Rc;

ferroui_base::ferro_thread_local! {
    static READING_POSITION: Cell<ReadingPosition> = Cell::new(ReadingPosition::default());
    static READING_FOOTER: Cell<Option<Signal<ReadingPosition>>> = const { Cell::new(None) };
}

/// Only the small reading-navigation component subscribes to this value.
/// Neither the host snapshot nor the Workspace revision changes on scrolling.
pub(crate) fn update_reading_position(position: ReadingPosition) {
    if !READING_POSITION.with(|slot| slot.replace(position) != position) {
        return;
    }
    if let Some(signal) = READING_FOOTER.with(Cell::get) {
        if signal.is_alive() {
            signal.set_if_changed(position);
        } else {
            unregister_reading_footer(signal);
        }
    }
}

fn register_reading_footer(signal: Signal<ReadingPosition>) {
    READING_FOOTER.with(|slot| slot.set(Some(signal)));
    if signal.is_alive() {
        signal.set_if_changed(READING_POSITION.with(Cell::get));
    }
}

fn unregister_reading_footer(signal: Signal<ReadingPosition>) {
    READING_FOOTER.with(|slot| {
        if slot.get() == Some(signal) {
            slot.set(None);
        }
    });
}

/// Separate explicit navigation from host editing selection. The retained
/// canvas validates the current page ID and reveals it before the synchronous
/// selection command; an unchanged selectedId therefore cannot swallow Go.
pub(crate) fn navigate_to_page(id: &str) {
    let canvas =
        crate::CANVAS.with(|slot| slot.borrow().as_ref().and_then(|canvas| canvas.upgrade()));
    if let Some(canvas) = canvas {
        canvas.reveal_page(id);
    }
    dispatch(json!({"type":"select-page","id":id}));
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

pub fn header(
    state: &UiSnapshot,
    layout: AdaptiveLayout,
    workspace: Signal<Workspace>,
    destination: Destination,
) -> Element {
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
            if layout.navigation_expanded() {
                "Collapse navigation"
            } else {
                "Open navigation"
            },
            "menu",
            true,
            current.navigation_open,
            move || workspace.update(|w| w.toggle_navigation(layout)),
        )
    };
    let document = destination == Destination::Document && !state.camera_open;
    let title = if document {
        button().name("document-actions")
            .automation_properties_name(Some(format!("Document actions: {}",state.title)))
            .min_height(44.0).min_width(0.0).padding((12.0,4.0))
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .horizontal_content_alignment(HorizontalAlignment::Stretch)
            .on_click(move |_|workspace.update(|w|w.open(Pane::Document)))
            .child(rsx! {Grid{column_definitions:"*,20",column_spacing:8.0,
                TextBlock{name:"document-title",text:state.title.clone(),font_size:16.0,font_weight:FontWeight::SemiBold,
                    text_trimming:<dyn TextTrimming>::character_ellipsis(),vertical_alignment:VerticalAlignment::Center}
                Border{Grid.column:1,vertical_alignment:VerticalAlignment::Center,{icons::icon("more",18.0)}}
            }}).into_element()
    } else {
        text_block()
            .text(if state.camera_open {
                "Camera scan"
            } else {
                destination.title()
            })
            .font_size(20.0)
            .font_weight(FontWeight::SemiBold)
            .vertical_alignment(VerticalAlignment::Center)
            .text_trimming(<dyn TextTrimming>::character_ellipsis())
            .into_element()
    };
    let export = if document {
        button()
            .name("export")
            .key("header-export")
            .automation_properties_name(Some("Export PDF".into()))
            .class("accent")
            .min_height(44.0)
            .width(if layout.phone { 44.0 } else { 144.0 })
            .is_enabled(!state.pages.is_empty() && !state.busy)
            .on_click(|_| command("export"))
            .child(if layout.phone {
                icons::icon("export", 18.0)
            } else {
                button_content("Export PDF", "export")
            })
            .into_element()
    } else {
        Element::Empty
    };
    rsx! {Grid{name:"document-header",height:layout.header_height,column_definitions:"44,*,44,Auto",margin:(6.0,0.0),
        Border{vertical_alignment:VerticalAlignment::Center,{navigation}}
        Border{Grid.column:1,margin:(8.0,0.0),vertical_alignment:VerticalAlignment::Center,{title}}
        Border{Grid.column:2,vertical_alignment:VerticalAlignment::Center,
            {compact_button("workspace-help","Help and guided tasks (F1)","help",true,false,
                ||dispatch(json!({"type":"help-library"})))}
        }
        Border{Grid.column:3,vertical_alignment:VerticalAlignment::Center,{export}}
    }}
}

pub fn context(
    state: &UiSnapshot,
    layout: AdaptiveLayout,
    workspace: Signal<Workspace>,
) -> Element {
    let current = workspace.get();
    let canvas_width = layout.width
        - layout.navigation_width
        - if layout.docked && current.pane.is_some() {
            layout.panel_width
        } else {
            0.0
        };
    let scan = current.task == Pane::Scan;
    let object_mode = state.tool == "pdf-object";
    let drawing = !matches!(
        state.tool.as_str(),
        "select" | "pan" | "crop" | "pdf-object"
    );
    let node_mode =
        object_mode && state.pdf_editing["draft"]["objectPathMode"].as_str() == Some("nodes");
    let primary_tool = if node_mode {
        compact_button(
            "object-node-finish",
            "Finish node editing",
            "accept",
            !state.busy,
            true,
            || dispatch(json!({"type":"pdf-object-path-mode","value":"object"})),
        )
    } else if object_mode {
        compact_button(
            "object-select",
            "Select PDF objects",
            "select",
            !state.busy,
            true,
            || command("pdf-object-mode"),
        )
    } else {
        tool_button("select", "Select annotations", state)
    };
    let secondary_tool = if object_mode {
        compact_button(
            "object-properties",
            "Object properties",
            "edit",
            true,
            current.pane == Some(Pane::Edit),
            move || workspace.update(|w| w.toggle(Pane::Edit)),
        )
    } else if drawing {
        compact_button(
            "active-tool",
            format!(
                "{} tool active; annotation options",
                crate::review::label(&state.tool)
            ),
            &state.tool,
            state.selected_id.is_some() && !state.busy,
            true,
            move || workspace.update(|w| w.open(Pane::Annotate)),
        )
    } else {
        tool_button("pan", "Pan document", state)
    };
    let inspector = compact_button(
        "toggle-inspector",
        if current.pane.is_some() {
            "Hide task panel"
        } else {
            "Show task panel"
        },
        "tools",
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
    rsx! {Grid{name:"document-context",height:48.0,column_definitions:"Auto,*,Auto",margin:(6.0,0.0),
        Grid{column_definitions:if scan{"44,44,44"}else{"44,44"},vertical_alignment:VerticalAlignment::Center,
            {primary_tool}
            Border{Grid.column:1,{secondary_tool}}
            {if scan {border().grid_column(2).child(tool_button("crop","Crop page",state)).into_element()} else {Element::Empty}}
        }
        TextBlock{Grid.column:1,is_visible:!layout.phone&&canvas_width>=620.0,
            text:current.task.title(),font_size:13.0,margin:(12.0,0.0),
            text_trimming:<dyn TextTrimming>::character_ellipsis(),vertical_alignment:VerticalAlignment::Center}
        Grid{Grid.column:2,column_definitions:"44,44,44,44",vertical_alignment:VerticalAlignment::Center,
            {compact_button("undo","Undo","undo",state.can_undo&&!state.busy,false,||command("undo"))}
            Border{Grid.column:1,{compact_button("redo","Redo","redo",state.can_redo&&!state.busy,false,||command("redo"))}}
            Border{Grid.column:2,{inspector}}
            Border{Grid.column:3,{focus}}
        }
    }}
}

pub fn operation_height(state: &UiSnapshot, layout: AdaptiveLayout) -> f64 {
    if layout.width < 900.0 && workflows::camera_action_present(state, "capture-next-document") {
        104.0
    } else {
        56.0
    }
}

pub fn operation(state: &UiSnapshot, layout: AdaptiveLayout) -> Element {
    if state.camera_open {
        let next_document = workflows::camera_action_present(state, "capture-next-document");
        let wrapped = next_document && layout.width < 900.0;
        let retake = state.workflow["active"]["current"]["id"].as_str() == Some("quality")
            && workflows::camera_action_available(state, "camera-retake");
        let capture = if retake {
            workflows::camera_button(
                state,
                "workflow-camera-retake",
                "camera-retake",
                if layout.phone {
                    "Retake"
                } else {
                    "Retake page"
                },
                "camera",
                true,
            )
        } else {
            named_button(
                "camera-capture",
                "Capture",
                "camera",
                !state.busy,
                true,
                || command("camera-capture"),
            )
        };
        rsx! {Grid{name:"operation-bar",height:operation_height(state,layout),
            column_definitions:if next_document&&!wrapped{"*,*,*,*"}else{"*,*,*"},
            row_definitions:if wrapped{"56,48"}else{"56"},margin:(6.0,0.0),
            Border{vertical_alignment:VerticalAlignment::Center,{capture}}
            Border{Grid.column:1,vertical_alignment:VerticalAlignment::Center,{named_button("camera-switch","Switch","refresh",!state.busy,false,||command("camera-switch"))}}
            Border{Grid.column:2,vertical_alignment:VerticalAlignment::Center,{named_button("camera-close","Done","accept",true,false,||command("camera-close"))}}
            {if next_document {border().grid_row(if wrapped{1}else{0}).grid_column(if wrapped{0}else{3})
                .grid_column_span(if wrapped{3}else{1}).vertical_alignment(VerticalAlignment::Center)
                .child(workflows::camera_button(state,"workflow-camera-next-document","capture-next-document","Start next document","document",false)).into_element()
            } else {Element::Empty}}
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
        ("task-tools", "Tools", "tools", Pane::Tools),
        ("task-pages", "Pages", "pages", Pane::Pages),
        ("task-comments", "Comments", "comments", Pane::Comments),
        ("task-view", "View", "view", Pane::View),
    ].into_iter().enumerate().map(|(index,(name,label,icon,pane))| {
        let control = button().name(name).automation_properties_name(Some(label.into()))
            .class(if current.pane==Some(pane){"accent"}else{""})
            .min_width(0.0).min_height(44.0).height(56.0).padding((4.0,4.0))
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .on_click(move |_|workspace.update(|w|w.toggle(pane)))
            .child(rsx! {StackPanel{spacing:2.0,horizontal_alignment:HorizontalAlignment::Center,
                Border{horizontal_alignment:HorizontalAlignment::Center,{icons::icon(icon,18.0)}}
                TextBlock{text:label,font_size:12.0,horizontal_alignment:HorizontalAlignment::Center}
            }}).into_element();
        rsx! {Border{Grid.column:index as i32,{control}}}
    }).collect::<Vec<_>>();
    rsx! {Grid{name:"mobile-taskbar",height:56.0,column_definitions:"*,*,*,*",{items}}}
}

#[component(rerender)]
fn ReadingNavigation(
    pages: Rc<Vec<String>>,
    selected: Option<usize>,
    multiple: bool,
    enabled: bool,
    workspace: Signal<Workspace>,
) -> Element {
    let position = use_signal(|| READING_POSITION.with(Cell::get));
    use_effect_with((), move |_| {
        register_reading_footer(position);
        on_cleanup(move || unregister_reading_footer(position));
    });
    let reading = position.get();
    let reading = if multiple && reading.total == pages.len() {
        reading
    } else {
        ReadingPosition::selected(selected, pages.len())
    };
    let previous = reading
        .previous()
        .and_then(|index| pages.get(index))
        .cloned();
    let next = reading.next().and_then(|index| pages.get(index)).cloned();
    rsx! {Grid{name:"page-reading-navigation",column_definitions:"44,*,44",
        {compact_button("previous-page","Previous page","back",enabled&&previous.is_some(),false,move ||{if let Some(id)=&previous{navigate_to_page(id);}})}
        Border{Grid.column:1,vertical_alignment:VerticalAlignment::Center,horizontal_alignment:HorizontalAlignment::Center,
            {button().name("page-position").automation_properties_name(Some(reading.accessible_label())).min_height(44.0).min_width(0.0).padding((6.0,2.0))
                .on_click(move |_|workspace.update(|w|w.open(Pane::View)))
                .child(reading.label()).into_element()}
        }
        Border{Grid.column:2,{compact_button("next-page","Next page","forward",enabled&&next.is_some(),false,move ||{if let Some(id)=&next{navigate_to_page(id);}})}}
    }}
}

pub fn page_navigation(
    state: &UiSnapshot,
    layout: AdaptiveLayout,
    workspace: Signal<Workspace>,
) -> Element {
    let selected = state
        .pages
        .iter()
        .position(|p| Some(&p.id) == state.selected_id.as_ref());
    // The local component clones this Rc on a range change, not 500 page IDs
    // or the full UiSnapshot. A new ID list is needed only on a shell update.
    let page_ids = Rc::new(
        state
            .pages
            .iter()
            .map(|page| page.id.clone())
            .collect::<Vec<_>>(),
    );
    let multiple = state.page_layout != "single"
        && !state.compare_original
        && !state.camera_open
        && state.tool != "crop";
    let enabled = !state.busy && !state.pages.is_empty();
    let zoom = state.zoom;
    let current = workspace.get();
    let canvas_width = layout.width
        - layout.navigation_width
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
    rsx! {Grid{name:"page-navigation",height:44.0,column_definitions:"*,Auto,Auto",margin:(6.0,0.0),
        ReadingNavigation{pages:page_ids,selected,multiple,enabled,workspace}
        Border{Grid.column:1,
            {if wide {named_button("document-view",label,"view",true,current.pane==Some(Pane::View),move ||workspace.update(|w|w.toggle(Pane::View)))}
            else {compact_button("document-view",format!("View settings: {label}"),"view",true,current.pane==Some(Pane::View),move ||workspace.update(|w|w.toggle(Pane::View)))}}
        }
        Border{Grid.column:2,is_visible:wide,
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
    let can_save = !state.busy && !state.pages.is_empty();
    rsx! {StackPanel{spacing:crate::design::SECTION_GAP,
        {field("Document name","document-name",state.title.clone(),|value|dispatch(json!({"type":"rename-document","value":value})))}
        StackPanel{spacing:crate::design::ITEM_GAP,
            {section_header("Open & add", "Add pages here, or switch to a saved project.")}
            {action_grid([
                panel_button("document-import","Add files","import",can_open,false,||command("import")),
                panel_button("document-camera","Scan page","camera",can_open,false,||command("camera")),
                panel_button("document-new","New document","new-document",can_open,false,||command("new-document")),
                panel_button("document-open","Open project","open-project",can_open,false,||command("open-project")),
            ],2)}
            {panel_button("document-files","Browse files","files",true,false,move ||workspace.update(|w|w.navigate(Destination::Files)))}
        }
        StackPanel{spacing:crate::design::ITEM_GAP,
            {section_header("Save & share", "Projects keep your editable originals. PDFs are ready to share.")}
            {panel_button("document-export","Export PDF","export",can_save,true,||command("export"))}
            {action_grid([
                panel_button("document-save","Save project","save-project",can_save,false,||command("save-project")),
                panel_button("document-export-settings","PDF options","settings",can_save,false,move ||workspace.update(|w|w.open(Pane::Export))),
            ],2)}
        }
        {panel_button("document-display","View settings","view",true,false,move ||workspace.update(|w|w.open(Pane::View)))}
    }}
}

pub fn view_settings(
    state: &UiSnapshot,
    layout: AdaptiveLayout,
    workspace: Signal<Workspace>,
) -> Element {
    rsx! {ViewSettingsPane{state:state.clone(),layout,workspace}}
}

#[cfg(test)]
mod reading_footer_tests {
    use super::*;
    use ferroui_view::{effect, signal, Owner};

    #[test]
    fn scrolling_notifies_only_when_reading_range_changes() {
        READING_FOOTER.with(|slot| slot.set(None));
        READING_POSITION.with(|slot| slot.set(ReadingPosition::default()));
        let owner = Owner::new_root();
        let runs = Rc::new(Cell::new(0));
        let position = owner.with(|| {
            let position = signal(ReadingPosition::default());
            let runs = runs.clone();
            effect(move || {
                position.get();
                runs.set(runs.get() + 1);
            });
            register_reading_footer(position);
            on_cleanup(move || unregister_reading_footer(position));
            position
        });
        let reading = ReadingPosition {
            first: Some(100),
            last: Some(101),
            total: 500,
        };
        update_reading_position(reading);
        let count = runs.get();
        for _ in 0..200 {
            update_reading_position(reading);
        }
        assert_eq!(
            runs.get(),
            count,
            "pixel-level scrolling must not rerender the footer"
        );
        assert_eq!(position.get(), reading);
        owner.dispose();
        assert_eq!(READING_FOOTER.with(Cell::get), None);
        update_reading_position(ReadingPosition::selected(Some(102), 500));
        assert_eq!(
            runs.get(),
            count,
            "removed footer must not receive notifications"
        );
    }

    #[test]
    fn replacing_a_top_level_does_not_unregister_its_new_footer() {
        READING_FOOTER.with(|slot| slot.set(None));
        let old_owner = Owner::new_root();
        let old = old_owner.with(|| signal(ReadingPosition::default()));
        register_reading_footer(old);
        let new_owner = Owner::new_root();
        let new = new_owner.with(|| signal(ReadingPosition::default()));
        register_reading_footer(new);
        unregister_reading_footer(old);
        old_owner.dispose();
        let reading = ReadingPosition::selected(Some(7), 500);
        update_reading_position(reading);
        assert_eq!(new.get(), reading);
        assert_eq!(READING_FOOTER.with(Cell::get), Some(new));
        // Even a host disposal that bypasses normal component cleanup is safe.
        new_owner.dispose();
        update_reading_position(ReadingPosition::selected(Some(8), 500));
        assert_eq!(READING_FOOTER.with(Cell::get), None);
    }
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
    let layout_modes = [
        ("single", "Single page", "page-single"),
        ("continuous", "Continuous", "page-continuous"),
        ("facing", "Facing pages", "page-facing"),
        ("grid", "Page grid", "page-grid"),
    ]
    .into_iter()
    .map(|(value, label, icon)| {
        panel_button(
            format!("view-layout-{value}"),
            label,
            icon,
            enabled,
            state.page_layout == value,
            move || dispatch(json!({"type":"page-layout","value":value})),
        )
    })
    .collect::<Vec<_>>();
    let page_input = use_signal(String::new);
    rsx! {StackPanel{spacing:14.0,
        {heading("Page display")}
        {action_grid(layout_modes,2)}
        {panel_button("view-cover","Show cover separately","page-facing",enabled&&state.page_layout=="facing",state.show_cover,move ||dispatch(json!({"type":"view-cover","value":cover})))}
        {caption("Scroll to read. Select a page to edit. Double-click a grid page to open it.")}
        {rule()}
        {heading("Go to page")}
        Grid{column_definitions:"*,Auto",
            {text_box().name("view-page-number").automation_properties_name(Some("Go to page number".into())).text(page_input.get()).placeholder_text("Page number").min_height(44.0)
                .on_changed(TextBox::text_property(),move |value|{page_input.set_if_changed(value.clone().unwrap_or_default());}).into_element()}
            Border{Grid.column:1,margin:(6.0,0.0,0.0,0.0),
                {named_button("view-go-page","Go","forward",enabled,false,move ||{
                    if let Ok(number)=page_input.get().trim().parse::<usize>() {
                        if let Some(page)=crate::snapshot().pages.get(number.saturating_sub(1)).filter(|_|number>0) {
                            navigate_to_page(&page.id);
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
            Border{Grid.column:1,margin:(8.0,0.0),{panel_button("zoom-fit","Fit page","fit",enabled,false,||crate::fit_document(false))}}
            Border{Grid.column:2,{compact_button("zoom-in","Zoom in","zoom-in",enabled,false,move ||dispatch(json!({"type":"zoom","value":(zoom*1.25).min(8.0)})))}}
        }
        {action_grid([
            panel_button("zoom-fit-width","Fit width","fit",enabled,false,||crate::fit_document(true)),
            panel_button("view-pan","Pan document","pan",enabled,state.tool=="pan",||dispatch(json!({"type":"tool","tool":"pan"}))),
        ],2)}
        {rule()}
        {heading("Workspace")}
        {action_grid([
            panel_button("view-compare","Compare original","compare",enabled,state.compare_original,move ||{
                workspace.update(|w|w.show_document(layout.temporary_panes()));
                dispatch(json!({"type":"compare","value":compare}));
            }),
            panel_button("view-focus",if current.focus{"Exit focus"}else{"Focus mode"},"focus",true,current.focus,move ||workspace.update(Workspace::toggle_focus)),
        ],2)}
        {rule()}
        {caption(if layout.phone{"Pinch with two fingers to zoom. Use Pan to move around the page; use Select to edit an annotation."}else{"Use the wheel to scroll, or zoom while holding Ctrl. Pan moves the page; Select edits annotations. Touch screens also support pinch to zoom."})}
    }}
}
