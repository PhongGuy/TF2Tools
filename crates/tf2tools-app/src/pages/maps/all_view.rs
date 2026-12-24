//! The Maps page's All source: serveme.tf's maps by most played as table rows, then
//! GameBanana's synced maps as cards, drawn as two sections of one `SectionedGrid`.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, Hsla, IntoElement, ParentElement as _,
    Pixels, ScrollHandle, SharedString, Styled as _, Subscription, Window, div, px,
};

use tf2tools_core::GbId;

use super::gb_tab::{GbMapsTab, start_maps_sync};
use super::model::{MapRow, MapSort, visible};
use super::{MapsPage, ROW_HEIGHT};
use crate::i18n::tr;
use crate::ids;
use crate::maps_sync::maps_sync;
use crate::pages::addon_store::card::card_height;
use crate::pages::common::empty_state_with_action;
use crate::shell::route::Page;
use crate::widgets::labelled;
use crate::widgets::sectioned_grid::{Scroll, SectionLayout, SectionSpec, SectionedGrid};
use crate::widgets::sync_banner::maps_sync_banner;

const STORE: Page = Page::Maps;
/// The section keys, in section order.
const KEYS: [&str; 2] = ["serveme", "gamebanana"];

/// What a section's Retry does, picked when its empty line is drawn.
#[derive(Clone, Copy)]
enum Retry {
    /// Re-runs the GameBanana tab's failed query.
    Query,
    /// Starts a maps sync again after one failed.
    Sync,
    /// Starts the first maps sync, for a catalogue never loaded.
    Load,
    /// Fetches serveme.tf's list again, the Refresh its empty line names.
    Refresh,
}

/// A section's empty line: its text and colour, and the Retry beside it if any.
#[derive(Clone)]
struct EmptyLine {
    text: SharedString,
    color: Hsla,
    retry: Option<Retry>,
}

/// What the sections were last built from, so a notify rebuilds only on a real change.
#[derive(Default)]
struct Built {
    query: String,
    serveme_total: Option<u64>,
    serveme_len: usize,
    gb_search: String,
    gb_generation: u64,
    gb_len: usize,
    gb_last: Option<GbId>,
}

/// The All source. It lives in the page rather than as an entity, since its serveme section
/// draws the page's rows; it is handed what it needs and never reads the page entity itself.
pub struct MapsAll {
    search: Entity<InputState>,
    /// The search text `shown` was filtered by.
    query: String,
    /// Indexes into the page's rows that pass All's search, by most played.
    shown: Vec<usize>,
    /// The page's `rows_version` that `shown` was filtered from.
    rows_version: u64,
    serveme_total: Option<u64>,
    gamebanana: Entity<GbMapsTab>,
    grid: SectionedGrid,
    /// Narrow window, written by the page each frame; the column titles caption reads it.
    compact: Rc<Cell<bool>>,
    built: Built,
    /// The item ranges the grid last drew, per section.
    visible: Vec<(usize, Range<usize>)>,
    /// Whether All lists only starred maps.
    favorites_only: bool,
    /// The source (an index into `KEYS`) of each section the grid holds. Favorites leaves out
    /// a source with nothing starred, so a grid section is not always its source.
    drawn: Vec<usize>,
    _subscriptions: Vec<Subscription>,
}

impl MapsAll {
    /// Builds All over the page's current rows and starts its GameBanana tab reading. Runs
    /// inside the page's update, so it takes the rows as arguments.
    pub(super) fn new(
        rows: &[MapRow],
        rows_version: u64,
        loaded: bool,
        compact: Rc<Cell<bool>>,
        window: &mut Window,
        cx: &mut Context<MapsPage>,
    ) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("maps.search"))
                .clean_on_escape()
        });
        let gamebanana = cx.new(|cx| GbMapsTab::new(window, cx));
        let mut subscriptions = vec![
            cx.subscribe(&search, |page, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    page.set_all_search(text, cx);
                }
            }),
            // An image landing notifies too; only a changed query, page or count rebuilds.
            cx.observe(&gamebanana, |page, _, cx| {
                if let Some(all) = page.all.as_mut() {
                    all.refresh(cx);
                }
                cx.notify();
            }),
        ];
        // The empty lines and banner follow the maps sync as it starts, reports and ends.
        if let Some(sync) = maps_sync(cx) {
            subscriptions.push(cx.observe(&sync, |_, _, cx| cx.notify()));
        }

        // The grid's hooks outlive this call, so they reach All back through the page weakly.
        let mut grid = SectionedGrid::new(STORE, ids::STORE_GRID, Vec::new());
        let page = cx.entity().downgrade();
        grid.on_near_end(move |cx| {
            let _ = page.update(cx, |page, cx| {
                if let Some(all) = &page.all {
                    all.gamebanana.update(cx, |tab, cx| tab.load_more(cx));
                }
            });
        });
        let page = cx.entity().downgrade();
        grid.on_visible(move |ranges, cx| {
            let _ = page.update(cx, |page, cx| {
                if let Some(all) = page.all.as_mut() {
                    all.visible = ranges;
                    all.forward_visible(cx);
                }
            });
        });

        let mut all = Self {
            search,
            query: String::new(),
            shown: visible(rows, "", MapSort::MostPlayed),
            rows_version,
            serveme_total: None,
            gamebanana,
            grid,
            compact,
            built: Built::default(),
            visible: Vec::new(),
            favorites_only: false,
            drawn: Vec::new(),
            _subscriptions: subscriptions,
        };
        all.serveme_total = loaded.then_some(all.shown.len() as u64);
        all.rebuild(Scroll::Top, cx);
        all
    }

    pub fn gamebanana(&self) -> &Entity<GbMapsTab> {
        &self.gamebanana
    }

    /// Draws the sections as one block in `page`, the scroll handle of the page div All sits
    /// in, so the rows and cards scroll with the page.
    pub(super) fn set_page(&mut self, page: ScrollHandle) {
        self.grid.set_page(page);
    }

    pub fn grid(&self) -> &SectionedGrid {
        &self.grid
    }

    pub fn search_input(&self) -> &Entity<InputState> {
        &self.search
    }

    /// Whether the Favorites filter is on.
    pub fn favorites_only(&self) -> bool {
        self.favorites_only
    }

    /// Lists only starred maps, or every map again, from the top.
    pub(super) fn set_favorites_only(&mut self, on: bool, cx: &mut Context<MapsPage>) {
        if on == self.favorites_only {
            return;
        }
        self.favorites_only = on;
        self.gamebanana
            .update(cx, |tab, cx| tab.set_favorites_only(on, cx));
        self.rebuild(Scroll::Top, cx);
    }

    // The sources the grid draws: both, but under Favorites only GameBanana, whose maps alone
    // carry a star, and not even that once it has loaded with nothing starred.
    fn sources(&self, cx: &App) -> Vec<usize> {
        if !self.favorites_only {
            return vec![0, 1];
        }
        let gb = self.gamebanana.read(cx);
        if gb.is_loaded() && gb.error().is_none() && gb.cards().is_empty() {
            Vec::new()
        } else {
            vec![1]
        }
    }

    // What Favorites shows in place of the grid once no starred map is left to list.
    fn favorites_empty(&self, cx: &App) -> AnyElement {
        let (title, hint) = if self.query.trim().is_empty() {
            (
                tr!("store_grid.favorites.empty"),
                tr!("store_grid.favorites.empty_hint"),
            )
        } else {
            (tr!("maps.gb.empty"), tr!("maps.gb.hint.search"))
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

    /// The page's row indexes the serveme section lists, in order.
    pub(super) fn shown(&self) -> &[usize] {
        &self.shown
    }

    /// Filters the serveme section by `text` now and hands it to GameBanana, which searches
    /// once typing pauses. The sections follow on the next `follow_serveme` or tab notify.
    pub(super) fn set_search(&mut self, text: String, rows: &[MapRow], cx: &mut Context<MapsPage>) {
        self.shown = visible(rows, &text, MapSort::MostPlayed);
        self.query = text.clone();
        self.gamebanana
            .update(cx, |tab, cx| tab.search_typed(text, cx));
    }

    /// Re-sorts the serveme section only when the page's rows changed, since sorting thousands
    /// of rows on every frame would stall it, then brings the sections in line.
    pub(super) fn follow_serveme(
        &mut self,
        rows: &[MapRow],
        rows_version: u64,
        loaded: bool,
        cx: &mut Context<MapsPage>,
    ) {
        if rows_version != self.rows_version {
            self.shown = visible(rows, &self.query, MapSort::MostPlayed);
            self.rows_version = rows_version;
        }
        self.serveme_total = loaded.then_some(self.shown.len() as u64);
        self.refresh(cx);
    }

    // Brings the sections in line with both sources. A new search starts at the top; a
    // GameBanana page that only adds cards after the old last one appends; anything else
    // (a serveme change, a re-query that moved cards) rebuilds where the player is.
    fn refresh(&mut self, cx: &mut Context<MapsPage>) {
        let tab = self.gamebanana.read(cx);
        let (gb_search, generation, len) = (tab.search(), tab.generation(), tab.cards().len());
        let (more, total) = (has_more(tab), tab.shown());
        let built = &self.built;
        let searched = self.query != built.query || gb_search != built.gb_search;
        let serveme_changed =
            self.shown.len() != built.serveme_len || self.serveme_total != built.serveme_total;
        let appended = generation == built.gb_generation
            && len >= built.gb_len
            && (built.gb_len == 0
                || tab.cards().get(built.gb_len - 1).map(|map| map.card.id) == built.gb_last);

        let regrouped = self.sources(cx) != self.drawn;
        if searched {
            self.rebuild(Scroll::Top, cx);
        } else if serveme_changed || !appended || regrouped {
            self.rebuild(Scroll::Keep, cx);
        } else {
            // GameBanana ends the grid whenever it is drawn, so only then can it grow in place.
            if self.drawn.last() == Some(&1) {
                self.grid.extend_last(len, more, total);
            }
            self.note_gamebanana(cx);
        }
    }

    // Records the GameBanana query and cards the sections now hold.
    fn note_gamebanana(&mut self, cx: &App) {
        let tab = self.gamebanana.read(cx);
        self.built.gb_search = tab.search().to_string();
        self.built.gb_generation = tab.generation();
        self.built.gb_len = tab.cards().len();
        self.built.gb_last = tab.cards().last().map(|map| map.card.id);
    }

    // Rebuilds both sections, then asks again for the drawn cards' images, since identical
    // row ranges after a rebuild do not re-fire `on_visible`.
    fn rebuild(&mut self, scroll: Scroll, cx: &mut Context<MapsPage>) {
        self.built.query = self.query.clone();
        self.built.serveme_total = self.serveme_total;
        self.built.serveme_len = self.shown.len();
        self.note_gamebanana(cx);
        let tab = self.gamebanana.read(cx);
        let (gb_len, gb_total, gb_more) = (tab.cards().len(), tab.shown(), has_more(tab));
        let compact = Rc::clone(&self.compact);
        let serveme = SectionSpec::new(
            KEYS[0],
            "serveme.tf",
            SectionLayout::Table {
                row_height: px(ROW_HEIGHT),
            },
            self.shown.len(),
        )
        .total(self.serveme_total)
        .caption(move |cx| MapsPage::column_titles(compact.get(), cx).into_any_element());
        let gamebanana = SectionSpec::new(
            KEYS[1],
            "GameBanana",
            SectionLayout::cards(|width| card_height(width, false)),
            gb_len,
        )
        .total(gb_total)
        .more(gb_more);
        let specs = [serveme, gamebanana];
        self.drawn = self.sources(cx);
        let sections = self.drawn.iter().map(|&s| specs[s].clone()).collect();
        self.grid.set_sections(sections, scroll);
        self.forward_visible(cx);
    }

    // Hands GameBanana the cards the grid drew of its section; the table needs no images.
    fn forward_visible(&self, cx: &mut Context<MapsPage>) {
        let range = self
            .visible
            .iter()
            .find(|(section, _)| self.drawn.get(*section) == Some(&1))
            .map_or(0..0, |(_, range)| range.clone());
        self.gamebanana
            .update(cx, |tab, cx| tab.set_visible(range, cx));
    }

    /// Hides or shows the GameBanana section's tab. A chip click leaves All under a still
    /// pointer, so hiding also lets go of the hold; the owed re-read runs once All shows again.
    pub(super) fn set_hidden(&mut self, hidden: bool, cx: &mut Context<MapsPage>) {
        self.gamebanana.update(cx, |tab, cx| {
            tab.set_hidden(hidden, cx);
            if hidden {
                tab.set_pointer_over(false, cx);
            }
        });
        // The grid keeps its drawn ranges, so nothing re-fires `on_visible` on return; ask
        // for the drawn cards' images here, including any scroll made while hidden.
        if !hidden {
            self.forward_visible(cx);
        }
    }

    /// Notes the pointer entering or leaving All's grid, so a sync moves no card under it.
    pub(super) fn set_pointer_over(&self, over: bool, cx: &mut Context<MapsPage>) {
        self.gamebanana
            .update(cx, |tab, cx| tab.set_pointer_over(over, cx));
    }

    /// The maps sync's banner while a sync runs, worded by whether GameBanana shows cards.
    pub(super) fn sync_banner(&self, cx: &App) -> Option<AnyElement> {
        maps_sync_banner(!self.gamebanana.read(cx).cards().is_empty(), cx)
    }

    // The GameBanana section's empty line, first match wins: loading, a failed query with
    // Retry, an empty catalogue that is syncing, failed to sync or offers one, then a search.
    fn gamebanana_empty(&self, muted: Hsla, cx: &App) -> EmptyLine {
        let tab = self.gamebanana.read(cx);
        let line = |text, retry| EmptyLine {
            text,
            color: muted,
            retry,
        };
        let failed = |text| EmptyLine {
            text,
            color: cx.theme().danger,
            retry: Some(Retry::Query),
        };
        if !tab.is_loaded() {
            return line(tr!("maps.gb.loading"), None);
        }
        if let Some(error) = tab.error() {
            return failed(error);
        }
        if !tab.cards().is_empty() || !tab.search().trim().is_empty() {
            return line(tr!("maps.gb.empty"), None);
        }
        let sync = maps_sync(cx).map(|sync| sync.read(cx));
        if sync.is_some_and(|sync| sync.is_running()) {
            return line(tr!("maps.gb.hint.sync"), None);
        }
        if let Some(message) = sync.and_then(|sync| sync.error()) {
            return EmptyLine {
                retry: Some(Retry::Sync),
                ..failed(message)
            };
        }
        line(tr!("widgets.store_error.not_loaded"), Some(Retry::Load))
    }

    /// The grid with serveme rows read from the page as the list lays out, and GameBanana
    /// cards drawn by the tab. `serveme_empty` is the page's line for an empty serveme list,
    /// and `serveme_refresh` puts a Refresh beside it.
    pub(super) fn render_grid(
        &mut self,
        has_tf2: bool,
        serveme_empty: SharedString,
        serveme_refresh: bool,
        cx: &mut Context<MapsPage>,
    ) -> AnyElement {
        if self.favorites_only && self.drawn.is_empty() {
            return self.favorites_empty(cx);
        }
        let page = cx.entity().downgrade();
        let gamebanana = self.gamebanana.clone();
        // The grid numbers the sections it holds; `drawn` gives each one's source.
        let drawn = self.drawn.clone();
        let source = move |section: usize| drawn.get(section).copied().unwrap_or(1);
        let of = source.clone();
        let item =
            move |section: usize, ix: usize, _: Pixels, window: &mut Window, cx: &mut App| {
                if of(section) == 1 {
                    return GbMapsTab::card_cell(&gamebanana, ix, window, cx);
                }
                let Some(entity) = page.upgrade() else {
                    return div().into_any_element();
                };
                let shown_in = entity.read(cx);
                let map = shown_in
                    .all
                    .as_ref()
                    .and_then(|all| all.shown.get(ix))
                    .and_then(|&i| shown_in.rows.get(i));
                match map {
                    Some(map) => super::map_row(map, shown_in, has_tf2, page.clone(), cx),
                    None => div().into_any_element(),
                }
            };
        let muted = cx.theme().muted_foreground;
        let lines = [
            EmptyLine {
                text: serveme_empty,
                color: muted,
                retry: serveme_refresh.then_some(Retry::Refresh),
            },
            self.gamebanana_empty(muted, cx),
        ];
        let gamebanana = self.gamebanana.clone();
        let page = cx.entity().downgrade();
        let empty = move |section: usize, _: &mut Window, _: &mut App| -> AnyElement {
            let key = KEYS[source(section)];
            let line = &lines[source(section)];
            let gamebanana = gamebanana.clone();
            let page = page.clone();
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
                            .label(match retry {
                                Retry::Refresh => tr!("maps.button.refresh"),
                                Retry::Load => tr!("widgets.store_error.load"),
                                Retry::Query | Retry::Sync => tr!("widgets.store_error.retry"),
                            })
                            .on_click(move |_, _, cx| match retry {
                                Retry::Query => gamebanana.update(cx, |tab, cx| tab.retry(cx)),
                                Retry::Sync | Retry::Load => start_maps_sync(cx),
                                Retry::Refresh => {
                                    // A page already gone has no list left to refresh.
                                    let _ = page.update(cx, |page, cx| page.refresh(true, cx));
                                }
                            }),
                    )
                })
                .into_any_element()
        };
        self.grid.render(item, empty).into_any_element()
    }
}

// Whether GameBanana can page further. Before its first page lands the section draws empty,
// and a near-end asked then would be remembered and read a second page unprompted.
fn has_more(tab: &GbMapsTab) -> bool {
    tab.is_loaded() && !tab.is_end()
}
