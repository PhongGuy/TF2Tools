//! The Sound Store page: GameBanana sounds under the shared store header, with a category
//! group beside Sort.

pub mod body;
pub mod card;
pub mod model;

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonGroup};
use gpui_kit::component::{ActiveTheme as _, Selectable as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, TestSupportExt as _, WeakEntity, Window, div, px,
};
use tf2tools_core::{GbId, StoreCard, StoreItemId, StoreKind};

use crate::audio::player::{PLAYER_CLEARANCE, PlayState, Player, sound_player};
use crate::gb_card::OpenCard;
use crate::i18n::tr;
use crate::ids;
use crate::shell::CONTENT_PADDING;
use crate::shell::route::Page;
use crate::store_detail::{DetailItem, open_detail};
use crate::store_download::SessionDownloads;
use crate::store_grid::{CardRenderer, CardSize, StoreGrid, StoreGridConfig, tag_handler};
use crate::store_preview::{parse_preview_key, preview_key};
use crate::store_quick_download::{QuickDownload, card_download, redraw_on_listing};
use crate::sync::sync_hub;
use crate::widgets::labelled;
use crate::widgets::scroll::scroll_area;
use crate::widgets::sync_banner::sync_banner;
use body::sound_body;
use card::{CardState, sound_card};
use model::{Category, LibraryMark};

const KIND: StoreKind = StoreKind::Sounds;
/// The sound card's height: its header, two name lines, two badge rows, stats and button.
const CARD_HEIGHT: f32 = 350.;

/// The Sound Store. Search, sort, count and paging belong to the grid, which this page lays out
/// in v5's rows around the sync banner and category pills; its previews play through the app's
/// one player.
pub struct SoundStorePage {
    grid: Entity<StoreGrid>,
    player: Entity<Player>,
    category: Category,
    downloaded: SessionDownloads,
    quick: Entity<QuickDownload>,
    /// The key and phase of the preview the cards last drew as loading or playing.
    playing_key: Option<(SharedString, PlayState)>,
    scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl SoundStorePage {
    /// Needs the `Services` global; the grid is `StoreGridConfig::new(Sounds)` with `CARD_HEIGHT` cards.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // The player comes first so each card can read what plays and start its preview.
        let player = sound_player(window, cx);
        let weak = player.downgrade();
        let downloaded = SessionDownloads::new(KIND);
        let quick = cx.new(|_| QuickDownload::default());
        let render: CardRenderer = {
            let (downloaded, quick) = (downloaded.clone(), quick.clone());
            // A tag chip narrows this page's grid to that tag, replacing any tag already set.
            let on_tag = tag_handler(cx.entity().downgrade(), |page: &Self| &page.grid);
            Rc::new(move |card, _, window, cx| {
                let mark = LibraryMark::of(downloaded.in_library(card), card.partly_in_library);
                let state = CardState {
                    playing: card_playing(&weak, card, cx),
                    mark,
                    working: quick.read(cx).listing() == Some(&card.id),
                };
                // Only a whole item counts as owned; the detail reads a partly held pack's
                // share itself.
                let item = DetailItem {
                    kind: KIND,
                    id: card.id.clone(),
                    name: card.name.clone(),
                    in_library: mark == LibraryMark::Whole,
                };
                let (detail_item, player, body_tag) =
                    (item.clone(), weak.clone(), Rc::clone(&on_tag));
                let open: OpenCard = Rc::new(move |window: &mut Window, cx: &mut App| {
                    let body = sound_body(player.clone(), Some(Rc::clone(&body_tag)));
                    open_detail(detail_item.clone(), body, window, cx);
                });
                // The button downloads a one-file sound at once, else opens the detail too.
                let download = card_download(&quick, item, mark, Rc::clone(&open));
                sound_card(
                    card,
                    state,
                    &weak,
                    open,
                    download,
                    Rc::clone(&on_tag),
                    window,
                    cx,
                )
            })
        };
        // The page always shows the player, so the last row keeps room to scroll clear of it.
        let config = StoreGridConfig {
            card: CardSize::Fixed(px(CARD_HEIGHT)),
            foot: PLAYER_CLEARANCE,
            ..StoreGridConfig::new(KIND).external_toolbar().with_filters()
        };
        // The cards scroll with the page, so the filter rows scroll away above them.
        let scroll = ScrollHandle::new();
        let grid = cx.new(|cx| StoreGrid::new(config, render, window, cx));
        grid.update(cx, |g, _| g.set_page(scroll.clone()));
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
        subscriptions.extend(downloaded.track_shares(&grid, cx));
        subscriptions.push(redraw_on_listing(&quick, &grid, cx));
        Self {
            grid,
            player,
            category: Category::All,
            downloaded,
            quick,
            playing_key: None,
            scroll,
            _subscriptions: subscriptions,
        }
    }

    /// The store card grid this page draws and queries.
    pub fn grid(&self) -> &Entity<StoreGrid> {
        &self.grid
    }

    /// The page's scroll, which moves the filters and the cards together.
    pub fn page_scroll(&self) -> ScrollHandle {
        self.scroll.clone()
    }

    /// The app's floating player; a preview keeps playing after the page hides.
    pub fn player(&self) -> &Entity<Player> {
        &self.player
    }

    /// Hides or shows the page's grid (see `StoreGrid::set_hidden`). Hiding also drops a card's
    /// file listing in flight, so nothing starts or opens behind the player.
    pub fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if hidden {
            self.quick.update(cx, |quick, cx| quick.cancel(cx));
        }
        self.grid.update(cx, |grid, cx| grid.set_hidden(hidden, cx));
    }

    /// The item whose files a card's Download button is listing now, if any.
    pub fn listing(&self, cx: &App) -> Option<StoreItemId> {
        self.quick.read(cx).listing().cloned()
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

    // "Category:" before one joined outline group, as tall as the search box and Sort; the
    // selected category reads as pressed.
    fn categories(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let label = div()
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .text_color(cx.theme().muted_foreground)
            .child(tr!("sound_store.category.title"));
        let button = |category: Category| {
            Button::new(ids::store_category(category.slug()))
                .label(category.label())
                .h(px(36.))
                .selected(category == self.category)
                .on_click(cx.listener(move |page, _, _, cx| page.set_category(category, cx)))
        };
        let group = ButtonGroup::new(ids::SOUND_STORE_CATEGORIES)
            .outline()
            .children(Category::ALL.map(button));
        h_flex().gap_2().items_center().child(label).child(group)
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
        // The source line leads, then the banner; the categories share the Sort row.
        let has_rows = self.grid.read(cx).total() > Some(0);
        let header = self
            .grid
            .update(cx, |grid, cx| grid.header(window, cx))
            .intro(labelled(
                div().text_sm().text_color(cx.theme().muted_foreground),
                ids::SOUND_STORE_SOURCE,
                tr!("sound_store.source"),
            ))
            .banner(sync_banner(KIND, has_rows, cx))
            .filter(self.categories(cx));
        // As on HUDs, the page scrolls as a whole, the grid with it.
        let content = v_flex()
            .id(ids::page(Page::SoundStore))
            .test_support()
            .relative()
            .size_full()
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .p(CONTENT_PADDING)
            .gap_6()
            .child(header)
            .child(self.grid.clone());
        scroll_area(ids::page_scrollbar(Page::SoundStore), &self.scroll, content).size_full()
    }
}
