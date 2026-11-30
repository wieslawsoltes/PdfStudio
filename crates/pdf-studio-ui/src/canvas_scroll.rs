//! Native scrolling adapter for the viewport-sized, virtual document canvas.
//!
//! ScrollContentPresenter owns wheel, scrollbars, touch velocity and inertia.
//! The canvas owns only geometry, clipping and deliberate editing captures.

use super::*;
use ferroui_base::input::{InputElement, ScrollGestureEventArgs};
use ferroui_base::interactivity::RoutingStrategies;
use ferroui_controls::ScrollViewer;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct ScrollMetrics {
    pub extent: Size,
    pub viewport: Size,
    pub offset: Vector,
}

impl DocumentCanvas {
    fn publish_reading_position(&self) {
        use crate::page_layout::ReadingPosition;
        let total = self.pages.borrow().len();
        let position = if self.page_mode.get() == PageLayoutMode::Single {
            ReadingPosition::selected(self.selected_index.get(), total)
        } else {
            let layout = self.multipage_layout();
            let view = self.viewport_size();
            let pan = self.pan.get();
            let visible = layout.visible(PageRect {
                x: -pan.x,
                y: -pan.y,
                width: view.width,
                height: view.height,
            });
            let nearest = visible
                .first()
                .copied()
                .or_else(|| layout.nearest(-pan.x + view.width / 2.0, -pan.y + view.height / 2.0));
            ReadingPosition {
                first: nearest,
                last: visible.last().copied().or(nearest),
                total,
            }
        };
        crate::toolbars::update_reading_position(position);
    }

    pub(super) fn single_page_layout(&self) -> Option<SinglePageLayout> {
        // Pixel delivery may lag a source edit or a new preview resolution.
        // Keep the selected page's geometry while that bitmap is absent so
        // scroll coercion does not erase the user's pan or zoom anchor. The
        // bitmap still defines raw crop/compare and camera geometry when set.
        let size = self
            .image
            .borrow()
            .as_ref()
            .map(|image| {
                let size = image.size();
                PageSize {
                    width: size.width,
                    height: size.height,
                }
            })
            .or_else(|| {
                let index = self.selected_index.get()?;
                let pages = self.pages.borrow();
                let page = pages.get(index)?;
                Some(PageSize {
                    width: page.width as f64,
                    height: page.height as f64,
                })
            })?;
        Some(SinglePageLayout::new(
            size,
            self.viewport_size(),
            self.zoom.get(),
        ))
    }

    /// Publish a complete metric tuple before notifying the presenter. Its
    /// synchronous property coercion can call set_offset while updating the
    /// extent; that feedback must not replace a newly anchored canvas offset.
    pub(super) fn refresh_scroll_metrics(&self) {
        let view = self.viewport_size();
        let viewport = Size::new(view.width, view.height);
        let (extent, offset) = if self.page_mode.get() == PageLayoutMode::Single {
            if let Some(layout) = self.single_page_layout() {
                let centre = layout.centered_scroll(view);
                let pan = self.pan.get();
                let offset = Vector::new(
                    (centre.0 - pan.x).clamp(0.0, centre.0 * 2.0),
                    (centre.1 - pan.y).clamp(0.0, centre.1 * 2.0),
                );
                self.pan
                    .set(Point::new(centre.0 - offset.x, centre.1 - offset.y));
                (Size::new(layout.extent.width, layout.extent.height), offset)
            } else {
                self.pan.set(Point::default());
                (viewport, Vector::default())
            }
        } else {
            let layout = self.multipage_layout();
            let pan = self.pan.get();
            let (x, y) = layout.clamp_scroll(-pan.x, -pan.y, view);
            self.pan.set(Point::new(-x, -y));
            (
                Size::new(layout.extent.width, layout.extent.height),
                Vector::new(x, y),
            )
        };
        let next = ScrollMetrics {
            extent,
            viewport,
            offset,
        };
        if self.scroll_metrics.replace(next) != next {
            self.raise_scroll_invalidated();
        }
        self.publish_reading_position();
    }

    pub(super) fn move_pan(&self, pan: Point) {
        let pan = self.bounded_pan(pan);
        if self.pan.replace(pan) != pan {
            self.refresh_scroll_metrics();
            self.queue_visible_previews();
            self.invalidate_visual();
        }
    }

    fn allows_native_scroll(&self) -> bool {
        self.is_effectively_visible()
            && self.is_effectively_enabled()
            && !self.stop_native_gesture.get()
            && matches!(
                *self.gesture.borrow(),
                Gesture::None | Gesture::NativeScroll | Gesture::PageTap { .. }
            )
    }

    /// Gesture events bubble from the presenter's recognizer, not through the
    /// canvas. Observe them at the retained ScrollViewer, including handled
    /// events. This stops its existing inertia when a modal surface or an
    /// editing capture takes ownership; it never simulates a second animation.
    pub(super) fn attach_scroll_host(&self) {
        self.detach_scroll_host();
        let Some(owner) = self.find_ancestor_of_type::<ScrollViewer>(false) else {
            return;
        };
        let weak = self.to_ref().downgrade();
        let scroll = owner.add_handler_with(
            InputElement::scroll_gesture_event(),
            move |_, event: &ScrollGestureEventArgs| {
                let Some(canvas) = weak.upgrade() else { return };
                canvas.native_gesture_active.set(true);
                if !canvas.allows_native_scroll() {
                    event.set_should_end_scroll_gesture(true);
                    event.set_handled(true);
                    return;
                }
                // Once the native recognizer captures a contact, raw moves
                // bypass the canvas. Keep its position current for a second
                // finger upgrading the scroll to an anchored pinch.
                for contact in canvas.contacts.borrow_mut().values_mut() {
                    if Self::native_owns_pointer(&contact.pointer) {
                        let delta = event.delta();
                        contact.point =
                            Point::new(contact.point.x - delta.x, contact.point.y - delta.y);
                    }
                }
            },
            RoutingStrategies::BUBBLE,
            true,
        );
        let weak = self.to_ref().downgrade();
        let inertia = owner.add_handler_with(
            InputElement::scroll_gesture_inertia_starting_event(),
            move |_, _| {
                if let Some(canvas) = weak.upgrade() {
                    canvas.native_inertia_active.set(true);
                }
            },
            RoutingStrategies::BUBBLE,
            true,
        );
        let weak = self.to_ref().downgrade();
        let ended = owner.add_handler_with(
            InputElement::scroll_gesture_ended_event(),
            move |_, _| {
                if let Some(canvas) = weak.upgrade() {
                    canvas.native_gesture_active.set(false);
                    canvas.native_inertia_active.set(false);
                    canvas.stop_native_gesture.set(false);
                    canvas
                        .native_gestures_ended
                        .set(canvas.native_gestures_ended.get().wrapping_add(1));
                }
            },
            RoutingStrategies::BUBBLE,
            true,
        );
        let weak_owner = owner.downgrade();
        *self.scroll_host_subscription.borrow_mut() =
            Some(Subscription::new(Disposable::create(move || {
                if let Some(owner) = weak_owner.upgrade() {
                    owner.remove_handler(InputElement::scroll_gesture_event(), scroll);
                    owner.remove_handler(
                        InputElement::scroll_gesture_inertia_starting_event(),
                        inertia,
                    );
                    owner.remove_handler(InputElement::scroll_gesture_ended_event(), ended);
                }
            })));
    }

    pub(super) fn detach_scroll_host(&self) {
        if let Some(subscription) = self.scroll_host_subscription.borrow_mut().take() {
            subscription.dispose();
        }
        self.native_gesture_active.set(false);
        self.native_inertia_active.set(false);
    }

    pub(super) fn native_owns_pointer(pointer: &Rc<dyn IPointer>) -> bool {
        pointer
            .as_any()
            .downcast_ref::<Pointer>()
            .is_some_and(|pointer| pointer.captured_gesture_recognizer().is_some())
    }

    pub(super) fn capture_contacts(&self) {
        let pointers: Vec<_> = self
            .contacts
            .borrow()
            .values()
            .map(|c| c.pointer.clone())
            .collect();
        self.releasing.set(true);
        for pointer in pointers {
            pointer.capture(Some(&self.to_ref().upcast()));
        }
        self.releasing.set(false);
    }
}

impl LayoutableImpl for DocumentCanvas {
    fn measure_override(this: &Self, available: Size) -> Size {
        // A logical scrollable reports document extent through IScrollable;
        // making its physical control document-sized defeats virtualization.
        let finite = |value: f64, fallback: f64| {
            if value.is_finite() {
                value.max(0.0)
            } else {
                fallback.max(1.0)
            }
        };
        let previous = this.scroll_viewport.get();
        Size::new(
            finite(available.width, previous.width),
            finite(available.height, previous.height),
        )
    }

    fn arrange_override(this: &Self, final_size: Size) -> Size {
        let old_single = (this.page_mode.get() == PageLayoutMode::Single)
            .then(|| this.single_page_layout())
            .flatten();
        let changed = this.scroll_viewport.replace(final_size) != final_size;
        if changed {
            this.cancel_object_gesture();
            if let (Some(before), Some(after)) = (old_single, this.single_page_layout()) {
                let pan = this.pan.get();
                this.pan.set(Point::new(
                    pan.x * after.page.width / before.page.width,
                    pan.y * after.page.height / before.page.height,
                ));
            }
            this.refresh_scroll_metrics();
            this.queue_visible_previews();
            this.invalidate_visual();
        }
        final_size
    }
}

impl IScrollable for DocumentCanvas {
    fn extent(&self) -> Size {
        self.scroll_metrics.get().extent
    }
    fn viewport(&self) -> Size {
        self.scroll_metrics.get().viewport
    }
    fn offset(&self) -> Vector {
        self.scroll_metrics.get().offset
    }

    fn set_offset(&self, value: Vector) {
        if self.scroll_syncing.get() {
            return;
        }
        if !self.allows_native_scroll() {
            self.raise_scroll_invalidated();
            return;
        }
        let metrics = self.scroll_metrics.get();
        let finite = |value: f64| if value.is_finite() { value } else { 0.0 };
        let offset = Vector::new(
            if self.horizontal_scroll.get() {
                finite(value.x).clamp(
                    0.0,
                    (metrics.extent.width - metrics.viewport.width).max(0.0),
                )
            } else {
                0.0
            },
            if self.vertical_scroll.get() {
                finite(value.y).clamp(
                    0.0,
                    (metrics.extent.height - metrics.viewport.height).max(0.0),
                )
            } else {
                0.0
            },
        );
        if offset == metrics.offset {
            return;
        }
        self.scroll_metrics.set(ScrollMetrics { offset, ..metrics });
        let centre = if self.page_mode.get() == PageLayoutMode::Single {
            (
                (metrics.extent.width - metrics.viewport.width).max(0.0) / 2.0,
                (metrics.extent.height - metrics.viewport.height).max(0.0) / 2.0,
            )
        } else {
            (0.0, 0.0)
        };
        self.pan
            .set(Point::new(centre.0 - offset.x, centre.1 - offset.y));
        self.scroll_updates
            .set(self.scroll_updates.get().wrapping_add(1));
        self.raise_scroll_invalidated();
        self.publish_reading_position();
        self.queue_visible_previews();
        self.invalidate_visual();
    }

    fn can_horizontally_scroll(&self) -> bool {
        self.horizontal_scroll.get()
    }
    fn can_vertically_scroll(&self) -> bool {
        self.vertical_scroll.get()
    }
}

impl ILogicalScrollable for DocumentCanvas {
    fn set_can_horizontally_scroll(&self, value: bool) {
        self.horizontal_scroll.set(value);
    }
    fn set_can_vertically_scroll(&self, value: bool) {
        self.vertical_scroll.set(value);
    }
    fn is_logical_scroll_enabled(&self) -> bool {
        true
    }
    fn scroll_size(&self) -> Size {
        Size::new(50.0, 50.0)
    }
    fn page_scroll_size(&self) -> Size {
        let viewport = self.viewport();
        Size::new(
            (viewport.width - 48.0).max(1.0),
            (viewport.height - 48.0).max(1.0),
        )
    }
    fn scroll_invalidated(&self, handler: Rc<dyn Fn()>) -> Rc<dyn IDisposable> {
        let token = self.scroll_invalidated.add(handler);
        let handlers = Rc::downgrade(&self.scroll_invalidated);
        Disposable::create(move || {
            if let Some(handlers) = handlers.upgrade() {
                handlers.remove(token);
            }
        })
    }
    fn raise_scroll_invalidated(&self) {
        if self.scroll_syncing.replace(true) {
            return;
        }
        for (_, handler) in self.scroll_invalidated.snapshot().iter() {
            handler();
        }
        self.scroll_syncing.set(false);
    }
    fn bring_into_view(&self, target: &Ref<Control>, rect: Rect) -> bool {
        let Some(transform) = target.transform_to_visual(self) else {
            return false;
        };
        let current = self.offset();
        let rect = rect.transform_to_aabb(transform).translate(current);
        let viewport = self.viewport();
        let minimal = |offset: f64, size: f64, start: f64, end: f64| {
            if start < offset {
                start
            } else if end > offset + size {
                (end - size).min(start)
            } else {
                offset
            }
        };
        self.set_offset(Vector::new(
            minimal(current.x, viewport.width, rect.x, rect.right()),
            minimal(current.y, viewport.height, rect.y, rect.bottom()),
        ));
        self.offset() != current
    }
    fn get_control_in_direction(
        &self,
        _direction: NavigationDirection,
        _from: Option<&Ref<Control>>,
    ) -> Option<Ref<Control>> {
        // Pages are virtual drawing records, not thousands of focusable child controls.
        None
    }
}
