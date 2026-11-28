//! Scan correction and PDF output controls using the built-in WinUI templates.

use crate::{command, dispatch, state::UiSnapshot, widgets::*};
use ferroui_base::layout::{HorizontalAlignment, Orientation};
use ferroui_controls::primitives::{SelectingItemsControl, ToggleButton};
use ferroui_controls::TextBox;
use ferroui_view::prelude::*;
use serde_json::json;

fn adjustment(label: &'static str, key: &'static str, value: f64, min: f64, max: f64) -> Element {
    rsx! {
        StackPanel { spacing: 2.0,
            Grid { column_definitions: "*,Auto",
                TextBlock { text: label, font_size: 12.0 }
                TextBlock { Grid.column: 1, text: format!("{value:.0}"), font_size: 11.0, foreground: "#626d7c" }
            }
            Slider { name: format!("adjust-{key}"), minimum: min, maximum: max, value: value,
                AutomationProperties.name: Some(label.to_string()),
                small_change: 1.0, large_change: 10.0,
                on_value_changed: move |e| dispatch(json!({"type":"adjust","key":key,"value":e.new_value()})) }
        }
    }
}

fn choice(
    label: &'static str,
    kind: &'static str,
    key: &'static str,
    values: &'static [(&'static str, &'static str)],
    selected: &str,
) -> Element {
    let index = values
        .iter()
        .position(|(value, _)| *value == selected)
        .unwrap_or(0) as i32;
    let control = combo_box()
        .name(format!("{kind}-{key}"))
        .automation_properties_name(Some(label.to_string()))
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .selected_index(index)
        .on_changed(
            SelectingItemsControl::selected_index_property(),
            move |index| {
                if let Some((value, _)) = values.get(*index as usize) {
                    dispatch(json!({"type":kind,"key":key,"value":value}));
                }
            },
        )
        .children(
            values
                .iter()
                .map(|(_, label)| combo_box_item().child(*label).into_element())
                .collect::<Vec<_>>(),
        );
    stack_panel()
        .spacing(5.0)
        .children([caption(label), control.into_element()])
        .into_element()
}

fn export_slider(
    label: &'static str,
    key: &'static str,
    value: f64,
    min: f64,
    max: f64,
) -> Element {
    rsx! {
        StackPanel { spacing: 2.0,
            TextBlock { text: format!("{label}  {value:.0}"), font_size: 12.0 }
            Slider { name: format!("export-{key}"), minimum: min, maximum: max, value: value,
                AutomationProperties.name: Some(label.to_string()),
                on_value_changed: move |e| dispatch(json!({"type":"export-option","key":key,"value":e.new_value()})) }
        }
    }
}

fn export_text(label: &'static str, key: &'static str, value: &str) -> Element {
    stack_panel()
        .spacing(5.0)
        .children([
            caption(label),
            text_box()
                .name(format!("export-{key}"))
                .automation_properties_name(Some(label.to_string()))
                .text(value.to_string())
                .on_changed(TextBox::text_property(), move |value| {
                    dispatch(json!({"type":"export-option","key":key,"value":value}))
                })
                .into_element(),
        ])
        .into_element()
}

pub fn adjust_panel(state: &UiSnapshot) -> Element {
    let has_page = state.selected_id.is_some();
    let preset = |label: &'static str, value: &'static str| {
        button()
            .name(format!("preset-{value}"))
            .class(if state.adjustments.preset == value {
                "accent"
            } else {
                ""
            })
            .on_click(move |_| dispatch(json!({"type":"preset","value":value})))
            .child(label)
            .into_element()
    };
    rsx! {
        StackPanel { spacing: 10.0, is_enabled: has_page && !state.busy,
            {heading("Scan & straighten")}
            {caption("Prepare your scan, then review its edges and readability before exporting.")}
            {named_button("auto-prepare",if state.selection_count > 1 {"Prepare selected pages"}else{"Prepare this page"},"auto-prepare",has_page,true,||command("auto-prepare"))}
            {action("Check scan quality","scan-analyze",has_page)}
            {scan_report(state)}
            {choice("Perspective aspect","crop-aspect","aspect",&[("auto","Estimate from corners"),("a4","A4 portrait"),("a4-landscape","A4 landscape"),("letter","US Letter portrait"),("letter-landscape","US Letter landscape")],&state.crop_aspect)}
            Grid { column_definitions: "*,*",
                Button { name: "auto-crop", margin: (0.0,0.0,4.0,0.0), on_click: |_| command("auto-crop"), "Find edges" }
                Button { Grid.column: 1, name: "auto-enhance", on_click: |_| command("auto-enhance"), "Auto clean" }
            }
            WrapPanel {
                {named_button("crop-expand","Expand 2%","add",state.tool=="crop",false,||dispatch(json!({"type":"crop-margin","value":0.02})))}
                {named_button("crop-inset","Inset 2%","zoom-out",state.tool=="crop",false,||dispatch(json!({"type":"crop-margin","value":-0.02})))}
            }
            {adjustment("Straighten (degrees)","deskew",state.adjustments.deskew,-15.0,15.0)}
            {action("Auto straighten text", "auto-deskew", has_page)}
            {rule()}
            {heading("Document appearance")}
            WrapPanel { orientation: Orientation::Horizontal,
                {preset("Original","original")}
                {preset("Document","auto")}
                {preset("Grayscale","grayscale")}
                {preset("Black & white","bw")}
                {preset("Photo","color")}
            }
            {adjustment("Brightness","brightness",state.adjustments.brightness,-100.0,100.0)}
            {adjustment("Contrast","contrast",state.adjustments.contrast,-100.0,100.0)}
            {adjustment("Saturation","saturation",state.adjustments.saturation,-100.0,100.0)}
            {adjustment("Shadow removal","shadow",state.adjustments.shadow,0.0,100.0)}
            {adjustment("Reduce noise","denoise",state.adjustments.denoise,0.0,100.0)}
            {adjustment("Sharpen","sharpen",state.adjustments.sharpen,0.0,100.0)}
            Expander { header: "Advanced image correction", is_expanded: state.workspace_mode == "advanced",
                StackPanel { spacing: 10.0, margin: (0.0,10.0),
                    {adjustment("Local contrast","localContrast",state.adjustments.local_contrast,0.0,100.0)}
                    {adjustment("Paper white balance","whiteBalance",state.adjustments.white_balance,0.0,100.0)}
                    {adjustment("Exposure (× 0.01 EV)","exposure",state.adjustments.exposure,-200.0,200.0)}
                    {adjustment("Gamma (%)","gamma",state.adjustments.gamma,50.0,200.0)}
                    {adjustment("Temperature","temperature",state.adjustments.temperature,-100.0,100.0)}
                    {adjustment("Tint","tint",state.adjustments.tint,-100.0,100.0)}
                    {adjustment("Highlights","highlights",state.adjustments.highlights,-100.0,100.0)}
                    {adjustment("Shadows","shadows",state.adjustments.shadows,-100.0,100.0)}
                    {adjustment("Lens correction","lens",state.adjustments.lens,-10.0,10.0)}
                }
            }
            {rule()}
            {action("Apply adjustments to selected / all", "apply-to-all", has_page)}
            {action("Reset this page", "reset", has_page)}
        }
    }
}

fn scan_report(state: &UiSnapshot) -> Element {
    let Some(report) = state.scan_report.as_ref() else {
        return Element::Empty;
    };
    let warnings = report
        .warnings
        .iter()
        .map(|warning| caption(warning.clone()))
        .collect::<Vec<_>>();
    surface(
        rsx! { StackPanel { spacing: 6.0,
            {heading("Scan quality")}
            {caption(report.summary.clone())}
            {caption(format!("Edge confidence {:.0}% · text angle {:.1}°",report.confidence*100.0,report.skew_degrees))}
            {warnings}
        }},
        12.0,
    )
}

pub fn export_panel(state: &UiSnapshot) -> Element {
    rsx! {
        StackPanel { spacing: 13.0,
            {heading("PDF output")}
            {choice("Page size","export-option","paper",&[("A4","A4 · 210 × 297 mm"),("Letter","US Letter"),("Legal","US Legal"),("A5","A5"),("A3","A3"),("original","Match image")],&state.export.paper)}
            {choice("Orientation","export-option","orientation",&[("auto","Automatic"),("portrait","Portrait"),("landscape","Landscape")],&state.export.orientation)}
            {choice("Image encoding","export-option","format",&[("jpeg","JPEG · smaller files"),("png","PNG · lossless")],&state.export.format)}
            {export_slider("Resolution (DPI)","dpi",state.export.dpi,72.0,600.0)}
            Border { is_enabled: state.export.format == "jpeg",
                {export_slider("JPEG quality (%)","quality",state.export.quality,40.0,100.0)}
            }
            {export_slider("Page margins (mm)","margins",state.export.margins,0.0,30.0)}
            {check_box().name("page-numbers").is_checked(Some(state.export.page_numbers))
                .on_changed(ToggleButton::is_checked_property(),|value| dispatch(json!({"type":"export-option","key":"pageNumbers","value":value.unwrap_or(false)})))
                .child("Add page numbers").into_element()}
            {check_box().name("flatten-annotations").is_checked(Some(state.export.flatten_annotations))
                .on_changed(ToggleButton::is_checked_property(),|value| dispatch(json!({"type":"export-option","key":"flattenAnnotations","value":value.unwrap_or(false)})))
                .child("Flatten annotations into the page").into_element()}
            {caption("Keep this off to preserve editable PDF annotations and review comments. Redactions are always applied to exported content.")}
            Expander { header: "Metadata & watermark", is_expanded: false,
                StackPanel { spacing: 10.0, margin: (0.0,10.0),
                    {export_text("Author","author",&state.export.author)}
                    {export_text("Subject","subject",&state.export.subject)}
                    {export_text("Watermark text","watermark",&state.export.watermark)}
                }
            }
            {rule()}
            Button { name: "export-panel", class: "accent", is_enabled: !state.pages.is_empty() && !state.busy,
                on_click: |_| command("export"), "Export PDF" }
            {action("Export selected pages as PDF", "export-selected", state.selection_count > 0 && !state.busy)}
            {action("Export current page as PNG", "export-png", state.selected_id.is_some() && !state.busy)}
            {caption("Images are processed locally. Export embeds your adjusted pages and document metadata.")}
            {rule()}
            {heading("Editable project")}
            {caption("Save originals, page order, crops, adjustments, and annotations together to continue later.")}
            {action("Save project", "save-project", !state.busy)}
            {action("Open project", "open-project", !state.busy)}
        }
    }
}
