//! Presentation intent and height-aware workspace layout, independent of FerroUI.
//!
//! A resize changes the presentation of a pane, never the user's selected task,
//! pane intent or document. Narrow layouts have one bounded temporary surface.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination {
    Home,
    Tools,
    Files,
    Document,
}

impl Destination {
    pub fn key(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Tools => "tools",
            Self::Files => "files",
            Self::Document => "document",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Tools,
    Scan,
    Annotate,
    Edit,
    Forms,
    Sign,
    Ocr,
    Pages,
    Comments,
    Export,
    Document,
    View,
}

impl Pane {
    pub fn key(self) -> &'static str {
        match self {
            Self::Tools => "tools",
            Self::Scan => "adjust",
            Self::Annotate => "annotate",
            Self::Edit => "edit",
            Self::Forms => "forms",
            Self::Sign => "sign",
            Self::Ocr => "ocr",
            Self::Pages => "pages",
            Self::Comments => "comments",
            Self::Export => "export",
            Self::Document => "document",
            Self::View => "view",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Tools => "All tools",
            Self::Scan => "Scan & clean",
            Self::Annotate => "Annotate",
            Self::Edit => "Edit PDF",
            Self::Forms => "Fill & prepare forms",
            Self::Sign => "E-sign",
            Self::Ocr => "Recognize text",
            Self::Pages => "Organize pages",
            Self::Comments => "Comments",
            Self::Export => "Save & export",
            Self::Document => "Document actions",
            Self::View => "View settings",
        }
    }

    pub fn is_left(self) -> bool {
        matches!(
            self,
            Self::Tools
                | Self::Scan
                | Self::Annotate
                | Self::Ocr
                | Self::Edit
                | Self::Forms
                | Self::Sign
        )
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "adjust" => Self::Scan,
            "annotate" => Self::Annotate,
            "edit" => Self::Edit,
            "forms" => Self::Forms,
            "sign" => Self::Sign,
            "ocr" => Self::Ocr,
            "pages" => Self::Pages,
            "comments" => Self::Comments,
            "export" => Self::Export,
            "view" => Self::View,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Workspace {
    pub destination: Destination,
    pub task: Pane,
    pub pane: Option<Pane>,
    pub navigation_open: bool,
    pub focus: bool,
    pub expanded_panel: bool,
    restore_pane: Option<Pane>,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            destination: Destination::Document,
            task: Pane::Scan,
            pane: Some(Pane::Scan),
            navigation_open: false,
            focus: false,
            expanded_panel: false,
            restore_pane: None,
        }
    }
}

impl Workspace {
    pub fn navigate(&mut self, destination: Destination) {
        self.destination = destination;
        self.navigation_open = false;
        self.focus = false;
        self.restore_pane = None;
    }

    pub fn open(&mut self, pane: Pane) {
        self.navigate(Destination::Document);
        if matches!(
            pane,
            Pane::Scan | Pane::Annotate | Pane::Ocr | Pane::Edit | Pane::Forms | Pane::Sign
        ) {
            self.task = pane;
        }
        self.pane = Some(pane);
    }

    pub fn toggle(&mut self, pane: Pane) {
        if self.pane == Some(pane) && self.destination == Destination::Document && !self.focus {
            self.pane = None;
        } else {
            self.open(pane);
        }
    }

    pub fn show_document(&mut self, temporary_panes: bool) {
        self.navigate(Destination::Document);
        if temporary_panes {
            self.pane = None;
        }
    }

    pub fn toggle_focus(&mut self) {
        if self.focus {
            self.focus = false;
            self.pane = self.restore_pane.take();
        } else {
            self.destination = Destination::Document;
            self.navigation_open = false;
            self.restore_pane = self.pane.take();
            self.focus = true;
        }
    }

    /// Escape closes exactly one presentation level. The host handles the
    /// active document operation only when this returns false.
    #[cfg(test)]
    pub fn dismiss(&mut self) -> bool {
        self.dismiss_visible(true)
    }

    pub fn dismiss_visible(&mut self, pane_visible: bool) -> bool {
        if self.navigation_open {
            self.navigation_open = false;
        } else if pane_visible && self.pane.is_some() && self.destination == Destination::Document {
            self.pane = None;
        } else if self.focus {
            self.toggle_focus();
        } else {
            return false;
        }
        true
    }

    /// Observe UI intent, including choosing the already-active tool. Reacting
    /// only to a changed host snapshot would strand that choice behind a sheet.
    pub fn before_command(&mut self, kind: &str, temporary_panes: bool) {
        match kind {
            "new-document" => {
                self.navigate(Destination::Home);
                self.pane = None;
            }
            "camera" => {
                self.show_document(true);
            }
            "sample" | "import" | "open-project" | "add-blank" => {
                self.show_document(temporary_panes);
                if !temporary_panes && self.pane.is_none() {
                    self.pane = Some(self.task);
                }
            }
            "tool" | "auto-crop" | "page-layout" | "view-cover" => {
                self.show_document(temporary_panes)
            }
            "select-page" if temporary_panes && self.pane == Some(Pane::Pages) => {
                self.pane = None;
            }
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdaptiveLayout {
    pub width: f64,
    pub height: f64,
    pub phone: bool,
    pub short_height: bool,
    pub docked: bool,
    pub navigation_width: f64,
    pub utility_width: f64,
    pub panel_width: f64,
    pub header_height: f64,
    pub command_height: f64,
    pub status_height: f64,
    pub taskbar_height: f64,
}

impl AdaptiveLayout {
    pub fn new(width: f64, height: f64, focus: bool, editor: bool, operation: bool) -> Self {
        let width = finite_dimension(width, 1280.0);
        let height = finite_dimension(height, 900.0);
        let short_height = height < 500.0;
        let phone = width < 640.0 || (short_height && width < 1000.0);
        let navigation_width = if phone || focus { 0.0 } else { 56.0 };
        let utility_width = if phone || focus || !editor { 0.0 } else { 48.0 };
        let available = (width - navigation_width - utility_width).max(0.0);
        let docked = !phone && width >= 760.0 && height >= 560.0;
        Self {
            width,
            height,
            phone,
            short_height,
            docked,
            navigation_width,
            utility_width,
            panel_width: (available * 0.34).clamp(292.0, 360.0).min(available),
            header_height: if focus || short_height { 48.0 } else { 56.0 },
            command_height: if phone || focus { 0.0 } else { 48.0 },
            status_height: if focus || short_height {
                0.0
            } else if phone {
                20.0
            } else {
                26.0
            },
            taskbar_height: if phone && editor && !focus && !operation {
                60.0
            } else {
                0.0
            },
        }
    }

    pub fn size_class(self) -> &'static str {
        if self.phone {
            "phone"
        } else if self.width < 1024.0 {
            "tablet"
        } else if self.width < 1440.0 {
            "desktop"
        } else {
            "wide"
        }
    }

    pub fn temporary_panes(self) -> bool {
        !self.docked
    }

    /// A keyboard can leave a landscape phone with only a few text rows.
    /// Give the current sheet the space occupied by background navigation; its
    /// own Close button remains visible and restores the ordinary chrome.
    pub fn with_panel(mut self, visible: bool) -> Self {
        if visible && self.phone && self.short_height {
            self.taskbar_height = 0.0;
            if self.height < 240.0 {
                self.header_height = 0.0;
            }
        }
        self
    }

    /// Larger drawers give complex editing and signing forms room while
    /// retaining at least 360 logical pixels for the document when docked.
    pub fn expanded(mut self, expanded: bool) -> Self {
        if expanded && self.docked {
            let available = self.width - self.navigation_width - self.utility_width;
            self.panel_width = (available * 0.54)
                .clamp(360.0, 680.0)
                .min((available - 360.0).max(292.0));
        }
        self
    }

    /// The page bar is secondary chrome on a short viewport. View settings
    /// remain in Document actions on phones and in the desktop utility rail.
    pub fn pagebar_height(self) -> f64 {
        if self.short_height {
            0.0
        } else {
            44.0
        }
    }

    pub fn body_height(self) -> f64 {
        (self.height
            - self.header_height
            - self.command_height
            - self.status_height
            - self.taskbar_height)
            .max(0.0)
    }

    pub fn sheet_height(self) -> f64 {
        if self.short_height {
            self.body_height()
        } else {
            (self.body_height() * 0.78)
                .clamp(240.0, 620.0)
                .min(self.body_height())
        }
    }

    pub fn sheet_width(self) -> f64 {
        let available = (self.width - self.navigation_width).max(0.0);
        if self.short_height || !self.phone {
            380.0_f64.min(available)
        } else {
            available
        }
    }

    pub fn presentation(self, pane: Option<Pane>) -> &'static str {
        match pane {
            None => "none",
            Some(pane) if self.docked => {
                if pane.is_left() {
                    "left"
                } else {
                    "right"
                }
            }
            Some(_) if self.short_height || !self.phone => "side-sheet",
            Some(_) => "bottom-sheet",
        }
    }
}

fn finite_dimension(value: f64, fallback: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value.min(16384.0)
    } else {
        fallback
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_supported_viewport_has_bounded_panels_and_document_space() {
        for (w, h) in [
            (320., 568.),
            (390., 844.),
            (844., 390.),
            (768., 1024.),
            (1024., 768.),
            (1280., 900.),
            (1600., 1000.),
            (390., 300.),
        ] {
            let l = AdaptiveLayout::new(w, h, false, true, false);
            assert!(l.sheet_height() <= l.body_height());
            assert!(l.sheet_width() + l.navigation_width <= w);
            if l.docked {
                assert!(w - l.navigation_width - l.utility_width - l.panel_width >= 360.0);
            }
            assert!(l.body_height() > 0.0);
        }
    }

    #[test]
    fn expanded_drawers_preserve_document_room_and_close_restores_intent() {
        for width in [760.0, 1024.0, 1280.0, 1920.0] {
            let layout = AdaptiveLayout::new(width, 900.0, false, true, false).expanded(true);
            assert!(
                width - layout.navigation_width - layout.utility_width - layout.panel_width
                    >= 360.0
            );
        }
        let mut workspace = Workspace::default();
        workspace.open(Pane::View);
        workspace.expanded_panel = true;
        workspace.before_command("page-layout", true);
        assert_eq!(workspace.pane, None);
        assert!(workspace.expanded_panel);
        workspace.open(Pane::Comments);
        assert_eq!(workspace.pane, Some(Pane::Comments));
    }

    #[test]
    fn short_height_does_not_lose_document_space_to_secondary_page_chrome() {
        for (width, height) in [(390.0, 300.0), (844.0, 390.0)] {
            let layout = AdaptiveLayout::new(width, height, false, true, false);
            assert_eq!(layout.pagebar_height(), 0.0);
            // The existing editing context row retains its touch commands.
            assert!(layout.body_height() - 48.0 - layout.pagebar_height() >= 128.0);
        }
        assert_eq!(
            AdaptiveLayout::new(390.0, 844.0, false, true, false).pagebar_height(),
            44.0
        );
        assert_eq!(
            AdaptiveLayout::new(1280.0, 900.0, false, true, false).pagebar_height(),
            44.0
        );
    }

    #[test]
    fn landscape_phone_and_keyboard_use_height_not_just_width() {
        let landscape = AdaptiveLayout::new(844., 390., false, true, false);
        assert!(landscape.phone && landscape.short_height && !landscape.docked);
        assert_eq!(landscape.presentation(Some(Pane::Annotate)), "side-sheet");
        assert_eq!(
            AdaptiveLayout::new(390., 300., false, true, false).status_height,
            0.0
        );
        assert_eq!(
            AdaptiveLayout::new(768., 1024., false, true, false).size_class(),
            "tablet"
        );
    }

    #[test]
    fn hidden_pane_does_not_consume_escape_from_an_active_operation() {
        let mut workspace = Workspace::default();
        assert!(!workspace.dismiss_visible(false));
        assert_eq!(workspace.pane, Some(Pane::Scan));
        workspace.navigation_open = true;
        assert!(workspace.dismiss_visible(false));
        assert!(!workspace.navigation_open);
        assert_eq!(workspace.pane, Some(Pane::Scan));
    }

    #[test]
    fn landscape_keyboard_gives_current_sheet_room_for_close_and_an_input() {
        let layout = AdaptiveLayout::new(844.0, 140.0, false, true, false).with_panel(true);
        assert_eq!(layout.taskbar_height, 0.0);
        assert_eq!(layout.header_height, 0.0);
        assert!(layout.sheet_height() >= 44.0 + 44.0 + 34.0);
    }

    #[test]
    fn resize_preserves_closed_panel_and_active_task_intent() {
        let mut w = Workspace::default();
        w.open(Pane::Comments);
        for (width, height) in [(1600., 1000.), (390., 844.), (844., 390.), (1024., 768.)] {
            let l = AdaptiveLayout::new(width, height, w.focus, true, false);
            assert_ne!(l.presentation(w.pane), "none");
            assert_eq!(w.pane, Some(Pane::Comments));
        }
        assert!(w.dismiss());
        assert_eq!(
            AdaptiveLayout::new(1600., 1000., false, true, false).presentation(w.pane),
            "none"
        );
        assert_eq!(w.task, Pane::Scan);
    }

    #[test]
    fn choosing_same_tool_returns_to_canvas_and_escape_unwinds_one_level() {
        let mut w = Workspace::default();
        w.open(Pane::Annotate);
        w.before_command("tool", true);
        assert_eq!(w.pane, None);
        w.open(Pane::Comments);
        w.navigation_open = true;
        assert!(w.dismiss());
        assert_eq!(w.pane, Some(Pane::Comments));
        assert!(w.dismiss());
        assert_eq!(w.pane, None);
        assert!(!w.dismiss());
    }

    #[test]
    fn focus_restores_previous_pane_and_navigation_does_not_change_document() {
        let mut w = Workspace::default();
        w.open(Pane::Comments);
        w.toggle_focus();
        assert!(w.focus && w.pane.is_none());
        assert!(w.dismiss());
        assert!(!w.focus);
        assert_eq!(w.pane, Some(Pane::Comments));
        w.navigate(Destination::Files);
        assert_eq!(w.task, Pane::Scan);
        w.show_document(true);
        assert_eq!(w.destination, Destination::Document);
        assert_eq!(w.pane, None);
    }

    #[test]
    fn invalid_viewport_values_do_not_produce_nonfinite_layouts() {
        let l = AdaptiveLayout::new(f64::NAN, f64::INFINITY, false, true, false);
        assert_eq!((l.width, l.height), (1280., 900.));
        assert!(l.body_height().is_finite());
    }
}
