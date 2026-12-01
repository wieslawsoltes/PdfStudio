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

    fn icon(self) -> &'static str {
        match self {
            Self::AddPages => "add",
            Self::EditReview => "edit",
            Self::PreparePages => "pages",
            Self::ShareSign => "export",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::AddPages => "Bring PDFs, images and paper into your workspace.",
            Self::EditReview => "Edit content, complete forms and review feedback.",
            Self::PreparePages => "Improve scans and organize your document.",
            Self::ShareSign => "Save your work or prepare an agreement.",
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
    Tool { name:"tool-find", title:"Find & replace", description:"Find text across the PDF and review replacements.", keywords:"search words match whole text replace", icon:"search", category:Category::EditReview, target:Target::Pane(Pane::Find) },
    Tool { name:"tool-stories", title:"Linked text stories", description:"Flow styled text through frames and across pages.", keywords:"paragraph typography fonts layout reflow columns overflow stories", icon:"text", category:Category::EditReview, target:Target::Pane(Pane::Stories) },
    Tool { name:"tool-compare-pdf", title:"Compare documents", description:"Align pages and inspect content changes between PDFs.", keywords:"diff revision compare changes versions", icon:"compare", category:Category::EditReview, target:Target::Pane(Pane::Compare) },
    Tool { name:"tool-layers", title:"Layers", description:"Manage visibility, print states and saved configurations.", keywords:"ocg optional content visibility layers drawing", icon:"layers", category:Category::PreparePages, target:Target::Pane(Pane::Layers) },
    Tool { name:"tool-accessibility", title:"Accessibility & tags", description:"Review reading order, language and alternative text.", keywords:"accessibility tags reading order structure alt text pdfua autotag", icon:"tag", category:Category::PreparePages, target:Target::Pane(Pane::Accessibility) },
    Tool { name:"tool-production", title:"Print & document production", description:"Check fonts and color, set boxes, clean and optimize.", keywords:"preflight pdfa pdfx color icc trim bleed page labels numbering xmp metadata optimize sanitize print", icon:"settings", category:Category::PreparePages, target:Target::Pane(Pane::Production) },
    Tool { name:"tool-protect", title:"Protect & certificates", description:"Open protected PDFs, encrypt output and sign with a certificate.", keywords:"security password encryption aes256 certificate pkcs12 pfx cms signature timestamp trust verify", icon:"shield", category:Category::ShareSign, target:Target::Pane(Pane::Protect) },
    Tool { name:"tool-attachments", title:"Attachments", description:"Add, rename, extract and remove embedded files.", keywords:"portfolio attachments embedded files associated data", icon:"attach", category:Category::ShareSign, target:Target::Pane(Pane::Attachments) },
    Tool { name:"tool-convert", title:"Export to Office", description:"Create editable Word, Excel and PowerPoint documents.", keywords:"convert office docx xlsx pptx word excel powerpoint table export", icon:"export", category:Category::ShareSign, target:Target::Pane(Pane::Convert) },
    Tool {
        name: "tool-edit",
        title: "Edit PDF",
        description: "Change text, images and page bounds.",
        keywords:
            "existing original content font native vector bookmark metadata properties boundaries",
        icon: "text",
        category: Category::EditReview,
        target: Target::Pane(Pane::Edit),
    },
    Tool {
        name: "tool-annotate",
        title: "Annotate",
        description: "Add notes, highlights and drawings.",
        keywords: "ink pen markup shapes stamp redact underline",
        icon: "annotate",
        category: Category::EditReview,
        target: Target::Pane(Pane::Annotate),
    },
    Tool {
        name: "tool-comments",
        title: "Review comments",
        description: "Reply to comments and resolve feedback.",
        keywords: "discussion thread annotation filter unresolved xfdf replies",
        icon: "comments",
        category: Category::EditReview,
        target: Target::Pane(Pane::Comments),
    },
    Tool {
        name: "tool-forms",
        title: "Fill & prepare forms",
        description: "Fill fields or prepare a form.",
        keywords: "acroform checkbox input field required interactive",
        icon: "forms",
        category: Category::EditReview,
        target: Target::Pane(Pane::Forms),
    },
    Tool {
        name: "tool-scan",
        title: "Scan & clean",
        description: "Crop, straighten and clean up pages.",
        keywords: "perspective edges distortion filters brightness contrast rotate",
        icon: "auto-prepare",
        category: Category::PreparePages,
        target: Target::Pane(Pane::Scan),
    },
    Tool {
        name: "tool-ocr",
        title: "Recognize text",
        description: "Read text from scanned pages.",
        keywords: "ocr recognition language copy extract searchable",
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
        description: "Page views, zoom and reading controls.",
        keywords: "continuous facing cover grid fit width single display navigate focus",
        icon: "view",
        category: Category::PreparePages,
        target: Target::Pane(Pane::View),
    },
    Tool {
        name: "tool-export",
        title: "Save & export",
        description: "Save a project or export a PDF.",
        keywords: "download paper quality margins watermark flatten storage image",
        icon: "export",
        category: Category::ShareSign,
        target: Target::Pane(Pane::Export),
    },
    Tool {
        name: "tool-sign",
        title: "E-sign",
        description: "Prepare and track agreements.",
        keywords: "signature sign envelope agreement certificate docusign recipients fields",
        icon: "sign",
        category: Category::ShareSign,
        target: Target::Pane(Pane::Sign),
    },
    Tool {
        name: "tool-import",
        title: "Add PDF or images",
        description: "Add PDFs or images to your document.",
        keywords: "import photos gallery open document device current",
        icon: "import",
        category: Category::AddPages,
        target: Target::Command("import"),
    },
    Tool {
        name: "tool-camera",
        title: "Scan with camera",
        description: "Capture paper with your camera.",
        keywords: "photo image photograph scan device",
        icon: "camera",
        category: Category::AddPages,
        target: Target::Command("camera"),
    },
    Tool {
        name: "tool-blank",
        title: "Add blank page",
        description: "Add a page for notes and drawings.",
        keywords: "new empty paper drawing text ink annotations",
        icon: "add-blank",
        category: Category::AddPages,
        target: Target::Command("add-blank"),
    },
    Tool {
        name: "tool-project",
        title: "Open project",
        description: "Restore a saved editable project.",
        keywords: "restore pdfstudio saved history originals",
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
            Target::Pane(Pane::Protect) => !state.busy,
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
        .min_height(76.0)
        .padding(12.0)
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .vertical_alignment(VerticalAlignment::Stretch)
        .horizontal_content_alignment(HorizontalAlignment::Stretch)
        .is_enabled(enabled)
        .on_click(move |_| match target {
            Target::Pane(pane) => open(pane),
            Target::Command(kind) => dispatch(json!({"type": kind})),
        })
        .child(rsx! {Grid{column_definitions:"24,*",column_spacing:12.0,
            Border{vertical_alignment:VerticalAlignment::Center,
                {icons::icon(tool.icon,22.0)}
            }
            StackPanel{Grid.column:1,spacing:4.0,vertical_alignment:VerticalAlignment::Center,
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
    compact: bool,
    state: &UiSnapshot,
    open: Rc<dyn Fn(Pane)>,
) -> Element {
    if tools.is_empty() {
        return Element::Empty;
    }
    let cards = tools
        .iter()
        .map(|tool| card(tool, state, open.clone()))
        .collect::<Vec<_>>();
    stack_panel()
        .key(category.key())
        .name(category.key())
        .spacing(design::ITEM_GAP)
        .children([
            stack_panel()
                .spacing(4.0)
                .children([
                    icon_heading(category.title(), category.icon()),
                    if compact {
                        Element::Empty
                    } else {
                        caption(category.description())
                    },
                ])
                .into_element(),
            action_grid(cards, columns),
        ])
        .into_element()
}

#[component(rerender)]
fn CatalogContents(state: UiSnapshot, width: f64, open: Rc<dyn Fn(Pane)>) -> Element {
    let search = use_signal(String::new);
    let query = search.get().trim().to_lowercase();
    let columns = if width >= 960.0 {
        4
    } else if width >= 540.0 {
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
            group(
                category,
                &matches,
                columns,
                width < 600.0,
                &state,
                open.clone(),
            )
        })
        .collect::<Vec<_>>();
    let count = tools.len();
    rsx! {StackPanel{name:"tools-contents",spacing:if width<600.0{16.0}else{design::SECTION_GAP},
        {action_grid([
            panel_button("tools-workflows","Workflows","workflows",true,true,
                crate::workflows::open),
            panel_button("tools-guides","Guided tasks","guide",true,false,
                ||dispatch(json!({"type":"guide-library"}))),
            panel_button("tools-help","Help & guides","help",true,false,
                ||dispatch(json!({"type":"help-library"}))),
        ],2)}
        {text_box().name("tools-search").key("tools-search")
            .automation_properties_name(Some("Search tools".into()))
            .placeholder_text("Search tools")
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
                {caption("Open a PDF, image or saved project to use editing tools.")}
                {panel_button("tools-start-import","Open files","open-project",!state.busy&&!state.camera_open,true,
                    ||dispatch(json!({"type":"import"})))}
            }},12.0)}
        }
        {groups}
        StackPanel{is_visible:count==0,spacing:10.0,
            {heading("No matching tools")}
            {caption("Try text, crop, forms, comments, or export.")}
            {panel_button("tools-clear-search","Clear search","close",true,false,move ||search.set(String::new()))}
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
            {page_header("All tools","Choose a tool for your document.")}
            {contents(state,design::page_content_width(width),open)}
        }
    }}
}
