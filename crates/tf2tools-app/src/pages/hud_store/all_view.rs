//! The HUD Store's All view: one search over the curated HUDs, then GameBanana's HUDs by Most
//! Liked, drawn as two sections of one `SectionedGrid` that pages GameBanana at its end.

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
use tf2tools_core::{StoreItemId, StoreKind};

use super::bodies::OnFacet;
use super::curated::Facet;
use super::curated_tab::{CuratedTab, card_height};
use super::gamebanana_tab::hud_card_renderer;
use crate::favorites::favorites_toggle;
use crate::gb_card::CARD_TEXT_HEIGHT;
use crate::i18n::tr;
use crate::ids;
use crate::pages::common::empty_state_with_action;
use crate::shell::route::Page;
use crate::store_detail::OnTag;
use crate::store_download::SessionDownloads;
use crate::store_grid::{StoreGrid, StoreGridConfig};
use crate::store_quick_download::{QuickDownload, redraw_on_listing};
use crate::sync::sync_hub;
use crate::widgets::labelled;
use crate::widgets::search::search_input;
use crate::widgets::sectioned_grid::{Scroll, SectionLayout, SectionSpec, SectionedGrid};
use crate::widgets::store_header::StoreHeader;

const STORE: Page = Page::HudStore;
/// The section keys, in section order.
const KEYS: [&str; 2] = ["curated", "gamebanana"];

/// What the sections were last built from, so a source's notify rebuilds only on a real change.
#[derive(Default)]
struct Built {
    curated_search: String,
    curated_ids: Vec<String>,
    curated_total: Option<u64>,
    gb_search: String,
    gb_generation: u64,
    gb_len: usize,
    gb_last: Option<StoreItemId>,
    gb_busy: bool,
}

/// A card chip clicked in All, for the page to open the chip's own source narrowed to it.
#[derive(Clone, Debug, PartialEq)]
pub enum AllViewEvent {
    /// A GameBanana card's tag: the GameBanana source filtered by that tag.
    Tag(String),
    /// A curated card's flag or tag: the Curated source with that facet value selected.
    Facet(Facet, String),
}

/// What a section's Retry does, picked when its empty line is drawn.
#[derive(Clone, Copy)]
enum Retry {
    /// Re-runs the GameBanana grid's failed query.
    Query,
    /// Starts a GameBanana HUD sync again after one failed.
    Sync,
    /// Starts the first GameBanana HUD sync, for a store never loaded.
    Load,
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
    search: Entity<InputState>,
    curated: Entity<CuratedTab>,
    gamebanana: Entity<StoreGrid>,
    // The GameBanana cards' file listing in flight, dropped when the view hides.
    quick: Entity<QuickDownload>,
    grid: SectionedGrid,
    built: Built,
    /// The item ranges the grid last drew, per section.
    visible: Vec<(usize, Range<usize>)>,
    hidden: bool,
    /// Whether both sections list only starred HUDs.
    favorites_only: bool,
    /// The source (an index into `KEYS`) of each section the grid holds. Favorites leaves out
    /// a source with nothing starred, so a grid section is not always its source.
    drawn: Vec<usize>,
    on_facet: OnFacet,
    /// Whether the sync hub is observed yet; a hub installed after the view is picked up at
    /// the next render, so the empty lines follow its syncs either way.
    hub_observed: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<AllViewEvent> for AllView {}

impl AllView {
    /// Needs `Services`. Builds `CuratedTab::for_all` and an undrawn `StoreGrid`
    /// (GameBananaHuds, `image_card(CARD_TEXT_HEIGHT)`, Most Liked) and starts both loading.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("store_grid.search.huds"))
                .clean_on_escape()
        });
        let curated = cx.new(|cx| CuratedTab::for_all(window, cx));
        let downloaded = SessionDownloads::new(StoreKind::GameBananaHuds);
        // Card chips ask the page to open their own source. The handlers live in closures the
        // view owns, so they hold it weakly.
        let this = cx.entity().downgrade();
        let on_tag: OnTag = Rc::new(move |tag, _, cx| {
            let _ = this.update(cx, |_, cx| cx.emit(AllViewEvent::Tag(tag.to_owned())));
        });
        let this = cx.entity().downgrade();
        let on_facet: OnFacet = Rc::new(move |facet, value, _, cx| {
            let _ = this.update(cx, |_, cx| {
                cx.emit(AllViewEvent::Facet(facet, value.to_owned()))
            });
        });
        let (render, quick) = hud_card_renderer(downloaded.clone(), on_tag, cx);
        let config = StoreGridConfig::new(StoreKind::GameBananaHuds).image_card(CARD_TEXT_HEIGHT);
        let gamebanana = cx.new(|cx| StoreGrid::new(config, render, window, cx));

        let mut subscriptions = vec![
            cx.subscribe(&search, |view, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    view.set_search(text, cx);
                }
            }),
            cx.observe(&curated, |view, _, cx| {
                view.refresh(cx);
                cx.notify();
            }),
            cx.observe(&gamebanana, |view, _, cx| {
                view.refresh(cx);
                cx.notify();
            }),
        ];
        subscriptions.extend(downloaded.track(&gamebanana, cx));
        subscriptions.push(redraw_on_listing(&quick, &gamebanana, cx));

        let mut grid = SectionedGrid::new(STORE, ids::STORE_GRID, Vec::new());
        let this = cx.entity().downgrade();
        grid.on_near_end(move |cx| {
            let _ = this.update(cx, |view, cx| {
                view.gamebanana.update(cx, |grid, cx| grid.load_more(cx));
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
            search,
            curated,
            gamebanana,
            quick,
            grid,
            built: Built::default(),
            visible: Vec::new(),
            hidden: false,
            favorites_only: false,
            drawn: Vec::new(),
            on_facet,
            hub_observed: false,
            _subscriptions: subscriptions,
        };
        view.observe_hub(cx);
        view.rebuild(Scroll::Top, cx);
        view
    }

    /// Draws the sections as one block in `page`, the scroll handle of the page div this view
    /// sits in, so the cards scroll with the page.
    pub fn set_page(&mut self, page: ScrollHandle) {
        self.grid.set_page(page);
    }

    pub fn curated(&self) -> &Entity<CuratedTab> {
        &self.curated
    }

    pub fn gamebanana(&self) -> &Entity<StoreGrid> {
        &self.gamebanana
    }

    pub fn grid(&self) -> &SectionedGrid {
        &self.grid
    }

    /// Filters curated at once and GameBanana after the store grid's debounce.
    pub fn set_search(&mut self, text: String, cx: &mut Context<Self>) {
        self.curated
            .update(cx, |tab, cx| tab.set_search(text.clone(), cx));
        self.gamebanana
            .update(cx, |grid, cx| grid.search_typed(text, cx));
    }

    /// Whether the Favorites filter is on.
    pub fn favorites_only(&self) -> bool {
        self.favorites_only
    }

    /// Lists only starred HUDs in both sections, or every HUD again, from the top.
    pub fn set_favorites_only(&mut self, on: bool, cx: &mut Context<Self>) {
        if on == self.favorites_only {
            return;
        }
        self.favorites_only = on;
        self.curated
            .update(cx, |tab, cx| tab.set_favorites_only(on, cx));
        self.gamebanana
            .update(cx, |grid, cx| grid.set_favorites_only(on, cx));
        self.rebuild(Scroll::Top, cx);
        cx.notify();
    }

    // The sources the grid draws: both, but under Favorites a source that has loaded with
    // nothing starred is left out. One still loading or failed keeps its line.
    fn sources(&self, cx: &App) -> Vec<usize> {
        if !self.favorites_only {
            return vec![0, 1];
        }
        let curated = self.curated.read(cx);
        let gb = self.gamebanana.read(cx);
        let empty = [
            curated.is_loaded() && curated.load_error().is_none() && curated.shown_ids().is_empty(),
            gb.is_loaded() && gb.error().is_none() && gb.cards().is_empty(),
        ];
        (0..KEYS.len()).filter(|&source| !empty[source]).collect()
    }

    // What Favorites shows in place of the grid once neither source has a starred HUD to list.
    fn favorites_empty(&self, cx: &App) -> AnyElement {
        let (title, hint) = if self.built.curated_search.trim().is_empty() {
            (
                tr!("store_grid.favorites.empty"),
                tr!("store_grid.favorites.empty_hint"),
            )
        } else {
            (
                tr!("store_grid.no_match.search.huds"),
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

    /// Hides or shows both sources with the page; see their own `set_hidden`.
    pub fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        self.hidden = hidden;
        // A card's file listing in flight goes too, so nothing starts or opens behind the player.
        if hidden {
            self.quick.update(cx, |quick, cx| quick.cancel(cx));
        }
        self.curated
            .update(cx, |tab, cx| tab.set_hidden(hidden, cx));
        // A chip click leaves All under a still pointer, so the cards never report it gone;
        // hiding lets go of the hold, and the owed re-read runs once All shows again.
        self.gamebanana.update(cx, |grid, cx| {
            grid.set_hidden(hidden, cx);
            if hidden {
                grid.set_pointer_over(false, cx);
            }
        });
        // The grid keeps its drawn ranges, so nothing re-fires `on_visible` on return; ask
        // for the drawn cards' images here, including any scroll made while hidden.
        if !hidden {
            self.forward_visible(cx);
        }
    }

    // Redraws on every hub change once a hub exists, so a section's syncing line follows it.
    fn observe_hub(&mut self, cx: &mut Context<Self>) {
        if self.hub_observed {
            return;
        }
        if let Some(hub) = sync_hub(cx) {
            self._subscriptions
                .push(cx.observe(&hub, |_, _, cx| cx.notify()));
            self.hub_observed = true;
        }
    }

    // The curated section's empty line, first matching state wins: loading, a failed read,
    // an empty store (syncing or not), then a search or filter that hides every HUD.
    fn curated_empty(&self, muted: Hsla, cx: &App) -> EmptyLine {
        let tab = self.curated.read(cx);
        let text = if !tab.is_loaded() {
            tr!("store_grid.loading")
        } else if tab.load_error().is_some() {
            tr!("hud_store.curated.unloaded")
        } else if tab.is_store_empty() && tab.is_syncing(cx) {
            tr!("store_grid.syncing.huds")
        } else if tab.is_store_empty() {
            tr!("hud_store.curated.unloaded")
        } else {
            tr!("store_grid.no_match.search.huds")
        };
        EmptyLine {
            text,
            color: muted,
            retry: None,
        }
    }

    // The GameBanana section's empty line: loading, a failed query with Retry, an empty store
    // that is loading, failed to load or was never loaded, then a search that matches nothing.
    fn gamebanana_empty(&self, muted: Hsla, cx: &App) -> EmptyLine {
        let gb = self.gamebanana.read(cx);
        let line = |text, retry| EmptyLine {
            text,
            color: muted,
            retry,
        };
        if !gb.is_loaded() {
            return line(tr!("store_grid.loading"), None);
        }
        if let Some(error) = gb.error() {
            return EmptyLine {
                text: error,
                color: cx.theme().danger,
                retry: Some(Retry::Query),
            };
        }
        if gb.total() == Some(0) {
            let hub = sync_hub(cx).map(|hub| hub.read(cx));
            if hub.is_some_and(|hub| hub.is_running(StoreKind::GameBananaHuds)) {
                return line(tr!("store_grid.syncing.huds"), None);
            }
            if let Some(error) = hub.and_then(|hub| hub.failure(StoreKind::GameBananaHuds)) {
                return EmptyLine {
                    text: error,
                    color: cx.theme().danger,
                    retry: Some(Retry::Sync),
                };
            }
            return line(tr!("widgets.store_error.not_loaded"), Some(Retry::Load));
        }
        line(tr!("store_grid.no_match.search.huds"), None)
    }

    // Brings the sections in line with both sources. A new search starts at the top; a
    // GameBanana page that only adds cards after the old last one appends; anything else
    // (a curated change, a re-query that moved cards) rebuilds where the player is.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let (curated_search, curated_ids, curated_total) = {
            let tab = self.curated.read(cx);
            let ids = tab.shown_ids();
            let total = tab.is_loaded().then_some(ids.len() as u64);
            (tab.filter().search.clone(), ids, total)
        };
        let gb = self.gamebanana.read(cx);
        let (gb_search, generation, len) = (gb.search(), gb.generation(), gb.cards().len());
        let (more, total) = (has_more(gb), gb.shown());
        let built = &self.built;
        // `extend_last` carries no busy mark, so the spinner coming or going rebuilds in place.
        let busy_changed = gb.is_searching() != built.gb_busy;
        let searched = curated_search != built.curated_search || gb_search != built.gb_search;
        let curated_changed =
            curated_ids != built.curated_ids || curated_total != built.curated_total;
        let appended = generation == built.gb_generation
            && len >= built.gb_len
            && (built.gb_len == 0
                || gb.cards().get(built.gb_len - 1).map(|card| &card.id) == built.gb_last.as_ref());

        // GameBanana ends the grid whenever it is drawn, so only then can it grow in place.
        let last_drawn = self.drawn.last() == Some(&1);
        let regrouped = self.sources(cx) != self.drawn;
        if searched {
            self.rebuild(Scroll::Top, cx);
        } else if curated_changed || busy_changed || !appended || regrouped {
            self.rebuild(Scroll::Keep, cx);
        } else {
            if last_drawn {
                self.grid.extend_last(len, more, total);
            }
            self.note_gamebanana(cx);
        }
    }

    // Rebuilds both sections from the sources' current state, then asks again for the drawn
    // cards' images, since identical row ranges after a rebuild do not re-fire `on_visible`.
    fn rebuild(&mut self, scroll: Scroll, cx: &mut Context<Self>) {
        let tab = self.curated.read(cx);
        self.built.curated_search = tab.filter().search.clone();
        self.built.curated_ids = tab.shown_ids();
        self.built.curated_total = tab
            .is_loaded()
            .then_some(self.built.curated_ids.len() as u64);
        self.note_gamebanana(cx);

        let gb = self.gamebanana.read(cx);
        let curated = SectionSpec::new(
            KEYS[0],
            tr!("hud_store.source.curated"),
            SectionLayout::cards(card_height),
            self.built.curated_ids.len(),
        )
        .total(self.built.curated_total);
        let gamebanana = SectionSpec::new(
            KEYS[1],
            "GameBanana",
            SectionLayout::cards(|width| width * (9. / 16.) + CARD_TEXT_HEIGHT),
            gb.cards().len(),
        )
        .total(gb.shown())
        .more(has_more(gb))
        .busy(gb.is_searching());
        let specs = [curated, gamebanana];
        self.drawn = self.sources(cx);
        let sections = self.drawn.iter().map(|&s| specs[s].clone()).collect();
        self.grid.set_sections(sections, scroll);
        self.forward_visible(cx);
    }

    // Records the GameBanana query and cards the sections now hold.
    fn note_gamebanana(&mut self, cx: &App) {
        let gb = self.gamebanana.read(cx);
        self.built.gb_search = gb.search().to_string();
        self.built.gb_generation = gb.generation();
        self.built.gb_len = gb.cards().len();
        self.built.gb_last = gb.cards().last().map(|card| card.id.clone());
        self.built.gb_busy = gb.is_searching();
    }

    // Hands each source the items the grid drew of its section; an undrawn section wants none.
    fn forward_visible(&self, cx: &mut Context<Self>) {
        if self.hidden {
            return;
        }
        let range = |source: usize| {
            self.visible
                .iter()
                .find(|(section, _)| self.drawn.get(*section) == Some(&source))
                .map_or(0..0, |(_, range)| range.clone())
        };
        let (curated, gamebanana) = (range(0), range(1));
        self.curated
            .update(cx, |tab, cx| tab.set_visible(curated, cx));
        self.gamebanana
            .update(cx, |grid, cx| grid.set_visible(gamebanana, cx));
    }
}

// Whether GameBanana can page further. Before its first page lands the section draws empty,
// and a near-end asked then would be remembered and read a second page unprompted.
fn has_more(gb: &StoreGrid) -> bool {
    gb.is_loaded() && !gb.is_end()
}

impl Render for AllView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.observe_hub(cx);
        let muted = cx.theme().muted_foreground;
        let search = div()
            .id(ids::STORE_SEARCH)
            .test_support()
            .w_full()
            .child(search_input(&self.search, ids::STORE_SEARCH_CLEAR, muted, cx).h_9());

        let cards = self.curated.read(cx).cards();
        let gamebanana = self.gamebanana.clone();
        let on_facet = Rc::clone(&self.on_facet);
        // The grid numbers the sections it holds; `drawn` gives each one's source.
        let drawn = self.drawn.clone();
        let source = move |section: usize| drawn.get(section).copied().unwrap_or(1);
        let of = source.clone();
        let item = move |section: usize,
                         ix: usize,
                         _: Pixels,
                         window: &mut Window,
                         cx: &mut App| {
            match of(section) {
                0 if ix < cards.len() => cards.render(ix, &on_facet, window, cx),
                0 => div().into_any_element(),
                _ => StoreGrid::card_cell(&gamebanana, ix, window, cx),
            }
        };
        let lines = [
            self.curated_empty(muted, cx),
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
                            .label(match retry {
                                Retry::Load => tr!("widgets.store_error.load"),
                                Retry::Query | Retry::Sync => tr!("widgets.store_error.retry"),
                            })
                            .on_click(move |_, _, cx| match retry {
                                Retry::Query => gamebanana.update(cx, |grid, cx| grid.retry(cx)),
                                Retry::Sync | Retry::Load => {
                                    if let Some(hub) = sync_hub(cx) {
                                        hub.update(cx, |hub, cx| {
                                            hub.start(StoreKind::GameBananaHuds, true, cx);
                                        });
                                    }
                                }
                            }),
                    )
                })
                .into_any_element()
        };

        // The pointer over the cards holds GameBanana's sync re-reads, as on the GameBanana tab,
        // so no card moves under it. The grid grows with its rows and the page scrolls it.
        let on = self.favorites_only;
        let favorites = favorites_toggle(ids::store_all_favorites(STORE), on)
            .on_click(cx.listener(move |view, _, _, cx| view.set_favorites_only(!on, cx)));
        let header = StoreHeader::new().search(search).favorites(favorites);
        if on && self.drawn.is_empty() {
            let nothing = self.favorites_empty(cx);
            return v_flex().w_full().gap_6().child(header).child(nothing);
        }
        v_flex().w_full().gap_6().child(header).child(
            div()
                .id(ids::STORE_GRID_AREA)
                .on_hover(cx.listener(|view, over: &bool, _, cx| {
                    view.gamebanana
                        .update(cx, |grid, cx| grid.set_pointer_over(*over, cx));
                }))
                .child(self.grid.render(item, empty)),
        )
    }
}
