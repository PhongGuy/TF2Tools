//! The HUD Store's GameBanana tab: the shared paged store grid with HUD cards that open the
//! detail dialog, or download a one-file HUD straight from their button.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, ScrollHandle,
    Styled as _, Subscription, Window, div, px,
};
use tf2tools_core::{StoreCard, StoreItemId, StoreKind};

use super::bodies::gamebanana_body;
use crate::gb_card::{OpenCard, gamebanana_card};
use crate::i18n::tr;
use crate::ids;
use crate::library_mark::LibraryMark;
use crate::store_detail::{DetailItem, OnTag, open_detail};
use crate::store_download::SessionDownloads;
use crate::store_grid::{CardRenderer, StoreGrid, StoreGridConfig, tag_handler};
use crate::store_quick_download::QuickDownload;
use crate::sync::sync_hub;
use crate::widgets::labelled;
use crate::widgets::sync_banner::sync_banner;

const KIND: StoreKind = StoreKind::GameBananaHuds;

/// The GameBanana tab. Search, sort, count and paging belong to the grid; this adds the cards.
pub struct GameBananaTab {
    grid: Entity<StoreGrid>,
    downloaded: SessionDownloads,
    quick: Entity<QuickDownload>,
    _subscriptions: Vec<Subscription>,
}

impl GameBananaTab {
    /// Needs the `Services` global. The grid starts loading at once.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let downloaded = SessionDownloads::new(KIND);
        // A tag chip narrows this tab's grid to that tag, replacing any tag already set.
        let on_tag = tag_handler(cx.entity().downgrade(), |tab: &Self| &tab.grid);
        let (render, quick) = hud_card_renderer(downloaded.clone(), on_tag, cx);
        let config = StoreGridConfig::new(KIND)
            .image_card(px(293.))
            .external_toolbar();
        let grid = cx.new(|cx| StoreGrid::new(config, render, window, cx));
        // The banner follows the hub's progress for this store and the grid's rows for its
        // suffix, so the page redraws when either changes.
        let mut subscriptions: Vec<Subscription> = sync_hub(cx)
            .map(|hub| cx.observe(&hub, |_, _, cx| cx.notify()))
            .into_iter()
            .collect();
        subscriptions.push(cx.observe(&grid, |_, _, cx| cx.notify()));
        subscriptions.extend(downloaded.track(&grid, cx));
        subscriptions.push(redraw_on_listing(&quick, &grid, cx));
        Self {
            grid,
            downloaded,
            quick,
            _subscriptions: subscriptions,
        }
    }

    /// This tab with its cards scrolling in `page`, the HUD Store page's scroll.
    pub fn in_page(self, page: ScrollHandle, cx: &mut App) -> Self {
        self.grid.update(cx, |g, _| g.set_page(page));
        self
    }

    /// The store card grid this tab draws and queries.
    pub fn grid(&self) -> &Entity<StoreGrid> {
        &self.grid
    }

    /// Hides or shows the tab's grid; see `StoreGrid::set_hidden`. Hiding also drops a card's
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

    /// Whether the library holds `card`, as the store read it or as downloaded this session.
    pub fn is_in_library(&self, card: &StoreCard) -> bool {
        self.downloaded.in_library(card)
    }
}

/// Redraws `grid`'s cards whenever a card's file listing starts or ends, for as long as the
/// returned subscription is kept.
pub fn redraw_on_listing<T: 'static>(
    quick: &Entity<QuickDownload>,
    grid: &Entity<StoreGrid>,
    cx: &mut Context<T>,
) -> Subscription {
    let grid = grid.clone();
    cx.observe(quick, move |_, _, cx| grid.update(cx, |_, cx| cx.notify()))
}

/// The GameBanana HUD card: a click on it opens the detail, and its Download button downloads
/// a HUD with exactly one file at once, else opens the detail too; tag chips call `on_tag`.
/// The caller redraws its grid with `redraw_on_listing` and cancels the returned listing when
/// the cards are hidden.
pub fn hud_card_renderer(
    downloaded: SessionDownloads,
    on_tag: OnTag,
    cx: &mut App,
) -> (CardRenderer, Entity<QuickDownload>) {
    let quick = cx.new(|_| QuickDownload::default());
    let listing = quick.clone();
    let render: CardRenderer = Rc::new(move |card, image, window, cx| {
        let in_library = downloaded.in_library(card);
        let item = DetailItem {
            kind: KIND,
            id: card.id.clone(),
            name: card.name.clone(),
            in_library,
        };
        let body_tag = Rc::clone(&on_tag);
        let detail_item = item.clone();
        let open: OpenCard = Rc::new(move |window: &mut Window, cx: &mut App| {
            let body = gamebanana_body(Some(Rc::clone(&body_tag)));
            open_detail(detail_item.clone(), body, window, cx);
        });
        // An owned HUD has nothing to download, so its button keeps opening the detail.
        let download: OpenCard = if in_library {
            Rc::clone(&open)
        } else {
            let (quick, open) = (quick.clone(), Rc::clone(&open));
            Rc::new(move |window: &mut Window, cx: &mut App| {
                let (item, open) = (item.clone(), Rc::clone(&open));
                quick.update(cx, |quick, cx| quick.start(item, open, window, cx));
            })
        };
        gamebanana_card(
            KIND,
            card,
            image,
            LibraryMark::of(in_library, None),
            IconName::Paintbrush,
            open,
            download,
            quick.read(cx).listing() == Some(&card.id),
            Rc::clone(&on_tag),
            window,
            cx,
        )
    });
    (render, listing)
}

impl Render for GameBananaTab {
    // The source line leads, as on Curated, then the banner, then the grid's search and sort.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_rows = self.grid.read(cx).total() > Some(0);
        let header = self
            .grid
            .update(cx, |grid, cx| grid.header(window, cx))
            .intro(labelled(
                div().text_sm().text_color(cx.theme().muted_foreground),
                ids::HUD_STORE_GAMEBANANA_SOURCE,
                tr!("hud_store.gamebanana.source"),
            ))
            .banner(sync_banner(KIND, has_rows, cx));
        v_flex()
            .w_full()
            .flex_1()
            .gap_6()
            .child(header)
            .child(self.grid.clone())
    }
}
