//! The Pdf Studio presentation layer: standard WinUI controls and an image-space canvas.

pub mod appearance;
mod canvas;
mod catalog;
mod edit;
mod files;
mod home;
mod icons;
mod inspector;
mod interaction_geometry;
mod pages;
mod review;
mod shell;
mod signing;
pub mod state;
mod toolbars;
mod widgets;
mod workspace;

use ferroui_base::media::imaging::Bitmap;
use ferroui_base::media::IImage;
use ferroui_base::platform::{AlphaFormat, PixelFormat};
use ferroui_base::{PixelSize, Point, Rect, Ref, Vector, Visual, WeakRef};
use ferroui_controls::Control;
use ferroui_view::{ComponentHost, Signal};
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

pub use state::UiSnapshot;

type CommandHandler = Rc<dyn Fn(Value)>;
type IntentHandler = Rc<dyn Fn(&Value)>;
type DismissHandler = Rc<dyn Fn() -> bool>;

ferroui_base::ferro_thread_local! {
    static SNAPSHOT: RefCell<UiSnapshot> = RefCell::new(UiSnapshot::default());
    static STATE_SIGNAL: Cell<Option<Signal<UiSnapshot>>> = const { Cell::new(None) };
    static WIDTH_SIGNAL: Cell<Option<Signal<f64>>> = const { Cell::new(None) };
    static HEIGHT_SIGNAL: Cell<Option<Signal<f64>>> = const { Cell::new(None) };
    static REVISION: Cell<Option<Signal<u64>>> = const { Cell::new(None) };
    static WIDTH: Cell<f64> = const { Cell::new(1280.0) };
    static HEIGHT: Cell<f64> = const { Cell::new(900.0) };
    static COMMANDS: RefCell<Option<CommandHandler>> = const { RefCell::new(None) };
    static UI_INTENT: RefCell<Option<IntentHandler>> = const { RefCell::new(None) };
    static UI_DISMISS: RefCell<Option<DismissHandler>> = const { RefCell::new(None) };
    static WORKSPACE_STATE: RefCell<Value> = const { RefCell::new(Value::Null) };
    static CANVAS: RefCell<Option<WeakRef<canvas::DocumentCanvas>>> = const { RefCell::new(None) };
    static THUMBNAILS: RefCell<HashMap<String, Rc<dyn IImage>>> = RefCell::new(HashMap::new());
}

pub fn install_command_handler(handler: impl Fn(Value) + 'static) {
    COMMANDS.with(|slot| *slot.borrow_mut() = Some(Rc::new(handler)));
}

pub(crate) fn dispatch(command: Value) {
    // Release both borrows before invoking callbacks: a synchronous host update
    // can rerender the view and replace these handlers on the same stack.
    let intent = UI_INTENT.with(|slot| slot.borrow().clone());
    if let Some(intent) = intent {
        intent(&command);
    }
    let handler = COMMANDS.with(|slot| slot.borrow().clone());
    if let Some(handler) = handler {
        handler(command);
    }
}

pub(crate) fn command(kind: &str) {
    dispatch(serde_json::json!({"type":kind}));
}

pub fn create_view() -> Ref<Control> {
    ComponentHost::with_view(|| shell::workspace()).upcast()
}

pub fn snapshot() -> UiSnapshot {
    SNAPSHOT.with(|state| state.borrow().clone())
}

/// The actual displayed image rectangle in the supplied visual root's CSS
/// coordinate system, including fit, zoom and pan. Hidden/empty canvases return
/// None; callers never need to infer the processed aspect from source metadata.
pub fn image_bounds(root: &Visual) -> Option<Rect> {
    CANVAS.with(|slot| {
        let canvas = slot.borrow().as_ref()?.upgrade()?;
        if !canvas.is_effectively_visible() {
            return None;
        }
        let rect = canvas.image_rect()?;
        let origin = canvas.translate_point(Point::new(rect.x, rect.y), root)?;
        Some(Rect::new(origin.x, origin.y, rect.width, rect.height))
    })
}

/// Applies one complete host snapshot. Image buffers are sent separately to avoid base64 copies.
pub fn set_state(state: UiSnapshot) {
    THUMBNAILS.with(|slot| {
        slot.borrow_mut()
            .retain(|id, _| state.pages.iter().any(|page| &page.id == id))
    });
    SNAPSHOT.with(|slot| *slot.borrow_mut() = state.clone());
    CANVAS.with(|slot| {
        if let Some(canvas) = slot.borrow().as_ref().and_then(WeakRef::upgrade) {
            canvas.set_scene(&state);
            if state.pages.is_empty() && !state.camera_open {
                canvas.clear_image();
            }
        }
    });
    STATE_SIGNAL.with(|slot| {
        if let Some(signal) = slot.get() {
            signal.set_if_changed(state);
        }
    });
}

pub fn resize(width: f64) {
    set_viewport(width, HEIGHT.with(Cell::get));
}

/// CSS pixels available to the native surface after browser chrome and safe
/// areas. Width and height both participate in adaptive presentation.
pub fn set_viewport(width: f64, height: f64) {
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return;
    }
    let width = width.min(16384.0);
    let height = height.min(16384.0);
    WIDTH.with(|slot| slot.set(width));
    HEIGHT.with(|slot| slot.set(height));
    WIDTH_SIGNAL.with(|slot| {
        if let Some(signal) = slot.get() {
            signal.set_if_changed(width);
        }
    });
    HEIGHT_SIGNAL.with(|slot| {
        if let Some(signal) = slot.get() {
            signal.set_if_changed(height);
        }
    });
}

/// Dismiss one native presentation layer before the host cancels a document
/// operation. A false result lets Escape reach crop/camera/selection handling.
pub fn dismiss() -> bool {
    let handler = UI_DISMISS.with(|slot| slot.borrow().clone());
    handler.is_some_and(|handler| handler())
}

/// Native key routing runs after focused controls have had the opportunity to
/// consume Escape. Keep this separate from browser default-prevention, which
/// the framework also uses for keys it did not handle.
pub(crate) fn handle_escape() -> bool {
    if dismiss() {
        return true;
    }
    let state = snapshot();
    if state.camera_open {
        command("camera-close");
    } else if state.tool == "crop" {
        command("crop-cancel");
    } else if matches!(state.tool.as_str(), "polygon" | "polyline") {
        cancel_annotation();
    } else if state.selected_annotation_id.is_some() {
        dispatch(serde_json::json!({"type":"annotation-select","id":null}));
    } else {
        return false;
    }
    true
}

/// Read-only diagnostics for embedding and real-input acceptance tests.
pub fn workspace_state() -> Value {
    WORKSPACE_STATE.with(|slot| slot.borrow().clone())
}

fn bitmap(pixels: &[u8], width: u32, height: u32) -> Result<Bitmap, String> {
    let length = (width as usize)
        .checked_mul(height as usize)
        .and_then(|v| v.checked_mul(4))
        .ok_or("Image dimensions overflow")?;
    if width == 0 || height == 0 || width > 8192 || height > 8192 || length != pixels.len() {
        return Err("Invalid preview dimensions or RGBA buffer length".into());
    }
    Ok(Bitmap::from_pixels(
        PixelFormat::RGBA8888,
        AlphaFormat::Unpremul,
        pixels,
        PixelSize::new(width as i32, height as i32),
        Vector::new(96.0, 96.0),
        (width * 4) as i32,
    ))
}

pub fn set_preview(pixels: &[u8], width: u32, height: u32) -> Result<(), String> {
    let bitmap = Rc::new(bitmap(pixels, width, height)?);
    CANVAS.with(|slot| {
        if let Some(canvas) = slot.borrow().as_ref().and_then(WeakRef::upgrade) {
            canvas.set_image(bitmap);
        }
    });
    Ok(())
}

pub fn clear_preview() {
    CANVAS.with(|slot| {
        if let Some(canvas) = slot.borrow().as_ref().and_then(WeakRef::upgrade) {
            canvas.clear_image();
        }
    });
}

pub fn set_thumbnail(id: &str, pixels: &[u8], width: u32, height: u32) -> Result<(), String> {
    let bitmap: Rc<dyn IImage> = Rc::new(bitmap(pixels, width, height)?);
    THUMBNAILS.with(|slot| {
        slot.borrow_mut().insert(id.to_string(), bitmap);
    });
    REVISION.with(|slot| {
        if let Some(signal) = slot.get() {
            signal.update(|value| *value += 1);
        }
    });
    Ok(())
}

pub(crate) fn thumbnail(id: &str) -> Option<Rc<dyn IImage>> {
    THUMBNAILS.with(|slot| slot.borrow().get(id).cloned())
}

pub(crate) fn apply_crop() {
    let points = CANVAS.with(|slot| {
        slot.borrow()
            .as_ref()
            .and_then(WeakRef::upgrade)
            .map(|c| c.crop())
    });
    if let Some(points) = points {
        dispatch(serde_json::json!({"type":"apply-crop","points":points}));
    }
}

pub(crate) fn finish_annotation() {
    CANVAS.with(|slot| {
        if let Some(canvas) = slot.borrow().as_ref().and_then(WeakRef::upgrade) {
            canvas.finish_drawing();
        }
    });
    dispatch(serde_json::json!({"type":"tool","tool":"select"}));
}

pub(crate) fn cancel_annotation() {
    CANVAS.with(|slot| {
        if let Some(canvas) = slot.borrow().as_ref().and_then(WeakRef::upgrade) {
            canvas.cancel_drawing();
        }
    });
    dispatch(serde_json::json!({"type":"tool","tool":"select"}));
}
