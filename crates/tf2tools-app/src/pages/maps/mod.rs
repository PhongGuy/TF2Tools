//! The Maps page: serveme.tf's community maps in a searchable, sortable list, each one
//! downloadable into `tf/maps`, and removable when TF2Tools put it there. A source strip
//! switches between All (both sources in one view), serveme.tf and GameBanana's maps, the
//! latter browsed from the synced catalogue.

pub mod all_view;
pub mod gb_tab;
pub mod model;

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IndexPath, Selectable as _, Sizable as _,
};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, Global, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, WeakEntity,
    Window, div, px,
};
use tf2tools_core::{LogLevel, MapState, NewLogEntry, StoreClient};

use crate::activity;
use crate::favorites::favorites_toggle;
use crate::i18n::{self, Phrase, tr};
use crate::ids;
use crate::map_messages::{
    describe_map_download, describe_map_remove, describe_map_sync, map_stopped, map_stopped_phrase,
    map_sync_phrase,
};
use crate::pages::common::no_tf2_warning;
use crate::services::{OpError, Services, Tf2State, require_tf2, run_blocking, tf2_state};
use crate::shell::CONTENT_PADDING;
use crate::shell::confirm::{Confirm, confirm};
use crate::shell::route::Page;
use crate::shell::toast::{ToastKind, toast, toast_error};
use crate::store_download::format_bytes;
use crate::store_messages::{busy_text, busy_title};
use crate::tokio_bridge;
use crate::widgets::label_option::LabelOption;
use crate::widgets::menu_rows::MenuRows;
use crate::widgets::scroll::scroll_area;
use crate::widgets::search::search_input;
use crate::widgets::sectioned_grid::{Scroll, SectionLayout, SectionSpec, SectionedGrid};
use crate::widgets::store_error::error_line;
use crate::widgets::store_header::StoreHeader;
use crate::widgets::tip::tip;
use crate::widgets::{Named as _, labelled};
use all_view::MapsAll;
use gb_tab::GbMapsTab;
use model::{MapRow, MapSort, SORTS, count_label, last_played_label, sort_label, visible};

const ROW_HEIGHT: f32 = 44.;
const PLAYED_WIDTH: f32 = 96.;
const LAST_WIDTH: f32 = 112.;
const SIZE_WIDTH: f32 = 88.;
const ACTION_WIDTH: f32 = 160.;
// Below this window width the play columns give their room to the map name.
const WIDE_WINDOW: Pixels = px(1100.);

/// The client the page fetches serveme.tf's list with. The app installs it at startup;
/// without it (as in tests that do not ask for one) the page shows the cached list only.
pub struct MapListSource(pub StoreClient);

impl Global for MapListSource {}

impl MapListSource {
    pub fn install(cx: &mut App, client: StoreClient) {
        cx.set_global(Self(client));
    }
}

/// A running download: the map and its bytes so far of the announced size.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Running {
    name: String,
    done: u64,
    total: Option<u64>,
}

type Labels = Entity<SelectState<MenuRows<LabelOption>>>;

/// Where the Maps page lists maps from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapsSource {
    All,
    Serveme,
    GameBanana,
}

impl MapsSource {
    /// The chips' order in the source strip.
    pub const ORDER: [MapsSource; 3] =
        [MapsSource::All, MapsSource::Serveme, MapsSource::GameBanana];

    /// The key in the source chip's id.
    pub fn key(self) -> &'static str {
        match self {
            MapsSource::All => "all",
            MapsSource::Serveme => "serveme",
            MapsSource::GameBanana => "gamebanana",
        }
    }

    // The source's place in `ORDER`, which is also the slot of its scroll in the page.
    fn slot(self) -> usize {
        match self {
            MapsSource::All => 0,
            MapsSource::Serveme => 1,
            MapsSource::GameBanana => 2,
        }
    }

    /// The source chip's label; the two sites are proper nouns and stay untranslated.
    pub fn title(self) -> SharedString {
        match self {
            MapsSource::All => tr!("maps.source.all"),
            MapsSource::Serveme => "serveme.tf".into(),
            MapsSource::GameBanana => "GameBanana".into(),
        }
    }
}

/// The Maps page. It reads the cached list on creation and asks for a fresh one once; it
/// is kept while hidden, so search, sort and scroll survive a trip to another page.
pub struct MapsPage {
    rows: Vec<MapRow>,
    /// Bumped whenever `rows` is replaced, so All re-sorts only for a new list.
    rows_version: u64,
    /// Indexes into `rows` that pass the search, in sort order.
    shown: Vec<usize>,
    sort: MapSort,
    /// The search text `shown` was filtered by; render refilters when the box differs.
    query: String,
    loaded: bool,
    syncing: bool,
    /// The page has asked for a fresh list, so a return does not fetch again.
    refreshed: bool,
    // Whether the window is too narrow for the play columns; set each render, and shared
    // with All's column titles.
    compact: Rc<Cell<bool>>,
    error: Option<Phrase>,
    downloading: Option<Running>,
    /// Bumped by every load; a load that lands under an older generation is dropped.
    load_generation: u64,
    /// The serveme.tf rows as one untitled table in the page's scroll.
    serveme: SectionedGrid,
    /// One page scroll per source, by `MapsSource::slot`; the showing source's moves the toolbar
    /// and the rows or cards together, so a hidden source's changes never move the page.
    scrolls: [ScrollHandle; 3],
    search: Entity<InputState>,
    sort_select: Labels,
    source: MapsSource,
    /// GameBanana's map tab, built the first time that source shows.
    gamebanana: Option<Entity<GbMapsTab>>,
    /// The All source, built the first time it shows.
    all: Option<MapsAll>,
    /// The language the search box and sort Select were titled in.
    language: &'static str,
    _subscriptions: Vec<Subscription>,
}

// The Activity Log row for `action` on map `name` that ended as `kind`: the toast's title
// and the map as the message; a failure keeps the toast's reason as its details.
fn log_row(kind: ToastKind, action: &str, title: &str, name: &str, text: &str) -> NewLogEntry {
    let message = format!("{title}: {name}");
    if kind == ToastKind::Error {
        NewLogEntry::new(LogLevel::Error, "maps", action, message).with_details(text)
    } else {
        NewLogEntry::new(LogLevel::Info, "maps", action, message)
    }
}

// The sort Select's rows, titled in the current language.
fn sort_rows() -> Vec<LabelOption> {
    LabelOption::keyed(
        ids::MAPS_SORT,
        SORTS
            .iter()
            .map(|(value, sort)| (*value, sort_label(*sort))),
    )
}

impl MapsPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("maps.search"))
                .clean_on_escape()
        });
        let sort_select = cx.new(|cx| {
            SelectState::new(
                MenuRows::from(sort_rows()),
                Some(IndexPath::default()),
                window,
                cx,
            )
        });
        let subscriptions = vec![
            // A TF2 folder found or moved changes which maps the game already has.
            cx.observe(&tf2_state(cx), |page, _, cx| page.reload(cx)),
            cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe(
                &sort_select,
                |page, _, event: &SelectEvent<MenuRows<LabelOption>>, cx| {
                    if let SelectEvent::Confirm(Some(value)) = event
                        && let Some((_, sort)) = SORTS.iter().find(|(v, _)| v == value)
                    {
                        page.set_sort(*sort, cx);
                    }
                },
            ),
        ];
        let scrolls: [ScrollHandle; 3] = Default::default();
        let serveme = SectionedGrid::new(Page::Maps, ids::MAPS_LIST, Vec::new())
            .in_page(scrolls[MapsSource::Serveme.slot()].clone());
        let mut page = Self {
            rows: Vec::new(),
            rows_version: 0,
            shown: Vec::new(),
            sort: MapSort::Name,
            query: String::new(),
            loaded: false,
            syncing: false,
            refreshed: false,
            compact: Rc::default(),
            error: None,
            downloading: None,
            load_generation: 0,
            serveme,
            scrolls,
            search,
            sort_select,
            source: MapsSource::All,
            gamebanana: None,
            all: None,
            language: i18n::current(),
            _subscriptions: subscriptions,
        };
        page.lay_serveme(Scroll::Top);
        // All is built at once, as the page opens on it; GameBanana's own tab waits for its chip.
        page.select_source(MapsSource::All, window, cx);
        page.reload(cx);
        page
    }

    /// True once a read of the cached list has landed.
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// True while serveme.tf's list is being fetched.
    pub fn is_syncing(&self) -> bool {
        self.syncing
    }

    /// True while a map downloads.
    pub fn is_downloading(&self) -> bool {
        self.downloading.is_some()
    }

    /// The names shown, in order.
    pub fn shown_names(&self) -> Vec<String> {
        self.shown
            .iter()
            .map(|&i| self.rows[i].name.clone())
            .collect()
    }

    /// The state of the listed map `name`, if it is listed.
    pub fn state_of(&self, name: &str) -> Option<MapState> {
        self.rows.iter().find(|r| r.name == name).map(|r| r.state)
    }

    /// The player message of the last failed fetch, if any.
    pub fn error(&self) -> Option<SharedString> {
        self.error.as_ref().map(Phrase::text)
    }

    pub fn search_input(&self) -> &Entity<InputState> {
        &self.search
    }

    pub fn sort(&self) -> MapSort {
        self.sort
    }

    /// The serveme.tf source's rows.
    pub fn serveme_grid(&self) -> &SectionedGrid {
        &self.serveme
    }

    pub fn set_sort(&mut self, sort: MapSort, cx: &mut Context<Self>) {
        if sort != self.sort {
            self.sort = sort;
            self.refilter(Scroll::Top, cx);
        }
    }

    /// Re-reads the states on return, since the player may have changed `tf/maps` meanwhile.
    /// Hides every built source while the page is away; showing it wakes only the selected one.
    pub fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if hidden {
            for source in MapsSource::ORDER {
                self.set_source_hidden(source, true, cx);
            }
        } else {
            self.reload(cx);
            self.set_source_hidden(self.source, false, cx);
        }
    }

    // The page is kept while other pages show, so a language switched meanwhile retitles the
    // search box and the sort Select here; the Select keeps its chosen sort.
    fn follow_language(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.language == i18n::current() {
            return;
        }
        self.language = i18n::current();
        self.search.update(cx, |input, cx| {
            input.set_placeholder(tr!("maps.search"), window, cx)
        });
        self.sort_select.update(cx, |select, cx| {
            select.set_items(MenuRows::from(sort_rows()), window, cx)
        });
        if let Some(all) = &self.all {
            all.search_input().update(cx, |input, cx| {
                input.set_placeholder(tr!("maps.search"), window, cx)
            });
        }
    }

    /// The source showing; All when the page is made.
    pub fn source(&self) -> MapsSource {
        self.source
    }

    /// Shows `source`, building All or the GameBanana tab the first time it shows.
    pub fn select_source(
        &mut self,
        source: MapsSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The source left behind sleeps as it would with the page away, so it drops its image
        // wants and holds its re-reads until it shows again.
        let left = std::mem::replace(&mut self.source, source);
        if left != source {
            self.set_source_hidden(left, true, cx);
        }
        if source == MapsSource::GameBanana && self.gamebanana.is_none() {
            let scroll = self.scrolls[source.slot()].clone();
            self.gamebanana = Some(cx.new(|cx| {
                let mut tab = GbMapsTab::new(window, cx);
                tab.set_page(scroll);
                tab
            }));
        }
        if source == MapsSource::All && self.all.is_none() {
            let compact = Rc::clone(&self.compact);
            let mut all = MapsAll::new(
                &self.rows,
                self.rows_version,
                self.loaded,
                compact,
                window,
                cx,
            );
            all.set_page(self.scrolls[source.slot()].clone());
            self.all = Some(all);
        }
        // A source the page hid when it went away wakes when the player picks it.
        self.set_source_hidden(source, false, cx);
        cx.notify();
    }

    /// GameBanana's map tab, once built.
    pub fn gamebanana(&self) -> Option<Entity<GbMapsTab>> {
        self.gamebanana.clone()
    }

    /// The All source, once built.
    pub fn all(&self) -> Option<&MapsAll> {
        self.all.as_ref()
    }

    /// The names All's serveme.tf section lists, in order; empty before All is built.
    pub fn all_names(&self) -> Vec<String> {
        self.all.as_ref().map_or_else(Vec::new, |all| {
            all.shown()
                .iter()
                .map(|&i| self.rows[i].name.clone())
                .collect()
        })
    }

    /// Filters All's serveme section now and its GameBanana section after the search debounce.
    pub fn set_all_search(&mut self, text: String, cx: &mut Context<Self>) {
        if let Some(all) = self.all.as_mut() {
            all.set_search(text, &self.rows, cx);
        }
        self.refresh_all(cx);
        cx.notify();
    }

    /// Turns All's Favorites filter on or off; a no-op before All is built.
    pub fn set_all_favorites_only(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Some(all) = self.all.as_mut() {
            all.set_favorites_only(on, cx);
        }
        cx.notify();
    }

    // Brings All in line with the page's rows; All's search and a row load both come here.
    fn refresh_all(&mut self, cx: &mut Context<Self>) {
        if let Some(all) = self.all.as_mut() {
            all.follow_serveme(&self.rows, self.rows_version, self.loaded, cx);
        }
    }

    // Lays the serveme.tf rows out as one untitled table under their column titles.
    fn lay_serveme(&mut self, scroll: Scroll) {
        let compact = Rc::clone(&self.compact);
        let layout = SectionLayout::Table {
            row_height: px(ROW_HEIGHT),
        };
        let spec = SectionSpec::new("serveme", "", layout, self.shown.len())
            .caption(move |cx| Self::column_titles(compact.get(), cx).into_any_element());
        self.serveme.set_sections(vec![spec], scroll);
    }

    // Only a drawn source holds image wants; serveme.tf's rows hold none, so it has nothing
    // to hide.
    fn set_source_hidden(&mut self, source: MapsSource, hidden: bool, cx: &mut Context<Self>) {
        match source {
            MapsSource::All => {
                if let Some(all) = self.all.as_mut() {
                    all.set_hidden(hidden, cx);
                }
            }
            MapsSource::Serveme => {}
            MapsSource::GameBanana => {
                if let Some(tab) = &self.gamebanana {
                    tab.update(cx, |tab, cx| tab.set_hidden(hidden, cx));
                }
            }
        }
    }

    // As on the HUD Store, a joined group of h-9 chips.
    fn source_strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let buttons = MapsSource::ORDER.map(|source| {
            Button::new(ids::store_source_chip(Page::Maps, source.key()))
                .label(source.title())
                .h(px(36.))
                .selected(self.source == source)
                .on_click(
                    cx.listener(move |page, _, window, cx| page.select_source(source, window, cx)),
                )
        });
        h_flex().id(ids::MAPS_SOURCE_TABS).test_support().child(
            ButtonGroup::new(ids::MAPS_SOURCE_GROUP)
                .outline()
                .children(buttons),
        )
    }

    // Recomputes the shown rows from the search and sort. A new search or sort passes `Top`
    // and starts at the top of the rows; a reloaded list passes `Keep` and stays in place.
    fn refilter(&mut self, scroll: Scroll, cx: &mut Context<Self>) {
        self.query = self.search.read(cx).value().to_string();
        self.shown = visible(&self.rows, &self.query, self.sort);
        self.lay_serveme(scroll);
        self.refresh_all(cx);
        cx.notify();
    }

    // Reads the cached list with each map's state off the UI thread; the first landing asks
    // for a fresh list, which reloads again when it brings anything new.
    fn reload(&mut self, cx: &mut Context<Self>) {
        self.load_generation += 1;
        let generation = self.load_generation;
        let install = tf2_state(cx).read(cx).install().cloned();
        // A failed read comes back as `None` so its line is worded at draw; only a panic
        // reaches the `OpError` arm.
        let loading = run_blocking(cx, move |s| {
            Ok(s.store
                .maps(install.as_ref())
                .map(|entries| entries.iter().map(MapRow::from).collect::<Vec<_>>())
                .inspect_err(|e| tracing::warn!(error = %e, "reading the map list failed"))
                .ok())
        });
        cx.spawn(async move |page, cx| {
            let loaded = loading.await;
            let _ = page.update(cx, |page, cx| {
                if page.load_generation != generation {
                    return;
                }
                match loaded {
                    Ok(Some(rows)) => {
                        page.rows = rows;
                        page.rows_version += 1;
                    }
                    Ok(None) => page.error = Some(Phrase::new(|| tr!("messages.maps.read"))),
                    Err(err) => page.error = Some(Phrase::new(move || err.description())),
                }
                page.loaded = true;
                page.refilter(Scroll::Keep, cx);
                if !page.refreshed {
                    page.refresh(false, cx);
                }
            });
        })
        .detach();
    }

    /// Fetches serveme.tf's list when the cache is stale, or always when `force`; a no-op
    /// while one runs or when the app installed no `MapListSource`.
    pub fn refresh(&mut self, force: bool, cx: &mut Context<Self>) {
        let Some(client) = cx.try_global::<MapListSource>().map(|s| s.0.clone()) else {
            return;
        };
        if self.syncing {
            return;
        }
        self.refreshed = true;
        self.syncing = true;
        cx.notify();
        if !tokio_bridge::is_running(cx) {
            tokio_bridge::init(cx);
        }
        let job = tokio_bridge::spawn(cx, async move { client.sync_maps(force).await });
        cx.spawn(async move |page, cx| {
            let joined = job.await;
            let _ = page.update(cx, |page, cx| {
                page.syncing = false;
                match joined {
                    Ok(Ok(outcome)) => {
                        page.error = None;
                        if !outcome.is_fresh() {
                            page.reload(cx);
                        }
                    }
                    Ok(Err(e)) => {
                        describe_map_sync(&e).log("map list fetch");
                        page.error = Some(map_sync_phrase(&e));
                    }
                    Err(_) => page.error = Some(map_stopped_phrase()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Downloads `name` into the game's maps folder, one at a time, then toasts and reloads.
    pub fn download(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.downloading.is_some() {
            toast(window, cx, ToastKind::Info, busy_title(), busy_text());
            return;
        }
        let install = match require_tf2(cx) {
            Ok(install) => install,
            Err(err) => return toast_error(window, cx, &err),
        };
        let store = cx.global::<Services>().store.clone();
        self.downloading = Some(Running {
            name: name.to_owned(),
            done: 0,
            total: None,
        });
        cx.notify();
        if !tokio_bridge::is_running(cx) {
            tokio_bridge::init(cx);
        }
        // Only the newest byte count is kept, so a slow frame skips counts rather than queueing them.
        let (tx, mut rx) = tokio::sync::watch::channel((0u64, None::<u64>));
        let map = name.to_owned();
        let job = tokio_bridge::spawn(cx, async move {
            let report = move |done, total| {
                tx.send_replace((done, total));
            };
            store.download_map(&install, &map, &report).await
        });
        let name = name.to_owned();
        cx.spawn_in(window, async move |page, cx| {
            while rx.changed().await.is_ok() {
                let (done, total) = *rx.borrow_and_update();
                let _ = page.update(cx, |page, cx| {
                    if let Some(running) = &mut page.downloading {
                        running.done = done;
                        running.total = total;
                        cx.notify();
                    }
                });
            }
            let joined = job.await;
            let _ = page.update_in(cx, |page, window, cx| {
                page.downloading = None;
                let (kind, title, text): (_, SharedString, SharedString) = match joined {
                    Ok(Ok(())) => (
                        ToastKind::Success,
                        tr!("maps.toast.downloaded_title"),
                        tr!("maps.toast.downloaded", name = name),
                    ),
                    Ok(Err(e)) => {
                        let failure = describe_map_download(&e);
                        failure.log("map download");
                        let title = tr!("maps.toast.download_failed");
                        (ToastKind::Error, title, failure.message.into())
                    }
                    Err(e) => {
                        let title = tr!("maps.toast.download_failed");
                        (
                            ToastKind::Error,
                            title,
                            map_stopped(e.to_string()).message.into(),
                        )
                    }
                };
                activity::record(cx, log_row(kind, "download", &title, &name, &text));
                toast(window, cx, kind, title, text);
                page.reload(cx);
            });
        })
        .detach();
    }

    /// Asks, then deletes the downloaded map `name` from the game's maps folder.
    pub fn remove(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let install = match require_tf2(cx) {
            Ok(install) => install,
            Err(err) => return toast_error(window, cx, &err),
        };
        let answer = confirm(Confirm::remove_map(name), window, cx);
        let name = name.to_owned();
        cx.spawn_in(window, async move |page, cx| {
            if answer.recv().await != Ok(true) {
                return;
            }
            let map = name.clone();
            let removing = page.update(cx, |_, cx| {
                run_blocking(cx, move |s| {
                    s.store.remove_map(&install, &map).map_err(|e| {
                        OpError::core(
                            tr!("messages.action.remove_failed"),
                            describe_map_remove(&e).message,
                        )
                    })
                })
            });
            let Ok(removing) = removing else {
                return;
            };
            let removed = removing.await;
            let _ = page.update_in(cx, |page, window, cx| {
                match removed {
                    Ok(()) => {
                        let title = tr!("maps.toast.removed_title");
                        let text = tr!("maps.toast.removed", name = name);
                        let row = log_row(ToastKind::Success, "remove", &title, &name, &text);
                        activity::record(cx, row);
                        toast(window, cx, ToastKind::Success, title, text);
                    }
                    Err(err) => {
                        let failed = tr!("messages.action.map_remove_failed");
                        let text = err.description();
                        let row = log_row(ToastKind::Error, "remove", &failed, &name, &text);
                        activity::record(cx, row);
                        toast_error(window, cx, &err);
                    }
                }
                page.reload(cx);
            });
        })
        .detach();
    }

    // serveme.tf's list in the shared store header: search and the count, with Sort and
    // Refresh ending the same row at its right edge.
    fn toolbar(&self, cx: &mut Context<Self>) -> StoreHeader {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let syncing = self.syncing;
        let search = div()
            .id(ids::MAPS_SEARCH)
            .test_support()
            .w_full()
            .child(search_input(&self.search, ids::MAPS_SEARCH_CLEAR, muted, cx).h_9());
        let count = labelled(
            div().text_sm().text_color(muted),
            ids::MAPS_COUNT,
            count_label(self.shown.len(), self.rows.len()),
        );
        let sort = h_flex()
            .gap_2()
            .items_center()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(muted)
                    .child(tr!("maps.sort.title")),
            )
            .child(
                div()
                    .id(ids::MAPS_SORT)
                    .test_support()
                    .w(px(160.))
                    .child(Select::new(&self.sort_select).h_9()),
            );
        let refresh = Button::new(ids::MAPS_REFRESH)
            .outline()
            .icon(IconName::RefreshCw)
            .label(if syncing {
                tr!("maps.button.refreshing")
            } else {
                tr!("maps.button.refresh")
            })
            .loading(syncing)
            .loading_icon(IconName::RefreshCw)
            .disabled(syncing || !cx.has_global::<MapListSource>())
            .on_click(cx.listener(|page, _, _, cx| page.refresh(true, cx)));
        StoreHeader::new()
            .search(search)
            .count(count)
            .sort(sort)
            .action(refresh)
    }

    fn error_line(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let error = self.error.as_ref().map(Phrase::text)?;
        let page = cx.entity().downgrade();
        let on_retry = move |_: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |page, cx| page.refresh(true, cx));
        };
        Some(error_line(
            ids::MAPS_ERROR,
            ids::MAPS_RETRY,
            error,
            on_retry,
            cx,
        ))
    }

    fn column_titles(compact: bool, cx: &App) -> impl IntoElement + use<> {
        let cell = |width: f32, text: SharedString| {
            div().w(px(width)).flex_none().text_right().child(text)
        };
        h_flex()
            .id(ids::MAPS_COLUMNS)
            .test_support()
            .px_3()
            .pb_2()
            .gap_3()
            .border_b_1()
            .border_color(cx.theme().border)
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(cx.theme().muted_foreground)
            .child(div().flex_1().min_w_0().child(tr!("maps.table.map")))
            .when(!compact, |row| {
                row.child(cell(PLAYED_WIDTH, tr!("maps.table.times_played")))
                    .child(cell(LAST_WIDTH, tr!("maps.table.last_played")))
            })
            .child(cell(SIZE_WIDTH, tr!("maps.table.size")))
            .child(div().w(px(ACTION_WIDTH)).flex_none())
    }

    // Why no serveme.tf row shows, first match wins: still loading, none at all, or the search.
    fn empty_text(&self) -> SharedString {
        if self.rows.is_empty() && (self.syncing || !self.loaded) {
            tr!("maps.empty.loading")
        } else if self.rows.is_empty() {
            tr!("maps.empty.none")
        } else {
            tr!("maps.empty.no_match")
        }
    }

    fn empty_state(text: SharedString, cx: &App) -> AnyElement {
        // A line longer than the column wraps, centred, rather than spilling past it.
        h_flex()
            .justify_center()
            .py_12()
            .child(labelled(
                div()
                    .min_w_0()
                    .text_center()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground),
                ids::MAPS_EMPTY,
                text,
            ))
            .into_any_element()
    }

    // Each row reads its map from the page while the grid lays out, so a frame builds only
    // the rows the page shows.
    fn rows(&mut self, has_tf2: bool, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        let item = move |_: usize, ix: usize, _: Pixels, _: &mut Window, cx: &mut App| {
            let Some(page) = this.upgrade() else {
                return div().into_any_element();
            };
            let page = page.read(cx);
            match page.shown.get(ix).and_then(|&i| page.rows.get(i)) {
                Some(map) => map_row(map, page, has_tf2, this.clone(), cx),
                None => div().into_any_element(),
            }
        };
        let text = self.empty_text();
        let empty =
            move |_: usize, _: &mut Window, cx: &mut App| Self::empty_state(text.clone(), cx);
        self.serveme.render(item, empty)
    }
}

// One map: its name, play count, last day played and size, then what the player can do.
fn map_row(
    map: &MapRow,
    shown_in: &MapsPage,
    has_tf2: bool,
    page: WeakEntity<MapsPage>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let name = map.name.clone();
    let running = shown_in.downloading.as_ref();
    let cell = |width: f32, text: String| {
        div()
            .w(px(width))
            .flex_none()
            .text_right()
            .text_color(muted)
            .child(text)
    };
    let state_label = |text: SharedString| {
        labelled(
            div().text_sm().text_color(muted),
            ids::map_state(&map.name),
            text,
        )
    };
    let action: AnyElement = match map.state {
        MapState::Downloaded => {
            let remove_name = name.clone();
            let page = page.clone();
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    Icon::new(IconName::Check)
                        .size_4()
                        .text_color(theme.success),
                )
                .child(state_label(tr!("maps.badge.downloaded")))
                .child(
                    Button::new(ids::map_remove(&map.name))
                        .ghost()
                        .small()
                        .icon(IconName::Trash)
                        .named(tr!("maps.button.remove"))
                        .on_click(move |_, window, cx| {
                            let _ =
                                page.update(cx, |page, cx| page.remove(&remove_name, window, cx));
                        }),
                )
                .into_any_element()
        }
        // TF2 had this map already, so the row offers nothing; the tooltip says why.
        MapState::InGame => {
            let text = tr!("maps.badge.in_game");
            div()
                .id(ids::map_state(&map.name))
                .aria_label(text.clone())
                .test_support()
                .text_sm()
                .text_color(muted)
                .child(text)
                .tooltip(tip(ids::MAPS_STATE_TIP, tr!("maps.badge.in_game_tip")))
                .into_any_element()
        }
        MapState::Available | _ => {
            let this_one = running.filter(|r| r.name == map.name);
            let label = match this_one {
                Some(Running {
                    done,
                    total: Some(total),
                    ..
                }) if *total > 0 => {
                    i18n::format::percent((done * 100 / total).min(100)).to_string()
                }
                Some(_) => tr!("common.size.downloading").to_string(),
                None => tr!("maps.button.download").to_string(),
            };
            let download_name = name.clone();
            Button::new(ids::map_download(&map.name))
                .outline()
                .small()
                .icon(IconName::Download)
                .label(label)
                .loading(this_one.is_some())
                .disabled(!has_tf2 || running.is_some())
                .on_click(move |_, window, cx| {
                    let _ = page.update(cx, |page, cx| page.download(&download_name, window, cx));
                })
                .into_any_element()
        }
    };
    h_flex()
        .id(ids::map_row(&map.name))
        .aria_label(map.name.clone())
        .test_support()
        // A list item shrinks to its content unless told otherwise, which skews the columns.
        .w_full()
        .h(px(ROW_HEIGHT))
        .px_3()
        .gap_3()
        .items_center()
        .border_b_1()
        .border_color(theme.border)
        .text_sm()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .child(map.name.clone()),
        )
        .when(!shown_in.compact.get(), |row| {
            row.child(cell(PLAYED_WIDTH, i18n::format::grouped(map.times_played)))
                .child(cell(
                    LAST_WIDTH,
                    last_played_label(map.last_played.as_deref()),
                ))
        })
        .child(cell(SIZE_WIDTH, format_bytes(map.size)))
        .child(
            h_flex()
                .w(px(ACTION_WIDTH))
                .flex_none()
                .justify_end()
                .child(action),
        )
        .into_any_element()
}

impl Render for MapsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_language(window, cx);
        let page = v_flex()
            .id(ids::page(Page::Maps))
            .test_support()
            .size_full()
            .p(CONTENT_PADDING)
            .gap_4()
            .child(self.source_strip(cx));
        self.compact.set(window.viewport_size().width < WIDE_WINDOW);
        // The page div tracks the showing source's scroll, so each source keeps its own place.
        let scroll = self.scrolls[self.source.slot()].clone();
        // Only one source renders, so the tab's ids never meet the list's. The All and GameBanana
        // cards scroll with the page, so the lines and the toolbar above them scroll away.
        if self.source == MapsSource::GameBanana {
            let page = page
                .relative()
                .track_scroll(&scroll)
                .overflow_y_scroll()
                .child(
                    div()
                        .id(ids::MAPS_GB_INFO)
                        .test_support()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr!("maps.gb.info")),
                )
                .child(v_flex().flex_1().children(self.gamebanana.clone()));
            return scroll_area(ids::page_scrollbar(Page::Maps), &scroll, page)
                .size_full()
                .into_any_element();
        }
        // The box can change without an event (a value set by code), so it is compared here.
        if self.search.read(cx).value().as_ref() != self.query {
            self.refilter(Scroll::Top, cx);
        }
        let missing = matches!(tf2_state(cx).read(cx), Tf2State::Missing { .. });
        // Computed first because `self.all.as_mut()` below holds a mutable borrow of the page
        // through `render_grid`; only All's serveme section reads it.
        let serveme_empty = self.empty_text();
        // Refresh sits beside the line that names it, and only when there is a list to fetch.
        let serveme_refresh = self.rows.is_empty()
            && self.loaded
            && !self.syncing
            && cx.has_global::<MapListSource>();
        // All draws its search above one grid of both sections, which grows with its rows.
        if self.source == MapsSource::All
            && let Some(all) = self.all.as_mut()
        {
            let muted = cx.theme().muted_foreground;
            let search =
                div().id(ids::STORE_SEARCH).test_support().w_full().child(
                    search_input(all.search_input(), ids::STORE_SEARCH_CLEAR, muted, cx).h_9(),
                );
            // The banner leads and the search row follows, as on every store tab.
            let on = all.favorites_only();
            let favorites = favorites_toggle(ids::store_all_favorites(Page::Maps), on)
                .on_click(cx.listener(move |page, _, _, cx| page.set_all_favorites_only(!on, cx)));
            let header = StoreHeader::new()
                .banner(all.sync_banner(cx))
                .search(search)
                .favorites(favorites);
            let grid = all.render_grid(!missing, serveme_empty, serveme_refresh, cx);
            let page = page
                .relative()
                .track_scroll(&scroll)
                .overflow_y_scroll()
                .child(header)
                .when(missing, |page| {
                    page.child(no_tf2_warning(ids::MAPS_NO_TF2, tr!("maps.no_tf2"), cx))
                })
                .children(self.error_line(cx))
                .child(
                    div()
                        .id(ids::STORE_GRID_AREA)
                        .on_hover(cx.listener(|page, over: &bool, _, cx| {
                            if let Some(all) = &page.all {
                                all.set_pointer_over(*over, cx);
                            }
                        }))
                        .child(grid),
                );
            return scroll_area(ids::page_scrollbar(Page::Maps), &scroll, page)
                .size_full()
                .into_any_element();
        }
        // serveme.tf's rows scroll with the page as the other sources' cards do, under the
        // page's one scrollbar.
        let rows = self.rows(!missing, cx);
        let page = page
            .relative()
            .track_scroll(&scroll)
            .overflow_y_scroll()
            .child(self.toolbar(cx))
            .when(missing, |page| {
                page.child(no_tf2_warning(ids::MAPS_NO_TF2, tr!("maps.no_tf2"), cx))
            })
            .children(self.error_line(cx))
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr!("maps.serveme_info")),
            )
            .child(rows);
        scroll_area(ids::page_scrollbar(Page::Maps), &scroll, page)
            .size_full()
            .into_any_element()
    }
}
