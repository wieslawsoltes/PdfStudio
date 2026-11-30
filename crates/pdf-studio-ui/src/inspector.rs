//! Scan correction and PDF output controls using the built-in WinUI templates.

use crate::{command, design, dispatch, state::UiSnapshot, widgets::*};
use ferroui_base::layout::{HorizontalAlignment, VerticalAlignment};
use ferroui_base::media::TextWrapping;
use ferroui_controls::primitives::ToggleButton;
use ferroui_controls::TextBox;
use ferroui_view::prelude::*;
use serde_json::json;

fn adjustment(label: &'static str, key: &'static str, value: f64, min: f64, max: f64) -> Element {
    rsx! {
        StackPanel { spacing: design::FIELD_GAP,min_width:0.0,
            {value_label(label,format!("{value:.0}"))}
            Slider { name: format!("adjust-{key}"), minimum: min, maximum: max, value: value,
                min_height: design::CONTROL_MIN,min_width:0.0,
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
    select_field(
        label,
        format!("{kind}-{key}"),
        values,
        selected,
        move |value| {
            dispatch(json!({"type":kind,"key":key,"value":value}));
        },
    )
}

fn export_slider(
    label: &'static str,
    key: &'static str,
    value: f64,
    min: f64,
    max: f64,
) -> Element {
    rsx! {
        StackPanel { spacing: design::FIELD_GAP,min_width:0.0,
            {value_label(label,format!("{value:.0}"))}
            Slider { name: format!("export-{key}"), minimum: min, maximum: max, value: value,
                min_height: design::CONTROL_MIN,min_width:0.0,
                AutomationProperties.name: Some(label.to_string()),
                on_value_changed: move |e| dispatch(json!({"type":"export-option","key":key,"value":e.new_value()})) }
        }
    }
}

fn export_text(label: &'static str, key: &'static str, value: &str) -> Element {
    labeled_control(
        label,
        text_box()
            .name(format!("export-{key}"))
            .automation_properties_name(Some(label.to_string()))
            .min_height(design::CONTROL_MIN)
            .min_width(0.0)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .text(value.to_string())
            .on_changed(TextBox::text_property(), move |value| {
                dispatch(json!({"type":"export-option","key":key,"value":value}))
            })
            .into_element(),
    )
}

pub fn adjust_panel(state: &UiSnapshot) -> Element {
    let has_page = state.selected_id.is_some();
    let advanced = state.workspace_mode == "advanced";
    let preset = |label: &'static str, value: &'static str| {
        button()
            .name(format!("preset-{value}"))
            .automation_properties_name(Some(format!("{label} appearance")))
            .min_height(44.0)
            .min_width(44.0)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .vertical_alignment(VerticalAlignment::Stretch)
            .horizontal_content_alignment(HorizontalAlignment::Stretch)
            .class(if state.adjustments.preset == value {
                "accent"
            } else {
                ""
            })
            .on_click(move |_| dispatch(json!({"type":"preset","value":value})))
            .child(button_content(label, &format!("preset-{value}")))
            .into_element()
    };
    rsx! {
        StackPanel { spacing: 12.0, is_enabled: has_page && !state.busy,
            {caption("Prepare your scan, then refine its appearance.")}
            {panel_button("auto-prepare",if state.selection_count > 1 {"Prepare selected pages"}else{"Prepare this page"},"auto-prepare",has_page,true,||command("auto-prepare"))}
            {panel_action_rows([
                panel_button("auto-crop","Find edges","auto-crop",has_page,false,||command("auto-crop")),
                panel_button("auto-enhance","Auto clean","auto-enhance",has_page,false,||command("auto-enhance")),
            ])}
            {rule()}
            {icon_heading("Appearance","appearance")}
            {panel_action_rows([
                preset("Original","original"),
                preset("Document","auto"),
                preset("Grayscale","grayscale"),
                preset("Black & white","bw"),
                preset("Photo","color"),
            ])}
            {adjustment("Brightness","brightness",state.adjustments.brightness,-100.0,100.0)}
            {adjustment("Contrast","contrast",state.adjustments.contrast,-100.0,100.0)}
            Expander { horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch, name:"scan-crop-group",AutomationProperties.name:Some("Crop & straighten".into()),header:expander_heading("Crop & straighten","crop"),is_expanded:state.tool=="crop",
                StackPanel{spacing:10.0,margin:(0.0,10.0),
                    {choice("Paper proportions","crop-aspect","aspect",&[("auto","Estimate from corners"),("a4","A4 portrait"),("a4-landscape","A4 landscape"),("letter","US Letter portrait"),("letter-landscape","US Letter landscape")],&state.crop_aspect)}
                    {caption("Choose a known paper size to control perspective proportions. Drag the page boundary on the document.")}
                    {panel_action_rows([
                        panel_button("crop-expand","Expand 2%","add",state.tool=="crop",false,||dispatch(json!({"type":"crop-margin","value":0.02}))),
                        panel_button("crop-inset","Inset 2%","zoom-out",state.tool=="crop",false,||dispatch(json!({"type":"crop-margin","value":-0.02}))),
                    ])}
                    {adjustment("Straighten (degrees)","deskew",state.adjustments.deskew,-15.0,15.0)}
                    {panel_action("Auto straighten text","auto-deskew",has_page)}
                }
            }
            Expander { horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch, name:"scan-cleanup-group",AutomationProperties.name:Some("Paper cleanup & detail".into()),header:expander_heading("Paper cleanup & detail","adjust"),is_expanded:advanced,
                StackPanel { spacing: 10.0, margin: (0.0,10.0),
                    {adjustment("Shadow removal","shadow",state.adjustments.shadow,0.0,100.0)}
                    {adjustment("Reduce noise","denoise",state.adjustments.denoise,0.0,100.0)}
                    {adjustment("Sharpen","sharpen",state.adjustments.sharpen,0.0,100.0)}
                    {adjustment("Local contrast","localContrast",state.adjustments.local_contrast,0.0,100.0)}
                    {adjustment("Paper white balance","whiteBalance",state.adjustments.white_balance,0.0,100.0)}
                }
            }
            Expander { horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch, name:"scan-color-group",AutomationProperties.name:Some("Light & color".into()),header:expander_heading("Light & color","appearance"),is_expanded:advanced,
                StackPanel{spacing:10.0,margin:(0.0,10.0),
                    {adjustment("Exposure (× 0.01 EV)","exposure",state.adjustments.exposure,-200.0,200.0)}
                    {adjustment("Gamma (%)","gamma",state.adjustments.gamma,50.0,200.0)}
                    {adjustment("Saturation","saturation",state.adjustments.saturation,-100.0,100.0)}
                    {adjustment("Temperature","temperature",state.adjustments.temperature,-100.0,100.0)}
                    {adjustment("Tint","tint",state.adjustments.tint,-100.0,100.0)}
                    {adjustment("Highlights","highlights",state.adjustments.highlights,-100.0,100.0)}
                    {adjustment("Shadows","shadows",state.adjustments.shadows,-100.0,100.0)}
                }
            }
            Expander{horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,name:"scan-advanced-group",AutomationProperties.name:Some("Lens correction".into()),header:expander_heading("Lens correction","focus"),is_expanded:false,
                StackPanel{spacing:10.0,margin:(0.0,10.0),
                    {adjustment("Lens distortion","lens",state.adjustments.lens,-10.0,10.0)}
                    {caption("Use a small correction for camera lens distortion, then review the document edges.")}
                }
            }
            Expander{horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,name:"scan-quality-group",AutomationProperties.name:Some("Scan quality".into()),header:expander_heading("Scan quality","search"),is_expanded:state.scan_report.is_some(),
                StackPanel{spacing:10.0,margin:(0.0,10.0),
                    {panel_action("Check scan quality","scan-analyze",has_page)}
                    {scan_report(state)}
                }
            }
            Expander{horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,name:"scan-ocr-group",AutomationProperties.name:Some("Recognize text".into()),header:expander_heading("Recognize text","ocr"),is_expanded:false,
                StackPanel{spacing:10.0,margin:(0.0,10.0),{ocr_panel(state)}}
            }
            {rule()}
            {panel_action("Apply adjustments to pages", "apply-to-all", has_page)}
            {panel_action("Reset this page", "reset", has_page)}
        }
    }
}

pub fn ocr_panel(state: &UiSnapshot) -> Element {
    rsx! {StackPanel{spacing:16.0,
        {section_header("Recognize this page","Choose a language, then turn the processed page into searchable text.")}
        {select_field("OCR language","ocr-option-language",&[("eng","English"),("pol","Polish"),("eng+pol","English + Polish")],&state.ocr_language,
            |value|dispatch(json!({"type":"ocr-option","key":"language","value":value})))}
        {panel_button("ocr","Recognize text","ocr",state.selected_id.is_some()&&!state.busy,true,||command("ocr"))}
        Border{is_visible:!state.ocr_text.is_empty(),{section_header("Recognized text","Review the result before copying or exporting it.")}}
        TextBox{name:"ocr-text",AutomationProperties.name:Some("Recognized text".into()),text:state.ocr_text.clone(),is_read_only:true,accepts_return:true,
            min_width:0.0,min_height:100.0,max_height:220.0,text_wrapping:TextWrapping::Wrap,is_visible:!state.ocr_text.is_empty()}
        Border{is_visible:!state.ocr_text.is_empty(),{panel_action("Copy recognized text","copy-text",!state.ocr_text.is_empty())}}
    }}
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
    let available = !state.busy;
    let has_pages = !state.pages.is_empty();
    let notices = state
        .export_notices
        .iter()
        .filter(|notice| !notice.trim().is_empty())
        .map(|notice| caption(notice.clone()))
        .collect::<Vec<_>>();
    rsx! {
        StackPanel { spacing: 16.0,
            {section_header("PDF document","Export your current edits and annotations to a PDF you can share.")}
            {caption(format!("{} pages · {}",state.pages.len(),if state.export.paper=="original"{"Original page sizes".to_string()}else{format!("{} · {} DPI",state.export.paper,state.export.dpi as u32)}))}
            {panel_button("export-panel","Export PDF","export",has_pages&&available,true,||command("export"))}
            Expander{name:"export-notices",AutomationProperties.name:Some("Last export notices".into()),header:expander_heading(format!("Last export notices ({})",notices.len()),"info"),is_visible:!notices.is_empty(),
                horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                StackPanel{spacing:8.0,margin:(0.0,10.0),{notices}}
            }
            {panel_action_rows([
                panel_action("Selected pages", "export-selected", state.selection_count > 0 && available),
                panel_action("Page as PNG", "export-png", state.selected_id.is_some() && available),
            ])}
            {rule()}
            {section_header("Editable project","Keep original sources, page order, adjustments and annotations so you can continue later.")}
            {panel_action_rows([
                panel_action("Save project", "save-project", has_pages && available),
                panel_action("Open project", "open-project", available),
            ])}
            {caption("Project files use the .pdfstudio extension. Use Files to save to this browser or connected storage.")}
            Expander{name:"export-options",AutomationProperties.name:Some("PDF export options".into()),header:expander_heading("PDF export options","export"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
              StackPanel{spacing:16.0,margin:(0.0,12.0),
            {heading("Page setup")}
            {choice("Page size","export-option","paper",&[("A4","A4 · 210 × 297 mm"),("Letter","US Letter"),("Legal","US Legal"),("A5","A5"),("A3","A3"),("original","Original page size")],&state.export.paper)}
            {choice("Orientation","export-option","orientation",&[("auto","Automatic"),("portrait","Portrait"),("landscape","Landscape")],&state.export.orientation)}
            {caption("Keep original page sizes for an existing PDF, or choose a paper format to lay out your pages for printing.")}
            Expander{horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,name:"export-page-group",AutomationProperties.name:Some("Margins & page numbers".into()),header:expander_heading("Margins & page numbers","pages"),is_expanded:false,
                StackPanel{spacing:10.0,margin:(0.0,10.0),
                    {export_slider("Page margins (mm)","margins",state.export.margins,0.0,30.0)}
                    {check_box().name("page-numbers").min_height(44.0).is_checked(Some(state.export.page_numbers))
                        .on_changed(ToggleButton::is_checked_property(),|value| dispatch(json!({"type":"export-option","key":"pageNumbers","value":value.unwrap_or(false)})))
                        .child("Add page numbers").into_element()}
                }
            }
            Expander{horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,name:"export-quality-group",AutomationProperties.name:Some("Image quality & file size".into()),header:expander_heading("Image quality & file size","image"),is_expanded:false,
                StackPanel{spacing:10.0,margin:(0.0,10.0),
                    {choice("Image encoding","export-option","format",&[("jpeg","JPEG · smaller files"),("png","PNG · lossless")],&state.export.format)}
                    {export_slider("Resolution (DPI)","dpi",state.export.dpi,72.0,600.0)}
                    Border { is_enabled: state.export.format == "jpeg",
                        {export_slider("JPEG quality (%)","quality",state.export.quality,40.0,100.0)}
                    }
                    {caption("Higher resolution and JPEG quality increase detail and file size. PNG keeps image data lossless.")}
                }
            }
            Expander{horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,name:"export-review-group",AutomationProperties.name:Some("Annotations & comments".into()),header:expander_heading("Annotations & comments","comments"),is_expanded:false,
                StackPanel{spacing:10.0,margin:(0.0,10.0),
                    {check_box().name("flatten-annotations").min_height(44.0).is_checked(Some(state.export.flatten_annotations))
                        .on_changed(ToggleButton::is_checked_property(),|value| dispatch(json!({"type":"export-option","key":"flattenAnnotations","value":value.unwrap_or(false)})))
                        .child("Flatten annotations").into_element()}
                    {caption("Keep this off to preserve editable PDF annotations and review comments. Redactions are always applied to exported content.")}
                }
            }
            Expander { horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,name:"export-metadata-group", AutomationProperties.name:Some("Metadata & watermark".into()),header:expander_heading("Metadata & watermark","info"), is_expanded: false,
                StackPanel { spacing: 10.0, margin: (0.0,10.0),
                    {field_grid([
                        export_text("Author","author",&state.export.author),
                        export_text("Subject","subject",&state.export.subject),
                    ],2)}
                    {export_text("Watermark text","watermark",&state.export.watermark)}
                }
            }
            {caption("Export uses your processed pages, crop and document settings.")}
              }
            }
        }
    }
}
