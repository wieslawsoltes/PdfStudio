use ferroui_base::input::InputElement;
use ferroui_base::media::FontManagerOptions;
use ferroui_base::{ferro_class, ferro_impl_classes, instantiate, FerroObjectImpl, Point, Ref};
use ferroui_browser::{
    BrowserAccessibility, BrowserAppBuilder, BrowserPlatformOptions, BrowserRenderingMode,
};
use ferroui_controls::automation::{peers::ControlAutomationPeer, AutomationProperties};
use ferroui_controls::{
    AppBuilder, Application, ApplicationImpl, ApplicationImplExt, Button, Control, NewApplication,
    PathIcon, TextBlock, TextBox, TopLevel,
};
use ferroui_fonts_inter::AppBuilderExtension;
use ferroui_themes_winui::{DensityStyle, WinUITheme};
use std::rc::Rc;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = ["globalThis", "pdfStudioHost"], js_name = dispatch)]
    fn host_dispatch(command: &str);
}

#[repr(C)]
pub struct StudioApplication {
    base: Application,
}
ferro_class!(StudioApplication: Application);
ferro_impl_classes!(StudioApplication: FerroObjectImpl);

impl NewApplication for StudioApplication {
    fn new_application() -> Ref<Self> {
        instantiate(Self {
            base: Application::construct(),
        })
    }
}

impl ApplicationImpl for StudioApplication {
    fn initialize(this: &Self) {
        Self::parent_initialize(this);
        this.set_name(Some("Pdf Studio".into()));
        this.set_requested_theme_variant(Some(
            pdf_studio_ui::appearance::snapshot().theme_variant(),
        ));
        let theme = WinUITheme::with_parts(
            None,
            crate::compiled_markup::THEME_PARTS_FERROUI_THEMES_WINUI_WINUITHEME,
        );
        theme.set_density_style(DensityStyle::Normal);
        this.styles().add(theme.as_style());
        // The WinUI styles of the guidance controls, built from their compiled documents alone.
        this.styles().add(ferroui_controls_context_help::ContextHelpWinUITheme::new().as_style());
        this.styles().add(ferroui_controls_wizard::WizardWinUITheme::new().as_style());
    }

    fn on_framework_initialization_completed(this: &Self) {
        let lifetime = this.application_lifetime();
        if let Some(view) = lifetime
            .as_ref()
            .and_then(|life| life.as_single_view_application_lifetime())
        {
            view.set_main_view(Some(pdf_studio_ui::create_view()));
        }
        Self::parent_on_framework_initialization_completed(this);
    }
}

/// May run before runMain: the initial application frame uses the stored state.
#[wasm_bindgen(js_name = studioSetAppearance)]
pub fn studio_set_appearance(preference: &str, system_dark: bool) -> Result<(), JsValue> {
    let state =
        pdf_studio_ui::appearance::set(preference, system_dark).map_err(JsValue::from_str)?;
    if let Some(application) = Application::current() {
        let requested = Some(state.theme_variant());
        if application.requested_theme_variant() != requested {
            application.set_requested_theme_variant(requested);
        }
    }
    Ok(())
}

#[wasm_bindgen(js_name = studioAppearance)]
pub fn studio_appearance() -> String {
    serde_json::to_string(&pdf_studio_ui::appearance::snapshot()).unwrap_or_else(|_| "{}".into())
}

#[wasm_bindgen(js_name = runMain)]
pub fn run_main(query: &str) {
    install_accessibility_state_notifications();
    pdf_studio_ui::install_command_handler(|value| host_dispatch(&value.to_string()));
    let options = BrowserPlatformOptions {
        rendering_mode: if query.contains("RenderingMode=Software2D") {
            vec![BrowserRenderingMode::Software2D]
        } else {
            vec![
                BrowserRenderingMode::WebGL2,
                BrowserRenderingMode::Software2D,
            ]
        },
        ..Default::default()
    };
    AppBuilder::configure::<StudioApplication>()
        .with_inter_font()
        .with(Rc::new(FontManagerOptions {
            default_family_name: Some("fonts:Inter#Inter".into()),
            ..Default::default()
        }))
        .start_browser_app("out", Some(options));
    if let Some(tree) = top_level().as_ref().and_then(BrowserAccessibility::of) {
        tree.set_enabled(true);
    }
}

/// The pinned FerroUI peer does not notify clients when effective enabled state changes.
/// Publish a meaningful ItemStatus through its public notification path instead. This
/// dirties only the changed, already-created peer, so the browser updates aria-disabled
/// in its ordinary batched diff without recreating DOM nodes or moving screen-reader focus.
fn install_accessibility_state_notifications() {
    InputElement::is_effectively_enabled_property()
        .changed()
        .add_class_handler::<Control>(|control, _| {
            if ControlAutomationPeer::from_element(control).is_some() {
                AutomationProperties::set_item_status(
                    control,
                    Some(if control.is_effectively_enabled() {
                        "Available"
                    } else {
                        "Unavailable"
                    }),
                );
            }
        })
        .detach();
}

#[wasm_bindgen(js_name = studioSetState)]
pub fn set_state(json: &str) -> Result<(), JsValue> {
    let snapshot = serde_json::from_str(json).map_err(|e| JsValue::from_str(&e.to_string()))?;
    pdf_studio_ui::set_state(snapshot).map_err(|error| JsValue::from_str(&error))
}

/// Presentation-only entry points; the guide never performs an editor action
/// on Next. Operation tickets are acknowledged separately by the host bridge.
#[wasm_bindgen(js_name = studioGuidanceCommand)]
pub fn guidance_command(json: &str) -> Result<bool, JsValue> {
    let value =
        serde_json::from_str(json).map_err(|error| JsValue::from_str(&format!("{error}")))?;
    Ok(pdf_studio_ui::guidance_command(&value))
}

#[wasm_bindgen(js_name = studioGuidanceDispatch)]
pub fn guidance_dispatch(json: &str) -> Result<(), JsValue> {
    let value =
        serde_json::from_str(json).map_err(|error| JsValue::from_str(&format!("{error}")))?;
    pdf_studio_ui::guidance_dispatch(value);
    Ok(())
}

#[wasm_bindgen(js_name = studioGuidanceTicket)]
pub fn guidance_ticket(json: &str) -> Result<String, JsValue> {
    let value =
        serde_json::from_str(json).map_err(|error| JsValue::from_str(&format!("{error}")))?;
    Ok(pdf_studio_ui::guidance_ticket(&value).unwrap_or_default())
}

#[wasm_bindgen(js_name = studioGuidanceReceipt)]
pub fn guidance_receipt(json: &str) -> Result<bool, JsValue> {
    let value =
        serde_json::from_str(json).map_err(|error| JsValue::from_str(&format!("{error}")))?;
    Ok(pdf_studio_ui::guidance_receipt(&value))
}

#[wasm_bindgen(js_name = studioGuidanceState)]
pub fn guidance_state() -> String {
    pdf_studio_ui::guidance_state().to_string()
}

#[wasm_bindgen(js_name = studioSetPreview)]
pub fn set_preview(rgba: &[u8], width: u32, height: u32) -> Result<(), JsValue> {
    pdf_studio_ui::set_preview(rgba, width, height).map_err(|e| JsValue::from_str(&e))
}

#[wasm_bindgen(js_name = studioClearPreview)]
pub fn clear_preview() {
    pdf_studio_ui::clear_preview();
}

#[wasm_bindgen(js_name = studioSetThumbnail)]
pub fn set_thumbnail(id: &str, rgba: &[u8], width: u32, height: u32) -> Result<(), JsValue> {
    pdf_studio_ui::set_thumbnail(id, rgba, width, height).map_err(|e| JsValue::from_str(&e))
}

#[wasm_bindgen(js_name = studioSetPagePreview)]
pub fn set_page_preview(
    id: &str,
    revision: f64,
    rgba: &[u8],
    width: u32,
    height: u32,
) -> Result<(), JsValue> {
    if !revision.is_finite()
        || revision < 0.0
        || revision.fract() != 0.0
        || revision > 9_007_199_254_740_991.0
    {
        return Err(JsValue::from_str("Invalid page preview revision"));
    }
    pdf_studio_ui::set_page_preview(id, revision as u64, rgba, width, height)
        .map_err(|e| JsValue::from_str(&e))
}

#[wasm_bindgen(js_name = studioPageView)]
pub fn page_view() -> String {
    pdf_studio_ui::page_view_state().to_string()
}

#[wasm_bindgen(js_name = studioPagesView)]
pub fn pages_view() -> String {
    pdf_studio_ui::pages_view_state().to_string()
}

#[wasm_bindgen(js_name = studioResize)]
pub fn resize(width: f64) {
    pdf_studio_ui::resize(width);
}

#[wasm_bindgen(js_name = studioSetViewport)]
pub fn set_viewport(width: f64, height: f64) {
    pdf_studio_ui::set_viewport(width, height);
}

#[wasm_bindgen(js_name = studioDismiss)]
pub fn dismiss() -> bool {
    pdf_studio_ui::dismiss()
}

#[wasm_bindgen(js_name = studioWorkspaceState)]
pub fn workspace_state() -> String {
    pdf_studio_ui::workspace_state().to_string()
}

#[wasm_bindgen(js_name = studioState)]
pub fn state() -> String {
    serde_json::to_string(&pdf_studio_ui::snapshot()).unwrap_or_else(|_| "null".into())
}

fn top_level() -> Option<Ref<TopLevel>> {
    Application::current()?
        .application_lifetime()?
        .as_single_top_level_application_lifetime()?
        .top_level()
}

/// Displayed page bounds in viewport coordinates, for embedding and real input
/// automation. Reading this never changes selection, view state or the document.
#[wasm_bindgen(js_name = studioImageBounds)]
pub fn image_bounds() -> String {
    top_level()
        .and_then(|top| pdf_studio_ui::image_bounds(&top))
        .map(|rect| {
            serde_json::json!({"x":rect.x,"y":rect.y,"width":rect.width,"height":rect.height})
                .to_string()
        })
        .unwrap_or_else(|| "null".into())
}

/// Real retained-control bounds for keyboard/pointer accessibility and end-to-end tests.
#[wasm_bindgen(js_name = studioLayout)]
pub fn layout() -> String {
    let Some(top) = top_level() else {
        return "[]".into();
    };
    let elements: Vec<_> = top
        .get_visual_descendants()
        .filter_map(|visual| {
            if !visual.is_effectively_visible()
                || visual.bounds().width <= 0.0
                || visual.bounds().height <= 0.0
            {
                return None;
            }
            let name = visual.name().unwrap_or_default();
            let text = visual
                .cast::<TextBlock>()
                .and_then(|v| v.text())
                .or_else(|| {
                    visual.cast::<TextBox>().and_then(|v| {
                        // Diagnostic layout data is public to the host/test bridge.
                        // Masked inputs must never expose their backing text here.
                        if v.password_char() != '\0' {
                            None
                        } else {
                            v.text()
                        }
                    })
                });
            if name.is_empty() && text.is_none() && visual.cast::<Button>().is_none() {
                return None;
            }
            let p = visual.translate_point(Point::new(0.0, 0.0), &top)?;
            // Read native, arranged icon geometry for UI verification. This is
            // queried only by the diagnostic API, never by the rendering path.
            let icons = visual.cast::<Button>().map(|_| {
                visual
                    .get_visual_descendants()
                    .filter_map(|child| {
                        if child.cast::<PathIcon>().is_none()
                            || !child.is_effectively_visible()
                            || child.bounds().width <= 0.0
                            || child.bounds().height <= 0.0
                        {
                            return None;
                        }
                        let point = child.translate_point(Point::new(0.0, 0.0), &top)?;
                        Some(serde_json::json!({
                            "x": point.x, "y": point.y,
                            "width": child.bounds().width, "height": child.bounds().height,
                        }))
                    })
                    .collect::<Vec<_>>()
            });
            Some(
                serde_json::json!({"name":name,"text":text,"type":visual.get_type().name(),
            "x":p.x,"y":p.y,"width":visual.bounds().width,"height":visual.bounds().height,
            "icons":icons}),
            )
        })
        .collect();
    serde_json::to_string(&elements).unwrap_or_else(|_| "[]".into())
}
