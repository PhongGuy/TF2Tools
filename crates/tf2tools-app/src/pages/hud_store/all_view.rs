//! The HUD Store's All view: one search over the curated HUDs, then GameBanana's HUDs by Most
//! Liked, drawn as two sections of one `SectionedGrid` that pages GameBanana at its end.

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, Styled as _, Subscription, TestSupportExt as _, Window,
    div, px,
};
use tf2tools_core::{StoreItemId, StoreKind};

use super::bodies::OnFacet;
use super::curated_tab::{CuratedTab, card_height};
use super::gamebanana_tab::hud_card_renderer;
use crate::i18n::tr;
use crate::ids;
use crate::shell::route::Page;
use crate::store_detail::OnTag;
use crate::store_download::SessionDownloads;
use crate::store_grid::{StoreGrid, StoreGridConfig};
use crate::widgets::labelled;
use crate::widgets::search::search_input;
use crate::widgets::sectioned_grid::{Scroll, SectionLayout, SectionSpec, SectionedGrid};

const STORE: Page = Page::HudStore;
/// The section keys, in section order.
const KEYS: [&str; 2] = ["curated", "gamebanana"];
/// The text under a GameBanana HUD card's 16:9 thumbnail, as the GameBanana tab draws it.
const GB_TEXT_HEIGHT: Pixels = px(317.);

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
}

/// The All view. Both sources load on their own; this draws them and routes the search.
pub struct AllView {
    search: Entity<InputState>,
    curated: Entity<CuratedTab>,
    gamebanana: Entity<StoreGrid>,
    grid: SectionedGrid,
    built: Built,
    /// The item ranges the grid last drew, per section.
    visible: Vec<(usize, Range<usize>)>,
    hidden: bool,
    _subscriptions: Vec<Subscription>,
}

impl AllView {
    /// Needs `Services`. Builds `CuratedTab::for_all` and an undrawn `StoreGrid`
    /// (GameBananaHuds, `image_card(px(317.))`, Most Liked) and starts both loading.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("store_grid.search.huds"))
                .clean_on_escape()
        });
        let curated = cx.new(|cx| CuratedTab::for_all(window, cx));
        let downloaded = SessionDownloads::new(StoreKind::GameBananaHuds);
        // Task 5 routes the card chips; until then they do nothing here.
        let on_tag: OnTag = Rc::new(|_, _, _| {});
        let render = hud_card_renderer(downloaded.clone(), on_tag);
        let config = StoreGridConfig::new(StoreKind::GameBananaHuds).image_card(GB_TEXT_HEIGHT);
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
            grid,
            built: Built::default(),
            visible: Vec::new(),
            hidden: false,
            _subscriptions: subscriptions,
        };
        view.rebuild(Scroll::Top, cx);
        view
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

    /// Hides or shows both sources with the page; see their own `set_hidden`.
    pub fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        self.hidden = hidden;
        self.curated
            .update(cx, |tab, cx| tab.set_hidden(hidden, cx));
        self.gamebanana
            .update(cx, |grid, cx| grid.set_hidden(hidden, cx));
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
        let searched = curated_search != built.curated_search || gb_search != built.gb_search;
        let curated_changed =
            curated_ids != built.curated_ids || curated_total != built.curated_total;
        let appended = generation == built.gb_generation
            && len >= built.gb_len
            && (built.gb_len == 0
                || gb.cards().get(built.gb_len - 1).map(|card| &card.id) == built.gb_last.as_ref());

        if searched {
            self.rebuild(Scroll::Top, cx);
        } else if curated_changed || !appended {
            self.rebuild(Scroll::Keep, cx);
        } else {
            self.grid.extend_last(len, more, total);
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
            SectionLayout::cards(|width| width * (9. / 16.) + GB_TEXT_HEIGHT),
            gb.cards().len(),
        )
        .total(gb.shown())
        .more(has_more(gb));
        self.grid.set_sections(vec![curated, gamebanana], scroll);
        self.forward_visible(cx);
    }

    // Records the GameBanana query and cards the sections now hold.
    fn note_gamebanana(&mut self, cx: &App) {
        let gb = self.gamebanana.read(cx);
        self.built.gb_search = gb.search().to_string();
        self.built.gb_generation = gb.generation();
        self.built.gb_len = gb.cards().len();
        self.built.gb_last = gb.cards().last().map(|card| card.id.clone());
    }

    // Hands each source the items the grid drew of its section; an undrawn section wants none.
    fn forward_visible(&self, cx: &mut Context<Self>) {
        if self.hidden {
            return;
        }
        let range = |section: usize| {
            self.visible
                .iter()
                .find(|(s, _)| *s == section)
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
        let muted = cx.theme().muted_foreground;
        let search = div()
            .id(ids::STORE_SEARCH)
            .test_support()
            .w(px(288.))
            .child(search_input(&self.search, ids::STORE_SEARCH_CLEAR, muted, cx).h_9());

        let cards = self.curated.read(cx).cards();
        let gamebanana = self.gamebanana.clone();
        // Task 5 routes the flag chips; until then they do nothing here.
        let on_facet: OnFacet = Rc::new(|_, _, _, _| {});
        let item =
            move |section: usize, ix: usize, _: Pixels, window: &mut Window, cx: &mut App| {
                match section {
                    0 if ix < cards.len() => cards.render(ix, &on_facet, window, cx),
                    0 => div().into_any_element(),
                    _ => StoreGrid::card_cell(&gamebanana, ix, window, cx),
                }
            };
        let empty = move |section: usize, _: &mut Window, _: &mut App| -> AnyElement {
            labelled(
                div().text_sm().text_color(muted),
                ids::store_section_empty(STORE, KEYS[section.min(1)]),
                tr!("store_grid.no_match.search.huds"),
            )
            .into_any_element()
        };

        v_flex().size_full().gap_6().child(search).child(
            div()
                .flex_1()
                .min_h_0()
                .child(self.grid.render(item, empty)),
        )
    }
}
