//! Task navigation shared by the full catalog and the compact document toolbox.

use crate::{design, dispatch, icons, state::UiSnapshot, widgets::*, workspace::Pane};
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Category {
    AddPages,
    EditReview,
    PreparePages,
    ShareSign,
}

impl Category {
    fn key(self) -> &'static str {
        match self {
            Self::AddPages => "tools-capture",
            Self::EditReview => "tools-edit-review",
            Self::PreparePages => "tools-prepare-pages",
            Self::ShareSign => "tools-share-sign",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::AddPages => "Add pages & open projects",
            Self::EditReview => "Edit & review",
            Self::PreparePages => "Prepare pages",
            Self::ShareSign => "Share & sign",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::AddPages => "Bring PDFs, images and paper into your workspace.",
            Self::EditReview => "Change content, fill fields and discuss the document.",
            Self::PreparePages => "Clean up scans, recognize text and arrange your pages.",
            Self::ShareSign => "Save editable work, export a PDF or prepare an agreement.",
        }
    }
}

struct Tool {
    name: &'static str,
    title: &'static str,
    description: &'static str,
    keywords: &'static str,
    icon: &'static str,
    category: Category,
    target: Target,
}

const TOOLS: &[Tool] = &[
    Tool {
        name: "tool-edit",
        title: "Edit PDF",
        description: "Edit text, images, page boundaries and document properties.",
        keywords: "existing original content font native vector bookmark metadata",
        icon: "text",
        category: Category::EditReview,
        target: Target::Pane(Pane::Edit),
    },
    Tool {
        name: "tool-annotate",
        title: "Annotate",
        description: "Add notes, highlights, text and drawings.",
        keywords: "ink pen markup shapes stamp redact underline",
        icon: "annotate",
        category: Category::EditReview,
        target: Target::Pane(Pane::Annotate),
    },
    Tool {
        name: "tool-comments",
        title: "Review comments",
        description: "Read discussions, edit replies and resolve feedback.",
        keywords: "discussion thread annotation filter unresolved xfdf",
        icon: "comments",
        category: Category::EditReview,
        target: Target::Pane(Pane::Comments),
    },
    Tool {
        name: "tool-forms",
        title: "Fill & prepare forms",
        description: "Complete existing fields or create interactive forms.",
        keywords: "acroform checkbox input field required",
        icon: "forms",
        category: Category::EditReview,
        target: Target::Pane(Pane::Forms),
    },
    Tool {
        name: "tool-scan",
        title: "Scan & clean",
        description: "Crop, straighten and improve scanned pages.",
        keywords: "perspective edges distortion filters brightness contrast rotate",
        icon: "auto-prepare",
        category: Category::PreparePages,
        target: Target::Pane(Pane::Scan),
    },
    Tool {
        name: "tool-ocr",
        title: "Recognize text",
        description: "Extract text and make scanned pages searchable.",
        keywords: "ocr recognition language copy",
        icon: "ocr",
        category: Category::PreparePages,
        target: Target::Pane(Pane::Ocr),
    },
    Tool {
        name: "tool-pages",
        title: "Organize pages",
        description: "Reorder, rotate, duplicate or remove pages.",
        keywords: "move delete thumbnails selection blank",
        icon: "pages",
        category: Category::PreparePages,
        target: Target::Pane(Pane::Pages),
    },
    Tool {
        name: "tool-view",
        title: "View document",
        description: "Choose page views, navigate, zoom or focus on reading.",
        keywords: "continuous facing cover grid fit width single display",
        icon: "view",
        category: Category::PreparePages,
        target: Target::Pane(Pane::View),
    },
    Tool {
        name: "tool-export",
        title: "Save & export",
        description: "Save a project or export a PDF ready to share.",
        keywords: "download paper quality margins watermark flatten storage image",
        icon: "export",
        category: Category::ShareSign,
        target: Target::Pane(Pane::Export),
    },
    Tool {
        name: "tool-sign",
        title: "E-sign",
        description: "Prepare recipients and fields, then track agreements.",
        keywords: "signature sign envelope agreement certificate docusign",
        icon: "sign",
        category: Category::ShareSign,
        target: Target::Pane(Pane::Sign),
    },
    Tool {
        name: "tool-import",
        title: "Add PDF or images",
        description: "Add files from your device to the current document.",
        keywords: "import photos gallery open document",
        icon: "import",
        category: Category::AddPages,
        target: Target::Command("import"),
    },
    Tool {
        name: "tool-camera",
        title: "Scan with camera",
        description: "Capture paper with your device camera.",
        keywords: "photo image photograph scan",
        icon: "camera",
        category: Category::AddPages,
        target: Target::Command("camera"),
    },
    Tool {
        name: "tool-blank",
        title: "Add blank page",
        description: "Create a page for text, ink or annotations.",
        keywords: "new empty paper drawing",
        icon: "add-blank",
        category: Category::AddPages,
        target: Target::Command("add-blank"),
    },
    Tool {
        name: "tool-project",
        title: "Open project",
        description: "Switch to a saved project with its editable originals.",
        keywords: "restore pdfstudio saved history",
        icon: "open-project",
        category: Category::AddPages,
        target: Target::Command("open-project"),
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
    let help = if matches!(target, Target::Pane(_)) && state.pages.is_empty() {
        format!("{} Open a document to use this tool.", tool.description)
    } else {
        tool.description.to_owned()
    };
    button()
        .key(tool.name)
        .name(tool.name)
        .automation_properties_name(Some(tool.title.into()))
        .automation_properties_help_text(Some(help))
        .min_height(96.0)
        .padding(12.0)
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .horizontal_content_alignment(HorizontalAlignment::Stretch)
        .is_enabled(enabled)
        .on_click(move |_| match target {
            Target::Pane(pane) => open(pane),
            Target::Command(kind) => dispatch(json!({"type": kind})),
        })
        .child(rsx! {Grid{column_definitions:"24,*",column_spacing:12.0,
            Border{vertical_alignment:VerticalAlignment::Top,margin:(0.0,2.0,0.0,0.0),
                {icons::icon(tool.icon,22.0)}
            }
            StackPanel{Grid.column:1,spacing:6.0,vertical_alignment:VerticalAlignment::Center,
                TextBlock{text:tool.title,font_size:design::BODY_SIZE,font_weight:FontWeight::SemiBold,
                    text_wrapping:TextWrapping::Wrap}
                {caption(tool.description)}
            }
        }})
        .into_element()
}

fn group(
    category: Category,
    tools: &[&'static Tool],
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
                .column_spacing(design::ITEM_GAP)
                .children(cells)
                .into_element()
        })
        .collect::<Vec<_>>();
    stack_panel()
        .key(category.key())
        .name(category.key())
        .spacing(design::ITEM_GAP)
        .children([
            section_header(category.title(), category.description()),
            stack_panel()
                .spacing(design::ITEM_GAP)
                .children(rows)
                .into_element(),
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
    let tools = TOOLS
        .iter()
        .filter(|tool| matches(tool, &query))
        .collect::<Vec<_>>();
    let categories = if state.pages.is_empty() {
        [
            Category::AddPages,
            Category::EditReview,
            Category::PreparePages,
            Category::ShareSign,
        ]
    } else {
        [
            Category::EditReview,
            Category::PreparePages,
            Category::ShareSign,
            Category::AddPages,
        ]
    };
    let groups = categories
        .into_iter()
        .map(|category| {
            let matches = tools
                .iter()
                .copied()
                .filter(|tool| tool.category == category)
                .collect::<Vec<_>>();
            group(category, &matches, columns, &state, open.clone())
        })
        .collect::<Vec<_>>();
    let count = tools.len();
    rsx! {StackPanel{name:"tools-contents",spacing:design::SECTION_GAP,
        {text_box().name("tools-search").key("tools-search")
            .automation_properties_name(Some("Search tools".into()))
            .placeholder_text("Search tools, such as crop, forms or OCR")
            .text(search.get()).min_height(design::CONTROL_MIN)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .on_changed(TextBox::text_property(),move |value|search.set_if_changed(value.clone().unwrap_or_default()))
            .into_element()}
        Border{is_visible:!query.is_empty(),
            {caption(format!("{count} {} found",if count==1{"tool"}else{"tools"}))}
        }
        Border{is_visible:state.pages.is_empty(),
            {surface(rsx! {StackPanel{spacing:8.0,
                {heading("Start with a document")}
                {caption("Add a PDF or images, scan with your camera, or open a project. Editing tools become available when pages are open.")}
                WrapPanel{
                    {named_button("tools-start-import","Open files","import",!state.busy&&!state.camera_open,true,
                        ||dispatch(json!({"type":"import"})))}
                }
            }},12.0)}
        }
        {groups}
        StackPanel{is_visible:count==0,spacing:10.0,
            {heading("No matching tools")}
            {caption("Try text, crop, forms, comments, or export.")}
            {button().name("tools-clear-search").min_height(design::CONTROL_MIN)
                .horizontal_alignment(HorizontalAlignment::Left)
                .on_click(move |_|search.set(String::new())).child("Clear search").into_element()}
        }
    }}
}

/// Local search state without outer scrolling; the compact toolbox owns its viewport.
pub fn contents(state: &UiSnapshot, width: f64, open: Rc<dyn Fn(Pane)>) -> Element {
    rsx! {CatalogContents{state:state.clone(),width:width,open:open}}
}

/// Full catalog destination; width excludes application navigation.
pub fn catalog(state: &UiSnapshot, width: f64, open: Rc<dyn Fn(Pane)>) -> Element {
    rsx! {ScrollViewer{name:"tools-scroll",
        horizontal_scroll_bar_visibility:ScrollBarVisibility::Disabled,
        vertical_scroll_bar_visibility:ScrollBarVisibility::Auto,
        StackPanel{spacing:design::SECTION_GAP,margin:design::page_gutter(width),max_width:design::PAGE_MAX_WIDTH,
            {page_header("All tools","Choose a task. The document stays open as you move between tools.")}
            {contents(state,design::page_content_width(width),open)}
        }
    }}
}
