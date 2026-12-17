//! The store grid shared by the HUD, Sound, Crosshair and Addon stores: a search box, a sort
//! select and a count over a virtualized card grid that pages in keyset pages as it scrolls.

pub mod feed;

use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::IndexPath;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TestSupportExt as _,
    WeakEntity, Window, div, px,
};
use tf2tools_core::{Favorite, StoreCard, StoreKind, StoreQuery, StoreSort};

use crate::favorites::{Favorites, favorites_toggle, missing_section};
use crate::i18n::{self, Phrase, counted_plural, tr};
use crate::ids;
use crate::library_events::{LibraryChanged, LibraryEvents};
use crate::local_messages::describe_store_status;
use crate::pages::common::{
    SkeletonTop, empty_state_with_action, removable_filter_badge, skeleton_cards,
};
use crate::remote_images::{ImageKey, RemoteImage, RemoteImages};
use crate::services::{OpError, run_blocking};
use crate::store_detail::OnTag;
use crate::store_download::SessionDownloads;
use crate::store_messages::read_failed;
use crate::sync::{SyncEvent, SyncHub, sync_hub};
use crate::widgets::card_grid::{CardGrid, SHELL_CHROME_WIDTH, columns_for_store};
use crate::widgets::label_option::LabelOption;
use crate::widgets::labelled;
use crate::widgets::search::search_input;
use crate::widgets::store_error::store_error_line;
use feed::{
    Feed, FeedItem as _, Gate, PAGE, REQUERY_INTERVAL, Throttle, anchored_scroll, first_visible,
    reload,
};

/// Draws one card's content. `image` is None without a thumbnail or without image cards.
pub type CardRenderer =
    Rc<dyn Fn(&StoreCard, Option<RemoteImage>, &mut Window, &mut App) -> AnyElement>;

/// How tall a store card is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CardSize {
    Fixed(Pixels),
    /// A 16:9 image area of the cell width, plus `text_height` below it.
    Image {
        text_height: Pixels,
    },
}

/// The count line over a store grid: "11 of 150 crosshairs" while a search hides some.
pub fn count_text(kind: StoreKind, shown: usize, total: usize) -> SharedString {
    // Counts stay ungrouped, as the grid has always shown them.
    let n = u64::try_from(total).unwrap_or(u64::MAX);
    let (count, shown) = (total.to_string(), shown.to_string());
    let vars = [("shown", shown.as_str())];
    match kind {
        StoreKind::Sounds => counted_plural("store_grid.count.sounds", n, &count, &vars),
        StoreKind::Crosshairs => counted_plural("store_grid.count.crosshairs", n, &count, &vars),
        StoreKind::CuratedHuds | StoreKind::GameBananaHuds | _ => {
            counted_plural("store_grid.count.huds", n, &count, &vars)
        }
    }
}

/// What a store grid shows: which store, which names its search and empty texts, and its card shape.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StoreGridConfig {
    pub kind: StoreKind,
    pub max_columns: usize,
    pub card: CardSize,
    pub search: bool,
    pub external_toolbar: bool,
    /// The page filters the grid as well as searching it, so the no-match card says "filters".
    pub filters: bool,
    /// Empty room after the last row, so it scrolls clear of something floating over the grid.
    pub foot: Pixels,
}

impl StoreGridConfig {
    /// Up to 4 columns of 120 px cards.
    pub fn new(kind: StoreKind) -> Self {
        Self {
            kind,
            max_columns: 4,
            card: CardSize::Fixed(px(120.)),
            search: true,
            external_toolbar: false,
            filters: false,
            foot: px(0.),
        }
    }

    /// The grid draws no toolbar; its page places `search_row` and `sort_control` itself.
    pub fn external_toolbar(self) -> Self {
        Self {
            external_toolbar: true,
            ..self
        }
    }

    /// The page has filters of its own, such as Sound Store's category pills.
    pub fn with_filters(self) -> Self {
        Self {
            filters: true,
            ..self
        }
    }

    /// No search box: the toolbar row holds only the count and Sort, at its right.
    pub fn without_search(self) -> Self {
        Self {
            search: false,
            ..self
        }
    }

    pub fn max_columns(self, n: usize) -> Self {
        Self {
            max_columns: n,
            ..self
        }
    }

    /// Cards with a 16:9 thumbnail, fetched through `RemoteImages`, above `text_height` of text.
    pub fn image_card(self, text_height: Pixels) -> Self {
        Self {
            card: CardSize::Image { text_height },
            ..self
        }
    }
}

/// v5 draws eight skeleton cards while a store loads.
const SKELETON_CARDS: usize = 8;

/// How long typing must pause before the search runs.
pub const SEARCH_DEBOUNCE: Duration = Duration::from_millis(400);

/// The longest steady typing may hold a search back, so results follow the box mid-word.
pub const SEARCH_MAX_WAIT: Duration = Duration::from_millis(600);

/// The sort Select's values, in menu order; `sort_label` names each.
const SORTS: [(&str, StoreSort); 3] = [
    ("Most Liked", StoreSort::MostLiked),
    ("Most Viewed", StoreSort::MostViewed),
    ("Newest", StoreSort::Newest),
];

/// The sort row's label for `sort`, in the player's language.
pub fn sort_label(sort: StoreSort) -> SharedString {
    match sort {
        StoreSort::MostLiked => tr!("store_grid.sort.most_liked"),
        StoreSort::MostViewed => tr!("store_grid.sort.most_viewed"),
        StoreSort::Newest | _ => tr!("store_grid.sort.newest"),
    }
}

// The sort Select's rows, titled in the current language; each keeps its value as its id.
fn sort_rows() -> Vec<LabelOption> {
    LabelOption::keyed(ids::STORE_SORT, SORTS.map(|(v, s)| (v, sort_label(s))))
}

// Each store's texts are whole sentences per kind, so a language can inflect the noun; the
// Add-on Store and any later kind read the generic "items" wording.
fn search_placeholder(kind: StoreKind) -> SharedString {
    match kind {
        StoreKind::CuratedHuds | StoreKind::GameBananaHuds => tr!("store_grid.search.huds"),
        StoreKind::Sounds => tr!("store_grid.search.sounds"),
        StoreKind::Crosshairs => tr!("store_grid.search.crosshairs"),
        StoreKind::Addons | _ => tr!("store_grid.search.items"),
    }
}

fn syncing_text(kind: StoreKind) -> SharedString {
    match kind {
        StoreKind::CuratedHuds | StoreKind::GameBananaHuds => tr!("store_grid.syncing.huds"),
        StoreKind::Sounds => tr!("store_grid.syncing.sounds"),
        StoreKind::Crosshairs => tr!("store_grid.syncing.crosshairs"),
        StoreKind::Addons | _ => tr!("store_grid.syncing.items"),
    }
}

fn unloaded_text(kind: StoreKind) -> SharedString {
    match kind {
        StoreKind::CuratedHuds | StoreKind::GameBananaHuds => tr!("store_grid.unloaded.huds"),
        StoreKind::Sounds => tr!("store_grid.unloaded.sounds"),
        StoreKind::Crosshairs => tr!("store_grid.unloaded.crosshairs"),
        StoreKind::Addons | _ => tr!("store_grid.unloaded.items"),
    }
}

// v5's wording: a store with filters speaks of them, a search-only store of the search.
fn no_match_text(kind: StoreKind, filters: bool) -> SharedString {
    match (kind, filters) {
        (StoreKind::CuratedHuds | StoreKind::GameBananaHuds, false) => {
            tr!("store_grid.no_match.search.huds")
        }
        (StoreKind::CuratedHuds | StoreKind::GameBananaHuds, true) => {
            tr!("store_grid.no_match.filters.huds")
        }
        (StoreKind::Sounds, false) => tr!("store_grid.no_match.search.sounds"),
        (StoreKind::Sounds, true) => tr!("store_grid.no_match.filters.sounds"),
        (StoreKind::Crosshairs, false) => tr!("store_grid.no_match.search.crosshairs"),
        (StoreKind::Crosshairs, true) => tr!("store_grid.no_match.filters.crosshairs"),
        (_, false) => tr!("store_grid.no_match.search.items"),
        (_, true) => tr!("store_grid.no_match.filters.items"),
    }
}

/// One store's searchable, sortable card grid. Every query change starts a new `Feed`
/// generation, so pages and counts of an older query that land late are dropped.
pub struct StoreGrid {
    config: StoreGridConfig,
    render: CardRenderer,
    feed: Feed<StoreCard>,
    grid: CardGrid,
    search_input: Entity<InputState>,
    sort_select: Entity<SelectState<Vec<LabelOption>>>,
    /// The language the search box and the sort rows were titled in.
    language: &'static str,
    search: String,
    sort: StoreSort,
    category: Option<String>,
    tag: Option<String>,
    favorites_only: bool,
    /// Favorites this store dropped, matching the search, while the Favorites filter is on.
    missing: Vec<Favorite>,
    shown: Option<u64>,
    total: Option<u64>,
    counting: bool,
    /// Set by a new query until its counts land; a sync's re-count leaves it alone.
    fresh_counts: bool,
    loaded: bool,
    error: Option<Phrase>,
    /// Which reads of the current query failed, so Retry repeats only those.
    count_failed: bool,
    page_failed: bool,
    visible: Range<usize>,
    /// This grid's own `RemoteImages` viewer, so grids alive together keep separate wants.
    viewer: String,
    requeries: usize,
    /// First pages accepted for a fresh query, empty ones included.
    first_pages: usize,
    throttle: Throttle,
    /// The scheduled trailing re-query; dropping it cancels the run.
    trailing: Option<Task<()>>,
    /// The hub's last `fetched` for this kind while it runs.
    sync_fetched: u32,
    /// Whether the hub runs this kind's sync, as of its last change.
    syncing: bool,
    debounce: Option<Task<()>>,
    /// When the keys the pending search waits on began, on the executor's clock.
    typing_since: Option<Instant>,
    /// Wall-clock start of the current query, so timing measures the query and not the debounce.
    query_started: Instant,
    /// Set while the grid's page is away; it then holds its re-queries and image wants.
    hidden: bool,
    /// A sync or a library change landed while hidden, so the rows need a re-read on return.
    stale: bool,
    /// The pointer is over the cards; a sync's re-reads wait until it leaves.
    pointer_over: bool,
    /// The page's downloads this session, which each re-read retires.
    session: Option<SessionDownloads>,
    _subscriptions: Vec<Subscription>,
}

impl StoreGrid {
    /// Needs the `Services` global. Starts the first page and the counts off the UI thread.
    pub fn new(
        config: StoreGridConfig,
        render: CardRenderer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = search_placeholder(config.kind);
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .clean_on_escape()
        });
        let sort_select =
            cx.new(|cx| SelectState::new(sort_rows(), Some(IndexPath::default()), window, cx));
        let mut subscriptions = vec![
            cx.subscribe(&search_input, |grid, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    grid.search_typed(text, cx);
                }
            }),
            cx.subscribe(
                &sort_select,
                |grid, _, event: &SelectEvent<Vec<LabelOption>>, cx| {
                    let SelectEvent::Confirm(Some(value)) = event else {
                        return;
                    };
                    if let Some((_, sort)) = SORTS.iter().find(|(v, _)| v == value) {
                        grid.set_sort(*sort, cx);
                    }
                },
            ),
        ];
        // Stars redraw wherever a favorite flips, on this grid or in a detail dialog.
        if let Some(favorites) = Favorites::global(cx) {
            subscriptions.push(cx.observe(&favorites, |_, _, cx| cx.notify()));
        }
        // Image cards redraw as thumbnails arrive, and hand their wants back when the grid goes.
        let viewer = format!("store-grid:{}", cx.entity_id());
        let images = RemoteImages::global(cx);
        if let (CardSize::Image { .. }, Some(images)) = (config.card, images) {
            subscriptions.push(cx.observe(&images, |_, _, cx| cx.notify()));
            let released = viewer.clone();
            subscriptions.push(cx.on_release(move |_, cx| {
                images.update(cx, |images, cx| images.want(&released, Vec::new(), cx));
            }));
        }

        // While a sync of this store streams rows in, its progress re-queries the grid
        // (throttled), and its end re-queries at once.
        if let Some(hub) = sync_hub(cx) {
            subscriptions.push(cx.observe(&hub, |grid, hub, cx| grid.hub_changed(&hub, cx)));
            subscriptions.push(cx.subscribe(&hub, |grid, _, event: &SyncEvent, cx| {
                if matches!(event, SyncEvent::Finished { kind } if *kind == grid.config.kind) {
                    grid.requery(cx);
                }
            }));
        }
        // The cards' In Library marks read the library, so a change made elsewhere while the
        // page is away calls for a re-read on return.
        let events = LibraryEvents::global(cx);
        subscriptions.push(cx.subscribe(&events, |grid, _, _: &LibraryChanged, _| {
            grid.stale |= grid.hidden;
        }));

        let mut grid = CardGrid::store(ids::STORE_GRID, config.max_columns).with_foot(config.foot);
        let this = cx.entity().downgrade();
        grid.on_visible(move |range, cx| {
            let _ = this.update(cx, |grid, cx| grid.visible_changed(range, cx));
        });
        let this = cx.entity().downgrade();
        grid.on_near_end(move |cx| {
            let _ = this.update(cx, |grid, cx| grid.next_page(cx));
        });

        let mut store = Self {
            config,
            render,
            feed: Feed::new(),
            grid,
            search_input,
            sort_select,
            language: i18n::current(),
            search: String::new(),
            sort: StoreSort::MostLiked,
            category: None,
            tag: None,
            favorites_only: false,
            missing: Vec::new(),
            shown: None,
            total: None,
            counting: false,
            fresh_counts: false,
            loaded: false,
            error: None,
            count_failed: false,
            page_failed: false,
            visible: 0..0,
            viewer,
            requeries: 0,
            first_pages: 0,
            throttle: Throttle::new(REQUERY_INTERVAL),
            trailing: None,
            sync_fetched: 0,
            syncing: sync_hub(cx).is_some_and(|hub| hub.read(cx).is_running(config.kind)),
            debounce: None,
            typing_since: None,
            query_started: Instant::now(),
            hidden: false,
            stale: false,
            pointer_over: false,
            session: None,
            _subscriptions: subscriptions,
        };
        store.restart(cx);
        store
    }

    /// The cards loaded so far for the current query.
    pub fn cards(&self) -> &[StoreCard] {
        self.feed.items()
    }

    /// How many cards match the current query, once counted.
    pub fn shown(&self) -> Option<u64> {
        self.shown
    }

    /// How many cards the store holds with no search, once counted.
    pub fn total(&self) -> Option<u64> {
        self.total
    }

    /// True once a page of the current query has landed.
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// True while a typed search waits for its pause, or a new query has yet to land both its
    /// first page and its counts; a failed read ends it so the error shows instead.
    pub fn is_searching(&self) -> bool {
        self.typing_since.is_some() || (self.error.is_none() && (!self.loaded || self.fresh_counts))
    }

    /// True while a page or the counts are being read.
    pub fn is_loading(&self) -> bool {
        self.feed.is_loading() || self.counting
    }

    /// True once an empty page has ended the current query.
    pub fn is_end(&self) -> bool {
        self.feed.is_end()
    }

    /// The current query's feed generation; a new query bumps it.
    pub fn generation(&self) -> u64 {
        self.feed.generation()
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

    /// Card `ix` wrapped in its `store_card` id, as the grid's own cells draw it.
    pub fn card_cell(
        grid: &Entity<StoreGrid>,
        ix: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let (card, kind, card_size, render) = {
            let grid = grid.read(cx);
            let Some(card) = grid.feed.items().get(ix).cloned() else {
                return div().into_any_element();
            };
            (
                card,
                grid.config.kind,
                grid.config.card,
                Rc::clone(&grid.render),
            )
        };
        let image = match (card_size, &card.thumbnail_url) {
            (CardSize::Image { .. }, Some(url)) => {
                RemoteImages::global(cx).map(|images| images.read(cx).image(&ImageKey::card(url)))
            }
            _ => None,
        };
        div()
            .id(ids::store_card(kind, &card.id))
            .accessibility_id(ids::store_card(kind, &card.id).to_string())
            .test_support()
            .size_full()
            .child(render(&card, image, window, cx))
            .into_any_element()
    }

    /// The last failed query's message, until Retry or a new query.
    pub fn error(&self) -> Option<SharedString> {
        self.error.as_ref().map(Phrase::text)
    }

    pub fn card_grid(&self) -> &CardGrid {
        &self.grid
    }

    /// Virtualizes the cards against `page`, the scroll handle of the page div this grid sits in.
    pub fn set_page(&mut self, page: ScrollHandle) {
        self.grid.set_page(page);
    }

    /// Re-queries finished during a sync, failed ones included.
    pub fn requeries(&self) -> usize {
        self.requeries
    }

    /// First pages landed for a fresh query (the open, each search, sort, category or tag),
    /// counting an empty first page (a search with no match) like any other.
    pub fn first_pages(&self) -> usize {
        self.first_pages
    }

    /// When the current query (the open, a search, sort, category or tag) started.
    pub fn query_started(&self) -> Instant {
        self.query_started
    }

    /// Runs the search for `text` once typing pauses for `SEARCH_DEBOUNCE`, or once it has
    /// gone on for `SEARCH_MAX_WAIT`; a newer keystroke replaces the pending one.
    pub fn search_typed(&mut self, text: String, cx: &mut Context<Self>) {
        // Each key restarts the pause, but never past the deadline the burst's first key set,
        // so steady typing still refreshes the cards and count while the keys fall.
        let now = cx.background_executor().now();
        // The burst's first key shows the grid as searching at once, before the pause ends.
        let since = match self.typing_since {
            Some(since) => since,
            None => {
                self.typing_since = Some(now);
                cx.notify();
                now
            }
        };
        let delay = SEARCH_DEBOUNCE.min((since + SEARCH_MAX_WAIT).saturating_duration_since(now));
        let timer = cx.background_executor().timer(delay);
        self.debounce = Some(cx.spawn(async move |grid, cx| {
            timer.await;
            let _ = grid.update(cx, |grid, cx| {
                grid.typing_since = None;
                // Typing that ends on the current query keeps the feed and its scroll.
                if same_search(&grid.search, &text) {
                    cx.notify();
                    return;
                }
                grid.search = text;
                grid.restart(cx);
            });
        }));
    }

    /// The store search box.
    pub fn search_input(&self) -> &Entity<InputState> {
        &self.search_input
    }

    /// The search the grid queries, once typing has paused.
    pub fn search(&self) -> &str {
        &self.search
    }

    pub fn sort(&self) -> StoreSort {
        self.sort
    }

    /// Lets each re-read retire the downloads `session` recorded before it began.
    pub fn track_session(&mut self, session: SessionDownloads) {
        self.session = Some(session);
    }

    /// Hides or shows the grid with its page. Hidden, it drops its image wants and holds sync
    /// re-queries; shown again, it asks for the drawn cards' images and re-reads once if
    /// anything landed meanwhile, keeping search, sort, category, tag and scroll.
    pub fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if hidden == std::mem::replace(&mut self.hidden, hidden) {
            return;
        }
        if hidden {
            self.stale |= self.trailing.take().is_some();
            if let (CardSize::Image { .. }, Some(images)) =
                (self.config.card, RemoteImages::global(cx))
            {
                images.update(cx, |images, cx| images.want(&self.viewer, Vec::new(), cx));
            }
            return;
        }
        self.grid.rearm();
        if std::mem::take(&mut self.stale) {
            self.requery(cx);
        }
        cx.notify();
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

    // Whether a sync's re-read must wait: the page is away, or the player looks at its cards.
    // An empty grid has nothing to move, so it fills as rows arrive.
    fn holds_requeries(&self) -> bool {
        self.hidden || (self.pointer_over && !self.feed.items().is_empty())
    }

    /// Reorders the store from its first card.
    pub fn set_sort(&mut self, sort: StoreSort, cx: &mut Context<Self>) {
        if sort != self.sort {
            self.sort = sort;
            self.restart(cx);
        }
    }

    /// The category filter; None shows every card.
    pub fn category(&self) -> Option<&str> {
        self.category.as_deref()
    }

    /// Filters to `category` and restarts from the top, as a new sort does; the same value is a no-op.
    pub fn set_category(&mut self, category: Option<String>, cx: &mut Context<Self>) {
        if category != self.category {
            self.category = category;
            self.restart(cx);
        }
    }

    /// The GameBanana tag filter; None shows every card.
    pub fn tag(&self) -> Option<&str> {
        self.tag.as_deref()
    }

    /// Filters to cards carrying `tag` and restarts from the top; a blank tag clears the
    /// filter and the same value is a no-op.
    pub fn set_tag(&mut self, tag: Option<String>, cx: &mut Context<Self>) {
        let tag = tag.filter(|t| !t.trim().is_empty());
        if tag != self.tag {
            self.tag = tag;
            self.restart(cx);
        }
    }

    /// Whether the grid shows only starred cards.
    pub fn favorites_only(&self) -> bool {
        self.favorites_only
    }

    /// Shows only starred cards, or every card, and restarts from the top; the same value is a no-op.
    pub fn set_favorites_only(&mut self, on: bool, cx: &mut Context<Self>) {
        if on != self.favorites_only {
            self.favorites_only = on;
            self.restart(cx);
        }
    }

    /// The starred items this store no longer lists, read with the Favorites filter's query.
    pub fn missing(&self) -> &[Favorite] {
        &self.missing
    }

    // Drops the category, tag and Favorites filter in one new query; the search box keeps its text.
    fn clear_filters(&mut self, cx: &mut Context<Self>) {
        if self.category.is_some() || self.tag.is_some() || self.favorites_only {
            (self.category, self.tag, self.favorites_only) = (None, None, false);
            self.restart(cx);
        }
    }

    /// Clears the error and asks again for whichever of the counts and the page failed.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        if std::mem::take(&mut self.count_failed) {
            self.count(cx);
        }
        if std::mem::take(&mut self.page_failed) {
            self.next_page(cx);
        }
        cx.notify();
    }

    // The current search, sort, category, tag and Favorites filter as a first-page query.
    fn query(&self) -> StoreQuery {
        query_for(
            self.sort,
            &self.search,
            self.category.as_deref(),
            self.tag.as_deref(),
            self.favorites_only,
            PAGE,
        )
    }

    // A new query: a fresh feed generation from the top, its counts and its first page. The
    // grid is rearmed, since the new first page may land on the range and count its hooks
    // last fired for.
    fn restart(&mut self, cx: &mut Context<Self>) {
        self.query_started = Instant::now();
        self.feed.reset();
        // The new query reads fresh rows, so a scheduled re-query of the old one is moot.
        if self.trailing.take().is_some() {
            self.throttle.ran(cx.background_executor().now());
        }
        self.grid.rearm();
        self.grid.reset_scroll();
        self.loaded = false;
        self.fresh_counts = true;
        self.error = None;
        (self.count_failed, self.page_failed) = (false, false);
        self.visible = 0..0;
        self.count(cx);
        self.next_page(cx);
        self.read_missing(cx);
        cx.notify();
    }

    // The vanished favorites belong to the Favorites view alone; a tag or category hides them,
    // since a snapshot keeps neither. A read a newer query overtook is dropped.
    fn read_missing(&mut self, cx: &mut Context<Self>) {
        self.missing.clear();
        if !self.favorites_only || self.tag.is_some() || self.category.is_some() {
            return;
        }
        let (kind, started) = (self.config.kind, self.query_started);
        let search = (!self.search.trim().is_empty()).then(|| self.search.clone());
        let reading = run_blocking(cx, move |s| {
            s.store
                .missing_favorites(kind, search.as_deref())
                .map_err(|e| OpError::Internal(e.to_string()))
        });
        cx.spawn(async move |grid, cx| {
            let read = reading.await;
            let _ = grid.update(cx, |grid, cx| {
                if grid.query_started != started {
                    return;
                }
                match read {
                    Ok(missing) => grid.missing = missing,
                    Err(err) => tracing::warn!("could not read the vanished favorites: {err}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn count(&mut self, cx: &mut Context<Self>) {
        let (kind, generation) = (self.config.kind, self.feed.generation());
        let (shown, total) = (self.query(), StoreQuery::new(self.sort, PAGE));
        self.counting = true;
        let counting = run_blocking(cx, move |s| {
            let count = |q: &StoreQuery| {
                s.store.store_count(kind, q).map_err(|e| {
                    describe_store_status(&e).into_op(tr!("messages.action.load_the_store"))
                })
            };
            Ok((count(&shown)?, count(&total)?))
        });
        cx.spawn(async move |grid, cx| {
            let counted = counting.await;
            let _ = grid.update(cx, |grid, cx| {
                if grid.feed.generation() != generation {
                    return;
                }
                (grid.counting, grid.fresh_counts) = (false, false);
                match counted {
                    Ok((shown, total)) => (grid.shown, grid.total) = (Some(shown), Some(total)),
                    Err(err) => {
                        grid.count_failed = true;
                        grid.error = Some(read_failed(&err));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // Reads the page after the last card, unless one is in flight or the query has ended.
    fn next_page(&mut self, cx: &mut Context<Self>) {
        let Some((after, generation)) = self.feed.next_page() else {
            return;
        };
        let (kind, first) = (self.config.kind, after.is_none());
        let query = match after {
            Some(cursor) => self.query().with_after(cursor),
            None => self.query(),
        };
        let reading = run_blocking(cx, move |s| {
            s.store.store_cards(kind, &query).map_err(|e| {
                describe_store_status(&e).into_op(tr!("messages.action.load_the_store"))
            })
        });
        cx.spawn(async move |grid, cx| {
            let page = reading.await;
            let _ = grid.update(cx, |grid, cx| {
                match page {
                    Ok(page) => {
                        if grid.feed.page_loaded(generation, page) {
                            grid.first_pages += usize::from(first);
                            grid.loaded = true;
                            grid.want_thumbnails(cx);
                            grid.after_landing(cx);
                        }
                    }
                    Err(err) if generation == grid.feed.generation() => {
                        grid.feed.page_failed(generation);
                        grid.page_failed = true;
                        grid.error = Some(read_failed(&err));
                        // A re-query held back by this page still runs; the failed page
                        // itself waits for Retry rather than being asked again here.
                        if grid.feed.take_reload_wanted() {
                            grid.start_reload(cx);
                        }
                    }
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    // Runs what waited on a landed page or reload: a held-back re-query, then a near-end the
    // in-flight request swallowed.
    fn after_landing(&mut self, cx: &mut Context<Self>) {
        if self.feed.take_reload_wanted() {
            self.start_reload(cx);
        }
        if self.feed.take_more_wanted() {
            self.next_page(cx);
        }
    }

    // A tick of this store's sync: a new nonzero `fetched` asks the throttle for a re-query.
    fn hub_changed(&mut self, hub: &Entity<SyncHub>, cx: &mut Context<Self>) {
        let kind = self.config.kind;
        let (running, fetched) = {
            let hub = hub.read(cx);
            let fetched = hub.progress(kind).map_or(0, |t| t.fetched);
            (hub.is_running(kind), fetched)
        };
        // A sync starting or ending flips an empty store between skeletons and its error card.
        if running != std::mem::replace(&mut self.syncing, running) {
            cx.notify();
        }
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
                self.trailing = Some(cx.spawn(async move |grid, cx| {
                    timer.await;
                    let _ = grid.update(cx, |grid, cx| grid.requery(cx));
                }));
            }
            Gate::Pending => {}
        }
    }

    /// Re-reads the loaded cards now, for a change the player made; a hidden grid re-reads on
    /// return. Unlike a sync's re-read it runs under the pointer, since the player asked for it.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.hidden {
            self.stale = true;
            return;
        }
        self.reread(cx);
    }

    // A sync's re-query now; a hidden or pointed-at grid only notes that one is owed.
    fn requery(&mut self, cx: &mut Context<Self>) {
        if self.holds_requeries() {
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
    // visible card is back in it, then swaps it in with the scroll moved to keep that card in
    // place. A page in flight holds the reload back until it lands or fails.
    fn start_reload(&mut self, cx: &mut Context<Self>) {
        let Some(generation) = self.feed.begin_reload() else {
            return;
        };
        let anchor = self
            .first_visible_index()
            .and_then(|ix| self.feed.items().get(ix))
            .map(|c| c.feed_id());
        let (kind, sort, search) = (self.config.kind, self.sort, self.search.clone());
        let (category, tag) = (self.category.clone(), self.tag.clone());
        let favorites_only = self.favorites_only;
        let loaded = self.feed.items().len();
        // Downloads recorded before the read began are in the library rows it reads.
        let recorded = self.session.as_ref().map(SessionDownloads::snapshot);
        let reading = run_blocking(cx, move |s| {
            reload(loaded, anchor.as_ref(), |after, limit| {
                let query = query_for(
                    sort,
                    &search,
                    category.as_deref(),
                    tag.as_deref(),
                    favorites_only,
                    limit,
                );
                let query = match after {
                    Some(cursor) => query.with_after(cursor),
                    None => query,
                };
                s.store.store_cards(kind, &query).map_err(|e| {
                    describe_store_status(&e).into_op(tr!("messages.action.load_the_store"))
                })
            })
        });
        cx.spawn(async move |grid, cx| {
            let reloaded = reading.await;
            let _ = grid.update(cx, |grid, cx| {
                grid.requeries += 1;
                match reloaded {
                    Ok((items, end)) => {
                        if generation == grid.feed.generation()
                            && let (Some(session), Some(recorded)) = (&grid.session, &recorded)
                        {
                            session.forget(recorded);
                        }
                        grid.apply_reload(generation, items, end, cx)
                    }
                    Err(_) => grid.feed.reload_failed(generation),
                }
                if generation == grid.feed.generation() {
                    grid.after_landing(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    // Swaps the reload in and moves the scroll so the first visible card stays where it was
    // on screen; the counts are read again, since the sync added rows.
    fn apply_reload(
        &mut self,
        generation: u64,
        items: Vec<StoreCard>,
        end: bool,
        cx: &mut Context<Self>,
    ) {
        if generation != self.feed.generation() {
            return;
        }
        let past_top = self.grid.scrolled_past_top();
        let old: Vec<_> = self.feed.items().iter().map(|c| c.id.clone()).collect();
        let new: Vec<_> = items.iter().map(|c| c.id.clone()).collect();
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
        if let Some(scroll_y) = scroll_y {
            self.grid.keep_anchor(px(scroll_y));
        }
        self.want_thumbnails(cx);
        self.count(cx);
    }

    /// The index of the first card of the first visible row, once the grid has laid out.
    pub fn first_visible_index(&self) -> Option<usize> {
        let scroll_y = f32::from(self.grid.scrolled_past_top());
        self.grid.row_height().and_then(|row_height| {
            first_visible(scroll_y, f32::from(row_height), self.grid.columns())
        })
    }

    // The grid drew a new range of cards.
    fn visible_changed(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.visible = range;
        self.want_thumbnails(cx);
    }

    // Image cards ask for the visible cards' thumbnails, newest first. Runs on a new range and
    // on every landed page, since a page can replace cards without changing the range.
    fn want_thumbnails(&mut self, cx: &mut Context<Self>) {
        let CardSize::Image { .. } = self.config.card else {
            return;
        };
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
            .filter_map(|card| card.thumbnail_url.as_deref().map(ImageKey::card))
            .collect();
        images.update(cx, |images, cx| images.want(&self.viewer, keys, cx));
    }

    fn count_label(&self, cx: &App) -> impl IntoElement {
        // A category still waiting on its sync has no count yet; "0 of N" would call it empty.
        let waiting = self.awaits_sync() && self.feed.items().is_empty();
        let count = match (self.shown, self.total) {
            (Some(shown), Some(total)) if !waiting => {
                let size = |n: u64| usize::try_from(n).unwrap_or(usize::MAX);
                count_text(self.config.kind, size(shown), size(total))
            }
            _ => SharedString::default(),
        };
        labelled(
            div().text_sm().text_color(cx.theme().muted_foreground),
            ids::STORE_COUNT,
            count,
        )
    }

    fn search_box(&self, cx: &App) -> impl IntoElement {
        div()
            .id(ids::STORE_SEARCH)
            .test_support()
            .w(px(288.))
            .child(
                search_input(
                    &self.search_input,
                    ids::STORE_SEARCH_CLEAR,
                    cx.theme().muted_foreground,
                    cx,
                )
                .h_9(),
            )
    }

    /// v5's search row: the 288 x 36 search box (`STORE_SEARCH`) and the active tag chip left,
    /// the count (`STORE_COUNT`) right.
    pub fn search_row(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        h_flex()
            .justify_between()
            .items_center()
            .flex_wrap()
            .gap_4()
            .child(self.search_with_tag(window, cx))
            .child(self.count_label(cx))
            .into_any_element()
    }

    // The search box, the Favorites toggle and the tag chip, as one group so the count stays
    // right; a grid without search keeps the toggle. A narrow page wraps the chip under them
    // instead of squeezing its text away.
    fn search_with_tag(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .gap_2()
            .items_center()
            .min_w_0()
            .flex_wrap()
            .when(self.config.search, |row| row.child(self.search_box(cx)))
            .child(self.favorites_toggle(cx))
            .children(self.tag_chip(window, cx))
    }

    fn favorites_toggle(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.favorites_only;
        favorites_toggle(ids::store_favorites_filter(self.config.kind), on)
            .on_click(cx.listener(move |grid, _, _, cx| grid.set_favorites_only(!on, cx)))
    }

    // While a tag filters the grid, "Tag: <name>" as a filled pill capped at 240 px; a click
    // or Enter clears the tag.
    fn tag_chip(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tag = self.tag.as_deref()?;
        let this = cx.entity().downgrade();
        let id = ids::store_tag_filter(self.config.kind);
        let chip = removable_filter_badge(id, tr!("store_grid.tag", tag = tag), window, cx)
            .max_w(px(240.))
            .cursor_pointer()
            .on_click(move |_, _, cx| {
                this.update(cx, |grid, cx| grid.set_tag(None, cx)).ok();
            });
        Some(chip.into_any_element())
    }

    /// "Sort:" (`STORE_SORT_LABEL`) 8 px before the 144 px select (`STORE_SORT`).
    pub fn sort_control(&self, cx: &App) -> AnyElement {
        // The kit's medium trigger is 32 px; `h_9` refines it to v5's 36.
        h_flex()
            .gap_2()
            .items_center()
            .child(labelled(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(cx.theme().muted_foreground),
                ids::STORE_SORT_LABEL,
                tr!("maps.sort.title"),
            ))
            .child(
                div()
                    .id(ids::STORE_SORT)
                    .test_support()
                    .w(px(144.))
                    .child(Select::new(&self.sort_select).h_9()),
            )
            .into_any_element()
    }

    // v5's order: search left with count and Sort right; a grid without search keeps count and
    // Sort at the right, since the top bar already names the page.
    fn header(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let left = self.search_with_tag(window, cx).into_any_element();
        let right = h_flex()
            .gap_4()
            .items_center()
            .flex_wrap()
            .child(self.count_label(cx))
            .child(self.sort_control(cx));
        h_flex()
            .justify_between()
            .items_center()
            .flex_wrap()
            .gap_4()
            .child(left)
            .child(right)
    }

    /// Retitles the search placeholder and the sort rows when the language changed since they
    /// were titled; the chosen sort stays, as the Select keeps its value across new rows.
    pub fn follow_language(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.language == i18n::current() {
            return;
        }
        self.language = i18n::current();
        let placeholder = search_placeholder(self.config.kind);
        self.search_input.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx)
        });
        self.sort_select
            .update(cx, |select, cx| select.set_items(sort_rows(), window, cx));
    }

    fn error_line(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let error = self.error.as_ref()?.text();
        let this = cx.entity().downgrade();
        Some(store_error_line(
            error,
            move |_, cx| {
                this.update(cx, |grid, cx| grid.retry(cx)).ok();
            },
            cx,
        ))
    }

    // v5's states for a store with no rows: skeletons until the first page and counts land and
    // while a sync (or the re-read after it) runs, then "Could not load" with Retry. A filled
    // store whose query found nothing says so, unless it `awaits_sync`. Rows,
    // or a failed read (the inline error line speaks for it), show the grid as it is.
    fn body(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.shows_cards() {
            return self.cards_grid(cx);
        }
        // Only a new query clears `loaded`, so the re-reads of a sync keep the card steady.
        if self.total.is_some_and(|total| total > 0) && !self.awaits_sync() {
            return self.no_match_card(cx);
        }
        // The card has no measured width before it draws, so take v5's viewport breakpoints.
        let columns = columns_for_store(
            window.viewport_size().width - SHELL_CHROME_WIDTH,
            self.config.max_columns,
        );
        let top = match self.config.card {
            CardSize::Image { .. } => SkeletonTop::Image,
            CardSize::Fixed(_) => SkeletonTop::Icon,
        };
        let kind = self.config.kind;
        let skeletons =
            |id, label: SharedString| skeleton_cards(id, label, SKELETON_CARDS, columns, top, cx);
        if !self.loaded || self.total.is_none() {
            return skeletons(ids::STORE_LOADING, tr!("store_grid.loading"));
        }
        if self.syncing || self.is_loading() || self.feed.is_reloading() {
            return skeletons(ids::STORE_SYNCING, syncing_text(kind));
        }
        let retry = Button::new(ids::STORE_UNLOADED_RETRY)
            .outline()
            .label(tr!("widgets.store_error.retry"))
            .on_click(move |_, _, cx| {
                if let Some(hub) = sync_hub(cx) {
                    hub.update(cx, |hub, cx| hub.start(kind, false, cx));
                }
            });
        empty_state_with_action(
            ids::STORE_UNLOADED,
            IconName::WifiOff,
            unloaded_text(kind),
            None,
            tr!("store_grid.hint.offline"),
            Some(retry.into_any_element()),
            cx,
        )
    }

    // Whether `body` draws the card grid: there are rows or a failed read, or a store with rows
    // is still reading the new query's first page.
    fn shows_cards(&self) -> bool {
        !self.feed.items().is_empty()
            || self.error.is_some()
            || (self.total.is_some_and(|total| total > 0) && !self.loaded)
    }

    // A category alone is a fixed slice of the store, and a running sync has not listed all of
    // it yet, so its empty result is still loading. A search, tag or Favorites is the player's
    // own question, which the rows so far answer.
    fn awaits_sync(&self) -> bool {
        self.syncing
            && self.category.is_some()
            && self.search.trim().is_empty()
            && self.tag.is_none()
            && !self.favorites_only
    }

    fn no_match_card(&self, cx: &mut Context<Self>) -> AnyElement {
        // A tag or Favorites is a filter even in a store that has no filters of its own.
        let filters = self.config.filters || self.tag.is_some() || self.favorites_only;
        // Favorites with nothing starred yet says so, rather than blaming a filter.
        let unstarred = self.favorites_only
            && Favorites::global(cx).is_some_and(|f| f.read(cx).none_of_kind(self.config.kind));
        let (title, hint) = if unstarred {
            (
                tr!("store_grid.favorites.empty"),
                tr!("store_grid.favorites.empty_hint"),
            )
        } else if filters {
            (
                no_match_text(self.config.kind, true),
                tr!("store_grid.hint.filters"),
            )
        } else {
            (
                no_match_text(self.config.kind, false),
                tr!("store_grid.hint.search"),
            )
        };
        // Clear drops the category, tag and Favorites; the search box keeps its text. A tag
        // alone reads "Clear tag", any other filter "Clear filters".
        let this = cx.entity().downgrade();
        let label = if self.favorites_only || self.category.is_some() {
            tr!("store_grid.favorites.clear")
        } else {
            tr!("store_grid.clear_tag")
        };
        let clear =
            (self.category.is_some() || self.tag.is_some() || self.favorites_only).then(|| {
                Button::new(ids::STORE_EMPTY_CLEAR)
                    .ghost()
                    .icon(IconName::X)
                    .label(label)
                    .on_click(move |_, _, cx| {
                        this.update(cx, |grid, cx| grid.clear_filters(cx)).ok();
                    })
                    .into_any_element()
            });
        empty_state_with_action(
            ids::STORE_EMPTY,
            IconName::Store,
            title,
            Some(ids::STORE_EMPTY_HINT),
            hint,
            clear,
            cx,
        )
    }

    // Each card reads its row from the entity while the list lays out, so a frame clones
    // only the visible cards, never the loaded prefix.
    fn cards_grid(&self, cx: &mut Context<Self>) -> AnyElement {
        let card_size = self.config.card;
        let this = cx.entity().downgrade();
        let height = move |width: Pixels| match card_size {
            CardSize::Fixed(height) => height,
            CardSize::Image { text_height } => width * (9. / 16.) + text_height,
        };
        self.grid.render_sized(
            self.feed.items().len(),
            height,
            move |ix, window, cx| match this.upgrade() {
                Some(grid) => StoreGrid::card_cell(&grid, ix, window, cx),
                None => div().into_any_element(),
            },
        )
    }
}

/// A tag chip handler that narrows `page`'s store grid, found by `grid`, to the clicked tag,
/// replacing any tag already set. Holds the page weakly, so a closed page ignores the click.
pub(crate) fn tag_handler<P: 'static>(
    page: WeakEntity<P>,
    grid: fn(&P) -> &Entity<StoreGrid>,
) -> OnTag {
    Rc::new(move |tag: &str, _: &mut Window, cx: &mut App| {
        if let Some(page) = page.upgrade() {
            let grid = grid(page.read(cx)).clone();
            grid.update(cx, |g, cx| g.set_tag(Some(tag.to_owned()), cx));
        }
    })
}

// Whether two search texts are the same query: equal, or both blank, since a blank search is
// no filter. Non-blank text compares exactly, as core matches its spaces literally.
pub(crate) fn same_search(a: &str, b: &str) -> bool {
    a == b || (a.trim().is_empty() && b.trim().is_empty())
}

// The first page of `limit` cards in `sort` order, filtered by `search` unless it is blank,
// by `category` and `tag` when set, and to starred cards when `favorites_only`.
fn query_for(
    sort: StoreSort,
    search: &str,
    category: Option<&str>,
    tag: Option<&str>,
    favorites_only: bool,
    limit: u32,
) -> StoreQuery {
    let mut query = StoreQuery::new(sort, limit).with_favorites_only(favorites_only);
    if !search.trim().is_empty() {
        query = query.with_search(search.to_owned());
    }
    if let Some(category) = category {
        query = query.with_category(category);
    }
    match tag {
        Some(tag) => query.with_tag(tag),
        None => query,
    }
}

impl Render for StoreGrid {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_language(window, cx);
        // v5's `flex flex-col gap-6`: the first card row sits 24 px under the toolbar. The cards
        // scroll with the page, so the grid is as tall as its rows; a state without cards fills
        // the rest of the page instead.
        let cards = self.shows_cards();
        let fill = move |e: Div| if cards { e.flex_none() } else { e.flex_1() };
        v_flex()
            .w_full()
            .map(fill)
            .gap_6()
            .when(!self.config.external_toolbar, |this| {
                this.child(self.header(window, cx))
            })
            .children(self.error_line(cx))
            .child(
                fill(div())
                    .id(ids::STORE_GRID_AREA)
                    .on_hover(
                        cx.listener(|grid, over: &bool, _, cx| grid.set_pointer_over(*over, cx)),
                    )
                    .child(self.body(window, cx)),
            )
            .when(!self.missing.is_empty(), |this| {
                this.child(missing_section(self.config.kind, &self.missing, cx))
            })
    }
}
