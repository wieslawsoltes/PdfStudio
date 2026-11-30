//! Shared layout and typography for the Fluent application workspace.
//!
//! Control templates, colors, focus visuals and interaction states remain owned
//! by the WinUI theme. These values describe application composition only.

pub const PAGE_GUTTER: f64 = 24.0;
pub const COMPACT_GUTTER: f64 = 16.0;
pub const SECTION_GAP: f64 = 24.0;
pub const ITEM_GAP: f64 = 12.0;
pub const ACTION_GAP: f64 = 8.0;
/// A label belongs to its control; distinct fields use ITEM_GAP instead.
pub const FIELD_GAP: f64 = 4.0;
/// Shared inset between an expander's native header and its application content.
pub const GROUP_INSET: f64 = 12.0;
pub const ACTION_ICON_SIZE: f64 = 18.0;
pub const CONTROL_MIN: f64 = 44.0;
pub const PAGE_MAX_WIDTH: f64 = 1120.0;
pub const SETTINGS_MAX_WIDTH: f64 = 800.0;
pub const FORM_FIELD_MAX_WIDTH: f64 = 360.0;
pub const PAGE_TITLE_SIZE: f64 = 28.0;
pub const SECTION_TITLE_SIZE: f64 = 16.0;
pub const BODY_SIZE: f64 = 14.0;
pub const CAPTION_SIZE: f64 = 13.0;

pub fn page_gutter(available_width: f64) -> f64 {
    if available_width < 600.0 {
        COMPACT_GUTTER
    } else {
        PAGE_GUTTER
    }
}

pub fn page_content_width(available_width: f64) -> f64 {
    (available_width - page_gutter(available_width) * 2.0)
        .max(1.0)
        .min(PAGE_MAX_WIDTH)
}
