//! Retained document canvas. The host renders PDF appearances; this layer owns
//! crop handles, selection adorners and transient geometry during input gestures.

use crate::interaction_geometry::{self as geometry, Bounds, Quad};
use crate::page_layout::{PageLayout, PageLayoutMode, PageRect, PageSize, SinglePageLayout};
use crate::state::{Annotation, PageSummary, UiSnapshot};
use ferroui_base::controls::ResourceKey;
use ferroui_base::input::{
    IPointer, IScrollable, InputElementImpl, Key, KeyEventArgs, KeyModifiers, NavigationDirection,
    Pointer, PointerCaptureLostEventArgs, PointerEventArgs, PointerPressedEventArgs,
    PointerReleasedEventArgs, PointerType, PointerWheelEventArgs,
};
use ferroui_base::interactivity::InteractiveImpl;
use ferroui_base::layout::LayoutableImpl;
use ferroui_base::media::imaging::Bitmap;
use ferroui_base::media::{
    Brushes, Color, DrawingContext, FillRule, FlowDirection, FormattedText, IBrush, IPen, Pen,
    SolidColorBrush, StreamGeometry, Typeface,
};
use ferroui_base::metadata::from_markup_value;
use ferroui_base::platform::IGeometryContext;
use ferroui_base::reactive::{Disposable, IDisposable, ObservableExt, Subscription};
use ferroui_base::threading::{Dispatcher, DispatcherPriority};
use ferroui_base::utilities::{HandlerList, Locale};
use ferroui_base::{
    FerroObjectExtensions, FerroObjectImpl, Point, Rect, Ref, Size, StyledElementImpl, Vector,
    Visual, VisualImpl, VisualImplExt, VisualTreeAttachmentEventArgs, ferro_class,
    ferro_class_info, ferro_impl_classes, instantiate,
};
use ferroui_controls::primitives::{ILogicalScrollable, register_logical_scrollable};
use ferroui_controls::{Control, ControlImpl};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

#[path = "canvas_pages.rs"]
mod page_view;
#[path = "canvas_nodes.rs"]
mod pdf_node_view;
#[path = "canvas_objects.rs"]
mod pdf_object_view;
#[path = "canvas_scroll.rs"]
mod scroll;

const FULL_CROP: Quad = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

#[derive(Default)]
enum Gesture {
    #[default]
    None,
    Corner(usize),
    Edge {
        index: usize,
        start: Point,
        original: Quad,
    },
    CropMove {
        start: [f64; 2],
        original: Quad,
    },
    Pan {
        start: Point,
        original: Point,
    },
    /// A pending touch belongs to the native scroll recognizer until an
    /// annotation/crop gesture or a second finger deliberately takes it.
    NativeScroll,
    PageTap {
        id: String,
        start: Point,
        moved: bool,
    },
    Pinch {
        distance: f64,
        zoom: f64,
        original_pan: Point,
        anchor: [f64; 2],
        page: Option<usize>,
    },
    Tap {
        kind: String,
        point: [f64; 2],
        start: Point,
        moved: bool,
        clicks: i32,
    },
    Drawing {
        kind: String,
        points: Vec<[f64; 2]>,
    },
    MoveAnnotation {
        original: Annotation,
        start: [f64; 2],
        current: Annotation,
    },
    ResizeAnnotation {
        original: Annotation,
        handle: usize,
        current: Annotation,
    },
    PdfObjects(pdf_object_view::Manipulation),
    PdfObjectTap(pdf_object_view::SelectionTap),
    PdfMarquee(pdf_object_view::Marquee),
    PdfNode(pdf_node_view::NodeManipulation),
}

struct CachedPage {
    image: Rc<Bitmap>,
    used: u64,
    bytes: usize,
}

struct TouchContact {
    pointer: Rc<dyn IPointer>,
    point: Point,
}

#[derive(Default, PartialEq, Eq)]
struct PreviewKey {
    revision: u64,
    active: Option<(usize, u32)>,
    pages: Vec<(usize, u32)>,
}

type LayoutKey = (f64, f64, f64, PageLayoutMode, bool);

struct PolygonDraft {
    kind: String,
    points: Vec<[f64; 2]>,
    hover: [f64; 2],
}

ferroui_base::ferro_thread_local! {
    static WORKSPACE:Rc<dyn IBrush>=SolidColorBrush::with_color(Color::from_rgb(231,234,239)).into();
    static WORKSPACE_DARK:Rc<dyn IBrush>=SolidColorBrush::with_color(Color::from_rgb(28,28,28)).into();
    static SHADOW:Rc<dyn IBrush>=SolidColorBrush::with_color(Color::from_argb(34,24,36,52)).into();
    static SHADOW_DARK:Rc<dyn IBrush>=SolidColorBrush::with_color(Color::from_argb(100,0,0,0)).into();
    static TEXT:Rc<dyn IBrush>=SolidColorBrush::with_color(Color::from_rgb(101,113,129)).into();
    static TEXT_DARK:Rc<dyn IBrush>=SolidColorBrush::with_color(Color::from_rgb(200,200,200)).into();
    static BLUE:Rc<dyn IBrush>=SolidColorBrush::with_color(Color::from_rgb(0,95,184)).into();
    static CROP_PEN:Rc<dyn IPen>=Pen::with_brush(Some(BLUE.with(Rc::clone)),2.0).into();
    static GRID_PEN:Rc<dyn IPen>=Pen::with_brush(Some(SolidColorBrush::with_color(Color::from_argb(150,255,255,255)).into()),1.0).into();
    static HANDLE_PEN:Rc<dyn IPen>=Pen::with_brush(Some(Brushes::white()),2.0).into();
    static SHADE:Rc<dyn IBrush>=SolidColorBrush::with_color(Color::from_argb(110,10,18,30)).into();
}

#[repr(C)]
pub struct DocumentCanvas {
    base: Control,
    image: RefCell<Option<Rc<Bitmap>>>,
    pages: RefCell<Vec<PageSummary>>,
    page_indices: RefCell<HashMap<String, usize>>,
    selected_index: Cell<Option<usize>>,
    page_mode: Cell<PageLayoutMode>,
    show_cover: Cell<bool>,
    preview_revision: Cell<u64>,
    page_images: RefCell<HashMap<String, CachedPage>>,
    page_use: Cell<u64>,
    page_geometry: RefCell<Option<(LayoutKey, Rc<PageLayout>)>>,
    preview_request: RefCell<Option<PreviewKey>>,
    request_queued: Cell<bool>,
    preserve_scroll: Cell<bool>,
    crop: Cell<Quad>,
    crop_before: Cell<Quad>,
    tool: RefCell<String>,
    zoom: Cell<f64>,
    pan: Cell<Point>,
    scroll_viewport: Cell<Size>,
    scroll_metrics: Cell<scroll::ScrollMetrics>,
    scroll_syncing: Cell<bool>,
    horizontal_scroll: Cell<bool>,
    vertical_scroll: Cell<bool>,
    scroll_invalidated: Rc<HandlerList<dyn Fn()>>,
    layout_builds: Cell<u64>,
    preview_requests: Cell<u64>,
    preview_deliveries: Cell<u64>,
    thumbnail_invalidations: Cell<u64>,
    scroll_updates: Cell<u64>,
    rendered_pages: Cell<usize>,
    native_gesture_active: Cell<bool>,
    native_inertia_active: Cell<bool>,
    native_gestures_ended: Cell<u64>,
    stop_native_gesture: Cell<bool>,
    scroll_host_subscription: RefCell<Option<Subscription>>,
    gesture: RefCell<Gesture>,
    polygon: RefCell<Option<PolygonDraft>>,
    selected: RefCell<Option<String>>,
    active_handle: Cell<usize>,
    annotations: RefCell<Vec<Annotation>>,
    selected_annotation: RefCell<Option<String>>,
    pdf_objects: RefCell<crate::pdf_objects::Scene>,
    object_query_cache: RefCell<pdf_studio_selection::QueryCache>,
    object_hover: RefCell<Option<pdf_object_view::Hover>>,
    object_hover_visual: RefCell<Option<pdf_object_view::HoverVisual>>,
    object_query_stats: Cell<pdf_studio_selection::QueryStats>,
    object_snap_stats: Cell<pdf_studio_selection::SnapStats>,
    object_cursor: Cell<Option<ferroui_base::input::StandardCursorType>>,
    contacts: RefCell<BTreeMap<i32, TouchContact>>,
    releasing: Cell<bool>,
    space_pan: Cell<bool>,
    touch_input: Cell<bool>,
    compare: Cell<bool>,
    can_edit: Cell<bool>,
    ink_color: Cell<Color>,
    ink_width: Cell<f64>,
    ink_opacity: Cell<f64>,
    ink_fill: RefCell<Option<Color>>,
    appearance_subscriptions: RefCell<Vec<Subscription>>,
}

ferro_class!(DocumentCanvas:Control);
ferro_class_info!(DocumentCanvas {
    new: DocumentCanvas::new
});
ferro_impl_classes!(DocumentCanvas:FerroObjectImpl,StyledElementImpl,InteractiveImpl,ControlImpl);
impl ferroui_view::ViewClass for DocumentCanvas {
    fn create() -> Ref<Self> {
        Self::new()
    }
}

impl DocumentCanvas {
    fn static_constructor() {
        Visual::affects_render::<Self>(&[Visual::bounds_property().as_property()]);
        register_logical_scrollable::<Self>();
    }
    pub fn new() -> Ref<Self> {
        let this = instantiate(Self {
            base: Control::construct(),
            image: RefCell::new(None),
            pages: RefCell::new(Vec::new()),
            page_indices: RefCell::new(HashMap::new()),
            selected_index: Cell::new(None),
            page_mode: Cell::new(PageLayoutMode::Single),
            show_cover: Cell::new(false),
            preview_revision: Cell::new(0),
            page_images: RefCell::new(HashMap::new()),
            page_use: Cell::new(0),
            page_geometry: RefCell::new(None),
            preview_request: RefCell::new(None),
            request_queued: Cell::new(false),
            preserve_scroll: Cell::new(false),
            crop: Cell::new(FULL_CROP),
            crop_before: Cell::new(FULL_CROP),
            tool: RefCell::new("select".into()),
            zoom: Cell::new(1.0),
            pan: Cell::new(Point::default()),
            scroll_viewport: Cell::new(Size::default()),
            scroll_metrics: Cell::new(scroll::ScrollMetrics::default()),
            scroll_syncing: Cell::new(false),
            horizontal_scroll: Cell::new(true),
            vertical_scroll: Cell::new(true),
            scroll_invalidated: Rc::new(HandlerList::new()),
            layout_builds: Cell::new(0),
            preview_requests: Cell::new(0),
            preview_deliveries: Cell::new(0),
            thumbnail_invalidations: Cell::new(0),
            scroll_updates: Cell::new(0),
            rendered_pages: Cell::new(0),
            native_gesture_active: Cell::new(false),
            native_inertia_active: Cell::new(false),
            native_gestures_ended: Cell::new(0),
            stop_native_gesture: Cell::new(false),
            scroll_host_subscription: RefCell::new(None),
            gesture: RefCell::new(Gesture::None),
            polygon: RefCell::new(None),
            selected: RefCell::new(None),
            active_handle: Cell::new(0),
            annotations: RefCell::new(Vec::new()),
            selected_annotation: RefCell::new(None),
            pdf_objects: RefCell::new(crate::pdf_objects::Scene::default()),
            object_query_cache: RefCell::new(pdf_studio_selection::QueryCache::with_limits(
                512, 262_144,
            )),
            object_hover: RefCell::new(None),
            object_hover_visual: RefCell::new(None),
            object_query_stats: Cell::new(pdf_studio_selection::QueryStats::default()),
            object_snap_stats: Cell::new(pdf_studio_selection::SnapStats::default()),
            object_cursor: Cell::new(None),
            contacts: RefCell::new(BTreeMap::new()),
            releasing: Cell::new(false),
            space_pan: Cell::new(false),
            touch_input: Cell::new(false),
            compare: Cell::new(false),
            can_edit: Cell::new(false),
            ink_color: Cell::new(Color::from_rgb(26, 26, 26)),
            ink_width: Cell::new(2.0 / 595.0),
            ink_opacity: Cell::new(1.0),
            ink_fill: RefCell::new(None),
            appearance_subscriptions: RefCell::new(Vec::new()),
        });
        this.set_clip_to_bounds(true);
        this.set_focusable(true);
        let weak = this.downgrade();
        let theme = this.actual_theme_variant_changed(move || {
            if let Some(canvas) = weak.upgrade() {
                canvas.invalidate_visual();
            }
        });
        let weak = this.downgrade();
        let resources = this.resources_changed(move |_| {
            if let Some(canvas) = weak.upgrade() {
                canvas.invalidate_visual();
            }
        });
        let weak = this.downgrade();
        let visibility = this.is_effectively_visible_changed(move || {
            if let Some(canvas) = weak.upgrade() {
                if !canvas.is_effectively_visible() {
                    canvas.cancel_transient_gesture();
                }
                canvas.queue_visible_previews();
            }
        });
        let weak = this.downgrade();
        let enabled = Subscription::new(
            FerroObjectExtensions::get_observable(
                &**this.upcast_ref::<ferroui_base::FerroObject>(),
                ferroui_base::input::InputElement::is_effectively_enabled_property(),
            )
            .subscribe_fn(move |enabled| {
                if !enabled {
                    if let Some(canvas) = weak.upgrade() {
                        // Closing the modal must not resume a finger that began
                        // scrolling before it opened. A native Ended event or a
                        // deliberate new touch resets this cancellation latch.
                        canvas.cancel_transient_gesture();
                    }
                }
            }),
        );
        *this.appearance_subscriptions.borrow_mut() = vec![theme, resources, visibility, enabled];
        crate::CANVAS.with(|slot| *slot.borrow_mut() = Some(this.downgrade()));
        this.set_scene(&crate::snapshot());
        this
    }

    /// Use the same theme dictionaries as the surrounding WinUI controls, including
    /// high contrast resource overrides. PDF pixels keep their document colors.
    fn theme_brush(&self, key: &str, fallback: Rc<dyn IBrush>) -> Rc<dyn IBrush> {
        self.try_find_resource(
            &ResourceKey::from(key),
            self.actual_theme_variant().as_ref(),
        )
        .and_then(|value| from_markup_value::<Rc<dyn IBrush>>(&value))
        .unwrap_or(fallback)
    }

    pub fn set_scene(&self, state: &UiSnapshot) {
        let mode = if state.camera_open || state.tool == "crop" || state.compare_original {
            PageLayoutMode::Single
        } else {
            PageLayoutMode::from_key(&state.page_layout)
        };
        let mode_changed = self.page_mode.replace(mode) != mode;
        let cover_changed = self.show_cover.replace(state.show_cover) != state.show_cover;
        let mode_changed = mode_changed || cover_changed;
        let geometry_changed = {
            let old = self.pages.borrow();
            old.len() != state.pages.len()
                || old
                    .iter()
                    .zip(&state.pages)
                    .any(|(a, b)| a.id != b.id || a.width != b.width || a.height != b.height)
        };
        if geometry_changed {
            *self.pages.borrow_mut() = state.pages.clone();
            *self.page_indices.borrow_mut() = state
                .pages
                .iter()
                .enumerate()
                .map(|(index, page)| (page.id.clone(), index))
                .collect();
        }
        self.selected_index.set(
            state
                .selected_id
                .as_ref()
                .and_then(|id| self.page_indices.borrow().get(id).copied()),
        );
        if geometry_changed || mode_changed {
            self.cancel_object_gesture();
            self.page_geometry.borrow_mut().take();
        }
        let previous_revision = self.preview_revision.replace(state.preview_revision);
        if previous_revision != state.preview_revision {
            let invalidated: std::collections::HashSet<_> = state
                .preview_invalidated_pages
                .iter()
                .map(String::as_str)
                .collect();
            let retain_revision = state.preview_base_revision == Some(previous_revision);
            let indices = self.page_indices.borrow();
            self.page_images.borrow_mut().retain(|id, _| {
                retain_revision && indices.contains_key(id) && !invalidated.contains(id.as_str())
            });
            if retain_revision
                && state
                    .selected_id
                    .as_ref()
                    .is_some_and(|id| invalidated.contains(id.as_str()))
            {
                self.image.borrow_mut().take();
            }
            self.preview_request.borrow_mut().take();
        }
        if mode_changed {
            self.pan.set(Point::default());
            self.preview_request.borrow_mut().take();
        }
        let selection_changed = *self.selected.borrow() != state.selected_id;
        if (mode_changed || geometry_changed || selection_changed)
            && self.native_gesture_active.get()
        {
            self.stop_native_gesture.set(true);
        }
        let can_edit = state.selected_id.is_some()
            && !state.busy
            && !state.camera_open
            && !state.compare_original;
        let was_camera = self.tool.borrow().as_str() == "camera";
        if was_camera != state.camera_open {
            self.image.borrow_mut().take();
        }
        if *self.selected.borrow() != state.selected_id {
            if !state.camera_open {
                self.image.borrow_mut().take();
            }
            if mode == PageLayoutMode::Single {
                self.pan.set(Point::default());
            }
            *self.selected.borrow_mut() = state.selected_id.clone();
            *self.gesture.borrow_mut() = Gesture::None;
            self.polygon.borrow_mut().take();
            self.contacts.borrow_mut().clear();
        }
        let tool = if state.camera_open {
            "camera".into()
        } else {
            state.tool.clone()
        };
        if *self.tool.borrow() != tool {
            self.object_hover.borrow_mut().take();
            self.object_hover_visual.borrow_mut().take();
            self.set_cursor(None);
            self.object_cursor.set(None);
            if self.native_gesture_active.get() {
                self.stop_native_gesture.set(true);
            }
            *self.gesture.borrow_mut() = Gesture::None;
            self.polygon.borrow_mut().take();
            self.contacts.borrow_mut().clear();
        }
        *self.tool.borrow_mut() = tool;
        let object_scene =
            crate::pdf_objects::Scene::from_snapshot(state, &self.pdf_objects.borrow());
        let (object_geometry_changed, object_policy_changed) = {
            let previous = self.pdf_objects.borrow();
            (
                object_scene.source_id != previous.source_id
                    || object_scene.page_index != previous.page_index
                    || object_scene.revision != previous.revision
                    || object_scene.view_key != previous.view_key,
                object_scene.selection_revision != previous.selection_revision
                    || object_scene.options_key() != previous.options_key()
                    || object_scene.node_mode != previous.node_mode
                    || object_scene.editable != previous.editable,
            )
        };
        if object_geometry_changed {
            self.object_query_cache.borrow_mut().clear();
        }
        if object_geometry_changed || object_policy_changed {
            self.object_hover.borrow_mut().take();
            self.object_hover_visual.borrow_mut().take();
            self.set_cursor(None);
            self.object_cursor.set(None);
        }
        let keep_capture = match &*self.gesture.borrow() {
            Gesture::PdfObjects(manipulation) => {
                self.tool.borrow().as_str() == "pdf-object"
                    && can_edit
                    && manipulation.keeps_capture(&object_scene)
            }
            Gesture::PdfObjectTap(tap) => {
                self.tool.borrow().as_str() == "pdf-object"
                    && can_edit
                    && tap.keeps_capture(&object_scene)
            }
            Gesture::PdfMarquee(marquee) => {
                self.tool.borrow().as_str() == "pdf-object"
                    && can_edit
                    && marquee.keeps_capture(&object_scene)
            }
            Gesture::PdfNode(node) => {
                self.tool.borrow().as_str() == "pdf-object"
                    && can_edit
                    && node.keeps_capture(&object_scene, self.image_rect())
            }
            Gesture::MoveAnnotation { original, .. }
            | Gesture::ResizeAnnotation { original, .. } => {
                can_edit
                    && geometry::selection_keeps_capture(
                        &original.id,
                        original,
                        state.selected_annotation_id.as_deref(),
                        state.annotations.iter().find(|a| a.id == original.id),
                    )
            }
            Gesture::Corner(_)
            | Gesture::Edge { .. }
            | Gesture::CropMove { .. }
            | Gesture::Tap { .. }
            | Gesture::Drawing { .. } => can_edit,
            Gesture::None
            | Gesture::Pan { .. }
            | Gesture::NativeScroll
            | Gesture::PageTap { .. }
            | Gesture::Pinch { .. } => true,
        };
        if !keep_capture {
            // The pointer-press selection echo has the same target and model
            // record, so it survives. An external selection or record change
            // must not allow pointer-up to write a stale manipulation back.
            *self.gesture.borrow_mut() = Gesture::None;
            self.contacts.borrow_mut().clear();
        }
        if !matches!(
            *self.gesture.borrow(),
            Gesture::Corner(_)
                | Gesture::Edge { .. }
                | Gesture::CropMove { .. }
                | Gesture::Pinch { .. }
        ) {
            self.crop.set(
                state
                    .crop
                    .unwrap_or(FULL_CROP)
                    .map(|point| point.map(|v| v.clamp(0.0, 1.0))),
            );
        }
        if !matches!(*self.gesture.borrow(), Gesture::Pinch { .. }) {
            let zoom = if state.zoom.is_finite() {
                state.zoom.clamp(0.25, 8.0)
            } else {
                1.0
            };
            if (zoom - self.zoom.get()).abs() > 1e-9 {
                self.cancel_object_gesture();
                {
                    let viewport = self.viewport_size();
                    let center = Point::new(viewport.width / 2.0, viewport.height / 2.0);
                    if let Some((rect, page)) = self.zoom_anchor(center) {
                        self.zoom_at(
                            zoom,
                            [
                                (center.x - rect.x) / rect.width,
                                (center.y - rect.y) / rect.height,
                            ],
                            center,
                            page,
                        );
                    } else {
                        self.zoom.set(zoom);
                    }
                }
            }
            self.pan.set(self.bounded_pan(self.pan.get()));
        }
        *self.pdf_objects.borrow_mut() = object_scene;
        *self.annotations.borrow_mut() = state.annotations.clone();
        *self.selected_annotation.borrow_mut() = state.selected_annotation_id.clone();
        self.compare.set(state.compare_original);
        self.can_edit.set(can_edit);
        if let Ok(color) = Color::parse(&state.annotation_color) {
            self.ink_color.set(color);
        }
        self.ink_width
            .set((state.annotation_width / 595.0).clamp(0.0001, 0.1));
        self.ink_opacity
            .set(state.annotation_opacity.clamp(0.05, 1.0));
        *self.ink_fill.borrow_mut() = Color::parse(&state.annotation_fill).ok();
        if (selection_changed || mode_changed || geometry_changed)
            && !self.preserve_scroll.replace(false)
        {
            self.reveal_selected();
        }
        self.refresh_scroll_metrics();
        self.queue_visible_previews();
        self.invalidate_visual();
    }
    pub fn set_image(&self, bitmap: Rc<Bitmap>) {
        *self.image.borrow_mut() = Some(bitmap);
        self.refresh_scroll_metrics();
        self.cancel_changed_object_view();
        self.queue_visible_previews();
        self.invalidate_visual();
    }
    pub fn clear_image(&self) {
        self.image.borrow_mut().take();
        self.refresh_scroll_metrics();
        self.invalidate_visual();
    }
    pub fn crop(&self) -> Quad {
        self.crop.get()
    }
    pub fn finish_drawing(&self) {
        let draft = self.polygon.borrow_mut().take();
        if let Some(draft) = draft {
            let minimum = if draft.kind == "polygon" { 3 } else { 2 };
            if draft.points.len() >= minimum {
                crate::dispatch(json!({"type":"annotate","kind":draft.kind,"points":draft.points}));
            }
        }
        self.invalidate_visual();
    }
    pub fn cancel_drawing(&self) {
        self.polygon.borrow_mut().take();
        *self.gesture.borrow_mut() = Gesture::None;
        self.invalidate_visual();
    }

    /// A modal surface or hidden destination interrupts the current capture.
    /// These edits have not reached the host yet, so cancel locally and retain
    /// the separate multi-click polygon draft and document history.
    fn cancel_transient_gesture(&self) {
        let live_contact = self.contacts.borrow().values().any(|contact| {
            contact.pointer.captured().is_some() || Self::native_owns_pointer(&contact.pointer)
        });
        if self.native_gesture_active.get() || live_contact {
            self.stop_native_gesture.set(true);
        }
        let gesture = std::mem::take(&mut *self.gesture.borrow_mut());
        match gesture {
            Gesture::Corner(_) | Gesture::Edge { .. } | Gesture::CropMove { .. } => {
                self.crop.set(self.crop_before.get());
            }
            Gesture::Pinch {
                zoom, original_pan, ..
            } => {
                self.zoom.set(zoom);
                self.pan.set(original_pan);
                self.refresh_scroll_metrics();
                self.queue_visible_previews();
            }
            _ => {}
        }
        self.contacts.borrow_mut().clear();
        self.space_pan.set(false);
        self.invalidate_visual();
    }

    pub(crate) fn image_rect(&self) -> Option<Rect> {
        if self.page_mode.get() != PageLayoutMode::Single {
            let index = self.selected_index.get()?;
            let layout = self.multipage_layout();
            let rect = *layout.pages.get(index)?;
            let pan = self.pan.get();
            return Some(Rect::new(
                rect.x + pan.x,
                rect.y + pan.y,
                rect.width,
                rect.height,
            ));
        }
        let geometry = self.single_page_layout()?;
        let viewport = self.viewport_size();
        let pan = self.pan.get();
        Some(Rect::new(
            (viewport.width - geometry.page.width) / 2.0 + pan.x,
            (viewport.height - geometry.page.height) / 2.0 + pan.y,
            geometry.page.width,
            geometry.page.height,
        ))
    }
    fn normalized(&self, point: Point) -> Option<[f64; 2]> {
        let r = self.image_rect()?;
        Some([
            ((point.x - r.x) / r.width).clamp(0.0, 1.0),
            ((point.y - r.y) / r.height).clamp(0.0, 1.0),
        ])
    }
    fn screen(rect: Rect, p: [f64; 2]) -> Point {
        Point::new(rect.x + rect.width * p[0], rect.y + rect.height * p[1])
    }
    fn bounds_rect(rect: Rect, b: Bounds) -> Rect {
        Rect::new(
            rect.x + rect.width * b[0],
            rect.y + rect.height * b[1],
            rect.width * b[2],
            rect.height * b[3],
        )
    }
    fn bounded_pan(&self, pan: Point) -> Point {
        if self.page_mode.get() != PageLayoutMode::Single {
            let previous = self.pan.get();
            let layout = self.multipage_layout();
            let current = self.pan.get();
            let (x, y) = layout.clamp_scroll(
                -pan.x - current.x + previous.x,
                -pan.y - current.y + previous.y,
                self.viewport_size(),
            );
            return Point::new(-x, -y);
        }
        let Some(layout) = self.single_page_layout() else {
            return Point::default();
        };
        let (x, y) = layout.centered_scroll(self.viewport_size());
        Point::new(pan.x.clamp(-x, x), pan.y.clamp(-y, y))
    }
    fn zoom_anchor(&self, point: Point) -> Option<(Rect, Option<usize>)> {
        if self.page_mode.get() == PageLayoutMode::Single {
            return self.image_rect().map(|r| (r, None));
        }
        let layout = self.multipage_layout();
        let pan = self.pan.get();
        let index = layout.nearest(point.x - pan.x, point.y - pan.y)?;
        let rect = layout.pages[index];
        Some((
            Rect::new(rect.x + pan.x, rect.y + pan.y, rect.width, rect.height),
            Some(index),
        ))
    }

    fn zoom_at(&self, value: f64, anchor: [f64; 2], center: Point, page: Option<usize>) {
        self.zoom.set(value.clamp(0.25, 8.0));
        let rect = if let Some(index) = page {
            let pan = self.pan.get();
            self.multipage_layout()
                .pages
                .get(index)
                .map(|r| Rect::new(r.x + pan.x, r.y + pan.y, r.width, r.height))
        } else {
            self.image_rect()
        };
        if let Some(rect) = rect {
            let pan = self.pan.get();
            self.pan.set(self.bounded_pan(Point::new(
                center.x - anchor[0] * rect.width - rect.x + pan.x,
                center.y - anchor[1] * rect.height - rect.y + pan.y,
            )));
        }
        self.refresh_scroll_metrics();
        self.queue_visible_previews();
        self.invalidate_visual();
    }
    fn contact_pair(&self) -> Option<(Point, Point)> {
        let contacts = self.contacts.borrow();
        let mut values = contacts.values();
        Some((values.next()?.point, values.next()?.point))
    }
    fn begin_pinch(&self) {
        let Some((a, b)) = self.contact_pair() else {
            return;
        };
        let center = Point::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
        let Some((rect, page)) = self.zoom_anchor(center) else {
            return;
        };
        if matches!(
            *self.gesture.borrow(),
            Gesture::Corner(_) | Gesture::Edge { .. } | Gesture::CropMove { .. }
        ) {
            self.crop.set(self.crop_before.get());
        }
        *self.gesture.borrow_mut() = Gesture::Pinch {
            distance: (a.x - b.x).hypot(a.y - b.y).max(1.0),
            zoom: self.zoom.get(),
            original_pan: self.pan.get(),
            page,
            anchor: [
                (center.x - rect.x) / rect.width,
                (center.y - rect.y) / rect.height,
            ],
        };
    }
    fn selected_object(&self) -> Option<Annotation> {
        let id = self.selected_annotation.borrow().clone()?;
        self.annotations
            .borrow()
            .iter()
            .find(|a| a.id == id && !a.hidden)
            .cloned()
    }
    fn handles(bounds: Bounds) -> [[f64; 2]; 8] {
        let [x, y, w, h] = bounds;
        [
            [x, y],
            [x + w / 2.0, y],
            [x + w, y],
            [x + w, y + h / 2.0],
            [x + w, y + h],
            [x + w / 2.0, y + h],
            [x, y + h],
            [x, y + h / 2.0],
        ]
    }
    fn hit_annotation(&self, point: Point, normal: [f64; 2], rect: Rect) -> Option<Annotation> {
        self.annotations
            .borrow()
            .iter()
            .rev()
            .filter(|a| !a.hidden)
            .find(|a| {
                if matches!(a.kind.as_str(), "ink" | "line" | "arrow" | "polyline") {
                    let paths = if a.paths.is_empty() {
                        vec![a.points.clone()]
                    } else {
                        a.paths.clone()
                    };
                    paths.iter().any(|path| {
                        path.windows(2).any(|pair| {
                            let p = Self::screen(rect, pair[0]);
                            let q = Self::screen(rect, pair[1]);
                            geometry::segment_distance([point.x, point.y], [p.x, p.y], [q.x, q.y])
                                <= (a.width * rect.width / 2.0 + 8.0)
                        })
                    })
                } else {
                    geometry::contains(a.bounds, normal)
                }
            })
            .cloned()
    }
    fn transformed(annotation: &Annotation, bounds: Bounds) -> Annotation {
        let mut ghost = annotation.clone();
        let from = annotation.bounds;
        ghost.point = ghost.point.map(|p| geometry::map_point(p, from, bounds));
        for p in &mut ghost.points {
            *p = geometry::map_point(*p, from, bounds);
        }
        for path in &mut ghost.paths {
            for p in path {
                *p = geometry::map_point(*p, from, bounds);
            }
        }
        for p in &mut ghost.callout {
            *p = geometry::map_point(*p, from, bounds);
        }
        for quad in &mut ghost.quads {
            for p in quad {
                *p = geometry::map_point(*p, from, bounds);
            }
        }
        ghost.bounds = bounds;
        ghost
    }
    fn polygon_click(&self, kind: String, point: [f64; 2], clicks: i32) {
        let mut finish = false;
        {
            let mut draft = self.polygon.borrow_mut();
            if draft.as_ref().is_none_or(|d| d.kind != kind) {
                *draft = Some(PolygonDraft {
                    kind: kind.clone(),
                    points: Vec::new(),
                    hover: point,
                });
            }
            let current = draft.as_mut().unwrap();
            let first_hit =
                if let (Some(first), Some(rect)) = (current.points.first(), self.image_rect()) {
                    let a = Self::screen(rect, *first);
                    let b = Self::screen(rect, point);
                    (a.x - b.x).hypot(a.y - b.y) < 18.0
                } else {
                    false
                };
            if kind == "polygon" && current.points.len() >= 3 && first_hit {
                finish = true;
            } else {
                if current
                    .points
                    .last()
                    .is_none_or(|p| (p[0] - point[0]).hypot(p[1] - point[1]) > 1e-5)
                    && current.points.len() < 4096
                {
                    current.points.push(point);
                }
                current.hover = point;
                if clicks >= 2 && current.points.len() >= if kind == "polygon" { 3 } else { 2 } {
                    finish = true;
                }
            }
        }
        if finish {
            self.finish_drawing();
        } else {
            self.invalidate_visual();
        }
    }
    fn outline(
        context: &mut DrawingContext,
        points: &[Point],
        closed: bool,
        brush: Option<&Rc<dyn IBrush>>,
        pen: &Rc<dyn IPen>,
    ) {
        if points.is_empty() {
            return;
        }
        let path = StreamGeometry::new();
        {
            let mut build = path.open();
            build.begin_figure(points[0], brush.is_some());
            for point in &points[1..] {
                build.line_to(*point, true);
            }
            build.end_figure(closed);
        }
        context.draw_geometry(brush, Some(pen), &path.upcast());
    }
    fn draw_shape(
        &self,
        context: &mut DrawingContext,
        rect: Rect,
        kind: &str,
        points: &[[f64; 2]],
        ghost: bool,
    ) {
        if points.len() < 2 {
            return;
        }
        let color = if ghost {
            Color::from_rgb(0, 95, 184)
        } else {
            self.ink_color.get()
        };
        let brush: Rc<dyn IBrush> = SolidColorBrush::with_color(color).into();
        let pen: Rc<dyn IPen> = Pen::with_brush(
            Some(brush.clone()),
            if ghost {
                2.0
            } else {
                (self.ink_width.get() * rect.width).max(1.0)
            },
        )
        .into();
        let screen = points
            .iter()
            .map(|p| Self::screen(rect, *p))
            .collect::<Vec<_>>();
        let a = screen[0];
        let b = *screen.last().unwrap();
        let box_ = Rect::new(
            a.x.min(b.x),
            a.y.min(b.y),
            (b.x - a.x).abs().max(1.0),
            (b.y - a.y).abs().max(1.0),
        );
        let fill = self
            .ink_fill
            .borrow()
            .map(|color| -> Rc<dyn IBrush> { SolidColorBrush::with_color(color).into() });
        let state = context.push_opacity(if ghost { 0.75 } else { self.ink_opacity.get() });
        match kind {
            "highlight" => {
                let highlight: Rc<dyn IBrush> =
                    SolidColorBrush::with_color(Color::from_argb(95, 255, 212, 59)).into();
                context.draw_rectangle(
                    Some(&highlight),
                    Some(&pen),
                    box_,
                    0.0,
                    0.0,
                    &ferroui_base::media::BoxShadows::default(),
                );
            }
            "rectangle" | "text-box" | "callout" | "redact" => {
                let black = Brushes::black() as Rc<dyn IBrush>;
                context.draw_rectangle(
                    if kind == "redact" && !ghost {
                        Some(&black)
                    } else {
                        fill.as_ref()
                    },
                    Some(&pen),
                    box_,
                    0.0,
                    0.0,
                    &ferroui_base::media::BoxShadows::default(),
                );
            }
            "ellipse" => context.draw_ellipse(fill.as_ref(), Some(&pen), box_),
            "underline" | "strikeout" | "squiggly" => {
                let y = if kind == "strikeout" {
                    box_.y + box_.height / 2.0
                } else {
                    box_.bottom()
                };
                if kind == "squiggly" {
                    let count = (box_.width / 4.0).ceil().max(2.0) as usize;
                    let zigzag = (0..=count)
                        .map(|i| {
                            Point::new(
                                box_.x + box_.width * i as f64 / count as f64,
                                y + if i % 2 == 0 { -2.0 } else { 2.0 },
                            )
                        })
                        .collect::<Vec<_>>();
                    Self::outline(context, &zigzag, false, None, &pen);
                } else {
                    context.draw_line(&pen, Point::new(box_.x, y), Point::new(box_.right(), y));
                }
            }
            "polygon" => Self::outline(context, &screen, true, fill.as_ref(), &pen),
            _ => {
                Self::outline(context, &screen, false, None, &pen);
                if kind == "arrow" {
                    let angle = (b.y - a.y).atan2(b.x - a.x);
                    let length = 14.0;
                    context.draw_line(
                        &pen,
                        b,
                        Point::new(
                            b.x - length * (angle - 0.45).cos(),
                            b.y - length * (angle - 0.45).sin(),
                        ),
                    );
                    context.draw_line(
                        &pen,
                        b,
                        Point::new(
                            b.x - length * (angle + 0.45).cos(),
                            b.y - length * (angle + 0.45).sin(),
                        ),
                    );
                }
            }
        }
        context.pop(state);
    }
    fn draw_selection(
        &self,
        context: &mut DrawingContext,
        rect: Rect,
        annotation: &Annotation,
        ghost: bool,
    ) {
        let pen = CROP_PEN.with(Rc::clone);
        let frame = Self::bounds_rect(rect, annotation.bounds);
        context.draw_rectangle_outline(&pen, frame, 0.0);
        if ghost {
            self.draw_shape(context, rect, &annotation.kind, &annotation.points, true);
            for path in &annotation.paths {
                self.draw_shape(context, rect, "ink", path, true);
            }
            for quad in &annotation.quads {
                self.draw_shape(context, rect, "polygon", quad, true);
            }
            self.draw_shape(context, rect, "polyline", &annotation.callout, true);
        }
        if !annotation.locked {
            for p in Self::handles(annotation.bounds) {
                let center = Self::screen(rect, p);
                let size = if self.touch_input.get() { 12.0 } else { 8.0 };
                context.draw_rectangle(
                    Some(&(Brushes::white() as Rc<dyn IBrush>)),
                    Some(&pen),
                    Rect::new(center.x - size / 2.0, center.y - size / 2.0, size, size),
                    2.0,
                    2.0,
                    &ferroui_base::media::BoxShadows::default(),
                );
            }
        }
    }
    fn draw_crop(&self, context: &mut DrawingContext, rect: Rect) {
        let points = self.crop.get().map(|p| Self::screen(rect, p));
        let pen = CROP_PEN.with(Rc::clone);
        let grid = GRID_PEN.with(Rc::clone);
        let shade = StreamGeometry::new();
        {
            let mut path = shade.open();
            path.set_fill_rule(FillRule::EvenOdd);
            path.begin_figure(Point::new(rect.x, rect.y), true);
            path.line_to(Point::new(rect.right(), rect.y), true);
            path.line_to(Point::new(rect.right(), rect.bottom()), true);
            path.line_to(Point::new(rect.x, rect.bottom()), true);
            path.end_figure(true);
            path.begin_figure(points[0], true);
            for p in &points[1..] {
                path.line_to(*p, true);
            }
            path.end_figure(true);
        }
        context.draw_geometry(Some(&SHADE.with(Rc::clone)), None, &shade.upcast());
        let lerp =
            |a: Point, b: Point, t: f64| Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
        for i in 0..4 {
            context.draw_line(&pen, points[i], points[(i + 1) % 4]);
        }
        for t in [1.0 / 3.0, 2.0 / 3.0] {
            context.draw_line(
                &grid,
                lerp(points[0], points[1], t),
                lerp(points[3], points[2], t),
            );
            context.draw_line(
                &grid,
                lerp(points[0], points[3], t),
                lerp(points[1], points[2], t),
            );
        }
        for (i, point) in points.iter().enumerate() {
            let radius = if self.is_focused() && self.active_handle.get() == i {
                12.0
            } else {
                9.0
            };
            context.draw_ellipse_at(
                Some(&BLUE.with(Rc::clone)),
                Some(&HANDLE_PEN.with(Rc::clone)),
                *point,
                radius,
                radius,
            );
            let mid = lerp(*point, points[(i + 1) % 4], 0.5);
            let radius = if self.active_handle.get() == i + 4 {
                8.0
            } else {
                5.5
            };
            context.draw_ellipse_at(
                Some(&BLUE.with(Rc::clone)),
                Some(&HANDLE_PEN.with(Rc::clone)),
                mid,
                radius,
                radius,
            );
        }
        let center = Point::new(
            points.iter().map(|p| p.x).sum::<f64>() / 4.0,
            points.iter().map(|p| p.y).sum::<f64>() / 4.0,
        );
        context.draw_ellipse_at(
            Some(&(Brushes::white() as Rc<dyn IBrush>)),
            Some(&pen),
            center,
            12.0,
            12.0,
        );
        context.draw_line(
            &pen,
            Point::new(center.x - 6.0, center.y),
            Point::new(center.x + 6.0, center.y),
        );
        context.draw_line(
            &pen,
            Point::new(center.x, center.y - 6.0),
            Point::new(center.x, center.y + 6.0),
        );
        if let Gesture::Corner(index) = &*self.gesture.borrow() {
            if let Some(bitmap) = self.image.borrow().as_ref() {
                let size = bitmap.size();
                let corner = self.crop.get()[*index];
                let side = 70.0_f64.min(size.width).min(size.height);
                let source = Rect::new(
                    (corner[0] * size.width - side / 2.0).clamp(0.0, size.width - side),
                    (corner[1] * size.height - side / 2.0).clamp(0.0, size.height - side),
                    side,
                    side,
                );
                let detail = Rect::new((self.bounds().width - 136.0).max(12.0), 12.0, 120.0, 120.0);
                context.fill_rectangle(
                    &(Brushes::white() as Rc<dyn IBrush>),
                    detail.inflate(3.0),
                    1.0,
                );
                context.draw_image_with_rects(bitmap.as_ref(), source, detail);
                context.draw_rectangle_outline(&pen, detail, 0.0);
                let marker = Point::new(
                    detail.x + (corner[0] * size.width - source.x) / side * 120.0,
                    detail.y + (corner[1] * size.height - source.y) / side * 120.0,
                );
                context.draw_line(
                    &pen,
                    Point::new(marker.x - 7.0, marker.y),
                    Point::new(marker.x + 7.0, marker.y),
                );
                context.draw_line(
                    &pen,
                    Point::new(marker.x, marker.y - 7.0),
                    Point::new(marker.x, marker.y + 7.0),
                );
            }
        }
    }
}

impl VisualImpl for DocumentCanvas {
    fn on_attached_to_visual_tree(this: &Self, event: &VisualTreeAttachmentEventArgs) {
        Self::parent_on_attached_to_visual_tree(this, event);
        this.attach_scroll_host();
    }

    fn on_detached_from_visual_tree(this: &Self, event: &VisualTreeAttachmentEventArgs) {
        this.detach_scroll_host();
        Self::parent_on_detached_from_visual_tree(this, event);
    }

    fn render(this: &Self, context: &mut DrawingContext) {
        let dark = crate::appearance::snapshot().effective == crate::appearance::ColorScheme::Dark;
        let background = this.theme_brush(
            "SolidBackgroundFillColorSecondaryBrush",
            if dark {
                WORKSPACE_DARK.with(Rc::clone)
            } else {
                WORKSPACE.with(Rc::clone)
            },
        );
        context.fill_rectangle(
            &background,
            Rect::new(0.0, 0.0, this.bounds().width, this.bounds().height),
            0.0,
        );
        let multipage = this.page_mode.get() != PageLayoutMode::Single;
        if multipage {
            this.draw_pages(context, dark);
        }
        let Some(rect) = this.image_rect() else {
            if !multipage {
                this.rendered_pages.set(0);
            }
            let text = FormattedText::new(
                "Preparing page preview…",
                Locale::UNKNOWN,
                FlowDirection::LeftToRight,
                Typeface::default(),
                16.0,
                Some(this.theme_brush(
                    "TextFillColorSecondaryBrush",
                    if dark {
                        TEXT_DARK.with(Rc::clone)
                    } else {
                        TEXT.with(Rc::clone)
                    },
                )),
            );
            context.draw_text(&text, Point::new(24.0, 24.0));
            return;
        };
        if multipage
            && (rect.right() < 0.0
                || rect.bottom() < 0.0
                || rect.x > this.bounds().width
                || rect.y > this.bounds().height)
        {
            return;
        }
        if !multipage {
            this.rendered_pages.set(1);
            context.fill_rectangle(
                &if dark {
                    SHADOW_DARK.with(Rc::clone)
                } else {
                    SHADOW.with(Rc::clone)
                },
                Rect::new(rect.x + 3.0, rect.y + 5.0, rect.width, rect.height),
                1.0,
            );
            context.fill_rectangle(&(Brushes::white() as Rc<dyn IBrush>), rect, 0.0);
            if let Some(bitmap) = this.image.borrow().as_ref() {
                context.draw_image(bitmap.as_ref(), rect);
            }
        }
        if this.tool.borrow().as_str() == "crop" {
            this.draw_crop(context, rect);
            return;
        }
        if this.compare.get() || this.tool.borrow().as_str() == "camera" {
            return;
        }
        let clip = context.push_clip(rect);
        if this.tool.borrow().as_str() == "pdf-object" {
            this.draw_pdf_objects(context, rect);
            context.pop(clip);
            return;
        }
        match &*this.gesture.borrow() {
            Gesture::Drawing { kind, points } => {
                this.draw_shape(context, rect, kind, points, false)
            }
            Gesture::MoveAnnotation { current, .. } | Gesture::ResizeAnnotation { current, .. } => {
                this.draw_selection(context, rect, current, true)
            }
            _ => {
                if let Some(annotation) = this.selected_object() {
                    this.draw_selection(context, rect, &annotation, false);
                }
            }
        }
        if let Some(draft) = this.polygon.borrow().as_ref() {
            let mut points = draft.points.clone();
            points.push(draft.hover);
            this.draw_shape(context, rect, "polyline", &points, false);
            for point in &draft.points {
                context.draw_ellipse_at(
                    Some(&BLUE.with(Rc::clone)),
                    Some(&HANDLE_PEN.with(Rc::clone)),
                    Self::screen(rect, *point),
                    5.0,
                    5.0,
                );
            }
        }
        context.pop(clip);
    }
}

impl InputElementImpl for DocumentCanvas {
    fn as_scrollable(this: &Self) -> Option<&dyn IScrollable> {
        Some(this)
    }

    fn on_pointer_pressed(this: &Self, event: &PointerPressedEventArgs) {
        let touch = event.pointer().type_() == PointerType::Touch;
        let properties = event.get_current_point(Some(this)).properties;
        if !touch && !properties.is_left_button_pressed && !properties.is_middle_button_pressed {
            return;
        }
        let point = event.get_position(Some(this));
        let Some(normal) = this.normalized(point) else {
            return;
        };
        let rect = this.image_rect().unwrap();
        this.touch_input.set(touch);
        if touch {
            this.stop_native_gesture.set(false);
            // Native scrolling receives its pointer release directly. Remove
            // finished contacts here without discarding one still held by its
            // recognizer, which can be upgraded to a two-finger pinch.
            let mut contacts = this.contacts.borrow_mut();
            contacts.retain(|_, contact| {
                contact.pointer.captured().is_some() || Self::native_owns_pointer(&contact.pointer)
            });
            contacts.insert(
                event.pointer().id(),
                TouchContact {
                    pointer: event.pointer().clone(),
                    point,
                },
            );
            drop(contacts);
            if this.contacts.borrow().len() >= 2 {
                this.capture_contacts();
                this.begin_pinch();
                event.prevent_gesture_recognition();
                event.set_handled(true);
                return;
            }
        }
        if this.page_mode.get() != PageLayoutMode::Single
            && !properties.is_middle_button_pressed
            && !this.space_pan.get()
            && this.tool.borrow().as_str() != "pan"
        {
            let pan = this.pan.get();
            let hit = this
                .multipage_layout()
                .hit(point.x - pan.x, point.y - pan.y);
            let page = hit.and_then(|index| this.pages.borrow().get(index).cloned());
            if let Some(page) = page {
                if Some(&page.id) != this.selected.borrow().as_ref() {
                    if touch {
                        *this.gesture.borrow_mut() = Gesture::PageTap {
                            id: page.id,
                            start: point,
                            moved: false,
                        };
                        this.focus();
                    } else {
                        this.preserve_scroll.set(true);
                        crate::dispatch(json!({"type":"select-page","id":page.id}));
                    }
                    event.set_handled(true);
                    return;
                }
                if event.click_count() >= 2 && this.page_mode.get() == PageLayoutMode::Grid {
                    crate::dispatch(json!({"type":"page-layout","value":"single"}));
                    event.set_handled(true);
                    return;
                }
            }
        }
        let tool = this.tool.borrow().clone();
        if tool == "camera" {
            return;
        }
        let inside = point.x >= rect.x
            && point.x <= rect.right()
            && point.y >= rect.y
            && point.y <= rect.bottom();
        let pan = || Gesture::Pan {
            start: point,
            original: this.pan.get(),
        };
        let mut select = None;
        let mut object_command = None;
        let gesture =
            if properties.is_middle_button_pressed || this.space_pan.get() || tool == "pan" {
                pan()
            } else if tool == "pdf-object" {
                let (gesture, command) =
                    this.object_press(point, rect, touch, event.key_modifiers());
                object_command = command;
                gesture
            } else if tool == "crop" {
                let crop = this.crop.get();
                this.crop_before.set(crop);
                let points = crop.map(|p| Self::screen(rect, p));
                let radius = if touch { 30.0 } else { 20.0 };
                let corner = points
                    .iter()
                    .enumerate()
                    .map(|(i, p)| (i, (p.x - point.x).hypot(p.y - point.y)))
                    .min_by(|a, b| a.1.total_cmp(&b.1));
                if let Some((index, _)) = corner.filter(|(_, d)| *d <= radius) {
                    this.active_handle.set(index);
                    Gesture::Corner(index)
                } else {
                    let edge = (0..4)
                        .map(|i| {
                            (
                                i,
                                geometry::segment_distance(
                                    [point.x, point.y],
                                    [points[i].x, points[i].y],
                                    [points[(i + 1) % 4].x, points[(i + 1) % 4].y],
                                ),
                            )
                        })
                        .min_by(|a, b| a.1.total_cmp(&b.1));
                    if let Some((index, _)) =
                        edge.filter(|(_, d)| *d <= if touch { 22.0 } else { 12.0 })
                    {
                        this.active_handle.set(index + 4);
                        Gesture::Edge {
                            index,
                            start: point,
                            original: crop,
                        }
                    } else if geometry::point_in_polygon(normal, &crop) {
                        this.active_handle.set(8);
                        Gesture::CropMove {
                            start: normal,
                            original: crop,
                        }
                    } else {
                        pan()
                    }
                }
            } else if tool == "select" {
                let mut resize = None;
                if let Some(annotation) = this
                    .selected_object()
                    .filter(|a| !a.locked && this.can_edit.get())
                {
                    let handle = Self::handles(annotation.bounds)
                        .iter()
                        .enumerate()
                        .map(|(i, p)| {
                            let p = Self::screen(rect, *p);
                            (i, (p.x - point.x).hypot(p.y - point.y))
                        })
                        .min_by(|a, b| a.1.total_cmp(&b.1));
                    if let Some((handle, _)) =
                        handle.filter(|(_, d)| *d <= if touch { 24.0 } else { 11.0 })
                    {
                        resize = Some(Gesture::ResizeAnnotation {
                            original: annotation.clone(),
                            handle,
                            current: annotation,
                        });
                    }
                }
                if let Some(resize) = resize {
                    resize
                } else if let Some(annotation) = this
                    .hit_annotation(point, normal, rect)
                    .filter(|_| inside && this.can_edit.get())
                {
                    select = Some(Some(annotation.id.clone()));
                    if annotation.locked {
                        Gesture::None
                    } else {
                        Gesture::MoveAnnotation {
                            original: annotation.clone(),
                            start: normal,
                            current: annotation,
                        }
                    }
                } else {
                    select = Some(None);
                    pan()
                }
            } else if !inside || !this.can_edit.get() {
                return;
            } else if matches!(
                tool.as_str(),
                "note" | "text" | "stamp" | "polygon" | "polyline"
            ) {
                Gesture::Tap {
                    kind: tool,
                    point: normal,
                    start: point,
                    moved: false,
                    clicks: event.click_count(),
                }
            } else if matches!(
                tool.as_str(),
                "ink"
                    | "line"
                    | "arrow"
                    | "rectangle"
                    | "ellipse"
                    | "highlight"
                    | "underline"
                    | "strikeout"
                    | "squiggly"
                    | "redact"
                    | "text-box"
                    | "callout"
            ) {
                Gesture::Drawing {
                    kind: tool,
                    points: vec![normal],
                }
            } else {
                pan()
            };
        let object_properties = this.tool.borrow().as_str() == "pdf-object"
            && !touch
            && event.click_count() >= 2
            && matches!(gesture, Gesture::PdfObjects(_));
        let object_isolation = object_properties
            && matches!(&gesture, Gesture::PdfObjects(value)
            if value.objects.len() == 1 && value.objects[0].kind == "form");
        this.object_hover.borrow_mut().take();
        let native_scroll = touch && matches!(gesture, Gesture::Pan { .. });
        *this.gesture.borrow_mut() = if native_scroll {
            Gesture::NativeScroll
        } else {
            gesture
        };
        this.focus();
        if !native_scroll {
            event.pointer().capture(Some(&this.to_ref().upcast()));
            event.prevent_gesture_recognition();
        }
        event.set_handled(true);
        if let Some(id) = select {
            crate::dispatch(json!({"type":"annotation-select","id":id}));
        }
        if let Some(command) = object_command {
            crate::dispatch(command);
        }
        if object_properties {
            crate::command(if object_isolation {
                "pdf-object-isolate"
            } else {
                "pdf-object-properties"
            });
        }
        this.invalidate_visual();
    }

    fn on_pointer_moved(this: &Self, event: &PointerEventArgs) {
        this.cancel_changed_object_view();
        let point = event.get_position(Some(this));
        let Some(normal) = this.normalized(point) else {
            return;
        };
        let rect = this.image_rect().unwrap();
        if event.pointer().type_() == PointerType::Touch {
            let mut contacts = this.contacts.borrow_mut();
            if let Some(value) = contacts.get_mut(&event.pointer().id()) {
                value.point = point;
            }
        }
        if let Some(draft) = this.polygon.borrow_mut().as_mut() {
            draft.hover = normal;
        }
        if matches!(*this.gesture.borrow(), Gesture::None) {
            this.hover_pdf_objects(point, rect, event.key_modifiers());
        }
        match &mut *this.gesture.borrow_mut() {
            Gesture::Corner(index) => {
                let mut crop = this.crop.get();
                crop[*index] = normal;
                if geometry::valid_crop(&crop) {
                    this.crop.set(crop);
                }
            }
            Gesture::Edge {
                index,
                start,
                original,
            } => {
                let a = Self::screen(rect, original[*index]);
                let b = Self::screen(rect, original[(*index + 1) % 4]);
                let length = (b.x - a.x).hypot(b.y - a.y).max(1.0);
                let n = [-(b.y - a.y) / length, (b.x - a.x) / length];
                let distance = (point.x - start.x) * n[0] + (point.y - start.y) * n[1];
                this.crop.set(geometry::translated_crop(
                    *original,
                    &[*index, (*index + 1) % 4],
                    [distance * n[0] / rect.width, distance * n[1] / rect.height],
                ));
            }
            Gesture::CropMove { start, original } => this.crop.set(geometry::translated_crop(
                *original,
                &[0, 1, 2, 3],
                [normal[0] - start[0], normal[1] - start[1]],
            )),
            Gesture::Pan { start, original } => this.move_pan(Point::new(
                original.x + point.x - start.x,
                original.y + point.y - start.y,
            )),
            Gesture::PageTap { start, moved, .. } => {
                if (point.x - start.x).hypot(point.y - start.y) > 6.0 {
                    *moved = true;
                }
                // The parent recognizer takes over a drag and cancels this
                // pending tap through capture-lost. It alone supplies inertia.
            }
            Gesture::Pinch {
                distance,
                zoom,
                anchor,
                page,
                ..
            } => {
                if let Some((a, b)) = this.contact_pair() {
                    this.zoom_at(
                        *zoom * (a.x - b.x).hypot(a.y - b.y) / *distance,
                        *anchor,
                        Point::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0),
                        *page,
                    );
                }
            }
            Gesture::Tap { start, moved, .. } => {
                if (point.x - start.x).hypot(point.y - start.y) > 12.0 {
                    *moved = true;
                }
            }
            Gesture::PdfMarquee(marquee) => {
                marquee.current = this.object_point(point).unwrap_or(normal);
                marquee.moved |= ((marquee.current[0] - marquee.start[0]) * rect.width)
                    .hypot((marquee.current[1] - marquee.start[1]) * rect.height)
                    > 4.0;
            }
            Gesture::PdfObjectTap(tap) => {
                if (point.x - tap.start.x).hypot(point.y - tap.start.y) > 12.0 {
                    tap.moved = true;
                }
            }
            Gesture::PdfNode(node) => {
                let current = this.object_point(point).unwrap_or(normal);
                node.update(current, event.key_modifiers().contains(KeyModifiers::SHIFT));
            }
            Gesture::Drawing { kind, points } => {
                let mut target = normal;
                if event.key_modifiers().contains(KeyModifiers::SHIFT) && kind != "ink" {
                    let a = points[0];
                    let dx = (normal[0] - a[0]) * rect.width;
                    let dy = (normal[1] - a[1]) * rect.height;
                    if matches!(kind.as_str(), "line" | "arrow") {
                        let angle = (dy.atan2(dx) / (std::f64::consts::PI / 4.0)).round()
                            * (std::f64::consts::PI / 4.0);
                        let length = dx.hypot(dy);
                        target = [
                            (a[0] + length * angle.cos() / rect.width).clamp(0.0, 1.0),
                            (a[1] + length * angle.sin() / rect.height).clamp(0.0, 1.0),
                        ];
                    } else {
                        let side = dx.abs().max(dy.abs());
                        target = [
                            (a[0] + side * dx.signum() / rect.width).clamp(0.0, 1.0),
                            (a[1] + side * dy.signum() / rect.height).clamp(0.0, 1.0),
                        ];
                    }
                }
                if kind != "ink" && points.len() > 1 {
                    points.pop();
                }
                let far = points.last().is_none_or(|last| {
                    ((last[0] - target[0]) * rect.width).hypot((last[1] - target[1]) * rect.height)
                        > 0.75
                });
                if points.len() < 16_384 && far {
                    points.push(target);
                }
            }
            Gesture::MoveAnnotation {
                original,
                start,
                current,
            } => {
                let bounds = geometry::move_bounds(
                    original.bounds,
                    [normal[0] - start[0], normal[1] - start[1]],
                );
                *current = Self::transformed(original, bounds);
            }
            Gesture::ResizeAnnotation {
                original,
                handle,
                current,
            } => {
                let bounds = geometry::resize_bounds(original.bounds, *handle, normal);
                *current = Self::transformed(original, bounds);
            }
            Gesture::PdfObjects(manipulation) => {
                let current = this.object_point(point).unwrap_or(normal);
                if ((current[0] - manipulation.start[0]) * rect.width)
                    .hypot((current[1] - manipulation.start[1]) * rect.height)
                    > 4.0
                {
                    manipulation.moved = true;
                }
                let keep_aspect = this.pdf_objects.borrow().keep_aspect
                    || event.key_modifiers().contains(KeyModifiers::SHIFT);
                manipulation.current = if !manipulation.moved {
                    manipulation.original
                } else if let Some(handle) = manipulation.handle {
                    // The touch target is larger than the visible handle. Keep
                    // the grab offset so the first movement never makes an
                    // object jump to the pointer's initial off-center press.
                    let anchor = Self::handles(manipulation.original)[handle];
                    crate::pdf_object_geometry::resized(
                        manipulation.original,
                        handle,
                        [
                            anchor[0] + current[0] - manipulation.start[0],
                            anchor[1] + current[1] - manipulation.start[1],
                        ],
                        keep_aspect,
                    )
                } else {
                    let mut delta = [
                        current[0] - manipulation.start[0],
                        current[1] - manipulation.start[1],
                    ];
                    if event.key_modifiers().contains(KeyModifiers::SHIFT) {
                        if (delta[0] * rect.width).abs() >= (delta[1] * rect.height).abs() {
                            delta[1] = 0.0;
                        } else {
                            delta[0] = 0.0;
                        }
                    }
                    crate::pdf_object_geometry::moved(manipulation.original, delta)
                };
                this.snap_object_move(manipulation, event.key_modifiers());
            }
            Gesture::None | Gesture::NativeScroll => {}
        }
        event.set_handled(true);
        this.invalidate_visual();
    }

    fn on_pointer_released(this: &Self, event: &PointerReleasedEventArgs) {
        this.contacts.borrow_mut().remove(&event.pointer().id());
        let gesture = std::mem::take(&mut *this.gesture.borrow_mut());
        this.releasing.set(true);
        event.pointer().capture(None);
        this.releasing.set(false);
        match gesture {
            Gesture::Corner(_) | Gesture::Edge { .. } | Gesture::CropMove { .. } => {
                crate::dispatch(json!({"type":"crop-change","points":this.crop.get()}))
            }
            Gesture::Pinch { .. } => {
                let remaining = this
                    .contacts
                    .borrow()
                    .values()
                    .next()
                    .map(|contact| contact.point);
                if let Some(start) = remaining {
                    *this.gesture.borrow_mut() = Gesture::Pan {
                        start,
                        original: this.pan.get(),
                    };
                }
                crate::dispatch(json!({"type":"zoom","value":this.zoom.get()}));
            }
            Gesture::PageTap { id, moved, .. } => {
                if !moved {
                    this.preserve_scroll.set(true);
                    crate::dispatch(json!({"type":"select-page","id":id}));
                }
            }
            Gesture::Tap {
                kind,
                point,
                moved,
                clicks,
                ..
            } => {
                if !moved {
                    if matches!(kind.as_str(), "polygon" | "polyline") {
                        this.polygon_click(kind, point, clicks);
                    } else {
                        crate::dispatch(json!({"type":"annotate","kind":kind,"point":point}));
                    }
                }
            }
            Gesture::Drawing { kind, points } => {
                if points.len() >= 2 {
                    let a = points[0];
                    let b = *points.last().unwrap();
                    let area = (a[0] - b[0]).abs() * (a[1] - b[1]).abs();
                    let line = matches!(kind.as_str(), "ink" | "line" | "arrow");
                    if line || area > 0.00001 {
                        crate::dispatch(json!({"type":"annotate","kind":kind,"points":points}));
                    }
                }
            }
            Gesture::MoveAnnotation {
                original, current, ..
            } => {
                let delta = [
                    current.bounds[0] - original.bounds[0],
                    current.bounds[1] - original.bounds[1],
                ];
                if delta[0].abs() + delta[1].abs() > 1e-7 {
                    crate::dispatch(
                        json!({"type":"annotation-move","id":original.id,"delta":delta}),
                    );
                }
            }
            Gesture::ResizeAnnotation {
                original, current, ..
            } => {
                if current.bounds != original.bounds {
                    crate::dispatch(
                        json!({"type":"annotation-resize","id":original.id,"bounds":current.bounds}),
                    );
                }
            }
            Gesture::PdfMarquee(marquee) => {
                if let Some(command) = this.finish_marquee(&marquee) {
                    crate::dispatch(command);
                }
            }
            Gesture::PdfObjects(manipulation) => {
                let valid = manipulation.keeps_capture(&this.pdf_objects.borrow())
                    && pdf_object_view::same_view(manipulation.view, this.image_rect());
                if !manipulation.moved && valid {
                    if let Some(id) = &manipulation.toggle_id {
                        crate::dispatch(
                            json!({"type":"pdf-object-select","id":id,"additive":true,"objectRevision":manipulation.revision,
                                "sourceId":manipulation.source_id,"pageIndex":manipulation.page_index,
                                "selectionRevision":manipulation.selection_revision}),
                        );
                    }
                }
                if (manipulation.toggle_id.is_none() || manipulation.moved)
                    && manipulation
                        .current
                        .iter()
                        .zip(manipulation.original)
                        .any(|(a, b)| (a - b).abs() > 1e-7)
                    && valid
                {
                    crate::dispatch(manipulation.command());
                }
            }
            Gesture::PdfObjectTap(tap) => {
                if !tap.moved
                    && tap.keeps_capture(&this.pdf_objects.borrow())
                    && pdf_object_view::same_view(tap.view, this.image_rect())
                {
                    crate::dispatch(tap.command());
                }
            }
            Gesture::PdfNode(node) => {
                if node.changed()
                    && node.keeps_capture(&this.pdf_objects.borrow(), this.image_rect())
                {
                    crate::dispatch(node.command());
                }
            }
            Gesture::None | Gesture::Pan { .. } | Gesture::NativeScroll => {}
        }
        if !this.native_gesture_active.get() && this.contacts.borrow().is_empty() {
            this.stop_native_gesture.set(false);
        }
        event.set_handled(true);
        this.invalidate_visual();
    }
    fn on_pointer_capture_lost(this: &Self, event: &PointerCaptureLostEventArgs) {
        if this.releasing.get() {
            return;
        }
        if !Self::native_owns_pointer(event.pointer()) {
            this.contacts.borrow_mut().remove(&event.pointer().id());
        }
        let canceled = std::mem::take(&mut *this.gesture.borrow_mut());
        this.space_pan.set(false);
        if matches!(
            canceled,
            Gesture::Corner(_) | Gesture::Edge { .. } | Gesture::CropMove { .. }
        ) {
            let crop = this.crop_before.get();
            this.crop.set(crop);
            crate::dispatch(json!({"type":"crop-change","points":crop}));
        }
        if !this.native_gesture_active.get() && this.contacts.borrow().is_empty() {
            this.stop_native_gesture.set(false);
        }
        this.invalidate_visual();
    }
    fn on_pointer_wheel_changed(this: &Self, event: &PointerWheelEventArgs) {
        if event
            .key_modifiers()
            .intersects(KeyModifiers::CONTROL | KeyModifiers::META)
        {
            this.cancel_object_gesture();
            let point = event.get_position(Some(this));
            if let Some((rect, page)) = this.zoom_anchor(point) {
                let anchor = [
                    (point.x - rect.x) / rect.width,
                    (point.y - rect.y) / rect.height,
                ];
                let zoom = (this.zoom.get() * (event.delta().y * 0.15).exp()).clamp(0.25, 8.0);
                this.zoom_at(zoom, anchor, point, page);
                crate::dispatch(json!({"type":"zoom","value":zoom}));
            }
            event.set_handled(true);
        }
        // Ordinary wheel/trackpad input and Shift-wheel bubble to the native
        // ScrollContentPresenter, sharing its real offset and scrollbars.
    }
    fn on_key_down(this: &Self, event: &KeyEventArgs) {
        if this.object_key(event) {
            event.set_handled(true);
            return;
        }
        if event.key == Key::Escape && crate::handle_escape() {
            event.set_handled(true);
            return;
        }
        let tool = this.tool.borrow().clone();
        if tool == "crop" {
            let index = this.active_handle.get();
            let mut crop = this.crop.get();
            let pixel = this.image.borrow().as_ref().map(|image| image.size());
            let amount = if event.key_modifiers.contains(KeyModifiers::SHIFT) {
                10.0
            } else {
                1.0
            };
            let dx = amount / pixel.map_or(1000.0, |size| size.width);
            let dy = amount / pixel.map_or(1000.0, |size| size.height);
            let delta = match event.key {
                Key::Left => [-dx, 0.0],
                Key::Right => [dx, 0.0],
                Key::Up => [0.0, -dy],
                Key::Down => [0.0, dy],
                Key::Space => {
                    this.active_handle.set((index + 1) % 9);
                    this.invalidate_visual();
                    event.set_handled(true);
                    return;
                }
                Key::Enter => {
                    crate::apply_crop();
                    event.set_handled(true);
                    return;
                }
                Key::Escape => {
                    crate::command("crop-cancel");
                    event.set_handled(true);
                    return;
                }
                _ => return,
            };
            if index < 4 {
                crop[index] = [
                    (crop[index][0] + delta[0]).clamp(0.0, 1.0),
                    (crop[index][1] + delta[1]).clamp(0.0, 1.0),
                ];
            } else if index < 8 {
                crop = geometry::translated_crop(crop, &[index - 4, (index - 3) % 4], delta);
            } else {
                crop = geometry::translated_crop(crop, &[0, 1, 2, 3], delta);
            }
            if geometry::valid_crop(&crop) {
                this.crop.set(crop);
                this.invalidate_visual();
                crate::dispatch(json!({"type":"crop-change","points":crop}));
            }
            event.set_handled(true);
            return;
        }
        if event.key == Key::Escape {
            this.cancel_drawing();
            crate::dispatch(json!({"type":"annotation-select","id":null}));
            event.set_handled(true);
            return;
        }
        if event.key == Key::Enter && this.polygon.borrow().is_some() {
            this.finish_drawing();
            event.set_handled(true);
            return;
        }
        if matches!(
            event.key,
            Key::PageDown | Key::PageUp | Key::Home | Key::End
        ) {
            if this.page_mode.get() != PageLayoutMode::Single {
                // Reading position is independent of the selected editing
                // page. Let the native viewer page through its current
                // viewport instead of jumping from a stale page selection.
                // Its descendant key handler covers PageUp/PageDown; use its
                // existing native operations for Home/End.
                if matches!(event.key, Key::Home | Key::End) {
                    if let Some(viewer) =
                        this.find_ancestor_of_type::<ferroui_controls::ScrollViewer>(false)
                    {
                        if event.key == Key::Home {
                            viewer.scroll_to_home();
                        } else {
                            viewer.scroll_to_end();
                        }
                        event.set_handled(true);
                    }
                }
                return;
            }
            let pages = this.pages.borrow();
            let current = this.selected_index.get().unwrap_or(0);
            let index = match event.key {
                Key::PageDown => (current + 1).min(pages.len().saturating_sub(1)),
                Key::PageUp => current.saturating_sub(1),
                Key::End => pages.len().saturating_sub(1),
                _ => 0,
            };
            let id = pages.get(index).map(|p| p.id.clone());
            drop(pages);
            if let Some(id) = id {
                crate::dispatch(json!({"type":"select-page","id":id}));
            }
            event.set_handled(true);
            return;
        }
        if event.key == Key::Space {
            this.space_pan.set(true);
            event.set_handled(true);
            return;
        }
        if let Some(annotation) = this
            .selected_object()
            .filter(|a| !a.locked && this.can_edit.get())
        {
            if event.key == Key::Delete || event.key == Key::Back {
                crate::dispatch(json!({"type":"annotation-delete","id":annotation.id}));
                event.set_handled(true);
                return;
            }
            let step = if event.key_modifiers.contains(KeyModifiers::SHIFT) {
                0.01
            } else {
                0.001
            };
            let delta = match event.key {
                Key::Left => [-step, 0.0],
                Key::Right => [step, 0.0],
                Key::Up => [0.0, -step],
                Key::Down => [0.0, step],
                _ => return,
            };
            crate::dispatch(json!({"type":"annotation-move","id":annotation.id,"delta":delta}));
            event.set_handled(true);
        }
    }
    fn on_key_up(this: &Self, event: &KeyEventArgs) {
        if event.key == Key::Space {
            this.space_pan.set(false);
            event.set_handled(true);
        }
    }
}
