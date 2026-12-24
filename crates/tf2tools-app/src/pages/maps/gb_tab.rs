//! The Maps page's GameBanana source: the synced maps catalogue in the add-on card grid,
//! read in keyset pages from the local database as the player scrolls, and re-read while
//! the maps sync commits pages.

use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{ActiveTheme as _, IndexPath, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, ScrollHandle, SharedString, Styled as _, Subscription,
    Task, TestSupportExt as _, WeakEntity, Window, div, px,
};
use tf2tools_core::{
    AddonSection, Favorite, GbAddonEntry, GbId, GbMapCard, GbMapCursor, GbMapGamemode, GbMapQuery,
    GbMapShow, GbMapSort, StoreItemId, StoreKind,
};

use crate::addon_detail::open_addon_detail;
use crate::favorites::{Favorites, favorite_star, favorites_toggle};
use crate::gb_addon_installs::{GbAddonInstalls, GbAddonOffer};
use crate::i18n::{self, Phrase, tr};
use crate::ids;
use crate::local_messages::describe_store_status;
use crate::maps_sync::{MapsSync, MapsSyncEvent, maps_sync};
use crate::mature::MatureAddons;
use crate::pages::addon_store::card::{CardBadge, CardStat, OpenAddon, card_height, gb_addon_card};
use crate::pages::addon_store::gamebanana_tab::CategoryOption;
use crate::pages::common::{SkeletonTop, empty_state_with_action, skeleton_cards};
use crate::remote_images::{ImageKey, RemoteImages};
use crate::services::run_blocking;
use crate::store_grid::feed::{
    Feed, FeedItem, Gate, PAGE, REQUERY_INTERVAL, Throttle, anchored_scroll, first_visible, reload,
};
use crate::store_grid::{SEARCH_DEBOUNCE, same_search};
use crate::store_messages::read_failed;
use crate::widgets::card_grid::{CardGrid, SHELL_CHROME_WIDTH, columns_for_store};
use crate::widgets::label_option::LabelOption;
use crate::widgets::menu_rows::MenuRows;
use crate::widgets::search::search_input;
use crate::widgets::store_error::error_line;
use crate::widgets::store_header::StoreHeader;
use crate::widgets::sync_banner::maps_sync_banner;

/// The icon a map card shows without a thumbnail: the sidebar's Maps icon.
pub const PLACEHOLDER: IconName = IconName::Map;

/// The most columns the map grid lays out, as the Add-on Store's.
const MAX_COLUMNS: usize = 4;

/// v5 draws eight skeleton cards while a store loads.
const SKELETON_CARDS: usize = 8;

/// Fits "Most downloaded" whole beside the kit's caret and padding, on a 4 px step.
const SORT_WIDTH: f32 = 172.;

/// The sort Select's values, in menu order; `gb_sort_label` names each.
const SORTS: [(&str, GbMapSort); 2] = [
    ("Most downloaded", GbMapSort::MostDownloaded),
    ("Newest", GbMapSort::Newest),
];

/// Fits "All maps" whole beside the kit's caret and padding.
const SHOW_WIDTH: f32 = 144.;

/// The Show Select's values, in menu order; `gb_show_label` names each.
const SHOWS: [(&str, GbMapShow); 2] = [
    ("All maps", GbMapShow::All),
    ("Installed", GbMapShow::Installed),
];

// The sort Select's label for `sort`, in the player's language.
fn gb_sort_label(sort: GbMapSort) -> SharedString {
    match sort {
        GbMapSort::MostDownloaded => tr!("maps.gb.sort.most_downloaded"),
        GbMapSort::Newest | _ => tr!("maps.gb.sort.newest"),
    }
}

// The Show Select's label for `show`, in the player's language.
fn gb_show_label(show: GbMapShow) -> SharedString {
    match show {
        GbMapShow::All => tr!("maps.gb.show.all"),
        GbMapShow::Installed | _ => tr!("maps.gb.show.installed"),
    }
}

/// What a library entry shows on its card, so only a change to it relists the Installed view.
type EntryState = (GbId, bool, bool, bool);

fn entry_states(entries: &[GbAddonEntry]) -> Vec<EntryState> {
    entries
        .iter()
        .map(|e| (e.gb_id(), e.is_installed(), e.has_update(), e.is_gone()))
        .collect()
}

impl FeedItem for GbMapCard {
    type Id = GbId;
    type Cursor = GbMapCursor;

    fn feed_id(&self) -> GbId {
        self.card.id
    }

    fn feed_cursor(&self) -> GbMapCursor {
        self.cursor.clone()
    }
}

// The sort Select's rows, titled in the current language.
fn sort_rows() -> Vec<LabelOption> {
    LabelOption::keyed(
        ids::MAPS_GB_SORT,
        SORTS
            .iter()
            .map(|(value, sort)| (*value, gb_sort_label(*sort))),
    )
}

// The Show Select's rows, titled in the current language.
fn show_rows() -> Vec<LabelOption> {
    LabelOption::keyed(
        ids::MAPS_GB_SHOW,
        SHOWS
            .iter()
            .map(|(value, show)| (*value, gb_show_label(*show))),
    )
}

// The gamemode Select's rows: "All gamemodes" in the current language, then `gamemodes`.
fn gamemode_rows(gamemodes: &[GbMapGamemode]) -> Vec<CategoryOption> {
    std::iter::once(CategoryOption::new(
        ids::MAPS_GB_GAMEMODE,
        None,
        tr!("maps.gb.all_gamemodes"),
    ))
    .chain(
        gamemodes
            .iter()
            .map(|g| CategoryOption::new(ids::MAPS_GB_GAMEMODE, Some(g.id), g.name.clone())),
    )
    .collect()
}

/// The synced GameBanana maps grid. Pages are read off the UI thread; the grid asks for the
/// next one near its end.
pub struct GbMapsTab {
    feed: Feed<GbMapCard>,
    grid: CardGrid,
    sort: GbMapSort,
    gamemode: Option<u32>,
    show: GbMapShow,
    search: String,
    /// Only starred maps are listed; not kept between runs.
    favorites_only: bool,
    /// The catalogue's first-level gamemodes, A to Z; empty until read.
    gamemodes: Vec<GbMapGamemode>,
    search_input: Entity<InputState>,
    sort_select: Entity<SelectState<MenuRows<LabelOption>>>,
    gamemode_select: Entity<SelectState<MenuRows<CategoryOption>>>,
    show_select: Entity<SelectState<MenuRows<LabelOption>>>,
    installs: WeakEntity<GbAddonInstalls>,
    /// The library entries' states the current list was read with.
    entry_states: Vec<EntryState>,
    debounce: Option<Task<()>>,
    /// The mature setting the current query uses; no page is read until it is known.
    mature: bool,
    mature_known: bool,
    /// Mature cards the player unblurred; cleared when the setting flips.
    revealed: HashSet<GbId>,
    /// The first page of the current query landed.
    loaded: bool,
    /// The current query's count, read with its first page; None until then.
    shown: Option<u64>,
    error: Option<Phrase>,
    /// Limits sync re-reads to one per `REQUERY_INTERVAL`, with one trailing run.
    throttle: Throttle,
    trailing: Option<Task<()>>,
    /// The maps sync's last seen `fetched`, so only a new count asks for a re-read.
    sync_fetched: u32,
    /// A re-read is owed for when the hidden tab shows again.
    stale: bool,
    requeries: usize,
    /// This tab's own `RemoteImages` viewer.
    viewer: String,
    visible: Range<usize>,
    hidden: bool,
    /// The pointer is over the cards, wherever they are drawn.
    pointer_over: bool,
    /// The language the search box and Selects were titled in.
    language: &'static str,
    _subscriptions: Vec<Subscription>,
}

impl GbMapsTab {
    /// Needs the `Services` global. Reads the gamemodes now and page one once the mature
    /// setting is known.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let viewer = format!("gb-maps-tab:{}", cx.entity_id());
        let mature = MatureAddons::global(cx);
        let (mature_known, show_mature) = {
            let m = mature.read(cx);
            (m.known(), m.show())
        };
        // Thumbnails redraw the grid as they land, and the wants go back when the tab goes.
        let mut subscriptions = vec![cx.observe(&mature, Self::mature_changed)];
        // The installs' entries badge the cards, so a finished operation repaints them; the
        // shared once-a-session update check starts here too.
        let installs = GbAddonInstalls::global(cx);
        subscriptions.push(cx.observe(&installs, Self::installs_changed));
        let entry_states = entry_states(installs.read(cx).entries());
        installs.update(cx, |installs, cx| {
            installs.reload(cx);
            installs.check_updates(cx);
        });
        // A star set here, in All or in the detail dialog repaints this tab's cards.
        if let Some(favorites) = Favorites::global(cx) {
            subscriptions.push(cx.observe(&favorites, |_, _, cx| cx.notify()));
        }
        if let Some(images) = RemoteImages::global(cx) {
            subscriptions.push(cx.observe(&images, |_, _, cx| cx.notify()));
            let released = viewer.clone();
            subscriptions.push(cx.on_release(move |_, cx| {
                images.update(cx, |images, cx| images.want(&released, Vec::new(), cx));
            }));
        }
        let mut grid = CardGrid::store(ids::MAPS_GB_GRID, MAX_COLUMNS);
        let this = cx.entity().downgrade();
        grid.on_visible(move |range, cx| {
            let _ = this.update(cx, |tab, cx| tab.visible_changed(range, cx));
        });
        let this = cx.entity().downgrade();
        grid.on_near_end(move |cx| {
            let _ = this.update(cx, |tab, cx| tab.next_page(cx));
        });
        let search_input = cx.new(|cx| {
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
        let rows = gamemode_rows(&[]);
        let gamemode_select = cx.new(|cx| {
            SelectState::new(MenuRows::from(rows), Some(IndexPath::default()), window, cx)
        });
        let show_select = cx.new(|cx| {
            SelectState::new(
                MenuRows::from(show_rows()),
                Some(IndexPath::default()),
                window,
                cx,
            )
        });
        subscriptions.extend([
            cx.subscribe(&search_input, |tab, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    tab.search_typed(text, cx);
                }
            }),
            cx.subscribe(
                &sort_select,
                |tab, _, event: &SelectEvent<MenuRows<LabelOption>>, cx| {
                    if let SelectEvent::Confirm(Some(value)) = event
                        && let Some((_, sort)) = SORTS.iter().find(|(v, _)| v == value)
                        && *sort != tab.sort
                    {
                        tab.sort = *sort;
                        tab.restart(cx);
                    }
                },
            ),
            cx.subscribe(
                &show_select,
                |tab, _, event: &SelectEvent<MenuRows<LabelOption>>, cx| {
                    if let SelectEvent::Confirm(Some(value)) = event
                        && let Some((_, show)) = SHOWS.iter().find(|(v, _)| v == value)
                        && *show != tab.show
                    {
                        tab.show = *show;
                        tab.restart(cx);
                    }
                },
            ),
            cx.subscribe(
                &gamemode_select,
                |tab, _, event: &SelectEvent<MenuRows<CategoryOption>>, cx| {
                    if let SelectEvent::Confirm(Some(id)) = event
                        && *id != tab.gamemode
                    {
                        tab.gamemode = *id;
                        tab.restart(cx);
                    }
                },
            ),
        ]);
        // Each committed page asks for a throttled re-read; the end of a run re-reads at once
        // and refills the gamemodes, which a first launch has none of until the sync stores them.
        if let Some(sync) = maps_sync(cx) {
            subscriptions.push(cx.observe(&sync, |tab, sync, cx| tab.sync_changed(&sync, cx)));
            subscriptions.push(cx.subscribe_in(
                &sync,
                window,
                |tab, _, event: &MapsSyncEvent, window, cx| {
                    if matches!(event, MapsSyncEvent::Finished) {
                        tab.requery(cx);
                        tab.load_gamemodes(window, cx);
                    }
                },
            ));
        }
        let mut tab = Self {
            feed: Feed::new(),
            grid,
            sort: GbMapSort::MostDownloaded,
            gamemode: None,
            show: GbMapShow::All,
            search: String::new(),
            favorites_only: false,
            gamemodes: Vec::new(),
            search_input,
            sort_select,
            gamemode_select,
            show_select,
            installs: installs.downgrade(),
            entry_states,
            debounce: None,
            mature: show_mature,
            mature_known,
            revealed: HashSet::new(),
            loaded: false,
            shown: None,
            error: None,
            throttle: Throttle::new(REQUERY_INTERVAL),
            trailing: None,
            sync_fetched: 0,
            stale: false,
            requeries: 0,
            viewer,
            visible: 0..0,
            hidden: false,
            pointer_over: false,
            language: i18n::current(),
            _subscriptions: subscriptions,
        };
        tab.load_gamemodes(window, cx);
        if mature_known {
            tab.next_page(cx);
        }
        tab
    }

    /// Virtualizes the cards against `page`, the scroll handle of the page div this tab sits in.
    pub fn set_page(&mut self, page: ScrollHandle) {
        self.grid.set_page(page);
    }

    /// The tab's own card grid, for its place in the page.
    pub fn grid(&self) -> &CardGrid {
        &self.grid
    }

    /// The cards read so far for the current query.
    pub fn cards(&self) -> &[GbMapCard] {
        self.feed.items()
    }

    /// The current query's count once its first page landed; None after a new query until counted.
    pub fn shown(&self) -> Option<u64> {
        self.shown
    }

    /// The current query's feed generation; a new query bumps it.
    pub fn generation(&self) -> u64 {
        self.feed.generation()
    }

    /// True once an empty page has ended the current query.
    pub fn is_end(&self) -> bool {
        self.feed.is_end()
    }

    /// Reads the next page unless one is in flight or the query ended; for a grid drawn elsewhere.
    pub fn load_more(&mut self, cx: &mut Context<Self>) {
        if !self.is_end() {
            self.next_page(cx);
        }
    }

    /// The card indices drawn elsewhere; asks for their thumbnails.
    pub fn set_visible(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.visible_changed(range, cx);
    }

    /// Card `ix` as the tab's own grid draws it: a map card with its library badge, opening
    /// the detail dialog, blurred until revealed when mature. An index past the cards is empty.
    pub fn card_cell(
        tab: &Entity<GbMapsTab>,
        ix: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let (card, blurred, installs, stat) = {
            let tab = tab.read(cx);
            let Some(card) = tab.feed.items().get(ix) else {
                return div().into_any_element();
            };
            // The card's number is the one the grid is sorted by.
            let stat = match tab.sort {
                GbMapSort::MostDownloaded => CardStat::DownloadRank { within: None },
                GbMapSort::Newest | _ => CardStat::Likes,
            };
            let blurred = tab.blurred(card);
            (card.card.clone(), blurred, tab.installs.clone(), stat)
        };
        let image = card.thumbnail_url.as_deref().and_then(|url| {
            let key = if blurred {
                ImageKey::card_blurred(url)
            } else {
                ImageKey::card(url)
            };
            RemoteImages::global(cx).map(|images| images.read(cx).image(&key))
        });
        let id = card.id;
        let badge = installs
            .upgrade()
            .and_then(|i| map_badge(i.read(cx).entry(id)));
        let opened = card.clone();
        let open: OpenAddon = Rc::new(move |window, cx: &mut App| {
            open_addon_detail(AddonSection::MAPS, &opened, None, window, cx);
        });
        let weak = tab.downgrade();
        let reveal = blurred.then(|| -> OpenAddon {
            Rc::new(move |_, cx: &mut App| {
                let _ = weak.update(cx, |tab, cx| tab.reveal(id, cx));
            })
        });
        // The same favorite the detail dialog's star writes, so both toggle one row.
        let star = favorite_star(
            ids::store_favorite(StoreKind::Addons, &StoreItemId::GameBanana(id)),
            Favorite::gb_addon(
                AddonSection::MAPS,
                id,
                &card.name,
                &card.author,
                card.thumbnail_url.clone(),
                &card.profile_url,
                card.mature,
            ),
            cx,
        );
        gb_addon_card(
            AddonSection::MAPS.key(),
            &card,
            image,
            PLACEHOLDER,
            stat,
            badge,
            open,
            reveal,
            Some(star),
            None,
            window,
            cx,
        )
    }

    /// Notes the pointer entering or leaving the cards. While it is over them a sync's
    /// re-reads are owed instead of run, so no card moves under it; leaving runs the owed one.
    pub fn set_pointer_over(&mut self, over: bool, cx: &mut Context<Self>) {
        if over == std::mem::replace(&mut self.pointer_over, over) {
            return;
        }
        if over {
            self.stale |= self.trailing.take().is_some();
        } else if !self.hidden && std::mem::take(&mut self.stale) {
            self.requery(cx);
        }
    }

    // Whether a re-read must wait: the tab is away, or the player looks at its cards. An
    // empty tab has nothing to move, so it fills as rows arrive.
    fn holds_requeries(&self) -> bool {
        self.hidden || (self.pointer_over && !self.feed.items().is_empty())
    }

    /// The order the catalogue is listed in.
    pub fn sort(&self) -> GbMapSort {
        self.sort
    }

    /// The catalogue's first-level gamemodes, A to Z; empty before the first sync.
    pub fn gamemodes(&self) -> &[GbMapGamemode] {
        &self.gamemodes
    }

    /// The chosen gamemode; `None` lists every map.
    pub fn gamemode(&self) -> Option<u32> {
        self.gamemode
    }

    /// Whether the tab lists every synced map or only the library's.
    pub fn show(&self) -> GbMapShow {
        self.show
    }

    /// Whether the tab lists only starred maps.
    pub fn favorites_only(&self) -> bool {
        self.favorites_only
    }

    /// Lists only starred maps, or every map again; a change starts the query over.
    pub fn set_favorites_only(&mut self, on: bool, cx: &mut Context<Self>) {
        if on != std::mem::replace(&mut self.favorites_only, on) {
            self.restart(cx);
        }
    }

    /// The store search box.
    pub fn search_input(&self) -> &Entity<InputState> {
        &self.search_input
    }

    /// The search the tab queries, once typing has paused.
    pub fn search(&self) -> &str {
        &self.search
    }

    /// Searches for `text` once typing pauses for `SEARCH_DEBOUNCE`; a newer keystroke replaces
    /// the pending one, and text that is the same query as the current search changes nothing.
    pub fn search_typed(&mut self, text: String, cx: &mut Context<Self>) {
        let timer = cx.background_executor().timer(SEARCH_DEBOUNCE);
        self.debounce = Some(cx.spawn(async move |tab, cx| {
            timer.await;
            let _ = tab.update(cx, |tab, cx| {
                if same_search(&tab.search, &text) {
                    return;
                }
                tab.search = text;
                tab.restart(cx);
            });
        }));
    }

    /// How many reloads from the top have landed, for tests.
    pub fn requeries(&self) -> usize {
        self.requeries
    }

    /// Whether the first page of the current query landed, empty or not.
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// The last failed read in player words, until a page lands.
    pub fn error(&self) -> Option<SharedString> {
        self.error.as_ref().map(Phrase::text)
    }

    /// Whether the player unblurred mature card `id`.
    pub fn is_revealed(&self, id: GbId) -> bool {
        self.revealed.contains(&id)
    }

    /// Unblurs mature card `id` and asks for its sharp thumbnail.
    pub fn reveal(&mut self, id: GbId, cx: &mut Context<Self>) {
        if self.revealed.insert(id) {
            self.want_thumbnails(cx);
            cx.notify();
        }
    }

    /// Whether the tab is hidden, holding no image wants.
    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    /// Hides or shows the tab. Hidden, it drops its image wants and holds sync re-reads;
    /// shown again, it rearms the grid's hooks, lists the library again and re-reads once if
    /// the sync committed meanwhile.
    pub fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if hidden == std::mem::replace(&mut self.hidden, hidden) {
            return;
        }
        if hidden {
            self.stale |= self.trailing.take().is_some();
            if let Some(images) = RemoteImages::global(cx) {
                images.update(cx, |images, cx| images.want(&self.viewer, Vec::new(), cx));
            }
            return;
        }
        self.grid.rearm();
        // Lists the library again off the UI thread, as startup does, so a map folder deleted
        // outside the app reads not installed; `installs_changed` relists if a state flipped.
        if let Some(installs) = self.installs.upgrade() {
            installs.update(cx, |installs, cx| installs.reload(cx));
        }
        if std::mem::take(&mut self.stale) {
            self.requery(cx);
        }
        cx.notify();
    }

    /// Clears the failure and reads the failed page again.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.next_page(cx);
        cx.notify();
    }

    // Repaints the badges; the Installed view relists only when an entry's state changes, not
    // on every progress tick.
    fn installs_changed(&mut self, installs: Entity<GbAddonInstalls>, cx: &mut Context<Self>) {
        cx.notify();
        let states = entry_states(installs.read(cx).entries());
        if states == self.entry_states {
            return;
        }
        self.entry_states = states;
        if self.show == GbMapShow::Installed {
            self.relist(cx);
        }
    }

    // The first known value reads page one; a later flip relists with or without mature maps.
    fn mature_changed(&mut self, mature: Entity<MatureAddons>, cx: &mut Context<Self>) {
        let (known, show) = {
            let m = mature.read(cx);
            (m.known(), m.show())
        };
        if !known || (self.mature_known && show == self.mature) {
            return;
        }
        if self.mature_known {
            self.revealed.clear();
        }
        self.mature_known = true;
        self.mature = show;
        self.restart(cx);
    }

    // A new query from the first page, the grid rearmed since new cards may land on the range
    // and count its hooks last fired for.
    fn restart(&mut self, cx: &mut Context<Self>) {
        self.feed.reset();
        self.loaded = false;
        self.shown = None;
        self.error = None;
        self.grid.rearm();
        self.grid.reset_scroll();
        self.visible = 0..0;
        self.next_page(cx);
        cx.notify();
    }

    fn query(&self) -> GbMapQuery {
        GbMapQuery::new(self.sort, PAGE)
            .with_gamemode(self.gamemode)
            .with_search(self.search.clone())
            .with_mature(self.mature)
            .with_show(self.show)
            .with_favorites_only(self.favorites_only)
    }

    // Reads the page after the last card on a pool thread; a page of an older query is dropped.
    fn next_page(&mut self, cx: &mut Context<Self>) {
        if !self.mature_known {
            return;
        }
        let Some((after, generation)) = self.feed.next_page() else {
            return;
        };
        // The first page of a query is counted in the same read, for a header drawn elsewhere.
        let first = after.is_none();
        let query = match after {
            Some(cursor) => self.query().with_after(cursor),
            None => self.query(),
        };
        let reading = run_blocking(cx, move |s| {
            let page = s
                .store
                .gb_map_cards(&query)
                .map_err(|e| describe_store_status(&e).into_op(tr!("messages.action.load_maps")))?;
            let count = first.then(|| s.store.gb_map_count(&query));
            Ok((page, count))
        });
        cx.spawn(async move |tab, cx| {
            let page = reading.await;
            let _ = tab.update(cx, |tab, cx| {
                match page {
                    Ok((page, count)) => {
                        tab.counted(generation, count);
                        if tab.feed.page_loaded(generation, page) {
                            tab.loaded = true;
                            tab.error = None;
                            tab.want_thumbnails(cx);
                            tab.after_landing(cx);
                        }
                    }
                    Err(err) if generation == tab.feed.generation() => {
                        tab.feed.page_failed(generation);
                        tab.loaded = true;
                        tab.error = Some(read_failed(&err));
                        if tab.feed.take_reload_wanted() {
                            tab.start_reload(cx);
                        }
                    }
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    // Keeps a count read for the current query; an older query's is dropped, and a failed
    // one leaves the count unknown.
    fn counted<E: std::fmt::Display>(&mut self, generation: u64, count: Option<Result<u64, E>>) {
        if generation != self.feed.generation() {
            return;
        }
        match count {
            Some(Ok(n)) => self.shown = Some(n),
            Some(Err(err)) => tracing::warn!(%err, "could not count the GameBanana maps"),
            None => {}
        }
    }

    // Runs what waited on a landed page or reload: a held-back re-read, then a near-end the
    // in-flight request swallowed.
    fn after_landing(&mut self, cx: &mut Context<Self>) {
        if self.feed.take_reload_wanted() {
            self.start_reload(cx);
        }
        if self.feed.take_more_wanted() {
            self.next_page(cx);
        }
    }

    // A tick of the maps sync: repaints the banner, and a new nonzero `fetched` asks the
    // throttle for a re-read.
    fn sync_changed(&mut self, sync: &Entity<MapsSync>, cx: &mut Context<Self>) {
        cx.notify();
        let fetched = sync.read(cx).progress().map_or(0, |t| t.fetched);
        if fetched == std::mem::replace(&mut self.sync_fetched, fetched) || fetched == 0 {
            return;
        }
        if self.holds_requeries() {
            self.stale = true;
            return;
        }
        match self.throttle.request(cx.background_executor().now()) {
            Gate::Now => self.requery(cx),
            Gate::After(delay) => {
                let timer = cx.background_executor().timer(delay);
                self.trailing = Some(cx.spawn(async move |tab, cx| {
                    timer.await;
                    let _ = tab.update(cx, |tab, cx| tab.requery(cx));
                }));
            }
            Gate::Pending => {}
        }
    }

    // A sync's re-read now; a hidden or pointed-at tab only notes that one is owed.
    fn requery(&mut self, cx: &mut Context<Self>) {
        if self.holds_requeries() {
            self.stale = true;
            return;
        }
        self.reread(cx);
    }

    // A re-read for the player's own change, run under the pointer; a hidden tab owes it.
    fn relist(&mut self, cx: &mut Context<Self>) {
        if self.hidden {
            self.stale = true;
            return;
        }
        self.reread(cx);
    }

    // Marks the throttle run, which also covers a trailing run this replaces, and reloads.
    fn reread(&mut self, cx: &mut Context<Self>) {
        self.trailing = None;
        self.throttle.ran(cx.background_executor().now());
        self.start_reload(cx);
    }

    // Re-reads the loaded prefix from the top off the UI thread, paging on until the first
    // visible card is back in it, then swaps it in with that card kept in place on screen.
    fn start_reload(&mut self, cx: &mut Context<Self>) {
        if !self.mature_known {
            return;
        }
        let Some(generation) = self.feed.begin_reload() else {
            return;
        };
        let anchor = self
            .first_visible_index()
            .and_then(|ix| self.feed.items().get(ix))
            .map(FeedItem::feed_id);
        let query = self.query();
        let loaded = self.feed.items().len();
        let reading = run_blocking(cx, move |s| {
            let count = s.store.gb_map_count(&query);
            let reloaded = reload(loaded, anchor.as_ref(), |after, limit| {
                let mut page = query.clone();
                page.limit = limit;
                let page = match after {
                    Some(cursor) => page.with_after(cursor),
                    None => page,
                };
                s.store.gb_map_cards(&page).map_err(|e| {
                    describe_store_status(&e).into_op(tr!("messages.action.load_maps"))
                })
            })?;
            Ok((reloaded, count))
        });
        cx.spawn(async move |tab, cx| {
            let reloaded = reading.await;
            let _ = tab.update(cx, |tab, cx| {
                tab.requeries += 1;
                match reloaded {
                    Ok(((items, end), count)) => {
                        tab.counted(generation, Some(count));
                        tab.apply_reload(generation, items, end, cx);
                    }
                    Err(_) => tab.feed.reload_failed(generation),
                }
                if generation == tab.feed.generation() {
                    tab.after_landing(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_reload(
        &mut self,
        generation: u64,
        items: Vec<GbMapCard>,
        end: bool,
        cx: &mut Context<Self>,
    ) {
        if generation != self.feed.generation() {
            return;
        }
        let past_top = self.grid.scrolled_past_top();
        let old: Vec<GbId> = self.feed.items().iter().map(FeedItem::feed_id).collect();
        let new: Vec<GbId> = items.iter().map(FeedItem::feed_id).collect();
        // Before the first paint there is no row height to anchor by, and nothing scrolled.
        let scroll_y = self.grid.row_height().map(|row_height| {
            anchored_scroll(
                f32::from(past_top),
                f32::from(row_height),
                self.grid.columns(),
                &old,
                &new,
            )
        });
        self.feed.reloaded(generation, items, end);
        self.loaded = true;
        if let Some(scroll_y) = scroll_y {
            self.grid.keep_anchor(px(scroll_y));
        }
        self.want_thumbnails(cx);
    }

    // The index of the first card of the first visible row, once the grid has laid out.
    fn first_visible_index(&self) -> Option<usize> {
        let scroll_y = f32::from(self.grid.scrolled_past_top());
        self.grid.row_height().and_then(|row_height| {
            first_visible(scroll_y, f32::from(row_height), self.grid.columns())
        })
    }

    // The tab is kept while other pages show, so a language switched meanwhile retitles the
    // search box and the Selects here; each Select keeps its chosen value.
    fn follow_language(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.language == i18n::current() {
            return;
        }
        self.language = i18n::current();
        self.search_input.update(cx, |input, cx| {
            input.set_placeholder(tr!("maps.search"), window, cx)
        });
        self.sort_select.update(cx, |select, cx| {
            select.set_items(MenuRows::from(sort_rows()), window, cx)
        });
        self.show_select.update(cx, |select, cx| {
            select.set_items(MenuRows::from(show_rows()), window, cx)
        });
        let rows = gamemode_rows(&self.gamemodes);
        self.gamemode_select.update(cx, |select, cx| {
            select.set_items(MenuRows::from(rows), window, cx)
        });
    }

    // Fills the gamemode Select from the stored tree; a failure leaves it at "All gamemodes".
    fn load_gamemodes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reading = run_blocking(cx, |s| {
            s.store.gb_map_gamemodes().map_err(|e| {
                describe_store_status(&e).into_op(tr!("messages.action.load_gamemodes"))
            })
        });
        cx.spawn_in(window, async move |tab, cx| {
            let gamemodes = match reading.await {
                Ok(gamemodes) => gamemodes,
                Err(err) => {
                    tracing::warn!(%err, "could not read the map gamemodes");
                    return;
                }
            };
            let _ = tab.update_in(cx, |tab, window, cx| {
                let rows = gamemode_rows(&gamemodes);
                // A chosen gamemode the new tree no longer has falls back to every map.
                let gone = tab
                    .gamemode
                    .is_some_and(|id| !gamemodes.iter().any(|g| g.id == id));
                tab.gamemode_select.update(cx, |select, cx| {
                    select.set_items(MenuRows::from(rows), window, cx);
                    if gone {
                        select.set_selected_index(Some(IndexPath::default()), window, cx);
                    }
                });
                tab.gamemodes = gamemodes;
                if gone {
                    tab.gamemode = None;
                    tab.restart(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn visible_changed(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.visible = range;
        self.want_thumbnails(cx);
    }

    // A mature card stays blurred until the player reveals it.
    fn blurred(&self, card: &GbMapCard) -> bool {
        card.card.mature && !self.revealed.contains(&card.card.id)
    }

    // The drawn cards' thumbnails, asked for again on every page since a page can fill the
    // drawn range without changing it.
    fn want_thumbnails(&mut self, cx: &mut Context<Self>) {
        if self.hidden {
            return;
        }
        let Some(images) = RemoteImages::global(cx) else {
            return;
        };
        let cards = self.feed.items();
        let end = self.visible.end.min(cards.len());
        let start = self.visible.start.min(end);
        let keys: Vec<ImageKey> = cards[start..end]
            .iter()
            .filter_map(|card| {
                let url = card.card.thumbnail_url.as_deref()?;
                Some(if self.blurred(card) {
                    ImageKey::card_blurred(url)
                } else {
                    ImageKey::card(url)
                })
            })
            .collect();
        images.update(cx, |images, cx| images.want(&self.viewer, keys, cx));
    }

    // The shared store header: the banner, the search box with Favorites after it, then the
    // gamemode and Show Selects below with Sort ending their row.
    fn toolbar(&self, cx: &mut Context<Self>) -> StoreHeader {
        let muted = cx.theme().muted_foreground;
        let select = |id: &'static str, width: f32, state: AnyElement| {
            div().id(id).test_support().w(px(width)).child(state)
        };
        let search =
            div().id(ids::MAPS_GB_SEARCH).test_support().w_full().child(
                search_input(&self.search_input, ids::MAPS_GB_SEARCH_CLEAR, muted, cx).h_9(),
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
            .child(select(
                ids::MAPS_GB_SORT,
                SORT_WIDTH,
                Select::new(&self.sort_select).h_9().into_any_element(),
            ));
        let favorites = favorites_toggle(ids::MAPS_GB_FAVORITES.into(), self.favorites_only)
            .on_click(cx.listener(|tab, _, _, cx| tab.set_favorites_only(!tab.favorites_only, cx)));
        StoreHeader::new()
            .banner(maps_sync_banner(!self.feed.items().is_empty(), cx))
            .search(search)
            .favorites(favorites)
            .filter(select(
                ids::MAPS_GB_GAMEMODE,
                192.,
                Select::new(&self.gamemode_select).h_9().into_any_element(),
            ))
            .filter(select(
                ids::MAPS_GB_SHOW,
                SHOW_WIDTH,
                Select::new(&self.show_select).h_9().into_any_element(),
            ))
            .sort(sort)
    }

    // Cards fill the grid; before the first card, a pending first page shows skeletons. With
    // none, a running sync leaves the banner alone, a failed one its message with Retry, and
    // an ended query says "No maps found".
    fn body(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        // The cards scroll with the page, so the grid is as tall as its rows.
        if !self.feed.items().is_empty() {
            return Some(
                div()
                    .flex_none()
                    .child(self.cards_grid(cx))
                    .into_any_element(),
            );
        }
        if !self.loaded {
            let columns = columns_for_store(
                window.viewport_size().width - SHELL_CHROME_WIDTH,
                MAX_COLUMNS,
            );
            return Some(skeleton_cards(
                ids::MAPS_GB_LOADING,
                tr!("maps.gb.loading"),
                SKELETON_CARDS,
                columns,
                SkeletonTop::Image,
                cx,
            ));
        }
        if self.error.is_some() || !self.feed.is_end() {
            return None;
        }
        // With the filter on and no map starred, the star is what the player is missing,
        // whatever the library or the sync hold.
        let is_map = |f: &Favorite| f.section() == Some(AddonSection::MAPS);
        if self.favorites_only
            && Favorites::global(cx)
                .is_some_and(|f| f.read(cx).none_matching(StoreKind::Addons, is_map))
        {
            return Some(empty_state_with_action(
                ids::MAPS_GB_EMPTY,
                IconName::Star,
                tr!("store_grid.favorites.empty"),
                Some(ids::STORE_EMPTY_HINT),
                tr!("store_grid.favorites.empty_hint"),
                None,
                cx,
            ));
        }
        let unfiltered =
            self.search.trim().is_empty() && self.gamemode.is_none() && !self.favorites_only;
        // The library lists without the catalogue, so the sync neither explains nor fills it.
        if self.show == GbMapShow::Installed && unfiltered {
            return Some(empty_state_with_action(
                ids::MAPS_GB_EMPTY,
                IconName::Store,
                tr!("maps.gb.installed_empty"),
                Some(ids::STORE_EMPTY_HINT),
                tr!("maps.gb.installed_hint"),
                None,
                cx,
            ));
        }
        let all = self.show == GbMapShow::All;
        if let Some(sync) = maps_sync(cx).filter(|_| all) {
            let sync = sync.read(cx);
            if sync.is_running() {
                return None;
            }
            // The sync's failure explains an empty catalogue, not a filter that matches nothing.
            if let Some(message) = sync.error().filter(|_| unfiltered) {
                let on_retry = move |_: &mut Window, cx: &mut App| start_maps_sync(cx);
                return Some(
                    error_line(
                        ids::MAPS_GB_ERROR,
                        ids::MAPS_GB_RETRY,
                        message,
                        on_retry,
                        cx,
                    )
                    .into_any_element(),
                );
            }
        }
        // The hint names what narrowed the grid; with nothing narrowing it, the list was never
        // loaded, and the title says so as the stores do.
        let (title, hint) = if self.favorites_only {
            (tr!("maps.gb.empty"), tr!("store_grid.hint.filters"))
        } else if !self.search.trim().is_empty() {
            (tr!("maps.gb.empty"), tr!("maps.gb.hint.search"))
        } else if self.gamemode.is_some() {
            (tr!("maps.gb.empty"), tr!("maps.gb.hint.gamemode"))
        } else {
            (
                tr!("widgets.store_error.not_loaded"),
                tr!("maps.gb.hint.sync"),
            )
        };
        // An empty catalogue with an idle sync (auto-sync off) offers the sync itself.
        let sync = (all && unfiltered && maps_sync(cx).is_some()).then(|| {
            Button::new(ids::MAPS_GB_SYNC)
                .outline()
                .label(tr!("maps.gb.button.sync"))
                .on_click(|_, _, cx| start_maps_sync(cx))
                .into_any_element()
        });
        Some(empty_state_with_action(
            ids::MAPS_GB_EMPTY,
            IconName::Store,
            title,
            Some(ids::STORE_EMPTY_HINT),
            hint,
            sync,
            cx,
        ))
    }

    // Each card reads its row from the entity while the list lays out, so a frame clones only
    // the drawn cards.
    fn cards_grid(&self, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        self.grid.render_sized(
            self.feed.items().len(),
            |w| card_height(w, false),
            move |ix, window, cx| match this.upgrade() {
                Some(tab) => Self::card_cell(&tab, ix, window, cx),
                None => div().into_any_element(),
            },
        )
    }
}

// A map card's badge from its library entry, in `GbAddonOffer::of_map`'s order; an item gone
// from GameBanana says so first.
fn map_badge(entry: Option<&GbAddonEntry>) -> Option<CardBadge> {
    let quiet = |text| CardBadge {
        text,
        accent: false,
    };
    if entry?.is_gone() {
        return Some(quiet(tr!("maps.badge.gone")));
    }
    match GbAddonOffer::of_map(entry) {
        GbAddonOffer::Install => None,
        GbAddonOffer::InstallAgain => Some(quiet(tr!("maps.badge.not_installed"))),
        GbAddonOffer::Update => Some(CardBadge {
            text: tr!("maps.badge.update"),
            accent: true,
        }),
        GbAddonOffer::Installed => Some(quiet(tr!("maps.badge.installed"))),
    }
}

// Starts a maps sync that is not forced; a no-op without the app's maps sync or while one runs.
pub(super) fn start_maps_sync(cx: &mut App) {
    if let Some(sync) = maps_sync(cx) {
        sync.update(cx, |sync, cx| sync.start(false, cx));
    }
}

impl Render for GbMapsTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_language(window, cx);
        let toolbar = self.toolbar(cx);
        // A failed read's message sits above the grid, or alone before the first card.
        let error = self.error.as_ref().map(Phrase::text).map(|message| {
            let this = cx.entity().downgrade();
            error_line(
                ids::MAPS_GB_ERROR,
                ids::MAPS_GB_RETRY,
                message,
                move |_, cx| {
                    let _ = this.update(cx, |tab, cx| tab.retry(cx));
                },
                cx,
            )
        });
        // The tab grows to fit its toolbar and the grid or the empty card; the Maps page
        // scrolls it, the cards included.
        v_flex()
            .w_full()
            .flex_1()
            .gap_6()
            .child(toolbar)
            .children(error)
            .children(self.body(window, cx))
    }
}
