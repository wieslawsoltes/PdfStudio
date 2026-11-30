//! Composable native wizard chrome. These builders accept an immutable session
//! snapshot and host callbacks; they never own editor inputs or execute work.
//! Use the pieces in stable shell rows, or use [`wizard_frame`] with real host
//! content. Rebuild when the host's reactive session changes.

use crate::{StepReadiness, WizardSession, WizardStatus};
use ferroui_base::layout::{HorizontalAlignment, VerticalAlignment};
use ferroui_base::media::{FontWeight, Geometry, TextTrimming, TextWrapping};
use ferroui_base::{BoxedValue, Ref};
use ferroui_controls::automation::AutomationLiveSetting;
use ferroui_controls::primitives::ScrollBarVisibility;
use ferroui_controls::{Border, TextBlock};
use ferroui_view::prelude::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// Navigation is delegated to the host so application state, focus restoration,
/// and closing the guide happen in the same update as the session transition.
#[derive(Clone)]
pub struct WizardActions {
    pub back: Rc<dyn Fn()>,
    pub next: Rc<dyn Fn()>,
    pub cancel: Rc<dyn Fn()>,
    pub help: Option<Rc<dyn Fn()>>,
}

impl WizardActions {
    pub fn new(
        back: impl Fn() + 'static,
        next: impl Fn() + 'static,
        cancel: impl Fn() + 'static,
    ) -> Self {
        Self {
            back: Rc::new(back),
            next: Rc::new(next),
            cancel: Rc::new(cancel),
            help: None,
        }
    }

    pub fn with_help(mut self, help: impl Fn() + 'static) -> Self {
        self.help = Some(Rc::new(help));
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WizardUiOptions {
    /// Stable and unique in the host visual tree; also prefixes automation IDs.
    pub name_prefix: String,
    /// Short labels and smaller insets, retaining 44px native action targets.
    pub compact: bool,
    pub show_cancel: bool,
}

impl Default for WizardUiOptions {
    fn default() -> Self {
        Self {
            name_prefix: "wizard".to_owned(),
            compact: false,
            show_cancel: true,
        }
    }
}

impl WizardUiOptions {
    fn name(&self, suffix: &str) -> String {
        format!("{}-{suffix}", self.name_prefix)
    }

    fn inset(&self) -> f64 {
        if self.compact {
            12.0
        } else {
            16.0
        }
    }
}

/// A compact header suitable for a fixed shell row. Instructions and error
/// details belong in [`wizard_step`] inside the host's scrollable body.
pub fn wizard_header(
    session: &WizardSession,
    actions: &WizardActions,
    options: &WizardUiOptions,
) -> Element {
    let progress = match session.status() {
        WizardStatus::Active => format!(
            "Step {} of {}",
            session.current_index() + 1,
            session.total_steps()
        ),
        WizardStatus::Completed => "Guide complete".to_owned(),
        WizardStatus::Cancelled => "Guide closed".to_owned(),
    };
    let help = actions.help.as_ref().map_or(Element::Empty, |callback| {
        border()
            .grid_column(1)
            .vertical_alignment(VerticalAlignment::Center)
            .child(action_button(
                options.name("help"),
                "",
                "Help for this step",
                HELP,
                true,
                false,
                callback.clone(),
            ))
            .into_element()
    });
    border()
        .name(options.name("header"))
        .min_width(0.0)
        .padding((options.inset(), 8.0))
        .border_thickness((0.0, 0.0, 0.0, 1.0))
        .dynamic_resource(
            Border::background_property(),
            "CardBackgroundFillColorDefaultBrush",
        )
        .dynamic_resource(
            Border::border_brush_property(),
            "CardStrokeColorDefaultBrush",
        )
        .child(
            grid()
                .column_definitions("*,Auto")
                .column_spacing(8.0)
                .min_width(0.0)
                .children([
                    stack_panel()
                        .min_width(0.0)
                        .spacing(4.0)
                        .children([
                            text_block()
                                .text(session.definition().title.clone())
                                .tool_tip_tip(Some(
                                    Rc::new(session.definition().title.clone()) as BoxedValue
                                ))
                                .font_size(if options.compact { 14.0 } else { 16.0 })
                                .font_weight(FontWeight::SemiBold)
                                .min_width(0.0)
                                .max_lines(if options.compact { 1 } else { 2 })
                                .text_trimming(<dyn TextTrimming>::character_ellipsis())
                                .text_wrapping(TextWrapping::Wrap)
                                .into_element(),
                            caption(progress.clone())
                                .name(options.name("progress-label"))
                                .automation_properties_live_setting(AutomationLiveSetting::Polite)
                                .into_element(),
                            progress_bar()
                                .name(options.name("progress"))
                                .automation_properties_name(Some(progress))
                                .minimum(0.0)
                                .maximum(session.total_steps() as f64)
                                .value(session.completed_count() as f64)
                                .is_indeterminate(session.pending_action().is_some())
                                .show_progress_text(false)
                                .height(3.0)
                                .min_width(0.0)
                                .horizontal_alignment(HorizontalAlignment::Stretch)
                                .into_element(),
                        ])
                        .into_element(),
                    help,
                ]),
        )
        .into_element()
}

/// The current step's readable instructions and completion state. Put this in
/// a bounded scroll area above the host's existing feature controls.
pub fn wizard_step(session: &WizardSession, options: &WizardUiOptions) -> Element {
    let status = match session.status() {
        WizardStatus::Completed => {
            "You have completed this guide. Review your result or close the guide.".to_owned()
        }
        WizardStatus::Cancelled => "The guide is closed.".to_owned(),
        WizardStatus::Active => match session.readiness() {
            StepReadiness::Ready if session.has_action_proof(&session.current_step().id) => {
                "Action completed. Continue when you are ready.".to_owned()
            }
            StepReadiness::Ready => String::new(),
            _ => session.blocking_reasons().join("\n"),
        },
    };
    let mut children = vec![
        text_block()
            .name(options.name("step-title"))
            .text(session.current_step().title.clone())
            .font_size(if options.compact { 14.0 } else { 16.0 })
            .font_weight(FontWeight::SemiBold)
            .min_width(0.0)
            .text_wrapping(TextWrapping::Wrap)
            .into_element(),
        text_block()
            .text(session.current_step().instruction.clone())
            .font_size(13.0)
            .min_width(0.0)
            .text_wrapping(TextWrapping::Wrap)
            .into_element(),
    ];
    if let Some(error) = session.last_error() {
        children.push(
            text_block()
                .name(options.name("error"))
                .text(error.to_owned())
                .font_size(13.0)
                .min_width(0.0)
                .text_wrapping(TextWrapping::Wrap)
                .automation_properties_name(Some(format!("Action needs attention: {error}")))
                .automation_properties_live_setting(AutomationLiveSetting::Polite)
                .dynamic_resource(
                    TextBlock::foreground_property(),
                    "SystemFillColorCriticalBrush",
                )
                .into_element(),
        );
    }
    if !status.is_empty() {
        children.push(
            caption(status)
                .name(options.name("status"))
                .automation_properties_live_setting(AutomationLiveSetting::Polite)
                .into_element(),
        );
    }
    border()
        .name(options.name("step"))
        .min_width(0.0)
        .padding(options.inset())
        .child(stack_panel().min_width(0.0).spacing(8.0).children(children))
        .into_element()
}

/// Fixed navigation row. Native buttons retain theme-owned keyboard, focus,
/// hover, and disabled states. No global Enter handler steals form submission.
pub fn wizard_footer(
    session: &WizardSession,
    actions: &WizardActions,
    options: &WizardUiOptions,
) -> Element {
    let finished = session.status() != WizardStatus::Active;
    let final_step = session.current_index() + 1 == session.total_steps();
    let next_label = if finished {
        "Done"
    } else if final_step && options.compact {
        "Finish"
    } else if final_step {
        "Finish guide"
    } else {
        "Next"
    };
    let next_help = if finished {
        "Close the guide".to_owned()
    } else if session.can_advance() {
        if final_step {
            "Finish the guide"
        } else {
            "Go to the next step"
        }
        .to_owned()
    } else {
        session.blocking_reasons().join(" ")
    };
    let mut children = vec![
        action_button(
            options.name("back"),
            "Back",
            "Review the previous step",
            BACK,
            session.can_go_back(),
            false,
            actions.back.clone(),
        ),
        border()
            .grid_column(1)
            .min_width(0.0)
            .child(action_button(
                options.name("next"),
                next_label,
                &next_help,
                if finished || final_step { ACCEPT } else { NEXT },
                finished || session.can_advance(),
                true,
                if finished {
                    actions.cancel.clone()
                } else {
                    actions.next.clone()
                },
            ))
            .into_element(),
    ];
    if options.show_cancel {
        children.push(
            border()
                .grid_column(2)
                .min_width(0.0)
                .child(action_button(
                    options.name("close"),
                    if options.compact {
                        "Exit"
                    } else {
                        "Exit guide"
                    },
                    "Close the guide and return to your work",
                    CLOSE,
                    true,
                    false,
                    actions.cancel.clone(),
                ))
                .into_element(),
        );
    }
    border()
        .name(options.name("footer"))
        .min_width(0.0)
        .padding((options.inset(), 8.0))
        .border_thickness((0.0, 1.0, 0.0, 0.0))
        .dynamic_resource(
            Border::background_property(),
            "CardBackgroundFillColorDefaultBrush",
        )
        .dynamic_resource(
            Border::border_brush_property(),
            "CardStrokeColorDefaultBrush",
        )
        .child(
            grid()
                .column_definitions(if options.show_cancel { "*,*,*" } else { "*,*" })
                .column_spacing(8.0)
                .min_width(0.0)
                .children(children),
        )
        .into_element()
}

/// Complete composition with fixed navigation and a scrollable body. The
/// supplied content is the host's real editor controls, not mirrored form state.
/// Parent layout must provide a finite height (for example a Grid star row).
/// For a live canvas whose parent must remain stable, compose the three public
/// pieces directly in the existing shell instead.
pub fn wizard_frame(
    session: &WizardSession,
    content: Element,
    actions: &WizardActions,
    options: &WizardUiOptions,
) -> Element {
    grid()
        .name(options.name("frame"))
        .row_definitions("Auto,*,Auto")
        .min_width(0.0)
        .min_height(0.0)
        .children([
            wizard_header(session, actions, options),
            scroll_viewer()
                .name(options.name("content-scroll"))
                .grid_row(1)
                .min_width(0.0)
                .min_height(0.0)
                .horizontal_scroll_bar_visibility(ScrollBarVisibility::Disabled)
                .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                .child(
                    stack_panel().min_width(0.0).spacing(8.0).children([
                        wizard_step(session, options),
                        border()
                            .min_width(0.0)
                            .padding((options.inset(), 0.0, options.inset(), options.inset()))
                            .child(content)
                            .into_element(),
                    ]),
                )
                .into_element(),
            border()
                .grid_row(2)
                .min_width(0.0)
                .child(wizard_footer(session, actions, options))
                .into_element(),
        ])
        .into_element()
}

fn caption(text: String) -> El<TextBlock> {
    text_block()
        .text(text)
        .font_size(12.0)
        .min_width(0.0)
        .text_wrapping(TextWrapping::Wrap)
        .dynamic_resource(
            TextBlock::foreground_property(),
            "TextFillColorSecondaryBrush",
        )
}

fn action_button(
    name: String,
    label: &str,
    help: &str,
    path: &'static str,
    enabled: bool,
    accent: bool,
    callback: Rc<dyn Fn()>,
) -> Element {
    let content = if label.is_empty() {
        icon(path)
    } else {
        grid()
            .column_definitions("16,*")
            .column_spacing(6.0)
            .min_width(0.0)
            .vertical_alignment(VerticalAlignment::Center)
            .children([
                icon(path),
                text_block()
                    .grid_column(1)
                    .text(label.to_owned())
                    .font_size(13.0)
                    .min_width(0.0)
                    .text_wrapping(TextWrapping::Wrap)
                    .vertical_alignment(VerticalAlignment::Center)
                    .into_element(),
            ])
            .into_element()
    };
    button()
        .name(name)
        .class(if accent { "accent" } else { "" })
        .automation_properties_name(Some(if label.is_empty() { help } else { label }.to_owned()))
        .automation_properties_help_text(Some(help.to_owned()))
        .tool_tip_tip(Some(Rc::new(help.to_owned()) as BoxedValue))
        .min_height(44.0)
        .min_width(44.0)
        .padding((8.0, 6.0))
        .is_enabled(enabled)
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .horizontal_content_alignment(HorizontalAlignment::Center)
        .on_click(move |_| callback())
        .child(content)
        .into_element()
}

const BACK: &str = "M14.5,3L16,4.5L8.5,12L16,19.5L14.5,21L5.5,12Z";
const NEXT: &str = "M9.5,3L8,4.5L15.5,12L8,19.5L9.5,21L18.5,12Z";
const CLOSE: &str =
    "F1 M5,3.5L12,10.5L19,3.5L20.5,5L13.5,12L20.5,19L19,20.5L12,13.5L5,20.5L3.5,19L10.5,12L3.5,5Z";
const ACCEPT: &str = "F1 M3,12L8,17L20,5L21.5,6.5L8,20L1.5,13.5Z";
const HELP: &str = "F0 M12,1A11,11 0 1 1 12,23A11,11 0 1 1 12,1Z M12,3A9,9 0 1 0 12,21A9,9 0 1 0 12,3Z M8,8A4,4 0 0 1 16,8C16,10 14,11 13,12V14H11V11C12,10 14,9 14,8A2,2 0 0 0 10,8Z M11,16H13V18H11Z";

ferroui_base::ferro_thread_local! {
    static ICON_GEOMETRIES: RefCell<BTreeMap<&'static str, Ref<Geometry>>> = RefCell::new(BTreeMap::new());
}

fn icon(path: &'static str) -> Element {
    let geometry = ICON_GEOMETRIES.with(|cache| {
        cache
            .borrow_mut()
            .entry(path)
            .or_insert_with(|| Geometry::parse(path).expect("valid built-in wizard icon"))
            .clone()
    });
    path_icon()
        .data(Some(geometry))
        .width(16.0)
        .height(16.0)
        .is_hit_test_visible(false)
        .vertical_alignment(VerticalAlignment::Center)
        .into_element()
}
