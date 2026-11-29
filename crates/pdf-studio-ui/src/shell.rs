//! Adaptive document workspace built from the standard WinUI control templates.
//! Application destinations and document tasks are separate presentation state;
//! the host remains the sole owner of pages, annotations, files and undo history.

use crate::canvas::DocumentCanvas;
use crate::workspace::{AdaptiveLayout, Destination, Pane, Workspace as WorkspaceState};
use crate::{
    catalog, edit, files, home, icons, inspector, pages, review, signing, toolbars, widgets::*,
};
use ferroui_base::input::Key;
use ferroui_base::layout::{HorizontalAlignment, VerticalAlignment};
use ferroui_base::media::TextTrimming;
use ferroui_base::{BoxedValue, Ref};
use ferroui_controls::automation::AutomationProperties;
use ferroui_controls::primitives::ScrollBarVisibility;
use ferroui_controls::{
    Border, Button, Control, ItemsSource, NavigationView, NavigationViewBackButtonVisible,
    NavigationViewItem, NavigationViewItemSeparator, NavigationViewPaneDisplayMode, TextBox,
};
use ferroui_view::prelude::*;
use serde_json::json;
use std::rc::Rc;

const NAVIGATION: &[(&str, &str)] = &[
    ("home", "Home"),
    ("tools", "All tools"),
    ("files", "Files"),
    ("document", "Document"),
    ("adjust", "Scan & clean"),
    ("annotate", "Annotate"),
    ("edit", "Edit PDF"),
    ("forms", "Fill & prepare forms"),
    ("sign", "E-sign"),
    ("ocr", "Recognize text"),
    ("pages", "Organize pages"),
    ("comments", "Comments"),
    ("export", "Save & export"),
];

fn navigate(workspace: Signal<WorkspaceState>, key: &str, temporary: bool) {
    workspace.update(|w| match key {
        "home" => w.navigate(Destination::Home),
        "tools" => w.navigate(Destination::Tools),
        "files" => w.navigate(Destination::Files),
        "document" => w.show_document(temporary),
        _ => {
            if let Some(pane) = Pane::from_key(key) {
                w.open(pane);
            }
        }
    });
}

#[component(rerender)]
pub fn Workspace() -> Element {
    let state_signal = use_signal(crate::snapshot);
    let width_signal = use_signal(|| crate::WIDTH.with(|value| value.get()));
    let height_signal = use_signal(|| crate::HEIGHT.with(|value| value.get()));
    let revision = use_signal(|| 0u64);
    let workspace = use_signal(WorkspaceState::default);
    let surface_size = use_signal(|| (0.0_f64, 0.0_f64));
    let canvas_ref = use_hook(NodeRef::<DocumentCanvas>::new);
    let close_ref = use_hook(NodeRef::<Button>::new);
    crate::STATE_SIGNAL.with(|slot| slot.set(Some(state_signal)));
    crate::WIDTH_SIGNAL.with(|slot| slot.set(Some(width_signal)));
    crate::HEIGHT_SIGNAL.with(|slot| slot.set(Some(height_signal)));
    crate::REVISION.with(|slot| slot.set(Some(revision)));
    revision.get();
    let state = state_signal.get();
    let width = width_signal.get();
    let height = height_signal.get();
    let intent = workspace.get();
    let destination = if state.camera_open {
        Destination::Document
    } else if state.pages.is_empty() && intent.destination == Destination::Document {
        Destination::Home
    } else {
        intent.destination
    };
    let editor = destination == Destination::Document;
    let operation = editor
        && (state.camera_open || matches!(state.tool.as_str(), "crop" | "polygon" | "polyline"));
    let layout = AdaptiveLayout::new(width, height, intent.focus, editor, operation);
    let temporary = layout.temporary_panes();
    let pane_visible = editor
        && !state.camera_open
        && !intent.focus
        && intent.pane.is_some()
        && !(layout.phone && operation);
    let pane = if pane_visible { intent.pane } else { None };
    let layout = layout
        .with_panel(pane_visible)
        .expanded(intent.expanded_panel);
    // Moving between a transient sheet, its thread detail, and the canvas must
    // leave keyboard focus on a visible control. Otherwise hiding the invoking
    // button makes raw keys fall back to the top level rather than this view.
    let thread = if pane == Some(Pane::Comments) {
        state.selected_annotation_id.clone()
    } else {
        None
    };
    use_effect_with(
        (editor, pane, intent.focus, intent.navigation_open, thread),
        move |(editor, pane, _, navigation, _)| {
            if *editor && !*navigation {
                if pane.is_some() {
                    if let Some(close) = close_ref.get_untracked() {
                        close.focus();
                    }
                } else if let Some(canvas) = canvas_ref.get_untracked() {
                    canvas.focus();
                }
            }
        },
    );

    // Presentation follows commands even if the underlying document value does
    // not change (for example, choosing the already-selected drawing tool).
    crate::UI_INTENT.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(move |command| {
            if let Some(kind) = command.get("type").and_then(|v| v.as_str()) {
                let mut next = workspace.get();
                next.before_command(kind, temporary);
                if kind == "storage-open"
                    && command
                        .get("id")
                        .and_then(|value| value.as_str())
                        .is_some_and(|id| {
                            crate::snapshot()
                                .storage
                                .items
                                .iter()
                                .any(|item| item.id == id && item.kind == "file")
                        })
                {
                    // Reopening a saved project can preserve its selected page
                    // ID, so selection-change effects alone cannot route it.
                    next.show_document(temporary);
                }
                workspace.set_if_changed(next);
            }
        }))
    });
    crate::UI_DISMISS.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(move || {
            let mut next = workspace.get();
            let handled = next.dismiss_visible(pane_visible);
            workspace.set_if_changed(next);
            handled
        }))
    });
    crate::WORKSPACE_STATE.with(|slot| {
        *slot.borrow_mut() = json!({
            "width":layout.width,"height":layout.height,"sizeClass":layout.size_class(),
            "phone":layout.phone,"shortHeight":layout.short_height,
            "destination":destination.key(),"task":intent.task.key(),
            "panel":intent.pane.map(Pane::key),"panelVisible":pane_visible,
            "panelPresentation":layout.presentation(pane),
            "navigationOpen":intent.navigation_open,"focus":intent.focus,"expandedPanel":intent.expanded_panel,
            "pageLayout":state.page_layout,"showCover":state.show_cover,
        })
    });

    let comment_inputs = review::CommentInputs {
        search: use_signal(String::new),
        filter: use_signal(|| "all".into()),
        reply: use_signal(String::new),
    };
    let file_inputs = files::FileInputs {
        search: use_signal(String::new),
        name: use_signal(String::new),
        folder: use_signal(String::new),
        rename: use_signal(String::new),
        client_id: use_signal(String::new),
        tenant: use_signal(|| "common".into()),
        delete_id: use_signal(|| None),
        move_id: use_signal(|| None),
        copy: use_signal(|| false),
        replace_id: use_signal(|| None),
    };
    // A project opened from Files (or restored on startup) takes the user to
    // its page. Navigating Home/Files alone never mutates the selected page.
    use_effect_with(
        (state.selected_id.clone(), state.camera_open),
        move |(id, camera)| {
            let mut next = workspace.get();
            if *camera
                || (id.is_some()
                    && matches!(next.destination, Destination::Home | Destination::Files))
            {
                next.show_document(temporary);
                workspace.set_if_changed(next);
            }
        },
    );

    let nav_items: Vec<Ref<NavigationViewItem>> = use_hook(|| {
        NAVIGATION
            .iter()
            .map(|(name, label)| {
                let item = NavigationViewItem::new();
                item.set_name(Some(format!("nav-{name}")));
                item.set_content(Some(Rc::new(label.to_string())));
                item.set_icon(Some(icons::native(name).upcast()));
                item.set_min_height(44.0);
                AutomationProperties::set_name(&item, Some(*label));
                item
            })
            .collect()
    });
    let nav_source: ItemsSource = use_hook({
        let items = nav_items.clone();
        move || {
            let mut controls: Vec<BoxedValue> = Vec::new();
            for (index, item) in items.iter().enumerate() {
                if index == 4 {
                    controls.push(Control::boxed(&NavigationViewItemSeparator::new()));
                }
                controls.push(Control::boxed(item));
            }
            controls.into()
        }
    });
    for (index, item) in nav_items.iter().enumerate() {
        item.set_is_enabled(if state.camera_open {
            index == 3
        } else {
            index < 3 || !state.pages.is_empty()
        });
    }
    let active_nav = if editor {
        pane.map_or("document", Pane::key)
    } else {
        destination.key()
    };
    let nav_selected = nav_items
        .iter()
        .find(|item| item.name().as_deref() == Some(&format!("nav-{active_nav}")))
        .map(Control::boxed);
    let open: Rc<dyn Fn(Pane)> = Rc::new(move |pane| workspace.update(|w| w.open(pane)));
    let panel_width = if layout.docked {
        layout.panel_width
    } else if intent.expanded_panel && !layout.phone {
        640.0_f64.min((layout.width - layout.navigation_width).max(1.0))
    } else {
        layout.sheet_width()
    };
    let selected_panel = intent.pane.unwrap_or(intent.task);
    let panel_content = match selected_panel {
        Pane::Tools => catalog::contents(&state, (panel_width - 24.0).max(1.0), open.clone()),
        Pane::Scan => inspector::adjust_panel(&state),
        Pane::Annotate => review::tools_panel(&state),
        Pane::Edit => edit::edit_panel(&state),
        Pane::Forms => edit::forms_panel(&state),
        Pane::Sign => signing::panel(&state),
        Pane::Ocr => inspector::ocr_panel(&state),
        Pane::Comments => review::comments_panel(&state, comment_inputs),
        Pane::Export => inspector::export_panel(&state),
        Pane::Pages => pages::pane(&state, layout.phone),
        Pane::Document => toolbars::document_actions(&state, layout, workspace),
        Pane::View => toolbars::view_settings(&state, layout, workspace),
    };
    let scroll_key = if matches!(selected_panel, Pane::Comments | Pane::Annotate) {
        format!(
            "{}:{}",
            selected_panel.key(),
            state.selected_annotation_id.as_deref().unwrap_or("list")
        )
    } else {
        selected_panel.key().to_string()
    };
    let panel_body = if selected_panel == Pane::Pages {
        border()
            .grid_row(1)
            .margin((0.0, 8.0, 0.0, 0.0))
            .child(panel_content)
            .into_element()
    } else {
        scroll_viewer()
            .name("inspector-scroll")
            .key(scroll_key)
            .grid_row(1)
            .margin((0.0, 8.0, 0.0, 0.0))
            .horizontal_scroll_bar_visibility(ScrollBarVisibility::Disabled)
            .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
            .child(panel_content)
            .into_element()
    };
    let left_width = if pane.is_some_and(Pane::is_left) && layout.docked {
        panel_width
    } else {
        0.0
    };
    let right_width = if pane.is_some_and(|p| !p.is_left()) && layout.docked {
        panel_width
    } else {
        0.0
    };
    let panel_column = if !layout.docked || selected_panel.is_left() {
        0
    } else {
        2
    };
    let panel = border().name("inspector-pane").grid_column(panel_column)
        .grid_column_span(if layout.docked {1} else {4})
        .is_visible(pane_visible).width(panel_width)
        .max_width(if surface_size.get().0>0.0 {surface_size.get().0} else {f64::INFINITY})
        .max_height(if surface_size.get().1>0.0 {surface_size.get().1} else {f64::INFINITY})
        .height(if layout.docked {f64::NAN} else if intent.expanded_panel {layout.body_height()} else {layout.sheet_height()})
        .vertical_alignment(if layout.docked {VerticalAlignment::Stretch} else {VerticalAlignment::Bottom})
        .horizontal_alignment(if layout.docked {HorizontalAlignment::Stretch} else {HorizontalAlignment::Right})
        .padding(12.0).border_thickness(1.0).corner_radius(if temporary {12.0} else {0.0})
        .dynamic_resource(Border::background_property(),"SolidBackgroundFillColorBaseBrush")
        .dynamic_resource(Border::border_brush_property(),"CardStrokeColorDefaultBrush")
        .child(rsx! {Grid{row_definitions:"44,*",
            Grid{column_definitions:"*,44,44",
                TextBlock{text:selected_panel.title(),font_size:14.0,text_trimming:<dyn TextTrimming>::character_ellipsis(),vertical_alignment:VerticalAlignment::Center}
                Border{Grid.column:1,
                    {compact_button("expand-inspector",if intent.expanded_panel{"Restore drawer size"}else{"Expand drawer"},"fit",true,intent.expanded_panel,
                        move || workspace.update(|w|w.expanded_panel=!w.expanded_panel))}
                }
                Border{Grid.column:2,
                    {button().name("close-inspector").node_ref(close_ref)
                        .automation_properties_name(Some("Close panel".into())).width(44.0).height(44.0)
                        .on_click(move |_|workspace.update(|w|w.pane=None))
                        .child(icons::icon("close",18.0)).into_element()}
                }
            }
            {panel_body}
        }}).into_element();
    let backdrop = border()
        .name("pane-backdrop")
        .grid_column_span(4)
        .is_visible(pane_visible && temporary)
        .dynamic_resource(Border::background_property(), "SmokeFillColorDefaultBrush")
        .on_pointer_pressed(move |event| {
            workspace.update(|w| w.pane = None);
            event.set_handled(true);
        })
        .into_element();

    // Keep this canvas at one stable location in the retained tree across all
    // widths and destinations; preview buffers and pointer capture stay intact.
    let body = rsx! {Grid{name:"workspace-surface",
        on_size_changed:move |event|surface_size.set_if_changed((event.new_size().width,event.new_size().height)),
        Grid{is_visible:editor,column_definitions:format!("{left_width},*,{right_width},{}",layout.utility_width),
            Grid{Grid.column:1,row_definitions:format!("{},*,{},{}",if operation||intent.focus{0}else{48},if operation{0.0}else{layout.pagebar_height()},if operation{56}else{0}),
                Border{is_visible:!operation&&!intent.focus,{toolbars::context(&state,layout,workspace)}}
                {El::<DocumentCanvas>::new().name("document-canvas").node_ref(canvas_ref).grid_row(1)
                    .is_enabled(!state.busy&&!intent.navigation_open&&!(temporary&&pane_visible)).into_element()}
                Border{Grid.row:2,is_visible:!operation&&layout.pagebar_height()>0.0,{toolbars::page_navigation(&state,layout,workspace)}}
                Border{Grid.row:3,is_visible:operation,{toolbars::operation(&state,layout)}}
            }
            Border{Grid.column:3,is_visible:layout.utility_width>0.0,
                border_thickness:(1.0,0.0,0.0,0.0),
                dynamic_resource(Border::border_brush_property(),"CardStrokeColorDefaultBrush"),
                {toolbars::utility(&state,layout,workspace)}
            }
            {backdrop}
            {panel}
        }
        Border{is_visible:destination==Destination::Home,{home::view(&state,layout,workspace)}}
        Border{is_visible:destination==Destination::Files,{files::panel(&state,file_inputs,layout.phone)}}
        Border{is_visible:destination==Destination::Tools,
            {catalog::catalog(&state,(width-layout.navigation_width).max(1.0),open)}
        }
    }};
    let navigation = navigation_view()
        .name("workspace-navigation")
        .pane_title("Pdf Studio")
        .is_settings_visible(false)
        .is_back_button_visible(NavigationViewBackButtonVisible::Collapsed)
        .always_show_header(false)
        .compact_pane_length(56.0)
        .open_pane_length(244.0)
        .pane_display_mode(if layout.phone || intent.focus {
            NavigationViewPaneDisplayMode::LeftMinimal
        } else {
            NavigationViewPaneDisplayMode::LeftCompact
        })
        .is_pane_visible(!intent.focus)
        .is_pane_toggle_button_visible(false)
        .is_pane_open(intent.navigation_open)
        .menu_items_source(Some(nav_source))
        .selected_item(nav_selected)
        .on_changed(NavigationView::is_pane_open_property(), move |value| {
            let mut next = workspace.get();
            next.navigation_open = *value;
            workspace.set_if_changed(next);
        })
        .with(move |nav| {
            nav.item_invoked(move |event| {
                if let Some(key) = event
                    .invoked_item_container()
                    .and_then(|item| item.name())
                    .and_then(|name| name.strip_prefix("nav-").map(str::to_string))
                {
                    // `with` runs only when the NavigationView is mounted.
                    // Read the current viewport here, never the initial layout.
                    let current = workspace.get();
                    let live_layout = AdaptiveLayout::new(
                        crate::WIDTH.with(|value| value.get()),
                        crate::HEIGHT.with(|value| value.get()),
                        current.focus,
                        true,
                        false,
                    );
                    navigate(workspace, &key, live_layout.temporary_panes());
                }
            })
            .detach();
        })
        .child(body)
        .into_element();

    rsx! {Border{
        on_key_down:|event| {
            if event.key==Key::Escape && !event.handled()
                && !event.source().is_some_and(|source|source.cast::<TextBox>().is_some())
                && crate::handle_escape() {
                event.set_handled(true);
            }
        },
        dynamic_resource(Border::background_property(),"SolidBackgroundFillColorBaseBrush"),
        Grid{row_definitions:format!("{},{},*,{},{}",layout.header_height,layout.command_height,layout.taskbar_height,layout.status_height),
            Border{is_visible:layout.header_height>0.0,{toolbars::header(&state,layout,workspace)}}
            Border{Grid.row:1,is_visible:layout.command_height>0.0,{toolbars::commands(&state,layout,workspace)}}
            Border{Grid.row:2,{navigation}}
            Border{Grid.row:3,is_visible:layout.taskbar_height>0.0,{toolbars::taskbar(&state,layout,workspace)}}
            Border{Grid.row:4,is_visible:layout.status_height>0.0,padding:(10.0,2.0),border_thickness:(0.0,1.0,0.0,0.0),
                dynamic_resource(Border::border_brush_property(),"CardStrokeColorDefaultBrush"),
                Grid{column_definitions:"*,Auto",
                    TextBlock{text:state.error.clone().unwrap_or_else(||state.status.clone()),font_size:11.0,vertical_alignment:VerticalAlignment::Center,text_trimming:<dyn TextTrimming>::character_ellipsis()}
                    TextBlock{Grid.column:1,text:format!("{} pages",state.pages.len()),font_size:11.0,vertical_alignment:VerticalAlignment::Center,margin:(8.0,0.0,0.0,0.0)}
                }
            }
            ProgressBar{Grid.row:0,is_visible:state.busy,height:3.0,vertical_alignment:VerticalAlignment::Bottom,minimum:0.0,maximum:100.0,value:state.progress,is_indeterminate:state.progress<=0.0}
        }
    }}
}
