//! The Sound Store page: GameBanana sounds with v5's category pills and sync banner.

pub mod body;
pub mod card;
pub mod model;

use std::rc::Rc;

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, TestSupportExt as _, WeakEntity, Window, div, px,
};
use tf2tools_core::{GbId, StoreCard, StoreItemId, StoreKind};

use crate::audio::player::{PLAYER_CLEARANCE, PlayState, Player, sound_player};
use crate::i18n::tr;
use crate::ids;
use crate::pages::common::filter_badge;
use crate::shell::CONTENT_PADDING;
use crate::shell::route::Page;
use crate::store_download::{DownloadEvent, SessionDownloads, StoreDownloads};
use crate::store_grid::{CardRenderer, CardSize, StoreGrid, StoreGridConfig, tag_handler};
use crate::store_preview::{parse_preview_key, preview_key};
use crate::sync::sync_hub;
use crate::widgets::card_grid::GRID_GAP;
use crate::widgets::labelled;
use crate::widgets::scroll::scroll_area;
use crate::widgets::sync_banner::sync_banner;
use card::{CardState, sound_card};
use model::{Category, LibraryMark};

const KIND: StoreKind = StoreKind::Sounds;
/// v5's sound card height.
const CARD_HEIGHT: f32 = 382.;

/// The Sound Store. Search, sort, count and paging belong to the grid, which this page lays out
/// in v5's rows around the sync banner and category pills; its previews play through the app's
/// one player.
pub struct SoundStorePage {
    grid: Entity<StoreGrid>,
    player: Entity<Player>,
    category: Category,
    downloaded: SessionDownloads,
    /// The key and phase of the preview the cards last drew as loading or playing.
    playing_key: Option<(SharedString, PlayState)>,
    scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl SoundStorePage {
    /// Needs the `Services` global; the grid is `StoreGridConfig::new(Sounds)` with 382 px cards.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // The player comes first so each card can read what plays and start its preview.
        let player = sound_player(window, cx);
        let weak = player.downgrade();
        let downloaded = SessionDownloads::new(KIND);
        let render: CardRenderer = {
            let downloaded = downloaded.clone();
            // A tag chip narrows this page's grid to that tag, replacing any tag already set.
            let on_tag = tag_handler(cx.entity().downgrade(), |page: &Self| &page.grid);
            Rc::new(move |card, _, window, cx| {
                let state = CardState {
                    playing: card_playing(&weak, card, cx),
                    mark: LibraryMark::of(downloaded.in_library(card), card.partly_in_library),
                };
                sound_card(card, state, &weak, Rc::clone(&on_tag), window, cx)
            })
        };
        // The page always shows the player, so the last row keeps room to scroll clear of it.
        let config = StoreGridConfig {
            card: CardSize::Fixed(px(CARD_HEIGHT)),
            foot: PLAYER_CLEARANCE,
            ..StoreGridConfig::new(KIND).external_toolbar().with_filters()
        };
        let grid = cx.new(|cx| StoreGrid::new(config, render, window, cx));
        // The banner follows the hub's sounds progress; without a hub there is no banner.
        let mut subscriptions: Vec<Subscription> = sync_hub(cx)
            .map(|hub| cx.observe(&hub, |_, _, cx| cx.notify()))
            .into_iter()
            .collect();
        // A play, its bytes landing, a stop or a failure flips a card's icon and the open
        // detail's preview button; the detail does not observe the player, so the whole window
        // redraws. Any other player change (the volume) leaves both alone.
        subscriptions.push(cx.observe_in(
            &player,
            window,
            |page: &mut Self, player, window, cx| {
                let player = player.read(cx);
                let key = player
                    .now_playing()
                    .and_then(|p| Some((p.key.clone(), player.state_of(&p.key)?)));
                if key == page.playing_key {
                    return;
                }
                page.playing_key = key;
                page.grid.update(cx, |_, cx| cx.notify());
                window.refresh();
            },
        ));
        // The page draws the grid's search row, count and the banner's rows suffix, so it
        // redraws when the grid changes; the pills follow the grid's category, which the
        // no-match card's Clear filters can reset.
        subscriptions.push(cx.observe(&grid, |page, grid, cx| {
            page.category = Category::of(grid.read(cx).category());
            cx.notify();
        }));
        subscriptions.extend(downloaded.track(&grid, cx));
        // A pick from a pack may leave part of it out, which only the library can say, so a
        // finished sound download re-reads the cards' shares.
        if let Some(downloads) = StoreDownloads::global(cx) {
            let observed = grid.clone();
            subscriptions.push(cx.subscribe(&downloads, move |_, _, event, cx| {
                if let DownloadEvent::Finished { target } = event
                    && target.kind == KIND
                {
                    observed.update(cx, |grid, cx| grid.refresh(cx));
                }
            }));
        }
        Self {
            grid,
            player,
            category: Category::All,
            downloaded,
            playing_key: None,
            scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    /// The store card grid this page draws and queries.
    pub fn grid(&self) -> &Entity<StoreGrid> {
        &self.grid
    }

    /// The page's scroll; it moves only when the window cannot fit the filters and a card row.
    pub fn page_scroll(&self) -> ScrollHandle {
        self.scroll.clone()
    }

    /// The app's floating player; a preview keeps playing after the page hides.
    pub fn player(&self) -> &Entity<Player> {
        &self.player
    }

    /// Hides or shows the page's grid (see `StoreGrid::set_hidden`).
    pub fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        self.grid.update(cx, |grid, cx| grid.set_hidden(hidden, cx));
    }

    /// The GameBanana id whose preview plays, if any.
    pub fn playing(&self, cx: &App) -> Option<GbId> {
        parse_preview_key(&self.player.read(cx).now_playing()?.key)
    }

    /// `card.in_library`, or downloaded from the store this session.
    pub fn is_in_library(&self, card: &StoreCard) -> bool {
        self.downloaded.in_library(card)
    }

    pub fn category(&self) -> Category {
        self.category
    }

    /// Selects a pill and filters the grid by its store category.
    pub fn set_category(&mut self, category: Category, cx: &mut Context<Self>) {
        self.category = category;
        let filter = category.filter().map(str::to_owned);
        self.grid
            .update(cx, |grid, cx| grid.set_category(filter, cx));
        cx.notify();
    }

    // "Category:" and v5's FilterBadge per category; the selected one is filled.
    fn pills(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = div()
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .text_color(cx.theme().muted_foreground)
            .child(tr!("sound_store.category.title"));
        let mut pill = |category: Category| {
            filter_badge(
                ids::store_category(category.slug()),
                category == self.category,
                category.label(),
                window,
                cx,
            )
            .cursor_pointer()
            .on_click(cx.listener(move |page, _, _, cx| page.set_category(category, cx)))
        };
        let pills = h_flex()
            .gap_1()
            .items_center()
            .children(Category::ALL.map(&mut pill));
        h_flex().gap_2().items_center().child(label).child(pills)
    }

    // v5's filter row: the pills left and the grid's Sort pushed to the right edge.
    fn filter_row(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sort = self.grid.read(cx).sort_control(cx);
        h_flex()
            .flex_wrap()
            .gap_4()
            .items_center()
            .child(self.pills(window, cx))
            .child(div().ml_auto().child(sort))
    }
}

// Where `card`'s preview is in the player, if it holds it; a dropped player plays nothing.
fn card_playing(player: &WeakEntity<Player>, card: &StoreCard, cx: &App) -> Option<PlayState> {
    let (Some(player), StoreItemId::GameBanana(id)) = (player.upgrade(), &card.id) else {
        return None;
    };
    player.read(cx).state_of(&preview_key(*id))
}

impl Render for SoundStorePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The grid never gets shorter than one card row; a short window scrolls the whole page
        // to reach it, as on HUDs, so the filter rows never squeeze it.
        let content = v_flex()
            .id(ids::page(Page::SoundStore))
            .test_support()
            .relative()
            .size_full()
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .p(CONTENT_PADDING)
            .gap_6()
            .children(sync_banner(KIND, self.grid.read(cx).total() > Some(0), cx))
            .child(labelled(
                div().text_sm().text_color(cx.theme().muted_foreground),
                ids::SOUND_STORE_SOURCE,
                tr!("sound_store.source"),
            ))
            .child(self.grid.update(cx, |grid, cx| grid.search_row(window, cx)))
            .child(self.filter_row(window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h(px(CARD_HEIGHT) + GRID_GAP)
                    .child(self.grid.clone()),
            );
        scroll_area(ids::page_scrollbar(Page::SoundStore), &self.scroll, content).size_full()
    }
}
