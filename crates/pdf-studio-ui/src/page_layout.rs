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
        let mut pages = Vec::new();
        for row in &self.rows[first..] {
            if row.top > viewport.y + viewport.height {
                break;
            }
            pages.extend((row.start..row.end).filter(|&index| {
                let mut rect = self.pages[index];
                rect.height += 24.0;
                rect.intersects(viewport)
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
}
