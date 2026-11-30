use serde::{Deserialize, Serialize};

/// Device-independent coordinates in the same space as the host's visible root.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

impl Size {
    pub const fn new(width: f64, height: f64) -> Self {
        Self { width, height }
    }
}

impl Rect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn right(self) -> f64 {
        self.x + self.width
    }
    pub fn bottom(self) -> f64 {
        self.y + self.height
    }

    pub fn is_valid(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width > 0.0
            && self.height > 0.0
            && self.right().is_finite()
            && self.bottom().is_finite()
    }

    pub fn contains(self, other: Self) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.right() <= self.right()
            && other.bottom() <= self.bottom()
    }

    pub fn intersection(self, other: Self) -> Option<Self> {
        if !self.is_valid() || !other.is_valid() {
            return None;
        }
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        (right > x && bottom > y).then(|| Self::new(x, y, right - x, bottom - y))
    }

    fn inset(self, amount: f64) -> Self {
        let x = amount.min(self.width / 2.0);
        let y = amount.min(self.height / 2.0);
        Self::new(
            self.x + x,
            self.y + y,
            (self.width - x * 2.0).max(0.0),
            (self.height - y * 2.0).max(0.0),
        )
    }

    fn inflate(self, amount: f64) -> Self {
        Self::new(
            self.x - amount,
            self.y - amount,
            self.width + amount * 2.0,
            self.height + amount * 2.0,
        )
    }

    fn area(self) -> f64 {
        self.width * self.height
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    #[default]
    Auto,
    Above,
    Below,
    Left,
    Right,
    Centered,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnchorVisibility {
    Visible,
    PartiallyVisible,
    Offscreen,
    #[default]
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacementOptions {
    pub preferred: Placement,
    pub margin: f64,
    pub gap: f64,
    pub spotlight_padding: f64,
    pub min_card_width: f64,
    pub min_card_height: f64,
}

impl Default for PlacementOptions {
    fn default() -> Self {
        Self {
            preferred: Placement::Auto,
            margin: 8.0,
            gap: 12.0,
            spotlight_padding: 4.0,
            min_card_width: 240.0,
            min_card_height: 220.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CalloutLayout {
    pub callout: Rect,
    pub spotlight: Option<Rect>,
    /// Disjoint rectangles: no compounded dimming where the strips meet.
    pub dimming: Vec<Rect>,
    pub placement: Placement,
    pub anchor_visibility: AnchorVisibility,
    /// True only when the viewport cannot accommodate the readable card beside
    /// its anchor. Hosts can then keep an explicit "Show tool" affordance.
    pub overlaps_target: bool,
    pub compact: bool,
}

fn positive(value: f64, fallback: f64) -> f64 {
    if value.is_finite() {
        value.clamp(0.0, 1_000_000_000.0)
    } else {
        fallback
    }
}

fn safe_viewport(rect: Rect) -> Rect {
    let coordinate = |value: f64| {
        if value.is_finite() {
            value.clamp(-1_000_000_000.0, 1_000_000_000.0)
        } else {
            0.0
        }
    };
    Rect::new(
        coordinate(rect.x),
        coordinate(rect.y),
        positive(rect.width, 0.0),
        positive(rect.height, 0.0),
    )
}

fn clamp_card(x: f64, y: f64, size: Size, area: Rect) -> Rect {
    let width = size.width.min(area.width).max(0.0);
    let height = size.height.min(area.height).max(0.0);
    Rect::new(
        x.clamp(area.x, (area.right() - width).max(area.x)),
        y.clamp(area.y, (area.bottom() - height).max(area.y)),
        width,
        height,
    )
}

/// Computes a readable, bounded card and a clipped spotlight. Geometry is
/// independent of FerroUI and never reads a document or invokes a command.
///
/// The host should clip `target` against its scroll containers first. Missing or
/// entirely offscreen targets produce a centered help card with no false highlight.
/// When no side fits a readable card, a bounded fallback minimizes target overlap.
/// Non-finite/negative layout input is sanitized, so resize/teardown cannot emit
/// invalid native layout coordinates.
pub fn place_callout(
    viewport: Rect,
    target: Option<Rect>,
    preferred_size: Size,
    options: PlacementOptions,
) -> CalloutLayout {
    let viewport = safe_viewport(viewport);
    // Keep an interior even at very small sizes; the card can scroll vertically.
    let margin = positive(options.margin, 8.0)
        .min(viewport.width / 4.0)
        .min(viewport.height / 4.0);
    let safe = viewport.inset(margin);
    let gap = positive(options.gap, 12.0);
    let padding = positive(options.spotlight_padding, 4.0);
    let size = Size::new(
        positive(preferred_size.width, 360.0).min(safe.width),
        positive(preferred_size.height, 420.0).min(safe.height),
    );
    let min_size = Size::new(
        positive(options.min_card_width, 240.0).min(size.width),
        positive(options.min_card_height, 220.0).min(size.height),
    );
    let target = target.filter(|rect| rect.is_valid());
    let clipped = target.and_then(|rect| rect.intersection(viewport));
    let anchor_visibility = match (target, clipped) {
        (None, _) => AnchorVisibility::Missing,
        (Some(_), None) => AnchorVisibility::Offscreen,
        (Some(target), Some(_)) if viewport.contains(target) => AnchorVisibility::Visible,
        _ => AnchorVisibility::PartiallyVisible,
    };
    let spotlight = clipped.and_then(|rect| rect.inflate(padding).intersection(viewport));
    let centered = || {
        clamp_card(
            safe.x + (safe.width - size.width) / 2.0,
            safe.y + (safe.height - size.height) / 2.0,
            size,
            safe,
        )
    };
    let (callout, placement) = if let Some(anchor) =
        spotlight.filter(|_| options.preferred != Placement::Centered)
    {
        let order = match options.preferred {
            Placement::Above => [
                Placement::Above,
                Placement::Below,
                Placement::Right,
                Placement::Left,
            ],
            Placement::Left => [
                Placement::Left,
                Placement::Right,
                Placement::Below,
                Placement::Above,
            ],
            Placement::Right => [
                Placement::Right,
                Placement::Left,
                Placement::Below,
                Placement::Above,
            ],
            _ => [
                Placement::Below,
                Placement::Right,
                Placement::Left,
                Placement::Above,
            ],
        };
        let side = |placement| {
            let area = match placement {
                Placement::Above => Rect::new(
                    safe.x,
                    safe.y,
                    safe.width,
                    (anchor.y - gap - safe.y).max(0.0).min(safe.height),
                ),
                Placement::Below => {
                    let y = (anchor.bottom() + gap).max(safe.y).min(safe.bottom());
                    Rect::new(safe.x, y, safe.width, safe.bottom() - y)
                }
                Placement::Left => Rect::new(
                    safe.x,
                    safe.y,
                    (anchor.x - gap - safe.x).max(0.0).min(safe.width),
                    safe.height,
                ),
                Placement::Right => {
                    let x = (anchor.right() + gap).max(safe.x).min(safe.right());
                    Rect::new(x, safe.y, safe.right() - x, safe.height)
                }
                _ => safe,
            };
            let candidate_size =
                Size::new(size.width.min(area.width), size.height.min(area.height));
            let x = match placement {
                Placement::Left => area.right() - candidate_size.width,
                Placement::Right => area.x,
                _ => anchor.x + (anchor.width - candidate_size.width) / 2.0,
            };
            let y = match placement {
                Placement::Above => area.bottom() - candidate_size.height,
                Placement::Below => area.y,
                _ => anchor.y + (anchor.height - candidate_size.height) / 2.0,
            };
            (clamp_card(x, y, candidate_size, area), placement)
        };
        let candidates = order.map(side);
        if let Some(candidate) = candidates
            .iter()
            .find(|(rect, _)| rect.width >= size.width && rect.height >= size.height)
        {
            *candidate
        } else if let Some(candidate) = candidates
            .iter()
            .filter(|(rect, _)| rect.width >= min_size.width && rect.height >= min_size.height)
            .max_by(|(left, _), (right, _)| left.area().total_cmp(&right.area()))
        {
            *candidate
        } else {
            let candidates = [
                clamp_card(
                    safe.right() - size.width,
                    safe.bottom() - size.height,
                    size,
                    safe,
                ),
                clamp_card(safe.x, safe.bottom() - size.height, size, safe),
                clamp_card(safe.right() - size.width, safe.y, size, safe),
                clamp_card(safe.x, safe.y, size, safe),
                centered(),
            ];
            let rect = candidates
                .into_iter()
                .min_by(|left, right| {
                    let overlap = |rect: Rect| rect.intersection(anchor).map_or(0.0, Rect::area);
                    overlap(*left).total_cmp(&overlap(*right))
                })
                .unwrap_or_else(centered);
            (rect, Placement::Centered)
        }
    } else {
        (centered(), Placement::Centered)
    };
    CalloutLayout {
        callout,
        spotlight,
        dimming: spotlight_regions(viewport, spotlight),
        placement,
        anchor_visibility,
        overlaps_target: spotlight.is_some_and(|target| target.intersection(callout).is_some()),
        compact: callout.width < 340.0 || callout.height < 360.0,
    }
}

/// Splits the dim surface into at most four non-overlapping rectangles around
/// the clipped spotlight. With no visible hole, one rectangle covers the viewport.
pub fn spotlight_regions(viewport: Rect, hole: Option<Rect>) -> Vec<Rect> {
    let viewport = safe_viewport(viewport);
    if !viewport.is_valid() {
        return Vec::new();
    }
    let Some(hole) = hole.and_then(|hole| hole.intersection(viewport)) else {
        return vec![viewport];
    };
    [
        Rect::new(viewport.x, viewport.y, viewport.width, hole.y - viewport.y),
        Rect::new(
            viewport.x,
            hole.bottom(),
            viewport.width,
            viewport.bottom() - hole.bottom(),
        ),
        Rect::new(viewport.x, hole.y, hole.x - viewport.x, hole.height),
        Rect::new(
            hole.right(),
            hole.y,
            viewport.right() - hole.right(),
            hole.height,
        ),
    ]
    .into_iter()
    .filter(|rect| rect.is_valid())
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(view: Rect, target: Option<Rect>) -> CalloutLayout {
        place_callout(
            view,
            target,
            Size::new(360.0, 420.0),
            PlacementOptions::default(),
        )
    }

    #[test]
    fn desktop_card_prefers_a_full_size_side_without_covering_its_tool() {
        let layout = place(
            Rect::new(0.0, 0.0, 1280.0, 800.0),
            Some(Rect::new(200.0, 20.0, 100.0, 44.0)),
        );
        assert_eq!(layout.placement, Placement::Below);
        assert_eq!(layout.callout.width, 360.0);
        assert_eq!(layout.callout.height, 420.0);
        assert!(!layout.overlaps_target);
    }

    #[test]
    fn cards_remain_readable_and_bounded_in_phone_and_landscape_viewports() {
        for (width, height) in [
            (320.0, 568.0),
            (568.0, 320.0),
            (844.0, 390.0),
            (1920.0, 1080.0),
        ] {
            let viewport = Rect::new(12.0, 24.0, width, height);
            for x in [
                viewport.x,
                viewport.x + width / 2.0,
                viewport.right() - 44.0,
            ] {
                for y in [
                    viewport.y,
                    viewport.y + height / 2.0,
                    viewport.bottom() - 44.0,
                ] {
                    let layout = place(viewport, Some(Rect::new(x, y, 44.0, 44.0)));
                    assert!(viewport.contains(layout.callout), "{layout:?}");
                    assert!(layout.callout.width >= 240.0, "{layout:?}");
                    assert!(layout.callout.height >= 220.0, "{layout:?}");
                    assert!(layout.callout.is_valid());
                }
            }
        }
    }

    #[test]
    fn hidden_or_missing_anchors_do_not_create_a_false_spotlight() {
        let viewport = Rect::new(0.0, 0.0, 320.0, 568.0);
        let missing = place(viewport, None);
        assert_eq!(missing.anchor_visibility, AnchorVisibility::Missing);
        assert_eq!(missing.spotlight, None);
        assert_eq!(missing.dimming, vec![viewport]);
        let offscreen = place(viewport, Some(Rect::new(400.0, 700.0, 44.0, 44.0)));
        assert_eq!(offscreen.anchor_visibility, AnchorVisibility::Offscreen);
        assert_eq!(offscreen.spotlight, None);
        assert_eq!(offscreen.placement, Placement::Centered);
        assert_eq!(missing.callout, offscreen.callout);
    }

    #[test]
    fn partially_clipped_anchor_is_clipped_before_adding_spotlight_padding() {
        let viewport = Rect::new(0.0, 0.0, 320.0, 568.0);
        let layout = place(viewport, Some(Rect::new(-30.0, 10.0, 70.0, 44.0)));
        assert_eq!(layout.anchor_visibility, AnchorVisibility::PartiallyVisible);
        assert_eq!(layout.spotlight, Some(Rect::new(0.0, 6.0, 44.0, 52.0)));
    }

    #[test]
    fn full_viewport_anchor_uses_an_explicit_bounded_overlap_fallback() {
        let viewport = Rect::new(0.0, 0.0, 320.0, 568.0);
        let layout = place(viewport, Some(viewport));
        assert_eq!(layout.placement, Placement::Centered);
        assert!(layout.overlaps_target);
        assert!(viewport.contains(layout.callout));
        assert!(layout.dimming.is_empty());
    }

    #[test]
    fn dimming_rectangles_cover_exactly_the_complement_without_double_dimming() {
        let viewport = Rect::new(20.0, 30.0, 320.0, 568.0);
        for hole in [
            Rect::new(10.0, 10.0, 100.0, 100.0),
            Rect::new(80.0, 140.0, 60.0, 44.0),
            viewport,
        ] {
            let clipped = viewport.intersection(hole).unwrap();
            let regions = spotlight_regions(viewport, Some(hole));
            assert!(
                (regions.iter().copied().map(Rect::area).sum::<f64>() + clipped.area()
                    - viewport.area())
                .abs()
                    < 0.001
            );
            for (index, rect) in regions.iter().enumerate() {
                assert!(viewport.contains(*rect));
                assert!(rect.intersection(clipped).is_none());
                for other in regions.iter().skip(index + 1) {
                    assert!(rect.intersection(*other).is_none());
                }
            }
        }
    }

    #[test]
    fn invalid_and_tiny_input_never_emits_nan_infinity_or_negative_sizes() {
        for viewport in [
            Rect::default(),
            Rect::new(f64::NAN, f64::INFINITY, -1.0, 10.0),
            Rect::new(0.0, 0.0, 1.0, 1.0),
            Rect::new(f64::MAX, 0.0, f64::MAX, 1.0),
        ] {
            let layout = place_callout(
                viewport,
                Some(Rect::new(f64::NAN, 1.0, 44.0, 44.0)),
                Size::new(f64::NAN, f64::INFINITY),
                PlacementOptions {
                    margin: f64::NAN,
                    gap: -1.0,
                    ..Default::default()
                },
            );
            assert!(layout.callout.x.is_finite() && layout.callout.y.is_finite());
            assert!(layout.callout.width.is_finite() && layout.callout.width >= 0.0);
            assert!(layout.callout.height.is_finite() && layout.callout.height >= 0.0);
            assert!(safe_viewport(viewport).contains(layout.callout));
            assert_eq!(layout.anchor_visibility, AnchorVisibility::Missing);
        }
    }

    #[test]
    fn preferred_side_is_used_when_it_fits() {
        let layout = place_callout(
            Rect::new(0.0, 0.0, 1400.0, 1000.0),
            Some(Rect::new(650.0, 450.0, 44.0, 44.0)),
            Size::new(320.0, 300.0),
            PlacementOptions {
                preferred: Placement::Left,
                ..Default::default()
            },
        );
        assert_eq!(layout.placement, Placement::Left);
        assert!(!layout.overlaps_target);
    }
}
