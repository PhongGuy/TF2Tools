//! The Add-on Store page: an All view over both sources, the mastercomfig add-ons with their
//! Download, Update and Installed states, and the GameBanana catalogue.

pub mod all_view;
pub mod card;
pub mod catalogue_tab;
pub mod gamebanana_tab;
pub mod mastercomfig_tab;
pub mod model;

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonGroup};
use gpui_kit::component::{Selectable as _, v_flex};
use gpui_kit::{
    AnyView, App, AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window, point,
    px,
};
use tf2tools_core::{AddonEntry, AddonName, StoreItemId, StoreKind};

use crate::addon_updates::AddonUpdates;
use crate::i18n::tr;
use crate::ids;
use crate::shell::CONTENT_PADDING;
use crate::shell::route::{NavigateTo, Page};
use crate::store_download::StoreDownloads;
use crate::widgets::scroll::scroll_area;
use all_view::{AllView, AllViewEvent};
use catalogue_tab::CatalogueTab;
use mastercomfig_tab::MastercomfigTab;
use model::AddonState;

const KIND: StoreKind = StoreKind::Addons;

/// The info box's sentence, in the player's language; it holds both underlined link words.
pub fn info_text() -> SharedString {
    tr!("addon_store.info")
}

/// An underlined word in the Add-on Store's info box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InfoLink {
    /// "mastercomfig": opens mastercomfig's site.
    Mastercomfig,
    /// "Addons": shows the Addons page.
    Addons,
}

impl InfoLink {
    /// The web page the link opens, or `None` for an in-app page.
    pub fn url(self) -> Option<&'static str> {
        match self {
            Self::Mastercomfig => Some("https://mastercomfig.com"),
            Self::Addons => None,
        }
    }

    /// The word the link underlines in `info_text`: the Addons page is named as the sidebar
    /// names it.
    pub fn word(self) -> SharedString {
        match self {
            Self::Mastercomfig => "mastercomfig".into(),
            Self::Addons => tr!("nav.addons"),
        }
    }
}

/// Each link word's byte range in `info`, sorted and apart as StyledText needs.
pub fn info_links(info: &str) -> Vec<(InfoLink, std::ops::Range<usize>)> {
    // The page name closes the sentence in every language, so Addons takes the word's last use;
    // an earlier "addons" is just the noun.
    let mut links: Vec<_> = [InfoLink::Mastercomfig, InfoLink::Addons]
        .into_iter()
        .filter_map(|link| {
            let word = link.word();
            let start = match link {
                InfoLink::Mastercomfig => info.find(&*word),
                InfoLink::Addons => info.rfind(&*word),
            }?;
            Some((link, start..start + word.len()))
        })
        .collect();
    links.sort_by_key(|(_, range)| range.start);
    let mut end = 0;
    links.retain(|(_, range)| {
        let apart = range.start >= end;
        end = end.max(range.end);
        apart
    });
    links
}

/// Which of the Add-on Store's sources shows: both together, or one alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddonStoreSource {
    All,
    Mastercomfig,
    GameBanana,
}

impl AddonStoreSource {
    const ORDER: [Self; 3] = [Self::All, Self::Mastercomfig, Self::GameBanana];

    /// The source's key in its chip id: "all", "mastercomfig" or "gamebanana".
    pub fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Mastercomfig => "mastercomfig",
            Self::GameBanana => "gamebanana",
        }
    }
}

/// The library's addons by name, as the last load read them.
type Library = Rc<HashMap<AddonName, AddonEntry>>;

/// The Add-on Store. The mastercomfig source is its own entity, built at once and drawn by both
/// All and its own chip; All and the GameBanana tab are built on first show and kept.
pub struct AddonStorePage {
    mastercomfig: Entity<MastercomfigTab>,
    source: AddonStoreSource,
    all: Option<Entity<AllView>>,
    /// The GameBanana chip's tab over every section, with its own section select.
    gamebanana: Option<Entity<CatalogueTab>>,
    /// The page's scroll, which moves the chips and every source's cards together.
    scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<NavigateTo> for AddonStorePage {}

impl AddonStorePage {
    /// Needs the `Services` and `Tf2Global` globals. Opens on All, whose two sources load at once.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::showing(AddonStoreSource::All, window, cx)
    }

    /// Needs the `Services` and `Tf2Global` globals. Opens on `source`; the mastercomfig source
    /// loads at once whichever it is.
    pub fn showing(source: AddonStoreSource, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mastercomfig = cx.new(|cx| MastercomfigTab::new(window, cx));
        // The info box's Addons link asks the shell for a page through this one, and the
        // page's observers hear every change the source draws.
        let subscriptions = vec![
            cx.subscribe(&mastercomfig, |_, _, to: &NavigateTo, cx| cx.emit(*to)),
            cx.observe(&mastercomfig, |_, _, cx| cx.notify()),
        ];
        let mut page = Self {
            mastercomfig,
            source,
            all: None,
            gamebanana: None,
            scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
        };
        page.select(source, window, cx);
        page
    }

    /// The page's scroll, shared by every source.
    pub fn page_scroll(&self) -> ScrollHandle {
        self.scroll.clone()
    }

    /// The mastercomfig source.
    pub fn mastercomfig(&self) -> Entity<MastercomfigTab> {
        self.mastercomfig.clone()
    }

    /// True once the mastercomfig source's load has ended, failed or not.
    pub fn is_loaded(&self, cx: &App) -> bool {
        self.mastercomfig.read(cx).is_loaded()
    }

    /// True while an addon sync runs and until the reload after it lands.
    pub fn is_syncing(&self, cx: &App) -> bool {
        self.mastercomfig.read(cx).is_syncing()
    }

    /// The mastercomfig source's completed loads, counting the first.
    pub fn reloads(&self, cx: &App) -> usize {
        self.mastercomfig.read(cx).reloads()
    }

    /// The card state of addon `name`, from the last load.
    pub fn state_of(&self, name: &AddonName, cx: &App) -> AddonState {
        self.mastercomfig.read(cx).state_of(name)
    }

    /// Download or Update `name`; see `MastercomfigTab::download`.
    pub fn download(&mut self, name: &AddonName, window: &mut Window, cx: &mut Context<Self>) {
        self.mastercomfig
            .update(cx, |tab, cx| tab.download(name, window, cx));
    }

    /// Hides every source while the page is away; showing it wakes only the selected one, and
    /// the mastercomfig source too unless GameBanana shows alone.
    pub fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if hidden {
            for source in AddonStoreSource::ORDER {
                self.set_source_hidden(source, true, cx);
            }
            self.mastercomfig
                .update(cx, |tab, cx| tab.set_hidden(true, cx));
        } else {
            self.set_source_hidden(self.source, false, cx);
            self.wake_mastercomfig(cx);
        }
    }

    /// Whether the mastercomfig tab's Favorites filter is on.
    pub fn mastercomfig_favorites_only(&self, cx: &App) -> bool {
        self.mastercomfig.read(cx).favorites_only()
    }

    /// Turns the mastercomfig tab's Favorites filter on or off.
    pub fn set_mastercomfig_favorites_only(&mut self, on: bool, cx: &mut Context<Self>) {
        self.mastercomfig
            .update(cx, |tab, cx| tab.set_favorites_only(on, cx));
    }

    /// The add-on ids the mastercomfig tab draws, in order.
    pub fn shown_items(&self, cx: &App) -> Vec<StoreItemId> {
        self.mastercomfig.read(cx).shown_items()
    }

    /// Follows an info box link; see `MastercomfigTab::follow_info_link`.
    pub fn follow_info_link(&mut self, link: InfoLink, cx: &mut Context<Self>) {
        self.mastercomfig
            .update(cx, |tab, cx| tab.follow_info_link(link, cx));
    }

    /// The source showing.
    pub fn source(&self) -> AddonStoreSource {
        self.source
    }

    /// Shows `source`, building All or the GameBanana tab the first time.
    pub fn select(
        &mut self,
        source: AddonStoreSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The source left behind sleeps as it would with the page away, so it drops its image
        // wants and its pointer hold, and holds its re-reads until it shows again.
        let left = std::mem::replace(&mut self.source, source);
        if left != source {
            self.set_source_hidden(left, true, cx);
        }
        match source {
            AddonStoreSource::All => {
                if self.all.is_none() {
                    let mastercomfig = self.mastercomfig.clone();
                    let scroll = self.scroll.clone();
                    let all = cx.new(|cx| {
                        let mut all = AllView::new(mastercomfig, window, cx);
                        all.set_page(scroll);
                        all
                    });
                    let routed = cx.subscribe_in(&all, window, Self::open_chip_source);
                    self._subscriptions.push(routed);
                    self.all = Some(all);
                }
            }
            AddonStoreSource::Mastercomfig => {}
            AddonStoreSource::GameBanana => {
                if self.gamebanana.is_none() {
                    let scroll = self.scroll.clone();
                    self.gamebanana = Some(cx.new(|cx| {
                        let mut tab = CatalogueTab::new(None, window, cx);
                        tab.set_page(scroll);
                        tab
                    }));
                }
            }
        }
        self.set_source_hidden(source, false, cx);
        self.wake_mastercomfig(cx);
        cx.notify();
    }

    // All and the mastercomfig chip both draw the shared mastercomfig tab, so it sleeps only
    // while GameBanana shows alone.
    fn wake_mastercomfig(&self, cx: &mut Context<Self>) {
        let hidden = self.source == AddonStoreSource::GameBanana;
        self.mastercomfig
            .update(cx, |tab, cx| tab.set_hidden(hidden, cx));
    }

    fn set_source_hidden(&self, source: AddonStoreSource, hidden: bool, cx: &mut Context<Self>) {
        match source {
            AddonStoreSource::All => {
                if let Some(all) = &self.all {
                    all.update(cx, |view, cx| view.set_hidden(hidden, cx));
                }
            }
            // The shared mastercomfig tab follows `wake_mastercomfig`, not its chip alone.
            AddonStoreSource::Mastercomfig => {}
            AddonStoreSource::GameBanana => {
                if let Some(tab) = &self.gamebanana {
                    tab.update(cx, |tab, cx| tab.set_hidden(hidden, cx));
                }
            }
        }
    }

    // A tag chip clicked in All opens the GameBanana source filtered by that tag.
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
                self.select(AddonStoreSource::GameBanana, window, cx);
                if let Some(tab) = &self.gamebanana {
                    tab.update(cx, |tab, cx| tab.set_tag(Some(tag), cx));
                }
            }
        }
    }

    /// The All view, once built.
    pub fn all(&self) -> Option<Entity<AllView>> {
        self.all.clone()
    }

    /// The GameBanana chip's tab over every section, once built.
    pub fn gamebanana(&self) -> Option<Entity<CatalogueTab>> {
        self.gamebanana.clone()
    }

    fn source_chip(&self, source: AddonStoreSource, cx: &mut Context<Self>) -> Button {
        let label = match source {
            AddonStoreSource::All => tr!("addon_store.source.all"),
            AddonStoreSource::Mastercomfig => "mastercomfig".into(),
            AddonStoreSource::GameBanana => "GameBanana".into(),
        };
        // v5's TabsList is h-9, as on the HUD Store.
        Button::new(ids::store_source_chip(Page::AddonStore, source.key()))
            .label(label)
            .h(px(36.))
            .selected(self.source == source)
            .on_click(cx.listener(move |page, _, window, cx| page.select(source, window, cx)))
    }
}

impl Render for AddonStorePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Only the selected source's body renders, so ids the bodies share never collide.
        let body = match self.source {
            AddonStoreSource::All => self.all.clone().map(AnyView::from),
            AddonStoreSource::Mastercomfig => Some(self.mastercomfig.clone().into()),
            AddonStoreSource::GameBanana => self.gamebanana.clone().map(AnyView::from),
        };
        // Every source's cards scroll with the page, so the chips scroll away above them.
        let page = v_flex()
            .id(ids::page(Page::AddonStore))
            .test_support()
            .size_full()
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .p(CONTENT_PADDING)
            .gap_6()
            .child(
                ButtonGroup::new(ids::ADDON_STORE_SOURCES)
                    .outline()
                    .children(AddonStoreSource::ORDER.map(|source| self.source_chip(source, cx))),
            )
            .child(v_flex().flex_1().children(body));
        scroll_area(ids::page_scrollbar(Page::AddonStore), &self.scroll, page).size_full()
    }
}

// Whether any store download or addon job (lookup, download, reinstall) runs.
pub(crate) fn any_busy(cx: &mut App) -> bool {
    StoreDownloads::global(cx).is_some_and(|d| d.read(cx).is_busy())
        || AddonUpdates::global(cx).read(cx).is_busy()
}
