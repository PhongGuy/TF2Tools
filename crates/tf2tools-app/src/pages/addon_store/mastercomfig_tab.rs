//! The Add-on Store's mastercomfig source: the addon table and the library's addons, read
//! together off the UI thread, drawn as v5's header, info box and card grid.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, FontWeight, HighlightStyle,
    InteractiveElement as _, InteractiveText, IntoElement, ParentElement as _, Pixels, Render,
    ScrollHandle, StatefulInteractiveElement as _, Styled as _, StyledText, Subscription, Task,
    TestSupportExt as _, UnderlineStyle, WeakEntity, Window, div, px, transparent_black,
};
use tf2tools_core::{AddonName, Favorite, StoreItem, StoreItemId};

use super::model::{AddonState, addon_state, downloads_label, ordered, store_release};
use super::{InfoLink, KIND, Library, any_busy, info_links, info_text};
use crate::addon_updates::{AddonEvent, AddonUpdates};
use crate::favorites::{Favorites, favorite_star, favorites_toggle, missing_section};
use crate::i18n::{Phrase, tr};
use crate::ids;
use crate::local_messages::{describe_library, describe_store_status};
use crate::pages::common::{
    SkeletonTop, badge_of, card_frame, empty_state_card, no_tf2_warning, skeleton_cards, steady,
};
use crate::services::{OpError, Tf2State, run_blocking, tf2_state};
use crate::shell::route::{NavigateTo, Page};
use crate::store_download::{StoreDownloads, download_button, format_bytes};
use crate::store_messages::read_failed;
use crate::sync::sync_hub;
use crate::widgets::card_grid::{SHELL_CHROME_WIDTH, columns_for, stretch_rows};
use crate::widgets::{clamp_lines, labelled};
use crate::widgets::scroll::scroll_beside;
use crate::widgets::store_error::store_error_line;

/// v5's placeholder cards while the store loads or a sync fills it.
const SKELETON_CARDS: usize = 6;

/// A card's height in All: py-6 and the 1 px borders, the header (the 16 px name row, gap-1, the
/// 21 px release pill on its own row) and pb-2, gap-6, two 22.5 px description lines with the
/// 16 px size row (mt-2) and pb-2, gap-6, then the 32 px footer button.
pub const MC_CARD_HEIGHT: Pixels =
    px(50. + 16. + 4. + 21. + 8. + 24. + 45. + 8. + 16. + 8. + 24. + 32.);

/// The mastercomfig source. It reloads when TF2's state changes or an addon sync ends.
pub struct MastercomfigTab {
    items: Rc<[StoreItem]>,
    library: Library,
    loaded: bool,
    error: Option<Phrase>,
    reloads: usize,
    /// Whether an addon sync ran at the last hub notification, to catch the run's end.
    hub_running: bool,
    /// An addon run ended and its reload has not landed; the tab still reads as syncing.
    sync_reload_pending: bool,
    load: Option<Task<()>>,
    /// The card grid's scroll.
    scroll: ScrollHandle,
    /// Set while the page is away; it then skips reloads and rereads on return.
    hidden: bool,
    favorites_only: bool,
    /// The starred add-ons the Favorites view draws, frozen when it turns on or the tab
    /// reloads, so an unstarred card stays put until then.
    shown: Option<Vec<StoreItemId>>,
    /// Starred add-ons the store dropped, read while the Favorites filter is on.
    missing: Vec<Favorite>,
    missing_load: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<NavigateTo> for MastercomfigTab {}

impl MastercomfigTab {
    /// Needs the `Services` and `Tf2Global` globals; loads at once.
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        // A new TF2 path changes which addons read Installed.
        let mut subscriptions = vec![cx.observe(&tf2_state(cx), |page, _, cx| page.reload(cx))];
        // Reload once per addon run, on its end (finished, failed or cancelled); ticks and
        // other kinds' runs only redraw the Refresh button.
        let hub = sync_hub(cx);
        let hub_running = hub
            .as_ref()
            .is_some_and(|hub| hub.read(cx).is_running(KIND));
        if let Some(hub) = hub {
            subscriptions.push(cx.observe(&hub, |page, hub, cx| {
                let running = hub.read(cx).is_running(KIND);
                let ended = page.hub_running && !running;
                page.hub_running = running;
                if ended {
                    page.sync_reload_pending = true;
                    page.reload(cx);
                }
                cx.notify();
            }));
        }
        // `AddonUpdates::global` installs `StoreDownloads`, so the progress observer below
        // always exists. Reinstalls redraw their card as "Installing..."; a settled download
        // or reinstall changes the library, so the cards reread it.
        let updates = AddonUpdates::global(cx);
        if let Some(downloads) = StoreDownloads::global(cx) {
            subscriptions.push(cx.observe(&downloads, |_, _, cx| cx.notify()));
        }
        subscriptions.push(cx.observe(&updates, |_, _, cx| cx.notify()));
        subscriptions.push(cx.subscribe(&updates, |page, _, event, cx| match event {
            AddonEvent::Settled { .. } => page.reload(cx),
        }));
        // A star click only redraws; the Favorites view keeps its cards until rebuilt.
        if let Some(favorites) = Favorites::global(cx) {
            subscriptions.push(cx.observe(&favorites, |_, _, cx| cx.notify()));
        }
        let mut page = Self {
            items: Rc::from(Vec::new()),
            library: Rc::default(),
            loaded: false,
            error: None,
            reloads: 0,
            hub_running,
            sync_reload_pending: false,
            load: None,
            scroll: ScrollHandle::new(),
            hidden: false,
            favorites_only: false,
            shown: None,
            missing: Vec::new(),
            missing_load: None,
            _subscriptions: subscriptions,
        };
        page.reload(cx);
        page
    }

    /// True once a load has ended, failed or not.
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// True while an addon sync runs and until the reload after it lands, as v5 holds `syncing`.
    pub fn is_syncing(&self) -> bool {
        self.hub_running || self.sync_reload_pending
    }

    /// Completed loads, counting the first.
    pub fn reloads(&self) -> usize {
        self.reloads
    }

    /// The card state of addon `name`, from the last load.
    pub fn state_of(&self, name: &AddonName) -> AddonState {
        addon_state(self.library.get(name))
    }

    /// Download or Update `name` through `AddonUpdates`, reinstalling when its state is Update.
    /// Does nothing while any download or addon job runs, as v5's `isAnyBusy` gates it.
    pub fn download(&mut self, name: &AddonName, window: &mut Window, cx: &mut Context<Self>) {
        if any_busy(cx) {
            return;
        }
        let display = self
            .items
            .iter()
            .find(|item| matches!(item.id(), StoreItemId::Addon(n) if n == name))
            .map_or_else(|| name.as_str().to_owned(), |item| item.name().to_owned());
        let reinstall = self.state_of(name) == AddonState::Update;
        let win = window.window_handle();
        AddonUpdates::global(cx).update(cx, |u, cx| {
            u.start(name.clone(), display, reinstall, win, cx);
        });
    }

    /// Hides or shows the tab with its page. Shown again, it rereads, since the Addons page may
    /// have changed the library meanwhile; the scroll stays where it was.
    pub fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if hidden != std::mem::replace(&mut self.hidden, hidden) && !hidden {
            self.reload(cx);
        }
    }

    /// Whether the tab sleeps with its page or behind the GameBanana chip.
    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    /// Whether the Favorites filter is on.
    pub fn favorites_only(&self) -> bool {
        self.favorites_only
    }

    /// Turns the Favorites filter on, freezing the starred add-ons and reading the vanished
    /// ones, or off, dropping both.
    pub fn set_favorites_only(&mut self, on: bool, cx: &mut Context<Self>) {
        self.favorites_only = on;
        self.refreeze(cx);
        cx.notify();
    }

    /// Every add-on, in store order, ignoring Favorites.
    pub fn items(&self) -> Rc<[StoreItem]> {
        Rc::clone(&self.items)
    }

    /// Whether the last load failed.
    pub fn load_failed(&self) -> bool {
        self.error.is_some()
    }

    /// One card at All's fixed height (description clamped to two lines), for `items()[ix]`;
    /// an empty cell past the loaded items.
    pub fn card_cell(this: &Entity<Self>, ix: usize, cx: &mut App) -> AnyElement {
        let blocked = any_busy(cx);
        let updates = AddonUpdates::global(cx);
        let tab = this.read(cx);
        // A reload that shrank the list can land before All rebuilds its sections.
        let Some(item) = tab.items.get(ix) else {
            return div().into_any_element();
        };
        let (state, installing) = tab.card_state(item, &updates, cx);
        addon_card(item, state, installing, blocked, this.downgrade(), true, cx)
    }

    // A card's state from the last load, and whether its add-on is reinstalling now.
    fn card_state(
        &self,
        item: &StoreItem,
        updates: &Entity<AddonUpdates>,
        cx: &App,
    ) -> (AddonState, bool) {
        match item.id() {
            StoreItemId::Addon(name) => (
                addon_state(self.library.get(name)),
                updates.read(cx).is_installing(name),
            ),
            StoreItemId::GameBanana(_) | StoreItemId::Curated(_) | _ => {
                (AddonState::Download, false)
            }
        }
    }

    /// The add-on ids the tab draws, in order.
    pub fn shown_items(&self) -> Vec<StoreItemId> {
        let all = self.items.iter().map(|item| item.id().clone());
        match &self.shown {
            Some(shown) => all.filter(|id| shown.contains(id)).collect(),
            None => all.collect(),
        }
    }

    // Rebuilds the Favorites view from the current stars and rereads the vanished add-ons;
    // with the filter off it clears both. A newer read drops one in flight.
    fn refreeze(&mut self, cx: &mut Context<Self>) {
        self.missing.clear();
        self.missing_load = None;
        if !self.favorites_only {
            self.shown = None;
            return;
        }
        let favorites = Favorites::global(cx);
        let favorites = favorites.as_ref().map(|f| f.read(cx));
        self.shown = Some(
            self.items
                .iter()
                .map(|item| item.id().clone())
                .filter(|id| favorites.is_some_and(|f| f.contains(KIND, id)))
                .collect(),
        );
        // The tab has no search, so every vanished add-on lists.
        let reading = run_blocking(cx, |s| {
            s.store
                .missing_favorites(KIND, None)
                .map_err(|e| OpError::Internal(e.to_string()))
        });
        self.missing_load = Some(cx.spawn(async move |page, cx| {
            let read = reading.await;
            let _ = page.update(cx, |page, cx| {
                match read {
                    Ok(missing) => page.missing = missing,
                    Err(err) => tracing::warn!("could not read the vanished favorites: {err}"),
                }
                cx.notify();
            });
        }));
    }

    /// Rereads the store's addons and the library's off the UI thread; a newer reload drops an
    /// older one in flight. Without a TF2 install nothing reads Installed. A hidden page
    /// rereads on return instead.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if self.hidden {
            return;
        }
        let tf2 = tf2_state(cx).read(cx).install().cloned();
        let read = run_blocking(cx, move |s| {
            let items = s.store.store_items(KIND).map_err(|e| {
                describe_store_status(&e).into_op(tr!("messages.action.load_the_store"))
            })?;
            let library = s
                .library
                .list_addons(tf2.as_ref())
                .map_err(|e| describe_library(&e).into_op(tr!("messages.action.load_the_store")))?;
            let library = library.into_iter().map(|e| (e.name().clone(), e)).collect();
            Ok((ordered(items), library))
        });
        self.load = Some(cx.spawn(async move |page, cx| {
            let read = read.await;
            let _ = page.update(cx, |page, cx| {
                match read {
                    Ok((items, library)) => {
                        page.items = items.into();
                        page.library = Rc::new(library);
                        page.error = None;
                        page.refreeze(cx);
                    }
                    Err(err) => page.error = Some(read_failed(&err)),
                }
                page.loaded = true;
                page.sync_reload_pending = false;
                page.reloads += 1;
                cx.notify();
            });
        }));
    }

    /// Follows an info box link: a web link opens in the browser, Addons asks the shell to show
    /// the Addons page.
    pub fn follow_info_link(&mut self, link: InfoLink, cx: &mut Context<Self>) {
        match link.url() {
            Some(url) => cx.open_url(url),
            None => cx.emit(NavigateTo(Page::Addons)),
        }
    }

    // Forces an addon sync; the hub observer reloads when it ends.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if let Some(hub) = sync_hub(cx) {
            hub.update(cx, |hub, cx| hub.start(KIND, true, cx));
        }
    }

    // v5's warning while TF2 is not found; a detection still in flight shows nothing yet.
    fn no_tf2(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let missing = matches!(tf2_state(cx).read(cx), Tf2State::Missing { .. });
        missing.then(|| no_tf2_warning(ids::ADDON_STORE_NO_TF2, tr!("addon_store.no_tf2"), cx))
    }

    // Release badge and subtitle on the left, Refresh on the right; the top bar names the page.
    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let syncing = self.is_syncing();
        let tag = store_release(&self.items).map(|tag| {
            badge_of(
                ids::ADDON_STORE_TAG,
                Tag::secondary(),
                transparent_black(),
                tag.to_owned(),
            )
        });
        h_flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_4()
            .child(
                v_flex()
                    .gap_1()
                    .children(tag.map(|tag| h_flex().child(tag)))
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(tr!("addon_store.heading")),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        favorites_toggle(ids::store_favorites_filter(KIND), self.favorites_only)
                            // Refresh's height, so the header keeps v5's.
                            .h_8()
                            .on_click(cx.listener(|page, _, _, cx| {
                                page.set_favorites_only(!page.favorites_only, cx)
                            })),
                    )
                    .child(
                        Button::new(ids::STORE_REFRESH)
                            .outline()
                            .icon(IconName::RefreshCw)
                            .label(if syncing {
                                tr!("addon_store.button.syncing")
                            } else {
                                tr!("addon_store.button.refresh")
                            })
                            .loading(syncing)
                            .loading_icon(IconName::RefreshCw)
                            .disabled(syncing)
                            .on_click(cx.listener(|page, _, _, cx| page.refresh(cx))),
                    ),
            )
    }

    fn info(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        // The link words are underlined ranges of one wrapping text; a click on either follows it.
        // A word missing from the text just goes without its link.
        let info = info_text();
        let (links, ranges): (Vec<_>, Vec<_>) = info_links(&info).into_iter().unzip();
        let underline = HighlightStyle {
            underline: Some(UnderlineStyle {
                thickness: px(1.),
                ..UnderlineStyle::default()
            }),
            ..HighlightStyle::default()
        };
        let text = StyledText::new(info)
            .with_highlights(ranges.iter().map(|range| (range.clone(), underline)));
        let page = cx.entity().downgrade();
        let text = InteractiveText::new(ids::ADDON_STORE_INFO_TEXT, text).on_click(
            ranges,
            move |ix, _, cx| {
                let _ = page.update(cx, |page, cx| page.follow_info_link(links[ix], cx));
            },
        );
        h_flex()
            .id(ids::ADDON_STORE_INFO)
            .test_support()
            .items_start()
            .gap_3()
            .p_4()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .bg(theme.muted.opacity(0.3))
            .text_color(theme.muted_foreground)
            .child(
                Icon::new(IconName::Info)
                    .with_size(Size::Size(px(20.)))
                    .mt_0p5()
                    .flex_none(),
            )
            // min_w_0 lets the sentence wrap inside the box instead of sizing the row to one line.
            .child(div().flex_1().min_w_0().text_sm().child(text))
    }

    // The same inline error as the HUD Store's Curated tab.
    fn error_line(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let error = self.error.as_ref()?.text();
        let this = cx.entity().downgrade();
        Some(store_error_line(
            error,
            move |_, cx| {
                this.update(cx, |page, cx| page.reload(cx)).ok();
            },
            cx,
        ))
    }

    // v5's states: skeletons before the first load and while a sync fills an empty store, the
    // WifiOff card when a good load found no addons and nothing syncs, else the cards. Both
    // grids take v5's viewport breakpoints; the few dozen cards need no virtualization.
    fn body(&self, viewport_width: Pixels, cx: &mut Context<Self>) -> Option<AnyElement> {
        let columns = columns_for(viewport_width - SHELL_CHROME_WIDTH);
        let skeletons =
            |id, label| skeleton_cards(id, label, SKELETON_CARDS, columns, SkeletonTop::None, cx);
        if !self.loaded {
            return Some(skeletons(ids::STORE_LOADING, tr!("store_grid.loading")));
        }
        if self.items.is_empty() {
            if self.is_syncing() {
                return Some(skeletons(ids::STORE_SYNCING, tr!("addon_store.syncing")));
            }
            if self.error.is_some() {
                return None;
            }
            return Some(empty_state_card(
                ids::STORE_EMPTY,
                IconName::WifiOff,
                tr!("addon_store.unloaded"),
                None,
                tr!("store_grid.hint.offline"),
                cx,
            ));
        }
        let missing = (!self.missing.is_empty()).then(|| missing_section(KIND, &self.missing, cx));
        let shown = |item: &&StoreItem| self.shown.as_ref().is_none_or(|s| s.contains(item.id()));
        // Nothing starred yet says so; starred add-ons the list no longer holds read as a filter.
        if !self.items.iter().any(|item| shown(&item)) {
            let unstarred = Favorites::global(cx).is_some_and(|f| f.read(cx).none_of_kind(KIND));
            let (title, hint) = if unstarred {
                (
                    tr!("store_grid.favorites.empty"),
                    tr!("store_grid.favorites.empty_hint"),
                )
            } else {
                (
                    tr!("store_grid.no_match.filters.items"),
                    tr!("store_grid.hint.filters"),
                )
            };
            let empty = empty_state_card(ids::STORE_EMPTY, IconName::Star, title, None, hint, cx);
            return Some(
                v_flex()
                    .gap_6()
                    .child(empty)
                    .children(missing)
                    .into_any_element(),
            );
        }
        let page = cx.entity().downgrade();
        let updates = AddonUpdates::global(cx);
        let blocked = any_busy(cx);
        let cards = self
            .items
            .iter()
            .filter(shown)
            .map(|item| {
                let (state, installing) = self.card_state(item, &updates, cx);
                addon_card(item, state, installing, blocked, page.clone(), false, cx)
            })
            .collect();
        Some(
            scroll_beside(
                ids::grid_scrollbar(ids::STORE_GRID),
                &self.scroll,
                div()
                    .id(ids::STORE_GRID)
                    .test_support()
                    .size_full()
                    .track_scroll(&self.scroll)
                    .overflow_y_scroll()
                    .child(stretch_rows(cards, columns))
                    .children(missing.map(|missing| div().pt_6().child(missing))),
            )
            .size_full()
            .into_any_element(),
        )
    }
}

impl Render for MastercomfigTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport_width = window.viewport_size().width;
        v_flex()
            .size_full()
            .gap_6()
            .children(self.no_tf2(cx))
            .child(self.header(cx))
            .child(self.info(cx))
            .children(self.error_line(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .children(self.body(viewport_width, cx)),
            )
    }
}

// v5's store AddonCard: name with a check when installed, the release tag, the description,
// size and downloads, then a Download or Update button or an In Library or Installed badge.
// `fixed` draws it at All's MC_CARD_HEIGHT with the description clamped to two lines.
fn addon_card(
    item: &StoreItem,
    state: AddonState,
    installing: bool,
    blocked: bool,
    page: WeakEntity<MastercomfigTab>,
    fixed: bool,
    cx: &App,
) -> AnyElement {
    let id = item.id().clone();
    let star = favorite_star(
        ids::store_favorite(KIND, &id),
        Favorite::from_item(KIND, item),
        cx,
    );
    let theme = cx.theme();
    let footer = if installing {
        Button::new(ids::store_download(KIND, &id))
            .primary()
            .label(tr!("addon_store.button.installing"))
            .loading(true)
            .disabled(true)
            .into_any_element()
    } else if let (true, StoreItemId::Addon(name)) = (state.is_action(), &id) {
        let name = name.clone();
        let click = move |window: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |page, cx| page.download(&name, window, cx));
        };
        download_button(
            KIND,
            &id,
            IconName::Download,
            state.label(),
            false,
            blocked,
            click,
            cx,
        )
    } else {
        let icon = match state {
            AddonState::Installed => IconName::CircleCheck,
            AddonState::Download | AddonState::InLibrary | AddonState::Update => IconName::Library,
        };
        div()
            .id(ids::store_state(KIND, &id))
            .aria_label(state.label())
            .test_support()
            .w_full()
            .child(
                steady(
                    Tag::secondary()
                        .w_full()
                        .py_1p5()
                        .justify_center()
                        .gap_1p5()
                        .child(Icon::new(icon).xsmall())
                        .child(state.label()),
                )
                .w_full(),
            )
            .into_any_element()
    };
    card_frame(cx)
        .when(fixed, |card| card.h(MC_CARD_HEIGHT))
        .id(ids::store_card(KIND, &id))
        .accessibility_id(ids::store_card(KIND, &id).to_string())
        .aria_label(item.name().to_owned())
        .test_support()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        // The library card's v5 spacing: py-6 gap-6, a pb-2 header, a pb-2 growing content.
        .px_6()
        .py_6()
        .gap_6()
        // The header gives the name its own row beside the star; the release pill sits below it.
        .child(
            v_flex()
                .gap_1()
                .pb_2()
                .child(
                    h_flex()
                        .items_start()
                        .justify_between()
                        .gap_2()
                        .child(
                            h_flex()
                                .min_w_0()
                                .flex_1()
                                .items_center()
                                .gap_1p5()
                                .child(labelled(
                                    div()
                                        .truncate()
                                        .line_height(px(16.))
                                        .font_weight(FontWeight::SEMIBOLD),
                                    ids::store_card_name(KIND, &id),
                                    item.name().to_owned(),
                                ))
                                .children((state == AddonState::Installed).then(|| {
                                    div()
                                        .id(ids::store_check(KIND, &id))
                                        .test_support()
                                        .flex_none()
                                        .child(
                                            Icon::new(IconName::CircleCheck)
                                                .with_size(Size::Medium)
                                                .text_color(theme.primary),
                                        )
                                })),
                        )
                        // The star closes the name row, top right. Its slot is the name line's
                        // 16 px and the button overflows it evenly, so the row keeps v5's height.
                        .child(
                            div()
                                .flex_none()
                                .h(px(16.))
                                .flex()
                                .items_center()
                                .child(star),
                        ),
                )
                .children(item.release_tag().map(|tag| {
                    div().flex_none().child(badge_of(
                        ids::store_release_tag(KIND, &id),
                        Tag::secondary().outline().text_color(theme.foreground),
                        theme.border,
                        tag.to_owned(),
                    ))
                })),
        )
        .child(
            v_flex()
                .flex_1()
                .pb_2()
                .text_color(theme.muted_foreground)
                .child(
                    div()
                        .id(ids::store_description(KIND, &id))
                        .test_support()
                        .text_sm()
                        .when(fixed, |d| clamp_lines(d, 2))
                        .child(item.description().to_owned()),
                )
                .child(
                    h_flex()
                        .mt_2()
                        .gap_3()
                        .text_xs()
                        .line_height(px(16.))
                        .child(format_bytes(item.file_size()))
                        .child(downloads_label(item.download_count())),
                ),
        )
        .child(footer)
        .into_any_element()
}
