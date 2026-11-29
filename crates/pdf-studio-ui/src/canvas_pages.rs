//! Viewport-cull multipage presentation and bounded bitmap delivery.
//! Input and page annotation manipulation remain in the retained canvas.

use super::*;

impl DocumentCanvas {
    pub(super) fn viewport_size(&self) -> PageSize {
        PageSize {
            width: self.bounds().width.max(1.0),
            height: self.bounds().height.max(1.0),
        }
    }

    pub(super) fn multipage_layout(&self) -> Rc<PageLayout> {
        let viewport = self.viewport_size();
        let key = (
            viewport.width,
            viewport.height,
            self.zoom.get(),
            self.page_mode.get(),
            self.show_cover.get(),
        );
        let previous = self.page_geometry.borrow().clone();
        if let Some((cached, layout)) = &previous {
            if *cached == key {
                return layout.clone();
            }
        }
        let sizes: Vec<_> = self
            .pages
            .borrow()
            .iter()
            .map(|p| PageSize {
                width: p.width as f64,
                height: p.height as f64,
            })
            .collect();
        let layout = Rc::new(PageLayout::new(&sizes, viewport, key.3, key.2, key.4));
        // Changing drawer or window dimensions preserves the page under the
        // viewport centre rather than jumping to another row in the document.
        if let Some((old, geometry)) = previous {
            if (old.0 != key.0 || old.1 != key.1)
                && old.2 == key.2
                && old.3 == key.3
                && old.4 == key.4
            {
                let pan = self.pan.get();
                let point = (old.0 / 2.0 - pan.x, old.1 / 2.0 - pan.y);
                let anchor = geometry.hit(point.0, point.1).or_else(|| {
                    geometry
                        .visible(PageRect {
                            x: -pan.x,
                            y: -pan.y,
                            width: old.0,
                            height: old.1,
                        })
                        .first()
                        .copied()
                });
                if let Some(index) = anchor {
                    if let (Some(before), Some(after)) =
                        (geometry.pages.get(index), layout.pages.get(index))
                    {
                        let normalized = (
                            (point.0 - before.x) / before.width,
                            (point.1 - before.y) / before.height,
                        );
                        let (x, y) = layout.clamp_scroll(
                            after.x + normalized.0 * after.width - viewport.width / 2.0,
                            after.y + normalized.1 * after.height - viewport.height / 2.0,
                            viewport,
                        );
                        self.pan.set(Point::new(-x, -y));
                    }
                }
            }
        }
        *self.page_geometry.borrow_mut() = Some((key, layout.clone()));
        layout
    }

    /// Diagnostics never perform the resize anchoring that belongs to paint.
    fn read_only_layout(&self) -> Rc<PageLayout> {
        let viewport = self.viewport_size();
        let key = (
            viewport.width,
            viewport.height,
            self.zoom.get(),
            self.page_mode.get(),
            self.show_cover.get(),
        );
        if let Some((cached, layout)) = &*self.page_geometry.borrow() {
            if *cached == key {
                return layout.clone();
            }
        }
        let sizes: Vec<_> = self
            .pages
            .borrow()
            .iter()
            .map(|p| PageSize {
                width: p.width as f64,
                height: p.height as f64,
            })
            .collect();
        Rc::new(PageLayout::new(&sizes, viewport, key.3, key.2, key.4))
    }

    pub(crate) fn read_only_image_rect(&self) -> Option<Rect> {
        if self.page_mode.get() == PageLayoutMode::Single {
            return self.image_rect();
        }
        let selected = self.selected.borrow();
        let index = self
            .pages
            .borrow()
            .iter()
            .position(|p| Some(&p.id) == selected.as_ref())?;
        let layout = self.read_only_layout();
        let rect = layout.pages.get(index)?;
        let pan = self.pan.get();
        Some(Rect::new(
            rect.x + pan.x,
            rect.y + pan.y,
            rect.width,
            rect.height,
        ))
    }

    pub(super) fn reveal_selected(&self) {
        if self.page_mode.get() == PageLayoutMode::Single {
            return;
        }
        let selected = self.selected.borrow();
        if let Some(index) = self
            .pages
            .borrow()
            .iter()
            .position(|p| Some(&p.id) == selected.as_ref())
        {
            let pan = self.pan.get();
            let (x, y) =
                self.multipage_layout()
                    .reveal(index, (-pan.x, -pan.y), self.viewport_size());
            self.pan.set(Point::new(-x, -y));
        }
    }

    pub(crate) fn fit_document(&self, width: bool) {
        self.zoom.set(1.0);
        if let Some(rect) = self.image_rect() {
            let viewport = self.viewport_size();
            let width_fit = if self.page_mode.get() == PageLayoutMode::Facing {
                1.0
            } else {
                (viewport.width - 48.0).max(1.0) / rect.width
            };
            let zoom = if width {
                width_fit
            } else {
                width_fit.min((viewport.height - 48.0).max(1.0) / rect.height)
            }
            .clamp(0.25, 8.0);
            self.zoom.set(zoom);
            self.pan.set(Point::default());
            self.reveal_selected();
            self.invalidate_visual();
            crate::dispatch(json!({"type":"zoom","value":zoom}));
        }
    }

    pub fn set_page_image(&self, id: &str, revision: u64, image: Rc<Bitmap>) {
        if revision != self.preview_revision.get()
            || !self.pages.borrow().iter().any(|p| p.id == id)
        {
            return;
        }
        let used = self.page_use.get().wrapping_add(1);
        self.page_use.set(used);
        let mut images = self.page_images.borrow_mut();
        images.insert(id.to_string(), CachedPage { image, used });
        while images.len() > 12 {
            let oldest = images
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(id, _)| id.clone());
            if let Some(oldest) = oldest {
                images.remove(&oldest);
            }
        }
        drop(images);
        self.invalidate_visual();
    }

    pub(super) fn queue_visible_previews(&self) {
        if self.page_mode.get() == PageLayoutMode::Single || self.request_queued.replace(true) {
            return;
        }
        let weak = self.to_ref().downgrade();
        Dispatcher::ui_thread().post_local(
            move || {
                if let Some(canvas) = weak.upgrade() {
                    canvas.request_queued.set(false);
                    if canvas.is_effectively_visible() {
                        canvas.request_visible_previews();
                    }
                }
            },
            DispatcherPriority::BACKGROUND,
        );
    }

    pub(super) fn request_visible_previews(&self) {
        if self.page_mode.get() == PageLayoutMode::Single {
            return;
        }
        let layout = self.multipage_layout();
        let pan = self.pan.get();
        let viewport = self.viewport_size();
        let visible = layout.visible(PageRect {
            x: -pan.x,
            y: (-pan.y - 120.0).max(0.0),
            width: viewport.width,
            height: viewport.height + 240.0,
        });
        let pages = self.pages.borrow();
        let selected = self.selected.borrow();
        let mut wanted = Vec::new();
        for index in visible.into_iter().take(12) {
            let page = &pages[index];
            if Some(&page.id) == selected.as_ref() && self.image.borrow().is_some() {
                continue;
            }
            let rect = layout.pages[index];
            let max_side =
                ((rect.width.max(rect.height) * 1.25 / 128.0).ceil() * 128.0).clamp(256.0, 1200.0);
            wanted.push(json!({"id":page.id,"maxSide":max_side}));
        }
        let request =
            json!({"type":"view-pages","revision":self.preview_revision.get(),"pages":wanted});
        let key = request.to_string();
        if *self.preview_request.borrow() == key {
            return;
        }
        *self.preview_request.borrow_mut() = key;
        drop(selected);
        drop(pages);
        crate::dispatch(request);
    }

    pub fn page_view_state(&self) -> serde_json::Value {
        let pan = self.pan.get();
        if self.page_mode.get() == PageLayoutMode::Single {
            return json!({"mode":"single","cachedPages":self.page_images.borrow().len(),"revision":self.preview_revision.get()});
        }
        let layout = self.read_only_layout();
        let viewport = self.viewport_size();
        let pages = self.pages.borrow();
        let visible: Vec<_> = layout.visible(PageRect { x:-pan.x,y:-pan.y,width:viewport.width,height:viewport.height }).into_iter().map(|index| {
            let r=layout.pages[index];
            json!({"id":pages[index].id,"index":index,"x":r.x+pan.x,"y":r.y+pan.y,"width":r.width,"height":r.height})
        }).collect();
        json!({"mode":format!("{:?}",self.page_mode.get()).to_lowercase(),"scrollX":-pan.x,"scrollY":-pan.y,
            "extentWidth":layout.extent.width,"extentHeight":layout.extent.height,"visible":visible,"cachedPages":self.page_images.borrow().len(),"revision":self.preview_revision.get()})
    }

    pub(super) fn draw_pages(&self, context: &mut DrawingContext, dark: bool) {
        let layout = self.multipage_layout();
        let bounded = self.bounded_pan(self.pan.get());
        self.pan.set(bounded);
        let viewport = self.viewport_size();
        let visible = layout.visible(PageRect {
            x: -bounded.x,
            y: -bounded.y,
            width: viewport.width,
            height: viewport.height,
        });
        let pages = self.pages.borrow();
        let selected = self.selected.borrow();
        let selection_pen: Rc<dyn IPen> = Pen::with_brush(
            Some(self.theme_brush("AccentFillColorDefaultBrush", BLUE.with(Rc::clone))),
            2.0,
        )
        .into();
        let shadow = if dark {
            SHADOW_DARK.with(Rc::clone)
        } else {
            SHADOW.with(Rc::clone)
        };
        let text_brush = self.theme_brush(
            "TextFillColorSecondaryBrush",
            if dark {
                TEXT_DARK.with(Rc::clone)
            } else {
                TEXT.with(Rc::clone)
            },
        );
        for index in visible {
            let page = &pages[index];
            let r = layout.pages[index];
            let rect = Rect::new(r.x + bounded.x, r.y + bounded.y, r.width, r.height);
            context.fill_rectangle(
                &shadow,
                Rect::new(rect.x + 3.0, rect.y + 4.0, rect.width, rect.height),
                1.0,
            );
            context.fill_rectangle(&(Brushes::white() as Rc<dyn IBrush>), rect, 0.0);
            let active = Some(&page.id) == selected.as_ref();
            let mut painted = false;
            if active {
                if let Some(image) = self.image.borrow().as_ref() {
                    context.draw_image(image.as_ref(), rect);
                    painted = true;
                }
            }
            if !painted {
                let mut images = self.page_images.borrow_mut();
                if let Some(cached) = images.get_mut(&page.id) {
                    let used = self.page_use.get().wrapping_add(1);
                    self.page_use.set(used);
                    cached.used = used;
                    context.draw_image(cached.image.as_ref(), rect);
                    painted = true;
                }
            }
            if !painted {
                if let Some(image) = crate::thumbnail(&page.id) {
                    context.draw_image(image.as_ref(), rect);
                }
            }
            if active {
                context.draw_rectangle_outline(&selection_pen, rect.inflate(2.0), 0.0);
            }
            let label = FormattedText::new(
                &format!("{}", index + 1),
                Locale::UNKNOWN,
                FlowDirection::LeftToRight,
                Typeface::default(),
                12.0,
                Some(text_brush.clone()),
            );
            context.draw_text(&label, Point::new(rect.x, rect.bottom() + 6.0));
        }
        drop(selected);
        drop(pages);
        self.queue_visible_previews();
        // A proportional scroll indicator uses the same bounded extent as input.
        if layout.extent.height > viewport.height {
            let track = (viewport.height - 8.0).max(1.0);
            let height = (track * viewport.height / layout.extent.height)
                .clamp(24.0, track.max(24.0))
                .min(track);
            let top =
                4.0 + (-bounded.y / (layout.extent.height - viewport.height)) * (track - height);
            context.fill_rectangle(
                &text_brush,
                Rect::new(viewport.width - 7.0, top, 3.0, height),
                1.5,
            );
        }
    }
}
