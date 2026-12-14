//! The HUD Store's Curated tab: every hud-db HUD read once, filtered in memory with v5's
//! toolbar, on a virtualized card grid.

use std::cell::Cell;
use std::collections::{BTreeSet, HashSet};
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{
    Button, ButtonVariants as _, Toggle, ToggleGroup, ToggleVariants as _,
};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ObjectFit, ParentElement as _, Pixels, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Subscription, Task,
    TestSupportExt as _, Window, canvas, div, img, px,
};
use tf2tools_core::{Favorite, Provenance, StoreItemId, StoreKind};

use super::bodies::{OnFacet, curated_body};
use super::curated::{CuratedFilter, CuratedHud, Facet, Os, count_label, facets};
use crate::favorites::{Favorites, favorite_star, favorites_toggle, missing_section};
use crate::gb_card::OpenCard;
use crate::i18n::{self, Phrase, tr};
use crate::ids;
use crate::local_messages::{describe_library, describe_store_status};
use crate::pages::common::{
    SkeletonTop, badge_rows, card_frame, empty_state_card, skeleton_cards, tag_button,
};
use crate::remote_images::{ImageKey, RemoteImage, RemoteImages};
use crate::services::{OpError, run_blocking};
use crate::shell::CONTENT_PADDING;
use crate::store_detail::{DetailItem, OnTag, open_detail};
use crate::store_download::{DownloadEvent, StoreDownloads, download_button};
use crate::store_messages::read_failed;
use crate::sync::{SyncEvent, sync_hub};
use crate::widgets::Named as _;
use crate::widgets::card_grid::{CardGrid, SHELL_CHROME_WIDTH, columns_for_store};
use crate::widgets::labelled;
use crate::widgets::search::search_input;
use crate::widgets::store_error::store_error_line;

const KIND: StoreKind = StoreKind::CuratedHuds;
/// v5's placeholder count while the store loads or a sync fills it.
const SKELETON_CARDS: usize = 8;
/// The 24 px top padding plus v5's gap-6 body of name block, flags and button under a card's
/// 16:9 screenshot: 420 px at v5's 272 px column, as its first screen shows.
const CARD_TEXT_HEIGHT: Pixels = px(267.);
/// v5 shows at most this many flags on a card.
const CARD_FLAGS: usize = 4;
/// The flags wrap onto at most this many rows; a flag past them is hidden whole.
const FLAG_ROWS: usize = 2;
/// The "More filters" chip rows, in v5's order.
const FACET_ROWS: [Facet; 4] = [Facet::Flag, Facet::Tag, Facet::Gamemode, Facet::Resolution];

// A "More filters" row's title, in the player's language.
fn facet_title(facet: Facet) -> SharedString {
    match facet {
        Facet::Flag => tr!("hud_store.filter.features"),
        Facet::Tag => tr!("hud_store.filter.tags"),
        Facet::Gamemode => tr!("hud_store.filter.gamemode"),
        Facet::Resolution => tr!("hud_store.filter.resolution"),
    }
}

/// The Curated tab. Filters apply in memory, so every change redraws at once.
pub struct CuratedTab {
    huds: Rc<[CuratedHud]>,
    /// Each HUD's favorite snapshot, index-aligned with `huds`.
    snapshots: Rc<[Favorite]>,
    /// Every facet's values across the HUDs, in `FACET_ROWS` order.
    facet_values: Vec<Vec<String>>,
    filter: CuratedFilter,
    favorites_only: bool,
    /// Starred HUDs the store dropped, matching the search, while the Favorites filter is on.
    missing: Vec<Favorite>,
    missing_load: Option<Task<()>>,
    /// Indices into `huds` that pass the filter.
    shown: Rc<[usize]>,
    /// The `hud_id`s of curated HUDs in the library.
    downloaded: Rc<HashSet<String>>,
    loaded: bool,
    error: Option<Phrase>,
    /// A curated sync finished and its reload has not landed; the tab still reads as syncing.
    sync_reload_pending: bool,
    more: bool,
    search: Entity<InputState>,
    /// The language the search placeholder was titled in.
    language: &'static str,
    grid: CardGrid,
    /// The grid's last drawn range, as indices into `shown`.
    visible: Range<usize>,
    viewer: String,
    load: Option<Task<()>>,
    /// Set while the HUD Store is away; the tab then holds its reloads and image wants.
    hidden: bool,
    on_facet: OnFacet,
    /// The HUD Store page's scroll, which the grid's floor is measured against.
    page_scroll: Option<ScrollHandle>,
    /// Last frame's grid top within the scrolled page and the page's height.
    grid_at: Rc<Cell<(Pixels, Pixels)>>,
    _subscriptions: Vec<Subscription>,
}

impl CuratedTab {
    /// Needs the `Services` global. Presets the OS filter to the running OS, then loads.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_filter(CuratedFilter::new(Os::current()), window, cx)
    }

    /// Like `new`, with no OS preset (the cleared filter: prereleases hidden), for the All view.
    pub fn for_all(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut filter = CuratedFilter::new(Os::current());
        filter.clear();
        Self::with_filter(filter, window, cx)
    }

    fn with_filter(filter: CuratedFilter, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("store_grid.search.huds"))
                .clean_on_escape()
        });
        let mut subscriptions = vec![cx.subscribe(&search, |tab, input, event, cx| {
            if matches!(event, InputEvent::Change) {
                let text = input.read(cx).value().to_string();
                tab.set_search(text, cx);
            }
        })];
        // Cards redraw on download progress, and a finished curated download rereads which
        // HUDs the library holds, so its card flips to "Re-download".
        if let Some(downloads) = StoreDownloads::global(cx) {
            subscriptions.push(cx.observe(&downloads, |_, _, cx| cx.notify()));
            subscriptions.push(cx.subscribe(&downloads, |tab, _, event, cx| {
                if matches!(event, DownloadEvent::Finished { target } if target.kind == KIND) {
                    tab.reload(cx);
                }
            }));
        }
        // An empty store says it is syncing while the hub runs, and a finished curated sync
        // rereads the HUDs, so a first launch fills the tab without leaving the page.
        if let Some(hub) = sync_hub(cx) {
            subscriptions.push(cx.observe(&hub, |_, _, cx| cx.notify()));
            subscriptions.push(cx.subscribe(&hub, |tab, _, event: &SyncEvent, cx| {
                if matches!(event, SyncEvent::Finished { kind } if *kind == KIND) {
                    tab.sync_reload_pending = true;
                    tab.reload(cx);
                }
            }));
        }
        // A star click only redraws, so an unstarred card stays in the Favorites view until
        // the next refilter.
        if let Some(favorites) = Favorites::global(cx) {
            subscriptions.push(cx.observe(&favorites, |_, _, cx| cx.notify()));
        }
        // Thumbnails redraw the tab as they land, and the tab's wants go with it.
        let viewer = format!("hud-store-curated:{}", cx.entity_id());
        if let Some(images) = RemoteImages::global(cx) {
            subscriptions.push(cx.observe(&images, |_, _, cx| cx.notify()));
            let released = viewer.clone();
            subscriptions.push(cx.on_release(move |_, cx| {
                images.update(cx, |images, cx| images.want(&released, Vec::new(), cx));
            }));
        }
        let mut grid = CardGrid::store(ids::STORE_GRID, 4);
        let this = cx.entity().downgrade();
        grid.on_visible(move |range, cx| {
            let _ = this.update(cx, |tab, cx| {
                tab.visible = range;
                tab.want_images(cx);
            });
        });
        // Card and detail chips reach the tab through a weak handle, so a chip never keeps it alive.
        let on_facet: OnFacet = {
            let this = cx.entity().downgrade();
            Rc::new(move |facet, value, _, cx| {
                let _ = this.update(cx, |tab, cx| tab.select_facet(facet, value, cx));
            })
        };
        let mut tab = Self {
            huds: Rc::from(Vec::new()),
            snapshots: Rc::from(Vec::new()),
            facet_values: Vec::new(),
            filter,
            favorites_only: false,
            missing: Vec::new(),
            missing_load: None,
            shown: Rc::from(Vec::new()),
            downloaded: Rc::default(),
            loaded: false,
            error: None,
            sync_reload_pending: false,
            more: false,
            search,
            language: i18n::current(),
            grid,
            visible: 0..0,
            viewer,
            load: None,
            hidden: false,
            on_facet,
            page_scroll: None,
            grid_at: Rc::default(),
            _subscriptions: subscriptions,
        };
        tab.reload(cx);
        tab
    }

    /// Measures the grid against `scroll`, the page's scroll, so a page too short for the
    /// toolbar and a card row gives the grid the page's whole height.
    pub fn in_page(self, scroll: ScrollHandle) -> Self {
        Self {
            page_scroll: Some(scroll),
            ..self
        }
    }

    // One card row at least. When the open filters leave less than that under them, the grid
    // takes the page's height, so scrolling the page to its end shows the whole grid.
    fn grid_floor(&self) -> Pixels {
        let floor = self.grid.row_height_for(card_height);
        let (top, height) = self.grid_at.get();
        if height > px(0.) && height - top - CONTENT_PADDING < floor {
            floor.max(height - CONTENT_PADDING)
        } else {
            floor
        }
    }

    // A canvas over the grid box recording its top in the scrolled page and the page's height;
    // a change asks for another frame, since the floor reads them.
    fn grid_watch(&self) -> Option<impl IntoElement> {
        let (measured, page) = (Rc::clone(&self.grid_at), self.page_scroll.clone()?);
        Some(
            canvas(
                move |bounds, window, _| {
                    let page_bounds = page.bounds();
                    let top = bounds.origin.y - page_bounds.origin.y - page.offset().y;
                    let at = (top, page_bounds.size.height);
                    if measured.get() != at {
                        measured.set(at);
                        window.request_animation_frame();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
    }

    /// True once a load has ended, read or failed.
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// The last load's failure, until a load succeeds.
    pub fn load_error(&self) -> Option<SharedString> {
        self.error.as_ref().map(Phrase::text)
    }

    /// True when the store holds no curated HUDs at all, before any filter.
    pub fn is_store_empty(&self) -> bool {
        self.huds.is_empty()
    }

    /// True while a curated sync runs and until the reload after it lands, as v5 holds `syncing`.
    pub fn is_syncing(&self, cx: &App) -> bool {
        self.sync_reload_pending || sync_hub(cx).is_some_and(|hub| hub.read(cx).is_running(KIND))
    }

    /// The card grid's scroll handle; its offset is what the grid drew.
    pub fn grid_scroll(&self) -> ScrollHandle {
        self.grid.scroll_handle().0.borrow().base_handle.clone()
    }

    /// The `hud_id`s that pass the filter, in list order.
    pub fn shown_ids(&self) -> Vec<String> {
        self.shown
            .iter()
            .map(|&ix| self.huds[ix].hud_id.clone())
            .collect()
    }

    pub fn filter(&self) -> &CuratedFilter {
        &self.filter
    }

    /// Whether the Favorites filter is on.
    pub fn favorites_only(&self) -> bool {
        self.favorites_only
    }

    /// Turns the Favorites filter on or off and refilters.
    pub fn set_favorites_only(&mut self, on: bool, cx: &mut Context<Self>) {
        if on != self.favorites_only {
            self.favorites_only = on;
            self.refilter(cx);
        }
    }

    /// The starred HUDs the store no longer lists, read while the Favorites filter is on.
    pub fn missing(&self) -> &[Favorite] {
        &self.missing
    }

    /// The store search box.
    pub fn search_input(&self) -> &Entity<InputState> {
        &self.search
    }

    /// Filters on `text` at once; the list is in memory, so there is no debounce.
    pub fn set_search(&mut self, text: String, cx: &mut Context<Self>) {
        self.filter.search = text;
        self.refilter(cx);
    }

    /// Hides or shows the tab with its page. Hidden, it drops its image wants and skips
    /// reloads; shown again, it rereads the store and the library, keeping filters and scroll.
    pub fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if hidden == std::mem::replace(&mut self.hidden, hidden) {
            return;
        }
        if hidden {
            if let Some(images) = RemoteImages::global(cx) {
                images.update(cx, |images, cx| images.want(&self.viewer, Vec::new(), cx));
            }
            return;
        }
        self.reload(cx);
    }

    /// The shown HUDs as drawable cards, detached from the tab.
    pub fn cards(&self) -> CuratedCards {
        CuratedCards {
            huds: Rc::clone(&self.huds),
            snapshots: Rc::clone(&self.snapshots),
            shown: Rc::clone(&self.shown),
            downloaded: Rc::clone(&self.downloaded),
        }
    }

    /// The shown indices the All view drew; asks for their screenshots.
    pub fn set_visible(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.visible = range;
        self.want_images(cx);
    }

    /// Whether the library holds the curated HUD `hud_id`.
    pub fn is_downloaded(&self, hud_id: &str) -> bool {
        self.downloaded.contains(hud_id)
    }

    // Reads the curated HUDs and the library's curated ids off the UI thread; a newer
    // reload drops an older one in flight. A hidden tab rereads on return instead.
    fn reload(&mut self, cx: &mut Context<Self>) {
        if self.hidden {
            return;
        }
        let read = run_blocking(cx, |s| {
            let items = s.store.store_items(KIND).map_err(|e| {
                describe_store_status(&e).into_op(tr!("messages.action.load_the_store"))
            })?;
            let library = s
                .library
                .list_huds()
                .map_err(|e| describe_library(&e).into_op(tr!("messages.action.load_the_store")))?;
            let (huds, snapshots): (Vec<CuratedHud>, Vec<Favorite>) = items
                .iter()
                .filter_map(|i| CuratedHud::from_item(i).map(|h| (h, Favorite::from_item(KIND, i))))
                .unzip();
            let downloaded: HashSet<String> = library
                .iter()
                .filter_map(|hud| match hud.provenance() {
                    Provenance::Curated { hud_id } => Some(hud_id.clone()),
                    Provenance::Local | Provenance::GameBanana { .. } | _ => None,
                })
                .collect();
            Ok((huds, snapshots, downloaded))
        });
        self.load = Some(cx.spawn(async move |tab, cx| {
            let read = read.await;
            let _ = tab.update(cx, |tab, cx| {
                match read {
                    Ok((huds, snapshots, downloaded)) => {
                        tab.facet_values = FACET_ROWS.iter().map(|f| facets(&huds, *f)).collect();
                        tab.huds = huds.into();
                        tab.snapshots = snapshots.into();
                        tab.downloaded = Rc::new(downloaded);
                        tab.error = None;
                    }
                    Err(err) => tab.error = Some(read_failed(&err)),
                }
                // A failed load ends the skeleton too, so v5's "Could not load store" shows.
                tab.loaded = true;
                tab.sync_reload_pending = false;
                tab.refilter(cx);
            });
        }));
    }

    // Applies the filter. The re-armed grid hook asks for the new cards' thumbnails on the
    // next frame; an empty list draws no grid, so it asks directly to drop the old ones.
    fn refilter(&mut self, cx: &mut Context<Self>) {
        let mut shown = self.filter.apply(&self.huds);
        if self.favorites_only {
            let favorites = Favorites::global(cx);
            let favorites = favorites.as_ref().map(|f| f.read(cx));
            shown.retain(|&ix| {
                let id = StoreItemId::Curated(self.huds[ix].hud_id.clone());
                favorites.is_some_and(|f| f.contains(KIND, &id))
            });
        }
        self.shown = shown.into();
        self.grid.rearm();
        if self.shown.is_empty() {
            self.want_images(cx);
        }
        self.read_missing(cx);
        cx.notify();
    }

    // Rereads the vanished favorites for the Favorites view; a newer read drops one in flight.
    fn read_missing(&mut self, cx: &mut Context<Self>) {
        self.missing.clear();
        self.missing_load = None;
        if !self.favorites_only || !untouched_beyond_search(&self.filter) {
            return;
        }
        let search = (!self.filter.search.trim().is_empty()).then(|| self.filter.search.clone());
        let reading = run_blocking(cx, move |s| {
            s.store
                .missing_favorites(KIND, search.as_deref())
                .map_err(|e| OpError::Internal(e.to_string()))
        });
        self.missing_load = Some(cx.spawn(async move |tab, cx| {
            let read = reading.await;
            let _ = tab.update(cx, |tab, cx| {
                match read {
                    Ok(missing) => tab.missing = missing,
                    Err(err) => tracing::warn!("could not read the vanished favorites: {err}"),
                }
                cx.notify();
            });
        }));
    }

    fn edit_filter(&mut self, edit: impl FnOnce(&mut CuratedFilter), cx: &mut Context<Self>) {
        edit(&mut self.filter);
        self.refilter(cx);
    }

    /// A chip's click: selects `value` on `facet`, never deselecting it, and opens the facet rows
    /// so the selection shows.
    pub fn select_facet(&mut self, facet: Facet, value: &str, cx: &mut Context<Self>) {
        if !self.filter.is_selected(facet, value) {
            self.edit_filter(|f| f.toggle(facet, value), cx);
        }
        if !self.more {
            self.more = true;
            cx.notify();
        }
    }

    // v5's Clear: the filter's defaults, Favorites off, and an emptied search box.
    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.favorites_only = false;
        self.edit_filter(CuratedFilter::clear, cx);
    }

    // Asks for the first screenshot of each drawn card.
    fn want_images(&mut self, cx: &mut Context<Self>) {
        let Some(images) = RemoteImages::global(cx) else {
            return;
        };
        let end = self.visible.end.min(self.shown.len());
        let start = self.visible.start.min(end);
        let keys: Vec<ImageKey> = self.shown[start..end]
            .iter()
            .filter_map(|&ix| self.huds[ix].images.first().map(|url| ImageKey::card(url)))
            .collect();
        images.update(cx, |images, cx| images.want(&self.viewer, keys, cx));
    }

    // v5's toolbar: count and search, then OS toggles, prereleases, Clear and More filters.
    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let count = if self.loaded {
            count_label(self.shown.len(), self.huds.len())
        } else {
            String::new()
        };
        // v5's joined outline group: the next on/off set comes back whole and replaces `os`.
        let os_group = ToggleGroup::new(ids::STORE_FILTER_OS_GROUP)
            .outline()
            .segmented()
            .children(Os::ALL.map(|os| {
                Toggle::new(ids::store_filter_os(os.key()))
                    .label(os.label())
                    // The kit's toggle reads its name from the tooltip, not the label.
                    .tooltip(tr!("hud_store.filter.os_tooltip", os = os.label()))
                    .checked(self.filter.os.contains(&os))
                    .px_3()
                    .font_weight(FontWeight::MEDIUM)
            }))
            .on_click(cx.listener(|tab, next: &Vec<bool>, _, cx| {
                let next = next.clone();
                tab.edit_filter(
                    |f| {
                        f.os = Os::ALL
                            .into_iter()
                            .zip(next)
                            .filter(|(_, on)| *on)
                            .map(|(os, _)| os)
                            .collect()
                    },
                    cx,
                );
            }));
        // v5's gap-6 column: the search row, then the filter rows 24 px below.
        v_flex()
            .gap_6()
            .child(
                h_flex()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .id(ids::STORE_SEARCH)
                            .test_support()
                            .w(px(288.))
                            .child(
                                search_input(&self.search, ids::STORE_SEARCH_CLEAR, muted, cx)
                                    .h_9(),
                            ),
                    )
                    .child(labelled(
                        div().text_sm().text_color(muted),
                        ids::STORE_COUNT,
                        count,
                    )),
            )
            // v5's StoreFilters: the filter row, then the expanded facets 12 px below.
            .child(
                v_flex()
                    .gap_3()
                    .child(
                        h_flex()
                            .gap_4()
                            .items_center()
                            .flex_wrap()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(labelled(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(muted),
                                        ids::STORE_FILTER_OS_LABEL,
                                        tr!("hud_store.filter.os"),
                                    ))
                                    .child(
                                        div()
                                            .id(ids::STORE_FILTER_OS_GROUP)
                                            .test_support()
                                            .child(os_group),
                                    ),
                            )
                            .child(
                                Checkbox::new(ids::STORE_FILTER_PRERELEASE)
                                    .label(tr!("hud_store.filter.hide_prereleases"))
                                    .checked(self.filter.hide_prerelease)
                                    .on_click(cx.listener(|tab, checked: &bool, _, cx| {
                                        let checked = *checked;
                                        tab.edit_filter(|f| f.hide_prerelease = checked, cx);
                                    })),
                            )
                            .child(
                                h_flex()
                                    .ml_auto()
                                    .gap_2()
                                    .child(
                                        favorites_toggle(
                                            ids::store_favorites_filter(KIND),
                                            self.favorites_only,
                                        )
                                        // Clear and More's height, so the filter row keeps v5's.
                                        .h_8()
                                        .on_click(
                                            cx.listener(|tab, _, _, cx| {
                                                tab.set_favorites_only(!tab.favorites_only, cx)
                                            }),
                                        ),
                                    )
                                    // v5 offers Clear only under hasActiveFilters; Favorites counts.
                                    // Without a filter an unseen stand-in keeps its room, so
                                    // Favorites never moves.
                                    .child(if self.filter.is_active() || self.favorites_only {
                                        Button::new(ids::STORE_FILTER_CLEAR)
                                            .ghost()
                                            .icon(IconName::X)
                                            .label(tr!("hud_store.filter.clear"))
                                            .on_click(cx.listener(|tab, _, window, cx| {
                                                tab.clear(window, cx)
                                            }))
                                            .into_any_element()
                                    } else {
                                        div()
                                            .invisible()
                                            .child(
                                                Button::new(ids::STORE_FILTER_CLEAR_SPACE)
                                                    .ghost()
                                                    .icon(IconName::X)
                                                    .label(tr!("hud_store.filter.clear"))
                                                    .disabled(true),
                                            )
                                            .into_any_element()
                                    })
                                    .child(
                                        Button::new(ids::STORE_FILTER_MORE)
                                            .ghost()
                                            .icon(if self.more {
                                                IconName::ChevronUp
                                            } else {
                                                IconName::ChevronDown
                                            })
                                            .label(if self.more {
                                                tr!("hud_store.filter.less")
                                            } else {
                                                tr!("hud_store.filter.more")
                                            })
                                            .on_click(cx.listener(|tab, _, _, cx| {
                                                tab.more = !tab.more;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .children(self.more.then(|| self.facet_rows(cx))),
            )
    }

    // One row of toggle chips per facet that has values.
    fn facet_rows(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let rows = FACET_ROWS
            .iter()
            .zip(&self.facet_values)
            .filter(|(_, values)| !values.is_empty())
            .map(|(&facet, values)| {
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        div()
                            .w(px(96.))
                            .text_sm()
                            .text_color(muted)
                            .child(facet_title(facet)),
                    )
                    .children(values.iter().map(|value| {
                        let owned = value.clone();
                        chip(
                            ids::store_filter(facet.key(), value),
                            value.clone(),
                            self.filter.is_selected(facet, value),
                        )
                        .on_click(cx.listener(move |tab, _, _, cx| {
                            tab.edit_filter(|f| f.toggle(facet, &owned), cx)
                        }))
                    }))
            })
            .collect::<Vec<_>>();
        v_flex().gap_2().children(rows)
    }

    // The tab is kept while the page lives, so a language switch retitles its search box.
    fn follow_language(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.language == i18n::current() {
            return;
        }
        self.language = i18n::current();
        let placeholder = tr!("store_grid.search.huds");
        self.search.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx)
        });
    }

    fn error_line(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let error = self.error.as_ref()?.text();
        let this = cx.entity().downgrade();
        Some(store_error_line(
            error,
            move |_, cx| {
                this.update(cx, |tab, cx| tab.reload(cx)).ok();
            },
            cx,
        ))
    }

    // v5's states: skeletons before the first load and while a sync fills an empty store, the
    // WifiOff card for an empty idle store, the Store card when the filters hide every HUD.
    // The skeletons take v5's viewport breakpoints, since the grid has no measured width yet.
    fn body(&self, viewport_width: Pixels, cx: &mut Context<Self>) -> Option<AnyElement> {
        let columns = columns_for_store(viewport_width - SHELL_CHROME_WIDTH, 4);
        let skeletons =
            |id, label| skeleton_cards(id, label, SKELETON_CARDS, columns, SkeletonTop::Image, cx);
        if !self.loaded {
            return Some(skeletons(ids::STORE_LOADING, tr!("store_grid.loading")));
        }
        if self.shown.is_empty() {
            if self.huds.is_empty() {
                if self.is_syncing(cx) {
                    return Some(skeletons(
                        ids::STORE_SYNCING,
                        tr!("store_grid.syncing.huds"),
                    ));
                }
                return Some(empty_state_card(
                    ids::STORE_UNLOADED,
                    IconName::WifiOff,
                    tr!("hud_store.curated.unloaded"),
                    None,
                    tr!("store_grid.hint.offline"),
                    cx,
                ));
            }
            return Some(empty_state_card(
                ids::STORE_EMPTY,
                IconName::Store,
                tr!("store_grid.no_match.filters.huds"),
                Some(ids::STORE_EMPTY_HINT),
                tr!("store_grid.hint.filters"),
                cx,
            ));
        }
        let (cards, on_facet) = (self.cards(), Rc::clone(&self.on_facet));
        Some(
            self.grid
                .render_sized(cards.len(), card_height, move |ix, window, cx| {
                    cards.render(ix, &on_facet, window, cx)
                }),
        )
    }
}

/// The curated tab's shown HUDs at one moment, drawable without the tab.
#[derive(Clone)]
pub struct CuratedCards {
    huds: Rc<[CuratedHud]>,
    snapshots: Rc<[Favorite]>,
    shown: Rc<[usize]>,
    downloaded: Rc<HashSet<String>>,
}

impl CuratedCards {
    pub fn len(&self) -> usize {
        self.shown.len()
    }

    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }

    /// The curated card for shown index `ix`; its flag chips call `on_facet`.
    pub fn render(
        &self,
        ix: usize,
        on_facet: &OnFacet,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let hud = &self.huds[self.shown[ix]];
        let downloaded = self.downloaded.contains(&hud.hud_id);
        curated_card(
            hud,
            &self.snapshots[self.shown[ix]],
            downloaded,
            on_facet,
            window,
            cx,
        )
    }
}

// Whether only a search, besides the first-load OS preset or no OS at all, narrows the list.
// A snapshot keeps no OS or facet data, so the vanished section follows a search alone.
fn untouched_beyond_search(filter: &CuratedFilter) -> bool {
    let mut cleared = CuratedFilter::new(Os::current());
    cleared.clear();
    let os_untouched = filter.os.is_empty() || filter.os == BTreeSet::from([Os::current()]);
    let rest = CuratedFilter {
        search: String::new(),
        os: BTreeSet::new(),
        ..filter.clone()
    };
    os_untouched && rest == cleared
}

/// A curated card's height in a cell `width` wide: its 16:9 screenshot over its text.
pub fn card_height(width: Pixels) -> Pixels {
    width * (9. / 16.) + CARD_TEXT_HEIGHT
}

// A filter toggle: primary while selected, outline otherwise.
fn chip(id: gpui_kit::ElementId, label: impl Into<SharedString>, selected: bool) -> Button {
    let button = Button::new(id).small().label(label);
    if selected {
        button.primary()
    } else {
        button.outline()
    }
}

// v5's store HudCard: screenshot, name with a check when downloaded, author, up to four
// flags that select their facet, and the button that opens the detail dialog.
fn curated_card(
    hud: &CuratedHud,
    favorite: &Favorite,
    downloaded: bool,
    on_facet: &OnFacet,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = StoreItemId::Curated(hud.hud_id.clone());
    // The flag buttons need the app mutably, so they are built before the theme is borrowed.
    let flags: Vec<AnyElement> = hud
        .flags
        .iter()
        .take(CARD_FLAGS)
        .enumerate()
        .map(|(ix, f)| {
            let on_facet = Rc::clone(on_facet);
            let on_flag: OnTag = Rc::new(move |value, window, cx| {
                on_facet(Facet::Flag, value, window, cx);
            });
            tag_button(
                ids::store_card_tag(KIND, &id, ix),
                f.clone(),
                on_flag,
                window,
                cx,
            )
        })
        .collect();
    let star = favorite_star(ids::store_favorite(KIND, &id), favorite.clone(), cx);
    let theme = cx.theme();
    let hover = crate::theme::card_hover(theme);
    let item = DetailItem {
        kind: KIND,
        id: id.clone(),
        name: hud.name.clone(),
        in_library: downloaded,
    };
    let shot = div()
        .id(ids::store_card_image(KIND, &id))
        .test_support()
        .relative()
        .flex_none()
        .w_full()
        .aspect_ratio(16. / 9.)
        .overflow_hidden()
        .bg(theme.muted);
    let image = hud
        .images
        .first()
        .zip(RemoteImages::global(cx))
        .map(|(url, images)| images.read(cx).image(&ImageKey::card(url)));
    let shot = match image {
        Some(RemoteImage::Ready(image)) => {
            shot.child(img(image).size_full().object_fit(ObjectFit::Cover))
        }
        _ => shot,
    };
    let label = if downloaded {
        tr!("store_download.button.redownload")
    } else {
        tr!("store_download.button.download")
    };
    // v5 opens the detail from a click anywhere on the card, the button included.
    let body_facet = Rc::clone(on_facet);
    let open: OpenCard = Rc::new(move |window, cx| {
        let body = curated_body(Some(Rc::clone(&body_facet)));
        open_detail(item.clone(), body, window, cx);
    });
    let button = {
        let open = Rc::clone(&open);
        download_button(
            KIND,
            &id,
            IconName::Download,
            label,
            downloaded,
            false,
            move |window, cx| {
                // Kit buttons let clicks bubble, and the card behind opens the dialog too.
                cx.stop_propagation();
                open(window, cx);
            },
            cx,
        )
    };
    // v5's ghost ExternalLink icon, only for a HUD with a repository.
    let repo = hud.repo.clone().map(|repo| {
        Button::new(ids::store_card_repo(KIND, &id))
            .ghost()
            .icon(IconName::ExternalLink)
            .named(tr!("hud_store.card.visit"))
            .on_click(move |_, _, cx| {
                // The card itself opens the detail, so the click stops here.
                cx.stop_propagation();
                cx.open_url(&repo);
            })
    });
    // The star and the repo link sit on the screenshot's top corners, on backdrops so they read
    // over any image and leave the header to the name.
    let backdrop = || {
        div()
            .absolute()
            .top_2()
            .rounded_md()
            .bg(theme.background.opacity(0.8))
    };
    let shot = shot
        .child(backdrop().right_2().child(star))
        .children(repo.map(|repo| backdrop().left_2().child(repo)));
    card_frame(cx)
        .id(ids::store_card(KIND, &id))
        .accessibility_id(ids::store_card(KIND, &id).to_string())
        .aria_label(hud.name.clone())
        .test_support()
        .cursor_pointer()
        // v5's hover:bg-accent/50, made opaque because a hover fill replaces the card's own.
        .hover(move |card| card.bg(hover))
        .on_click(move |_, window, cx| open(window, cx))
        .size_full()
        .flex()
        .flex_col()
        // v5's Card is py-6, so the image sits 24 px below the card's top edge.
        .pt_6()
        .overflow_hidden()
        .child(shot)
        .child(
            v_flex()
                .flex_1()
                .min_h_0()
                // v5's px-6 body under the Card's gap-6 and over its py-6, its sections gap-6 apart.
                .p_6()
                .gap_6()
                // v5's header: the 24 px name and 20 px author column with pb-2 and the grid's
                // 6 px row gap below, at the card's full width.
                .child(
                    h_flex()
                        .items_start()
                        .justify_between()
                        .gap_2()
                        .pb(px(14.))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .child(labelled(
                                            div()
                                                .truncate()
                                                .line_height(px(24.))
                                                .font_weight(FontWeight::SEMIBOLD),
                                            ids::store_card_name(KIND, &id),
                                            hud.name.clone(),
                                        ))
                                        .children(downloaded.then(|| {
                                            Icon::new(IconName::CircleCheck)
                                                .small()
                                                .text_color(theme.success)
                                        })),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_sm()
                                        .line_height(px(20.))
                                        .text_color(theme.muted_foreground)
                                        .child(tr!("addon_store.card.by", author = hud.author)),
                                ),
                        ),
                )
                // v5's CardContent: the wrapped flags (left out when there are none) over pb-2.
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .pb_2()
                        .when(!flags.is_empty(), |content| {
                            content.child(
                                badge_rows(ids::store_card_tags(KIND, &id), FLAG_ROWS, px(4.))
                                    .children(flags),
                            )
                        }),
                )
                // v5's footer: the button alone at the card's bottom, full width.
                .child(div().mt_auto().w_full().child(button)),
        )
        .into_any_element()
}

impl Render for CuratedTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_language(window, cx);
        // v5's `flex flex-col gap-6`: the first card row sits 24 px under the toolbar.
        let viewport_width = window.viewport_size().width;
        // The grid never gets shorter than one card row; open filters scroll the page instead,
        // and the grid's floor then fills the page so its last row can scroll into view.
        v_flex()
            .flex_1()
            .gap_6()
            .child(labelled(
                div().text_sm().text_color(cx.theme().muted_foreground),
                ids::HUD_STORE_CURATED_SOURCE,
                tr!("hud_store.curated.source"),
            ))
            .child(self.toolbar(cx))
            .children(self.error_line(cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h(self.grid_floor())
                    .children(self.grid_watch())
                    .children(self.body(viewport_width, cx)),
            )
            .when(!self.missing.is_empty(), |this| {
                this.child(missing_section(KIND, &self.missing, cx))
            })
    }
}
