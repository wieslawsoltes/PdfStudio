//! Searchable task navigation shared by the All tools destination and mobile tool pane.

use crate::{dispatch, icons, state::UiSnapshot, widgets::*, workspace::Pane};
use ferroui_base::layout::{HorizontalAlignment, VerticalAlignment};
use ferroui_base::media::{FontWeight, TextWrapping};
use ferroui_controls::{primitives::ScrollBarVisibility, TextBox};
use ferroui_view::prelude::*;
use serde_json::json;
use std::rc::Rc;

#[derive(Clone, Copy)]
enum Target {
    Pane(Pane),
    Command(&'static str),
}

struct Tool {
    name: &'static str,
    title: &'static str,
    description: &'static str,
    keywords: &'static str,
    icon: &'static str,
    target: Target,
}

const DOCUMENT_TOOLS: &[Tool] = &[
    Tool {
        name: "tool-edit",
        title: "Edit PDF",
        description: "Edit document text, page boxes, properties, and bookmarks.",
        keywords: "existing original content text font native vector",
        icon: "text",
        target: Target::Pane(Pane::Edit),
    },
    Tool {
        name: "tool-forms",
        title: "Fill & prepare forms",
        description: "Fill existing forms or create interactive fields.",
        keywords: "acroform checkbox input field required",
        icon: "forms",
        target: Target::Pane(Pane::Forms),
    },
    Tool {
        name: "tool-sign",
        title: "E-sign",
        description: "Prepare, send, and track DocuSign envelopes.",
        keywords: "signature sign agreement certificate docusign",
        icon: "sign",
        target: Target::Pane(Pane::Sign),
    },
    Tool {
        name: "tool-scan",
        title: "Scan & clean",
        description: "Crop, straighten, and improve scanned pages.",
        keywords: "perspective edges distortion filters brightness contrast rotate",
        icon: "auto-prepare",
        target: Target::Pane(Pane::Scan),
    },
    Tool {
        name: "tool-annotate",
        title: "Annotate",
        description: "Add notes, highlights, text, and drawings.",
        keywords: "ink pen markup shapes stamp redact underline",
        icon: "annotate",
        target: Target::Pane(Pane::Annotate),
    },
    Tool {
        name: "tool-ocr",
        title: "Recognize text",
        description: "Extract text and make scans searchable.",
        keywords: "ocr recognition language copy",
        icon: "ocr",
        target: Target::Pane(Pane::Ocr),
    },
    Tool {
        name: "tool-pages",
        title: "Organize pages",
        description: "Reorder, rotate, duplicate, and remove pages.",
        keywords: "move delete thumbnails selection blank",
        icon: "pages",
        target: Target::Pane(Pane::Pages),
    },
    Tool {
        name: "tool-comments",
        title: "Review comments",
        description: "Read, reply to, and resolve comments.",
        keywords: "discussion thread annotation filter unresolved xfdf",
        icon: "comments",
        target: Target::Pane(Pane::Comments),
    },
    Tool {
        name: "tool-export",
        title: "Save & export",
        description: "Create a PDF or save an editable project.",
        keywords: "download share paper quality margins watermark flatten storage",
        icon: "export",
        target: Target::Pane(Pane::Export),
    },
];

const CAPTURE_TOOLS: &[Tool] = &[
    Tool {
        name: "tool-import",
        title: "Import files",
        description: "Add photos, PDF files, or saved projects.",
        keywords: "images gallery open document",
        icon: "import",
        target: Target::Command("import"),
    },
    Tool {
        name: "tool-camera",
        title: "Scan with camera",
        description: "Capture paper with your device camera.",
        keywords: "photo image photograph scan",
        icon: "camera",
        target: Target::Command("camera"),
    },
];

fn matches(tool: &Tool, query: &str) -> bool {
    let searchable =
        format!("{} {} {}", tool.title, tool.description, tool.keywords).to_lowercase();
    query
        .split_whitespace()
        .all(|term| searchable.contains(term))
}

fn card(tool: &'static Tool, state: &UiSnapshot, open: Rc<dyn Fn(Pane)>) -> Element {
    let target = tool.target;
    let enabled = !state.camera_open
        && match target {
            Target::Pane(_) => !state.pages.is_empty(),
            Target::Command(_) => !state.busy,
        };
    button()
        .key(tool.name)
        .name(tool.name)
        .automation_properties_name(Some(tool.title.into()))
        .automation_properties_help_text(Some(tool.description.into()))
        .min_height(84.0)
        .padding(12.0)
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .horizontal_content_alignment(HorizontalAlignment::Stretch)
        .is_enabled(enabled)
        .on_click(move |_| match target {
            Target::Pane(pane) => open(pane),
            Target::Command(kind) => dispatch(json!({"type": kind})),
        })
        .child(rsx! {Grid{column_definitions:"28,*",column_spacing:12.0,
            Border{vertical_alignment:VerticalAlignment::Center,
                {icons::icon(tool.icon,24.0)}
            }
            StackPanel{Grid.column:1,spacing:5.0,vertical_alignment:VerticalAlignment::Center,
                TextBlock{text:tool.title,font_size:14.0,font_weight:FontWeight::SemiBold,
                    text_wrapping:TextWrapping::Wrap}
                {caption(tool.description)}
            }
        }})
        .into_element()
}

fn group(
    name: &'static str,
    title: &'static str,
    tools: Vec<&'static Tool>,
    columns: usize,
    state: &UiSnapshot,
    open: Rc<dyn Fn(Pane)>,
) -> Element {
    if tools.is_empty() {
        return Element::Empty;
    }
    let rows = tools
        .chunks(columns)
        .map(|row| {
            let cells = row
                .iter()
                .enumerate()
                .map(|(column, tool)| {
                    let content = card(tool, state, open.clone());
                    rsx! {Border{Grid.column:column as i32,{content}}}
                })
                .collect::<Vec<_>>();
            grid()
                .key(row[0].name)
                .column_definitions(vec!["*"; columns].join(","))
                .column_spacing(12.0)
                .children(cells)
                .into_element()
        })
        .collect::<Vec<_>>();
    stack_panel()
        .key(name)
        .name(name)
        .spacing(10.0)
        .children([
            heading(title),
            stack_panel().spacing(10.0).children(rows).into_element(),
        ])
        .into_element()
}

#[component(rerender)]
fn CatalogContents(state: UiSnapshot, width: f64, open: Rc<dyn Fn(Pane)>) -> Element {
    let search = use_signal(String::new);
    let query = search.get().trim().to_lowercase();
    let columns = if width >= 840.0 {
        3
    } else if width >= 560.0 {
        2
    } else {
        1
    };
    let document = DOCUMENT_TOOLS
        .iter()
        .filter(|tool| matches(tool, &query))
        .collect::<Vec<_>>();
    let capture = CAPTURE_TOOLS
        .iter()
        .filter(|tool| matches(tool, &query))
        .collect::<Vec<_>>();
    let count = document.len() + capture.len();
    rsx! {StackPanel{name:"tools-contents",spacing:16.0,
        {text_box().name("tools-search").key("tools-search")
            .automation_properties_name(Some("Search tools".into()))
            .placeholder_text("Search tools, for example crop or OCR")
            .text(search.get()).min_height(44.0)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .on_changed(TextBox::text_property(),move |value|search.set_if_changed(value.clone().unwrap_or_default()))
            .into_element()}
        Border{is_visible:!query.is_empty(),
            {caption(format!("{count} {} found",if count==1{"tool"}else{"tools"}))}
        }
        Border{is_visible:state.pages.is_empty()&&query.is_empty(),
            {caption("Import files or scan a page to start your document.")}
        }
        {group("tools-document","Document tools",document,columns,&state,open.clone())}
        {group("tools-capture","Capture & import",capture,columns.min(2),&state,open.clone())}
        StackPanel{is_visible:count==0,spacing:10.0,
            {heading("No matching tools")}
            {caption("Try crop, annotations, OCR, comments, or export.")}
            {button().name("tools-clear-search").min_height(44.0)
                .horizontal_alignment(HorizontalAlignment::Left)
                .on_click(move |_|search.set(String::new())).child("Clear search").into_element()}
        }
    }}
}

/// Catalog content with local search state and no scrolling or outer padding.
/// The mobile shell supplies its own bounded inspector-scroll and usable width.
pub fn contents(state: &UiSnapshot, width: f64, open: Rc<dyn Fn(Pane)>) -> Element {
    rsx! {CatalogContents{state:state.clone(),width:width,open:open}}
}

/// Full All tools destination. The supplied width excludes application navigation.
pub fn catalog(state: &UiSnapshot, width: f64, open: Rc<dyn Fn(Pane)>) -> Element {
    let padding = if width < 640.0 { 16.0 } else { 24.0 };
    let content_width = (width - padding * 2.0).clamp(0.0, 1120.0);
    rsx! {ScrollViewer{name:"tools-scroll",
        horizontal_scroll_bar_visibility:ScrollBarVisibility::Disabled,
        vertical_scroll_bar_visibility:ScrollBarVisibility::Auto,
        StackPanel{spacing:18.0,margin:padding,max_width:1120.0,
            TextBlock{text:"All tools",font_size:if width<640.0{26.0}else{32.0},
                font_weight:FontWeight::SemiBold,text_wrapping:TextWrapping::Wrap}
            {caption("Choose a task to prepare, annotate, review, or save your document.")}
            {contents(state,content_width,open)}
        }
    }}
}
