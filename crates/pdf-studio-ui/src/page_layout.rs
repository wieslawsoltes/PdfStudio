//! Renderer-independent multipage geometry. Coordinates are logical viewport
//! pixels; document content and PDF page coordinates are never modified.
//!
//! Rows have a monotonic interval index so viewport queries are O(log rows +
//! visible pages), regardless of document length. Consumers own bitmap caches.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PageLayoutMode {
    #[default]
    Single,
    Continuous,
    Facing,
    Grid,
}

impl PageLayoutMode {
    pub fn from_key(key: &str) -> Self {
        match key {
            "continuous" => Self::Continuous,
            "facing" => Self::Facing,
            "grid" => Self::Grid,
            _ => Self::Single,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PageSize {
    pub width: f64,
    pub height: f64,
}

/// Small presentation value for the reading footer. It deliberately contains
/// neither page IDs nor a document snapshot, so changes can update one local
/// view without cloning a large document or changing its editing selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReadingPosition {
    pub first: Option<usize>,
    pub last: Option<usize>,
    pub total: usize,
}

impl ReadingPosition {
    pub fn selected(index: Option<usize>, total: usize) -> Self {
        let index = index.filter(|&index| index < total);
        Self {
            first: index,
            last: index,
            total,
        }
    }

    pub fn previous(self) -> Option<usize> {
        self.first?.checked_sub(1)
    }

    pub fn next(self) -> Option<usize> {
        let index = self.last?.checked_add(1)?;
        (index < self.total).then_some(index)
    }

    pub fn label(self) -> String {
        match (self.first, self.last) {
            (Some(first), Some(last)) if first != last => {
                format!("{}–{} / {}", first + 1, last + 1, self.total)
            }
            (Some(first), _) => format!("{} / {}", first + 1, self.total),
            _ => format!("0 / {}", self.total),
        }
    }

    pub fn accessible_label(self) -> String {
        match (self.first, self.last) {
            (Some(first), Some(last)) if first != last => format!(
                "Viewing pages {} through {} of {}. Open page navigation and layout",
                first + 1,
                last + 1,
                self.total
            ),
            (Some(first), _) => format!(
                "Viewing page {} of {}. Open page navigation and layout",
                first + 1,
                self.total
            ),
            _ => "No pages. Open page navigation and layout".into(),
        }
    }
}

impl PageSize {
    fn valid(self) -> Self {
        if self.width.is_finite()
            && self.height.is_finite()
            && self.width > 0.0
            && self.height > 0.0
        {
            Self {
                width: self.width.clamp(1.0, 100_000.0),
                height: self.height.clamp(1.0, 100_000.0),
            }
        } else {
            Self {
                width: 595.0,
                height: 842.0,
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PageRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl PageRect {
    pub fn contains(self, x: f64, y: f64) -> bool {
        x >= self.x && y >= self.y && x <= self.x + self.width && y <= self.y + self.height
    }
    pub fn intersects(self, other: Self) -> bool {
        self.x + self.width >= other.x
            && self.y + self.height >= other.y
            && self.x <= other.x + other.width
            && self.y <= other.y + other.height
    }
}

/// A single fitted page uses the same nonnegative scroll coordinates as a
/// multipage document. At fit the extent is exactly the viewport; at higher
/// zoom the page remains centred until the user scrolls towards an edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SinglePageLayout {
    pub page: PageRect,
    pub extent: PageSize,
}

impl SinglePageLayout {
    pub fn new(size: PageSize, viewport: PageSize, zoom: f64) -> Self {
        let size = size.valid();
        let viewport = viewport.valid();
        let zoom = if zoom.is_finite() {
            zoom.clamp(0.25, 8.0)
        } else {
            1.0
        };
        let fit = ((viewport.width - 48.0).max(1.0) / size.width)
            .min((viewport.height - 48.0).max(1.0) / size.height);
        let width = size.width * fit * zoom;
        let height = size.height * fit * zoom;
        let extent = PageSize {
            width: (width + 48.0).max(viewport.width),
            height: (height + 48.0).max(viewport.height),
        };
        Self {
            page: PageRect {
                x: (extent.width - width) / 2.0,
                y: (extent.height - height) / 2.0,
                width,
                height,
            },
            extent,
        }
    }

    pub fn centered_scroll(self, viewport: PageSize) -> (f64, f64) {
        (
            (self.extent.width - viewport.width).max(0.0) / 2.0,
            (self.extent.height - viewport.height).max(0.0) / 2.0,
        )
    }
}

#[derive(Clone, Copy, Debug)]
struct Row {
    top: f64,
    bottom: f64,
    start: usize,
    end: usize,
}

#[derive(Clone, Debug, Default)]
pub struct PageLayout {
    pub pages: Vec<PageRect>,
    pub extent: PageSize,
    rows: Vec<Row>,
}

impl PageLayout {
    pub fn new(
        sizes: &[PageSize],
        viewport: PageSize,
        mode: PageLayoutMode,
        zoom: f64,
        cover: bool,
    ) -> Self {
        let viewport = viewport.valid();
        let zoom = if zoom.is_finite() {
            zoom.clamp(0.25, 8.0)
        } else {
            1.0
        };
        let margin = 24.0;
        let gap = 24.0;
        let label = 24.0;
        let available = (viewport.width - margin * 2.0).max(1.0);
        let columns = match mode {
            PageLayoutMode::Facing => 2,
            PageLayoutMode::Grid => ((available + gap) / (220.0 * zoom + gap))
                .floor()
                .clamp(1.0, 6.0) as usize,
            _ => 1,
        };
        let slot_width = if mode == PageLayoutMode::Grid {
            220.0 * zoom
        } else {
            ((available - gap * (columns.saturating_sub(1)) as f64) / columns as f64).max(1.0)
                * zoom
        };
        let full_width = (slot_width * columns as f64 + gap * (columns - 1) as f64 + margin * 2.0)
            .max(viewport.width);
        let mut out = Self {
            pages: Vec::with_capacity(sizes.len()),
            extent: PageSize {
                width: full_width,
                height: 0.0,
            },
            rows: Vec::new(),
        };
        let mut y = margin;
        let mut index = 0;
        while index < sizes.len() {
            let single_cover = mode == PageLayoutMode::Facing && cover && index == 0;
            let count = if single_cover {
                1
            } else {
                columns.min(sizes.len() - index)
            };
            let row_width = slot_width * count as f64 + gap * (count - 1) as f64;
            // A cover occupies the right-hand page of a spread; an unmatched
            // final facing page stays left, retaining the book's gutter.
            let start_x = if mode == PageLayoutMode::Facing {
                (full_width - (slot_width * 2.0 + gap)) / 2.0
                    + if single_cover { slot_width + gap } else { 0.0 }
            } else {
                (full_width - row_width) / 2.0
            };
            let mut row_height: f64 = 0.0;
            for offset in 0..count {
                let size = sizes[index + offset].valid();
                let (width, height) = if mode == PageLayoutMode::Grid {
                    let scale = (slot_width / size.width).min((slot_width * 1.35) / size.height);
                    (size.width * scale, size.height * scale)
                } else {
                    (slot_width, slot_width * size.height / size.width)
                };
                row_height = row_height.max(height);
                out.pages.push(PageRect {
                    x: start_x + offset as f64 * (slot_width + gap) + (slot_width - width) / 2.0,
                    y,
                    width,
                    height,
                });
            }
            out.rows.push(Row {
                top: y,
                bottom: y + row_height + label,
                start: index,
                end: index + count,
            });
            y += row_height + label + gap;
            index += count;
        }
        out.extent.height = if sizes.is_empty() {
            viewport.height
        } else {
            (y - gap + margin).max(viewport.height)
        };
        out
    }

    pub fn visible(&self, viewport: PageRect) -> Vec<usize> {
        let first = self.rows.partition_point(|row| row.bottom < viewport.y);
        let point_query = viewport.width == 0.0 && viewport.height == 0.0;
        let mut pages = Vec::new();
        for row in &self.rows[first..] {
            if row.top > viewport.y + viewport.height {
                break;
            }
            pages.extend((row.start..row.end).filter(|&index| {
                let mut rect = self.pages[index];
                rect.height += 24.0;
                if point_query {
                    rect.intersects(viewport)
                } else {
                    // A caption merely touching the viewport is not visible.
                    // Allow for rounding in long-document coordinates without
                    // changing the inclusive point queries used by hit().
                    let width = (rect.x + rect.width).min(viewport.x + viewport.width)
                        - rect.x.max(viewport.x);
                    let height = (rect.y + rect.height).min(viewport.y + viewport.height)
                        - rect.y.max(viewport.y);
                    width > 1e-7 && height > 1e-7
                }
            }));
        }
        pages
    }

    pub fn hit(&self, x: f64, y: f64) -> Option<usize> {
        self.visible(PageRect {
            x,
            y,
            width: 0.0,
            height: 0.0,
        })
        .into_iter()
        .find(|&index| self.pages[index].contains(x, y))
    }

    /// Find the page nearest a viewport anchor using the row interval index.
    /// Stop in each direction once vertical distance alone exceeds the best
    /// candidate, including mixed page sizes and short final grid rows.
    pub fn nearest(&self, x: f64, y: f64) -> Option<usize> {
        if self.rows.is_empty() {
            return None;
        }
        let row = self
            .rows
            .partition_point(|row| row.bottom < y)
            .min(self.rows.len() - 1);
        let visit = |row: &Row, best: &mut Option<(usize, f64)>| {
            for index in row.start..row.end {
                let rect = self.pages[index];
                let dx = (rect.x - x).max(0.0).max(x - rect.x - rect.width);
                let dy = (rect.y - y).max(0.0).max(y - rect.y - rect.height);
                let distance = dx * dx + dy * dy;
                if best.is_none_or(|(candidate, previous)| {
                    distance < previous || (distance == previous && index < candidate)
                }) {
                    *best = Some((index, distance));
                }
            }
        };
        let mut best = None;
        visit(&self.rows[row], &mut best);
        for before in self.rows[..row].iter().rev() {
            if (y - before.bottom).max(0.0).powi(2) > best.unwrap().1 {
                break;
            }
            visit(before, &mut best);
        }
        for after in &self.rows[row + 1..] {
            if (after.top - y).max(0.0).powi(2) > best.unwrap().1 {
                break;
            }
            visit(after, &mut best);
        }
        best.map(|(index, _)| index)
    }

    /// Preserve the document point at the viewport centre through a resize.
    /// This is presentation state, independent of the selected editing page.
    pub fn reflow_scroll(
        &self,
        next: &Self,
        scroll: (f64, f64),
        old_viewport: PageSize,
        new_viewport: PageSize,
    ) -> (f64, f64) {
        let point = (
            scroll.0 + old_viewport.width / 2.0,
            scroll.1 + old_viewport.height / 2.0,
        );
        let Some(index) = self.nearest(point.0, point.1) else {
            return next.clamp_scroll(scroll.0, scroll.1, new_viewport);
        };
        let Some(after) = next.pages.get(index) else {
            return next.clamp_scroll(scroll.0, scroll.1, new_viewport);
        };
        let before = self.pages[index];
        next.clamp_scroll(
            after.x + (point.0 - before.x) / before.width * after.width - new_viewport.width / 2.0,
            after.y + (point.1 - before.y) / before.height * after.height
                - new_viewport.height / 2.0,
            new_viewport,
        )
    }

    /// Scroll offsets are nonnegative. The renderer translates by their negative.
    pub fn clamp_scroll(&self, x: f64, y: f64, viewport: PageSize) -> (f64, f64) {
        let finite = |v: f64| if v.is_finite() { v } else { 0.0 };
        (
            finite(x).clamp(0.0, (self.extent.width - viewport.width).max(0.0)),
            finite(y).clamp(0.0, (self.extent.height - viewport.height).max(0.0)),
        )
    }

    pub fn reveal(&self, index: usize, scroll: (f64, f64), viewport: PageSize) -> (f64, f64) {
        let Some(rect) = self.pages.get(index) else {
            return scroll;
        };
        let mut y = scroll.1;
        if rect.y < y || rect.y >= y + viewport.height - 48.0 {
            y = rect.y - 24.0;
        }
        let mut x = scroll.0;
        if rect.x + rect.width < x || rect.x > x + viewport.width {
            x = rect.x - 24.0;
        }
        self.clamp_scroll(x, y, viewport)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const A4: PageSize = PageSize {
        width: 595.0,
        height: 842.0,
    };
    const VIEW: PageSize = PageSize {
        width: 900.0,
        height: 700.0,
    };

    #[test]
    fn continuous_scrolling_only_returns_intersecting_rows() {
        let layout = PageLayout::new(&vec![A4; 500], VIEW, PageLayoutMode::Continuous, 1.0, false);
        let page = layout.pages[320];
        assert_eq!(
            layout.visible(PageRect {
                x: 0.0,
                y: page.y,
                width: 900.0,
                height: 600.0
            }),
            vec![320]
        );
        assert_eq!(layout.hit(page.x + 20.0, page.y + 50.0), Some(320));
        assert_eq!(layout.hit(2.0, page.y + 50.0), None);
    }

    #[test]
    fn facing_cover_and_last_page_retain_book_gutter() {
        let layout = PageLayout::new(&[A4; 4], VIEW, PageLayoutMode::Facing, 1.0, true);
        assert!(layout.pages[0].x > layout.pages[1].x);
        assert_eq!(layout.pages[1].y, layout.pages[2].y);
        assert_eq!(layout.pages[0].x, layout.pages[2].x);
        assert_eq!(layout.pages[1].x, layout.pages[3].x);
        assert!(layout.pages[3].y > layout.pages[2].y);
    }

    #[test]
    fn variable_aspects_preserve_ratio_and_never_overlap_rows() {
        let sizes = [
            A4,
            PageSize {
                width: 1600.0,
                height: 900.0,
            },
            PageSize {
                width: 1.0,
                height: 1.0,
            },
        ];
        for mode in [
            PageLayoutMode::Continuous,
            PageLayoutMode::Facing,
            PageLayoutMode::Grid,
        ] {
            let layout = PageLayout::new(&sizes, VIEW, mode, 1.0, false);
            for (rect, size) in layout.pages.iter().zip(sizes) {
                assert!((rect.width / rect.height - size.width / size.height).abs() < 1e-8);
                assert!(rect.x >= 0.0 && rect.y >= 0.0);
            }
            for row in layout.rows.windows(2) {
                assert!(row[1].top > row[0].bottom);
            }
        }
    }

    #[test]
    fn zoom_and_narrow_viewports_have_finite_bounded_extents() {
        for width in [1.0, 320.0, 900.0, 3840.0] {
            for zoom in [0.25, 1.0, 8.0, f64::NAN] {
                for mode in [
                    PageLayoutMode::Continuous,
                    PageLayoutMode::Facing,
                    PageLayoutMode::Grid,
                ] {
                    let viewport = PageSize {
                        width,
                        height: 300.0,
                    };
                    let layout = PageLayout::new(&[A4; 10], viewport, mode, zoom, false);
                    let (x, y) = layout.clamp_scroll(f64::NAN, f64::INFINITY, viewport);
                    assert_eq!((x, y), (0.0, 0.0));
                    assert!(layout.extent.width.is_finite() && layout.extent.height.is_finite());
                    assert!(layout.pages.iter().all(|r| r.x >= 0.0 && r.width > 0.0));
                }
            }
        }
    }

    #[test]
    fn reveal_keeps_visible_selection_stable_and_brings_remote_page_into_view() {
        let layout = PageLayout::new(&[A4; 20], VIEW, PageLayoutMode::Continuous, 1.0, false);
        assert_eq!(layout.reveal(0, (0.0, 0.0), VIEW), (0.0, 0.0));
        let scroll = layout.reveal(19, (0.0, 0.0), VIEW);
        assert!(layout.pages[19].y >= scroll.1 && layout.pages[19].y < scroll.1 + VIEW.height);
        assert_eq!(layout.reveal(19, scroll, VIEW), scroll);
    }

    #[test]
    fn revealed_page_does_not_count_a_caption_touching_the_viewport_edge() {
        let viewport = PageSize {
            width: 696.0,
            height: 727.0,
        };
        let page = PageSize {
            width: 400.0,
            height: 566.0,
        };
        let layout = PageLayout::new(
            &[page; 500],
            viewport,
            PageLayoutMode::Continuous,
            1.0,
            false,
        );
        let scroll = layout.reveal(396, (0.0, 0.0), viewport);
        let view = PageRect {
            x: scroll.0,
            y: scroll.1,
            width: viewport.width,
            height: viewport.height,
        };
        let visible = layout.visible(view);
        assert_eq!(visible, vec![396]);
        let reading = ReadingPosition {
            first: visible.first().copied(),
            last: visible.last().copied(),
            total: 500,
        };
        assert_eq!(reading.label(), "397 / 500");
        assert_eq!(reading.previous(), Some(395));
        assert_eq!(reading.next(), Some(397));

        // Arithmetic drift at a shared edge must not invent a visible page,
        // while a real caption sliver still participates in drawing/navigation.
        assert_eq!(
            layout.visible(PageRect {
                y: view.y - 5e-8,
                ..view
            }),
            vec![396]
        );
        assert_eq!(
            layout.visible(PageRect {
                y: view.y - 0.5,
                ..view
            }),
            vec![395, 396]
        );

        let target = layout.pages[396];
        let bottom_touch = PageRect {
            y: target.y - view.height,
            ..view
        };
        assert!(!layout.visible(bottom_touch).contains(&396));
        let side_touch = PageRect {
            x: target.x + target.width,
            y: target.y,
            width: 10.0,
            height: 10.0,
        };
        assert!(layout.visible(side_touch).is_empty());

        // Point hit testing keeps both page edges inclusive and excludes the
        // caption even though caption area contributes to visible rows.
        assert_eq!(layout.hit(target.x, target.y), Some(396));
        assert_eq!(
            layout.hit(target.x + target.width, target.y + target.height),
            Some(396)
        );
        assert_eq!(
            layout.hit(target.x + 1.0, target.y + target.height + 0.5),
            None
        );
    }

    #[test]
    fn single_page_native_extent_is_fitted_then_grows_with_zoom() {
        for size in [
            A4,
            PageSize {
                width: 1600.0,
                height: 900.0,
            },
        ] {
            for viewport in [
                VIEW,
                PageSize {
                    width: 320.0,
                    height: 480.0,
                },
            ] {
                for zoom in [0.25, 1.0] {
                    let layout = SinglePageLayout::new(size, viewport, zoom);
                    assert_eq!(layout.extent, viewport);
                    assert_eq!(layout.centered_scroll(viewport), (0.0, 0.0));
                    assert!(layout.page.x >= 24.0 && layout.page.y >= 24.0);
                }
                let layout = SinglePageLayout::new(size, viewport, 4.0);
                let centre = layout.centered_scroll(viewport);
                assert!(centre.0 > 0.0 || centre.1 > 0.0);
                assert!(
                    (layout.page.x - centre.0 + layout.page.width / 2.0 - viewport.width / 2.0)
                        .abs()
                        < 1e-8
                );
                assert!(
                    (layout.page.y - centre.1 + layout.page.height / 2.0 - viewport.height / 2.0)
                        .abs()
                        < 1e-8
                );
                assert!(layout.extent.width >= layout.page.width + 48.0);
                assert!(layout.extent.height >= layout.page.height + 48.0);
            }
        }
    }

    #[test]
    fn single_page_preview_resolution_preserves_geometry_and_panned_offset() {
        // The processed page summary replaces an invalidated bitmap until
        // its refreshed preview arrives. Rendering that page at a different
        // pixel density must not move its scroll extent or normalized anchor.
        for size in [
            A4,
            PageSize {
                width: 1600.0,
                height: 900.0,
            },
        ] {
            for viewport in [
                VIEW,
                PageSize {
                    width: 320.0,
                    height: 480.0,
                },
            ] {
                for zoom in [1.0, 2.0, 4.0, 8.0] {
                    let logical = SinglePageLayout::new(size, viewport, zoom);
                    let centre = logical.centered_scroll(viewport);
                    let pan = (centre.0 * 0.7, -centre.1 * 0.6);
                    let offset = (centre.0 - pan.0, centre.1 - pan.1);
                    for scale in [0.5, 1.25, 4.0] {
                        let raster = SinglePageLayout::new(
                            PageSize {
                                width: size.width * scale,
                                height: size.height * scale,
                            },
                            viewport,
                            zoom,
                        );
                        for (before, after) in [
                            (logical.page.width, raster.page.width),
                            (logical.page.height, raster.page.height),
                            (logical.extent.width, raster.extent.width),
                            (logical.extent.height, raster.extent.height),
                        ] {
                            assert!((before - after).abs() < 1e-8);
                        }
                        let raster_centre = raster.centered_scroll(viewport);
                        let next_offset = (
                            (raster_centre.0 - pan.0).clamp(0.0, raster_centre.0 * 2.0),
                            (raster_centre.1 - pan.1).clamp(0.0, raster_centre.1 * 2.0),
                        );
                        assert!((offset.0 - next_offset.0).abs() < 1e-8);
                        assert!((offset.1 - next_offset.1).abs() < 1e-8);
                    }
                }
            }
        }
    }

    #[test]
    fn drawer_resize_preserves_document_anchor_far_from_selected_page() {
        let sizes = vec![A4; 500];
        let before = PageLayout::new(&sizes, VIEW, PageLayoutMode::Continuous, 1.0, false);
        let narrow = PageSize {
            width: 360.0,
            height: 540.0,
        };
        let after = PageLayout::new(&sizes, narrow, PageLayoutMode::Continuous, 1.0, false);
        let page = before.pages[320];
        let scroll = (0.0, page.y + page.height * 0.6 - VIEW.height / 2.0);
        let next = before.reflow_scroll(&after, scroll, VIEW, narrow);
        let centre = (next.0 + narrow.width / 2.0, next.1 + narrow.height / 2.0);
        assert_eq!(after.hit(centre.0, centre.1), Some(320));
        assert!(((centre.1 - after.pages[320].y) / after.pages[320].height - 0.6).abs() < 1e-8);
    }

    #[test]
    fn long_documents_keep_visible_work_bounded_and_nearest_lookup_correct() {
        let sizes: Vec<_> = (0..10_000)
            .map(|index| {
                if index % 7 == 0 {
                    PageSize {
                        width: 1600.0,
                        height: 400.0,
                    }
                } else {
                    A4
                }
            })
            .collect();
        for mode in [
            PageLayoutMode::Continuous,
            PageLayoutMode::Facing,
            PageLayoutMode::Grid,
        ] {
            let layout = PageLayout::new(&sizes, VIEW, mode, 1.0, true);
            for index in [0, 120, 5_000, 9_999] {
                let page = layout.pages[index];
                let visible = layout.visible(PageRect {
                    x: 0.0,
                    y: page.y,
                    width: VIEW.width,
                    height: VIEW.height,
                });
                assert!(visible.len() <= 16, "visible work grew in {mode:?}");
                for (x, y) in [
                    (page.x + 5.0, page.y + 5.0),
                    (0.0, page.y - 10.0),
                    (899.0, page.y + page.height + 10.0),
                ] {
                    let distance = |r: PageRect| {
                        let dx = (r.x - x).max(0.0).max(x - r.x - r.width);
                        let dy = (r.y - y).max(0.0).max(y - r.y - r.height);
                        dx * dx + dy * dy
                    };
                    let expected = layout
                        .pages
                        .iter()
                        .enumerate()
                        .min_by(|(ai, a), (bi, b)| {
                            distance(**a).total_cmp(&distance(**b)).then(ai.cmp(bi))
                        })
                        .map(|(index, _)| index);
                    assert_eq!(layout.nearest(x, y), expected);
                }
            }
        }
    }

    #[test]
    fn reading_navigation_follows_visible_range_and_document_boundaries() {
        let position = ReadingPosition {
            first: Some(99),
            last: Some(100),
            total: 500,
        };
        assert_eq!(position.label(), "100–101 / 500");
        assert_eq!(position.previous(), Some(98));
        assert_eq!(position.next(), Some(101));
        assert!(position
            .accessible_label()
            .contains("100 through 101 of 500"));
        assert_eq!(ReadingPosition::selected(Some(0), 500).previous(), None);
        assert_eq!(ReadingPosition::selected(Some(499), 500).next(), None);
        assert_eq!(ReadingPosition::selected(Some(500), 500).first, None);
        assert_eq!(ReadingPosition::default().next(), None);
    }
}
