//! Viewport-cull multipage presentation and bounded bitmap delivery.
//! Input and page annotation manipulation remain in the retained canvas.

use super::*;

const PAGE_CACHE_LIMIT: usize = 12;
const PAGE_CACHE_BYTES: usize = 64 * 1024 * 1024;

impl DocumentCanvas {
    pub(super) fn viewport_size(&self) -> PageSize {
        let viewport = self.scroll_viewport.get();
        PageSize {
            width: viewport.width.max(1.0),
            height: viewport.height.max(1.0),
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
        self.layout_builds
            .set(self.layout_builds.get().wrapping_add(1));
        // Changing drawer or window dimensions preserves the page under the
        // viewport centre rather than jumping to another row in the document.
        if let Some((old, geometry)) = previous {
            if (old.0 != key.0 || old.1 != key.1)
                && old.2 == key.2
                && old.3 == key.3
                && old.4 == key.4
            {
                let pan = self.pan.get();
                let (x, y) = geometry.reflow_scroll(
                    &layout,
                    (-pan.x, -pan.y),
                    PageSize {
                        width: old.0,
                        height: old.1,
                    },
                    viewport,
                );
                self.pan.set(Point::new(-x, -y));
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
        let index = self.selected_index.get()?;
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
        if let Some(index) = self.selected_index.get() {
            let pan = self.pan.get();
            let (x, y) =
                self.multipage_layout()
                    .reveal(index, (-pan.x, -pan.y), self.viewport_size());
            self.pan.set(Point::new(-x, -y));
        }
    }

    /// An explicit navigation action must reveal its target even when that
    /// page is already selected for editing. Reading scroll deliberately does
    /// not change selection, so waiting for a selection-change echo is wrong.
    pub(crate) fn reveal_page(&self, id: &str) {
        let index = self.page_indices.borrow().get(id).copied();
        let Some(index) = index else { return };
        self.preserve_scroll.set(false);
        if self.page_mode.get() == PageLayoutMode::Single {
            return;
        }
        if self.native_gesture_active.get() {
            self.stop_native_gesture.set(true);
        }
        let pan = self.pan.get();
        let (x, y) = self
            .multipage_layout()
            .reveal(index, (-pan.x, -pan.y), self.viewport_size());
        self.move_pan(Point::new(-x, -y));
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
            self.refresh_scroll_metrics();
            self.queue_visible_previews();
            self.invalidate_visual();
            crate::dispatch(json!({"type":"zoom","value":zoom}));
        }
    }

    pub fn set_page_image(&self, id: &str, revision: u64, image: Rc<Bitmap>) {
        if revision != self.preview_revision.get() || !self.page_indices.borrow().contains_key(id) {
            return;
        }
        self.preview_deliveries
            .set(self.preview_deliveries.get().wrapping_add(1));
        let used = self.page_use.get().wrapping_add(1);
        self.page_use.set(used);
        let mut images = self.page_images.borrow_mut();
        let pixels = image.pixel_size();
        let bytes = (pixels.width.max(0) as usize)
            .saturating_mul(pixels.height.max(0) as usize)
            .saturating_mul(4);
        images.insert(id.to_string(), CachedPage { image, used, bytes });
        let mut bytes: usize = images.values().map(|entry| entry.bytes).sum();
        while images.len() > PAGE_CACHE_LIMIT || bytes > PAGE_CACHE_BYTES {
            let oldest = images
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(id, _)| id.clone());
            if let Some(oldest) = oldest {
                if let Some(entry) = images.remove(&oldest) {
                    bytes -= entry.bytes;
                }
            }
        }
        drop(images);
        self.invalidate_visual();
    }

    /// Thumbnail batches may contain hundreds of offscreen pages. Repaint
    /// only when this bitmap is the visible page's actual fallback; never
    /// rebuild document geometry or scan the page list on thumbnail delivery.
    pub(crate) fn thumbnail_changed(&self, id: &str) {
        if !self.is_effectively_visible() || self.page_mode.get() == PageLayoutMode::Single {
            return;
        }
        let Some(index) = self.page_indices.borrow().get(id).copied() else {
            return;
        };
        if (Some(index) == self.selected_index.get() && self.image.borrow().is_some())
            || self.page_images.borrow().contains_key(id)
        {
            return;
        }
        let view = self.viewport_size();
        let pan = self.pan.get();
        let key = (
            view.width,
            view.height,
            self.zoom.get(),
            self.page_mode.get(),
            self.show_cover.get(),
        );
        let visible = self
            .page_geometry
            .borrow()
            .as_ref()
            .is_some_and(|(cached, layout)| {
                // A changed geometry key already has its own pending repaint.
                *cached == key
                    && layout.pages.get(index).is_some_and(|rect| {
                        rect.intersects(PageRect {
                            x: -pan.x,
                            y: -pan.y,
                            width: view.width,
                            height: view.height,
                        })
                    })
            });
        if visible {
            self.thumbnail_invalidations
                .set(self.thumbnail_invalidations.get().wrapping_add(1));
            self.invalidate_visual();
        }
    }

    pub(super) fn queue_visible_previews(&self) {
        if self.request_queued.replace(true) {
            return;
        }
        let weak = self.to_ref().downgrade();
        Dispatcher::ui_thread().post_local(
            move || {
                if let Some(canvas) = weak.upgrade() {
                    canvas.request_queued.set(false);
                    canvas.request_visible_previews();
                }
            },
            DispatcherPriority::BACKGROUND,
        );
    }

    pub(super) fn request_visible_previews(&self) {
        let mut wanted = Vec::new();
        if self.page_mode.get() != PageLayoutMode::Single && self.is_effectively_visible() {
            let layout = self.multipage_layout();
            let pan = self.pan.get();
            let viewport = self.viewport_size();
            let visible = layout.visible(PageRect {
                x: -pan.x,
                y: (-pan.y - 120.0).max(0.0),
                width: viewport.width,
                height: viewport.height + 240.0,
            });
            let selected = self.selected_index.get();
            for index in visible.into_iter().take(PAGE_CACHE_LIMIT) {
                // The active preview has its own demand and delivery path,
                // including while its previous bitmap is invalidated.
                if Some(index) == selected {
                    continue;
                }
                let rect = layout.pages[index];
                let max_side = ((rect.width.max(rect.height) * 1.25 / 128.0).ceil() * 128.0)
                    .clamp(256.0, 1200.0);
                wanted.push((index, max_side as u32));
            }
        }
        // Publish logical draw size; the host owns device-pixel scaling,
        // oversampling, quantization and the final raster memory limit.
        let active = if self.is_effectively_visible() {
            self.selected_index.get().and_then(|index| {
                self.image_rect()
                    .map(|rect| (index, rect.width.max(rect.height).ceil() as u32))
            })
        } else {
            None
        };
        let key = PreviewKey {
            revision: self.preview_revision.get(),
            active,
            pages: wanted,
        };
        if self.preview_request.borrow().as_ref() == Some(&key) {
            return;
        }
        let pages = self.pages.borrow();
        let wanted: Vec<_> = key
            .pages
            .iter()
            .map(|&(index, max_side)| json!({"id":pages[index].id,"maxSide":max_side}))
            .collect();
        let active = key
            .active
            .map(|(index, css_max_side)| json!({"id":pages[index].id,"cssMaxSide":css_max_side}));
        let cached: Vec<_> = self.page_images.borrow().keys().cloned().collect();
        let request = json!({
            "type":"view-pages","revision":key.revision,
            "active":active,"pages":wanted,"cached":cached,
        });
        *self.preview_request.borrow_mut() = Some(key);
        self.preview_requests
            .set(self.preview_requests.get().wrapping_add(1));
        drop(pages);
        crate::dispatch(request);
    }

    pub fn page_view_state(&self) -> serde_json::Value {
        let pan = self.pan.get();
        let metrics = self.scroll_metrics.get();
        let cached = self.page_images.borrow();
        let active_size = self.image.borrow().as_ref().map(|image| image.pixel_size());
        let active_css_max_side = self
            .preview_request
            .borrow()
            .as_ref()
            .and_then(|request| request.active.map(|(_, side)| side));
        let object_picking = json!({
            "indexedObjects":self.pdf_objects.borrow().index.as_ref().map_or(0,|i|i.len()),
            "hoverId":self.object_hover.borrow().as_ref().and_then(|h|self.pdf_objects.borrow().objects.get(h.key).map(|o|o.id.clone())),
            "hoverKind":self.object_hover.borrow().as_ref().map(|h|format!("{:?}",h.kind).to_lowercase()),
            "hoverApproximate":self.object_hover.borrow().as_ref().is_some_and(|h|h.approximate),
            "overlapCount":self.object_hover.borrow().as_ref().map_or(0,|h|h.count),
            "visitedNodes":self.object_query_stats.get().visited_nodes,
            "testedObjects":self.object_query_stats.get().tested_objects,
            "testedSegments":self.object_query_stats.get().tested_segments,
            "preparedShapes":self.object_query_stats.get().prepared_shapes,
            "cacheHits":self.object_query_stats.get().cache_hits,
            "limitReached":self.object_query_stats.get().limit_reached,
            "cachedGeometry":self.object_query_cache.borrow().len(),
            "cachedVertices":self.object_query_cache.borrow().vertex_count(),
            "snapInspectedAnchors":self.object_snap_stats.get().inspected_anchors,
            "snapBinarySearchSteps":self.object_snap_stats.get().binary_search_steps,
            "snapLimitReached":self.object_snap_stats.get().limit_reached,
            "snapGuides":match &*self.gesture.borrow() {
                Gesture::PdfObjects(value)=>value.snap_guides.iter().enumerate().filter_map(|(axis,g)|g.map(|g|json!({"axis":axis,"coordinate":g.coordinate,"span":g.span,"key":g.key}))).collect::<Vec<_>>(),
                _=>Vec::new(),
            },
        });
        let mut result = json!({
            "mode":format!("{:?}",self.page_mode.get()).to_lowercase(),
            "backend":"ferroui-logical-scroll",
            "scrollX":metrics.offset.x,"scrollY":metrics.offset.y,
            "viewportWidth":metrics.viewport.width,"viewportHeight":metrics.viewport.height,
            "extentWidth":metrics.extent.width,"extentHeight":metrics.extent.height,
            "cachedPages":cached.len(),"cachedBytes":cached.values().map(|entry|entry.bytes).sum::<usize>(),
            "cacheLimit":PAGE_CACHE_LIMIT,"cacheByteLimit":PAGE_CACHE_BYTES,
            "revision":self.preview_revision.get(),"layoutBuilds":self.layout_builds.get(),
            "totalPages":self.pages.borrow().len(),
            "previewRequests":self.preview_requests.get(),"previewDeliveries":self.preview_deliveries.get(),
            "thumbnailInvalidations":self.thumbnail_invalidations.get(),
            "scrollUpdates":self.scroll_updates.get(),
            "renderedPages":self.rendered_pages.get(),
            "objectPicking":object_picking,
            "gestureActive":self.native_gesture_active.get(),"inertiaActive":self.native_inertia_active.get(),
            "gesturesEnded":self.native_gestures_ended.get(),
            "selectedIndex":self.selected_index.get(),
            "activePreviewCssMaxSide":active_css_max_side,
            "activeImageWidth":active_size.as_ref().map(|size| size.width),
            "activeImageHeight":active_size.as_ref().map(|size| size.height),
        });
        drop(cached);
        if self.page_mode.get() == PageLayoutMode::Single {
            result["visible"] = json!([]);
            result["firstVisibleIndex"] = json!(self.selected_index.get());
            result["lastVisibleIndex"] = json!(self.selected_index.get());
            return result;
        }
        let layout = self.read_only_layout();
        let viewport = self.viewport_size();
        let pages = self.pages.borrow();
        let indices = layout.visible(PageRect {
            x: -pan.x,
            y: -pan.y,
            width: viewport.width,
            height: viewport.height,
        });
        result["firstVisibleIndex"] = json!(indices.first());
        result["lastVisibleIndex"] = json!(indices.last());
        let visible: Vec<_> = indices.into_iter().map(|index| {
            let r=layout.pages[index];
            json!({"id":pages[index].id,"index":index,"x":r.x+pan.x,"y":r.y+pan.y,"width":r.width,"height":r.height})
        }).collect();
        result["visible"] = json!(visible);
        result
    }

    pub(super) fn draw_pages(&self, context: &mut DrawingContext, dark: bool) {
        let layout = self.multipage_layout();
        let bounded = self.pan.get();
        let viewport = self.viewport_size();
        let visible = layout.visible(PageRect {
            x: -bounded.x,
            y: -bounded.y,
            width: viewport.width,
            height: viewport.height,
        });
        let pages = self.pages.borrow();
        let selected = self.selected_index.get();
        self.rendered_pages.set(visible.len());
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
            let active = Some(index) == selected;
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
        // Native ScrollViewer renders the interactive scrollbars. Painting
        // only the visible page records keeps this scene independent of N.
    }
}
