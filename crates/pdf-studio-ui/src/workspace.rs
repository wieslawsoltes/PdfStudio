//! Presentation intent and height-aware workspace layout, independent of FerroUI.
//!
//! A resize changes the presentation of a pane, never the user's selected task,
//! pane intent or document. Narrow layouts have one bounded temporary surface.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination {
    Home,
    Tools,
    Workflows,
    Files,
    Document,
    Settings,
}

impl Destination {
    pub fn key(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Tools => "tools",
            Self::Workflows => "workflows",
            Self::Files => "files",
            Self::Document => "document",
            Self::Settings => "settings",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Tools => "All tools",
            Self::Workflows => "Workflows",
            Self::Files => "Files",
            Self::Document => "Document",
            Self::Settings => "Settings",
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
    Layers,
    Accessibility,
    Production,
    Protect,
    Compare,
    Find,
    Stories,
    Attachments,
    Convert,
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
            Self::Layers => "layers",
            Self::Accessibility => "accessibility",
            Self::Production => "production",
            Self::Protect => "protect",
            Self::Compare => "compare-pdf",
            Self::Find => "find-text",
            Self::Stories => "text-stories",
            Self::Attachments => "attachments",
            Self::Convert => "convert",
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
            Self::Layers => "Layers",
            Self::Accessibility => "Accessibility & tags",
            Self::Production => "Print & document production",
            Self::Protect => "Protect & certificates",
            Self::Compare => "Compare documents",
            Self::Find => "Find & replace",
            Self::Stories => "Linked text stories",
            Self::Attachments => "Attachments",
            Self::Convert => "Export to Office",
        }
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
            "layers" => Self::Layers,
            "accessibility" => Self::Accessibility,
            "production" => Self::Production,
            "protect" => Self::Protect,
            "compare-pdf" => Self::Compare,
            "find-text" => Self::Find,
            "text-stories" => Self::Stories,
            "attachments" => Self::Attachments,
            "convert" => Self::Convert,
            _ => return None,
        })
    }

    pub fn document_tools(self) -> bool {
        matches!(
            self,
            Self::Forms
                | Self::Layers
                | Self::Accessibility
                | Self::Production
                | Self::Protect
                | Self::Compare
                | Self::Find
                | Self::Stories
                | Self::Attachments
                | Self::Convert
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Workspace {
    pub destination: Destination,
    pub task: Pane,
    pub pane: Option<Pane>,
    pub navigation_open: bool,
    /// The user's wide-desktop rail preference is independent of transient
    /// navigation. Rotating a phone never restores a stale open menu.
    pub navigation_compact: bool,
    pub focus: bool,
    pub expanded_panel: bool,
    restore_pane: Option<Pane>,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            destination: Destination::Document,
            task: Pane::Edit,
            pane: None,
            navigation_open: false,
            navigation_compact: false,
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

    pub fn toggle_navigation(&mut self, layout: AdaptiveLayout) {
        if layout.width >= 1280.0 && !layout.phone && !layout.focus {
            self.navigation_compact = !self.navigation_compact;
            self.navigation_open = false;
        } else {
            self.navigation_open = !self.navigation_open;
        }
    }

    pub fn navigation_overlay(self, layout: AdaptiveLayout) -> bool {
        self.navigation_open && !layout.navigation_expanded() && !self.focus
    }

    /// Selection describes the retained destination, not whether its drawer is
    /// temporarily covered. Changing selection can close a native overlay menu.
    pub fn navigation_selection(self, destination: Destination) -> &'static str {
        if destination == Destination::Document {
            self.pane.map_or("document", Pane::key)
        } else {
            destination.key()
        }
    }

    /// A transient navigation menu and a task sheet never compete for input.
    /// Hiding either surface preserves the selected task and pane intent.
    pub fn presented_pane(
        self,
        destination: Destination,
        camera_open: bool,
        operation: bool,
        layout: AdaptiveLayout,
    ) -> Option<Pane> {
        if destination == Destination::Document
            && !camera_open
            && !self.focus
            && !self.navigation_overlay(layout)
            && !(layout.phone && operation)
        {
            self.pane
        } else {
            None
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
                self.show_document(true);
            }
            "tool"
            | "pdf-object-mode"
            | "pdf-object-path-mode"
            | "auto-crop"
            | "page-layout"
            | "view-cover" => self.show_document(temporary_panes),
            "select-page" if temporary_panes && self.pane == Some(Pane::Pages) => {
                self.pane = None;
            }
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavigationPresentation {
    Expanded,
    Compact,
    Overlay,
    Hidden,
}

/// Lazily inspect the currently selected immutable PDF revision. Failed reads
/// require an explicit retry. A changed identity or an observed invalidation of
/// previously loaded details rearms the request; a failed false-to-false read
/// never does so by itself.
#[derive(Debug, Default)]
pub struct InspectionGate {
    identity: Option<(String, String, String, u64)>,
    requested: bool,
    loaded: bool,
}

impl InspectionGate {
    pub fn should_request(
        &mut self,
        binding: (&str, &str, &str, u64),
        active: bool,
        loaded: bool,
        busy: bool,
    ) -> bool {
        let (document, model_page, source, page) = binding;
        let identity = (!source.is_empty()).then(|| {
            (
                document.to_owned(),
                model_page.to_owned(),
                source.to_owned(),
                page,
            )
        });
        if identity != self.identity {
            self.identity = identity;
            self.requested = false;
        } else if self.loaded && !loaded {
            self.requested = false;
        }
        self.loaded = loaded;
        if active && self.identity.is_some() && !loaded && !busy && !self.requested {
            self.requested = true;
            true
        } else {
            false
        }
    }
}

#[derive(Clone, Copy)]
pub struct InspectionNeed<'a> {
    pub binding: (&'a str, &'a str, &'a str, u64),
    pub active: bool,
    pub loaded: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectionRequest {
    Pdf,
    DocumentTools,
}

/// Both inspectors share the host's single document-operation slot. Select one
/// request per observed state, rather than consuming both gates before a queued
/// host command has had the opportunity to publish its busy state.
#[derive(Debug, Default)]
pub struct InspectionCoordinator {
    pdf: InspectionGate,
    tools: InspectionGate,
}

impl InspectionCoordinator {
    pub fn next(
        &mut self,
        pdf: InspectionNeed<'_>,
        tools: InspectionNeed<'_>,
        busy: bool,
    ) -> Option<InspectionRequest> {
        let pdf_request = self
            .pdf
            .should_request(pdf.binding, pdf.active, pdf.loaded, busy);
        // Observe both identities even while busy or while the PDF read wins.
        // This keeps undo/redo invalidation correct without consuming a deferred
        // document-tools request that the busy host would otherwise discard.
        let tools_request = self.tools.should_request(
            tools.binding,
            tools.active,
            tools.loaded,
            busy || pdf_request,
        );
        if pdf_request {
            Some(InspectionRequest::Pdf)
        } else if tools_request {
            Some(InspectionRequest::DocumentTools)
        } else {
            None
        }
    }
}

impl NavigationPresentation {
    pub fn key(self) -> &'static str {
        match self {
            Self::Expanded => "expanded",
            Self::Compact => "compact",
            Self::Overlay => "overlay",
            Self::Hidden => "hidden",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdaptiveLayout {
    pub width: f64,
    pub height: f64,
    pub phone: bool,
    pub focus: bool,
    pub short_height: bool,
    pub docked: bool,
    pub navigation_width: f64,
    pub navigation_presentation: NavigationPresentation,
    pub panel_width: f64,
    pub header_height: f64,
    pub status_height: f64,
    pub taskbar_height: f64,
}

impl AdaptiveLayout {
    pub fn new(width: f64, height: f64, focus: bool, editor: bool, operation: bool) -> Self {
        let width = finite_dimension(width, 1280.0);
        let height = finite_dimension(height, 900.0);
        let short_height = height < 500.0;
        let phone = width < 640.0 || (short_height && width < 1000.0);
        let navigation_presentation = if focus {
            NavigationPresentation::Hidden
        } else if phone {
            NavigationPresentation::Overlay
        } else if width >= 1280.0 {
            NavigationPresentation::Expanded
        } else {
            NavigationPresentation::Compact
        };
        let navigation_width = match navigation_presentation {
            NavigationPresentation::Expanded => 224.0,
            NavigationPresentation::Compact => 56.0,
            _ => 0.0,
        };
        let available = (width - navigation_width).max(0.0);
        let docked = !phone && width >= 760.0 && height >= 560.0;
        Self {
            width,
            height,
            phone,
            focus,
            short_height,
            docked,
            navigation_width,
            navigation_presentation,
            panel_width: (available * 0.34).clamp(292.0, 360.0).min(available),
            header_height: if focus || short_height { 48.0 } else { 56.0 },
            status_height: if focus || short_height {
                0.0
            } else if phone {
                20.0
            } else {
                24.0
            },
            taskbar_height: if phone && editor && !focus && !operation {
                60.0
            } else {
                0.0
            },
        }
    }

    pub fn with_navigation(mut self, compact: bool) -> Self {
        if compact && self.navigation_presentation == NavigationPresentation::Expanded {
            self.navigation_presentation = NavigationPresentation::Compact;
            self.navigation_width = 56.0;
            let available = (self.width - self.navigation_width).max(0.0);
            self.panel_width = (available * 0.34).clamp(292.0, 360.0).min(available);
        }
        self
    }

    pub fn navigation_expanded(self) -> bool {
        self.navigation_presentation == NavigationPresentation::Expanded
    }

    pub fn with_navigation_overlay(mut self, open: bool) -> Self {
        if open && self.phone {
            self.taskbar_height = 0.0;
        }
        self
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
            let available = self.width - self.navigation_width;
            self.panel_width = (available * 0.54)
                .clamp(360.0, 680.0)
                .min((available - 360.0).max(292.0));
        }
        self
    }

    /// The page bar is secondary chrome on a short viewport. View settings
    /// remain in Document actions and the application navigation.
    pub fn pagebar_height(self) -> f64 {
        if self.short_height {
            0.0
        } else {
            44.0
        }
    }

    pub fn body_height(self) -> f64 {
        (self.height - self.header_height - self.status_height - self.taskbar_height).max(0.0)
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
            Some(_) if self.docked => "right",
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
                assert!(w - l.navigation_width - l.panel_width >= 360.0);
            }
            assert!(l.body_height() > 0.0);
        }
    }

    #[test]
    fn expanded_drawers_preserve_document_room_and_close_restores_intent() {
        for width in [760.0, 1024.0, 1280.0, 1920.0] {
            let layout = AdaptiveLayout::new(width, 900.0, false, true, false).expanded(true);
            assert!(width - layout.navigation_width - layout.panel_width >= 360.0);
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
        workspace.open(Pane::Scan);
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
        assert_eq!(w.task, Pane::Edit);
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
        assert_eq!(w.task, Pane::Edit);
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

    #[test]
    fn navigation_adapts_without_losing_the_desktop_preference() {
        let wide = AdaptiveLayout::new(1280.0, 900.0, false, true, false);
        assert_eq!(
            wide.navigation_presentation,
            NavigationPresentation::Expanded
        );
        assert_eq!(wide.navigation_width, 224.0);
        let medium = AdaptiveLayout::new(1024.0, 768.0, false, true, false);
        assert_eq!(
            medium.navigation_presentation,
            NavigationPresentation::Compact
        );
        assert_eq!(medium.navigation_width, 56.0);
        let phone = AdaptiveLayout::new(390.0, 844.0, false, true, false);
        assert_eq!(
            phone.navigation_presentation,
            NavigationPresentation::Overlay
        );
        assert_eq!(phone.navigation_width, 0.0);
        assert_eq!(
            AdaptiveLayout::new(1600.0, 1000.0, true, true, false).navigation_presentation,
            NavigationPresentation::Hidden
        );

        let mut workspace = Workspace::default();
        workspace.toggle_navigation(wide);
        assert!(workspace.navigation_compact && !workspace.navigation_open);
        let compact = wide.with_navigation(workspace.navigation_compact);
        assert_eq!(compact.navigation_width, 56.0);
        workspace.navigate(Destination::Settings);
        workspace.toggle_navigation(phone);
        assert!(workspace.navigation_overlay(phone));
        assert!(workspace.navigation_compact);
        assert!(workspace.dismiss_visible(false));
        assert!(!workspace.navigation_open && workspace.navigation_compact);
        workspace.toggle_navigation(compact);
        assert!(!workspace.navigation_compact && !workspace.navigation_open);
    }

    #[test]
    fn overlay_navigation_hides_the_sheet_and_restores_its_intent() {
        let mut workspace = Workspace::default();
        workspace.open(Pane::Comments);
        let phone = AdaptiveLayout::new(390.0, 844.0, false, true, false);
        assert_eq!(
            workspace.presented_pane(Destination::Document, false, false, phone),
            Some(Pane::Comments)
        );
        workspace.toggle_navigation(phone);
        assert_eq!(
            workspace.presented_pane(Destination::Document, false, false, phone),
            None
        );
        assert_eq!(
            workspace.navigation_selection(Destination::Document),
            "comments"
        );
        assert_eq!(
            phone
                .with_navigation_overlay(workspace.navigation_overlay(phone))
                .taskbar_height,
            0.0
        );
        assert_eq!(workspace.pane, Some(Pane::Comments));
        assert!(workspace.dismiss_visible(false));
        assert_eq!(
            workspace.navigation_selection(Destination::Document),
            "comments"
        );
        assert_eq!(
            workspace.presented_pane(Destination::Document, false, false, phone),
            Some(Pane::Comments)
        );
        assert_eq!(
            workspace.presented_pane(Destination::Files, false, false, phone),
            None
        );
        assert_eq!(
            workspace.presented_pane(Destination::Settings, false, false, phone),
            None
        );
    }

    #[test]
    fn pdf_object_selection_reveals_the_phone_canvas_and_retains_desktop_properties() {
        for command in ["pdf-object-mode", "pdf-object-path-mode"] {
            for temporary in [false, true] {
                let mut workspace = Workspace::default();
                workspace.open(Pane::Edit);
                workspace.before_command(command, temporary);
                assert_eq!(workspace.destination, Destination::Document);
                assert_eq!(
                    workspace.pane,
                    if temporary { None } else { Some(Pane::Edit) }
                );
            }
        }
    }

    #[test]
    fn opening_content_starts_with_the_document_and_all_drawers_share_one_side() {
        for command in ["sample", "import", "open-project", "add-blank"] {
            for temporary in [false, true] {
                let mut workspace = Workspace::default();
                workspace.open(Pane::Document);
                workspace.before_command(command, temporary);
                assert_eq!(workspace.destination, Destination::Document);
                assert_eq!(workspace.pane, None);
            }
        }
        let desktop = AdaptiveLayout::new(1280.0, 900.0, false, true, false);
        for pane in [
            Pane::Tools,
            Pane::Scan,
            Pane::Annotate,
            Pane::Edit,
            Pane::Forms,
            Pane::Sign,
            Pane::Ocr,
            Pane::Pages,
            Pane::Comments,
            Pane::Export,
            Pane::Document,
            Pane::View,
        ] {
            assert_eq!(desktop.presentation(Some(pane)), "right");
        }
    }

    #[test]
    fn inspection_waits_for_visible_idle_work_and_does_not_retry_failed_reads() {
        let mut gate = InspectionGate::default();
        let original = ("document-a", "model-page-a", "source-a", 0);
        assert!(!gate.should_request(original, false, false, false));
        assert!(!gate.should_request(original, true, false, true));
        assert!(gate.should_request(original, true, false, false));
        assert!(!gate.should_request(original, true, false, false));
        assert!(!gate.should_request(original, false, false, false));
        assert!(!gate.should_request(original, true, false, false));
        // Applying an edit can populate a new revision while the host is busy.
        // Undo must inspect the original revision again even if it was seen before.
        assert!(!gate.should_request(
            ("document-a", "model-page-a", "source-b", 0),
            true,
            true,
            true
        ));
        assert!(gate.should_request(original, true, false, false));
        assert!(gate.should_request(
            ("document-a", "model-page-a", "source-a", 1),
            true,
            false,
            false
        ));
        assert!(!gate.should_request(("document-a", "model-page-a", "", 0), true, false, false));
    }

    #[test]
    fn inspection_follows_duplicate_page_and_project_identity() {
        let mut gate = InspectionGate::default();
        let original = ("document-a", "page-a", "same-source", 0);
        assert!(gate.should_request(original, true, false, false));
        assert!(!gate.should_request(original, true, true, false));
        // Two project pages can reference the same page in an immutable PDF.
        let duplicate = ("document-a", "page-b", "same-source", 0);
        assert!(gate.should_request(duplicate, true, false, false));
        assert!(!gate.should_request(duplicate, true, false, false));
        assert!(gate.should_request(original, true, false, false));
        // Imported/copied projects may retain their model page IDs too.
        let project_copy = ("document-b", "page-a", "same-source", 0);
        assert!(gate.should_request(project_copy, true, false, false));
        assert!(!gate.should_request(project_copy, true, false, false));
    }

    fn inspection_need(source: &str, loaded: bool) -> InspectionNeed<'_> {
        InspectionNeed {
            binding: ("document", "page", source, 0),
            active: true,
            loaded,
        }
    }

    #[test]
    fn forms_inspection_serializes_two_reads_when_busy_transitions_are_coalesced() {
        let mut coordinator = InspectionCoordinator::default();
        let missing = inspection_need("original", false);
        let loaded = inspection_need("original", true);
        assert_eq!(
            coordinator.next(missing, missing, false),
            Some(InspectionRequest::Pdf)
        );
        // No intermediate busy=true observation: the PDF's loaded flag is the
        // completion signal and must wake the deferred tools read exactly once.
        assert_eq!(
            coordinator.next(loaded, missing, false),
            Some(InspectionRequest::DocumentTools)
        );
        assert_eq!(coordinator.next(loaded, loaded, false), None);
        assert_eq!(coordinator.next(loaded, loaded, false), None);
    }

    #[test]
    fn failed_inspection_does_not_consume_or_starve_the_other_inspector() {
        let mut coordinator = InspectionCoordinator::default();
        let missing = inspection_need("original", false);
        assert_eq!(
            coordinator.next(missing, missing, false),
            Some(InspectionRequest::Pdf)
        );
        // The effect observes the attempt epoch even when busy, loaded and the
        // error text are unchanged after failure. Run the other first attempt.
        assert_eq!(
            coordinator.next(missing, missing, false),
            Some(InspectionRequest::DocumentTools)
        );
        assert_eq!(coordinator.next(missing, missing, false), None);
        let loaded = inspection_need("original", true);
        assert_eq!(coordinator.next(missing, loaded, false), None);

        let mut coordinator = InspectionCoordinator::default();
        let inactive = InspectionNeed {
            active: false,
            ..missing
        };
        assert_eq!(
            coordinator.next(inactive, missing, false),
            Some(InspectionRequest::DocumentTools)
        );
        // A failed tools read cannot prevent opening the basic Forms inspector.
        assert_eq!(
            coordinator.next(missing, missing, false),
            Some(InspectionRequest::Pdf)
        );
        assert_eq!(coordinator.next(missing, missing, false), None);
    }

    #[test]
    fn inspection_coordinator_follows_undo_redo_and_observes_busy_identity_changes() {
        let mut coordinator = InspectionCoordinator::default();
        for source in ["original", "edited", "original", "edited"] {
            let missing = inspection_need(source, false);
            let loaded = inspection_need(source, true);
            // Either document work or storage can own the shared busy slot.
            assert_eq!(coordinator.next(missing, missing, true), None);
            assert_eq!(
                coordinator.next(missing, missing, false),
                Some(InspectionRequest::Pdf)
            );
            assert_eq!(coordinator.next(loaded, missing, true), None);
            assert_eq!(
                coordinator.next(loaded, missing, false),
                Some(InspectionRequest::DocumentTools)
            );
            assert_eq!(coordinator.next(loaded, loaded, false), None);
        }
    }

    #[test]
    fn inspection_rearms_loaded_details_after_a_model_edit_without_an_identity_change() {
        let mut coordinator = InspectionCoordinator::default();
        let missing = inspection_need("original", false);
        let loaded = inspection_need("original", true);
        assert_eq!(
            coordinator.next(missing, missing, false),
            Some(InspectionRequest::Pdf)
        );
        assert_eq!(
            coordinator.next(loaded, missing, false),
            Some(InspectionRequest::DocumentTools)
        );
        assert_eq!(coordinator.next(loaded, loaded, false), None);
        // A title or annotation edit replaces History.document while retaining
        // the PDF source ID. The tools snapshot explicitly invalidates its read.
        assert_eq!(
            coordinator.next(loaded, missing, false),
            Some(InspectionRequest::DocumentTools)
        );
        assert_eq!(coordinator.next(loaded, missing, false), None);
        // A successful manual retry may subsequently be invalidated again.
        assert_eq!(coordinator.next(loaded, loaded, false), None);
        assert_eq!(
            coordinator.next(loaded, missing, false),
            Some(InspectionRequest::DocumentTools)
        );
    }

    #[test]
    fn inactive_or_storage_busy_inspection_does_not_consume_a_request() {
        let mut coordinator = InspectionCoordinator::default();
        let missing = inspection_need("original", false);
        let inactive = InspectionNeed {
            active: false,
            ..missing
        };
        assert_eq!(coordinator.next(inactive, inactive, false), None);
        for (document_busy, storage_busy) in [(true, false), (false, true), (true, true)] {
            assert_eq!(
                coordinator.next(missing, missing, document_busy || storage_busy),
                None
            );
        }
        assert_eq!(
            coordinator.next(missing, missing, false),
            Some(InspectionRequest::Pdf)
        );
    }
}
