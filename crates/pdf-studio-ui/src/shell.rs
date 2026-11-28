//! Adaptive document workspace, composed from the built-in WinUI control templates.

use crate::canvas::DocumentCanvas;
use crate::{command, dispatch, state::UiSnapshot};
use ferroui_base::layout::{HorizontalAlignment, Orientation, VerticalAlignment};
use ferroui_base::media::{FontWeight, Stretch, TextTrimming, TextWrapping};
use ferroui_controls::automation::AutomationProperties;
use ferroui_controls::primitives::{ScrollBarVisibility, SelectingItemsControl, ToggleButton};
use ferroui_controls::TextBox;
use ferroui_view::prelude::*;
use serde_json::json;

fn action(label: &'static str, kind: &'static str, enabled: bool) -> Element {
    button()
        .name(kind)
        .is_enabled(enabled)
        .on_click(move |_| command(kind))
        .child(label)
        .into_element()
}

fn tool(label: &'static str, kind: &'static str, selected: &str, enabled: bool) -> Element {
    button()
        .name(format!("tool-{kind}"))
        .class(if selected == kind { "accent" } else { "" })
        .is_enabled(enabled)
        .on_click(move |_| dispatch(json!({"type":"tool","tool":kind})))
        .child(label)
        .into_element()
}

fn caption(value: impl Into<String>) -> Element {
    text_block()
        .text(value.into())
        .font_size(12.0)
        .foreground("#626d7c")
        .text_wrapping(TextWrapping::Wrap)
        .into_element()
}

fn heading(value: &'static str) -> Element {
    text_block()
        .text(value)
        .font_size(13.0)
        .font_weight(FontWeight::SemiBold)
        .into_element()
}

fn rule() -> Element {
    border()
        .height(1.0)
        .background("#e3e6eb")
        .margin((0.0, 4.0))
        .into_element()
}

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

fn page_rail(state: &UiSnapshot) -> Element {
    let rows = state.pages.iter().enumerate().map(|(index,page)| {
        let id = page.id.clone();
        let select_id = id.clone();
        let checked_id = id.clone();
        let current = state.selected_id.as_deref() == Some(&id);
        let source = crate::thumbnail(&id);
        let thumb = rsx! {
            Border { background: "White", height: 130.0, width: 118.0, corner_radius: 2.0,
                Grid {
                    TextBlock { is_visible: source.is_none(), text: format!("{:02}",index+1), font_size: 26.0,
                        foreground: "#a2aab7", horizontal_alignment: HorizontalAlignment::Center,
                        vertical_alignment: VerticalAlignment::Center }
                    Image { source: source, stretch: Stretch::Uniform, margin: 4.0 }
                }
            }
        };
        let row = button().name(format!("page-{id}")).class(if current {"accent"} else {""})
            .automation_properties_name(Some(format!("Page {}: {}{}",index+1,page.name,if current {", current page"} else {""})))
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .on_click(move |_| dispatch(json!({"type":"select-page","id":select_id})))
            .child(rsx! {
                StackPanel { spacing: 6.0,
                    {thumb}
                    TextBlock { text: format!("{}  {}",index+1,page.name), font_size: 11.0, max_width: 124.0,
                        text_trimming: <dyn TextTrimming>::character_ellipsis() }
                }
            }).into_element();
        rsx! {
            StackPanel { spacing: 2.0,
                {row}
                {check_box().name(format!("select-{id}")).is_checked(Some(page.selected))
                    .on_changed(ToggleButton::is_checked_property(), move |value| {
                        dispatch(json!({"type":"select-page-toggle","id":checked_id,"value":value.unwrap_or(false)}));
                    }).child("Select for batch").into_element()}
            }
        }
    }).collect::<Vec<_>>();
    rsx! {
        Border { background: "#f9fafb", border_brush: "#dde2e9", border_thickness: (0.0,0.0,1.0,0.0), padding: 10.0,
            Grid { row_definitions: "Auto,*,Auto",
                StackPanel { spacing: 7.0, margin: (2.0,4.0,2.0,10.0),
                    TextBlock { text: format!("PAGES  ·  {}",state.pages.len()), font_size: 11.0, font_weight: FontWeight::SemiBold }
                    Button { name: "select-all", on_click: |_| command("select-all"), "Select all" }
                }
                ScrollViewer { Grid.row: 1, horizontal_scroll_bar_visibility: ScrollBarVisibility::Disabled,
                    vertical_scroll_bar_visibility: ScrollBarVisibility::Auto,
                    StackPanel { spacing: 10.0, {rows} }
                }
                StackPanel { Grid.row: 2, spacing: 6.0, margin: (0.0,10.0,0.0,0.0),
                    {action("+ Add pages", "import", !state.busy)}
                    {action("+ Blank page", "add-blank", !state.busy)}
                }
            }
        }
    }
}

fn adjust_panel(state: &UiSnapshot) -> Element {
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
            {caption("Find the page edges, then drag the four corners to refine the crop.")}
            {choice("Perspective aspect","crop-aspect","aspect",&[("auto","Estimate from corners"),("a4","A4 portrait"),("a4-landscape","A4 landscape"),("letter","US Letter portrait"),("letter-landscape","US Letter landscape")],&state.crop_aspect)}
            Grid { column_definitions: "*,*",
                Button { name: "auto-crop", margin: (0.0,0.0,4.0,0.0), on_click: |_| command("auto-crop"), "Find edges" }
                Button { Grid.column: 1, name: "auto-enhance", on_click: |_| command("auto-enhance"), "Auto clean" }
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
            Expander { header: "Advanced image correction", is_expanded: false,
                StackPanel { spacing: 10.0, margin: (0.0,10.0),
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

fn annotation_panel(state: &UiSnapshot) -> Element {
    let has_page = state.selected_id.is_some();
    let text = text_box()
        .name("annotation-text")
        .automation_properties_name(Some("Annotation text".to_string()))
        .text(state.annotation_text.clone())
        .placeholder_text("Text to add")
        .accepts_return(true)
        .min_height(68.0)
        .on_changed(TextBox::text_property(), |value| {
            dispatch(json!({"type":"text-option","key":"text","value":value}))
        });
    let color = text_box()
        .name("annotation-color")
        .automation_properties_name(Some("Text and ink color".to_string()))
        .text(state.annotation_color.clone())
        .placeholder_text("#1a1a1a")
        .on_changed(TextBox::text_property(), |value| {
            dispatch(json!({"type":"text-option","key":"color","value":value}))
        });
    rsx! {
        StackPanel { spacing: 11.0, is_enabled: has_page && !state.busy,
            {heading("Annotate your document")}
            {caption("Choose a tool, then click or draw on the page. All edits remain reversible in your project.")}
            {caption("Redactions are applied to exported PDFs and images. Editable projects retain the originals.")}
            WrapPanel {
                {tool("Text","text",&state.tool,has_page)}
                {tool("Draw","ink",&state.tool,has_page)}
                {tool("Highlight","highlight",&state.tool,has_page)}
                {tool("Redact","redact",&state.tool,has_page)}
            }
            {caption("Text")}
            {text}
            TextBlock { text: format!("Text size  {:.0} pt",state.annotation_size), font_size: 12.0 }
            Slider { name: "annotation-size", minimum: 6.0, maximum: 72.0, value: state.annotation_size,
                AutomationProperties.name: Some("Text size in points".to_string()),
                on_value_changed: |e| dispatch(json!({"type":"text-option","key":"size","value":e.new_value()})) }
            {caption("Text and ink color")}
            {color}
            {rule()}
            {heading("Recognize text")}
            {caption("Read printed text on the selected page to create a searchable PDF.")}
            {choice("Language","ocr-option","language",&[("eng","English"),("pol","Polish"),("eng+pol","English + Polish")],&state.ocr_language)}
            {action("Recognize text (OCR)", "ocr", has_page)}
            TextBox { name: "ocr-text", text: state.ocr_text.clone(), accepts_return: true,
                AutomationProperties.name: Some("Recognized text".to_string()),
                is_read_only: true, text_wrapping: TextWrapping::Wrap, min_height: 100.0, max_height: 200.0,
                placeholder_text: "Recognized text will appear here", is_visible: !state.ocr_text.is_empty() }
            {rule()}
            {action("Clear page annotations", "remove-annotations", has_page)}
        }
    }
}

fn export_panel(state: &UiSnapshot) -> Element {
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

#[component(rerender)]
pub fn Workspace() -> Element {
    let state_signal = use_signal(crate::snapshot);
    let width_signal = use_signal(|| crate::WIDTH.with(|v| v.get()));
    let revision = use_signal(|| 0u64);
    crate::STATE_SIGNAL.with(|slot| slot.set(Some(state_signal)));
    crate::WIDTH_SIGNAL.with(|slot| slot.set(Some(width_signal)));
    crate::REVISION.with(|slot| slot.set(Some(revision)));
    revision.get();
    let state = state_signal.get();
    let width = width_signal.get();
    let phone = width < 620.0;
    let compact = width < 1050.0;
    let show_pages = use_signal(|| false);
    let show_inspector = use_signal(|| false);
    let tab = use_signal(|| "adjust".to_string());
    let inspector_visible = (!compact || show_inspector.get()) && !state.camera_open;
    let pages_visible = (!phone || show_pages.get()) && !state.camera_open;
    let left_width = if pages_visible && !(phone && inspector_visible) {
        if phone {
            148
        } else {
            166
        }
    } else {
        0
    };
    let right_width = if inspector_visible {
        if phone {
            width as i32
        } else {
            292
        }
    } else {
        0
    };
    let can_edit = state.selected_id.is_some() && !state.busy && !state.camera_open;
    let selected = state
        .pages
        .iter()
        .find(|p| Some(&p.id) == state.selected_id.as_ref());
    let active_name = selected.map_or("No page selected".to_string(), |p| p.name.clone());
    let status = if let Some(error) = state.error.as_ref() {
        error.clone()
    } else {
        state.status.clone()
    };

    let title = text_box()
        .name("document-title")
        .automation_properties_name(Some("Document title".to_string()))
        .text(state.title.clone())
        .max_width(380.0)
        .min_width(if phone { 100.0 } else { 180.0 })
        .on_changed(TextBox::text_property(), |value| {
            dispatch(json!({"type":"rename-document","value":value}))
        });
    let page_name = text_box()
        .name("page-name")
        .automation_properties_name(Some("Page name".to_string()))
        .text(active_name)
        .is_enabled(can_edit)
        .on_changed(TextBox::text_property(), |value| {
            dispatch(json!({"type":"rename-page","value":value}))
        });
    let inspector = match tab.get().as_str() {
        "annotate" => annotation_panel(&state),
        "export" => export_panel(&state),
        _ => adjust_panel(&state),
    };
    let panel_tab = |label: &'static str, name: &'static str| {
        button()
            .name(format!("panel-{name}"))
            .class(if tab.get() == name { "accent" } else { "" })
            .on_click(move |_| {
                tab.set(name.into());
                show_inspector.set(true);
            })
            .child(label)
            .into_element()
    };
    let current_zoom = state.zoom;

    rsx! {
        Border { background: "#f4f5f7",
            Grid { row_definitions: "56,Auto,*,30",
                Grid { column_definitions: "Auto,*,Auto", margin: (14.0,9.0),
                    StackPanel { orientation: Orientation::Horizontal, spacing: 9.0, vertical_alignment: VerticalAlignment::Center,
                        Border { background: "#145ecb", corner_radius: 5.0, padding: (8.0,6.0),
                            TextBlock { text: "P", font_size: 17.0, foreground: "White", font_weight: FontWeight::Bold }
                        }
                        TextBlock { text: "Pdf Studio", font_size: 17.0, font_weight: FontWeight::SemiBold,
                            is_visible: !phone, vertical_alignment: VerticalAlignment::Center }
                    }
                    Border { Grid.column: 1, margin: (if phone {8.0} else {24.0},0.0), vertical_alignment: VerticalAlignment::Center,
                        {title}
                    }
                    Button { Grid.column: 2, name: "export", class: "accent", is_enabled: !state.pages.is_empty() && !state.busy,
                        vertical_alignment: VerticalAlignment::Center, on_click: |_| command("export"), "Export PDF" }
                }
                Border { Grid.row: 1, background: "#ffffff", border_brush: "#dde2e9", border_thickness: (0.0,1.0,0.0,1.0), padding: (10.0,7.0),
                    ScrollViewer { horizontal_scroll_bar_visibility: ScrollBarVisibility::Hidden, vertical_scroll_bar_visibility: ScrollBarVisibility::Disabled,
                        StackPanel { orientation: Orientation::Horizontal, spacing: 5.0,
                            {action("New", "new-document", !state.busy && !state.camera_open)}
                            {action("+ Import", "import", !state.busy && !state.camera_open)}
                            {action("Camera", "camera", !state.busy && !state.camera_open)}
                            Button { name: "toggle-pages", is_visible: phone, on_click: move |_| {
                                show_pages.update(|v| *v = !*v); show_inspector.set(false);
                            }, "Pages" }
                            Button { name: "toggle-inspector", is_visible: compact, on_click: move |_| {
                                show_inspector.update(|v| *v = !*v); if phone { show_pages.set(false); }
                            }, "Tools" }
                            Border { width: 1.0, background: "#e3e6eb", margin: (5.0,4.0) }
                            {action("Undo", "undo", state.can_undo && !state.busy)}
                            {action("Redo", "redo", state.can_redo && !state.busy)}
                            Border { width: 1.0, background: "#e3e6eb", margin: (5.0,4.0) }
                            {tool("Pan","select",&state.tool,can_edit)}
                            {tool("Crop","crop",&state.tool,can_edit)}
                            Button { name: "rotate", is_enabled: can_edit, on_click: |_| dispatch(json!({"type":"rotate","degrees":90})), "Rotate" }
                            {action("Duplicate", "duplicate", can_edit)}
                            {action("Delete", "delete", can_edit)}
                            Border { width: 1.0, background: "#e3e6eb", margin: (5.0,4.0) }
                            Button { name: "compare", class: if state.compare_original {"accent"} else {""}, is_enabled: can_edit,
                                on_click: move |_| dispatch(json!({"type":"compare","value":!state.compare_original})), "Compare" }
                        }
                    }
                }
                Grid { Grid.row: 2, column_definitions: format!("{left_width},*,{right_width}"),
                    Border { is_visible: left_width > 0, is_enabled: !state.camera_open, {page_rail(&state)} }
                    Grid { Grid.column: 1, row_definitions: "40,*,Auto", is_visible: !(phone && inspector_visible),
                        Border { background: "#eff1f4", padding: (12.0,5.0),
                            Grid { column_definitions: "*,Auto",
                                TextBlock { text: if state.camera_open { "Camera scan".into() } else {
                                    selected.map(|p|format!("{}  ·  {} × {} px",p.name,p.width,p.height)).unwrap_or_else(||"Document workspace".into()) },
                                    font_size: 12.0, vertical_alignment: VerticalAlignment::Center,
                                    text_trimming: <dyn TextTrimming>::character_ellipsis() }
                                StackPanel { Grid.column: 1, orientation: Orientation::Horizontal, spacing: 4.0,
                                    Button { name: "zoom-out", on_click: move |_| dispatch(json!({"type":"zoom","value":(current_zoom/1.25).max(0.25)})), "−" }
                                    Button { name: "zoom-fit", on_click: |_| dispatch(json!({"type":"zoom","value":1.0})), "Fit" }
                                    Button { name: "zoom-in", on_click: move |_| dispatch(json!({"type":"zoom","value":(current_zoom*1.25).min(8.0)})), "+" }
                                }
                            }
                        }
                        Grid { Grid.row: 1,
                            {El::<DocumentCanvas>::new().name("document-canvas").into_element()}
                            Border { background: "#e7eaef", is_visible: state.pages.is_empty() && !state.camera_open, padding: if phone {18.0} else {36.0},
                                ScrollViewer { horizontal_scroll_bar_visibility: ScrollBarVisibility::Disabled,
                                    vertical_scroll_bar_visibility: ScrollBarVisibility::Auto,
                                StackPanel { spacing: 14.0, max_width: 420.0, horizontal_alignment: HorizontalAlignment::Center,
                                    vertical_alignment: VerticalAlignment::Center,
                                    Border { background: "White", padding: 20.0, corner_radius: 8.0, width: 88.0, horizontal_alignment: HorizontalAlignment::Center,
                                        TextBlock { text: "PDF", foreground: "#145ecb", font_size: 23.0, font_weight: FontWeight::Bold }
                                    }
                                    TextBlock { text: "Create your first document", font_size: if phone {21.0} else {26.0}, font_weight: FontWeight::SemiBold,
                                        text_wrapping: TextWrapping::Wrap }
                                    {caption("Import photos or a PDF, scan with your camera, or start with a blank page. Straighten, clean, annotate, and arrange your pages before exporting.")}
                                    WrapPanel {
                                        Button { name: "empty-import", class: "accent", margin: (0.0,0.0,8.0,8.0), on_click: |_| command("import"), "Import images or PDF" }
                                        Button { name: "empty-camera", margin: (0.0,0.0,8.0,8.0), on_click: |_| command("camera"), "Use camera" }
                                        Button { name: "empty-blank", margin: (0.0,0.0,8.0,8.0), on_click: |_| command("add-blank"), "Blank page" }
                                    }
                                    {caption("Drag files here or paste an image from the clipboard.")}
                                    {action("Try a sample scan", "sample", !state.busy)}
                                    {action("Open an existing project", "open-project", true)}
                                }
                                }
                            }
                        }
                        Border { Grid.row: 2, is_visible: state.tool == "crop" && !state.camera_open, background: "#ffffff", padding: 10.0,
                            WrapPanel {
                                Button { name: "crop-detect", margin: 3.0, on_click: |_| command("auto-crop"), "Find edges" }
                                Button { name: "crop-apply", class: "accent", margin: 3.0, on_click: |_| crate::apply_crop(), "Apply crop" }
                                Button { name: "crop-cancel", margin: 3.0, on_click: |_| command("crop-cancel"), "Cancel" }
                                TextBlock { text: "Drag the four corner handles", margin: 8.0, font_size: 12.0 }
                            }
                        }
                        Border { Grid.row: 2, is_visible: state.camera_open, background: "#ffffff", padding: 12.0,
                            StackPanel { spacing: 8.0,
                                TextBlock { text: state.camera_status.clone(), text_wrapping: TextWrapping::Wrap, font_size: 12.0 }
                                WrapPanel {
                                    Button { name: "camera-capture", class: "accent", margin: 3.0, on_click: |_| command("camera-capture"), "Capture page" }
                                    Button { name: "camera-switch", margin: 3.0, on_click: |_| command("camera-switch"), "Switch camera" }
                                    Button { name: "camera-close", margin: 3.0, on_click: |_| command("camera-close"), "Done" }
                                }
                            }
                        }
                    }
                    Border { Grid.column: 2, is_visible: inspector_visible, background: "#fafbfc",
                        border_brush: "#dde2e9", border_thickness: (1.0,0.0,0.0,0.0), padding: 14.0, is_enabled: !state.camera_open,
                        Grid { row_definitions: "Auto,Auto,*",
                            StackPanel { spacing: 8.0,
                                Grid { column_definitions: "*,Auto",
                                    TextBlock { text: "PAGE TOOLS", font_size: 11.0, font_weight: FontWeight::SemiBold, vertical_alignment: VerticalAlignment::Center }
                                    Button { Grid.column: 1, name: "close-inspector", is_visible: compact,
                                        on_click: move |_| show_inspector.set(false), "Close" }
                                }
                                {page_name}
                                StackPanel { orientation: Orientation::Horizontal, spacing: 4.0,
                                    Button { name: "page-up", is_enabled: can_edit, on_click: |_| dispatch(json!({"type":"move-page","direction":-1})), "Move up" }
                                    Button { name: "page-down", is_enabled: can_edit, on_click: |_| dispatch(json!({"type":"move-page","direction":1})), "Move down" }
                                }
                            }
                            StackPanel { Grid.row: 1, orientation: Orientation::Horizontal, spacing: 4.0, margin: (0.0,14.0,0.0,14.0),
                                {panel_tab("Adjust","adjust")}
                                {panel_tab("Annotate","annotate")}
                                {panel_tab("Export","export")}
                            }
                            ScrollViewer { Grid.row: 2, horizontal_scroll_bar_visibility: ScrollBarVisibility::Disabled,
                                vertical_scroll_bar_visibility: ScrollBarVisibility::Auto, {inspector} }
                        }
                    }
                }
                Border { Grid.row: 3, background: "#ffffff", border_brush: "#dde2e9", border_thickness: (0.0,1.0,0.0,0.0), padding: (12.0,5.0),
                    Grid { column_definitions: "*,Auto",
                        TextBlock { text: status, font_size: 11.0, foreground: if state.error.is_some() {"#a4262c"} else {"#626d7c"},
                            text_trimming: <dyn TextTrimming>::character_ellipsis() }
                        TextBlock { Grid.column: 1, text: format!("{} pages  ·  {:.0}% fit",state.pages.len(),state.zoom*100.0),
                            font_size: 11.0, foreground: "#626d7c", margin: (12.0,0.0,0.0,0.0) }
                    }
                }
                ProgressBar { Grid.row: 1, is_visible: state.busy, height: 3.0, vertical_alignment: VerticalAlignment::Bottom,
                    minimum: 0.0, maximum: 100.0, value: state.progress, is_indeterminate: state.progress <= 0.0 }
            }
        }
    }
}
