//! One GameBanana section of the Add-on Store: a grid that streams cards from
//! `AddonCatalog::step`, one step at a time, as the player scrolls.

use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::select::{Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::{ActiveTheme as _, IndexPath, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TestSupportExt as _,
    WeakEntity, Window, div, point, px,
};
use tf2tools_core::{
    AddonCard, AddonCategory, AddonCursor, AddonListings, AddonQuery, AddonSection, AddonSort,
    AddonStep, BrowseError, Favorite, GbId, STEP_CARDS, StoreItemId, StoreKind,
};

use super::card::{CardBadge, OpenAddon, card_height, gb_addon_card};
use crate::addon_detail::open_addon_detail;
use crate::addon_feed::{AddonFeed, Keyed, StepAfter};
use crate::favorites::{Favorites, favorite_star, favorites_toggle};
use crate::gb_addon_installs::{GbAddonInstalls, GbAddonOffer};
use crate::i18n::{self, Phrase, tr};
use crate::ids;
use crate::mature::MatureAddons;
use crate::pages::common::{
    SkeletonTop, empty_state_card, empty_state_with_action, removable_filter_badge, skeleton_cards,
};
use crate::remote_images::{ImageKey, RemoteImages};
use crate::services::Services;
use crate::store_detail::OnTag;
use crate::store_grid::SEARCH_DEBOUNCE;
use crate::store_messages::{addons_stopped_phrase, browse_phrase};
use crate::tokio_bridge;
use crate::widgets::card_grid::{CardGrid, SHELL_CHROME_WIDTH, columns_for_store};
use crate::widgets::label_option::LabelOption;
use crate::widgets::labelled;
use crate::widgets::search::search_input;
use crate::widgets::store_error::store_error_line;

/// The most columns an add-on grid lays out.
const MAX_COLUMNS: usize = 4;

/// v5 draws eight skeleton cards while a store loads.
const SKELETON_CARDS: usize = 8;

/// Fits "Most downloaded" whole beside the kit's caret and padding, on a 4 px step.
const SORT_WIDTH: f32 = 172.;

/// The search box's placeholder for `section`, naming it as its tab does ("Search GUIs..."),
/// in the player's language.
pub fn search_placeholder(section: AddonSection) -> SharedString {
    match section.key() {
        "skins" => tr!("addon_store.search.skins"),
        "effects" => tr!("addon_store.search.effects"),
        "guis" => tr!("addon_store.search.guis"),
        "textures" => tr!("addon_store.search.textures"),
        "gamefiles" => tr!("addon_store.search.gamefiles"),
        "maps" => tr!("maps.search"),
        _ => tr!("addon_store.search.items"),
    }
}

/// The sort Select's values, in menu order; `sort_label` names each.
const SORTS: [(&str, AddonSort); 2] = [
    ("Most downloaded", AddonSort::MostDownloaded),
    ("Newest", AddonSort::Newest),
];

// The sort Select's label for `sort`, in the player's language.
fn sort_label(sort: AddonSort) -> SharedString {
    match sort {
        AddonSort::MostDownloaded => tr!("addon_store.sort.most_downloaded"),
        AddonSort::Newest => tr!("addon_store.sort.newest"),
        // AddonSort is non_exhaustive; a sort added later reads as Newest until it gets a key.
        _ => tr!("addon_store.sort.newest"),
    }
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

type Labels = Entity<SelectState<Vec<LabelOption>>>;
type Categories = Entity<SelectState<Vec<CategoryOption>>>;

/// A subcategory Select row; `None` is the "All" row that lists the whole parent.
#[derive(Debug, Clone)]
pub struct CategoryOption {
    value: Option<u32>,
    title: SharedString,
    id: ElementId,
}

impl CategoryOption {
    /// A row titled `title` for `value`, keyed under `select` by its id ("all" for None).
    pub fn new(select: &str, value: Option<u32>, title: impl Into<SharedString>) -> Self {
        CategoryOption {
            value,
            title: title.into(),
            id: ids::select_option(select, &value.map_or("all".into(), |i| i.to_string())),
        }
    }

    // "All" first, titled `all`, then `children`.
    fn rows(select: &str, all: SharedString, children: &[AddonCategory]) -> Vec<CategoryOption> {
        std::iter::once(Self::new(select, None, all))
            .chain(
                children
                    .iter()
                    .map(|c| Self::new(select, Some(c.id()), c.name().to_owned())),
            )
            .collect()
    }
}

// Kit rows carry no test id, so each row draws its own for headless clicks and the pilot.
impl SelectItem for CategoryOption {
    type Value = Option<u32>;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
            .id(self.id.clone())
            .aria_label(self.title.clone())
            .test_support()
            .child(self.title.clone())
    }

    fn value(&self) -> &Option<u32> {
        &self.value
    }
}

// The subcategory Select's rows: "All" in the current language, then `children`.
pub(crate) fn category_rows(children: &[AddonCategory]) -> Vec<CategoryOption> {
    CategoryOption::rows(
        ids::ADDON_CATEGORY,
        tr!("addon_store.category.all"),
        children,
    )
}

// The weapon Select's rows: "All weapons" in the current language, then `children`.
pub(crate) fn weapon_rows(children: &[AddonCategory]) -> Vec<CategoryOption> {
    CategoryOption::rows(
        ids::ADDON_WEAPON,
        tr!("addon_store.category.all_weapons"),
        children,
    )
}

/// The GB add-on favorites of `section` as cards: newest first, `search` matched
/// case-insensitively against name or author, mature ones only when `show_mature`.
pub fn favorite_cards(
    favorites: &[Favorite],
    section: AddonSection,
    search: &str,
    show_mature: bool,
) -> Vec<AddonCard> {
    let needle = search.trim().to_lowercase();
    let mut kept: Vec<&Favorite> = favorites
        .iter()
        .filter(|f| f.section() == Some(section) && (show_mature || !f.mature()))
        .filter(|f| {
            needle.is_empty()
                || f.name().to_lowercase().contains(&needle)
                || f.author().to_lowercase().contains(&needle)
        })
        .collect();
    kept.sort_by_key(|f| std::cmp::Reverse(f.added_at()));
    kept.into_iter().filter_map(Favorite::addon_card).collect()
}

impl Keyed for AddonCard {
    type Key = GbId;

    fn key(&self) -> GbId {
        self.id
    }
}

/// A GameBanana section's grid. Each step runs on the tokio bridge and streams its cards back
/// through a channel as pages land; the grid asks for the next step near its end.
pub struct AddonTab {
    section: AddonSection,
    feed: AddonFeed<AddonCard, AddonCursor>,
    grid: CardGrid,
    sort: AddonSort,
    category: Option<u32>,
    weapon: Option<u32>,
    search: String,
    /// The root's children, for the subcategory Select; empty until they arrive.
    categories: Vec<AddonCategory>,
    /// The chosen class's children, for the weapon Select; empty until they arrive.
    weapons: Vec<AddonCategory>,
    search_input: Entity<InputState>,
    sort_select: Labels,
    category_select: Categories,
    weapon_select: Categories,
    debounce: Option<Task<()>>,
    categories_task: Option<Task<()>>,
    weapons_task: Option<Task<()>>,
    /// The mature setting the current query uses; no step runs until it is known.
    mature: bool,
    mature_known: bool,
    /// Mature cards the player unblurred; cleared when the setting flips.
    revealed: HashSet<GbId>,
    error: Option<Phrase>,
    step_task: Option<Task<()>>,
    /// This tab's own `RemoteImages` viewer, so tabs alive together keep separate wants.
    viewer: String,
    visible: Range<usize>,
    hidden: bool,
    /// The language the search box and Selects were titled in.
    language: &'static str,
    /// While on, the grid shows `favorite_view` and no listing step runs.
    favorites_only: bool,
    /// The starred cards, rebuilt only on a query change so an unstarred one stays until then.
    favorite_view: Vec<AddonCard>,
    /// The one tag the listing keeps cards by; Favorites and a tag switch each other off.
    tag: Option<String>,
    /// Each plain query's last listing from an earlier visit, kept on disk.
    listings: AddonListings,
    /// The stored listing the grid shows until the query's first step finishes fresh.
    stored: Vec<AddonCard>,
    /// Whether the current query's first step finished, so the stored listing is done with.
    refreshed: bool,
    stored_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl AddonTab {
    /// Needs the `Services` global. Starts the first step once the mature setting is known.
    pub fn new(section: AddonSection, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let viewer = format!("addon-tab:{}", cx.entity_id());
        let mature = MatureAddons::global(cx);
        let (mature_known, show_mature) = {
            let m = mature.read(cx);
            (m.known(), m.show())
        };
        // Thumbnails redraw the grid as they land, and the wants go back when the tab goes.
        let mut subscriptions = Vec::new();
        if let Some(images) = RemoteImages::global(cx) {
            subscriptions.push(cx.observe(&images, |_, _, cx| cx.notify()));
            let released = viewer.clone();
            subscriptions.push(cx.on_release(move |_, cx| {
                images.update(cx, |images, cx| images.want(&released, Vec::new(), cx));
            }));
        }
        let mut grid = CardGrid::store(ids::ADDON_GRID, MAX_COLUMNS);
        let this = cx.entity().downgrade();
        grid.on_visible(move |range, cx| {
            let _ = this.update(cx, |tab, cx| tab.visible_changed(range, cx));
        });
        let this = cx.entity().downgrade();
        grid.on_near_end(move |cx| {
            let _ = this.update(cx, |tab, cx| tab.next_step(cx));
        });
        let placeholder = search_placeholder(section);
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .clean_on_escape()
        });
        let sort_select =
            cx.new(|cx| SelectState::new(sort_rows(), Some(IndexPath::default()), window, cx));
        let rows = category_rows(&[]);
        let category_select =
            cx.new(|cx| SelectState::new(rows, Some(IndexPath::default()), window, cx));
        let rows = weapon_rows(&[]);
        let weapon_select = cx.new(|cx| SelectState::new(rows, None, window, cx));
        // A star click only redraws; the Favorites view keeps its cards until rebuilt.
        if let Some(favorites) = Favorites::global(cx) {
            subscriptions.push(cx.observe(&favorites, |_, _, cx| cx.notify()));
        }
        // A finished install changes the cards' badges.
        let installs = GbAddonInstalls::global(cx);
        subscriptions.extend([
            cx.observe(&installs, |_, _, cx| cx.notify()),
            cx.observe(&mature, Self::mature_changed),
            cx.subscribe(&search_input, |tab, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    tab.search_typed(text, cx);
                }
            }),
            cx.subscribe(
                &sort_select,
                |tab, _, event: &SelectEvent<Vec<LabelOption>>, cx| {
                    if let SelectEvent::Confirm(Some(label)) = event
                        && let Some((_, sort)) = SORTS.iter().find(|(l, _)| l == label)
                    {
                        tab.set_sort(*sort, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &category_select,
                window,
                |tab, _, event: &SelectEvent<Vec<CategoryOption>>, window, cx| {
                    if let SelectEvent::Confirm(Some(id)) = event {
                        tab.choose_category(*id, window, cx);
                    }
                },
            ),
            cx.subscribe(
                &weapon_select,
                |tab, _, event: &SelectEvent<Vec<CategoryOption>>, cx| {
                    if let SelectEvent::Confirm(Some(id)) = event {
                        tab.choose_weapon(*id, cx);
                    }
                },
            ),
        ]);
        let mut tab = Self {
            section,
            feed: AddonFeed::new(AddonCursor::START),
            grid,
            sort: AddonSort::MostDownloaded,
            category: None,
            weapon: None,
            search: String::new(),
            categories: Vec::new(),
            weapons: Vec::new(),
            search_input,
            sort_select,
            category_select,
            weapon_select,
            debounce: None,
            categories_task: None,
            weapons_task: None,
            mature: show_mature,
            mature_known,
            revealed: HashSet::new(),
            error: None,
            step_task: None,
            viewer,
            visible: 0..0,
            hidden: false,
            language: i18n::current(),
            favorites_only: false,
            favorite_view: Vec::new(),
            tag: None,
            listings: AddonListings::new(cx.global::<Services>().data.addon_listing_dir()),
            stored: Vec::new(),
            refreshed: false,
            stored_task: None,
            _subscriptions: subscriptions,
        };
        tab.categories_task = Some(tab.load_categories(section.root_category(), window, cx));
        tab.restart(cx);
        tab
    }

    /// The store search box.
    pub fn search_input(&self) -> &Entity<InputState> {
        &self.search_input
    }

    /// The order the tab lists the section in.
    pub fn sort(&self) -> AddonSort {
        self.sort
    }

    /// Lists the section in `sort` order from the first page; the same sort changes nothing.
    pub fn set_sort(&mut self, sort: AddonSort, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.sort, sort) != sort {
            self.restart(cx);
        }
    }

    /// The root's children, excluded ones removed; empty until they arrive.
    pub fn categories(&self) -> &[AddonCategory] {
        &self.categories
    }

    /// The chosen class's children; empty when none is chosen.
    pub fn weapons(&self) -> &[AddonCategory] {
        &self.weapons
    }

    /// The chosen subcategory; `None` lists the whole section.
    pub fn category(&self) -> Option<u32> {
        self.category
    }

    /// The chosen weapon of a Skins class, which narrows the listing past the subcategory.
    pub fn weapon(&self) -> Option<u32> {
        self.weapon
    }

    /// The search the tab queries, once typing has paused.
    pub fn search(&self) -> &str {
        &self.search
    }

    /// Searches for `text` once typing pauses for `SEARCH_DEBOUNCE`; a newer keystroke replaces
    /// the pending one, and text that trims to the current search changes nothing.
    pub fn search_typed(&mut self, text: String, cx: &mut Context<Self>) {
        let timer = cx.background_executor().timer(SEARCH_DEBOUNCE);
        self.debounce = Some(cx.spawn(async move |tab, cx| {
            timer.await;
            let _ = tab.update(cx, |tab, cx| {
                if tab.search.trim() == text.trim() {
                    return;
                }
                tab.search = text;
                tab.restart(cx);
            });
        }));
    }

    /// False in search mode and in the Favorites view, which the sort and the Selects cannot
    /// narrow.
    pub fn selects_enabled(&self) -> bool {
        self.search.trim().is_empty() && !self.favorites_only
    }

    /// Whether the grid shows only this section's starred add-ons.
    pub fn favorites_only(&self) -> bool {
        self.favorites_only
    }

    /// Shows only the starred add-ons, read from the saved favorites without a listing, or
    /// lists the section again from the first page.
    pub fn set_favorites_only(&mut self, on: bool, cx: &mut Context<Self>) {
        if on != std::mem::replace(&mut self.favorites_only, on) {
            if on {
                self.tag = None;
            }
            self.restart(cx);
        }
    }

    /// The tag the listing is narrowed to, if any.
    pub fn tag(&self) -> Option<&str> {
        self.tag.as_deref()
    }

    /// Narrows the listing to one exact tag, or lists every card again on `None`. A blank tag
    /// counts as none; a new tag turns Favorites off.
    pub fn set_tag(&mut self, tag: Option<String>, cx: &mut Context<Self>) {
        let tag = tag.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty());
        if tag != self.tag {
            if tag.is_some() {
                self.favorites_only = false;
            }
            self.tag = tag;
            self.restart(cx);
        }
    }

    // The cards the grid draws: the starred ones in the Favorites view, else the listing.
    fn visible_cards(&self) -> &[AddonCard] {
        if self.favorites_only {
            &self.favorite_view
        } else {
            self.cards()
        }
    }

    // A new subcategory drops the weapon; a Skins class also fetches its weapons.
    fn choose_category(&mut self, id: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        if id == self.category {
            return;
        }
        self.category = id;
        self.weapon = None;
        self.weapons.clear();
        self.weapons_task = id
            .filter(|id| self.section.weapon_parents().contains(id))
            .map(|class| self.load_categories(class, window, cx));
        self.restart(cx);
    }

    fn choose_weapon(&mut self, id: Option<u32>, cx: &mut Context<Self>) {
        if id != self.weapon {
            self.weapon = id;
            self.restart(cx);
        }
    }

    // Fetches `parent`'s children on tokio. They fill the subcategory Select for the root and
    // the weapon Select for a class; a failure leaves the Select at "All" and browsing goes on.
    fn load_categories(
        &self,
        parent: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        if !tokio_bridge::is_running(cx) {
            tokio_bridge::init(cx);
        }
        let catalog = cx.global::<Services>().store.addon_catalog();
        let section = self.section;
        let job = tokio_bridge::spawn(cx, async move { catalog.categories(section, parent).await });
        cx.spawn_in(window, async move |tab, cx| {
            let children = match job.await {
                Ok(Ok(children)) => children,
                Ok(Err(err)) => {
                    tracing::warn!(parent, %err, "could not list add-on subcategories");
                    return;
                }
                Err(err) => {
                    tracing::warn!(parent, %err, "the add-on subcategory task stopped");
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
        if parent == self.section.root_category() {
            let rows = category_rows(&children);
            self.category_select
                .update(cx, |select, cx| select.set_items(rows, window, cx));
            self.categories = children;
        } else if self.category == Some(parent) {
            let rows = weapon_rows(&children);
            self.weapon_select.update(cx, |select, cx| {
                select.set_items(rows, window, cx);
                select.set_selected_index(None, window, cx);
            });
            self.weapons = children;
        }
        cx.notify();
    }

    /// The listing shown: the query's stored last listing while its first step refreshes it,
    /// else the cards streamed so far.
    pub fn cards(&self) -> &[AddonCard] {
        if self.stored.is_empty() {
            self.feed.items()
        } else {
            &self.stored
        }
    }

    /// Whether a step runs, or the first waits for the mature setting.
    pub fn is_loading(&self) -> bool {
        self.feed.is_loading() || !self.mature_known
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

    // The first known value starts the listing; a later flip relists with or without mature
    // items, which the page cache answers without new requests.
    fn mature_changed(&mut self, mature: Entity<MatureAddons>, cx: &mut Context<Self>) {
        let (known, show) = {
            let m = mature.read(cx);
            (m.known(), m.show())
        };
        if !known {
            return;
        }
        if !self.mature_known {
            self.mature_known = true;
            self.mature = show;
            self.restart(cx);
        } else if show != self.mature {
            self.mature = show;
            self.revealed.clear();
            self.restart(cx);
        }
    }

    // A mature card stays blurred until the player reveals it.
    fn blurred(&self, card: &AddonCard) -> bool {
        card.mature && !self.revealed.contains(&card.id)
    }

    /// Whether the tab waits behind "Load more".
    pub fn wants_load_more(&self) -> bool {
        self.feed.wants_load_more()
    }

    /// Whether the query ended without a single card.
    pub fn is_no_results(&self) -> bool {
        self.feed.is_no_results()
    }

    /// The last step's failure in player words, until the next query.
    pub fn error(&self) -> Option<SharedString> {
        self.error.as_ref().map(Phrase::text)
    }

    /// Runs the step the player asked for with "Load more"; does nothing unless it is offered.
    pub fn load_more(&mut self, cx: &mut Context<Self>) {
        if let Some((from, generation)) = self.feed.load_more() {
            self.run_step(from, generation, cx);
            cx.notify();
        }
    }

    /// Whether the tab is hidden, holding no image wants.
    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    /// Hides or shows the tab. Hidden, it drops its image wants; shown again, it rearms the
    /// grid's hooks so the drawn range and the near end are reported afresh.
    pub fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if hidden == std::mem::replace(&mut self.hidden, hidden) {
            return;
        }
        if hidden {
            if let Some(images) = RemoteImages::global(cx) {
                images.update(cx, |images, cx| images.want(&self.viewer, Vec::new(), cx));
            }
            return;
        }
        self.grid.rearm();
        cx.notify();
    }

    /// Clears the failure and runs the failed step again from where it stopped.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.next_step(cx);
        cx.notify();
    }

    // The section in the tab's order, narrowed to the weapon or else the subcategory, with
    // mature items as the setting says.
    fn query(&self) -> AddonQuery {
        AddonQuery::new(self.section, self.sort)
            .with_category(self.weapon.or(self.category))
            .with_search(self.search.clone())
            .with_mature(self.mature)
            .with_tag(self.tag.clone().unwrap_or_default())
    }

    // A new query from the first page. The grid is rearmed and scrolled to the top, since the
    // new cards may land on the range and count its hooks last fired for. The Favorites view
    // rebuilds from the saved stars instead of starting a step.
    fn restart(&mut self, cx: &mut Context<Self>) {
        // A tag keeps few cards per page, so a step adding under a quarter of a full one is
        // as good as dry and the feed offers "Load more" sooner.
        let thin = if self.tag.is_some() {
            STEP_CARDS / 4
        } else {
            1
        };
        self.feed.set_thin_below(thin);
        self.feed.reset(AddonCursor::START);
        self.step_task = None;
        self.stored.clear();
        self.refreshed = false;
        self.stored_task = None;
        self.error = None;
        self.grid.rearm();
        self.grid
            .scroll_handle()
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.), px(0.)));
        self.visible = 0..0;
        if self.favorites_only {
            let favorites = Favorites::global(cx)
                .map(|f| f.read(cx).of_kind(StoreKind::Addons))
                .unwrap_or_default();
            self.favorite_view =
                favorite_cards(&favorites, self.section, &self.search, self.mature);
            self.want_thumbnails(cx);
        } else {
            self.favorite_view.clear();
            if self.mature_known {
                self.load_stored(cx);
                self.next_step(cx);
            }
        }
        cx.notify();
    }

    // Reads the query's stored listing off the UI thread; it shows only if the fresh first
    // step has not finished meanwhile. A missing or unreadable file leaves the skeletons.
    fn load_stored(&mut self, cx: &mut Context<Self>) {
        let (listings, query) = (self.listings.clone(), self.query());
        let generation = self.feed.generation();
        self.stored_task = Some(cx.spawn(async move |tab, cx| {
            let load = cx.background_spawn(async move { listings.load(&query) });
            let Some(cards) = load.await else {
                return;
            };
            let _ = tab.update(cx, |tab, cx| {
                if tab.feed.generation() == generation && !tab.refreshed {
                    tab.stored = cards;
                    tab.want_thumbnails(cx);
                    cx.notify();
                }
            });
        }));
    }

    // The query's first finished step replaces the stored listing in place and is stored for
    // the next start. A dry first step that goes on by itself keeps the stored one up.
    fn refreshed_by(&mut self, after: StepAfter, cx: &mut Context<Self>) {
        let cards = self.feed.items();
        if self.refreshed || (cards.is_empty() && matches!(after, StepAfter::Continue)) {
            return;
        }
        self.refreshed = true;
        self.stored.clear();
        self.stored_task = None;
        if cards.is_empty() || self.favorites_only {
            return;
        }
        let (listings, query, cards) = (self.listings.clone(), self.query(), cards.to_vec());
        cx.background_spawn(async move {
            if let Err(err) = listings.save(&query, &cards) {
                tracing::warn!(%err, "could not store the add-on listing");
            }
        })
        .detach();
    }

    // Starts the next step unless one runs, the listing ended, "Load more" waits or the
    // Favorites view is on.
    fn next_step(&mut self, cx: &mut Context<Self>) {
        if self.favorites_only {
            return;
        }
        if let Some((from, generation)) = self.feed.begin_step() {
            self.run_step(from, generation, cx);
            cx.notify();
        }
    }

    // The step reads pages on tokio and hands each page's cards to the channel, so cards
    // appear page by page; the sink's sender drops with the step and ends the receive loop.
    fn run_step(&mut self, from: AddonCursor, generation: u64, cx: &mut Context<Self>) {
        if !tokio_bridge::is_running(cx) {
            tokio_bridge::init(cx);
        }
        // A starting step supersedes the last failure, whether Retry or the grid started it.
        self.error = None;
        let catalog = cx.global::<Services>().store.addon_catalog();
        let query = self.query();
        let (tx, rx) = async_channel::unbounded::<Vec<AddonCard>>();
        let job = tokio_bridge::spawn(cx, async move {
            let sink = move |cards: Vec<AddonCard>| {
                let _ = tx.try_send(cards);
            };
            catalog.step(&query, from, &sink).await
        });
        self.step_task = Some(cx.spawn(async move |tab, cx| {
            while let Ok(cards) = rx.recv().await {
                if tab
                    .update(cx, |tab, cx| tab.chunk(generation, cards, cx))
                    .is_err()
                {
                    return;
                }
            }
            let result = job.await;
            let _ = tab.update(cx, |tab, cx| tab.step_finished(generation, result, cx));
        }));
    }

    fn chunk(&mut self, generation: u64, cards: Vec<AddonCard>, cx: &mut Context<Self>) {
        if self.feed.chunk(generation, cards) > 0 {
            self.want_thumbnails(cx);
            cx.notify();
        }
    }

    // A step that added nothing continues once by itself; one that added cards waits for
    // the grid, rearmed because chunks drawn mid-step already spent its near-end trigger.
    fn step_finished<E>(
        &mut self,
        generation: u64,
        result: Result<Result<AddonStep, BrowseError>, E>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(Ok(step)) => {
                let after = self.feed.step_done(generation, step.next());
                if !matches!(after, StepAfter::Stale) {
                    self.refreshed_by(after, cx);
                }
                match after {
                    StepAfter::Continue => self.next_step(cx),
                    StepAfter::Idle => self.grid.rearm(),
                    StepAfter::LoadMore | StepAfter::End | StepAfter::Stale => {}
                }
            }
            Ok(Err(err)) => self.fail(generation, browse_phrase(&err), err.to_string()),
            Err(_) => self.fail(
                generation,
                addons_stopped_phrase(),
                "the add-on listing task stopped unexpectedly".to_owned(),
            ),
        }
        self.want_thumbnails(cx);
        cx.notify();
    }

    // A failure of the current query stops its step where it was, so a retry repeats it.
    // The log keeps the English `detail`; the kept line is worded each time it is drawn.
    fn fail(&mut self, generation: u64, phrase: Phrase, detail: String) {
        if generation != self.feed.generation() {
            return;
        }
        self.feed.step_failed(generation);
        tracing::warn!("add-on listing failed: {detail}");
        self.error = Some(phrase);
    }

    fn visible_changed(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.visible = range;
        self.want_thumbnails(cx);
    }

    // The drawn cards' thumbnails, asked for again on every chunk since a chunk can fill the
    // drawn range without changing it.
    fn want_thumbnails(&mut self, cx: &mut Context<Self>) {
        if self.hidden {
            return;
        }
        let Some(images) = RemoteImages::global(cx) else {
            return;
        };
        let cards = self.visible_cards();
        let end = self.visible.end.min(cards.len());
        let start = self.visible.start.min(end);
        let keys: Vec<ImageKey> = cards[start..end]
            .iter()
            .filter_map(|card| {
                let url = card.thumbnail_url.as_deref()?;
                Some(if self.blurred(card) {
                    ImageKey::card_blurred(url)
                } else {
                    ImageKey::card(url)
                })
            })
            .collect();
        images.update(cx, |images, cx| images.want(&self.viewer, keys, cx));
    }

    // The tab is kept with the Add-on Store, so a language switched meanwhile retitles the search
    // box and the Selects here; each Select keeps its chosen value.
    fn follow_language(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.language == i18n::current() {
            return;
        }
        self.language = i18n::current();
        let placeholder = search_placeholder(self.section);
        self.search_input.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx)
        });
        self.sort_select
            .update(cx, |select, cx| select.set_items(sort_rows(), window, cx));
        let rows = category_rows(&self.categories);
        self.category_select
            .update(cx, |select, cx| select.set_items(rows, window, cx));
        let rows = weapon_rows(&self.weapons);
        self.weapon_select
            .update(cx, |select, cx| select.set_items(rows, window, cx));
    }

    // "Load more" when offered; while a tag filters, a muted note under it says why the
    // listing arrives a few pages at a time.
    fn load_more_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        (self.feed.wants_load_more() && !self.favorites_only).then(|| {
            let button = Button::new(ids::ADDON_LOAD_MORE)
                .outline()
                .label(tr!("addon_store.button.load_more"))
                .on_click(cx.listener(|tab, _, _, cx| tab.load_more(cx)));
            if self.tag.is_none() {
                return div().child(button).into_any_element();
            }
            v_flex()
                .gap_2()
                .child(button)
                .child(labelled(
                    div().text_sm().text_color(cx.theme().muted_foreground),
                    ids::ADDON_TAG_PARTIAL,
                    tr!("addon_store.tag_partial"),
                ))
                .into_any_element()
        })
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

    // Two rows whether or not a tag is set, so neither the tag chip nor the weapon Select moves
    // the grid: search, Favorites and the chip grouped as the other stores do, then the sort
    // and category Selects after their labels, and the weapon Select. That one shows only once
    // a class has weapons, so it never opens empty. Search mode and the Favorites view disable
    // all three.
    fn toolbar(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let enabled = self.selects_enabled();
        let muted = cx.theme().muted_foreground;
        let select = |id: &'static str, width: f32, state: AnyElement| {
            div().id(id).test_support().w(px(width)).child(state)
        };
        let search_row = h_flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(select(
                ids::ADDON_SEARCH,
                288.,
                search_input(&self.search_input, ids::ADDON_SEARCH_CLEAR, muted, cx)
                    .h_9()
                    .into_any_element(),
            ))
            .child(
                favorites_toggle(
                    ids::addon_favorites_filter(self.section.key()),
                    self.favorites_only,
                )
                .on_click(
                    cx.listener(|tab, _, _, cx| tab.set_favorites_only(!tab.favorites_only, cx)),
                ),
            )
            .children(self.tag_chip(window, cx));
        let selects_row = h_flex()
            .flex_wrap()
            .items_center()
            .gap_4()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(labelled(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(muted),
                        ids::ADDON_SORT_LABEL,
                        tr!("maps.sort.title"),
                    ))
                    .child(select(
                        ids::ADDON_SORT,
                        SORT_WIDTH,
                        Select::new(&self.sort_select)
                            .h_9()
                            .disabled(!enabled)
                            .into_any_element(),
                    )),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(labelled(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(muted),
                        ids::ADDON_CATEGORY_LABEL,
                        tr!("addon_store.category.title"),
                    ))
                    .child(select(
                        ids::ADDON_CATEGORY,
                        192.,
                        Select::new(&self.category_select)
                            .h_9()
                            .disabled(!enabled)
                            .into_any_element(),
                    )),
            )
            .when(!self.weapons.is_empty(), |row| {
                row.child(select(
                    ids::ADDON_WEAPON,
                    192.,
                    Select::new(&self.weapon_select)
                        .h_9()
                        .placeholder(tr!("addon_store.category.all_weapons"))
                        .disabled(!enabled)
                        .into_any_element(),
                ))
            });
        v_flex()
            .gap_4()
            .child(search_row)
            .child(selects_row)
            .into_any_element()
    }

    // Cards fill the grid with "Load more" under it when offered; before the first card, a
    // running step shows skeletons, a dry one the button alone and an ended one "no results".
    fn body(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.visible_cards().is_empty() {
            return Some(
                v_flex()
                    .size_full()
                    .gap_4()
                    .child(div().flex_1().min_h_0().child(self.cards_grid(cx)))
                    .children(self.load_more_button(cx))
                    .into_any_element(),
            );
        }
        if self.favorites_only {
            let unstarred =
                Favorites::global(cx).is_some_and(|f| f.read(cx).none_of_kind(StoreKind::Addons));
            let (title, hint) = if unstarred {
                (
                    tr!("store_grid.favorites.empty"),
                    tr!("store_grid.favorites.empty_hint"),
                )
            } else {
                (
                    tr!("store_grid.no_match.filters.items"),
                    tr!("store_grid.hint.filters"),
                )
            };
            return Some(empty_state_card(
                ids::ADDON_EMPTY,
                IconName::Store,
                title,
                Some(ids::STORE_EMPTY_HINT),
                hint,
                cx,
            ));
        }
        if self.is_loading() {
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
        if self.feed.is_no_results() && self.tag.is_some() {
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
        if self.feed.is_no_results() {
            // Search mode disables the category, so the hint names only what can change.
            let hint = if self.selects_enabled() {
                tr!("addon_store.hint.category")
            } else {
                tr!("addon_store.hint.search")
            };
            return Some(empty_state_card(
                ids::ADDON_EMPTY,
                IconName::Store,
                tr!("addon_store.empty"),
                Some(ids::STORE_EMPTY_HINT),
                hint,
                cx,
            ));
        }
        self.load_more_button(cx)
    }

    // Each card reads its row from the entity while the list lays out, so a frame clones only
    // the drawn cards.
    fn cards_grid(&self, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        let gb_section = self.section;
        let section = gb_section.key();
        let installs = GbAddonInstalls::global(cx).downgrade();
        self.grid.render_sized(
            self.visible_cards().len(),
            |w| card_height(w, true),
            move |ix, window, cx| {
                let card = this.upgrade().and_then(|tab| {
                    let tab = tab.read(cx);
                    let card = tab.visible_cards().get(ix)?;
                    Some((card.clone(), tab.blurred(card)))
                });
                let Some((card, blurred)) = card else {
                    return div().into_any_element();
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
                    .and_then(|i| CardBadge::of_offer(GbAddonOffer::of(i.read(cx).entry(id))));
                let opened = card.clone();
                let on_tag = addon_tag_handler(this.clone());
                let detail_tag = Rc::clone(&on_tag);
                let open: OpenAddon = Rc::new(move |window, cx: &mut App| {
                    let on_tag = Some(Rc::clone(&detail_tag));
                    open_addon_detail(gb_section, &opened, on_tag, window, cx);
                });
                let tab = this.clone();
                let reveal = blurred.then(|| -> OpenAddon {
                    Rc::new(move |_, cx: &mut App| {
                        let _ = tab.update(cx, |tab, cx| tab.reveal(id, cx));
                    })
                });
                let star = favorite_star(
                    ids::store_favorite(StoreKind::Addons, &StoreItemId::GameBanana(id)),
                    Favorite::gb_addon(
                        gb_section,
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
                    section,
                    &card,
                    image,
                    badge,
                    open,
                    reveal,
                    Some(star),
                    Some(on_tag),
                    window,
                    cx,
                )
            },
        )
    }
}

// A tag chip handler that narrows `tab` to the clicked tag; a dropped tab ignores the click.
fn addon_tag_handler(tab: WeakEntity<AddonTab>) -> OnTag {
    Rc::new(move |tag: &str, _: &mut Window, cx: &mut App| {
        let _ = tab.update(cx, |tab, cx| tab.set_tag(Some(tag.to_owned()), cx));
    })
}

impl Render for AddonTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_language(window, cx);
        let toolbar = self.toolbar(window, cx);
        // A failed step's message sits above the grid, or alone before the first card.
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
        v_flex()
            .size_full()
            .gap_6()
            .child(toolbar)
            .children(error)
            .children(self.body(window, cx))
    }
}
