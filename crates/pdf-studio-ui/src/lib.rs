//! The Pdf Studio presentation layer: standard WinUI controls and an image-space canvas.

pub mod appearance;
mod canvas;
mod catalog;
mod certificate_tools;
mod design;
mod document_tools;
mod edit;
mod files;
mod font_tools;
mod guidance;
mod guidance_catalog;
mod home;
mod icons;
mod inspector;
mod interaction_geometry;
pub mod page_layout;
mod pages;
mod pdf_object_geometry;
mod pdf_objects;
mod pdf_path_geometry;
mod projects;
mod review;
mod settings;
mod shell;
mod signing;
pub mod state;
mod structure_tools;
mod text_tools;
mod thumbnail_priority;
mod toolbars;
mod widgets;
mod workflows;
mod workspace;

use ferroui_base::media::imaging::Bitmap;
use ferroui_base::media::IImage;
use ferroui_base::platform::{AlphaFormat, PixelFormat};
use ferroui_base::{PixelSize, Point, Rect, Ref, Vector, Visual, WeakRef};
use ferroui_controls::Control;
use ferroui_view::{ComponentHost, Signal};
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

pub use state::UiSnapshot;

type CommandHandler = Rc<dyn Fn(Value)>;
type IntentHandler = Rc<dyn Fn(&Value)>;
type DismissHandler = Rc<dyn Fn() -> bool>;

/// Thumbnails are demand-loaded by the virtual list, never retained per document page.
#[derive(Default)]
struct ThumbnailCache {
    images: HashMap<String, (Rc<dyn IImage>, usize)>,
    order: VecDeque<String>,
    bytes: usize,
}
impl ThumbnailCache {
    fn retain(&mut self, keep: impl Fn(&str) -> bool) -> Vec<String> {
        let removed: Vec<_> = self.images.keys().filter(|id| !keep(id)).cloned().collect();
        for id in &removed {
            if let Some((_, bytes)) = self.images.remove(id) {
                self.bytes -= bytes;
            }
        }
        self.order.retain(|id| self.images.contains_key(id));
        removed
    }

    fn get(&mut self, id: &str) -> Option<Rc<dyn IImage>> {
        let image = self.images.get(id)?.0.clone();
        self.order.retain(|key| key != id);
        self.order.push_back(id.to_string());
        Some(image)
    }
    fn insert(&mut self, id: &str, image: Rc<dyn IImage>, bytes: usize) {
        if let Some((_, previous)) = self.images.remove(id) {
            self.bytes -= previous;
        }
        self.order.retain(|key| key != id);
        while self.images.len() >= 128 || self.bytes + bytes > 16 * 1024 * 1024 {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some((_, size)) = self.images.remove(&oldest) {
                self.bytes -= size;
            }
        }
        self.bytes += bytes;
        self.images.insert(id.to_string(), (image, bytes));
        self.order.push_back(id.to_string());
    }
}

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
    static THUMBNAILS: RefCell<ThumbnailCache> = RefCell::new(ThumbnailCache::default());
    static PAGE_IDS: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

pub fn install_command_handler(handler: impl Fn(Value) + 'static) {
    COMMANDS.with(|slot| *slot.borrow_mut() = Some(Rc::new(handler)));
}

pub(crate) fn dispatch(mut command: Value) {
    if guidance::command(&command) {
        return;
    }
    if let Some(ticket) = guidance::ticket(&command) {
        command["guidance"] = Value::String(ticket);
    }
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

/// Native guidance commands share the exact UI dispatch path used by controls.
pub fn guidance_dispatch(command: Value) {
    dispatch(command);
}
pub fn guidance_command(command: &Value) -> bool {
    guidance::command(command)
}
pub fn guidance_ticket(command: &Value) -> Option<String> {
    guidance::ticket(command)
}
pub fn guidance_receipt(receipt: &Value) -> bool {
    guidance::receipt(receipt)
}
pub fn guidance_state() -> Value {
    guidance::diagnostics()
}
/// Match a workflow's intended manual action through the same native focus and
/// transport checks as the contextual guidance system.
pub fn workflow_matches_action(id: &str, command: &Value) -> bool {
    guidance::matches_action(id, command)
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
        let rect = canvas.read_only_image_rect()?;
        let origin = canvas.translate_point(Point::new(rect.x, rect.y), root)?;
        Some(Rect::new(origin.x, origin.y, rect.width, rect.height))
    })
}

/// Applies one complete host snapshot. Image buffers are sent separately to avoid base64 copies.
pub fn set_state(mut state: UiSnapshot) -> Result<(), String> {
    SNAPSHOT.with(|slot| {
        state
            .pdf_editing
            .resolve_inventory(&slot.borrow().pdf_editing)
    })?;
    guidance::observe(&state);
    let page_ids: HashSet<_> = state.pages.iter().map(|page| page.id.clone()).collect();
    let previous_revision = SNAPSHOT.with(|slot| slot.borrow().preview_revision);
    let revision_changed = previous_revision != state.preview_revision;
    let invalidated: HashSet<_> = state
        .preview_invalidated_pages
        .iter()
        .map(String::as_str)
        .collect();
    let retain_revision =
        !revision_changed || state.preview_base_revision == Some(previous_revision);
    let removed = THUMBNAILS.with(|slot| {
        slot.borrow_mut().retain(|id| {
            retain_revision
                && page_ids.contains(id)
                && (!revision_changed || !invalidated.contains(id))
        })
    });
    PAGE_IDS.with(|slot| *slot.borrow_mut() = page_ids);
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
    if revision_changed {
        for id in removed {
            pages::thumbnail_changed(&id);
        }
        pages::queue_thumbnail_request();
    }
    Ok(())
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
    if guidance::dismiss() {
        return true;
    }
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
    if !PAGE_IDS.with(|slot| slot.borrow().contains(id)) {
        return Ok(());
    }
    if width > 300 || height > 300 {
        return Err("Thumbnails must not exceed 300 pixels on either side".into());
    }
    let bitmap: Rc<dyn IImage> = Rc::new(bitmap(pixels, width, height)?);
    THUMBNAILS.with(|slot| {
        slot.borrow_mut().insert(id, bitmap, pixels.len());
    });
    CANVAS.with(|slot| {
        if let Some(canvas) = slot.borrow().as_ref().and_then(WeakRef::upgrade) {
            canvas.thumbnail_changed(id);
        }
    });
    // Thumbnail delivery refreshes only realized page rows. It must not rebuild
    // the entire workspace or interrupt a native scrolling gesture.
    pages::thumbnail_changed(id);
    Ok(())
}

/// Supply a visible-page preview. A stale document revision is discarded by
/// the canvas, which retains at most twelve non-active page bitmaps.
pub fn set_page_preview(
    id: &str,
    revision: u64,
    pixels: &[u8],
    width: u32,
    height: u32,
) -> Result<(), String> {
    if width > 1200 || height > 1200 {
        return Err("Multipage previews must not exceed 1200 pixels on either side".into());
    }
    let current = SNAPSHOT.with(|slot| slot.borrow().preview_revision == revision)
        && PAGE_IDS.with(|slot| slot.borrow().contains(id));
    if !current {
        return Ok(());
    }
    let image = Rc::new(bitmap(pixels, width, height)?);
    CANVAS.with(|slot| {
        if let Some(canvas) = slot.borrow().as_ref().and_then(WeakRef::upgrade) {
            canvas.set_page_image(id, revision, image);
        }
    });
    Ok(())
}

pub(crate) fn fit_document(width: bool) {
    let canvas = CANVAS.with(|slot| slot.borrow().as_ref().and_then(WeakRef::upgrade));
    if let Some(canvas) = canvas {
        canvas.fit_document(width);
    }
}

pub fn page_view_state() -> Value {
    CANVAS.with(|slot| {
        slot.borrow()
            .as_ref()
            .and_then(WeakRef::upgrade)
            .map_or(Value::Null, |canvas| canvas.page_view_state())
    })
}

/// Read-only realization and native scroll diagnostics for the Pages drawer.
pub fn pages_view_state() -> Value {
    pages::view_state()
}

pub(crate) fn thumbnail(id: &str) -> Option<Rc<dyn IImage>> {
    THUMBNAILS.with(|slot| slot.borrow_mut().get(id))
}

pub(crate) fn thumbnail_ids() -> Vec<String> {
    THUMBNAILS.with(|slot| slot.borrow().images.keys().cloned().collect())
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
