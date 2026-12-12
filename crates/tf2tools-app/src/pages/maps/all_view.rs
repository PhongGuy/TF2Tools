//! The Maps page's All source: serveme.tf's maps by most played as table rows, then
//! GameBanana's synced maps as cards, drawn as two sections of one `SectionedGrid`.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Pixels,
    Styled as _, Subscription, Window, div, px,
};

use super::gb_tab::GbMapsTab;
use super::model::{MapRow, MapSort, visible};
use super::{MapsPage, ROW_HEIGHT};
use crate::i18n::tr;
use crate::ids;
use crate::pages::addon_store::card::card_height;
use crate::shell::route::Page;
use crate::widgets::labelled;
use crate::widgets::sectioned_grid::{Scroll, SectionLayout, SectionSpec, SectionedGrid};

const STORE: Page = Page::Maps;
/// The section keys, in section order.
const KEYS: [&str; 2] = ["serveme", "gamebanana"];

/// What the sections were last built from, so a notify rebuilds only on a real change.
#[derive(Default, PartialEq)]
struct Built {
    serveme_total: Option<u64>,
    serveme_len: usize,
    gb_generation: u64,
    gb_len: usize,
    gb_total: Option<u64>,
    gb_more: bool,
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
        let subscriptions = vec![
            cx.subscribe(&search, |page, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    page.refresh_all(cx);
                }
            }),
            // An image landing notifies too; only a changed query, page or count rebuilds.
            cx.observe(&gamebanana, |page, _, cx| {
                if let Some(all) = page.all.as_mut() {
                    all.rebuild_if_changed(cx);
                }
                cx.notify();
            }),
        ];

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
            _subscriptions: subscriptions,
        };
        all.serveme_total = loaded.then_some(all.shown.len() as u64);
        all.rebuild(Scroll::Top, cx);
        all
    }

    pub fn gamebanana(&self) -> &Entity<GbMapsTab> {
        &self.gamebanana
    }

    pub fn grid(&self) -> &SectionedGrid {
        &self.grid
    }

    pub fn search_input(&self) -> &Entity<InputState> {
        &self.search
    }

    /// The page's row indexes the serveme section lists, in order.
    pub(super) fn shown(&self) -> &[usize] {
        &self.shown
    }

    /// Re-sorts the serveme section only when All's search or the page's rows changed, since
    /// sorting thousands of rows on every GameBanana notify would stall the frame.
    pub(super) fn follow_serveme(
        &mut self,
        rows: &[MapRow],
        rows_version: u64,
        loaded: bool,
        cx: &mut Context<MapsPage>,
    ) {
        let query = self.search.read(cx).value().to_string();
        if query != self.query || rows_version != self.rows_version {
            self.shown = visible(rows, &query, MapSort::MostPlayed);
            self.query = query;
            self.rows_version = rows_version;
        }
        self.serveme_total = loaded.then_some(self.shown.len() as u64);
        self.rebuild_if_changed(cx);
    }

    // Rebuilds where the player is when either section's contents moved.
    fn rebuild_if_changed(&mut self, cx: &mut Context<MapsPage>) {
        if self.snapshot(cx) != self.built {
            self.rebuild(Scroll::Keep, cx);
        }
    }

    fn snapshot(&self, cx: &App) -> Built {
        let tab = self.gamebanana.read(cx);
        Built {
            serveme_total: self.serveme_total,
            serveme_len: self.shown.len(),
            gb_generation: tab.generation(),
            gb_len: tab.cards().len(),
            gb_total: tab.shown(),
            gb_more: has_more(tab),
        }
    }

    // Rebuilds both sections, then asks again for the drawn cards' images, since identical
    // row ranges after a rebuild do not re-fire `on_visible`.
    fn rebuild(&mut self, scroll: Scroll, cx: &mut Context<MapsPage>) {
        self.built = self.snapshot(cx);
        let compact = Rc::clone(&self.compact);
        let serveme = SectionSpec::new(
            KEYS[0],
            "serveme.tf",
            SectionLayout::Table {
                row_height: px(ROW_HEIGHT),
            },
            self.built.serveme_len,
        )
        .total(self.built.serveme_total)
        .caption(move |cx| MapsPage::column_titles(compact.get(), cx).into_any_element());
        let gamebanana = SectionSpec::new(
            KEYS[1],
            "GameBanana",
            SectionLayout::cards(|width| card_height(width, false)),
            self.built.gb_len,
        )
        .total(self.built.gb_total)
        .more(self.built.gb_more);
        self.grid.set_sections(vec![serveme, gamebanana], scroll);
        self.forward_visible(cx);
    }

    // Hands GameBanana the cards the grid drew of its section; the table needs no images.
    fn forward_visible(&self, cx: &mut Context<MapsPage>) {
        let range = self
            .visible
            .iter()
            .find(|(section, _)| *section == 1)
            .map_or(0..0, |(_, range)| range.clone());
        self.gamebanana
            .update(cx, |tab, cx| tab.set_visible(range, cx));
    }

    /// The grid with serveme rows read from the page as the list lays out, and GameBanana
    /// cards drawn by the tab.
    pub(super) fn render_grid(&mut self, has_tf2: bool, cx: &mut Context<MapsPage>) -> AnyElement {
        let page = cx.entity().downgrade();
        let gamebanana = self.gamebanana.clone();
        let item =
            move |section: usize, ix: usize, _: Pixels, window: &mut Window, cx: &mut App| {
                if section == 1 {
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
        let empty = |section: usize, _: &mut Window, cx: &mut App| -> AnyElement {
            let key = KEYS[section.min(1)];
            let text = if section == 0 {
                tr!("maps.empty.no_match")
            } else {
                tr!("maps.gb.empty")
            };
            h_flex()
                .text_sm()
                .child(labelled(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(cx.theme().muted_foreground),
                    ids::store_section_empty(STORE, key),
                    text,
                ))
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
