//! Keep only the WinUI theme units the declarative UI creates.
fn main() {
    ferroui_build::Build::from_env()
        .type_system(ferroui_build::TypeSystem::Model)
        .theme("WinUITheme")
        .theme_roots(&[
            "Button",
            "TextBlock",
            "TextBox",
            "CheckBox",
            "ScrollViewer",
            "Slider",
            "ProgressBar",
            "ComboBox",
            "ComboBoxItem",
            "ToolTip",
            "Expander",
            "NavigationView",
            "NavigationViewItem",
            "PathIcon",
            "ToggleButton",
        ])
        .run();
}
