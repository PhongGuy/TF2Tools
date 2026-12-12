//! The Add-on Store page: a mastercomfig tab of addons with Download, Update and Installed
//! states, then one tab per GameBanana section.

pub mod all_view;
pub mod card;
pub mod catalogue_tab;
pub mod gamebanana_tab;
pub mod mastercomfig_tab;
pub mod model;

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonGroup};
use gpui_kit::component::{Selectable as _, h_flex, v_flex};
use gpui_kit::{
    AnyView, App, AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription,
    TestSupportExt as _, Window, div, px,
};
use tf2tools_core::{AddonEntry, AddonName, AddonSection, StoreItemId, StoreKind};

use crate::addon_updates::AddonUpdates;
use crate::i18n::names::addon_section_name;
use crate::i18n::tr;
use crate::ids;
use crate::shell::CONTENT_PADDING;
use crate::shell::route::{NavigateTo, Page};
use crate::store_download::StoreDownloads;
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

/// Which of the Add-on Store's tabs shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddonStoreTab {
    Mastercomfig,
    GameBanana(AddonSection),
}

impl AddonStoreTab {
    // The key in the tab's element id.
    fn key(self) -> &'static str {
        match self {
            Self::Mastercomfig => "mastercomfig",
            Self::GameBanana(section) => section.key(),
        }
    }

    /// The tab's label: "mastercomfig", else the section's name in the player's language.
    pub fn title(self) -> SharedString {
        match self {
            Self::Mastercomfig => "mastercomfig".into(),
            Self::GameBanana(section) => addon_section_name(section),
        }
    }
}

/// The library's addons by name, as the last load read them.
type Library = Rc<HashMap<AddonName, AddonEntry>>;

/// The Add-on Store. The mastercomfig source is its own entity, built at once; each
/// GameBanana tab is built on first show.
pub struct AddonStorePage {
    mastercomfig: Entity<MastercomfigTab>,
    tab: AddonStoreTab,
    /// The GameBanana tabs by section key, each built on first show and kept with its feed.
    gamebanana: HashMap<&'static str, Entity<CatalogueTab>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<NavigateTo> for AddonStorePage {}

impl AddonStorePage {
    /// Needs the `Services` and `Tf2Global` globals; the mastercomfig source loads at once.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mastercomfig = cx.new(|cx| MastercomfigTab::new(window, cx));
        // The info box's Addons link asks the shell for a page through this one, and the
        // page's observers hear every change the source draws.
        let subscriptions = vec![
            cx.subscribe(&mastercomfig, |_, _, to: &NavigateTo, cx| cx.emit(*to)),
            cx.observe(&mastercomfig, |_, _, cx| cx.notify()),
        ];
        Self {
            mastercomfig,
            tab: AddonStoreTab::Mastercomfig,
            gamebanana: HashMap::new(),
            _subscriptions: subscriptions,
        }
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

    /// Hides or shows the page and its sources. Hiding hides every tab; showing rereads the
    /// mastercomfig source and wakes only the selected GameBanana tab.
    pub fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        self.mastercomfig
            .update(cx, |tab, cx| tab.set_hidden(hidden, cx));
        self.wake_only(if hidden { None } else { Some(self.tab) }, cx);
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

    /// The tab showing.
    pub fn tab(&self) -> AddonStoreTab {
        self.tab
    }

    /// Shows `tab`, building a GameBanana tab the first time, which reads its first page.
    pub fn select(&mut self, tab: AddonStoreTab, window: &mut Window, cx: &mut Context<Self>) {
        self.tab = tab;
        if let AddonStoreTab::GameBanana(section) = tab
            && !self.gamebanana.contains_key(section.key())
        {
            let built = cx.new(|cx| CatalogueTab::new(Some(section), window, cx));
            self.gamebanana.insert(section.key(), built);
        }
        self.wake_only(Some(tab), cx);
        cx.notify();
    }

    /// `section`'s tab, once built.
    pub fn gamebanana(&self, section: AddonSection) -> Option<Entity<CatalogueTab>> {
        self.gamebanana.get(section.key()).cloned()
    }

    // Hides every built GameBanana tab but `shown`, so only a drawn tab holds image wants.
    fn wake_only(&self, shown: Option<AddonStoreTab>, cx: &mut Context<Self>) {
        for (key, tab) in &self.gamebanana {
            let hidden = shown.is_none_or(|shown| shown.key() != *key);
            tab.update(cx, |tab, cx| tab.set_hidden(hidden, cx));
        }
    }

    // v5's TabsList is h-9, as on the HUD Store.
    fn tab_button(&self, tab: AddonStoreTab, cx: &mut Context<Self>) -> Button {
        Button::new(ids::addon_store_tab(tab.key()))
            .label(tab.title())
            .h(px(36.))
            .selected(self.tab == tab)
            .on_click(cx.listener(move |page, _, window, cx| page.select(tab, window, cx)))
    }

    // mastercomfig and the GameBanana sections are two joined groups in a wrapping row, so at
    // the app's narrowest page the sections drop to their own line rather than run past it.
    fn tab_strip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let sections = AddonSection::ALL.into_iter().map(AddonStoreTab::GameBanana);
        h_flex()
            .id(ids::ADDON_STORE_TABS)
            .test_support()
            .flex_wrap()
            .gap_2()
            .child(
                ButtonGroup::new(ids::ADDON_STORE_TAB_GROUP)
                    .outline()
                    .child(self.tab_button(AddonStoreTab::Mastercomfig, cx)),
            )
            .child(
                ButtonGroup::new(ids::ADDON_STORE_SECTION_TABS)
                    .outline()
                    .children(sections.map(|tab| self.tab_button(tab, cx))),
            )
    }
}

impl Render for AddonStorePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Only the selected tab renders, so the GameBanana tabs' shared ids never collide.
        let body = match self.tab {
            AddonStoreTab::GameBanana(section) => self.gamebanana(section).map(AnyView::from),
            AddonStoreTab::Mastercomfig => Some(self.mastercomfig.clone().into()),
        };
        v_flex()
            .id(ids::page(Page::AddonStore))
            .test_support()
            .size_full()
            .p(CONTENT_PADDING)
            .gap_6()
            .child(self.tab_strip(cx))
            .child(div().flex_1().min_h_0().children(body))
    }
}

// Whether any store download or addon job (lookup, download, reinstall) runs.
pub(crate) fn any_busy(cx: &mut App) -> bool {
    StoreDownloads::global(cx).is_some_and(|d| d.read(cx).is_busy())
        || AddonUpdates::global(cx).read(cx).is_busy()
}
