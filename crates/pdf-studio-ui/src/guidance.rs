//! Presentation coordination over the reusable wizard/help engines. The host
//! remains the only owner of document mutations and asynchronous operations.

use crate::{guidance_catalog as catalog, state::UiSnapshot, widgets::*};
use ferroui_base::input::{InputElement, Key, KeyModifiers, KeyboardNavigationMode};
use ferroui_base::interactivity::RoutingStrategies;
use ferroui_base::layout::{HorizontalAlignment, VerticalAlignment};
use ferroui_base::threading::{Dispatcher, DispatcherPriority};
use ferroui_base::{Rect, Ref, Visual, WeakRef};
use ferroui_controls_context_help::view::{help_card, help_overlay, HelpCardProps, HelpOverlayProps};
use ferroui_controls_context_help::{HelpCatalog, HelpMode, HelpSession};
use ferroui_controls::primitives::ScrollBarVisibility;
use ferroui_controls::{Application, Border, Control, Expander, TextBox, TopLevel};
use ferroui_view::prelude::*;
use ferroui_controls_wizard::view::{
    wizard_footer, wizard_header, wizard_step_view, WizardFooterProps, WizardHeaderProps, WizardProps,
};
use ferroui_controls_wizard::{WizardActionOutcome as ActionOutcome, WizardSession, WizardStatus};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Default)]
struct State {
    guide: Option<WizardSession>,
    help: HelpSession,
    library: bool,
    library_guides: bool,
    query: String,
    context: String,
    notice: String,
    anchor: Option<Rect>,
    anchor_name: Option<String>,
}

type Route = Rc<dyn Fn(&str)>;
ferroui_base::ferro_thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
    static ROUTE: RefCell<Option<Route>> = const { RefCell::new(None) };
    static HELP_FOCUS: RefCell<Option<WeakRef<Control>>> = const { RefCell::new(None) };
    static GUIDE_FOCUS: RefCell<Option<WeakRef<Control>>> = const { RefCell::new(None) };
    static ANCHOR: RefCell<Option<(String, WeakRef<Control>)>> = const { RefCell::new(None) };
    static ANCHOR_QUEUED: Cell<bool> = const { Cell::new(false) };
    static INSPECT_RELEASE: Cell<bool> = const { Cell::new(false) };
    static INSPECT_KEY: Cell<Option<Key>> = const { Cell::new(None) };
    // The help catalog as the help card reads related titles from it.
    static HELP_CATALOG: Rc<HelpCatalog> = Rc::new(catalog::CATALOG.help.clone());
}

fn invalidate() {
    if let Some(signal) = crate::REVISION.with(Cell::get) {
        if signal.is_alive() {
            signal.update(|value| *value = value.wrapping_add(1));
        }
    }
}

fn top_level() -> Option<Ref<TopLevel>> {
    Application::current()?
        .application_lifetime()?
        .as_single_top_level_application_lifetime()?
        .top_level()
}

fn remember_focus(guide: bool) {
    let control = top_level()
        .and_then(|top| top.focus_manager().get_focused_element())
        .and_then(|input| input.cast::<Control>());
    let remember = |slot: &RefCell<Option<WeakRef<Control>>>| {
        if slot.borrow().is_none() {
            *slot.borrow_mut() = control.map(|control| control.downgrade());
        }
    };
    if guide {
        GUIDE_FOCUS.with(remember);
    } else {
        HELP_FOCUS.with(remember);
    }
}

fn restore_focus(guide: bool) {
    let weak = if guide {
        GUIDE_FOCUS.with(|slot| slot.borrow_mut().take())
    } else {
        HELP_FOCUS.with(|slot| slot.borrow_mut().take())
    };
    let control = weak
        .and_then(|weak| weak.upgrade())
        .filter(|control| control.is_effectively_visible() && control.is_effectively_enabled());
    if let Some(control) = control {
        control.focus();
    } else {
        // The ordinary header is hidden while a short-viewport guide is open.
        // Its pinned exit is always a valid keyboard return target.
        focus_later(
            if active() {
                "guide-footer/PART_CancelButton"
            } else {
                "workspace-help"
            },
            false,
        );
    }
}

/// The control named `name`; `owner/part` names a template part (the parts of the FerroUI help
/// card and guide controls have fixed names, such as `help-card/PART_CloseButton`).
fn find_control(name: &str, visible: bool) -> Option<Ref<Control>> {
    if let Some((owner, part)) = name.split_once('/') {
        let owner = find_control(owner, visible)?;
        return owner.get_visual_descendants().find_map(|visual| {
            (visual.name().as_deref() == Some(part) && (!visible || visual.is_effectively_visible()))
                .then(|| visual.cast::<Control>())
                .flatten()
        });
    }
    top_level()?.get_visual_descendants().find_map(|visual| {
        (visual.name().as_deref() == Some(name) && (!visible || visual.is_effectively_visible()))
            .then(|| visual.cast::<Control>())
            .flatten()
    })
}

pub(crate) fn focus_later(name: &str, reveal: bool) {
    // Guidance state is intentionally outside document snapshots. Schedule its
    // native render before looking up a newly opened card's focus target;
    // otherwise the callback runs against the previous retained tree and the
    // browser's native input root has no focused descendant for Escape/Tab.
    invalidate();
    let name = name.to_string();
    Dispatcher::ui_thread().post_local(
        move || {
            if let Some(control) = find_control(&name, !reveal) {
                if reveal {
                    for ancestor in control.get_visual_ancestors() {
                        if let Some(expander) = ancestor.cast::<Expander>() {
                            expander.set_is_expanded(true);
                        }
                    }
                    let weak = control.downgrade();
                    Dispatcher::ui_thread().post_local(
                        move || {
                            if let Some(control) = weak.upgrade() {
                                control.bring_into_view();
                                if control.is_effectively_visible() {
                                    control.focus();
                                }
                            }
                            queue_anchor();
                        },
                        DispatcherPriority::BACKGROUND,
                    );
                }
                if control.is_effectively_visible() {
                    control.focus();
                }
            }
            queue_anchor();
        },
        DispatcherPriority::BACKGROUND,
    );
}

fn host_enabled(enabled: bool) {
    let command_type = STATE.with(|slot| {
        slot.borrow()
            .guide
            .as_ref()
            .and_then(|guide| catalog::resolve(&guide.definition().id))
            .map(|(_, action)| action.command.clone())
    });
    let handler = crate::COMMANDS.with(|slot| slot.borrow().clone());
    if let Some(handler) = handler {
        handler(json!({"type":"guidance-state","enabled":enabled,"commandType":command_type}));
    }
}

pub fn install_route(route: impl Fn(&str) + 'static) {
    ROUTE.with(|slot| *slot.borrow_mut() = Some(Rc::new(route)));
}

pub fn set_context(key: &str) {
    let context = catalog::for_destination(key);
    STATE.with(|slot| {
        let mut state = slot.borrow_mut();
        if state.context != context {
            state.context.clear();
            state.context.push_str(context);
        }
    });
}

fn show(id: &str) {
    let route = ROUTE.with(|slot| slot.borrow().clone());
    if let Some(route) = route {
        route(id);
    }
    if let Some((feature, action)) = catalog::resolve(id) {
        let target = STATE
            .with(|slot| {
                slot.borrow()
                    .guide
                    .as_ref()
                    .filter(|guide| guide.definition().id == id)
                    .and_then(|guide| guide.current_step().target.clone())
            })
            .unwrap_or_else(|| {
                if id.contains('/') {
                    action.anchor.clone()
                } else {
                    feature.anchor.clone()
                }
            });
        if feature.id == "pages"
            && !matches!(
                target.as_str(),
                "page-options" | "pages-pane" | "pages-scroll" | "select-all"
            )
        {
            Dispatcher::ui_thread().post_local(
                move || {
                    crate::pages::reveal_actions();
                    focus_later(&target, true);
                },
                DispatcherPriority::BACKGROUND,
            );
        } else {
            focus_later(&target, true);
        }
    }
}

fn scope(feature: &catalog::Feature, action: &catalog::Action, state: &UiSnapshot) -> String {
    if feature.requires == "none" {
        return if feature.id == "document"
            && !matches!(
                action.command.as_str(),
                "new-document" | "project-new" | "import" | "open-project"
            ) {
            state.document_id.clone()
        } else {
            "workspace".into()
        };
    }
    // Page edits are attached to a page identity. Operations that intentionally
    // consume/change selection (delete/duplicate/import/select) are document
    // scoped, otherwise their own successful result would invalidate its ticket.
    let page_bound = matches!(
        feature.id.as_str(),
        "scan"
            | "ocr"
            | "pages"
            | "edit"
            | "objects"
            | "text-frame"
            | "font-import"
            | "annotate"
            | "comments"
            | "forms"
    ) && !matches!(
        action.command.as_str(),
        "delete" | "duplicate" | "import" | "add-blank"
    ) && !action.command.contains("select");
    if page_bound {
        format!(
            "{}:{}",
            state.document_id,
            state.selected_id.as_deref().unwrap_or_default()
        )
    } else {
        state.document_id.clone()
    }
}

/// Called with the already available snapshot. No additional host publication
/// or document scan is needed to maintain readiness and invalidate old tickets.
pub fn observe(state: &UiSnapshot) {
    STATE.with(|slot| {
        let mut current = slot.borrow_mut();
        let Some(guide) = current.guide.as_mut() else {
            return;
        };
        let Some((feature, action)) = catalog::resolve(&guide.definition().id) else {
            return;
        };
        let rebound = guide.rebind_scope(scope(feature, action, state));
        let idle = !state.busy && !state.storage.busy && !state.project_library.busy;
        let ready = idle
            && match feature.requires.as_str() {
                "page" => !state.pages.is_empty(),
                "pdf" => {
                    state.pdf_editing["available"].as_bool().unwrap_or(false)
                        || state.document_tools["available"].as_bool().unwrap_or(false)
                }
                _ => true,
            };
        guide.set_condition("ready", ready);
        guide.set_condition("idle", idle);
        if rebound {
            current.notice =
                "The document changed. This guide has restarted for the current document.".into();
        }
    });
}

pub fn ticket(command: &Value) -> Option<String> {
    let token = STATE.with(|slot| {
        let mut state = slot.borrow_mut();
        let guide = state.guide.as_mut()?;
        let (_, action) = catalog::resolve(&guide.definition().id)?;
        if guide.status() != WizardStatus::Active
            || guide.current_step().id != "perform"
            || !action.matches(command)
        {
            return None;
        }
        if !matches_action(&guide.definition().id, command) {
            return None;
        }
        guide
            .begin_action("perform")
            .ok()
            .map(|ticket| ticket.token().to_string())
    });
    if token.is_some() {
        invalidate();
    }
    token
}

/// Shared by legacy instructional guides and durable tool workflows. Operation
/// shape alone is insufficient when sibling buttons share one transport kind.
pub fn matches_action(id: &str, command: &Value) -> bool {
    let Some((feature, action)) = catalog::resolve(id) else {
        return false;
    };
    if !action.matches(command) {
        return false;
    }
    if action.operation.is_some()
        && feature
            .actions
            .iter()
            .filter(|candidate| {
                candidate.command == action.command && candidate.operation == action.operation
            })
            .count()
            > 1
    {
        // Some PDF operations share a transport shape (e.g. moving a tag
        // up/down). A named guide also requires the intended native button.
        let origin = top_level().and_then(|top| top.focus_manager().get_focused_element());
        if !origin.is_some_and(|control| {
            control
                .get_self_and_visual_ancestors()
                .any(|visual| visual.name().as_deref() == Some(action.anchor.as_str()))
        }) {
            return false;
        }
    }
    true
}

pub fn receipt(value: &Value) -> bool {
    let Some(token) = value["token"].as_str() else {
        return false;
    };
    let outcome = match value["status"].as_str() {
        Some("succeeded") => ActionOutcome::Succeeded,
        Some("cancelled") => ActionOutcome::Cancelled,
        Some("failed") => ActionOutcome::Failed(
            value["message"]
                .as_str()
                .unwrap_or("The action did not finish. Check the tool and try again.")
                .into(),
        ),
        _ => return false,
    };
    let accepted = STATE.with(|slot| {
        slot.borrow_mut()
            .guide
            .as_mut()
            .is_some_and(|guide| guide.resolve_action(token, outcome).is_ok())
    });
    if accepted {
        invalidate();
    }
    accepted
}

pub fn active() -> bool {
    STATE.with(|slot| slot.borrow().guide.is_some())
}
pub fn overlay_visible() -> bool {
    STATE.with(|slot| slot.borrow().library || slot.borrow().help.is_visible())
}

pub fn dismiss() -> bool {
    let handled = STATE.with(|slot| {
        let mut state = slot.borrow_mut();
        if state.library || state.help.is_visible() {
            state.library = false;
            state.help.dismiss();
            state.anchor = None;
            1
        } else if state.guide.take().is_some() {
            2
        } else {
            0
        }
    });
    if handled > 0 {
        host_enabled(active());
        invalidate();
        restore_focus(handled == 2);
    }
    handled > 0
}

/// All guidance commands are local presentation intents. They are never sent
/// to the document dispatcher and never invoke the action being explained.
pub fn command(value: &Value) -> bool {
    let kind = value["type"].as_str().unwrap_or_default();
    match kind {
        "guide-start" => {
            let Some(id) = value["id"].as_str() else {
                return true;
            };
            let Some(definition) = catalog::definition(id) else {
                return true;
            };
            let (feature, action) = catalog::resolve(id).unwrap();
            remember_focus(true);
            let snapshot = crate::snapshot();
            let Ok(guide) = WizardSession::start(definition, scope(feature, action, &snapshot))
            else {
                return true;
            };
            STATE.with(|slot| {
                let mut state = slot.borrow_mut();
                state.guide = Some(guide);
                state.help.dismiss();
                state.library = false;
                state.notice.clear();
            });
            observe(&snapshot);
            host_enabled(true);
            show(id);
        }
        "guide-next" | "guide-back" | "guide-restart" => {
            let id = STATE.with(|slot| {
                let mut state = slot.borrow_mut();
                let guide = state.guide.as_mut()?;
                match kind {
                    "guide-next" => {
                        let _ = guide.next();
                    }
                    "guide-back" => {
                        let _ = guide.back();
                    }
                    _ => guide.restart(),
                }
                Some(guide.definition().id.clone())
            });
            if let Some(id) = id {
                observe(&crate::snapshot());
                show(&id);
            }
        }
        "guide-cancel" => {
            STATE.with(|slot| slot.borrow_mut().guide = None);
            host_enabled(false);
            restore_focus(true);
        }
        "guide-show" => {
            let id = STATE.with(|slot| {
                slot.borrow()
                    .guide
                    .as_ref()
                    .map(|g| g.definition().id.clone())
            });
            if let Some(id) = id {
                show(&id);
            }
        }
        "help-open" | "help-context" | "guide-help" => {
            let id = value["id"].as_str().map(str::to_string).unwrap_or_else(|| {
                if kind == "guide-help" {
                    STATE.with(|slot| {
                        slot.borrow()
                            .guide
                            .as_ref()
                            .map(|g| g.definition().id.clone())
                            .unwrap_or_else(|| slot.borrow().context.clone())
                    })
                } else {
                    focused_topic()
                }
            });
            open_help(&id);
        }
        "help-library" | "guide-library" => {
            remember_focus(false);
            STATE.with(|slot| {
                let mut state = slot.borrow_mut();
                state.help.show_library();
                state.library = true;
                state.library_guides = kind == "guide-library";
                state.query.clear();
            });
            focus_later("guidance-search", false);
        }
        "help-inspect" => {
            remember_focus(false);
            STATE.with(|slot| {
                let mut state = slot.borrow_mut();
                state.help.inspect();
                state.library = false;
            });
            // The canvas is disabled beneath a temporary task sheet. Focus
            // the mode's own close control so Escape and Tab always have a
            // live native source, including when leaving the search library.
            focus_later("help-inspect-close", false);
        }
        "help-close" => {
            STATE.with(|slot| {
                let mut state = slot.borrow_mut();
                state.library = false;
                state.help.dismiss();
                state.anchor = None;
            });
            restore_focus(false);
        }
        "help-back" | "help-forward" => {
            STATE.with(|slot| {
                let mut state = slot.borrow_mut();
                if kind == "help-back" {
                    state.help.back(&catalog::CATALOG.help);
                } else {
                    state.help.forward(&catalog::CATALOG.help);
                }
                state.library = state.help.current_id().is_none();
            });
        }
        "help-show" => {
            let id = STATE.with(|slot| slot.borrow().help.current_id().map(str::to_string));
            if let Some(id) = id {
                show(&id);
            }
        }
        _ => return false,
    }
    invalidate();
    queue_anchor();
    true
}

fn open_help(id: &str) {
    remember_focus(false);
    STATE.with(|slot| {
        let mut state = slot.borrow_mut();
        if state.help.open(&catalog::CATALOG.help, id) {
            state.library = false;
        }
    });
    focus_later("help-card/PART_CloseButton", false);
}

fn topic_for_visual(visual: &Visual) -> String {
    let names: Vec<_> = visual
        .get_self_and_visual_ancestors()
        .filter_map(|v| v.name())
        .collect();
    if let Some(topic) = catalog::CATALOG
        .help
        .resolve_anchor_path(names.iter().map(String::as_str))
    {
        return topic.id.clone();
    }
    // Virtualized rows and dynamic editor fields inherit their semantic area.
    for name in &names {
        if let Some(destination) = name.strip_prefix("nav-") {
            return catalog::for_destination(destination).into();
        }
        for (prefix, id) in [
            ("pdf-object", "objects"),
            ("pdf-font", "font-import"),
            ("signing-ops", "signing-operations"),
            ("signing-recipient", "signing-compose"),
            ("signing-field", "signing-compose"),
            ("signing-", "signing"),
            ("cert-", "certificates"),
            ("layer-", "layers"),
            ("tag-", "accessibility"),
            ("doc-form", "forms-advanced"),
            ("pdf-field", "forms"),
            ("annotation-", "annotate"),
            ("comment-", "comments"),
            ("project-", "projects"),
            ("storage-", "files"),
            ("page-", "pages"),
            ("settings-", "settings"),
            ("workflow-", "workflows"),
        ] {
            if name.starts_with(prefix) {
                return id.into();
            }
        }
    }
    STATE.with(|slot| slot.borrow().context.clone())
}

fn focused_topic() -> String {
    top_level()
        .and_then(|top| top.focus_manager().get_focused_element())
        .map(|control| topic_for_visual(&control))
        .unwrap_or_else(|| STATE.with(|slot| slot.borrow().context.clone()))
}

pub fn install_input(root: &Border) {
    root.add_handler_with(
        InputElement::pointer_pressed_event(),
        |_, event| {
            if !STATE.with(|slot| {
                slot.borrow().help.is_visible() && slot.borrow().help.mode() == HelpMode::Inspect
            }) {
                return;
            }
            if let Some(source) = event.source().and_then(|s| s.cast::<Visual>()) {
                if source
                    .get_self_and_visual_ancestors()
                    .filter_map(|v| v.name())
                    .any(|name| name.starts_with("help-") || name.starts_with("guidance-"))
                {
                    return;
                }
                let id = topic_for_visual(&source);
                event.set_handled(true);
                event.prevent_gesture_recognition();
                INSPECT_RELEASE.with(|slot| slot.set(true));
                open_help(&id);
                invalidate();
                queue_anchor();
            }
        },
        RoutingStrategies::TUNNEL,
        true,
    );
    root.add_handler_with(
        InputElement::pointer_released_event(),
        |_, event| {
            if INSPECT_RELEASE.with(|slot| slot.replace(false)) {
                event.set_handled(true);
            }
        },
        RoutingStrategies::TUNNEL,
        true,
    );
    root.add_handler_with(
        InputElement::key_down_event(),
        |_, event| {
            if event.key == Key::F1 {
                let kind = if event.key_modifiers.contains(KeyModifiers::SHIFT) {
                    "help-inspect"
                } else {
                    "help-context"
                };
                command(&json!({"type":kind}));
                event.set_handled(true);
            } else if event.key == Key::Escape && dismiss_overlay() {
                event.set_handled(true);
            } else if event.key_modifiers.contains(KeyModifiers::ALT)
                && matches!(event.key, Key::Left | Key::Right)
                && STATE.with(|slot| slot.borrow().help.is_visible())
            {
                invoke(if event.key == Key::Left {
                    "help-back"
                } else {
                    "help-forward"
                });
                event.set_handled(true);
            } else if matches!(event.key, Key::Enter | Key::Space)
                && STATE.with(|slot| {
                    slot.borrow().help.is_visible()
                        && slot.borrow().help.mode() == HelpMode::Inspect
                })
            {
                if event
                    .source()
                    .and_then(|source| source.cast::<Visual>())
                    .is_some_and(|source| {
                        source
                            .get_self_and_visual_ancestors()
                            .filter_map(|v| v.name())
                            .any(|name| name.starts_with("help-") || name.starts_with("guidance-"))
                    })
                {
                    return;
                }
                INSPECT_KEY.with(|slot| slot.set(Some(event.key)));
                open_help(&focused_topic());
                invalidate();
                queue_anchor();
                event.set_handled(true);
            }
        },
        RoutingStrategies::TUNNEL,
        false,
    );
    root.add_handler_with(
        InputElement::key_up_event(),
        |_, event| {
            if INSPECT_KEY.with(|slot| slot.get() == Some(event.key)) {
                INSPECT_KEY.with(|slot| slot.set(None));
                event.set_handled(true);
            }
        },
        RoutingStrategies::TUNNEL,
        true,
    );
    root.layout_updated(queue_anchor).detach();
}

fn dismiss_overlay() -> bool {
    if STATE.with(|slot| slot.borrow().library || slot.borrow().help.is_visible()) {
        dismiss()
    } else {
        false
    }
}

fn queue_anchor() {
    if !STATE.with(|slot| slot.borrow().help.is_visible() && !slot.borrow().library)
        || ANCHOR_QUEUED.with(|slot| slot.replace(true))
    {
        return;
    }
    Dispatcher::ui_thread().post_local(
        || {
            ANCHOR_QUEUED.with(|slot| slot.set(false));
            let target = STATE.with(|slot| {
                let state = slot.borrow();
                let id = state.help.current_id()?;
                let (feature, action) = catalog::resolve(id)?;
                Some(if id.contains('/') {
                    action.anchor.clone()
                } else {
                    feature.anchor.clone()
                })
            });
            let rect = target.as_deref().and_then(anchor_rect);
            let changed = STATE.with(|slot| {
                let mut state = slot.borrow_mut();
                let changed = state.anchor != rect || state.anchor_name != target;
                state.anchor = rect;
                state.anchor_name = target;
                changed
            });
            if changed {
                invalidate();
            }
        },
        DispatcherPriority::BACKGROUND,
    );
}

fn anchor_rect(name: &str) -> Option<Rect> {
    let cached = ANCHOR
        .with(|slot| {
            slot.borrow()
                .as_ref()
                .filter(|(id, _)| id == name)
                .and_then(|(_, weak)| weak.upgrade())
        })
        .filter(|control| control.is_attached_to_visual_tree() && control.is_effectively_visible());
    let control = cached.or_else(|| find_control(name, true))?;
    if !control.is_effectively_visible() {
        ANCHOR.with(|slot| slot.borrow_mut().take());
        return None;
    }
    ANCHOR.with(|slot| *slot.borrow_mut() = Some((name.into(), control.downgrade())));
    let top = top_level()?;
    let bounds = control.bounds();
    let mut rect = Rect::new(0.0, 0.0, bounds.width, bounds.height)
        .transform_to_aabb(control.transform_to_visual(&top)?);
    for ancestor in control.get_visual_ancestors() {
        if ancestor.clip_to_bounds() {
            if let Some(transform) = ancestor.transform_to_visual(&top) {
                let bounds = ancestor.bounds();
                rect = rect.intersect(
                    Rect::new(0.0, 0.0, bounds.width, bounds.height).transform_to_aabb(transform),
                );
            }
        }
    }
    rect = rect.intersect(Rect::new(
        0.0,
        0.0,
        crate::WIDTH.with(Cell::get),
        crate::HEIGHT.with(Cell::get),
    ));
    (rect.width > 0.0 && rect.height > 0.0).then_some(rect)
}

fn invoke(kind: &'static str) {
    command(&json!({"type":kind}));
}
pub fn start(id: &str) {
    // Visible Guide me actions start the executable workflow. The legacy
    // guide-start presentation command stays available to embedding hosts.
    command(&json!({"type":"help-close"}));
    command(&json!({"type":"guide-cancel"}));
    crate::workflows::start_tool(id);
}
pub fn help(id: &str) {
    command(&json!({"type":"help-open","id":id}));
}

pub fn guide_height(height: f64) -> f64 {
    if !active() {
        0.0
    } else if height < 500.0 {
        80.0
    } else {
        142.0
    }
}

pub fn guide_top(width: f64, height: f64) -> Element {
    let guide = STATE.with(|slot| slot.borrow().guide.clone());
    let Some(guide) = guide else {
        return Element::Empty;
    };
    let compact = width < 600.0 || height < 500.0;
    let notice = STATE.with(|slot| slot.borrow().notice.clone());
    let short = height < 500.0;
    let instructions = scroll_viewer()
        .name("guide-instructions-scroll")
        .key(format!(
            "{}:{}:{}",
            guide.definition().id,
            guide.scope(),
            guide.current_index()
        ))
        .height(guide_height(height))
        .horizontal_scroll_bar_visibility(ScrollBarVisibility::Disabled)
        .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
        .child(stack_panel().children([
            if short {
                Element::Empty
            } else {
                wizard_header()
                    .name("guide-header")
                    .session(Some(guide.clone()))
                    .is_compact(compact)
                    .header_help_button_visible(true)
                    .on_help_requested(|_| invoke("guide-help"))
                    .into_element()
            },
            if notice.is_empty() {
                Element::Empty
            } else {
                caption(notice)
            },
            wizard_step_view()
                .name("guide-step")
                .session(Some(guide.clone()))
                .is_compact(compact)
                .into_element(),
            panel_button(
                "guide-show",
                "Show current tool",
                "guide",
                true,
                false,
                || invoke("guide-show"),
            ),
        ]))
        .into_element();
    if short {
        // Show the actual instruction immediately rather than filling the
        // short scroller with a second title. Help and step position remain
        // pinned while the complete instruction and status can still scroll.
        grid()
            .column_definitions("*,56")
            .child(instructions)
            .child(
                stack_panel()
                    .grid_column(1)
                    .margin((0.0, 8.0, 12.0, 0.0))
                    .spacing(4.0)
                    .child(compact_button(
                        "guide-help",
                        "Help for this step",
                        "help",
                        true,
                        false,
                        || invoke("guide-help"),
                    ))
                    .child(
                        text_block()
                            .text(format!(
                                "{} / {}",
                                guide.current_index() + 1,
                                guide.total_steps()
                            ))
                            .font_size(12.0)
                            .horizontal_alignment(HorizontalAlignment::Center)
                            .automation_properties_name(Some(format!(
                                "Step {} of {}",
                                guide.current_index() + 1,
                                guide.total_steps()
                            ))),
                    ),
            )
            .into_element()
    } else {
        instructions
    }
}

pub fn guide_bottom(width: f64) -> Element {
    let guide = STATE.with(|slot| slot.borrow().guide.clone());
    let Some(guide) = guide else {
        return Element::Empty;
    };
    wizard_footer()
        .name("guide-footer")
        .session(Some(guide))
        .is_compact(width < 600.0)
        .footer_cancel_button_visible(true)
        .on_back_requested(|_| invoke("guide-back"))
        .on_next_requested(|_| invoke("guide-next"))
        .on_close_requested(|_| invoke("guide-cancel"))
        .into_element()
}

pub fn overlay(width: f64, height: f64) -> Element {
    let (library, guides, query, help, anchor) = STATE.with(|slot| {
        let state = slot.borrow();
        (
            state.library,
            state.library_guides,
            state.query.clone(),
            state.help.clone(),
            state.anchor,
        )
    });
    if library {
        return library_view(width, height, guides, &query);
    }
    if !help.is_visible() {
        return Element::Empty;
    }
    if help.mode() == HelpMode::Inspect {
        return border().name("help-inspect-bar").max_width((width - 24.0).max(1.0))
            .horizontal_alignment(HorizontalAlignment::Center).vertical_alignment(VerticalAlignment::Top)
            .margin((12.0, 8.0)).padding(12.0).corner_radius(8.0).border_thickness(1.0)
            .dynamic_resource(Border::background_property(), "SolidBackgroundFillColorBaseBrush")
            .dynamic_resource(Border::border_brush_property(), "AccentFillColorDefaultBrush")
            .child(grid().column_definitions("*,44").column_spacing(8.0)
                .child(caption("Choose a control to explain it. You can also focus a control and press F1. Escape exits help."))
                .child(border().grid_column(1).child(compact_button("help-inspect-close", "Close help mode", "close", true, false, || invoke("help-close")))))
            .into_element();
    }
    let Some(topic) = help
        .current_id()
        .and_then(|id| catalog::CATALOG.help.get(id))
        .cloned()
    else {
        return Element::Empty;
    };
    let id = topic.id.clone();
    let start_guide = catalog::resolve(&id).is_some();
    let card = help_card()
        .name("help-card")
        .topic(Some(topic))
        .catalog(Some(HELP_CATALOG.with(Rc::clone)))
        .can_go_back(help.can_go_back())
        .can_go_forward(help.can_go_forward())
        .is_show_target_button_visible(true)
        .is_start_guide_button_visible(start_guide)
        .on_close_requested(|_| invoke("help-close"))
        .on_back_requested(|_| invoke("help-back"))
        .on_forward_requested(|_| invoke("help-forward"))
        .on_show_target_requested(|_| invoke("help-show"))
        .on_start_guide_requested(move |_| start(&id))
        .on_related_topic_requested(|args| self::help(args.topic_id()));
    help_overlay()
        .name("help-overlay")
        .width(width.max(0.0))
        .height(height.max(0.0))
        .target_bounds(anchor)
        .card_width(400.0)
        .card_height((height - 24.0).min(580.0).max(1.0))
        .card(card)
        .into_element()
}

fn library_view(width: f64, height: f64, guides: bool, query: &str) -> Element {
    let mut rows = Vec::new();
    if query.trim().is_empty() {
        for category in [
            "Start",
            "Edit & review",
            "Prepare pages",
            "Document structure",
            "Share & sign",
            "Workspace",
        ] {
            rows.push(heading(category));
            for feature in catalog::CATALOG
                .features
                .iter()
                .filter(|feature| feature.category == category)
            {
                let id = feature.id.clone();
                rows.push(panel_button(
                    format!("guidance-task-{}", feature.id),
                    &feature.title,
                    if guides { "guide" } else { "help" },
                    true,
                    false,
                    move || self::help(&id),
                ));
                rows.push(caption(&feature.summary));
            }
        }
    } else {
        for hit in catalog::CATALOG.help.search(query, 64) {
            let id = hit.topic.id.clone();
            rows.push(panel_button(
                format!("guidance-result-{}", id.replace('/', "-")),
                &hit.topic.title,
                if guides { "guide" } else { "help" },
                true,
                false,
                move || self::help(&id),
            ));
            rows.push(caption(&hit.topic.summary));
        }
        if rows.is_empty() {
            rows.push(caption(
                "No matching tasks. Try a tool name such as forms, scan, layers or export.",
            ));
        }
    }
    let card_width = (width - 24.0).clamp(1.0, 760.0);
    let card_height = (height - 24.0).max(1.0);
    grid()
        .name("guidance-library-overlay")
        .child(
            border()
                .dynamic_resource(Border::background_property(), "SmokeFillColorDefaultBrush")
                .on_pointer_pressed(|event| {
                    invoke("help-close");
                    event.set_handled(true);
                }),
        )
        .child(
            border()
                .name("guidance-library")
                .width(card_width)
                .height(card_height)
                .padding(16.0)
                .corner_radius(10.0)
                .horizontal_alignment(HorizontalAlignment::Center)
                .vertical_alignment(VerticalAlignment::Center)
                .keyboard_navigation_tab_navigation(KeyboardNavigationMode::Cycle)
                .dynamic_resource(
                    Border::background_property(),
                    "SolidBackgroundFillColorBaseBrush",
                )
                .child(
                    grid()
                        .row_definitions("Auto,Auto,*")
                        .row_spacing(12.0)
                        .child(
                            grid()
                                .column_definitions("*,44,44")
                                .column_spacing(8.0)
                                .child(heading(if guides {
                                    "Guided tasks"
                                } else {
                                    "Help & guides"
                                }))
                                .child(border().grid_column(1).child(compact_button(
                                    "help-inspect",
                                    "Explain a control",
                                    "info",
                                    true,
                                    false,
                                    || invoke("help-inspect"),
                                )))
                                .child(border().grid_column(2).child(compact_button(
                                    "help-close",
                                    "Close help",
                                    "close",
                                    true,
                                    false,
                                    || invoke("help-close"),
                                ))),
                        )
                        .child(
                            text_box()
                                .name("guidance-search")
                                .grid_row(1)
                                .min_width(0.0)
                                .min_height(44.0)
                                .automation_properties_name(Some(
                                    "Search help and guided tasks".into(),
                                ))
                                .placeholder_text("Search tasks, actions and help")
                                .text(query.to_string())
                                .on_changed(TextBox::text_property(), |value| {
                                    let changed = STATE.with(|slot| {
                                        let mut state = slot.borrow_mut();
                                        let value = value.clone().unwrap_or_default();
                                        if state.query == value {
                                            false
                                        } else {
                                            state.query = value;
                                            true
                                        }
                                    });
                                    if changed {
                                        invalidate();
                                    }
                                }),
                        )
                        .child(
                            scroll_viewer()
                                .name("guidance-library-scroll")
                                .key(query.to_string())
                                .grid_row(2)
                                .horizontal_scroll_bar_visibility(ScrollBarVisibility::Disabled)
                                .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                                .child(stack_panel().spacing(8.0).children(rows)),
                        ),
                ),
        )
        .into_element()
}

pub fn diagnostics() -> Value {
    STATE.with(|slot| {
        let state = slot.borrow();
        let guide = state.guide.as_ref().map(|guide| json!({
            "id":guide.definition().id,"index":guide.current_index(),"total":guide.total_steps(),
            "status":match guide.status() { WizardStatus::Active=>"active", WizardStatus::Completed=>"completed", WizardStatus::Cancelled=>"cancelled" },
            "canAdvance":guide.can_advance(),"pending":guide.pending_action().is_some(),"scope":guide.scope(),
            "step":{"id":guide.current_step().id,"title":guide.current_step().title,"target":guide.current_step().target},
            "error":guide.last_error(),"notice":state.notice,
        }));
        let catalog: Vec<_> = catalog::CATALOG.features.iter().map(|feature| json!({
            "id":feature.id,"title":feature.title,"category":feature.category,
            "destination":feature.destination,"requires":feature.requires,
            "actions":feature.actions.iter().map(|action| json!({"id":format!("{}/{}",feature.id,action.id),"title":action.title,"command":action.command,"anchor":action.anchor})).collect::<Vec<_>>(),
        })).collect();
        json!({"catalog":catalog,"guide":guide,
            "help":{"visible":state.help.is_visible(),"mode":if state.help.mode()==HelpMode::Inspect{"inspect"}else{"browse"},"topic":state.help.current_id(),"anchor":state.anchor},
            "library":{"visible":state.library,"mode":if state.library_guides{"guide"}else{"help"},"query":state.query}})
    })
}
