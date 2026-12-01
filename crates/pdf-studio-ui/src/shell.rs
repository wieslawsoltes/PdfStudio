//! Adaptive document workspace built from the standard WinUI control templates.
//! Application destinations and document tasks are separate presentation state;
//! the host remains the sole owner of pages, annotations, files and undo history.

use crate::canvas::DocumentCanvas;
use crate::workspace::{
    AdaptiveLayout, Destination, InspectionCoordinator, InspectionNeed, InspectionRequest,
    NavigationPresentation, Pane, Workspace as WorkspaceState,
};
use crate::{
    catalog, document_tools, edit, files, guidance, home, icons, inspector, pages, review,
    settings, signing, structure_tools, text_tools, toolbars, widgets::*, workflows,
};
use ferroui_base::input::Key;
use ferroui_base::layout::{HorizontalAlignment, VerticalAlignment};
use ferroui_base::media::{FontWeight, TextTrimming};
use ferroui_base::{BoxedValue, Ref};
use ferroui_controls::automation::AutomationProperties;
use ferroui_controls::primitives::ScrollBarVisibility;
use ferroui_controls::{
    Border, Button, Control, ItemsSource, NavigationView, NavigationViewBackButtonVisible,
    NavigationViewItem, NavigationViewItemHeader, NavigationViewPaneDisplayMode, TextBox,
};
use ferroui_view::prelude::*;
use serde_json::json;
use std::{cell::RefCell, rc::Rc};

const NAVIGATION: &[(&str, &str)] = &[
    ("home", "Home"),
    ("files", "Files"),
    ("tools", "All tools"),
    ("workflows", "Workflows"),
    ("document", "Document"),
    ("edit", "Edit PDF"),
    ("annotate", "Annotate"),
    ("comments", "Comments"),
    ("forms", "Forms"),
    ("sign", "E-sign"),
    ("adjust", "Scan & clean"),
    ("ocr", "Recognize text"),
    ("pages", "Organize pages"),
    ("view", "View settings"),
    ("export", "Save & export"),
    ("settings", "Settings"),
];

fn navigate(workspace: Signal<WorkspaceState>, key: &str, temporary: bool) {
    if key == "workflows" {
        workflows::open();
        return;
    }
    workspace.update(|w| match key {
        "home" => w.navigate(Destination::Home),
        "tools" => w.navigate(Destination::Tools),
        "workflows" => w.navigate(Destination::Workflows),
        "files" => w.navigate(Destination::Files),
        "settings" => w.navigate(Destination::Settings),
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
    } else if state.pages.is_empty()
        && intent.destination == Destination::Document
        && intent.pane != Some(Pane::Protect)
    {
        Destination::Home
    } else {
        intent.destination
    };
    let editor = destination == Destination::Document;
    // Project, file and settings activities use the same manual workflow
    // contract as document tools. Keep their return action visible too,
    // including the empty-project Home state after New/Open project.
    let show_workflow_companion = destination != Destination::Workflows
        && workflows::companion_available(&state)
        && !state.camera_open;
    use_effect_with(
        (
            destination,
            state.workflow["library"].as_bool().unwrap_or(false),
        ),
        move |(destination, library)| {
            if *destination != Destination::Workflows && *library {
                crate::dispatch(json!({"type":"workflow","action":"background"}));
            }
        },
    );
    use_effect_with(
        (
            destination,
            state.workflow["library"].clone(),
            state.workflow["active"]["id"].clone(),
            state.workflow["active"]["current"]["id"].clone(),
        ),
        move |(destination, _, _, _)| {
            if *destination == Destination::Workflows {
                let target = crate::SNAPSHOT.with(|slot| workflows::focus_target(&slot.borrow()));
                guidance::focus_later(&target, true);
            }
        },
    );
    let operation = editor
        && (state.camera_open || matches!(state.tool.as_str(), "crop" | "polygon" | "polyline"));
    let layout = AdaptiveLayout::new(width, height, intent.focus, editor, operation)
        .with_navigation(intent.navigation_compact);
    let navigation_overlay = intent.navigation_overlay(layout);
    let temporary = layout.temporary_panes();
    let pane = intent.presented_pane(destination, state.camera_open, operation, layout);
    let pane_visible = pane.is_some();
    let mut layout = layout
        .with_panel(pane_visible)
        .with_navigation_overlay(navigation_overlay)
        .expanded(intent.expanded_panel);
    // A guide already provides a title, help and an always-visible exit. On a
    // short viewport, reclaim the ordinary header for the actual tool instead
    // of reducing nested action scrollers to zero height.
    if guidance::active() && layout.short_height {
        layout.header_height = 0.0;
        layout.taskbar_height = 0.0;
    }
    // A wide pinned pane and a phone overlay have different intent. Resizing
    // to the pinned presentation consumes any transient opening, so returning
    // to a phone never restores an old overlay over the document.
    use_effect_with(layout.navigation_expanded(), move |expanded| {
        if *expanded && workspace.get().navigation_open {
            workspace.update(|w| w.navigation_open = false);
        }
    });
    // Moving between a transient sheet, its thread detail, and the canvas must
    // leave keyboard focus on a visible control. Otherwise hiding the invoking
    // button makes raw keys fall back to the top level rather than this view.
    let thread = if pane == Some(Pane::Comments) {
        state.selected_annotation_id.clone()
    } else {
        None
    };
    use_effect_with(
        (editor, pane, intent.focus, navigation_overlay, thread),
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

    let inspections = use_hook(|| Rc::new(RefCell::new(InspectionCoordinator::default())));
    // One effect owns both lazy reads. A successful read changes its loaded flag
    // even if the host's busy true/false publications coalesce into one render;
    // Each attempt also advances an epoch, so identical repeated failures still
    // wake the deferred inspector without depending on a changed error message.
    use_effect_with(
        (
            (pane, state.tool.clone(), destination, state.camera_open),
            (
                state.pdf_editing["documentId"].clone(),
                state.pdf_editing["modelPageId"].clone(),
                state.pdf_editing["sourceId"].clone(),
                state.pdf_editing["pageIndex"].clone(),
                state.pdf_editing["available"].clone(),
                state.pdf_editing["loaded"].clone(),
                state.pdf_editing["inspectionEpoch"].clone(),
            ),
            (
                state.document_tools["documentId"].clone(),
                state.document_tools["modelPageId"].clone(),
                state.document_tools["sourceId"].clone(),
                state.document_tools["pageIndex"].clone(),
                state.document_tools["available"].clone(),
                state.document_tools["loaded"].clone(),
                state.document_tools["inspectionEpoch"].clone(),
            ),
            (
                state.busy,
                state.storage.busy,
                state.error.clone(),
                state.status.clone(),
            ),
        ),
        move |_| {
            let latest = crate::snapshot();
            let current = workspace.get_untracked();
            let operation = latest.camera_open
                || matches!(latest.tool.as_str(), "crop" | "polygon" | "polyline");
            let live_layout = AdaptiveLayout::new(
                crate::WIDTH.with(|v| v.get()),
                crate::HEIGHT.with(|v| v.get()),
                current.focus,
                current.destination == Destination::Document,
                operation,
            )
            .with_navigation(current.navigation_compact);
            let visible = current.presented_pane(
                current.destination,
                latest.camera_open,
                operation,
                live_layout,
            );
            let editing = &latest.pdf_editing;
            let tools = &latest.document_tools;
            let request = inspections.borrow_mut().next(
                InspectionNeed {
                    binding: (
                        editing["documentId"].as_str().unwrap_or_default(),
                        editing["modelPageId"].as_str().unwrap_or_default(),
                        editing["sourceId"].as_str().unwrap_or_default(),
                        editing["pageIndex"].as_u64().unwrap_or(0),
                    ),
                    active: (matches!(visible, Some(Pane::Edit | Pane::Forms))
                        || (current.destination == Destination::Document
                            && latest.tool == "pdf-object"))
                        && editing["available"].as_bool().unwrap_or(false),
                    loaded: editing["loaded"].as_bool().unwrap_or(false),
                },
                InspectionNeed {
                    binding: (
                        tools["documentId"].as_str().unwrap_or_default(),
                        tools["modelPageId"].as_str().unwrap_or_default(),
                        tools["sourceId"].as_str().unwrap_or_default(),
                        tools["pageIndex"].as_u64().unwrap_or(0),
                    ),
                    active: visible.is_some_and(Pane::document_tools)
                        && tools["available"].as_bool().unwrap_or(false),
                    loaded: tools["loaded"].as_bool().unwrap_or(false),
                },
                latest.busy || latest.storage.busy,
            );
            // Release the coordinator borrow before any synchronous host update.
            if let Some(request) = request {
                crate::command(match request {
                    InspectionRequest::Pdf => "pdf-inspect",
                    InspectionRequest::DocumentTools => "doc-tools-inspect",
                });
            }
        },
    );
    use_effect_with(
        state.document_tools["unlockEpoch"].as_u64().unwrap_or(0),
        move |epoch| {
            if *epoch > 0
                && crate::snapshot().document_tools["pendingUnlock"]
                    .as_array()
                    .is_some_and(|items| !items.is_empty())
            {
                workspace.update(|w| w.open(Pane::Protect));
            }
        },
    );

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
        show_projects: use_signal(|| true),
        project: crate::projects::ProjectInputs {
            search: use_signal(String::new),
            rename: use_signal(String::new),
            delete_id: use_signal(|| None),
        },
    };

    guidance::set_context(if destination == Destination::Document {
        intent.pane.unwrap_or(intent.task).key()
    } else {
        destination.key()
    });
    guidance::install_route(move |id| {
        if id == "workflows" {
            workflows::open();
            return;
        }
        let Some((feature, _)) = crate::guidance_catalog::resolve(id) else {
            return;
        };
        let latest = crate::snapshot();
        if latest.pages.is_empty() && feature.requires != "none" {
            workspace.update(|w| w.navigate(Destination::Home));
            return;
        }
        workspace.update(|w| {
            w.focus = false;
            match feature.destination.as_str() {
                "home" => w.navigate(Destination::Home),
                "files" => w.navigate(Destination::Files),
                "settings" => w.navigate(Destination::Settings),
                "document" => w.open(Pane::Document),
                key => {
                    if let Some(pane) = Pane::from_key(key) {
                        w.open(pane);
                    }
                }
            }
        });
        if feature.destination == "files" {
            file_inputs
                .show_projects
                .set_if_changed(feature.id == "projects");
        }
    });

    // Presentation follows commands even if the underlying document value does
    // not change (for example, choosing the already-selected drawing tool).
    crate::UI_INTENT.with(|slot| {
        *slot.borrow_mut() = Some(Rc::new(move |command| {
            if let Some(kind) = command.get("type").and_then(|v| v.as_str()) {
                let mut next = workspace.get();
                if kind == "workflow" {
                    match command["action"].as_str().unwrap_or_default() {
                        "open" | "start" | "close" | "import-recipe" | "restore" => {
                            next.navigate(Destination::Workflows)
                        }
                        "show-tool" => {
                            let target = crate::SNAPSHOT.with(|slot| {
                                slot.borrow().workflow["active"]["current"]["destination"]
                                    .as_str()
                                    .unwrap_or("document")
                                    .to_owned()
                            });
                            match target.as_str() {
                                "home" => next.navigate(Destination::Home),
                                "files" => {
                                    next.navigate(Destination::Files);
                                    file_inputs.show_projects.set_if_changed(false);
                                }
                                "projects" => {
                                    next.navigate(Destination::Files);
                                    file_inputs.show_projects.set_if_changed(true);
                                }
                                "workflows" => next.navigate(Destination::Workflows),
                                "settings" => next.navigate(Destination::Settings),
                                "tools" => next.navigate(Destination::Tools),
                                "document" => next.show_document(true),
                                _ => {
                                    if let Some(pane) = Pane::from_key(&target) {
                                        next.open(pane);
                                    }
                                }
                            }
                        }
                        "select-page" | "open-result" => next.show_document(true),
                        _ => {}
                    }
                }
                if kind.starts_with("storage-") {
                    file_inputs.show_projects.set_if_changed(false);
                } else if kind.starts_with("project-") {
                    file_inputs.show_projects.set_if_changed(true);
                }
                next.before_command(kind, temporary);
                if kind == "pdf-object-properties" {
                    next.open(Pane::Edit);
                }
                if matches!(kind, "project-open" | "project-new") {
                    next.show_document(true);
                }
                if matches!(kind, "pdf-object-mode" | "pdf-object-path-mode")
                    || (kind == "tool" && command["tool"].as_str() == Some("pdf-object"))
                {
                    next.task = Pane::Edit;
                } else if kind == "auto-crop"
                    || (kind == "tool" && command["tool"].as_str() == Some("crop"))
                {
                    next.task = Pane::Scan;
                } else if kind == "tool"
                    && command["tool"]
                        .as_str()
                        .is_some_and(|tool| !matches!(tool, "select" | "pan" | "crop"))
                {
                    next.task = Pane::Annotate;
                }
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
                    next.show_document(true);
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
            "navigationOpen":layout.navigation_expanded()||navigation_overlay,
            "navigationOverlayOpen":navigation_overlay,
            "navigationPresentation":layout.navigation_presentation.key(),
            "navigationWidth":layout.navigation_width,
            "focus":intent.focus,"expandedPanel":intent.expanded_panel,
            "pageLayout":state.page_layout,"showCover":state.show_cover,
        })
    });

    let comment_inputs = review::CommentInputs {
        search: use_signal(String::new),
        filter: use_signal(|| "all".into()),
        reply: use_signal(String::new),
    };
    let provider_settings = state
        .storage
        .providers
        .iter()
        .find(|provider| provider.id == state.storage.active_provider)
        .map(|provider| {
            (
                provider.id.clone(),
                provider.client_id.clone(),
                provider.tenant.clone(),
            )
        });
    use_effect_with(provider_settings, move |provider| {
        if let Some((_, client_id, tenant)) = provider {
            file_inputs.client_id.set_if_changed(client_id.clone());
            file_inputs.tenant.set_if_changed(if tenant.is_empty() {
                "common".into()
            } else {
                tenant.clone()
            });
        }
    });
    // Selection can also change through duplication, restoration or the host API.
    // Keep editor drafts attached to the selected project, never the previous row.
    let selected_project = state
        .project_library
        .items
        .iter()
        .find(|item| Some(&item.id) == state.project_library.selected_id.as_ref())
        .map(|item| (item.id.clone(), item.title.clone()));
    use_effect_with(selected_project, move |project| {
        file_inputs.project.rename.set_if_changed(
            project
                .as_ref()
                .map(|(_, title)| title.clone())
                .unwrap_or_default(),
        );
        file_inputs.project.delete_id.set_if_changed(None);
    });
    use_effect_with(state.project_library.query.clone(), move |query| {
        file_inputs.project.search.set_if_changed(query.clone());
    });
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
                next.show_document(true);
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
    let nav_headers: Vec<Ref<NavigationViewItemHeader>> = use_hook(|| {
        ["Edit & review", "Prepare & share"]
            .into_iter()
            .map(|label| {
                let header = NavigationViewItemHeader::new();
                header.set_content(Some(Rc::new(label.to_string())));
                header
            })
            .collect()
    });
    let nav_source: ItemsSource = use_hook({
        let items = nav_items.clone();
        let headers = nav_headers.clone();
        move || {
            let mut controls: Vec<BoxedValue> = Vec::new();
            for (index, item) in items.iter().enumerate().take(NAVIGATION.len() - 1) {
                if index == 5 {
                    controls.push(Control::boxed(&headers[0]));
                } else if index == 10 {
                    controls.push(Control::boxed(&headers[1]));
                }
                controls.push(Control::boxed(item));
            }
            controls.into()
        }
    });
    let nav_footer: ItemsSource = use_hook({
        let settings = nav_items.last().expect("settings navigation").clone();
        move || vec![Control::boxed(&settings)].into()
    });
    for header in &nav_headers {
        header.set_is_visible(editor);
    }
    for (index, item) in nav_items.iter().enumerate() {
        let global = index < 5 || index == NAVIGATION.len() - 1;
        item.set_is_visible(global || editor);
        item.set_is_enabled(if state.camera_open {
            index == 4
        } else {
            (global && index != 4) || !state.pages.is_empty()
        });
    }
    let active_nav = intent.navigation_selection(destination);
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
        Pane::Tools => catalog::contents(
            &state,
            (panel_width - 2.0 * (crate::design::COMPACT_GUTTER + 1.0)).max(1.0),
            open.clone(),
        ),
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
        Pane::Layers => structure_tools::layers_panel(&state),
        Pane::Accessibility => structure_tools::accessibility_panel(&state),
        Pane::Production => document_tools::production_panel(&state),
        Pane::Protect => document_tools::protection_panel(&state),
        Pane::Compare => document_tools::compare_panel(&state),
        Pane::Find => text_tools::find_panel(&state),
        Pane::Stories => text_tools::stories_panel(&state),
        Pane::Attachments => document_tools::attachments_panel(&state),
        Pane::Convert => document_tools::conversion_panel(&state),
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
    let right_width = if pane.is_some() && layout.docked {
        panel_width
    } else {
        0.0
    };
    let panel_column = if layout.docked { 1 } else { 0 };
    let panel = border().name("inspector-pane").grid_column(panel_column)
        .grid_column_span(if layout.docked {1} else {2})
        .is_visible(pane_visible).width(panel_width)
        .max_width(if surface_size.get().0>0.0 {surface_size.get().0} else {f64::INFINITY})
        .max_height(if surface_size.get().1>0.0 {surface_size.get().1} else {f64::INFINITY})
        .height(if layout.docked {f64::NAN} else if intent.expanded_panel {layout.body_height()} else {layout.sheet_height()})
        .vertical_alignment(if layout.docked {VerticalAlignment::Stretch} else {VerticalAlignment::Bottom})
        .horizontal_alignment(if layout.docked {HorizontalAlignment::Stretch} else {HorizontalAlignment::Right})
        .padding((crate::design::COMPACT_GUTTER, if layout.short_height {8.0} else {crate::design::COMPACT_GUTTER}))
        .border_thickness(1.0).corner_radius(if temporary {12.0} else {0.0})
        .dynamic_resource(Border::background_property(),"SolidBackgroundFillColorBaseBrush")
        .dynamic_resource(Border::border_brush_property(),"CardStrokeColorDefaultBrush")
        .child(rsx! {Grid{row_definitions:"44,*",
            Grid{column_definitions:"*,44,44,44,44",
                TextBlock{text:selected_panel.title(),font_size:crate::design::SECTION_TITLE_SIZE,font_weight:FontWeight::SemiBold,
                    text_trimming:<dyn TextTrimming>::character_ellipsis(),vertical_alignment:VerticalAlignment::Center}
                Border{Grid.column:1,
                    {compact_button("pane-guide","Guide me through this tool","guide",true,false,
                        move || workflows::start_tool(crate::guidance_catalog::for_destination(selected_panel.key())))}
                }
                Border{Grid.column:2,
                    {compact_button("pane-help","Help for this tool","help",true,false,
                        move || guidance::help(crate::guidance_catalog::for_destination(selected_panel.key())))}
                }
                Border{Grid.column:3,
                    {compact_button("expand-inspector",if intent.expanded_panel{"Restore drawer size"}else{"Expand drawer"},"fit",true,intent.expanded_panel,
                        move || workspace.update(|w|w.expanded_panel=!w.expanded_panel))}
                }
                Border{Grid.column:4,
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
        .grid_column_span(2)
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
        Grid{is_visible:editor,column_definitions:format!("*,{right_width}"),
            Grid{row_definitions:format!("{},*,{},{}",if operation||intent.focus{0}else{48},if operation{0.0}else{layout.pagebar_height()},if operation{toolbars::operation_height(&state,layout)}else{0.0}),
                Border{is_visible:!operation&&!intent.focus,{toolbars::context(&state,layout,workspace)}}
                {scroll_viewer().name("document-scroll").grid_row(1)
                    .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
                    .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                    .is_scroll_inertia_enabled(true).is_scroll_chaining_enabled(false)
                    .is_enabled(!state.busy&&!navigation_overlay&&!(temporary&&pane_visible))
                    .child(El::<DocumentCanvas>::new().name("document-canvas").node_ref(canvas_ref)
                        .is_enabled(!state.busy&&!navigation_overlay&&!(temporary&&pane_visible)).into_element())
                    .into_element()}
                Border{Grid.row:2,is_visible:!operation&&layout.pagebar_height()>0.0,{toolbars::page_navigation(&state,layout,workspace)}}
                Border{Grid.row:3,is_visible:operation,{toolbars::operation(&state,layout)}}
            }
            {backdrop}
            {panel}
        }
        Border{is_visible:destination==Destination::Home,{home::view(&state,layout,workspace)}}
        Border{is_visible:destination==Destination::Files,
            {files::panel(&state,file_inputs,(width-layout.navigation_width).max(1.0),layout.phone)}}
        Border{is_visible:destination==Destination::Tools,
            {catalog::catalog(&state,(width-layout.navigation_width).max(1.0),open)}
        }
        Border{is_visible:destination==Destination::Settings,{settings::view(&state,layout)}}
        Border{is_visible:destination==Destination::Workflows,
            {if destination==Destination::Workflows {workflows::view(&state,(width-layout.navigation_width).max(1.0))}else{Element::Empty}}}
    }};
    let navigation = navigation_view()
        .name("workspace-navigation")
        .pane_title("Pdf Studio")
        .is_settings_visible(false)
        .is_back_button_visible(NavigationViewBackButtonVisible::Collapsed)
        .always_show_header(false)
        .compact_pane_length(56.0)
        .open_pane_length(224.0)
        .pane_display_mode(match layout.navigation_presentation {
            NavigationPresentation::Expanded => NavigationViewPaneDisplayMode::Left,
            NavigationPresentation::Compact => NavigationViewPaneDisplayMode::LeftCompact,
            _ => NavigationViewPaneDisplayMode::LeftMinimal,
        })
        .is_pane_visible(!intent.focus)
        .is_pane_toggle_button_visible(false)
        .is_pane_open(layout.navigation_expanded() || navigation_overlay)
        .menu_items_source(Some(nav_source))
        .footer_menu_items_source(Some(nav_footer))
        .selected_item(nav_selected)
        .on_changed(NavigationView::is_pane_open_property(), move |value| {
            let mut next = workspace.get();
            let live = AdaptiveLayout::new(
                crate::WIDTH.with(|v| v.get()),
                crate::HEIGHT.with(|v| v.get()),
                next.focus,
                true,
                false,
            );
            // The header owns the pinned/compact desktop preference. Only
            // dismissible navigation writes transient open state.
            if live.width < 1280.0 || live.phone {
                next.navigation_open = *value;
                workspace.set_if_changed(next);
            }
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
                    )
                    .with_navigation(current.navigation_compact);
                    navigate(workspace, &key, live_layout.temporary_panes());
                }
            })
            .detach();
        })
        .child(body)
        .into_element();

    let status = state.error.clone().unwrap_or_else(|| {
        if state.storage.busy {
            state.storage.status.clone()
        } else if state.busy || editor {
            state.status.clone()
        } else {
            match destination {
                Destination::Home => "Open a document, add pages, or continue your work.".into(),
                Destination::Files => state.storage.error.clone().unwrap_or_else(|| {
                    if state.storage.status.is_empty() {
                        "Choose a location to open or save a document.".into()
                    } else {
                        state.storage.status.clone()
                    }
                }),
                Destination::Tools => "Choose a task for your document.".into(),
                Destination::Workflows => {
                    "Workflows guide your work and keep completed steps ready to resume.".into()
                }
                Destination::Settings => "Appearance and workspace preferences".into(),
                Destination::Document => state.status.clone(),
            }
        }
    });

    rsx! {Border{
        with:|root|guidance::install_input(root),
        on_key_down:|event| {
            if event.key==Key::Escape && !event.handled()
                && !event.source().is_some_and(|source|source.cast::<TextBox>().is_some())
                && crate::handle_escape() {
                event.set_handled(true);
            }
        },
        dynamic_resource(Border::background_property(),"SolidBackgroundFillColorBaseBrush"),
        Grid{row_definitions:format!("{},Auto,*,Auto,{},{}",layout.header_height,layout.taskbar_height,layout.status_height),
            Border{is_visible:layout.header_height>0.0,{toolbars::header(&state,layout,workspace,destination)}}
            Border{Grid.row:1,is_visible:guidance::active()||show_workflow_companion,
                {if guidance::active(){guidance::guide_top(width,height)}else if show_workflow_companion{workflows::companion(&state,width)}else{Element::Empty}}}
            Border{Grid.row:2,{navigation}}
            Border{Grid.row:3,is_visible:guidance::active(),{guidance::guide_bottom(width)}}
            Border{Grid.row:4,is_visible:layout.taskbar_height>0.0,{toolbars::taskbar(&state,layout,workspace)}}
            Border{Grid.row:5,is_visible:layout.status_height>0.0,padding:(10.0,2.0),border_thickness:(0.0,1.0,0.0,0.0),
                dynamic_resource(Border::border_brush_property(),"CardStrokeColorDefaultBrush"),
                Grid{column_definitions:"*,Auto",
                    TextBlock{name:"workspace-status",text:status,font_size:crate::design::CAPTION_SIZE,vertical_alignment:VerticalAlignment::Center,text_trimming:<dyn TextTrimming>::character_ellipsis()}
                    TextBlock{Grid.column:1,is_visible:editor,text:format!("{} page{}",state.pages.len(),if state.pages.len()==1{""}else{"s"}),font_size:crate::design::CAPTION_SIZE,vertical_alignment:VerticalAlignment::Center,margin:(8.0,0.0,0.0,0.0)}
                }
            }
            ProgressBar{Grid.row:0,is_visible:state.busy,height:3.0,vertical_alignment:VerticalAlignment::Bottom,minimum:0.0,maximum:100.0,value:state.progress,is_indeterminate:state.progress<=0.0}
            Border{Grid.row_span:6,is_visible:guidance::overlay_visible(),{guidance::overlay(width,height)}}
        }
    }}
}
