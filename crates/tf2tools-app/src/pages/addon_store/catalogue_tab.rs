//! The Add-on Store's GameBanana grid over the synced local catalogue: one section or every
//! one, read in keyset pages from the database as the player scrolls, with search, tag,
//! favorites, sort and category filtering together in SQL.

use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{ActiveTheme as _, IndexPath, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TestSupportExt as _,
    WeakEntity, Window, div, px,
};
use tf2tools_core::{
    AddonCategory, AddonSection, Favorite, GbAddonCard, GbAddonCursor, GbAddonQuery, GbAddonSort,
    GbId, StoreItemId, StoreKind,
};

use super::card::{CardBadge, CardStat, OpenAddon, card_height, gb_addon_card};
use super::gamebanana_tab::{CategoryOption, category_rows, search_placeholder, weapon_rows};
use crate::addon_detail::open_addon_detail;
use crate::addons_sync::{AddonsSync, AddonsSyncEvent, addons_sync};
use crate::favorites::{Favorites, favorite_star, favorites_toggle};
use crate::gb_addon_installs::{GbAddonInstalls, GbAddonOffer};
use crate::i18n::names::addon_section_name;
use crate::i18n::{self, Phrase, tr};
use crate::ids;
use crate::local_messages::describe_store_status;
use crate::mature::MatureAddons;
use crate::pages::common::{
    SkeletonTop, empty_state_card, empty_state_with_action, removable_filter_badge, skeleton_cards,
};
use crate::remote_images::{ImageKey, RemoteImages};
use crate::services::run_blocking;
use crate::store_detail::OnTag;
use crate::store_grid::feed::{
    Feed, FeedItem, Gate, PAGE, REQUERY_INTERVAL, Throttle, anchored_scroll, first_visible, reload,
};
use crate::store_grid::{SEARCH_DEBOUNCE, same_search};
use crate::store_messages::read_failed;
use crate::widgets::card_grid::{CardGrid, SHELL_CHROME_WIDTH, columns_for_store};
use crate::widgets::label_option::LabelOption;
use crate::widgets::labelled;
use crate::widgets::menu_rows::MenuRows;
use crate::widgets::search::search_input;
use crate::widgets::store_error::{error_line, store_error_line};
use crate::widgets::store_header::StoreHeader;
use crate::widgets::sync_banner::addons_sync_banner;

/// The icon an add-on card shows without a thumbnail.
pub const PLACEHOLDER: IconName = IconName::Puzzle;

/// The most columns an add-on grid lays out.
const MAX_COLUMNS: usize = 4;

/// v5 draws eight skeleton cards while a store loads.
const SKELETON_CARDS: usize = 8;

/// Fits "Most downloaded" whole beside the kit's caret and padding, on a 4 px step.
const SORT_WIDTH: f32 = 172.;

/// The sort Select's values, in menu order; `sort_label` names each.
const SORTS: [(&str, GbAddonSort); 3] = [
    ("Most downloaded", GbAddonSort::MostDownloaded),
    ("Newest", GbAddonSort::Newest),
    ("Most liked", GbAddonSort::MostLiked),
];

// The sort Select's label for `sort`, in the player's language.
fn sort_label(sort: GbAddonSort) -> SharedString {
    match sort {
        GbAddonSort::MostDownloaded => tr!("addon_store.sort.most_downloaded"),
        GbAddonSort::MostLiked => tr!("addon_store.sort.most_liked"),
        GbAddonSort::Newest | _ => tr!("addon_store.sort.newest"),
    }
}

// The section Select's rows, "All sections" first, titled in the current language.
fn section_rows() -> Vec<LabelOption> {
    let all = std::iter::once(("all", tr!("addon_store.section.all")));
    let sections = AddonSection::ALL
        .into_iter()
        .map(|section| (section.key(), addon_section_name(section)));
    LabelOption::keyed(ids::ADDON_SECTION, all.chain(sections))
}

// The section Select's row for `section`, "all" for every section.
fn section_value(section: Option<AddonSection>) -> &'static str {
    section.map_or("all", AddonSection::key)
}

// The sort Select's rows, titled in the current language.
fn sort_rows() -> Vec<LabelOption> {
    LabelOption::keyed(
        ids::ADDON_SORT,
        SORTS
            .iter()
            .map(|(value, sort)| (*value, sort_label(*sort))),
    )
}

impl FeedItem for GbAddonCard {
    type Id = GbId;
    type Cursor = GbAddonCursor;

    fn feed_id(&self) -> GbId {
        self.card.id
    }

    fn feed_cursor(&self) -> GbAddonCursor {
        self.cursor.clone()
    }
}

type Categories = Entity<SelectState<MenuRows<CategoryOption>>>;

/// The synced GameBanana add-ons of one section, or of every section with `None`. Pages are
/// read off the UI thread; the grid asks for the next one near its end.
pub struct CatalogueTab {
    section: Option<AddonSection>,
    feed: Feed<GbAddonCard>,
    grid: CardGrid,
    sort: GbAddonSort,
    category: Option<u32>,
    weapon: Option<u32>,
    search: String,
    tag: Option<String>,
    favorites_only: bool,
    /// The section root's children, for the category Select; empty until read.
    categories: Vec<AddonCategory>,
    /// The chosen class's children, for the weapon Select; empty when none is chosen.
    weapons: Vec<AddonCategory>,
    /// How many cards the current query lists; read with page one, `None` until it lands.
    total: Option<u64>,
    /// The sections whose walk has finished, read with each query's page one.
    synced: Vec<AddonSection>,
    /// All's tag handler; `None` narrows this tab to the clicked tag.
    on_tag: Option<OnTag>,
    search_input: Entity<InputState>,
    section_select: Entity<SelectState<MenuRows<LabelOption>>>,
    sort_select: Entity<SelectState<MenuRows<LabelOption>>>,
    category_select: Categories,
    weapon_select: Categories,
    debounce: Option<Task<()>>,
    weapons_task: Option<Task<()>>,
    /// The mature setting the current query uses; no page is read until it is known.
    mature: bool,
    mature_known: bool,
    /// Mature cards the player unblurred; cleared when the setting flips.
    revealed: HashSet<GbId>,
    /// The first page of the current query landed or failed.
    loaded: bool,
    error: Option<Phrase>,
    /// This tab's own `RemoteImages` viewer, so tabs alive together keep separate wants.
    viewer: String,
    visible: Range<usize>,
    hidden: bool,
    /// Limits sync re-reads to one per `REQUERY_INTERVAL`, with one trailing run.
    throttle: Throttle,
    trailing: Option<Task<()>>,
    /// The add-ons sync's last seen `fetched`, so only a new count asks for a re-read.
    sync_fetched: u32,
    /// A re-read is owed for when the tab shows again or the pointer leaves the cards.
    stale: bool,
    pointer_over: bool,
    requeries: usize,
    /// The language the search box and Selects were titled in.
    language: &'static str,
    _subscriptions: Vec<Subscription>,
}

impl CatalogueTab {
    /// Needs the `Services` global and the TF2 state. Reads the section's categories now and
    /// page one once the mature setting is known.
    pub fn new(section: Option<AddonSection>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let viewer = format!("catalogue-tab:{}", cx.entity_id());
        let mature = MatureAddons::global(cx);
        let (mature_known, show_mature) = {
            let m = mature.read(cx);
            (m.known(), m.show())
        };
        // Thumbnails redraw the grid as they land, and the wants go back when the tab goes.
        let mut subscriptions = vec![cx.observe(&mature, Self::mature_changed)];
        if let Some(images) = RemoteImages::global(cx) {
            subscriptions.push(cx.observe(&images, |_, _, cx| cx.notify()));
            let released = viewer.clone();
            subscriptions.push(cx.on_release(move |_, cx| {
                images.update(cx, |images, cx| images.want(&released, Vec::new(), cx));
            }));
        }
        // A star click and a finished install only redraw the cards.
        if let Some(favorites) = Favorites::global(cx) {
            subscriptions.push(cx.observe(&favorites, |_, _, cx| cx.notify()));
        }
        let installs = GbAddonInstalls::global(cx);
        subscriptions.push(cx.observe(&installs, |_, _, cx| cx.notify()));
        let mut grid = CardGrid::store(ids::ADDON_GRID, MAX_COLUMNS);
        let this = cx.entity().downgrade();
        grid.on_visible(move |range, cx| {
            let _ = this.update(cx, |tab, cx| tab.set_visible(range, cx));
        });
        let this = cx.entity().downgrade();
        grid.on_near_end(move |cx| {
            let _ = this.update(cx, |tab, cx| tab.next_page(cx));
        });
        let placeholder = placeholder(section);
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .clean_on_escape()
        });
        // "All sections" is row 0, so a section sits one past its place in `ALL`.
        let row = match section {
            None => Some(0),
            Some(s) => AddonSection::ALL
                .iter()
                .position(|a| *a == s)
                .map(|i| i + 1),
        };
        let section_select = cx.new(|cx| {
            SelectState::new(
                MenuRows::from(section_rows()),
                row.map(|row| IndexPath::default().row(row)),
                window,
                cx,
            )
        });
        let sort_select = cx.new(|cx| {
            SelectState::new(
                MenuRows::from(sort_rows()),
                Some(IndexPath::default()),
                window,
                cx,
            )
        });
        let rows = category_rows(&[]);
        let category_select = cx.new(|cx| {
            SelectState::new(MenuRows::from(rows), Some(IndexPath::default()), window, cx)
        });
        let rows = weapon_rows(&[]);
        let weapon_select = cx.new(|cx| SelectState::new(MenuRows::from(rows), None, window, cx));
        subscriptions.extend([
            cx.subscribe(&search_input, |tab, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    tab.search_typed(text, cx);
                }
            }),
            cx.subscribe_in(
                &section_select,
                window,
                |tab, _, event: &SelectEvent<MenuRows<LabelOption>>, window, cx| {
                    if let SelectEvent::Confirm(Some(value)) = event {
                        tab.set_section(AddonSection::by_key(value), window, cx);
                    }
                },
            ),
            cx.subscribe(
                &sort_select,
                |tab, _, event: &SelectEvent<MenuRows<LabelOption>>, cx| {
                    if let SelectEvent::Confirm(Some(value)) = event
                        && let Some((_, sort)) = SORTS.iter().find(|(v, _)| v == value)
                    {
                        tab.set_sort(*sort, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &category_select,
                window,
                |tab, _, event: &SelectEvent<MenuRows<CategoryOption>>, window, cx| {
                    if let SelectEvent::Confirm(Some(id)) = event {
                        tab.choose_category(*id, window, cx);
                    }
                },
            ),
            cx.subscribe(
                &weapon_select,
                |tab, _, event: &SelectEvent<MenuRows<CategoryOption>>, cx| {
                    if let SelectEvent::Confirm(Some(id)) = event
                        && *id != tab.weapon
                    {
                        tab.weapon = *id;
                        tab.restart(cx);
                    }
                },
            ),
        ]);
        // Each committed page asks for a throttled re-read; the end of a run re-reads at once
        // and refills the categories, which a first launch has none of until the sync stores them.
        if let Some(sync) = addons_sync(cx) {
            subscriptions.push(cx.observe(&sync, |tab, sync, cx| tab.sync_changed(&sync, cx)));
            subscriptions.push(cx.subscribe_in(
                &sync,
                window,
                |tab, _, event: &AddonsSyncEvent, window, cx| {
                    if matches!(event, AddonsSyncEvent::Finished) {
                        tab.requery(cx);
                        if let Some(section) = tab.section {
                            tab.load_categories(section.root_category(), window, cx)
                                .detach();
                        }
                    }
                },
            ));
        }
        let mut tab = Self {
            section,
            feed: Feed::new(),
            grid,
            sort: GbAddonSort::MostDownloaded,
            category: None,
            weapon: None,
            search: String::new(),
            tag: None,
            favorites_only: false,
            categories: Vec::new(),
            weapons: Vec::new(),
            total: None,
            synced: Vec::new(),
            on_tag: None,
            search_input,
            section_select,
            sort_select,
            category_select,
            weapon_select,
            debounce: None,
            weapons_task: None,
            mature: show_mature,
            mature_known,
            revealed: HashSet::new(),
            loaded: false,
            error: None,
            viewer,
            visible: 0..0,
            hidden: false,
            throttle: Throttle::new(REQUERY_INTERVAL),
            trailing: None,
            sync_fetched: 0,
            stale: false,
            pointer_over: false,
            requeries: 0,
            language: i18n::current(),
            _subscriptions: subscriptions,
        };
        if let Some(section) = section {
            tab.load_categories(section.root_category(), window, cx)
                .detach();
        }
        if mature_known {
            tab.next_page(cx);
        }
        tab
    }

    /// Built for All: every section, Most downloaded, never drawn itself; tag chips call
    /// `on_tag` instead of narrowing the tab.
    pub fn for_all(on_tag: OnTag, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut tab = Self::new(None, window, cx);
        tab.on_tag = Some(on_tag);
        tab
    }

    /// Virtualizes the cards against `page`, the scroll handle of the page div this tab sits in.
    pub fn set_page(&mut self, page: ScrollHandle) {
        self.grid.set_page(page);
    }

    /// The section listed; `None` lists every section.
    pub fn section(&self) -> Option<AddonSection> {
        self.section
    }

    /// Lists `section`, or every section on `None`, from the first page. The category and
    /// weapon go with the old section, and the new one's categories are read.
    pub fn set_section(
        &mut self,
        section: Option<AddonSection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if section == self.section {
            return;
        }
        self.section = section;
        self.category = None;
        self.weapon = None;
        self.categories.clear();
        self.weapons.clear();
        self.weapons_task = None;
        let value = section_value(section);
        self.section_select.update(cx, |select, cx| {
            if select.selected_value() != Some(&value) {
                select.set_selected_value(&value, window, cx);
            }
        });
        self.category_select.update(cx, |select, cx| {
            select.set_items(MenuRows::from(category_rows(&[])), window, cx);
            select.set_selected_index(Some(IndexPath::default()), window, cx);
        });
        self.weapon_select.update(cx, |select, cx| {
            select.set_items(MenuRows::from(weapon_rows(&[])), window, cx);
            select.set_selected_index(None, window, cx);
        });
        let placeholder = placeholder(section);
        self.search_input.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx)
        });
        if let Some(section) = section {
            self.load_categories(section.root_category(), window, cx)
                .detach();
        }
        self.restart(cx);
    }

    /// How many cards the current query lists, read with its first page; `None` until then.
    pub fn total(&self) -> Option<u64> {
        self.total
    }

    /// The sections whose walk has finished at least once, read with each first page.
    pub fn synced_sections(&self) -> &[AddonSection] {
        &self.synced
    }

    /// The feed's generation, which moves on with every new query.
    pub fn generation(&self) -> u64 {
        self.feed.generation()
    }

    /// The cards drawn now, whose thumbnails the tab asks for.
    pub fn set_visible(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.visible = range;
        self.want_thumbnails(cx);
    }

    /// The cards read so far for the current query.
    pub fn cards(&self) -> &[GbAddonCard] {
        self.feed.items()
    }

    /// Whether the current query's first page landed, empty or not, or failed.
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// Whether the current query has no rows past the loaded ones.
    pub fn is_end(&self) -> bool {
        self.feed.is_end()
    }

    /// Reads the next page; does nothing at the end or while a read runs.
    pub fn load_more(&mut self, cx: &mut Context<Self>) {
        if !self.feed.is_loading() && !self.feed.is_reloading() {
            self.next_page(cx);
        }
    }

    /// The order the catalogue is listed in.
    pub fn sort(&self) -> GbAddonSort {
        self.sort
    }

    /// Lists in `sort` order from the first page; the same sort changes nothing.
    pub fn set_sort(&mut self, sort: GbAddonSort, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.sort, sort) != sort {
            self.restart(cx);
        }
    }

    /// The section root's synced children, HUDs and crosshairs left out; empty until read
    /// and for every section at once.
    pub fn categories(&self) -> &[AddonCategory] {
        &self.categories
    }

    /// The chosen class's synced children; empty when none is chosen.
    pub fn weapons(&self) -> &[AddonCategory] {
        &self.weapons
    }

    /// The chosen category; `None` lists the whole section.
    pub fn category(&self) -> Option<u32> {
        self.category
    }

    /// The chosen weapon of a Skins class, which narrows the listing past the category.
    pub fn weapon(&self) -> Option<u32> {
        self.weapon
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

    /// The tag the listing is narrowed to, if any.
    pub fn tag(&self) -> Option<&str> {
        self.tag.as_deref()
    }

    /// Narrows the listing to one exact tag, or lists every card again on `None`; a blank tag
    /// counts as none.
    pub fn set_tag(&mut self, tag: Option<String>, cx: &mut Context<Self>) {
        let tag = tag.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty());
        if tag != self.tag {
            self.tag = tag;
            self.restart(cx);
        }
    }

    /// Whether the grid lists only the player's starred add-ons.
    pub fn favorites_only(&self) -> bool {
        self.favorites_only
    }

    /// Lists only the starred add-ons, or every one again, from the first page.
    pub fn set_favorites_only(&mut self, on: bool, cx: &mut Context<Self>) {
        if on != std::mem::replace(&mut self.favorites_only, on) {
            self.restart(cx);
        }
    }

    /// The last failed read in player words, until a page lands.
    pub fn error(&self) -> Option<SharedString> {
        self.error.as_ref().map(Phrase::text)
    }

    /// Clears the failure and reads the failed page again.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.next_page(cx);
        cx.notify();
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
    /// shown again, it rearms the grid's hooks and re-reads once if the sync committed meanwhile.
    pub fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if hidden == std::mem::replace(&mut self.hidden, hidden) {
            return;
        }
        if hidden {
            // An undrawn grid never reports the pointer leaving, so hiding releases the hold.
            self.pointer_over = false;
            self.stale |= self.trailing.take().is_some();
            if let Some(images) = RemoteImages::global(cx) {
                images.update(cx, |images, cx| images.want(&self.viewer, Vec::new(), cx));
            }
            return;
        }
        self.grid.rearm();
        if !self.holds_requeries() && std::mem::take(&mut self.stale) {
            self.requery(cx);
        }
        cx.notify();
    }

    /// How many sync re-reads have landed, for tests.
    pub fn requeries(&self) -> usize {
        self.requeries
    }

    /// Whether the pointer rests on the drawn cards, holding a sync's re-reads.
    pub fn pointer_over(&self) -> bool {
        self.pointer_over
    }

    /// Notes the pointer entering or leaving the drawn cards. While it is over them a sync's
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

    /// The store search box.
    pub fn search_input(&self) -> &Entity<InputState> {
        &self.search_input
    }

    // The first known value reads page one; a later flip relists with or without mature items.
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

    // A new category drops the weapon; a Skins class also reads its weapons.
    fn choose_category(&mut self, id: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        if id == self.category {
            return;
        }
        self.category = id;
        self.weapon = None;
        self.weapons.clear();
        self.weapons_task = id
            .filter(|id| {
                self.section
                    .is_some_and(|s| s.weapon_parents().contains(id))
            })
            .map(|class| self.load_categories(class, window, cx));
        self.restart(cx);
    }

    // Reads `parent`'s synced children off the UI thread. They fill the category Select for
    // the section root and the weapon Select for a class; a failure leaves it at "All".
    fn load_categories(
        &self,
        parent: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let reading = run_blocking(cx, move |s| {
            s.store
                .gb_addon_categories(parent)
                .map_err(|e| describe_store_status(&e).into_op(tr!("messages.action.load_addons")))
        });
        cx.spawn_in(window, async move |tab, cx| {
            let children = match reading.await {
                Ok(children) => children,
                Err(err) => {
                    tracing::warn!(parent, %err, "could not read the add-on categories");
                    return;
                }
            };
            let _ = tab.update_in(cx, |tab, window, cx| {
                tab.categories_loaded(parent, children, window, cx)
            });
        })
    }

    fn categories_loaded(
        &mut self,
        parent: u32,
        children: Vec<AddonCategory>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.section.is_some_and(|s| s.root_category() == parent) {
            let rows = category_rows(&children);
            self.category_select.update(cx, |select, cx| {
                select.set_items(MenuRows::from(rows), window, cx)
            });
            self.categories = children;
        } else if self.category == Some(parent) {
            let rows = weapon_rows(&children);
            self.weapon_select.update(cx, |select, cx| {
                select.set_items(MenuRows::from(rows), window, cx);
                select.set_selected_index(None, window, cx);
            });
            self.weapons = children;
        }
        cx.notify();
    }

    // A new query from the first page, the grid rearmed and scrolled to the top since new
    // cards may land on the range and count its hooks last fired for.
    fn restart(&mut self, cx: &mut Context<Self>) {
        self.feed.reset();
        self.loaded = false;
        self.total = None;
        self.error = None;
        self.grid.rearm();
        self.grid.reset_scroll();
        self.visible = 0..0;
        self.next_page(cx);
        cx.notify();
    }

    // The section in the tab's order, narrowed to the weapon or else the category, with every
    // filter applied together.
    fn query(&self) -> GbAddonQuery {
        let query = GbAddonQuery::new(self.sort, PAGE)
            .with_section(self.section)
            .with_category(self.weapon.or(self.category))
            .with_search(self.search.clone())
            .with_mature(self.mature)
            .with_favorites_only(self.favorites_only);
        match &self.tag {
            Some(tag) => query.with_tag(tag.clone()),
            None => query,
        }
    }

    // Reads the page after the last card on a pool thread; a page of an older query is dropped.
    fn next_page(&mut self, cx: &mut Context<Self>) {
        if !self.mature_known {
            return;
        }
        let Some((after, generation)) = self.feed.next_page() else {
            return;
        };
        let first = after.is_none();
        let query = match after {
            Some(cursor) => self.query().with_after(cursor),
            None => self.query(),
        };
        // Page one brings the query's count and the synced sections from the same read, so the
        // header never counts another query.
        let reading = run_blocking(cx, move |s| {
            let read = || {
                let page = s.store.gb_addon_cards(&query)?;
                let header = if first {
                    let total = s.store.gb_addon_count(&query)?;
                    Some((total, s.store.gb_addon_sections_synced()?))
                } else {
                    None
                };
                Ok((page, header))
            };
            read()
                .map_err(|e| describe_store_status(&e).into_op(tr!("messages.action.load_addons")))
        });
        cx.spawn(async move |tab, cx| {
            let page = reading.await;
            let _ = tab.update(cx, |tab, cx| {
                match page {
                    Ok((page, header)) => {
                        // Only an empty page ends the feed, since the reader can drop rows
                        // inside a page; a short one reads on at once to find out.
                        let short = !page.is_empty() && page.len() < PAGE as usize;
                        if tab.feed.page_loaded(generation, page) {
                            if let Some((total, synced)) = header {
                                tab.total = Some(total);
                                tab.synced = synced;
                            }
                            tab.loaded = true;
                            tab.error = None;
                            tab.want_thumbnails(cx);
                            tab.after_landing(short, cx);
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

    // Runs what waited on a landed page or reload: a held-back re-read, then a near-end the
    // in-flight request swallowed or a short page's follow-up.
    fn after_landing(&mut self, short: bool, cx: &mut Context<Self>) {
        if self.feed.take_reload_wanted() {
            self.start_reload(cx);
        }
        if self.feed.take_more_wanted() || short {
            self.next_page(cx);
        }
    }

    // A tick of the add-ons sync: repaints the banner, and a new nonzero `fetched` asks the
    // throttle for a re-read.
    fn sync_changed(&mut self, sync: &Entity<AddonsSync>, cx: &mut Context<Self>) {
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

    // Whether a sync's re-read must wait: the tab is away, or the player looks at its cards.
    // An empty grid has nothing to move, so it fills as rows arrive.
    fn holds_requeries(&self) -> bool {
        self.hidden || (self.pointer_over && !self.feed.items().is_empty())
    }

    // A re-read now, marking the throttle's run; a held tab only notes that one is owed.
    fn requery(&mut self, cx: &mut Context<Self>) {
        if self.holds_requeries() {
            self.stale = true;
            return;
        }
        self.trailing = None;
        self.throttle.ran(cx.background_executor().now());
        self.start_reload(cx);
    }

    // Re-reads the loaded prefix from the top off the UI thread, paging on until the first
    // visible card is back in it, then swaps it in with that card kept in place on screen. The
    // count and the synced sections are read again with it, as a first page reads them.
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
            let read = || {
                let (items, end) = reload(loaded, anchor.as_ref(), |after, limit| {
                    let mut page = query.clone();
                    page.limit = limit;
                    let page = match after {
                        Some(cursor) => page.with_after(cursor),
                        None => page,
                    };
                    s.store.gb_addon_cards(&page)
                })?;
                let total = s.store.gb_addon_count(&query)?;
                Ok((items, end, total, s.store.gb_addon_sections_synced()?))
            };
            read()
                .map_err(|e| describe_store_status(&e).into_op(tr!("messages.action.load_addons")))
        });
        cx.spawn(async move |tab, cx| {
            let reloaded = reading.await;
            let _ = tab.update(cx, |tab, cx| {
                tab.requeries += 1;
                let mut short = false;
                match reloaded {
                    Ok((items, end, total, synced)) => {
                        short = !end && items.len() < loaded.max(PAGE as usize);
                        if tab.apply_reload(generation, items, end, cx) {
                            tab.total = Some(total);
                            tab.synced = synced;
                        }
                    }
                    Err(_) => tab.feed.reload_failed(generation),
                }
                if generation == tab.feed.generation() {
                    tab.after_landing(short, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    // Swaps a reload of the current query in, scrolled so the first visible card stays put;
    // false for an older query's.
    fn apply_reload(
        &mut self,
        generation: u64,
        items: Vec<GbAddonCard>,
        end: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if generation != self.feed.generation() {
            return false;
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
        true
    }

    // The index of the first card of the first visible row, once the grid has laid out.
    fn first_visible_index(&self) -> Option<usize> {
        let scroll_y = f32::from(self.grid.scrolled_past_top());
        self.grid.row_height().and_then(|row_height| {
            first_visible(scroll_y, f32::from(row_height), self.grid.columns())
        })
    }

    // Whether the chosen section, or with every section listed any section, has yet to finish
    // a walk, so an unfiltered empty grid means not synced rather than no add-ons.
    fn unsynced(&self) -> bool {
        let unfiltered = self.search.trim().is_empty()
            && self.tag.is_none()
            && self.category.is_none()
            && self.weapon.is_none()
            && !self.favorites_only;
        let synced = match self.section {
            Some(section) => self.synced.contains(&section),
            None => !self.synced.is_empty(),
        };
        unfiltered && !synced
    }

    // A mature card stays blurred until the player reveals it.
    fn blurred(&self, card: &GbAddonCard) -> bool {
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

    // The tab is kept with the Add-on Store, so a language switched meanwhile retitles the
    // search box and the Selects here; each Select keeps its chosen value.
    fn follow_language(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.language == i18n::current() {
            return;
        }
        self.language = i18n::current();
        let placeholder = placeholder(self.section);
        self.search_input.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx)
        });
        self.section_select.update(cx, |select, cx| {
            select.set_items(MenuRows::from(section_rows()), window, cx)
        });
        self.sort_select.update(cx, |select, cx| {
            select.set_items(MenuRows::from(sort_rows()), window, cx)
        });
        let rows = category_rows(&self.categories);
        self.category_select.update(cx, |select, cx| {
            select.set_items(MenuRows::from(rows), window, cx)
        });
        let rows = weapon_rows(&self.weapons);
        self.weapon_select.update(cx, |select, cx| {
            select.set_items(MenuRows::from(rows), window, cx)
        });
    }

    // While a tag filters the tab, "Tag: <name>" after Favorites, capped at 240 px; a click
    // clears the tag.
    fn tag_chip(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tag = self.tag.as_deref()?;
        let chip = removable_filter_badge(
            ids::store_tag_filter(StoreKind::Addons),
            tr!("store_grid.tag", tag = tag),
            window,
            cx,
        )
        .max_w(px(240.))
        .cursor_pointer()
        .on_click(cx.listener(|tab, _, _, cx| tab.set_tag(None, cx)));
        Some(chip.into_any_element())
    }

    // The shared store header: the banner, then search, Favorites and the tag chip, then the
    // section, the category Select with a section chosen and the weapon Select once a class
    // has weapons (so it never opens empty), with Sort at the right.
    fn toolbar(&self, window: &mut Window, cx: &mut Context<Self>) -> StoreHeader {
        let muted = cx.theme().muted_foreground;
        let select = |id: &'static str, width: f32, state: AnyElement| {
            div().id(id).test_support().w(px(width)).child(state)
        };
        let label = |id: &'static str, text: SharedString| {
            labelled(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(muted),
                id,
                text,
            )
        };
        let key = self.section.map_or("all", AddonSection::key);
        let search = div()
            .id(ids::ADDON_SEARCH)
            .test_support()
            .w_full()
            .child(search_input(&self.search_input, ids::ADDON_SEARCH_CLEAR, muted, cx).h_9());
        let favorites = favorites_toggle(ids::addon_favorites_filter(key), self.favorites_only)
            .on_click(cx.listener(|tab, _, _, cx| tab.set_favorites_only(!tab.favorites_only, cx)));
        let section = h_flex()
            .gap_2()
            .items_center()
            .child(label(
                ids::ADDON_SECTION_LABEL,
                tr!("addon_store.section.title"),
            ))
            .child(select(
                ids::ADDON_SECTION,
                192.,
                Select::new(&self.section_select).h_9().into_any_element(),
            ));
        let sort = h_flex()
            .gap_2()
            .items_center()
            .child(label(ids::ADDON_SORT_LABEL, tr!("maps.sort.title")))
            .child(select(
                ids::ADDON_SORT,
                SORT_WIDTH,
                Select::new(&self.sort_select).h_9().into_any_element(),
            ));
        let mut header = StoreHeader::new()
            .banner(addons_sync_banner(!self.feed.items().is_empty(), cx))
            .search(search)
            .favorites(favorites)
            .filter(section)
            .sort(sort);
        if let Some(chip) = self.tag_chip(window, cx) {
            header = header.chip(chip);
        }
        if self.section.is_some() {
            header = header.filter(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(label(
                        ids::ADDON_CATEGORY_LABEL,
                        tr!("addon_store.category.title"),
                    ))
                    .child(select(
                        ids::ADDON_CATEGORY,
                        192.,
                        Select::new(&self.category_select).h_9().into_any_element(),
                    )),
            );
        }
        if !self.weapons.is_empty() {
            header = header.filter(select(
                ids::ADDON_WEAPON,
                192.,
                Select::new(&self.weapon_select)
                    .h_9()
                    .placeholder(tr!("addon_store.category.all_weapons"))
                    .into_any_element(),
            ));
        }
        header
    }

    // Cards fill the grid; before the first card, a pending first page shows skeletons. An
    // ended query with none says why: a section not synced yet (nothing under a running sync's
    // banner, or its failure with Retry), no starred add-on, a tag with a Clear button, or the
    // filters.
    fn body(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        // The cards scroll with the page, so the grid is as tall as its rows.
        if !self.feed.items().is_empty() {
            return Some(
                div()
                    .id(ids::ADDON_GRID_AREA)
                    .flex_none()
                    .on_hover(
                        cx.listener(|tab, over: &bool, _, cx| tab.set_pointer_over(*over, cx)),
                    )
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
                ids::ADDON_LOADING,
                tr!("store_grid.loading"),
                SKELETON_CARDS,
                columns,
                SkeletonTop::Image,
                cx,
            ));
        }
        if self.error.is_some() || !self.feed.is_end() {
            return None;
        }
        if self.unsynced() {
            let sync = addons_sync(cx);
            if sync.as_ref().is_some_and(|s| s.read(cx).is_running()) {
                return None;
            }
            if let Some(message) = sync.as_ref().and_then(|s| s.read(cx).error()) {
                let on_retry = |_: &mut Window, cx: &mut App| start_addons_sync(cx);
                return Some(
                    error_line(
                        ids::ADDON_SYNC_ERROR,
                        ids::ADDON_SYNC_RETRY,
                        message,
                        on_retry,
                        cx,
                    )
                    .into_any_element(),
                );
            }
            let button = sync.map(|_| {
                Button::new(ids::ADDON_SYNC)
                    .outline()
                    .label(tr!("widgets.store_error.load"))
                    .on_click(|_, _, cx| start_addons_sync(cx))
                    .into_any_element()
            });
            return Some(empty_state_with_action(
                ids::ADDON_EMPTY,
                IconName::Store,
                tr!("widgets.store_error.not_loaded"),
                Some(ids::STORE_EMPTY_HINT),
                tr!("addon_store.hint.sync"),
                button,
                cx,
            ));
        }
        if self.favorites_only
            && Favorites::global(cx).is_some_and(|favorites| {
                // Starred maps are Addons favorites too, and none of them is listed here.
                let is_addon = |f: &Favorite| f.section().is_some_and(|s| s != AddonSection::MAPS);
                favorites
                    .read(cx)
                    .none_matching(StoreKind::Addons, is_addon)
            })
        {
            return Some(empty_state_card(
                ids::ADDON_EMPTY,
                IconName::Store,
                tr!("store_grid.favorites.empty"),
                Some(ids::STORE_EMPTY_HINT),
                tr!("store_grid.favorites.empty_hint"),
                cx,
            ));
        }
        if self.tag.is_some() {
            let clear = Button::new(ids::STORE_EMPTY_CLEAR)
                .ghost()
                .icon(IconName::X)
                .label(tr!("store_grid.clear_tag"))
                .on_click(cx.listener(|tab, _, _, cx| tab.set_tag(None, cx)));
            return Some(empty_state_with_action(
                ids::ADDON_EMPTY,
                IconName::Store,
                tr!("addon_store.empty_tag"),
                Some(ids::STORE_EMPTY_HINT),
                tr!("store_grid.hint.filters"),
                Some(clear.into_any_element()),
                cx,
            ));
        }
        let hint = if self.search.trim().is_empty() {
            tr!("addon_store.hint.category")
        } else {
            tr!("addon_store.hint.search")
        };
        Some(empty_state_card(
            ids::ADDON_EMPTY,
            IconName::Store,
            tr!("addon_store.empty"),
            Some(ids::STORE_EMPTY_HINT),
            hint,
            cx,
        ))
    }

    // Each card reads its row from the entity while the list lays out, so a frame clones only
    // the drawn cards.
    fn cards_grid(&self, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        self.grid.render_sized(
            self.feed.items().len(),
            |w| card_height(w, true),
            move |ix, window, cx| match this.upgrade() {
                Some(tab) => Self::card_cell(&tab, ix, window, cx),
                None => div().into_any_element(),
            },
        )
    }

    /// Card `ix` of `this`, drawn under its own section since that differs per card with every
    /// section listed; an empty cell past the loaded cards. All draws its cells through this.
    pub fn card_cell(
        this: &Entity<Self>,
        ix: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let card = {
            let tab = this.read(cx);
            tab.feed.items().get(ix).map(|card| {
                // The card's number is the one the grid is sorted by. Each section ranks its
                // own items, so a grid of every section names the section beside the rank.
                let stat = match tab.sort {
                    GbAddonSort::MostDownloaded => CardStat::DownloadRank {
                        within: tab
                            .section
                            .is_none()
                            .then(|| addon_section_name(card.section)),
                    },
                    GbAddonSort::Newest | GbAddonSort::MostLiked | _ => CardStat::Likes,
                };
                let on_tag = tab.on_tag.clone();
                let blurred = tab.blurred(card);
                (card.card.clone(), card.section, blurred, on_tag, stat)
            })
        };
        let Some((card, section, blurred, on_tag, stat)) = card else {
            return div().into_any_element();
        };
        let weak = this.downgrade();
        let image = card.thumbnail_url.as_deref().and_then(|url| {
            let key = if blurred {
                ImageKey::card_blurred(url)
            } else {
                ImageKey::card(url)
            };
            RemoteImages::global(cx).map(|images| images.read(cx).image(&key))
        });
        let id = card.id;
        let installs = GbAddonInstalls::global(cx);
        let badge = CardBadge::of_offer(GbAddonOffer::of(installs.read(cx).entry(id)));
        let opened = card.clone();
        let on_tag = on_tag.unwrap_or_else(|| tag_handler(weak.clone()));
        let detail_tag = Rc::clone(&on_tag);
        let open: OpenAddon = Rc::new(move |window, cx: &mut App| {
            let on_tag = Some(Rc::clone(&detail_tag));
            open_addon_detail(section, &opened, on_tag, window, cx);
        });
        let reveal = blurred.then(|| -> OpenAddon {
            Rc::new(move |_, cx: &mut App| {
                let _ = weak.update(cx, |tab, cx| tab.reveal(id, cx));
            })
        });
        let star = favorite_star(
            ids::store_favorite(StoreKind::Addons, &StoreItemId::GameBanana(id)),
            Favorite::gb_addon(
                section,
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
            section.key(),
            &card,
            image,
            PLACEHOLDER,
            stat,
            badge,
            open,
            reveal,
            Some(star),
            Some(on_tag),
            window,
            cx,
        )
    }
}

// The search box's placeholder: the section's own, or "Search items..." for every section.
fn placeholder(section: Option<AddonSection>) -> SharedString {
    section.map_or_else(|| tr!("addon_store.search.items"), search_placeholder)
}

// Starts an add-ons sync that is not forced; a no-op without the app's sync or while one runs.
pub(super) fn start_addons_sync(cx: &mut App) {
    if let Some(sync) = addons_sync(cx) {
        sync.update(cx, |sync, cx| sync.start(false, cx));
    }
}

// A tag chip handler that narrows `tab` to the clicked tag; a dropped tab ignores the click.
fn tag_handler(tab: WeakEntity<CatalogueTab>) -> OnTag {
    Rc::new(move |tag: &str, _: &mut Window, cx: &mut App| {
        let _ = tab.update(cx, |tab, cx| tab.set_tag(Some(tag.to_owned()), cx));
    })
}

impl Render for CatalogueTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_language(window, cx);
        let toolbar = self.toolbar(window, cx);
        // A failed read's message sits above the grid, or alone before the first card.
        let error = self.error.as_ref().map(Phrase::text).map(|message| {
            let this = cx.entity().downgrade();
            store_error_line(
                message,
                move |_, cx| {
                    let _ = this.update(cx, |tab, cx| tab.retry(cx));
                },
                cx,
            )
        });
        // The tab grows to fit its toolbar and the grid or the empty card; the Add-on Store
        // page scrolls it, the cards included.
        v_flex()
            .w_full()
            .flex_1()
            .gap_6()
            .child(toolbar)
            .children(error)
            .children(self.body(window, cx))
    }
}
