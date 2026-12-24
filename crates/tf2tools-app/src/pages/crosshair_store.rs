//! The Crosshair Store: the shared paged store grid of GameBanana crosshair cards, searched by
//! name or author.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::v_flex;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollHandle, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, Window,
};
use tf2tools_core::{StoreCard, StoreItemId, StoreKind};

use crate::gb_card::{CARD_TEXT_HEIGHT, OpenCard, gamebanana_card};
use crate::ids;
use crate::library_mark::LibraryMark;
use crate::pages::hud_store::bodies::gamebanana_body;
use crate::shell::CONTENT_PADDING;
use crate::shell::route::Page;
use crate::store_detail::{DetailItem, OnTag, open_detail};
use crate::store_download::SessionDownloads;
use crate::store_grid::{CardRenderer, StoreGrid, StoreGridConfig, tag_handler};
use crate::store_pack::{PackFlavour, choose_button};
use crate::store_quick_download::{QuickDownload, card_download, redraw_on_listing};
use crate::sync::sync_hub;
use crate::widgets::scroll::scroll_area;
use crate::widgets::sync_banner::sync_banner;

const KIND: StoreKind = StoreKind::Crosshairs;

/// The Crosshair Store page. Search, sort, count and paging belong to the grid.
pub struct CrosshairStorePage {
    grid: Entity<StoreGrid>,
    downloaded: SessionDownloads,
    quick: Entity<QuickDownload>,
    on_tag: OnTag,
    scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl CrosshairStorePage {
    /// Needs the `Services` global. The grid starts loading at once.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let downloaded = SessionDownloads::new(KIND);
        let quick = cx.new(|_| QuickDownload::default());
        let page = cx.entity().downgrade();
        // A tag chip, on a card or in a detail, narrows this page's grid to that tag, replacing
        // any tag already set.
        let on_tag = tag_handler(page.clone(), |page: &Self| &page.grid);
        let render: CardRenderer = {
            let (downloaded, on_tag) = (downloaded.clone(), Rc::clone(&on_tag));
            let quick = quick.clone();
            Rc::new(move |card, image, window, cx| {
                let mark = LibraryMark::of(downloaded.in_library(card), card.partly_in_library);
                let (page, id) = (page.clone(), card.id.clone());
                let open: OpenCard = Rc::new(move |window: &mut Window, cx: &mut App| {
                    if let Some(page) = page.upgrade() {
                        page.update(cx, |page, cx| page.open(&id, window, cx));
                    }
                });
                // Only a whole item counts as owned; the detail reads a partly held pack's
                // share itself.
                let item = DetailItem {
                    kind: KIND,
                    id: card.id.clone(),
                    name: card.name.clone(),
                    in_library: mark == LibraryMark::Whole,
                };
                // The button downloads a one-file crosshair at once, else opens the detail too.
                let download = card_download(&quick, item, mark, Rc::clone(&open));
                gamebanana_card(
                    KIND,
                    card,
                    image,
                    mark,
                    IconName::Crosshair,
                    open,
                    download,
                    quick.read(cx).listing() == Some(&card.id),
                    Rc::clone(&on_tag),
                    window,
                    cx,
                )
            })
        };
        let config = StoreGridConfig::new(KIND)
            .image_card(CARD_TEXT_HEIGHT)
            .external_toolbar();
        // The cards scroll with the page, so the banner scrolls away above them.
        let scroll = ScrollHandle::new();
        let grid = cx.new(|cx| StoreGrid::new(config, render, window, cx));
        grid.update(cx, |g, _| g.set_page(scroll.clone()));
        // The banner follows the hub's progress for this store and the grid's rows for its
        // suffix, so the page redraws when either changes.
        let mut subscriptions: Vec<Subscription> = sync_hub(cx)
            .map(|hub| cx.observe(&hub, |_, _, cx| cx.notify()))
            .into_iter()
            .collect();
        subscriptions.push(cx.observe(&grid, |_, _, cx| cx.notify()));
        subscriptions.extend(downloaded.track(&grid, cx));
        subscriptions.extend(downloaded.track_shares(&grid, cx));
        subscriptions.push(redraw_on_listing(&quick, &grid, cx));
        Self {
            grid,
            downloaded,
            quick,
            on_tag,
            scroll,
            _subscriptions: subscriptions,
        }
    }

    /// The store card grid this page draws and queries.
    pub fn grid(&self) -> &Entity<StoreGrid> {
        &self.grid
    }

    /// The page's scroll, which moves the banner and the cards together.
    pub fn page_scroll(&self) -> ScrollHandle {
        self.scroll.clone()
    }

    /// Hides or shows the page's grid; see `StoreGrid::set_hidden`. Hiding also drops a card's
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

    /// Opens the shared `StoreDetail` for the grid's card `id`, with `in_library` read now; a card
    /// no longer in the grid opens nothing.
    pub fn open(&self, id: &StoreItemId, window: &mut Window, cx: &mut App) {
        let Some(item) = self
            .grid
            .read(cx)
            .cards()
            .iter()
            .find(|card| &card.id == id)
            .map(|card| DetailItem {
                kind: KIND,
                id: card.id.clone(),
                name: card.name.clone(),
                in_library: self.is_in_library(card) && card.partly_in_library.is_none(),
            })
        else {
            return;
        };
        // Every file row also offers "Choose crosshairs", opening its pack over the detail.
        let body = gamebanana_body(Some(Rc::clone(&self.on_tag))).with_file_action(
            |item, index, file, _, cx| {
                choose_button(&PackFlavour::Crosshairs, item, index, file, cx)
            },
        );
        open_detail(item, body, window, cx);
    }

    /// `card.in_library`, or downloaded from the store this session.
    pub fn is_in_library(&self, card: &StoreCard) -> bool {
        self.downloaded.in_library(card)
    }
}

impl Render for CrosshairStorePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_rows = self.grid.read(cx).total() > Some(0);
        let header = self
            .grid
            .update(cx, |grid, cx| grid.header(window, cx))
            .banner(sync_banner(KIND, has_rows, cx));
        let content = v_flex()
            .id(ids::page(Page::CrosshairStore))
            .test_support()
            .size_full()
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .p(CONTENT_PADDING)
            .gap_6()
            .child(header)
            .child(self.grid.clone());
        scroll_area(
            ids::page_scrollbar(Page::CrosshairStore),
            &self.scroll,
            content,
        )
        .size_full()
    }
}
