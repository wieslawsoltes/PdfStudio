//! Virtualized page thumbnails and reversible document organization.
//!
//! The list owns a finite native scrolling viewport. Item data is lazy and its
//! identity changes only when page identities/order change; the recycling
//! template reads current metadata without constructing an element per page.

use crate::thumbnail_priority::thumbnail_priority;
use crate::{dispatch, state::UiSnapshot, widgets::*};
use ferroui_base::input::KeyboardNavigationMode;
use ferroui_base::interactivity::RoutedEventHandlerToken;
use ferroui_base::layout::{HorizontalAlignment, VerticalAlignment};
use ferroui_base::media::{Stretch, TextTrimming, TextWrapping};
use ferroui_base::threading::{Dispatcher, DispatcherPriority};
use ferroui_base::{BoxedValue, Point, Ref, Thickness, WeakRef};
use ferroui_controls::primitives::{ScrollBarVisibility, SelectingItemsControl};
use ferroui_controls::templates::{FuncTemplate, ITemplateOf};
use ferroui_controls::{
    IItemsList, IKeyIndexMapping, ItemsSource, ListBox, ListBoxItem, Panel, ScrollViewer, TextBox,
    VirtualizingStackPanel,
};
use ferroui_view::prelude::*;

ferroui_base::ferro_thread_local! {
    static PAGE_ACTIONS: Cell<Option<Signal<bool>>> = const { Cell::new(None) };
}

/// Reveal existing page actions for guidance without performing a page edit or
/// replacing the retained list and its selection/scroll state.
pub(crate) fn reveal_actions() {
    if let Some(signal) = PAGE_ACTIONS.with(Cell::get) {
        if signal.is_alive() {
            signal.set_if_changed(true);
        }
    }
}
use serde_json::{json, Value};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

#[derive(Clone, PartialEq, Eq)]
struct PageItem {
    id: String,
    index: usize,
}

struct PageItems {
    ids: Vec<String>,
    indices: HashMap<String, usize>,
}

impl PageItems {
    fn new(state: &UiSnapshot) -> Self {
        let ids: Vec<_> = state.pages.iter().map(|page| page.id.clone()).collect();
        let indices = ids
            .iter()
            .enumerate()
            .map(|(index, id)| (id.clone(), index))
            .collect();
        Self { ids, indices }
    }

    fn matches(&self, state: &UiSnapshot) -> bool {
        self.ids.len() == state.pages.len()
            && self
                .ids
                .iter()
                .zip(&state.pages)
                .all(|(id, page)| id == &page.id)
    }
}

impl IKeyIndexMapping for PageItems {
    fn key_from_index(&self, index: i32) -> String {
        usize::try_from(index)
            .ok()
            .and_then(|index| self.ids.get(index))
            .cloned()
            .unwrap_or_default()
    }

    fn index_from_key(&self, key: &str) -> i32 {
        self.indices.get(key).map_or(-1, |index| *index as i32)
    }
}

impl IItemsList for PageItems {
    fn key_index_mapping(&self) -> Option<&dyn IKeyIndexMapping> {
        Some(self)
    }

    fn count(&self) -> usize {
        self.ids.len()
    }

    fn get_at(&self, index: usize) -> Option<BoxedValue> {
        Some(Rc::new(PageItem {
            id: self.ids.get(index)?.clone(),
            index,
        }))
    }

    fn index_of(&self, item: &Option<BoxedValue>) -> i32 {
        item.as_ref()
            .and_then(|item| item.downcast_ref::<PageItem>())
            .map_or(-1, |item| self.index_from_key(&item.id))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Clone)]
struct PageSource {
    pages: Rc<PageItems>,
    source: ItemsSource,
}

#[derive(Default)]
struct ListMetrics {
    source_revision: Cell<u64>,
    selection_reveals: Cell<u64>,
    row_renders: Cell<u64>,
}

struct ListHandle {
    list: WeakRef<ListBox>,
    metrics: Weak<ListMetrics>,
    scroll_changed: RoutedEventHandlerToken,
}

impl Drop for ListHandle {
    fn drop(&mut self) {
        if let Some(list) = self.list.upgrade() {
            list.remove_handler(ScrollViewer::scroll_changed_event(), self.scroll_changed);
        }
    }
}

ferroui_base::ferro_thread_local! {
    static PAGE_LIST: RefCell<Option<ListHandle>> = const { RefCell::new(None) };
    static THUMBNAIL_WATCHERS: RefCell<HashMap<String, Vec<Signal<u64>>>> = RefCell::new(HashMap::new());
    static THUMBNAIL_REQUEST_QUEUED: Cell<bool> = const { Cell::new(false) };
    static THUMBNAIL_REQUEST: RefCell<Option<(u64, Vec<String>)>> = const { RefCell::new(None) };
    static EXTRA_THUMBNAIL_DEMAND: RefCell<HashMap<String, usize>> = RefCell::new(HashMap::new());
}

/// Coalesce recycled row lifecycle events after layout; request only mounted
/// rows. Host and native bitmap caches are both bounded independently of pages.
pub(crate) fn queue_thumbnail_request() {
    if THUMBNAIL_REQUEST_QUEUED.with(|slot| slot.replace(true)) {
        return;
    }
    Dispatcher::ui_thread().post_local(move || {
        THUMBNAIL_REQUEST_QUEUED.with(|slot| slot.set(false));
        let revision = crate::SNAPSHOT.with(|slot| slot.borrow().preview_revision);
        let mut ids = thumbnail_demand();
        EXTRA_THUMBNAIL_DEMAND.with(|slot| {
            let mut additional: Vec<_> = slot.borrow().keys().cloned().collect();
            additional.sort();
            for id in additional {
                if !ids.contains(&id) { ids.push(id); }
            }
        });
        ids.truncate(32);
        let key = (revision, ids);
        if THUMBNAIL_REQUEST.with(|slot| slot.borrow().as_ref() == Some(&key)) { return; }
        let pages: Vec<_> = key.1.iter().map(|id| json!({"id":id,"maxSide":300})).collect();
        THUMBNAIL_REQUEST.with(|slot| *slot.borrow_mut() = Some(key));
        dispatch(json!({"type":"view-thumbnails","revision":revision,"pages":pages,"cached":crate::thumbnail_ids()}));
    }, DispatcherPriority::BACKGROUND);
}

/// Realized containers include the recycling panel's offscreen cache. Their
/// random document IDs carry no spatial order: rank visible rows first, then
/// the nearest cached rows, before bounding work for a very tall viewport.
fn thumbnail_demand() -> Vec<String> {
    let list = PAGE_LIST.with(|slot| {
        slot.borrow()
            .as_ref()
            .and_then(|handle| handle.list.upgrade())
    });
    let Some(list) = list.filter(|list| list.is_effectively_visible()) else {
        return vec![];
    };
    let height = list.bounds().height;
    let mut rows = Vec::new();
    for container in list.get_realized_containers() {
        let index = list.index_from_container(&container);
        if index < 0 {
            continue;
        }
        let id = crate::SNAPSHOT.with(|slot| {
            slot.borrow()
                .pages
                .get(index as usize)
                .map(|page| page.id.clone())
        });
        let Some(id) =
            id.filter(|id| THUMBNAIL_WATCHERS.with(|slot| slot.borrow().contains_key(id)))
        else {
            continue;
        };
        let top = container
            .translate_point(Point::default(), &list)
            .map_or(f64::INFINITY, |point| point.y);
        let priority = thumbnail_priority(top, container.bounds().height, height);
        rows.push((priority, index, id));
    }
    rows.sort_by(|a, b| {
        a.0 .0
            .cmp(&b.0 .0)
            .then_with(|| a.0 .1.total_cmp(&b.0 .1))
            .then(a.1.cmp(&b.1))
    });
    rows.into_iter().map(|(_, _, id)| id).collect()
}

/// Refresh only the mounted template hosts for this page. The image itself is
/// retained by the shared thumbnail cache; no list source or shell state changes.
pub(crate) fn thumbnail_changed(id: &str) {
    let watchers = THUMBNAIL_WATCHERS.with(|slot| slot.borrow().get(id).cloned());
    for revision in watchers.into_iter().flatten() {
        if revision.is_alive() {
            revision.update(|value| *value = value.wrapping_add(1));
        }
    }
}

struct ThumbnailRegistration {
    id: RefCell<String>,
    live: Cell<bool>,
    revision: Signal<u64>,
    extra: bool,
}

impl ThumbnailRegistration {
    fn loaded(&self) {
        if self.live.get() {
            return;
        }
        self.set_live(true);
        // Thumbnail delivery can precede Loaded after the template has read
        // the cache. Refresh once after subscribing to close that handoff gap.
        // The retained row stays loaded across this rerender.
        if self.revision.is_alive() {
            self.revision.update(|value| *value = value.wrapping_add(1));
        }
    }

    fn set_live(&self, live: bool) {
        if self.live.replace(live) == live {
            return;
        }
        let id = self.id.borrow().clone();
        if self.extra {
            EXTRA_THUMBNAIL_DEMAND.with(|slot| {
                let mut demand = slot.borrow_mut();
                if live {
                    *demand.entry(id.clone()).or_default() += 1;
                } else if let Some(count) = demand.get_mut(&id) {
                    *count = count.saturating_sub(1);
                    if *count == 0 {
                        demand.remove(&id);
                    }
                }
            });
        }
        if live {
            THUMBNAIL_WATCHERS.with(|slot| {
                slot.borrow_mut().entry(id).or_default().push(self.revision);
            });
        } else {
            THUMBNAIL_WATCHERS.with(|slot| {
                let mut watchers = slot.borrow_mut();
                if let Some(rows) = watchers.get_mut(&id) {
                    rows.retain(|revision| revision != &self.revision);
                    if rows.is_empty() {
                        watchers.remove(&id);
                    }
                }
            });
        }
        queue_thumbnail_request();
    }

    fn set_page(&self, id: &str) {
        if self.id.borrow().as_str() != id {
            let live = self.live.get();
            self.set_live(false);
            *self.id.borrow_mut() = id.to_string();
            self.set_live(live);
        }
    }
}

/// Read-only evidence from the actual native list and its scroll presenter.
pub(crate) fn view_state() -> Value {
    let handle = PAGE_LIST.with(|slot| {
        let slot = slot.borrow();
        let handle = slot.as_ref()?;
        Some((handle.list.upgrade()?, handle.metrics.upgrade()?))
    });
    let Some((list, metrics)) = handle else {
        return Value::Null;
    };
    let mut indices: Vec<_> = list
        .get_realized_containers()
        .iter()
        .map(|container| list.index_from_container(container))
        .filter(|index| *index >= 0)
        .collect();
    indices.sort_unstable();
    let panel = list
        .presenter()
        .and_then(|presenter| presenter.panel())
        .and_then(|panel| panel.cast::<VirtualizingStackPanel>());
    let scroll = list
        .scroll()
        .and_then(|scroll| scroll.cast::<ScrollViewer>());
    let offset = scroll.as_ref().map(|scroll| scroll.offset());
    let extent = scroll.as_ref().map(|scroll| scroll.extent());
    let viewport = scroll.as_ref().map(|scroll| scroll.viewport());
    json!({
        "visible":list.is_effectively_visible(),
        "count":list.item_count(),
        "virtualizing":panel.is_some(),
        "cacheLength":panel.as_ref().map(|panel|panel.cache_length()),
        "realizedCount":indices.len(),
        "firstRealizedIndex":indices.first().copied(),
        "lastRealizedIndex":indices.last().copied(),
        "realizedIndices":indices,
        "selectedIndex":list.selected_index(),
        "offset":{"x":offset.map_or(0.0,|v|v.x),"y":offset.map_or(0.0,|v|v.y)},
        "extent":{"width":extent.map_or(0.0,|v|v.width),"height":extent.map_or(0.0,|v|v.height)},
        "viewport":{"width":viewport.map_or(0.0,|v|v.width),"height":viewport.map_or(0.0,|v|v.height)},
        "inertia":scroll.as_ref().is_some_and(|scroll|scroll.is_scroll_inertia_enabled()),
        "chaining":scroll.as_ref().is_some_and(|scroll|scroll.is_scroll_chaining_enabled()),
        "sourceRevision":metrics.source_revision.get(),
        "selectionReveals":metrics.selection_reveals.get(),
        "rowRenders":metrics.row_renders.get(),
        "cachedThumbnails":crate::thumbnail_ids().len(),
    })
}

pub fn pane(state: &UiSnapshot, _phone: bool) -> Element {
    rsx! {PagesPane{state:state.clone()}}
}

#[component(rerender)]
fn PagesPane(state: UiSnapshot) -> Element {
    let cache = use_hook(|| Rc::new(RefCell::new(None::<PageSource>)));
    let source = {
        let mut cache = cache.borrow_mut();
        if cache
            .as_ref()
            .is_none_or(|cached| !cached.pages.matches(&state))
        {
            let pages = Rc::new(PageItems::new(&state));
            *cache = Some(PageSource {
                source: ItemsSource::new(pages.clone()),
                pages,
            });
        }
        cache.as_ref().unwrap().clone()
    };
    let list_ref = use_hook(NodeRef::<ListBox>::new);
    let metrics = use_hook(|| Rc::new(ListMetrics::default()));
    let synchronizing = use_hook(|| Rc::new(Cell::new(false)));
    let previous_selection = use_hook(|| Rc::new(RefCell::new(None::<Option<String>>)));
    let actions_open = use_signal(|| false);
    PAGE_ACTIONS.with(|slot| slot.set(Some(actions_open)));
    let show_actions = actions_open.get();
    use_effect_with(show_actions, |_| queue_thumbnail_request());
    let item_template = use_hook(|| {
        let metrics = metrics.clone();
        template(move |item: PageItem| page_row(item, metrics.clone()))
    });
    let items_panel = use_hook(|| {
        let panel: Rc<dyn ITemplateOf<Option<Ref<Panel>>>> = FuncTemplate::new(|| {
            let panel = VirtualizingStackPanel::new();
            // Half a viewport on either side keeps inertial scrolling smooth
            // while keeping the realized rows independent of document length.
            panel.set_cache_length(0.5);
            Some(panel.upcast())
        });
        panel
    });
    let selected_index = state
        .selected_id
        .as_ref()
        .map_or(-1, |id| source.pages.index_from_key(id));
    let syncing = synchronizing.clone();
    let previous = previous_selection.clone();
    let sync_metrics = metrics.clone();
    use_effect_with(
        (source.source.clone(), state.selected_id.clone()),
        move |(source, selected_id)| {
            let Some(list) = list_ref.get_untracked() else {
                return;
            };
            // Source replacement and native selection reconciliation are
            // presentation updates, never host selection commands.
            syncing.set(true);
            if list.items_source().as_ref() != Some(source) {
                list.set_items_source(Some(source.clone()));
                sync_metrics
                    .source_revision
                    .set(sync_metrics.source_revision.get() + 1);
            }
            list.set_selected_index(selected_index);
            syncing.set(false);
            let reveal = previous.borrow().as_ref() != Some(selected_id);
            *previous.borrow_mut() = Some(selected_id.clone());
            if reveal && selected_index >= 0 {
                sync_metrics
                    .selection_reveals
                    .set(sync_metrics.selection_reveals.get() + 1);
                list.scroll_into_view(selected_index);
            }
        },
    );
    let mount_metrics = metrics.clone();
    let list = list_box()
        .name("pages-scroll")
        .automation_properties_name(Some("Document pages".into()))
        .grid_row(1)
        .min_height(0.0)
        .padding(0.0)
        .border_thickness(0.0)
        .is_visible(!show_actions)
        .is_enabled(!state.busy && !show_actions)
        // Keep the retained list's selected row and scroll position, but do
        // not let its TabOnce active element intercept navigation to actions
        // while the list is hidden. Restore the native list behavior on return.
        .keyboard_navigation_tab_navigation(if show_actions {
            KeyboardNavigationMode::Continue
        } else {
            KeyboardNavigationMode::Once
        })
        .clip_to_bounds(true)
        .auto_scroll_to_selected_item(false)
        .scroll_viewer_horizontal_scroll_bar_visibility(ScrollBarVisibility::Disabled)
        .scroll_viewer_vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
        .scroll_viewer_is_scroll_inertia_enabled(true)
        .scroll_viewer_is_scroll_chaining_enabled(false)
        .items_panel(items_panel)
        .item_template(item_template)
        .node_ref(list_ref)
        .on_changed(
            SelectingItemsControl::selected_index_property(),
            move |index| {
                if synchronizing.get() || *index < 0 {
                    return;
                }
                let id = crate::SNAPSHOT.with(|slot| {
                    let state = slot.borrow();
                    state
                        .pages
                        .get(*index as usize)
                        .filter(|page| {
                            !state.busy && state.selected_id.as_deref() != Some(&page.id)
                        })
                        .map(|page| page.id.clone())
                });
                if let Some(id) = id {
                    crate::toolbars::navigate_to_page(&id);
                }
            },
        )
        .on_loaded(move |_| {
            // The initial effect can run before the native template creates
            // its presenter; a loaded list can queue its initial reveal.
            if let Some(list) = list_ref.get_untracked() {
                if list.selected_index() >= 0 {
                    list.scroll_into_view(list.selected_index());
                }
            }
            queue_thumbnail_request();
        })
        .with(move |list| {
            // Routed-event tokens identify subscriptions owned by Interactive;
            // replacing the retained list handle explicitly removes the old
            // handler, including a repeated builder application to this list.
            let scroll_changed = list.add_handler(ScrollViewer::scroll_changed_event(), |_, _| {
                queue_thumbnail_request()
            });
            PAGE_LIST.with(|slot| {
                *slot.borrow_mut() = Some(ListHandle {
                    list: list.downgrade(),
                    metrics: Rc::downgrade(&mount_metrics),
                    scroll_changed,
                });
            });
            list.container_prepared(|args| {
                if let Some(item) = args.container().cast::<ListBoxItem>() {
                    item.set_horizontal_content_alignment(HorizontalAlignment::Stretch);
                    item.set_padding(Thickness::uniform(0.0));
                }
            })
            .detach();
        })
        .into_element();
    rsx! {Grid{name:"pages-pane",row_definitions:"44,*",row_spacing:8.0,
        Grid{column_definitions:"*,44,44",column_spacing:4.0,
            StackPanel{spacing:2.0,vertical_alignment:VerticalAlignment::Center,
                {heading(if show_actions{"Page actions".into()}else{format!("{} {}",state.pages.len(),if state.pages.len()==1{"page"}else{"pages"})})}
                {caption(format!("{} selected",state.selection_count))}
            }
            Border{Grid.column:1,
                {compact_button("select-all","Select all pages","select-all",!state.pages.is_empty()&&!state.busy,false,||crate::command("select-all"))}}
            Border{Grid.column:2,
                {compact_button("page-options",if show_actions{"Back to pages"}else{"Page actions"},if show_actions{"back"}else{"more"},true,show_actions,
                    move ||actions_open.update(|open|*open=!*open))}}
        }
        {list}
        ScrollViewer{name:"page-actions-scroll",Grid.row:1,is_visible:show_actions,is_enabled:show_actions,
            horizontal_scroll_bar_visibility:ScrollBarVisibility::Disabled,vertical_scroll_bar_visibility:ScrollBarVisibility::Auto,
            is_scroll_inertia_enabled:true,is_scroll_chaining_enabled:false,
            StackPanel{spacing:12.0,
                {icon_heading("Arrange current page","pages")}
                {page_actions(&state)}
                {rule()}
                {icon_heading("Add pages","add")}
                {panel_action_rows([
                    panel_action("Add pages","import",!state.busy),
                    panel_action("Blank page","add-blank",!state.busy),
                ])}
                Expander{horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,name:"page-details",AutomationProperties.name:Some("Selected page".into()),header:expander_heading("Selected page","pages"),is_expanded:false,
                    StackPanel{spacing:8.0,margin:(0.0,8.0),{page_name(&state)}}
                }
                {caption("Checkboxes select pages for export and batch adjustments. Page actions affect the current page.")}
            }
        }
    }}
}

fn page_row(item: PageItem, metrics: Rc<ListMetrics>) -> Element {
    metrics.row_renders.set(metrics.row_renders.get() + 1);
    let revision = use_signal(|| 0_u64);
    let _ = revision.get();
    let registration = use_hook(|| {
        Rc::new(ThumbnailRegistration {
            id: RefCell::new(item.id.clone()),
            live: Cell::new(false),
            revision,
            extra: false,
        })
    });
    let changed_registration = registration.clone();
    use_effect_with(item.id.clone(), move |id| changed_registration.set_page(id));
    let cleanup_registration = registration.clone();
    use_effect_with((), move |_| {
        on_cleanup(move || cleanup_registration.set_live(false));
    });
    let read = |state: &UiSnapshot| {
        let index = state
            .pages
            .get(item.index)
            .filter(|page| page.id == item.id)
            .map(|_| item.index)
            .or_else(|| state.pages.iter().position(|page| page.id == item.id))?;
        Some((
            state.pages[index].clone(),
            index,
            state.selected_id.as_deref() == Some(item.id.as_str()),
            state.busy,
        ))
    };
    // Only realized hosts subscribe. Reading by index avoids cloning the
    // document snapshot or searching the whole document for every visible row.
    let row = crate::STATE_SIGNAL.with(|slot| slot.get()).map_or_else(
        || crate::SNAPSHOT.with(|slot| read(&slot.borrow())),
        |state| state.with(read),
    );
    let Some((page, index, current, busy)) = row else {
        return Element::Empty;
    };
    let id = page.id;
    let select_id = id.clone();
    let checked_id = id.clone();
    let source = crate::thumbnail(&id);
    let loaded_registration = registration.clone();
    let unloaded_registration = registration;
    grid()
        .name(format!("page-row-{id}"))
        .column_definitions("44,*")
        .height(96.0)
        .margin((0.0, 2.0))
        .on_loaded(move |_| loaded_registration.loaded())
        .on_unloaded(move |_| unloaded_registration.set_live(false))
        .child(
            check_box()
                .name(format!("select-{id}"))
                .automation_properties_name(Some(format!("Select page {} for batch actions", index + 1)))
                .vertical_alignment(VerticalAlignment::Center)
                .min_width(44.0)
                .width(44.0)
                .max_width(44.0)
                .min_height(44.0)
                .is_enabled(!busy)
                .is_checked(Some(page.selected))
                // Click is raised by an actual toggle, unlike IsChecked
                // property changes when a recycled row receives new data.
                .on_click(move |_| {
                    let value = crate::SNAPSHOT.with(|slot| {
                        let state = slot.borrow();
                        state.pages.iter().find(|page| page.id == checked_id)
                            .filter(|_| !state.busy).map(|page| !page.selected)
                    });
                    if let Some(value) = value {
                        dispatch(json!({"type":"select-page-toggle","id":checked_id,"value":value}));
                    }
                }),
        )
        .child(
            button()
                .grid_column(1)
                .name(format!("page-{id}"))
                .automation_properties_name(Some(format!("Page {}: {}{}", index + 1, page.name, if current { ", current page" } else { "" })))
                .class(if current { "accent" } else { "" })
                .padding((8.0, 8.0))
                .min_width(0.0)
                .is_enabled(!busy)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .horizontal_content_alignment(HorizontalAlignment::Stretch)
                .on_click(move |_| crate::toolbars::navigate_to_page(&select_id))
                .child(rsx! {Grid{column_definitions:"56,*",column_spacing:12.0,
                    Border{background:"White",width:56.0,height:72.0,corner_radius:3.0,
                        Grid{
                            TextBlock{is_visible:source.is_none(),text:format!("{}",index+1),font_size:24.0,foreground:"Black",
                                horizontal_alignment:HorizontalAlignment::Center,vertical_alignment:VerticalAlignment::Center}
                            Image{source:source,stretch:Stretch::Uniform,margin:4.0}
                        }
                    }
                    StackPanel{Grid.column:1,spacing:4.0,vertical_alignment:VerticalAlignment::Center,
                        TextBlock{text:format!("Page {}",index+1),font_size:14.0}
                        TextBlock{text:page.name,font_size:13.0,text_wrapping:TextWrapping::Wrap,max_lines:2,
                            text_trimming:<dyn TextTrimming>::character_ellipsis()}
                        TextBlock{text:format!("{} × {}",page.width,page.height),font_size:12.0}
                    }
                }}),
        )
        .into_element()
}

/// A bounded review page reuses the ordinary thumbnail cache and its targeted
/// notifications. Only mounted workflow rows add demand; no shell publication
/// or full workflow rerender is needed when a thumbnail arrives.
#[component(rerender)]
fn ReviewThumbnail(id: String, number: usize) -> Element {
    let revision = use_signal(|| 0_u64);
    revision.get();
    let registration = use_hook(|| {
        Rc::new(ThumbnailRegistration {
            id: RefCell::new(id.clone()),
            live: Cell::new(false),
            revision,
            extra: true,
        })
    });
    let changed = registration.clone();
    use_effect_with(id.clone(), move |id| changed.set_page(id));
    let cleanup = registration.clone();
    use_effect_with((), move |_| on_cleanup(move || cleanup.set_live(false)));
    let loaded = registration.clone();
    let unloaded = registration;
    let source = crate::thumbnail(&id);
    border().name(format!("workflow-thumbnail-{id}")).width(56.0).height(72.0)
        .background("White").corner_radius(3.0)
        .on_loaded(move|_|loaded.loaded()).on_unloaded(move|_|unloaded.set_live(false))
        .child(rsx!{Grid{
            TextBlock{is_visible:source.is_none(),text:number.to_string(),font_size:20.0,foreground:"Black",
                horizontal_alignment:HorizontalAlignment::Center,vertical_alignment:VerticalAlignment::Center}
            Image{source:source,stretch:Stretch::Uniform,margin:4.0}
        }}).into_element()
}
pub(crate) fn thumbnail_card(id: &str, number: usize) -> Element {
    rsx! {ReviewThumbnail{id:id.to_owned(),number:number}}
}

fn page_name(state: &UiSnapshot) -> Element {
    let page = state
        .pages
        .iter()
        .find(|p| Some(&p.id) == state.selected_id.as_ref());
    let enabled = page.is_some() && !state.busy;
    let name = page.map_or(String::new(), |p| p.name.clone());
    rsx! {StackPanel{spacing:5.0,
        {caption("Page name")}
        {text_box().name("page-name").automation_properties_name(Some("Page name".into()))
            .placeholder_text("Select a page").text(name).is_enabled(enabled).min_height(44.0)
            .on_changed(TextBox::text_property(),|value|{
                let changed=crate::SNAPSHOT.with(|slot|{
                    let state=slot.borrow();
                    state.pages.iter().find(|page|Some(&page.id)==state.selected_id.as_ref())
                        .is_some_and(|page|Some(&page.name)!=value.as_ref())
                });
                if changed {dispatch(json!({"type":"rename-page","value":value}));}
            }).into_element()}
    }}
}

fn page_actions(state: &UiSnapshot) -> Element {
    let index = state
        .pages
        .iter()
        .position(|page| Some(&page.id) == state.selected_id.as_ref());
    let enabled = index.is_some() && !state.busy;
    panel_action_rows([
        panel_button(
            "page-up",
            "Move page up",
            "up",
            enabled && index.is_some_and(|index| index > 0),
            false,
            || dispatch(json!({"type":"move-page","direction":-1})),
        ),
        panel_button(
            "page-down",
            "Move page down",
            "down",
            enabled && index.is_some_and(|index| index + 1 < state.pages.len()),
            false,
            || dispatch(json!({"type":"move-page","direction":1})),
        ),
        panel_button(
            "rotate",
            "Rotate page clockwise",
            "rotate",
            enabled,
            false,
            || dispatch(json!({"type":"rotate","degrees":90})),
        ),
        panel_button(
            "duplicate",
            "Duplicate page",
            "duplicate",
            enabled,
            false,
            || crate::command("duplicate"),
        ),
        panel_button("delete", "Delete page", "delete", enabled, false, || {
            crate::command("delete")
        }),
    ])
}
