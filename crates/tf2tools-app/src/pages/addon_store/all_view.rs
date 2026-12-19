//! The Add-on Store's All view: one search over the mastercomfig add-ons, then every synced
//! GameBanana section, drawn as two sections of one `SectionedGrid` that pages GameBanana.

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window, div,
};
use tf2tools_core::{AddonSection, GbId, StoreItem, StoreItemId};

use super::KIND;
use super::card::card_height;
use super::catalogue_tab::{CatalogueTab, start_addons_sync};
use super::mastercomfig_tab::{MC_CARD_HEIGHT, MastercomfigTab};
use crate::addons_sync::addons_sync;
use crate::favorites::{Favorites, favorites_toggle};
use crate::i18n::tr;
use crate::ids;
use crate::pages::common::empty_state_with_action;
use crate::shell::route::Page;
use crate::store_detail::OnTag;
use crate::widgets::labelled;
use crate::widgets::search::search_input;
use crate::widgets::sectioned_grid::{Scroll, SectionLayout, SectionSpec, SectionedGrid};
use crate::widgets::store_header::StoreHeader;
use crate::widgets::sync_banner::addons_sync_banner;

const STORE: Page = Page::AddonStore;
/// The section keys, in section order.
const KEYS: [&str; 2] = ["mastercomfig", "gamebanana"];
/// The GameBanana section's title, a brand name and so never translated.
const GAMEBANANA: &str = "GameBanana";

/// What the sections were last built from, so a source's notify rebuilds only on a real change.
#[derive(Default)]
struct Built {
    mc_search: String,
    /// Indexes into the mastercomfig items the search keeps, in order.
    mc_shown: Rc<[usize]>,
    mc_ids: Vec<StoreItemId>,
    mc_total: Option<u64>,
    gb_search: String,
    gb_generation: u64,
    gb_len: usize,
    gb_last: Option<GbId>,
    gb_synced: usize,
}

/// A card chip clicked in All, for the page to open the chip's own source narrowed to it.
#[derive(Clone, Debug, PartialEq)]
pub enum AllViewEvent {
    /// A GameBanana card's tag: the GameBanana source filtered by that tag.
    Tag(String),
}

/// What a section's Retry does, picked when its empty line is drawn.
#[derive(Clone, Copy)]
enum Retry {
    /// Re-runs the GameBanana tab's failed query.
    Query,
    /// Starts an add-ons sync, for a catalogue that has never synced.
    Sync,
}

/// A section's empty line: its text and colour, and the Retry beside it if any.
#[derive(Clone)]
struct EmptyLine {
    text: SharedString,
    color: Hsla,
    retry: Option<Retry>,
}

/// The All view. Both sources load on their own; this draws them and routes the search.
pub struct AllView {
    search_input: Entity<InputState>,
    /// The search the mastercomfig section is filtered by, applied as typed.
    search: String,
    mastercomfig: Entity<MastercomfigTab>,
    gamebanana: Entity<CatalogueTab>,
    grid: SectionedGrid,
    built: Built,
    /// The item ranges the grid last drew, per section.
    visible: Vec<(usize, Range<usize>)>,
    hidden: bool,
    /// The starred mastercomfig add-ons as of turning Favorites on, so a star clicked off keeps
    /// its card until the filter is next applied; `None` while Favorites is off.
    starred: Option<Vec<StoreItemId>>,
    /// The source (an index into `KEYS`) of each section the grid holds. Favorites leaves out
    /// a source with nothing starred, so a grid section is not always its source.
    drawn: Vec<usize>,
    /// Whether the add-ons sync is observed yet; one installed after the view is picked up at
    /// the next render, so the empty line and banner follow its runs either way.
    sync_observed: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<AllViewEvent> for AllView {}

impl AllView {
    /// Needs `Services`. Draws the page's shared `mastercomfig` tab and builds
    /// `CatalogueTab::for_all`, whose tag chips emit `AllViewEvent::Tag`.
    pub fn new(
        mastercomfig: Entity<MastercomfigTab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("addon_store.all.search"))
                .clean_on_escape()
        });
        // The chip handler lives in a closure the view owns, so it holds the view weakly.
        let this = cx.entity().downgrade();
        let on_tag: OnTag = Rc::new(move |tag, _, cx| {
            let _ = this.update(cx, |_, cx| cx.emit(AllViewEvent::Tag(tag.to_owned())));
        });
        let gamebanana = cx.new(|cx| CatalogueTab::for_all(on_tag, window, cx));

        let subscriptions = vec![
            cx.subscribe(&search_input, |view, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    view.set_search(text, cx);
                }
            }),
            cx.observe(&mastercomfig, |view, _, cx| {
                view.refresh(cx);
                cx.notify();
            }),
            cx.observe(&gamebanana, |view, _, cx| {
                view.refresh(cx);
                cx.notify();
            }),
        ];

        let mut grid = SectionedGrid::new(STORE, ids::STORE_GRID, Vec::new());
        let this = cx.entity().downgrade();
        grid.on_near_end(move |cx| {
            let _ = this.update(cx, |view, cx| {
                view.gamebanana.update(cx, |tab, cx| tab.load_more(cx));
            });
        });
        let this = cx.entity().downgrade();
        grid.on_visible(move |ranges, cx| {
            let _ = this.update(cx, |view, cx| {
                view.visible = ranges;
                view.forward_visible(cx);
            });
        });

        let mut view = Self {
            search_input,
            search: String::new(),
            mastercomfig,
            gamebanana,
            grid,
            built: Built::default(),
            visible: Vec::new(),
            hidden: false,
            starred: None,
            drawn: Vec::new(),
            sync_observed: false,
            _subscriptions: subscriptions,
        };
        view.observe_sync(cx);
        view.rebuild(Scroll::Top, cx);
        view
    }

    pub fn mastercomfig(&self) -> &Entity<MastercomfigTab> {
        &self.mastercomfig
    }

    pub fn gamebanana(&self) -> &Entity<CatalogueTab> {
        &self.gamebanana
    }

    /// Draws the sections as one block in `page`, the scroll handle of the page div this view
    /// sits in, so the cards scroll with the page.
    pub fn set_page(&mut self, page: ScrollHandle) {
        self.grid.set_page(page);
    }

    pub fn grid(&self) -> &SectionedGrid {
        &self.grid
    }

    /// Filters mastercomfig at once and GameBanana after its search debounce.
    pub fn set_search(&mut self, text: String, cx: &mut Context<Self>) {
        self.search = text.clone();
        self.gamebanana
            .update(cx, |tab, cx| tab.search_typed(text, cx));
        self.refresh(cx);
        cx.notify();
    }

    /// Whether the Favorites filter is on.
    pub fn favorites_only(&self) -> bool {
        self.starred.is_some()
    }

    /// Lists only starred add-ons in both sections, or every add-on again, from the top.
    pub fn set_favorites_only(&mut self, on: bool, cx: &mut Context<Self>) {
        if on == self.favorites_only() {
            return;
        }
        self.starred = on.then(|| {
            let favorites = Favorites::global(cx);
            let favorites = favorites.as_ref().map(|f| f.read(cx));
            let items = self.mastercomfig.read(cx).items();
            items
                .iter()
                .map(|item| item.id().clone())
                .filter(|id| favorites.is_some_and(|f| f.contains(KIND, id)))
                .collect()
        });
        self.gamebanana
            .update(cx, |tab, cx| tab.set_favorites_only(on, cx));
        self.rebuild(Scroll::Top, cx);
        cx.notify();
    }

    // The sources the grid draws: both, but under Favorites a source that has loaded with
    // nothing starred is left out. One still loading or failed keeps its line.
    fn sources(&self, mastercomfig: usize, cx: &App) -> Vec<usize> {
        if !self.favorites_only() {
            return vec![0, 1];
        }
        let mc = self.mastercomfig.read(cx);
        let gb = self.gamebanana.read(cx);
        let empty = [
            mc.is_loaded() && !mc.load_failed() && mastercomfig == 0,
            gb.is_loaded() && gb.error().is_none() && gb.cards().is_empty(),
        ];
        (0..KEYS.len()).filter(|&source| !empty[source]).collect()
    }

    // What Favorites shows in place of the grid once neither source has a starred add-on.
    fn favorites_empty(&self, cx: &App) -> AnyElement {
        let (title, hint) = if self.search.trim().is_empty() {
            (
                tr!("store_grid.favorites.empty"),
                tr!("store_grid.favorites.empty_hint"),
            )
        } else {
            (
                tr!("store_grid.no_match.search.items"),
                tr!("store_grid.hint.search"),
            )
        };
        empty_state_with_action(
            ids::STORE_EMPTY,
            IconName::Star,
            title,
            Some(ids::STORE_EMPTY_HINT),
            hint,
            None,
            cx,
        )
    }

    /// Hides or shows the GameBanana source with the page. The mastercomfig tab is the page's
    /// own and shared with its chip, so the page hides and shows it.
    pub fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        self.hidden = hidden;
        // A chip click leaves All under a still pointer, so the cards never report it gone;
        // hiding the tab lets go of the hold, and the owed re-read runs once All shows again.
        self.gamebanana
            .update(cx, |tab, cx| tab.set_hidden(hidden, cx));
        // The grid keeps its drawn ranges, so nothing re-fires `on_visible` on return; ask
        // for the drawn cards' images here, including any scroll made while hidden.
        if !hidden {
            self.forward_visible(cx);
        }
    }

    // Redraws on every add-ons sync change once the sync exists, so the GameBanana empty line
    // and the banner follow its run.
    fn observe_sync(&mut self, cx: &mut Context<Self>) {
        if self.sync_observed {
            return;
        }
        if let Some(sync) = addons_sync(cx) {
            self._subscriptions
                .push(cx.observe(&sync, |_, _, cx| cx.notify()));
            self.sync_observed = true;
        }
    }

    // The mastercomfig items whose display name holds the search, case-insensitively, and
    // under Favorites only the ones starred when it was turned on.
    fn mastercomfig_shown(&self, items: &[StoreItem]) -> Vec<usize> {
        let needle = self.search.trim().to_lowercase();
        let starred = |item: &StoreItem| {
            self.starred
                .as_ref()
                .is_none_or(|starred| starred.contains(item.id()))
        };
        (0..items.len())
            .filter(|&ix| items[ix].name().to_lowercase().contains(&needle))
            .filter(|&ix| starred(&items[ix]))
            .collect()
    }

    // The mastercomfig section's empty line, first matching state wins: loading, an empty
    // store that is syncing, an empty or unreadable store, then a search that hides every one.
    fn mastercomfig_empty(&self, muted: Hsla, cx: &App) -> EmptyLine {
        let tab = self.mastercomfig.read(cx);
        let empty = tab.items().is_empty();
        let text = if !tab.is_loaded() {
            tr!("store_grid.loading")
        } else if empty && tab.is_syncing() {
            tr!("addon_store.syncing")
        } else if empty || tab.load_failed() {
            tr!("addon_store.unloaded")
        } else {
            tr!("store_grid.no_match.search.items")
        };
        EmptyLine {
            text,
            color: muted,
            retry: None,
        }
    }

    // The GameBanana section's empty line: loading, a failed query with Retry, a catalogue
    // with no synced section that is syncing, failed to sync or offers one, then a search.
    fn gamebanana_empty(&self, muted: Hsla, cx: &App) -> EmptyLine {
        let tab = self.gamebanana.read(cx);
        let line = |text, retry| EmptyLine {
            text,
            color: muted,
            retry,
        };
        if !tab.is_loaded() {
            return line(tr!("store_grid.loading"), None);
        }
        if let Some(error) = tab.error() {
            return EmptyLine {
                text: error,
                color: cx.theme().danger,
                retry: Some(Retry::Query),
            };
        }
        if tab.cards().is_empty() && tab.synced_sections().is_empty() {
            let sync = addons_sync(cx).map(|sync| sync.read(cx));
            if sync.is_some_and(|sync| sync.is_running()) {
                return line(tr!("addon_store.syncing"), None);
            }
            if let Some(error) = sync.and_then(|sync| sync.error()) {
                return EmptyLine {
                    text: error,
                    color: cx.theme().danger,
                    retry: Some(Retry::Sync),
                };
            }
            return line(tr!("addon_store.all.not_synced"), Some(Retry::Sync));
        }
        line(tr!("store_grid.no_match.search.items"), None)
    }

    // Brings the sections in line with both sources. A new search starts at the top; a
    // GameBanana page that only adds cards after the old last one appends; anything else
    // (a mastercomfig reload, a synced section, a re-query that moved cards) rebuilds in place.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let (mc_ids, mc_total) = {
            let tab = self.mastercomfig.read(cx);
            let items = tab.items();
            let ids: Vec<_> = self
                .mastercomfig_shown(&items)
                .into_iter()
                .map(|ix| items[ix].id().clone())
                .collect();
            let total = tab.is_loaded().then_some(ids.len() as u64);
            (ids, total)
        };
        let regrouped = self.sources(mc_ids.len(), cx) != self.drawn;
        let tab = self.gamebanana.read(cx);
        let (gb_search, generation, len) = (tab.search(), tab.generation(), tab.cards().len());
        let (more, total) = (has_more(tab), tab.total());
        let built = &self.built;
        let searched = self.search != built.mc_search || gb_search != built.gb_search;
        let changed = mc_ids != built.mc_ids
            || mc_total != built.mc_total
            || tab.synced_sections().len() != built.gb_synced;
        let appended = generation == built.gb_generation
            && len >= built.gb_len
            && (built.gb_len == 0
                || tab.cards().get(built.gb_len - 1).map(|card| card.card.id) == built.gb_last);

        if searched {
            self.rebuild(Scroll::Top, cx);
        } else if changed || !appended || regrouped {
            self.rebuild(Scroll::Keep, cx);
        } else {
            // GameBanana ends the grid whenever it is drawn, so only then can it grow in place.
            if self.drawn.last() == Some(&1) {
                self.grid.extend_last(len, more, total);
            }
            self.note_gamebanana(cx);
        }
    }

    // Rebuilds both sections from the sources' current state, then asks again for the drawn
    // cards' images, since identical row ranges after a rebuild do not re-fire `on_visible`.
    fn rebuild(&mut self, scroll: Scroll, cx: &mut Context<Self>) {
        let tab = self.mastercomfig.read(cx);
        let items = tab.items();
        let shown = self.mastercomfig_shown(&items);
        self.built.mc_ids = shown.iter().map(|&ix| items[ix].id().clone()).collect();
        self.built.mc_total = tab.is_loaded().then_some(shown.len() as u64);
        self.built.mc_shown = shown.into();
        self.built.mc_search = self.search.clone();
        self.note_gamebanana(cx);

        let tab = self.gamebanana.read(cx);
        let mastercomfig = SectionSpec::new(
            KEYS[0],
            "mastercomfig",
            SectionLayout::cards(|_| MC_CARD_HEIGHT),
            self.built.mc_shown.len(),
        )
        .total(self.built.mc_total);
        let gamebanana = SectionSpec::new(
            KEYS[1],
            gamebanana_title(self.built.gb_synced),
            SectionLayout::cards(|width| card_height(width, true)),
            tab.cards().len(),
        )
        .total(tab.total())
        .more(has_more(tab));
        let specs = [mastercomfig, gamebanana];
        self.drawn = self.sources(self.built.mc_shown.len(), cx);
        let sections = self.drawn.iter().map(|&s| specs[s].clone()).collect();
        self.grid.set_sections(sections, scroll);
        self.forward_visible(cx);
    }

    // Records the GameBanana query and cards the sections now hold.
    fn note_gamebanana(&mut self, cx: &App) {
        let tab = self.gamebanana.read(cx);
        self.built.gb_search = tab.search().to_owned();
        self.built.gb_generation = tab.generation();
        self.built.gb_len = tab.cards().len();
        self.built.gb_last = tab.cards().last().map(|card| card.card.id);
        self.built.gb_synced = tab.synced_sections().len();
    }

    // Hands GameBanana the cards the grid drew of its section; mastercomfig has no remote
    // images, so it needs no range.
    fn forward_visible(&self, cx: &mut Context<Self>) {
        if self.hidden {
            return;
        }
        let range = self
            .visible
            .iter()
            .find(|(section, _)| self.drawn.get(*section) == Some(&1))
            .map_or(0..0, |(_, range)| range.clone());
        self.gamebanana
            .update(cx, |tab, cx| tab.set_visible(range, cx));
    }
}

// "GameBanana" once every section has synced, else how many have so far.
fn gamebanana_title(synced: usize) -> SharedString {
    let total = AddonSection::ALL.len();
    if synced >= total {
        return GAMEBANANA.into();
    }
    let progress = tr!(
        "addon_store.all.sections_synced",
        synced = synced,
        total = total
    );
    format!("{GAMEBANANA} · {progress}").into()
}

// Whether GameBanana can page further. Before its first page lands the section draws empty,
// and a near-end asked then would be remembered and read a second page unprompted.
fn has_more(tab: &CatalogueTab) -> bool {
    tab.is_loaded() && !tab.is_end()
}

impl Render for AllView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.observe_sync(cx);
        let muted = cx.theme().muted_foreground;
        let search = div()
            .id(ids::STORE_SEARCH)
            .test_support()
            .w_full()
            .child(search_input(&self.search_input, ids::STORE_SEARCH_CLEAR, muted, cx).h_9());
        let on = self.favorites_only();
        let favorites = favorites_toggle(ids::store_all_favorites(STORE), on)
            .on_click(cx.listener(move |view, _, _, cx| view.set_favorites_only(!on, cx)));
        // The banner leads and the search row follows, as on every store tab.
        let header = StoreHeader::new()
            .banner(addons_sync_banner(
                !self.gamebanana.read(cx).cards().is_empty(),
                cx,
            ))
            .search(search)
            .favorites(favorites);
        if on && self.drawn.is_empty() {
            let nothing = self.favorites_empty(cx);
            return v_flex().w_full().gap_6().child(header).child(nothing);
        }

        let (mastercomfig, gamebanana) = (self.mastercomfig.clone(), self.gamebanana.clone());
        let shown = Rc::clone(&self.built.mc_shown);
        // The grid numbers the sections it holds; `drawn` gives each one's source.
        let drawn = self.drawn.clone();
        let source = move |section: usize| drawn.get(section).copied().unwrap_or(1);
        let of = source.clone();
        let item =
            move |section: usize, ix: usize, _: Pixels, window: &mut Window, cx: &mut App| {
                if of(section) != 0 {
                    return CatalogueTab::card_cell(&gamebanana, ix, window, cx);
                }
                match shown.get(ix) {
                    Some(&item) => MastercomfigTab::card_cell(&mastercomfig, item, cx),
                    None => div().into_any_element(),
                }
            };
        let lines = [
            self.mastercomfig_empty(muted, cx),
            self.gamebanana_empty(muted, cx),
        ];
        let gamebanana = self.gamebanana.clone();
        let empty = move |section: usize, _: &mut Window, _: &mut App| -> AnyElement {
            let key = KEYS[source(section)];
            let line = &lines[source(section)];
            let gamebanana = gamebanana.clone();
            h_flex()
                .gap_3()
                .text_sm()
                // The text takes the room left of Retry, so a long error wraps and Retry stays.
                .child(labelled(
                    div().flex_1().min_w_0().text_color(line.color),
                    ids::store_section_empty(STORE, key),
                    line.text.clone(),
                ))
                .when_some(line.retry, |row, retry| {
                    row.child(
                        Button::new(ids::store_section_retry(STORE, key))
                            .small()
                            .outline()
                            .label(tr!("widgets.store_error.retry"))
                            .on_click(move |_, _, cx| match retry {
                                Retry::Query => gamebanana.update(cx, |tab, cx| tab.retry(cx)),
                                Retry::Sync => start_addons_sync(cx),
                            }),
                    )
                })
                .into_any_element()
        };

        // The pointer over the cards holds GameBanana's sync re-reads, as on its own chip, so
        // no card moves under it. The grid grows with its rows and the page scrolls it.
        v_flex().w_full().gap_6().child(header).child(
            div()
                .id(ids::STORE_GRID_AREA)
                .on_hover(cx.listener(|view, over: &bool, _, cx| {
                    view.gamebanana
                        .update(cx, |tab, cx| tab.set_pointer_over(*over, cx));
                }))
                .child(self.grid.render(item, empty)),
        )
    }
}
