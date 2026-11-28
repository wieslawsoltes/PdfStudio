//! Professional adaptive PDF workspace, composed entirely from default WinUI controls.

use crate::canvas::DocumentCanvas;
use crate::{
    command, dispatch, files, icons, inspector, pages, review, state::UiSnapshot, widgets::*,
};
use ferroui_base::layout::{HorizontalAlignment, Orientation, VerticalAlignment};
use ferroui_base::media::{FontWeight, TextTrimming, TextWrapping};
use ferroui_base::{BoxedValue, Ref};
use ferroui_controls::automation::AutomationProperties;
use ferroui_controls::primitives::ScrollBarVisibility;
use ferroui_controls::{
    Border, Control, ItemsSource, NavigationViewBackButtonVisible, NavigationViewItem,
    NavigationViewPaneDisplayMode, TextBox,
};
use ferroui_view::prelude::*;
use serde_json::json;
use std::rc::Rc;

const SECTIONS: &[(&str, &str)] = &[
    ("home", "Home"),
    ("adjust", "Scan"),
    ("annotate", "Annotate"),
    ("comments", "Comments"),
    ("files", "Files"),
    ("export", "Export"),
];

fn home_card(
    name: &'static str,
    title: &'static str,
    description: &'static str,
    icon: &'static str,
    width: f64,
    on_click: impl Fn() + 'static,
) -> Element {
    button().name(name).automation_properties_name(Some(title.into()))
        .width(width).min_height(150.0).margin(6.0).padding(20.0)
        .horizontal_content_alignment(HorizontalAlignment::Stretch)
        .on_click(move |_|on_click()).child(rsx!{StackPanel{spacing:12.0,
            {icons::icon(icon,30.0)}
            TextBlock{text:title,font_size:16.0,font_weight:FontWeight::SemiBold,text_wrapping:TextWrapping::Wrap}
            {caption(description)}
        }}).into_element()
}

fn home(state: &UiSnapshot, phone: bool, width: f64, section: Signal<String>) -> Element {
    let card_width = if phone {
        (width - 52.0).max(240.0)
    } else {
        240.0
    };
    rsx! {ScrollViewer{horizontal_scroll_bar_visibility:ScrollBarVisibility::Disabled,vertical_scroll_bar_visibility:ScrollBarVisibility::Auto,
        StackPanel{spacing:18.0,margin:if phone{16.0}else{40.0},max_width:1060.0,
            TextBlock{text:"Your document starts here",font_size:if phone{27.0}else{36.0},font_weight:FontWeight::SemiBold,text_wrapping:TextWrapping::Wrap}
            {caption("Create a PDF from photos, scan paper, or continue an existing document. Your original images and reversible edits stay together.")}
            Border{is_visible:!state.pages.is_empty(),
                {named_button("resume-document",format!("Continue {} · {} pages",state.title,state.pages.len()),"document",true,true,move ||section.set("adjust".into()))}
            }
            WrapPanel{
                {home_card("empty-import","Import images or PDF","Choose photos from your gallery, image files, or an existing PDF.","import",card_width,move ||{section.set("adjust".into());command("import");})}
                {home_card("empty-camera","Scan with your camera","Capture a page, find its edges, and correct the perspective.","camera",card_width,move ||{section.set("adjust".into());command("camera");})}
                {home_card("open-project","Open a project","Restore pages, annotations, scan adjustments, and review comments.","open-project",card_width,move ||{section.set("adjust".into());command("open-project");})}
                {home_card("home-files","Open cloud files","Browse a device folder, Google Drive, Dropbox, OneDrive, or Files.","files",card_width,move ||section.set("files".into()))}
            }
            {surface(rsx!{StackPanel{spacing:12.0,
                {heading("A clear path from capture to PDF")}
                {caption("1  Add your pages    2  Straighten and clean    3  Annotate and review    4  Export or save")}
                WrapPanel{
                    {named_button("mode-guided","Guided workspace","auto-prepare",true,state.workspace_mode!="advanced",||dispatch(json!({"type":"ui-mode","value":"guided"})))}
                    {named_button("mode-advanced","Advanced workspace","adjust",true,state.workspace_mode=="advanced",||dispatch(json!({"type":"ui-mode","value":"advanced"})))}
                }
                {caption("Guided mode keeps the next step clear. Advanced mode opens the detailed image and annotation controls.")}
            }},20.0)}
            WrapPanel{
                {named_button("sample","Try a sample scan","sample",!state.busy,false,move ||{section.set("adjust".into());command("sample");})}
                {named_button("empty-blank","Start with a blank page","add-blank",!state.busy,false,move ||{section.set("adjust".into());command("add-blank");})}
            }
            {caption("You can also drop files into the workspace or paste an image from the clipboard. Cloud files are transferred only through the connections you choose.")}
        }
    }}
}

fn document_tools(state: &UiSnapshot, section: &str, show_inspector: Signal<bool>) -> Element {
    let enabled = state.selected_id.is_some() && !state.busy && !state.camera_open;
    let tools = if matches!(section, "annotate" | "comments") {
        rsx! {StackPanel{orientation:Orientation::Horizontal,spacing:4.0,
            {tool("Select","select",&state.tool,enabled)}
            {tool("Pan","pan",&state.tool,enabled)}
            {tool("Note","note",&state.tool,enabled)}
            {tool("Highlight","highlight",&state.tool,enabled)}
            {tool("Text","text",&state.tool,enabled)}
            {tool("Ink","ink",&state.tool,enabled)}
            {named_button("more-annotation-tools","All tools","annotate",enabled,false,move ||show_inspector.set(true))}
        }}
    } else {
        rsx! {StackPanel{orientation:Orientation::Horizontal,spacing:4.0,
            {tool("Select","select",&state.tool,enabled)}
            {tool("Pan","pan",&state.tool,enabled)}
            {tool("Crop","crop",&state.tool,enabled)}
            {named_button("quick-auto-crop","Find edges","crop",enabled,false,||command("auto-crop"))}
            {named_button("quick-auto-enhance","Auto clean","auto-enhance",enabled,false,||command("auto-enhance"))}
            {named_button("compare","Original","compare",enabled,state.compare_original,{
                let value=!state.compare_original;move ||dispatch(json!({"type":"compare","value":value}))
            })}
        }}
    };
    scroll_viewer()
        .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
        .vertical_scroll_bar_visibility(ScrollBarVisibility::Disabled)
        .child(tools)
        .into_element()
}

fn crop_bar(state: &UiSnapshot, phone: bool) -> Element {
    rsx! {StackPanel{spacing:8.0,margin:12.0,
        {heading("Refine the page boundary")}
        {caption(if phone{"Drag a corner, an edge, or the center. Pinch to zoom."}else{"Drag corners to correct perspective, edges to adjust a side, or the center to move the crop. Arrow keys nudge; Space selects the next handle."})}
        WrapPanel{
            {named_button("crop-detect","Find edges","crop",!state.busy,false,||command("auto-crop"))}
            {named_button("crop-reset","Full image","fit",!state.busy,false,||command("crop-reset"))}
            {named_button("crop-cancel","Cancel","close",!state.busy,false,||command("crop-cancel"))}
            {named_button("crop-apply","Apply crop","accept",!state.busy,true,crate::apply_crop)}
        }
    }}
}

#[component(rerender)]
pub fn Workspace() -> Element {
    let state_signal = use_signal(crate::snapshot);
    let width_signal = use_signal(|| crate::WIDTH.with(|value| value.get()));
    let revision = use_signal(|| 0u64);
    crate::STATE_SIGNAL.with(|slot| slot.set(Some(state_signal)));
    crate::WIDTH_SIGNAL.with(|slot| slot.set(Some(width_signal)));
    crate::REVISION.with(|slot| slot.set(Some(revision)));
    revision.get();
    let state = state_signal.get();
    let width = width_signal.get();
    let phone = width < 620.0;
    let compact = width < 1120.0;
    let section = use_signal(|| "adjust".to_string());
    let show_pages = use_signal(|| false);
    let show_inspector = use_signal(|| false);
    let comment_inputs = review::CommentInputs {
        search: use_signal(String::new),
        filter: use_signal(|| "all".into()),
        reply: use_signal(String::new),
    };
    let file_inputs = files::FileInputs {
        search: use_signal(String::new),
        name: use_signal(String::new),
        folder: use_signal(String::new),
        rename: use_signal(String::new),
        client_id: use_signal(String::new),
        tenant: use_signal(|| "common".into()),
        delete_id: use_signal(|| None),
        move_id: use_signal(|| None),
        copy: use_signal(|| false),
        replace_id: use_signal(|| None),
    };
    let nav_items: Vec<Ref<NavigationViewItem>> = use_hook(|| {
        SECTIONS
            .iter()
            .map(|(name, label)| {
                let item = NavigationViewItem::new();
                item.set_name(Some(format!("nav-{name}")));
                item.set_content(Some(Rc::new(label.to_string())));
                item.set_icon(Some(icons::native(name).upcast()));
                AutomationProperties::set_name(&item, Some(*label));
                item
            })
            .collect()
    });
    let nav_source: ItemsSource = use_hook({
        let items = nav_items.clone();
        move || {
            items
                .iter()
                .map(Control::boxed)
                .collect::<Vec<BoxedValue>>()
                .into()
        }
    });
    use_effect_with(
        (state.selected_id.clone(), state.camera_open),
        move |(id, camera)| {
            if *camera || (id.is_some() && matches!(section.get().as_str(), "home" | "files")) {
                section.set_if_changed("adjust".into());
            }
        },
    );
    let active = section.get();
    let show_files = active == "files" && !state.camera_open;
    let show_home =
        (state.pages.is_empty() || active == "home") && !state.camera_open && !show_files;
    let editor = !show_files && !show_home;
    let inspector_visible = editor && (!compact || show_inspector.get()) && !state.camera_open;
    let pages_visible = editor
        && (!compact || show_pages.get())
        && !state.camera_open
        && !(phone && inspector_visible);
    let page_width = if pages_visible {
        if phone {
            width as i32
        } else {
            186
        }
    } else {
        0
    };
    let inspector_width = if inspector_visible {
        if phone {
            width as i32
        } else if active == "comments" {
            350
        } else {
            320
        }
    } else {
        0
    };
    let can_edit = state.selected_id.is_some() && !state.busy && !state.camera_open;
    let selected = state
        .pages
        .iter()
        .find(|page| Some(&page.id) == state.selected_id.as_ref());
    let panel = match active.as_str() {
        "annotate" => review::tools_panel(&state),
        "comments" => review::comments_panel(&state, comment_inputs),
        "export" => inspector::export_panel(&state),
        _ => inspector::adjust_panel(&state),
    };
    let panel_tab = |label: &'static str, name: &'static str| {
        compact_button(
            format!("panel-{name}"),
            label,
            name,
            true,
            active == name,
            move || {
                section.set(name.into());
                show_inspector.set(true);
                show_pages.set(false);
            },
        )
    };
    let current_zoom = state.zoom;
    let title = text_box()
        .name("document-title")
        .automation_properties_name(Some("Document title".into()))
        .text(state.title.clone())
        .min_width(70.0)
        .max_width(430.0)
        .on_changed(TextBox::text_property(), |value| {
            dispatch(json!({"type":"rename-document","value":value}))
        })
        .into_element();
    let active_nav = if show_home { "home" } else { &active };
    let nav_selected = nav_items
        .iter()
        .find(|item| item.name().as_deref() == Some(&format!("nav-{active_nav}")))
        .map(Control::boxed);
    let body = rsx! {Grid{
        Grid{is_visible:editor,column_definitions:format!("{page_width},*,{inspector_width}"),
            Border{is_visible:pages_visible,border_thickness:(0.0,0.0,1.0,0.0),
                dynamic_resource(Border::border_brush_property(),"CardStrokeColorDefaultBrush"),
                {pages::pane(&state,phone)}
            }
            Grid{Grid.column:1,row_definitions:"Auto,*,Auto,Auto",is_visible:!(phone&&(inspector_visible||pages_visible)),
                Border{padding:(12.0,8.0),border_thickness:(0.0,0.0,0.0,1.0),
                    dynamic_resource(Border::border_brush_property(),"CardStrokeColorDefaultBrush"),
                    {document_tools(&state,&active,show_inspector)}
                }
                {El::<DocumentCanvas>::new().name("document-canvas").grid_row(1).is_enabled(!state.busy).into_element()}
                Border{Grid.row:2,is_visible:state.tool=="crop"&&!state.camera_open,
                    dynamic_resource(Border::background_property(),"LayerFillColorDefaultBrush"),{crop_bar(&state,phone)}
                }
                Border{Grid.row:2,is_visible:matches!(state.tool.as_str(),"polygon"|"polyline")&&!state.camera_open,padding:12.0,
                    StackPanel{spacing:8.0,
                        {caption("Tap or click to add vertices. Finish the shape when all vertices are placed.")}
                        WrapPanel{
                            {named_button("shape-finish","Finish shape","accept",!state.busy,true,crate::finish_annotation)}
                            {named_button("shape-cancel","Cancel shape","close",!state.busy,false,crate::cancel_annotation)}
                        }
                    }
                }
                Border{Grid.row:2,is_visible:state.camera_open,padding:16.0,
                    StackPanel{spacing:10.0,
                        {heading("Camera scan")}
                        {caption(state.camera_status.clone())}
                        WrapPanel{
                            {named_button("camera-capture","Capture page","camera",!state.busy,true,||command("camera-capture"))}
                            {named_button("camera-switch","Switch camera","rotate",true,false,||command("camera-switch"))}
                            {named_button("camera-close","Done","accept",true,false,||command("camera-close"))}
                        }
                    }
                }
                Border{Grid.row:3,padding:(12.0,6.0),
                    Grid{column_definitions:"*,Auto",
                        TextBlock{text:selected.map_or("Document workspace".to_string(),|p|format!("{} · {} × {} px",p.name,p.width,p.height)),
                            font_size:11.0,vertical_alignment:VerticalAlignment::Center,text_trimming:<dyn TextTrimming>::character_ellipsis()}
                        StackPanel{Grid.column:1,orientation:Orientation::Horizontal,spacing:3.0,
                            {compact_button("zoom-out","Zoom out","zoom-out",can_edit,false,move ||dispatch(json!({"type":"zoom","value":(current_zoom/1.25).max(0.25)})))}
                            {named_button("zoom-fit",format!("{:.0}%",state.zoom*100.0),"fit",can_edit,false,||dispatch(json!({"type":"zoom","value":1.0})))}
                            {compact_button("zoom-in","Zoom in","zoom-in",can_edit,false,move ||dispatch(json!({"type":"zoom","value":(current_zoom*1.25).min(8.0)})))}
                        }
                    }
                }
            }
            Border{Grid.column:2,is_visible:inspector_visible,padding:16.0,border_thickness:(1.0,0.0,0.0,0.0),
                dynamic_resource(Border::background_property(),"LayerFillColorDefaultBrush"),
                dynamic_resource(Border::border_brush_property(),"CardStrokeColorDefaultBrush"),
                Grid{row_definitions:"Auto,Auto,*",
                    StackPanel{spacing:10.0,
                        Grid{column_definitions:"*,Auto",
                            {heading(match active.as_str(){"annotate"=>"Annotations","comments"=>"Review","export"=>"Export settings",_=>"Scan & adjust"})}
                            Border{Grid.column:1,is_visible:compact,
                                {compact_button("close-inspector","Close tools","close",true,false,move ||show_inspector.set(false))}
                            }
                        }
                        {pages::properties(&state)}
                    }
                    StackPanel{Grid.row:1,orientation:Orientation::Horizontal,spacing:5.0,margin:(0.0,14.0),
                        {panel_tab("Scan and adjust","adjust")}{panel_tab("Annotations","annotate")}
                        {panel_tab("Comments","comments")}{panel_tab("Export settings","export")}
                    }
                    ScrollViewer{Grid.row:2,horizontal_scroll_bar_visibility:ScrollBarVisibility::Disabled,vertical_scroll_bar_visibility:ScrollBarVisibility::Auto,
                        {panel}
                    }
                }
            }
        }
        Border{is_visible:show_home,{home(&state,phone,width,section)}}
        Border{is_visible:show_files,{files::panel(&state,file_inputs,phone)}}
    }};
    let navigation = navigation_view()
        .name("workspace-navigation")
        .pane_title("Pdf Studio")
        .is_settings_visible(false)
        .is_back_button_visible(NavigationViewBackButtonVisible::Collapsed)
        .always_show_header(false)
        .compact_pane_length(56.0)
        .open_pane_length(218.0)
        .pane_display_mode(if phone {
            NavigationViewPaneDisplayMode::Top
        } else {
            NavigationViewPaneDisplayMode::LeftCompact
        })
        .is_pane_toggle_button_visible(!phone)
        .is_pane_open(false)
        .menu_items_source(Some(nav_source))
        .selected_item(nav_selected)
        .with(move |nav| {
            nav.item_invoked(move |event| {
                if let Some(item) = event.invoked_item_container() {
                    if let Some(name) = item
                        .name()
                        .and_then(|name| name.strip_prefix("nav-").map(str::to_string))
                    {
                        section.set(name.clone());
                        if !matches!(name.as_str(), "home" | "files") {
                            show_inspector.set(true);
                            show_pages.set(false);
                        }
                    }
                }
            })
            .detach();
        })
        .child(body)
        .into_element();
    let guided = state.workspace_mode != "advanced";
    rsx! {Border{
        dynamic_resource(Border::background_property(),"SolidBackgroundFillColorBaseBrush"),
        Grid{row_definitions:"60,Auto,*,30",
            Grid{column_definitions:"Auto,*,Auto",margin:(12.0,8.0),
                StackPanel{orientation:Orientation::Horizontal,spacing:9.0,vertical_alignment:VerticalAlignment::Center,
                    {compact_button("go-home","Pdf Studio home","document",true,false,move ||section.set("home".into()))}
                    TextBlock{text:"Pdf Studio",font_size:18.0,font_weight:FontWeight::SemiBold,is_visible:!phone,vertical_alignment:VerticalAlignment::Center}
                }
                Border{Grid.column:1,margin:(12.0,0.0),vertical_alignment:VerticalAlignment::Center,{title}}
                Border{Grid.column:2,vertical_alignment:VerticalAlignment::Center,
                    {if phone{compact_button("export","Export PDF","export",!state.pages.is_empty()&&!state.busy,true,||command("export"))}
                    else{named_button("export","Export PDF","export",!state.pages.is_empty()&&!state.busy,true,||command("export"))}}
                }
            }
            Border{Grid.row:1,padding:(12.0,7.0),border_thickness:(0.0,1.0,0.0,1.0),
                dynamic_resource(Border::border_brush_property(),"CardStrokeColorDefaultBrush"),
                Grid{column_definitions:"*,Auto",
                    ScrollViewer{horizontal_scroll_bar_visibility:ScrollBarVisibility::Auto,vertical_scroll_bar_visibility:ScrollBarVisibility::Disabled,
                        StackPanel{orientation:Orientation::Horizontal,spacing:5.0,
                            Border{is_visible:compact&&editor,
                                {compact_button("toggle-pages","Pages","pages",true,show_pages.get(),move ||{show_pages.update(|v|*v=!*v);show_inspector.set(false);})}
                            }
                            Border{is_visible:compact&&editor,
                                {compact_button("toggle-inspector","Tools","tools",true,show_inspector.get(),move ||{show_inspector.update(|v|*v=!*v);show_pages.set(false);})}
                            }
                            {compact_button("new-document","New document","new-document",!state.busy&&!state.camera_open,false,move ||{section.set("adjust".into());command("new-document");})}
                            {named_button("import","Import","import",!state.busy&&!state.camera_open,false,move ||{section.set("adjust".into());command("import");})}
                            {compact_button("camera","Camera","camera",!state.busy&&!state.camera_open,false,move ||{section.set("adjust".into());command("camera");})}
                            {compact_button("toolbar-open-project","Open project","files",!state.busy,false,move ||{section.set("adjust".into());command("open-project");})}
                            {compact_button("toolbar-save-project","Save project","save-project",!state.busy&&!state.pages.is_empty(),false,||command("save-project"))}
                            {compact_button("undo","Undo","undo",state.can_undo&&!state.busy,false,||command("undo"))}
                            {compact_button("redo","Redo","redo",state.can_redo&&!state.busy,false,||command("redo"))}
                        }
                    }
                    Border{Grid.column:1,is_visible:!phone,margin:(12.0,0.0,0.0,0.0),
                        {named_button("workspace-mode",if guided{"Guided"}else{"Advanced"},"adjust",true,false,move ||dispatch(json!({"type":"ui-mode","value":if guided{"advanced"}else{"guided"}})))}
                    }
                }
            }
            Border{Grid.row:2,{navigation}}
            Border{Grid.row:3,padding:(12.0,5.0),border_thickness:(0.0,1.0,0.0,0.0),
                dynamic_resource(Border::border_brush_property(),"CardStrokeColorDefaultBrush"),
                Grid{column_definitions:"*,Auto",
                    TextBlock{text:state.error.clone().unwrap_or_else(||state.status.clone()),font_size:11.0,text_trimming:<dyn TextTrimming>::character_ellipsis()}
                    TextBlock{Grid.column:1,text:format!("{} pages",state.pages.len()),font_size:11.0,margin:(10.0,0.0,0.0,0.0)}
                }
            }
            ProgressBar{Grid.row:1,is_visible:state.busy,height:3.0,vertical_alignment:VerticalAlignment::Bottom,minimum:0.0,maximum:100.0,value:state.progress,is_indeterminate:state.progress<=0.0}
        }
    }}
}
