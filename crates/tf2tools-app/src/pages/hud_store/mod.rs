//! The HUD Store page: an All view over both sources, the curated hud-db tab and the GameBanana tab.

pub mod all_view;
pub mod bodies;
pub mod curated;
pub mod curated_tab;
pub mod gamebanana_tab;

use gpui_kit::component::button::{Button, ButtonGroup};
use gpui_kit::component::{Selectable as _, v_flex};
use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, ScrollHandle, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, Window, point, px,
};

use crate::i18n::tr;
use crate::ids;
use crate::shell::CONTENT_PADDING;
use crate::shell::route::Page;
use crate::widgets::scroll::scroll_area;
use all_view::{AllView, AllViewEvent};
use curated_tab::CuratedTab;
use gamebanana_tab::GameBananaTab;

/// Which of the HUD Store's sources shows: both together, or one alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudStoreSource {
    All,
    Curated,
    GameBanana,
}

impl HudStoreSource {
    const ORDER: [Self; 3] = [Self::All, Self::Curated, Self::GameBanana];

    /// The source's key in its chip id: "all", "curated" or "gamebanana".
    pub fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Curated => "curated",
            Self::GameBanana => "gamebanana",
        }
    }
}

/// The HUD Store page. Each source's body is built on first show and kept while the page
/// lives, so switching back finds its filters as they were; the shell keeps the page across visits.
pub struct HudStorePage {
    source: HudStoreSource,
    all: Option<Entity<AllView>>,
    curated: Option<Entity<CuratedTab>>,
    gamebanana: Option<Entity<GameBananaTab>>,
    scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl HudStorePage {
    /// Needs the `Services` global. Opens on the All source, whose two sources start loading at once.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::showing(HudStoreSource::All, window, cx)
    }

    /// Needs the `Services` global. Opens on `source`, building only that source's body.
    pub fn showing(source: HudStoreSource, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut page = Self {
            source,
            all: None,
            curated: None,
            gamebanana: None,
            scroll: ScrollHandle::new(),
            _subscriptions: Vec::new(),
        };
        page.select(source, window, cx);
        page
    }

    /// The page's scroll, which moves the chips, the toolbar and the cards together.
    pub fn page_scroll(&self) -> ScrollHandle {
        self.scroll.clone()
    }

    pub fn source(&self) -> HudStoreSource {
        self.source
    }

    /// Shows `source`, building its body the first time.
    pub fn select(&mut self, source: HudStoreSource, window: &mut Window, cx: &mut Context<Self>) {
        // The source left behind sleeps as it would with the page away, so it drops its image
        // wants and holds its re-reads until it shows again.
        let left = std::mem::replace(&mut self.source, source);
        if left != source {
            self.set_source_hidden(left, true, cx);
        }
        match source {
            HudStoreSource::All => {
                if self.all.is_none() {
                    let scroll = self.scroll.clone();
                    let all = cx.new(|cx| {
                        let mut all = AllView::new(window, cx);
                        all.set_page(scroll);
                        all
                    });
                    let routed = cx.subscribe_in(&all, window, Self::open_chip_source);
                    self._subscriptions.push(routed);
                    self.all = Some(all);
                }
            }
            HudStoreSource::Curated => {
                if self.curated.is_none() {
                    let scroll = self.scroll.clone();
                    self.curated = Some(cx.new(|cx| CuratedTab::new(window, cx).in_page(scroll)));
                }
            }
            HudStoreSource::GameBanana => {
                if self.gamebanana.is_none() {
                    let scroll = self.scroll.clone();
                    self.gamebanana =
                        Some(cx.new(|cx| GameBananaTab::new(window, cx).in_page(scroll, cx)));
                }
            }
        }
        // A body the page hid when it went away wakes when the player picks it.
        self.set_source_hidden(source, false, cx);
        cx.notify();
    }

    /// Hides every source while the page is away; showing it wakes only the selected one.
    pub fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if hidden {
            for source in HudStoreSource::ORDER {
                self.set_source_hidden(source, true, cx);
            }
        } else {
            self.set_source_hidden(self.source, false, cx);
        }
    }

    fn set_source_hidden(&self, source: HudStoreSource, hidden: bool, cx: &mut Context<Self>) {
        match source {
            HudStoreSource::All => {
                if let Some(all) = &self.all {
                    all.update(cx, |view, cx| view.set_hidden(hidden, cx));
                }
            }
            HudStoreSource::Curated => {
                if let Some(curated) = &self.curated {
                    curated.update(cx, |tab, cx| tab.set_hidden(hidden, cx));
                }
            }
            HudStoreSource::GameBanana => {
                if let Some(gamebanana) = &self.gamebanana {
                    gamebanana.update(cx, |tab, cx| tab.set_hidden(hidden, cx));
                }
            }
        }
    }

    // A card chip clicked in All opens the chip's own source narrowed to it: a GameBanana tag
    // filters the GameBanana tab, a curated flag or tag selects that facet on the Curated tab.
    fn open_chip_source(
        &mut self,
        _: &Entity<AllView>,
        event: &AllViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The sources share the page scroll; the chip came from deep in All, so the source
        // opens at the top with its chips and the applied filter in view.
        self.scroll.set_offset(point(px(0.), px(0.)));
        match event.clone() {
            AllViewEvent::Tag(tag) => {
                self.select(HudStoreSource::GameBanana, window, cx);
                if let Some(tab) = &self.gamebanana {
                    let grid = tab.read(cx).grid().clone();
                    grid.update(cx, |grid, cx| grid.set_tag(Some(tag), cx));
                }
            }
            AllViewEvent::Facet(facet, value) => {
                self.select(HudStoreSource::Curated, window, cx);
                if let Some(tab) = &self.curated {
                    tab.update(cx, |tab, cx| tab.select_facet(facet, &value, cx));
                }
            }
        }
    }

    /// The All view, once built.
    pub fn all(&self) -> Option<Entity<AllView>> {
        self.all.clone()
    }

    /// The Curated tab, once built.
    pub fn curated(&self) -> Option<Entity<CuratedTab>> {
        self.curated.clone()
    }

    /// The GameBanana tab, once built.
    pub fn gamebanana(&self) -> Option<Entity<GameBananaTab>> {
        self.gamebanana.clone()
    }

    fn source_chip(&self, source: HudStoreSource, cx: &mut Context<Self>) -> Button {
        let label = match source {
            HudStoreSource::All => tr!("hud_store.source.all"),
            HudStoreSource::Curated => tr!("hud_store.source.curated"),
            HudStoreSource::GameBanana => "GameBanana".into(),
        };
        // v5's TabsList is h-9, so the strip and every row under it sit where v5's do.
        Button::new(ids::store_source_chip(Page::HudStore, source.key()))
            .label(label)
            .h(px(36.))
            .selected(self.source == source)
            .on_click(cx.listener(move |page, _, window, cx| page.select(source, window, cx)))
    }
}

impl Render for HudStorePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Only the selected source's body renders, so ids the bodies share never collide.
        let body = match self.source {
            HudStoreSource::All => self.all.clone().map(|all| all.into_any_element()),
            HudStoreSource::Curated => self.curated.clone().map(|tab| tab.into_any_element()),
            HudStoreSource::GameBanana => self.gamebanana.clone().map(|tab| tab.into_any_element()),
        };
        // Every source's cards scroll with the page, so the chips and the toolbar scroll away
        // above them.
        let content = v_flex()
            .id(ids::page(Page::HudStore))
            .test_support()
            .size_full()
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .p(CONTENT_PADDING)
            .gap_6()
            .child(
                ButtonGroup::new(ids::HUD_STORE_SOURCES)
                    .outline()
                    .children(HudStoreSource::ORDER.map(|source| self.source_chip(source, cx))),
            )
            .child(v_flex().flex_1().children(body));
        scroll_area(ids::page_scrollbar(Page::HudStore), &self.scroll, content).size_full()
    }
}
