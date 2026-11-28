//! Retained FerroUI canvas with image-space crop handles, annotations, pan and zoom.

use crate::state::UiSnapshot;
use ferroui_base::input::{
    InputElementImpl, Key, KeyEventArgs, KeyModifiers, PointerCaptureLostEventArgs,
    PointerEventArgs, PointerPressedEventArgs, PointerReleasedEventArgs, PointerWheelEventArgs,
};
use ferroui_base::interactivity::InteractiveImpl;
use ferroui_base::layout::LayoutableImpl;
use ferroui_base::media::imaging::Bitmap;
use ferroui_base::media::{
    Brushes, Color, DrawingContext, FlowDirection, FormattedText, IBrush, IPen, Pen,
    SolidColorBrush, Typeface,
};
use ferroui_base::utilities::Locale;
use ferroui_base::{
    ferro_class, ferro_class_info, ferro_impl_classes, instantiate, FerroObjectImpl, Point, Rect,
    Ref, StyledElementImpl, Visual, VisualImpl,
};
use ferroui_controls::{Control, ControlImpl};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const FULL_CROP: [[f64; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

fn valid_crop(points: &[[f64; 2]; 4]) -> bool {
    (0..4).all(|i| {
        let a = points[i];
        let b = points[(i + 1) % 4];
        let c = points[(i + 2) % 4];
        let cross = (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]);
        cross > 0.0001 && (b[0] - a[0]).hypot(b[1] - a[1]) > 0.008
    })
}

#[derive(Default)]
enum Gesture {
    #[default]
    None,
    Corner(usize),
    Pan {
        start: Point,
        original: Point,
    },
    Annotation {
        kind: String,
        points: Vec<[f64; 2]>,
    },
}

ferroui_base::ferro_thread_local! {
    static WORKSPACE: Rc<dyn IBrush> = SolidColorBrush::with_color(Color::from_rgb(231, 234, 239)).into();
    static SHADOW: Rc<dyn IBrush> = SolidColorBrush::with_color(Color::from_argb(32, 24, 36, 52)).into();
    static TEXT: Rc<dyn IBrush> = SolidColorBrush::with_color(Color::from_rgb(101, 113, 129)).into();
    static BLUE: Rc<dyn IBrush> = SolidColorBrush::with_color(Color::from_rgb(20, 94, 203)).into();
    static CROP_PEN: Rc<dyn IPen> = Pen::with_brush(Some(BLUE.with(Rc::clone)), 2.0).into();
    static GRID_PEN: Rc<dyn IPen> = Pen::with_brush(Some(SolidColorBrush::with_color(Color::from_argb(125, 255, 255, 255)).into()), 1.0).into();
    static HANDLE_PEN: Rc<dyn IPen> = Pen::with_brush(Some(Brushes::white()), 2.0).into();
    static HIGHLIGHT: Rc<dyn IBrush> = SolidColorBrush::with_color(Color::from_argb(100, 255, 215, 0)).into();
}

#[repr(C)]
pub struct DocumentCanvas {
    base: Control,
    image: RefCell<Option<Rc<Bitmap>>>,
    crop: Cell<[[f64; 2]; 4]>,
    tool: RefCell<String>,
    zoom: Cell<f64>,
    pan: Cell<Point>,
    gesture: RefCell<Gesture>,
    selected: RefCell<Option<String>>,
    active_corner: Cell<usize>,
    ink_color: Cell<Color>,
}

ferro_class!(DocumentCanvas: Control);
ferro_class_info!(DocumentCanvas {
    new: DocumentCanvas::new
});
ferro_impl_classes!(DocumentCanvas: FerroObjectImpl, StyledElementImpl, LayoutableImpl,
    InteractiveImpl, ControlImpl);

impl ferroui_view::ViewClass for DocumentCanvas {
    fn create() -> Ref<Self> {
        Self::new()
    }
}

impl DocumentCanvas {
    fn static_constructor() {
        Visual::affects_render::<Self>(&[Visual::bounds_property().as_property()]);
    }

    pub fn new() -> Ref<Self> {
        let this = instantiate(Self {
            base: Control::construct(),
            image: RefCell::new(None),
            crop: Cell::new(FULL_CROP),
            tool: RefCell::new("select".into()),
            zoom: Cell::new(1.0),
            pan: Cell::new(Point::default()),
            gesture: RefCell::new(Gesture::None),
            selected: RefCell::new(None),
            active_corner: Cell::new(0),
            ink_color: Cell::new(Color::from_rgb(26, 26, 26)),
        });
        this.set_clip_to_bounds(true);
        this.set_focusable(true);
        crate::CANVAS.with(|slot| *slot.borrow_mut() = Some(this.downgrade()));
        this.set_scene(&crate::snapshot());
        this
    }

    pub fn set_scene(&self, state: &UiSnapshot) {
        let was_camera = self.tool.borrow().as_str() == "camera";
        if was_camera != state.camera_open {
            self.image.borrow_mut().take();
        }
        if *self.selected.borrow() != state.selected_id {
            if !state.camera_open {
                self.image.borrow_mut().take();
            }
            self.pan.set(Point::default());
            *self.selected.borrow_mut() = state.selected_id.clone();
            *self.gesture.borrow_mut() = Gesture::None;
        }
        self.crop.set(
            state
                .crop
                .unwrap_or(FULL_CROP)
                .map(|p| [p[0].clamp(0.0, 1.0), p[1].clamp(0.0, 1.0)]),
        );
        *self.tool.borrow_mut() = if state.camera_open {
            "camera".into()
        } else {
            state.tool.clone()
        };
        let zoom = if state.zoom.is_finite() {
            state.zoom.clamp(0.25, 8.0)
        } else {
            1.0
        };
        self.zoom.set(zoom);
        if zoom == 1.0 {
            self.pan.set(Point::default());
        } else {
            self.pan.set(self.bounded_pan(self.pan.get()));
        }
        if let Ok(color) = Color::parse(&state.annotation_color) {
            self.ink_color.set(color);
        }
        self.invalidate_visual();
    }

    pub fn set_image(&self, bitmap: Rc<Bitmap>) {
        *self.image.borrow_mut() = Some(bitmap);
        self.invalidate_visual();
    }

    pub fn clear_image(&self) {
        self.image.borrow_mut().take();
        self.invalidate_visual();
    }

    pub fn crop(&self) -> [[f64; 2]; 4] {
        self.crop.get()
    }

    fn image_rect(&self) -> Option<Rect> {
        let size = self.image.borrow().as_ref()?.size();
        let bounds = self.bounds();
        let fit = ((bounds.width - 48.0).max(1.0) / size.width)
            .min((bounds.height - 48.0).max(1.0) / size.height);
        let w = size.width * fit * self.zoom.get();
        let h = size.height * fit * self.zoom.get();
        let pan = self.pan.get();
        Some(Rect::new(
            (bounds.width - w) / 2.0 + pan.x,
            (bounds.height - h) / 2.0 + pan.y,
            w,
            h,
        ))
    }

    fn normalized(&self, p: Point) -> Option<[f64; 2]> {
        let rect = self.image_rect()?;
        Some([
            ((p.x - rect.x) / rect.width).clamp(0.0, 1.0),
            ((p.y - rect.y) / rect.height).clamp(0.0, 1.0),
        ])
    }

    fn screen(rect: Rect, p: [f64; 2]) -> Point {
        Point::new(rect.x + rect.width * p[0], rect.y + rect.height * p[1])
    }

    fn bounded_pan(&self, pan: Point) -> Point {
        let Some(rect) = self.image_rect() else {
            return Point::default();
        };
        let bx = ((rect.width - self.bounds().width) / 2.0 + 48.0).max(0.0);
        let by = ((rect.height - self.bounds().height) / 2.0 + 48.0).max(0.0);
        Point::new(pan.x.clamp(-bx, bx), pan.y.clamp(-by, by))
    }
}

impl VisualImpl for DocumentCanvas {
    fn render(this: &Self, context: &mut DrawingContext) {
        context.fill_rectangle(
            &WORKSPACE.with(Rc::clone),
            Rect::new(0.0, 0.0, this.bounds().width, this.bounds().height),
            0.0,
        );
        let Some(rect) = this.image_rect() else {
            let text = FormattedText::new(
                "Preparing page preview…",
                Locale::UNKNOWN,
                FlowDirection::LeftToRight,
                Typeface::default(),
                17.0,
                Some(TEXT.with(Rc::clone)),
            );
            context.draw_text(&text, Point::new(28.0, 28.0));
            return;
        };
        context.fill_rectangle(
            &SHADOW.with(Rc::clone),
            Rect::new(rect.x + 3.0, rect.y + 5.0, rect.width, rect.height),
            1.0,
        );
        context.fill_rectangle(&(Brushes::white() as Rc<dyn IBrush>), rect, 0.0);
        if let Some(bitmap) = this.image.borrow().as_ref() {
            context.draw_image(bitmap.as_ref(), rect);
        }

        if this.tool.borrow().as_str() == "crop" {
            let points = this.crop.get().map(|p| Self::screen(rect, p));
            let pen = CROP_PEN.with(Rc::clone);
            let grid = GRID_PEN.with(Rc::clone);
            for i in 0..4 {
                context.draw_line(&pen, points[i], points[(i + 1) % 4]);
            }
            let interpolate = |a: Point, b: Point, t: f64| {
                Point::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
            };
            for t in [1.0 / 3.0, 2.0 / 3.0] {
                context.draw_line(
                    &grid,
                    interpolate(points[0], points[1], t),
                    interpolate(points[3], points[2], t),
                );
                context.draw_line(
                    &grid,
                    interpolate(points[0], points[3], t),
                    interpolate(points[1], points[2], t),
                );
            }
            for (index, point) in points.into_iter().enumerate() {
                let radius = if this.is_focused() && index == this.active_corner.get() {
                    10.5
                } else {
                    8.0
                };
                context.draw_ellipse_at(
                    Some(&BLUE.with(Rc::clone)),
                    Some(&HANDLE_PEN.with(Rc::clone)),
                    point,
                    radius,
                    radius,
                );
            }
            if let Gesture::Corner(index) = &*this.gesture.borrow() {
                if let Some(bitmap) = this.image.borrow().as_ref() {
                    let size = bitmap.size();
                    let corner = this.crop.get()[*index];
                    let side = 70.0_f64.min(size.width).min(size.height);
                    let source = Rect::new(
                        (corner[0] * size.width - side / 2.0).clamp(0.0, size.width - side),
                        (corner[1] * size.height - side / 2.0).clamp(0.0, size.height - side),
                        side,
                        side,
                    );
                    let detail =
                        Rect::new((this.bounds().width - 136.0).max(12.0), 12.0, 120.0, 120.0);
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
        if let Gesture::Annotation { kind, points } = &*this.gesture.borrow() {
            if kind == "ink" {
                let pen: Rc<dyn IPen> = Pen::with_brush(
                    Some(SolidColorBrush::with_color(this.ink_color.get()).into()),
                    rect.width * 0.003,
                )
                .into();
                for pair in points.windows(2) {
                    context.draw_line(
                        &pen,
                        Self::screen(rect, pair[0]),
                        Self::screen(rect, pair[1]),
                    );
                }
            } else if let (Some(first), Some(last)) = (points.first(), points.last()) {
                let a = Self::screen(rect, *first);
                let b = Self::screen(rect, *last);
                let brush = if kind == "redact" {
                    Brushes::black() as Rc<dyn IBrush>
                } else {
                    HIGHLIGHT.with(Rc::clone)
                };
                context.fill_rectangle(
                    &brush,
                    Rect::new(
                        a.x.min(b.x),
                        a.y.min(b.y),
                        (a.x - b.x).abs(),
                        (a.y - b.y).abs(),
                    ),
                    0.0,
                );
            }
        }
    }
}

impl InputElementImpl for DocumentCanvas {
    fn on_pointer_pressed(this: &Self, event: &PointerPressedEventArgs) {
        if !event
            .get_current_point(Some(this))
            .properties
            .is_left_button_pressed
        {
            return;
        }
        let point = event.get_position(Some(this));
        let Some(normal) = this.normalized(point) else {
            return;
        };
        let tool = this.tool.borrow().clone();
        if matches!(tool.as_str(), "text" | "ink" | "redact" | "highlight") {
            let rect = this.image_rect().unwrap();
            if point.x < rect.x
                || point.x > rect.right()
                || point.y < rect.y
                || point.y > rect.bottom()
            {
                return;
            }
        }
        let gesture = match tool.as_str() {
            "crop" => {
                let rect = this.image_rect().unwrap();
                let corner = this
                    .crop
                    .get()
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        let p = Self::screen(rect, *p);
                        (i, (p.x - point.x).hypot(p.y - point.y))
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1));
                if let Some((i, _)) = corner.filter(|(_, d)| *d <= 36.0) {
                    this.active_corner.set(i);
                    Gesture::Corner(i)
                } else {
                    return;
                }
            }
            "text" => {
                crate::dispatch(
                    serde_json::json!({"type":"annotate","kind":"text","point":normal}),
                );
                event.set_handled(true);
                return;
            }
            "ink" | "redact" | "highlight" => Gesture::Annotation {
                kind: tool,
                points: vec![normal],
            },
            "camera" => return,
            _ => Gesture::Pan {
                start: point,
                original: this.pan.get(),
            },
        };
        *this.gesture.borrow_mut() = gesture;
        this.focus();
        event.pointer().capture(Some(&this.to_ref().upcast()));
        event.prevent_gesture_recognition();
        event.set_handled(true);
    }

    fn on_pointer_moved(this: &Self, event: &PointerEventArgs) {
        let p = event.get_position(Some(this));
        let Some(normal) = this.normalized(p) else {
            return;
        };
        match &mut *this.gesture.borrow_mut() {
            Gesture::Corner(i) => {
                let mut crop = this.crop.get();
                crop[*i] = normal;
                if valid_crop(&crop) {
                    this.crop.set(crop);
                }
            }
            Gesture::Pan { start, original } => {
                this.pan.set(this.bounded_pan(Point::new(
                    original.x + p.x - start.x,
                    original.y + p.y - start.y,
                )));
            }
            Gesture::Annotation { kind, points } => {
                if kind != "ink" && points.len() > 1 {
                    points.pop();
                }
                if points.len() < 16_384 {
                    points.push(normal);
                }
            }
            Gesture::None => return,
        }
        event.set_handled(true);
        this.invalidate_visual();
    }

    fn on_pointer_released(this: &Self, event: &PointerReleasedEventArgs) {
        let gesture = std::mem::take(&mut *this.gesture.borrow_mut());
        match gesture {
            Gesture::Corner(_) => {
                crate::dispatch(serde_json::json!({"type":"crop-change","points":this.crop.get()}))
            }
            Gesture::Annotation { kind, points } => {
                crate::dispatch(serde_json::json!({"type":"annotate","kind":kind,"points":points}));
            }
            Gesture::None => return,
            Gesture::Pan { .. } => {}
        }
        event.pointer().capture(None);
        event.set_handled(true);
        this.invalidate_visual();
    }

    fn on_pointer_capture_lost(this: &Self, _: &PointerCaptureLostEventArgs) {
        *this.gesture.borrow_mut() = Gesture::None;
        this.invalidate_visual();
    }

    fn on_pointer_wheel_changed(this: &Self, event: &PointerWheelEventArgs) {
        if event.key_modifiers().contains(KeyModifiers::CONTROL) {
            let value = (this.zoom.get() * (event.delta().y * 0.15).exp()).clamp(0.25, 8.0);
            crate::dispatch(serde_json::json!({"type":"zoom","value":value}));
        } else {
            let pan = this.pan.get();
            this.pan.set(this.bounded_pan(Point::new(
                pan.x + event.delta().x * 32.0,
                pan.y + event.delta().y * 32.0,
            )));
            this.invalidate_visual();
        }
        event.set_handled(true);
    }

    fn on_key_down(this: &Self, event: &KeyEventArgs) {
        if this.tool.borrow().as_str() != "crop" {
            return;
        }
        let mut crop = this.crop.get();
        let index = this.active_corner.get();
        let step = if event.key_modifiers.contains(KeyModifiers::SHIFT) {
            0.01
        } else {
            0.001
        };
        match event.key {
            Key::Left => crop[index][0] -= step,
            Key::Right => crop[index][0] += step,
            Key::Up => crop[index][1] -= step,
            Key::Down => crop[index][1] += step,
            Key::Space => {
                this.active_corner.set((index + 1) % 4);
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
        }
        crop[index] = crop[index].map(|v| v.clamp(0.0, 1.0));
        if valid_crop(&crop) {
            this.crop.set(crop);
            this.invalidate_visual();
            crate::dispatch(serde_json::json!({"type":"crop-change","points":crop}));
        }
        event.set_handled(true);
    }
}
