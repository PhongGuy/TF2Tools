//! v5's HUDs page: the installed HUD, conflicts and the HUD library.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui_kit::assets::IconName;
use gpui_kit::base::ObservedElement;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, AsyncApp, ClickEvent, Context, Div,
    DragMoveEvent, ElementId, Entity, EventEmitter, ExternalPaths, FontWeight, Global, Hsla,
    ImageSource, Img, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, Pixels,
    Render, Role, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _, Subscription, Task, TestSupportExt as _, WeakEntity, Window,
    div, img, px, relative, rgb, transparent_black,
};

use tf2tools_core::{
    CopyUpdate, DownloadUpdate, DraftItem, GbId, HudEntry, HudId, HudInstall, HudStatus,
    LibraryEntry, LibraryError, LogLevel, NewLogEntry, Platform, ProfileDraft, ProfileError,
    ProfileId, Provenance, SlotMode, StoreFile, StoreItem, StoreItemId, StoreKind, Tf2Install,
};

use super::common::{
    ORANGE_500, SM_ICON_PX, badge_of, card_frame, library_empty_state, needs_tf2, no_tf2_notice,
    styled_tag_button,
};
use crate::activity;
use crate::font_check::FontCheckSession;
use crate::i18n::tr;
use crate::ids;
use crate::library_events::{LibraryChanged, LibraryEvents};
use crate::links::{gamebanana_page, web_page};
use crate::local_messages::{
    copy_in_store_text, copy_made_text, copy_updated_notice, describe_copy_hud, describe_import,
    describe_library, describe_profile, describe_tf2_install, describe_update_copy,
    editing_copy_text,
};
use crate::pages::graphics::jobs::refuse_while_running;
use crate::pages::hud_maker::live::{Live, live_job};
use crate::pages::hud_store::HudStoreSource;
use crate::pages::hud_store::bodies::{curated_body, gamebanana_body};
use crate::pages::profiles::model::not_applied;
use crate::pages::profiles::probe::Tf2Probe;
use crate::pages::profiles::{NewProfileSeed, NewProfileWith};
use crate::picker::PickKind;
use crate::remote_images::{ImageKey, RemoteImage, RemoteImages, local_image_url};
use crate::services::{OpError, Services, Tf2State, require_tf2, run_blocking, tf2_state};
use crate::shell::CONTENT_PADDING;
use crate::shell::confirm::{Confirm, confirm};
use crate::shell::external_huds::{ExternalAnswer, ExternalPlan, HudAction, check_external};
use crate::shell::font_check::ask_about_fonts;
use crate::shell::route::{NavigateTo, Page};
use crate::shell::toast::{ToastKind, error_label, toast, toast_error};
use crate::store_detail::{DetailItem, OnTag, open_detail};
use crate::store_messages::{describe_download, describe_files, download_stopped};
use crate::timing;
use crate::tokio_bridge;
use crate::widgets::Named as _;
use crate::widgets::card_grid::{CardGrid, fill_unless_grid};
use crate::widgets::carousel::{open_lightbox, overlay_arrow};
use crate::widgets::file_drop::FileDrop;
use crate::widgets::profile_menu::{OnNew, Section, added_title, profile_menu};
use crate::widgets::scroll::scroll_area;
use crate::widgets::search::search_input;
use crate::widgets::{clamp_lines, label_or_named, labelled};

/// The card's text and buttons below a store HUD's 16:9 screenshot, and a local card's height.
const CARD_TEXT_HEIGHT: Pixels = px(136.);
// The Install label's room beside Copy and Delete on a two-column card at 800 px.
const INSTALL_LABEL_BUDGET: Pixels = px(60.);
// Below this card width the name cannot share a row with the link, profile menu and badge.
const ROOMY_CARD: Pixels = px(240.);
// The marks' own row on a narrow card, and the gap under it.
const NARROW_MARKS_ROW: Pixels = px(32.);
const NARROW_MARKS_GAP: Pixels = px(4.);
// Room for up to three lines of the note that a copy's newer version is in the HUD Store.
const STORE_NOTE_HEIGHT: Pixels = px(48.);
/// Edit's tooltip while another HUD action runs.
fn edit_wait() -> SharedString {
    tr!("huds.edit_wait")
}
/// The title of a failed install's toast.
pub(crate) fn install_failed() -> SharedString {
    tr!("messages.action.install_hud")
}
fn uninstall_failed() -> SharedString {
    tr!("messages.action.uninstall_hud")
}
/// Added to the update toast when the installed copy could not follow the update.
fn update_failed() -> SharedString {
    tr!("messages.action.update_hud")
}
/// Why a HUD could not be downloaded again: the store no longer lists it.
fn download_gone() -> SharedString {
    tr!("messages.huds.download_gone")
}
fn not_reinstalled() -> SharedString {
    tr!("huds.not_reinstalled")
}

/// A copy's name in the player's language: "<base> (copy)" for n = 1, "<base> (copy N)" after.
pub fn copy_name(base: &str, n: u32) -> String {
    match n {
        1 => tr!("huds.copy_name.first", name = base),
        n => tr!("huds.copy_name.nth", name = base, n = n),
    }
    .to_string()
}

/// The action in flight; its button spins and every other mutating button is disabled.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Busy {
    /// The file picker is open; nothing is importing until a file is chosen.
    Pick,
    Import,
    /// Keyed by the HUD's folder name.
    Install(String),
    Uninstall,
    /// Uninstalling one HUD of a conflict, keyed by its folder under `tf/custom`.
    UninstallOne(String),
    /// Keyed by the HUD's folder name.
    Delete(String),
    /// Keyed by the copied HUD's folder name.
    Copy(String),
    /// Keyed by the updated HUD's folder name.
    Update(String),
    /// Keyed by the folder name of the HUD being put in a profile.
    AddToProfile(String),
    /// Copying the outside HUD in TF2 into the library.
    Keep,
}

/// Whether this session's GameBanana HUD check has started.
#[derive(Default)]
struct GbHudCheckSession {
    claimed: bool,
}

impl Global for GbHudCheckSession {}

/// Asks the shell to open made HUD `0` in the HUD Maker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditInHudMaker(pub HudId);

/// Asks the shell to show the HUD Store on source `0`, the one a library HUD came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenHudStoreSource(pub HudStoreSource);

/// The HUDs page. Built fresh on each visit; it reloads whenever the TF2 state changes.
pub struct HudsPage {
    win: AnyWindowHandle,
    huds: Rc<[HudEntry]>,
    /// Folders of the HUDs made in the HUD Maker, which offer Edit.
    made: Rc<HashSet<String>>,
    /// Copies' folders and the name of the HUD each was copied from.
    copies: Rc<HashMap<String, String>>,
    /// Each copied HUD's library id and its most recently changed copy, which Edit reopens.
    copy_of: Rc<HashMap<String, HudId>>,
    /// Copies' folders and the GameBanana item each one's base came from.
    copy_items: Rc<HashMap<String, GbId>>,
    /// Copies' folders and whether a newer version of their HUD is out, checked after a load.
    updates: Rc<HashMap<String, CopyUpdate>>,
    /// Folders of unedited store HUDs whose store version is newer, checked after a load.
    behind_store: Rc<HashSet<String>>,
    /// Each HUD's name lowercased, index for index with `huds`, so a search keystroke allocates none.
    lowered: Vec<String>,
    /// The tf/custom scan and the folder it scanned, absent while no TF2 install is known.
    status: Option<(PathBuf, HudStatus)>,
    loaded: bool,
    busy: Option<Busy>,
    /// Bumped by each reload, so a slower, older load never overwrites a newer one.
    load_generation: u64,
    /// Library loads started and not yet landed, current or stale.
    loads_in_flight: usize,
    /// The last load failure's toast label, so a repeat stays quiet until a load succeeds.
    last_failure: Option<SharedString>,
    /// HUD card picture URLs by folder, store screenshots or local pictures, resolved off-thread.
    image_urls: Rc<HashMap<String, String>>,
    /// Store HUDs' own web pages by folder, resolved with the screenshot URLs.
    page_urls: Rc<HashMap<String, String>>,
    /// Store galleries of more than one screenshot by folder, which the card's arrows step through.
    galleries: Rc<HashMap<String, Vec<String>>>,
    /// The gallery screenshot each stepped card shows, by folder; a card not in it shows its first.
    shot_index: Rc<HashMap<String, usize>>,
    /// Store HUDs' HUD Store details by folder, for those the store has a row for.
    store_details: Rc<HashMap<String, DetailItem>>,
    /// The grid's last drawn range, as indices into the filtered HUDs.
    visible: Range<usize>,
    /// A screenshot's gallery read is running; further screenshot clicks are ignored.
    gallery_pending: bool,
    search: Entity<InputState>,
    grid: CardGrid,
    /// The page's scroll, which the grid virtualizes against, so header and cards move as one.
    scroll: ScrollHandle,
    /// Whether files from the desktop are dragged over the page, to show the drop target.
    file_drop: FileDrop,
    /// This page's own `RemoteImages` viewer, so a page released late cannot clear a newer one's wants.
    image_viewer: String,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<EditInHudMaker> for HudsPage {}
impl EventEmitter<NavigateTo> for HudsPage {}
impl EventEmitter<NewProfileWith> for HudsPage {}
impl EventEmitter<OpenHudStoreSource> for HudsPage {}

impl HudsPage {
    /// Needs the `Services` and `Tf2Global` globals. Starts the first load off the UI thread.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut page = Self::build(Vec::new(), false, window, cx);
        page.reload(cx);
        page
    }

    /// Like `new`, but starts loaded with `huds` and reports the first load to the timing hook; it
    /// reloads at once only when a TF2 install is already known, for the tf/custom scan.
    pub fn with_library(huds: Vec<HudEntry>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut page = Self::build(huds, true, window, cx);
        timing::huds_loaded(window, cx);
        if tf2_state(cx).read(cx).install().is_some() {
            page.reload(cx);
        } else {
            page.resolve_image_urls(cx);
        }
        page
    }

    // The page with its subscriptions wired; the caller decides whether a load still has to run.
    fn build(
        huds: Vec<HudEntry>,
        loaded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let tf2 = cx.observe(&tf2_state(cx), |page, _, cx| page.reload(cx));
        let events = LibraryEvents::global(cx);
        let library = cx.subscribe(&events, |page, _, _: &LibraryChanged, cx| page.reload(cx));
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("huds.search"))
                .clean_on_escape()
        });
        // The grid filters from the input's value at render, so each edit just redraws.
        // A new filter can keep the count and range while changing the cards, so re-arm the
        // grid's visible hook to ask for the new cards' screenshots.
        let search_changed = cx.subscribe(&search, |page, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                page.grid.rearm();
                cx.notify();
            }
        });
        let mut subscriptions = vec![tf2, library, search_changed];
        // Screenshots redraw the page as they land, and the page's wants go with it.
        let image_viewer = format!("huds:{}", cx.entity_id());
        if let Some(images) = RemoteImages::global(cx) {
            subscriptions.push(cx.observe(&images, |_, _, cx| cx.notify()));
            let released = image_viewer.clone();
            subscriptions.push(cx.on_release(move |_, cx| {
                images.update(cx, |images, cx| images.want(&released, Vec::new(), cx));
            }));
        }
        // The grid scrolls with the page, so the installed card scrolls away above the cards.
        let scroll = ScrollHandle::new();
        let mut grid = CardGrid::new(ids::HUDS_GRID).in_page(scroll.clone());
        let this = cx.entity().downgrade();
        grid.on_visible(move |range, cx| {
            let _ = this.update(cx, |page, cx| {
                page.visible = range;
                page.want_images(cx);
            });
        });
        Self {
            win: window.window_handle(),
            lowered: huds.iter().map(|h| h.name().to_lowercase()).collect(),
            huds: huds.into(),
            made: Rc::default(),
            copies: Rc::default(),
            copy_of: Rc::default(),
            copy_items: Rc::default(),
            updates: Rc::default(),
            behind_store: Rc::default(),
            status: None,
            loaded,
            busy: None,
            load_generation: 0,
            loads_in_flight: 0,
            last_failure: None,
            image_urls: Rc::default(),
            page_urls: Rc::default(),
            galleries: Rc::default(),
            shot_index: Rc::default(),
            store_details: Rc::default(),
            visible: 0..0,
            gallery_pending: false,
            search,
            grid,
            scroll,
            file_drop: FileDrop::default(),
            image_viewer,
            _subscriptions: subscriptions,
        }
    }

    /// True once a load has finished, whether it succeeded or toasted.
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// True when no library load is in flight.
    pub fn is_idle(&self) -> bool {
        self.loads_in_flight == 0
    }

    /// HUDs in the library as last loaded.
    pub fn hud_count(&self) -> usize {
        self.huds.len()
    }

    /// The handle that moves the HUD cards: the page's own, since the grid scrolls with it.
    pub fn grid_scroll(&self) -> ScrollHandle {
        self.grid.scroll()
    }

    /// The library search box.
    pub fn search_input(&self) -> &Entity<InputState> {
        &self.search
    }

    /// Puts `text` in the search box, as the shell does for a rebuilt page; empty leaves it blank.
    pub fn set_search(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !text.is_empty() {
            self.search
                .update(cx, |st, cx| st.set_value(text.to_owned(), window, cx));
        }
    }

    // Reads the library and the tf/custom scan in the background. Any error toast goes through
    // the stored window handle, so a page dropped mid-load is harmless.
    fn reload(&mut self, cx: &mut Context<Self>) {
        self.load_generation += 1;
        let generation = self.load_generation;
        self.loads_in_flight += 1;
        let tf2 = tf2_state(cx).read(cx).install().cloned();
        let tf2_for_fonts = tf2.clone();
        let loading = run_blocking(cx, move |s| {
            let failed =
                |e: LibraryError| describe_library(&e).into_op(tr!("messages.action.load_huds"));
            let huds = s.library.list_huds().map_err(failed)?;
            let status = tf2
                .map(|t| s.library.hud_status(&t).map(|st| (t.custom_dir(), st)))
                .transpose()
                .map_err(failed)?;
            let urls = store_links(s, &huds);
            // A HUD whose check fails offers no Edit; opening it would fail the same way.
            let made: HashSet<String> = huds
                .iter()
                .filter(|h| s.library.is_made_hud(h.id()).unwrap_or(false))
                .map(|h| h.folder_name().to_owned())
                .collect();
            // GameBanana items to check: library downloads and the items copies were made from.
            let mut gb_ids: Vec<GbId> = (huds.iter())
                .filter_map(|h| match h.provenance() {
                    Provenance::GameBanana { gb_id, .. } => Some(*gb_id),
                    Provenance::Local | Provenance::Curated { .. } | _ => None,
                })
                .collect();
            // A copy record that cannot be read leaves a plain made HUD card, never a failure.
            let mut copy_items: HashMap<String, GbId> = HashMap::new();
            // A HUD copied more than once maps to the copy changed last, the one most likely in use.
            let mut latest: HashMap<String, &HudEntry> = HashMap::new();
            let copies: HashMap<String, String> = (huds.iter())
                .filter(|h| made.contains(h.folder_name()))
                .filter_map(|h| {
                    let base = s.library.copy_base(h.id()).ok().flatten()?;
                    let gb = (base.store_id().strip_prefix("gb:"))
                        .and_then(|n| n.parse().ok())
                        .map(GbId::new);
                    if let Some(gb) = gb {
                        gb_ids.push(gb);
                        copy_items.insert(h.folder_name().to_owned(), gb);
                    }
                    let slot = latest.entry(base.hud_id().to_owned()).or_insert(h);
                    if h.updated_at() > slot.updated_at() {
                        *slot = h;
                    }
                    Some((h.folder_name().to_owned(), base.name().to_owned()))
                })
                .collect();
            let copy_of: HashMap<String, HudId> = (latest.into_iter())
                .map(|(base, copy)| (base, copy.id().clone()))
                .collect();
            gb_ids.sort_unstable();
            gb_ids.dedup();
            Ok((
                huds, status, urls, made, copies, copy_of, copy_items, gb_ids,
            ))
        });
        let win = self.win;
        cx.spawn(async move |page, cx| {
            let loaded = loading.await;
            // False for a stale load or a repeated failure, which both stay silent.
            let report = page
                .update(cx, |page, cx| {
                    page.loads_in_flight -= 1;
                    if page.load_generation != generation {
                        return false;
                    }
                    // A current failure toasts only when it differs from the last one shown.
                    let fresh = match &loaded {
                        Ok((huds, status, urls, made, copies, copy_of, copy_items, gb_ids)) => {
                            page.lowered = huds.iter().map(|h| h.name().to_lowercase()).collect();
                            page.huds = huds.as_slice().into();
                            page.made = Rc::new(made.clone());
                            page.copies = Rc::new(copies.clone());
                            page.copy_of = Rc::new(copy_of.clone());
                            page.copy_items = Rc::new(copy_items.clone());
                            page.check_updates(generation, cx);
                            page.check_gamebanana(gb_ids.clone(), cx);
                            page.status = status.clone();
                            page.set_store_links(urls.clone(), cx);
                            page.last_failure = None;
                            // The first sight of the one active HUD checks its fonts, once per
                            // folder per session; an install or profile apply has claimed its own.
                            let active = match status {
                                Some((_, HudStatus::Managed { folder_name, .. }))
                                | Some((_, HudStatus::Unmanaged { folder_name })) => {
                                    Some(folder_name.clone())
                                }
                                _ => None,
                            };
                            if let (Some(folder), Some(tf2)) = (active, tf2_for_fonts.clone())
                                && FontCheckSession::claim(cx, &folder)
                            {
                                ask_about_fonts(win, tf2, folder, cx);
                            }
                            false
                        }
                        Err(err) => {
                            let label = Some(error_label(err));
                            let fresh = page.last_failure != label;
                            page.last_failure = label;
                            fresh
                        }
                    };
                    page.loaded = true;
                    cx.notify();
                    loaded.is_ok() || fresh
                })
                .unwrap_or(false);
            let ok = loaded.is_ok();
            if report && ok {
                let _ =
                    cx.update(|cx| win.update(cx, |_, window, cx| timing::huds_loaded(window, cx)));
            }
            if let (true, Err(err)) = (report, loaded) {
                let _ =
                    cx.update(|cx| win.update(cx, |_, window, cx| toast_error(window, cx, &err)));
            }
        })
        .detach();
    }

    // Asks core whether each copy's HUD, and each unedited store download, has a newer
    // version, off the UI thread and after the list landed, since hashing a HUD can be slow.
    // A HUD whose check fails shows nothing.
    fn check_updates(&mut self, generation: u64, cx: &mut Context<Self>) {
        let (copies, downloads): (Vec<_>, Vec<_>) = (self.huds.iter())
            .filter(|h| {
                self.copies.contains_key(h.folder_name())
                    || matches!(
                        h.provenance(),
                        Provenance::Curated { .. } | Provenance::GameBanana { .. }
                    ) && !self.made.contains(h.folder_name())
            })
            .map(|h| (h.folder_name().to_owned(), h.id().clone()))
            .partition(|(folder, _)| self.copies.contains_key(folder));
        if copies.is_empty() && downloads.is_empty() {
            self.updates = Rc::default();
            self.behind_store = Rc::default();
            return;
        }
        let checking = run_blocking(cx, move |s| {
            let updates = (copies.into_iter())
                .filter_map(|(folder, id)| Some((folder, s.library.copy_update(&id).ok()?)))
                .collect::<HashMap<_, _>>();
            let behind = (downloads.into_iter())
                .filter(|(_, id)| {
                    matches!(s.library.download_update(id), Ok(DownloadUpdate::Newer))
                })
                .map(|(folder, _)| folder)
                .collect::<HashSet<_>>();
            Ok((updates, behind))
        });
        cx.spawn(async move |page, cx| {
            let Ok((updates, behind)) = checking.await else {
                return;
            };
            let _ = page.update(cx, |page, cx| {
                if page.load_generation == generation {
                    page.updates = Rc::new(updates);
                    page.behind_store = Rc::new(behind);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // Asks GameBanana about `ids` once a session, after making sure each has a check row. The
    // session is claimed only when a row is due, so a visit with nothing to ask keeps it. The
    // app starts the runtime on its first frame; a load before that leaves the check to the next.
    fn check_gamebanana(&mut self, ids: Vec<GbId>, cx: &mut Context<Self>) {
        let claimed = cx
            .try_global::<GbHudCheckSession>()
            .is_some_and(|s| s.claimed);
        if ids.is_empty() || claimed || !tokio_bridge::is_running(cx) {
            return;
        }
        let due = run_blocking(cx, move |s| {
            let now = chrono::Utc::now().timestamp();
            let failed =
                |e: LibraryError| describe_library(&e).into_op(tr!("messages.action.list_huds"));
            s.library.ensure_gb_hud_checks(&ids).map_err(failed)?;
            s.library.gb_huds_due_for_check(now).map_err(failed)
        });
        cx.spawn(async move |page, cx| {
            match due.await {
                Ok(due) if !due.is_empty() => {}
                Ok(_) => return,
                Err(err) => {
                    tracing::warn!("listing GameBanana HUDs due for a check failed: {err}");
                    return;
                }
            }
            let job = cx.update(|cx| {
                let session = cx.default_global::<GbHudCheckSession>();
                if std::mem::replace(&mut session.claimed, true) {
                    return None;
                }
                let store = cx.global::<Services>().store.clone();
                let now = chrono::Utc::now().timestamp();
                Some(tokio_bridge::spawn(cx, async move {
                    store.check_gb_hud_updates(now).await
                }))
            });
            let Some(job) = job else { return };
            match job.await {
                Ok(Ok(_)) => {}
                Ok(Err(err)) => tracing::warn!("GameBanana HUD update check failed: {err}"),
                Err(join) => tracing::warn!("GameBanana HUD update check stopped: {join}"),
            }
            let _ = page.update(cx, |page, cx| page.reload(cx));
        })
        .detach();
    }

    // The preloaded library skips the load, so its screenshot and page URLs resolve on their own.
    fn resolve_image_urls(&mut self, cx: &mut Context<Self>) {
        let huds = self.huds.to_vec();
        let generation = self.load_generation;
        let resolving = run_blocking(cx, move |s| Ok(store_links(s, &huds)));
        cx.spawn(async move |page, cx| {
            let Ok(urls) = resolving.await else { return };
            let _ = page.update(cx, |page, cx| {
                if page.load_generation == generation {
                    page.set_store_links(urls, cx);
                }
            });
        })
        .detach();
    }

    fn set_store_links(&mut self, links: StoreLinks, cx: &mut Context<Self>) {
        self.image_urls = Rc::new(links.images);
        self.page_urls = Rc::new(links.pages);
        // A gallery that shrank or went keeps no stale step; `CardPictures` wraps the rest.
        let galleries = links.galleries;
        Rc::make_mut(&mut self.shot_index).retain(|folder, _| galleries.contains_key(folder));
        self.galleries = Rc::new(galleries);
        self.store_details = Rc::new(links.details);
        self.grid.rearm();
        self.want_images(cx);
    }

    // The HUDs the grid shows, as indices into `huds`: those whose name holds the search text.
    fn shown(&self, cx: &App) -> Vec<usize> {
        let query = self.search.read(cx).value().to_lowercase();
        (0..self.huds.len())
            .filter(|&ix| self.lowered[ix].contains(&query))
            .collect()
    }

    // Asks for the pictures of the cards in the grid's last drawn range. A card the player has
    // stepped also wants its next screenshot, so the next step rarely waits.
    fn want_images(&mut self, cx: &mut Context<Self>) {
        let Some(images) = RemoteImages::global(cx) else {
            return;
        };
        let shown = self.shown(cx);
        let end = self.visible.end.min(shown.len());
        let (pics, mut keys) = (self.card_pictures(), Vec::new());
        for &ix in &shown[self.visible.start.min(end)..end] {
            let folder = self.huds[ix].folder_name();
            keys.extend(pics.url(folder).map(ImageKey::card));
            if let (Some(&at), Some(gallery)) =
                (self.shot_index.get(folder), self.galleries.get(folder))
            {
                keys.push(ImageKey::card(&gallery[(at + 1) % gallery.len()]));
            }
        }
        images.update(cx, |images, cx| images.want(&self.image_viewer, keys, cx));
    }

    fn card_pictures(&self) -> CardPictures {
        CardPictures {
            urls: Rc::clone(&self.image_urls),
            galleries: Rc::clone(&self.galleries),
            shot_index: Rc::clone(&self.shot_index),
        }
    }

    // Moves a card's picture `delta` screenshots through its gallery, looping at both ends.
    fn step_shot(&mut self, folder: &str, delta: isize, cx: &mut Context<Self>) {
        let Some(len) = self.galleries.get(folder).map(Vec::len) else {
            return;
        };
        let at = self.shot_index.get(folder).copied().unwrap_or(0) % len;
        let next = (at as isize + delta).rem_euclid(len as isize) as usize;
        Rc::make_mut(&mut self.shot_index).insert(folder.to_owned(), next);
        self.want_images(cx);
        cx.notify();
    }

    // Marks `busy`, runs `op` in `run_blocking`, toasts its `Done` on success or `toast_error` on
    // failure through the window handle, then clears `busy` and reloads if the page still
    // exists. `after` runs in the same window update, right after a success toast.
    fn run(
        &mut self,
        busy: Busy,
        op: impl FnOnce(&Services) -> Result<Done, OpError> + Send + 'static,
        cx: &mut Context<Self>,
        after: Option<AfterRun>,
    ) {
        self.busy = Some(busy);
        cx.notify();
        let running = run_blocking(cx, op);
        let win = self.win;
        cx.spawn(async move |page, cx| finish_run(running, win, page, after, cx).await)
            .detach();
    }

    // `run` for an action that can remove HUDs the library cannot put back: it asks about them
    // first, and a cancel only clears `busy`. Nothing here needs the page, so an action survives
    // leaving it.
    fn run_guarded(
        &mut self,
        busy: Busy,
        (action, only, title, tf2): (HudAction, Option<String>, SharedString, Tf2Install),
        op: impl FnOnce(&Services, ExternalPlan) -> Result<Done, OpError> + Send + 'static,
        cx: &mut Context<Self>,
        after: Option<AfterRun>,
    ) {
        self.busy = Some(busy);
        cx.notify();
        let win = self.win;
        cx.spawn(async move |page, cx| {
            let Some(plan) = check_external(action, only, tf2, win, title, cx).await else {
                let _ = page.update(cx, |page, cx| {
                    page.busy = None;
                    cx.notify();
                });
                return;
            };
            let running = cx.update(|cx| run_blocking(cx, move |s| op(s, plan)));
            finish_run(running, win, page, after, cx).await;
        })
        .detach();
    }

    // Asks for a HUD archive and imports it; a cancelled pick clears `busy` and says nothing.
    // A pick that lands after the page was dropped is discarded without a toast.
    fn add(&mut self, cx: &mut Context<Self>) {
        let picking = cx
            .global::<Services>()
            .picker
            .pick(PickKind::HudArchive, cx);
        self.busy = Some(Busy::Pick);
        cx.notify();
        cx.spawn(async move |page, cx| {
            let picked = picking.await;
            let _ = page.update(cx, |page, cx| match picked {
                Some(path) => page.import_paths(vec![path], cx),
                None => {
                    page.busy = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // Imports `paths` in order under one `Busy::Import`, each with the toast Add HUD gives, so a
    // bad file among good ones fails alone. Each import runs off the UI thread in turn.
    fn import_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.busy = Some(Busy::Import);
        cx.notify();
        let win = self.win;
        cx.spawn(async move |page, cx| {
            let mut all_ok = true;
            for path in paths {
                let running = cx.update(|cx| run_blocking(cx, move |s| hud_import_job(s, &path)));
                all_ok &= announce(running, win, None, cx).await;
            }
            let _ = page.update(cx, |page, cx| {
                page.busy = None;
                cx.notify();
                if !all_ok {
                    page.reload(cx)
                }
            });
        })
        .detach();
    }

    // Files dropped from the desktop import as Add HUD would; while any action runs they are
    // turned away, as Add HUD is disabled then.
    fn drop_files(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        self.file_drop.clear();
        cx.notify();
        if self.busy.is_some() {
            let wait = tr!("messages.local.busy_import");
            return toast(window, cx, ToastKind::Info, wait, "");
        }
        self.import_paths(paths.paths().to_vec(), cx);
    }

    // Tracks whether a desktop file drag is over the page; it lapses once the drag ends.
    fn file_drag(&mut self, ev: &DragMoveEvent<ExternalPaths>, cx: &mut Context<Self>) {
        if self.file_drop.track(ev) {
            cx.notify();
        }
    }

    // Installs through `install_hud`, which needs no page, so the install survives leaving it.
    fn install(&mut self, hud: &HudEntry, _: &mut Window, cx: &mut Context<Self>) {
        self.busy = Some(Busy::Install(hud.folder_name().to_owned()));
        cx.notify();
        let installing = install_hud(hud.id().clone(), hud.name().to_owned(), self.win, cx);
        cx.spawn(async move |page, cx| {
            let ok = installing.await;
            let _ = page.update(cx, |page, cx| {
                page.busy = None;
                cx.notify();
                if !ok {
                    page.reload(cx)
                }
            });
        })
        .detach();
    }

    // Clears every HUD from tf/custom, or just folder `only` in a conflict; the toast names the
    // HUD the page showed.
    fn uninstall(&mut self, only: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let tf2 = match require_tf2(cx) {
            Ok(tf2) => tf2,
            Err(err) => return toast_error(window, cx, &err),
        };
        let (name, in_library) = match &only {
            Some(folder) => (
                self.hud_name(folder).to_owned(),
                self.huds.iter().any(|hud| hud.folder_name() == folder),
            ),
            None => (self.installed())
                .map(|hud| (hud.name, hud.managed))
                .unwrap_or_default(),
        };
        let busy = only.clone().map_or(Busy::Uninstall, Busy::UninstallOne);
        let scope = only.clone();
        self.run_guarded(
            busy,
            (HudAction::Uninstall, scope, uninstall_failed(), tf2.clone()),
            move |s, plan| {
                let discard = plan.prepare(s, &tf2, uninstall_failed())?;
                let removed = match &only {
                    Some(folder) => s.library.uninstall_one_hud(&tf2, folder, discard),
                    None => s.library.uninstall_hud_discarding(&tf2, discard),
                };
                removed.map_err(|e| describe_tf2_install(&e).into_op(uninstall_failed()))?;
                plan.log_discarded(s);
                let message = tr!("huds.activity.uninstalled", name = name).to_string();
                activity::write(
                    s,
                    &NewLogEntry::new(LogLevel::Info, "hud", "uninstall", message),
                );
                // One line says what left TF2 and whether the library still has it; the body
                // only carries the note about other HUDs that went with it.
                let title = match name.as_str() {
                    "" => tr!("huds.toast.removed_yours"),
                    name if in_library => tr!("huds.toast.removed", name = name),
                    name => tr!("huds.toast.uninstalled", name = name),
                };
                let note = plan.note().unwrap_or_default();
                Ok((ToastKind::Success, title, note.into()))
            },
            cx,
            None,
        );
    }

    // Copies the outside HUD in `folder` into the library and leaves TF2 as it is.
    fn keep(&mut self, folder: String, window: &mut Window, cx: &mut Context<Self>) {
        let tf2 = match require_tf2(cx) {
            Ok(tf2) => tf2,
            Err(err) => return toast_error(window, cx, &err),
        };
        self.run(Busy::Keep, move |s| keep_job(s, &tf2, &folder), cx, None);
    }

    // Asks first; only a confirmed answer deletes, and a dialog closed unanswered counts as no.
    // An answer that lands after the page was dropped deletes nothing.
    fn delete(&mut self, hud: &HudEntry, window: &mut Window, cx: &mut Context<Self>) {
        let answer = confirm(Confirm::delete_hud(hud.name()), window, cx);
        let (id, name) = (hud.id().clone(), hud.name().to_owned());
        let busy = Busy::Delete(hud.folder_name().to_owned());
        cx.spawn(async move |page, cx| {
            if !answer.recv().await.unwrap_or(false) {
                return;
            }
            let _ = page.update(cx, |page, cx| {
                page.run(
                    busy,
                    move |s| {
                        s.library.delete_hud(&id).map_err(|e| {
                            describe_library(&e).into_op(tr!("messages.action.delete_hud"))
                        })?;
                        let message = tr!("huds.activity.deleted", name = name).to_string();
                        let entry = NewLogEntry::new(LogLevel::Info, "hud", "delete", message);
                        activity::write(s, &entry);
                        let deleted = tr!("huds.toast.deleted", name = name);
                        Ok((ToastKind::Success, deleted, SharedString::default()))
                    },
                    cx,
                    None,
                );
            });
        })
        .detach();
    }
}

impl HudsPage {
    // Puts `hud` in profile `id`, keeping its other slots. The profile is read again here, so
    // one deleted while the menu was open fails with an error toast instead of being recreated.
    fn add_to_profile(&mut self, hud: &HudEntry, id: ProfileId, cx: &mut Context<Self>) {
        let (hud_id, name) = (hud.id().clone(), hud.name().to_owned());
        let busy = Busy::AddToProfile(hud.folder_name().to_owned());
        let op = move |s: &Services| {
            let failed = |e: ProfileError| {
                describe_profile(&e).into_op(tr!("messages.action.add_to_profile"))
            };
            let before = s.library.profile(&id).map_err(failed)?;
            let draft = ProfileDraft::from_profile(&before)
                .with_hud(SlotMode::Set(DraftItem::Pick(hud_id)));
            let update = s.library.update_profile(&id, &draft).map_err(failed)?;
            let after = update.profile().hud().as_set().map(|h| h.folder_name());
            let replaced = (before.hud().as_set())
                .filter(|old| Some(old.folder_name()) != after)
                .map(|old| old.name());
            let title = added_title(&name, update.profile().name(), None, replaced);
            let note = if update.deactivated() {
                not_applied()
            } else {
                SharedString::default()
            };
            Ok((ToastKind::Success, title.into(), note))
        };
        self.run(busy, op, cx, None);
    }

    // The library card's "Edit a copy".
    fn copy(&mut self, hud: &HudEntry, _: &mut Window, cx: &mut Context<Self>) {
        self.copy_and_edit(hud, false, cx);
    }

    // The installed card's Edit: a made HUD or copy opens as it is; any other HUD reopens its
    // existing copy, or is copied first, so a store HUD's original keeps taking its updates.
    fn edit_installed(&mut self, hud: &HudEntry, made: bool, cx: &mut Context<Self>) {
        let existing = self.copy_of.get(hud.id().as_str()).cloned();
        match (made, existing) {
            (true, _) => cx.emit(EditInHudMaker(hud.id().clone())),
            (false, Some(copy)) => cx.emit(EditInHudMaker(copy)),
            (false, None) => self.copy_and_edit(hud, true, cx),
        }
    }

    // Makes an editable copy of `hud` off the UI thread, since a HUD can be hundreds of MB,
    // then opens the copy in the HUD Maker. The job fills `made` with the copy's id for the
    // after-run hook, which runs only on success. `installed` picks the installed card's toast.
    fn copy_and_edit(&mut self, hud: &HudEntry, installed: bool, cx: &mut Context<Self>) {
        let (id, author) = (hud.id().clone(), hud.author().to_owned());
        let base = hud.name().to_owned();
        let busy = Busy::Copy(hud.folder_name().to_owned());
        let made = Arc::new(Mutex::new(None::<HudId>));
        let (page, made_for_open) = (cx.entity().downgrade(), Arc::clone(&made));
        let open: AfterRun = Box::new(move |_, cx| {
            let copy = made_for_open.lock().ok().and_then(|mut m| m.take());
            if let Some(copy) = copy {
                let _ = page.update(cx, |_, cx| cx.emit(EditInHudMaker(copy)));
            }
        });
        self.run(
            busy,
            move |s| {
                let copy = s
                    .library
                    .copy_hud_named(&id, &copy_name)
                    .map_err(|e| describe_copy_hud(&e).into_op(tr!("messages.action.copy_hud")))?;
                let message = tr!("huds.activity.copied", name = copy.name()).to_string();
                activity::write(s, &NewLogEntry::new(LogLevel::Info, "hud", "copy", message));
                if let Ok(mut slot) = made.lock() {
                    *slot = Some(copy.id().clone());
                }
                let text = match installed {
                    true => editing_copy_text(&base, &author),
                    false => copy_made_text(copy.name(), &author),
                };
                Ok((ToastKind::Success, tr!("huds.toast.copy_made"), text.into()))
            },
            cx,
            Some(open),
        );
    }
}

impl HudsPage {
    // Updates copy `hud` to the newer version `from` in the library, then refreshes the
    // installed copy when it is the one in tf/custom. The toast names any changes left out.
    fn update_copy(
        &mut self,
        hud: &HudEntry,
        from: HudId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tf2 = match require_tf2(cx) {
            Ok(tf2) => tf2,
            Err(err) => return toast_error(window, cx, &err),
        };
        let id = hud.id().clone();
        let busy = Busy::Update(hud.folder_name().to_owned());
        let platform = Platform::current().unwrap_or(Platform::Linux);
        self.run(
            busy,
            move |s| {
                let updated = s
                    .library
                    .update_copy(&id, &from, &tf2.tf_dir(), platform)
                    .map_err(|e| {
                        describe_update_copy(&e).into_op(tr!("messages.action.update_hud"))
                    })?;
                let name = updated.entry().name();
                let message = tr!("huds.activity.updated_copy", name = name).to_string();
                activity::write(
                    s,
                    &NewLogEntry::new(LogLevel::Info, "hud", "update", message),
                );
                let left: Vec<(&str, Option<&str>)> = (updated.left_out().iter())
                    .map(|note| (note.part(), note.key()))
                    .collect();
                let notice = copy_updated_notice(name, &left, updated.both_changed().len());
                let (mut kind, mut text) = match notice.warning {
                    true => (ToastKind::Warning, notice.text),
                    false => (ToastKind::Success, notice.text),
                };
                if let Live::Failed(_) = live_job(s, &id, name, &tf2) {
                    kind = ToastKind::Warning;
                    text = format!("{text} {}", not_reinstalled());
                }
                Ok((kind, notice.title, text.into()))
            },
            cx,
            None,
        );
    }
}

impl HudsPage {
    // Updates unedited store HUD `hud` to its item's current file. TF2 must be closed, since
    // the installed copy is replaced. The file listing runs first; a failure leaves the HUD.
    // A GameBanana item with several files may hold variants, so the player picks one.
    fn update_download(&mut self, hud: &HudEntry, window: &mut Window, cx: &mut Context<Self>) {
        let (kind, item) = match hud.provenance().clone() {
            Provenance::Curated { hud_id } => {
                (StoreKind::CuratedHuds, StoreItemId::Curated(hud_id))
            }
            Provenance::GameBanana { gb_id, .. } => {
                (StoreKind::GameBananaHuds, StoreItemId::GameBanana(gb_id))
            }
            Provenance::Local | _ => return,
        };
        self.busy = Some(Busy::Update(hud.folder_name().to_owned()));
        cx.notify();
        // Read before the download, which may already remove the old row.
        let was_installed = matches!(
            &self.status,
            Some((_, HudStatus::Managed { id, .. })) if id == hud.id()
        );
        let probe = Tf2Probe::get(cx);
        let refusing = run_blocking(cx, move |_| refuse_while_running(&*probe));
        let store = cx.global::<Services>().store.clone();
        let (old, item_id) = (hud.clone(), item.clone());
        let win = window.window_handle();
        cx.spawn(async move |page, cx| {
            let listed = match refusing.await {
                Err(err) => Err(err),
                Ok(()) => {
                    let listing = cx.update(|cx| {
                        if !tokio_bridge::is_running(cx) {
                            tokio_bridge::init(cx);
                        }
                        tokio_bridge::spawn(cx, async move {
                            let files = (store.item_files(kind, &item).await)
                                .map_err(|e| describe_files(kind, &e).message)?;
                            match files.is_empty() {
                                true => Err(download_gone().to_string()),
                                false => Ok(files),
                            }
                        })
                    });
                    let file = listing.await.unwrap_or_else(|_| {
                        let failure = download_stopped("the HUD update task stopped unexpectedly");
                        failure.log("HUD update");
                        Err(failure.message)
                    });
                    file.map_err(|message| OpError::core(update_failed(), message))
                }
            };
            let _ = page.update(cx, |page, cx| match listed {
                Ok(files) if kind == StoreKind::GameBananaHuds && files.len() > 1 => {
                    page.busy = None;
                    cx.notify();
                    let weak = cx.entity().downgrade();
                    let detail = DetailItem {
                        kind,
                        id: item_id,
                        name: old.name().to_owned(),
                        in_library: true,
                    };
                    let pick = move |file: &StoreFile, _: &mut Window, cx: &mut App| {
                        let (old, file) = (old.clone(), file.clone());
                        let _ = weak.update(cx, |page, cx| {
                            page.replace_unless_running(old, kind, file, was_installed, cx)
                        });
                    };
                    let body = gamebanana_body(None).with_update(pick);
                    let _ = win.update(cx, |_, window, cx| {
                        open_detail(detail, body, window, cx);
                    });
                }
                // The listing above already turned an empty item into an error.
                Ok(files) => {
                    if let Some(file) = files.into_iter().next() {
                        page.replace_with(old, kind, file, was_installed, cx)
                    }
                }
                Err(err) => {
                    page.busy = None;
                    cx.notify();
                    let _ = win.update(cx, |_, window, cx| toast_error(window, cx, &err));
                }
            });
        })
        .detach();
    }

    // Opens the plain store detail of the GameBanana item copy `hud` was made from. With no
    // library HUD of that item, its download is no duplicate; once it lands the copy offers it.
    fn open_copy_store(&mut self, hud: &HudEntry, window: &mut Window, cx: &mut Context<Self>) {
        let folder = hud.folder_name();
        let (Some(gb_id), Some(base)) = (self.copy_items.get(folder), self.copies.get(folder))
        else {
            return;
        };
        let item = DetailItem {
            kind: StoreKind::GameBananaHuds,
            id: StoreItemId::GameBanana(*gb_id),
            name: base.clone(),
            in_library: false,
        };
        open_detail(item, gamebanana_body(None), window, cx);
    }

    // The store detail's file pick: TF2 may have started since Update was clicked, so probe
    // again before anything is downloaded.
    fn replace_unless_running(
        &mut self,
        old: HudEntry,
        kind: StoreKind,
        file: StoreFile,
        was_installed: bool,
        cx: &mut Context<Self>,
    ) {
        self.busy = Some(Busy::Update(old.folder_name().to_owned()));
        cx.notify();
        let probe = Tf2Probe::get(cx);
        let refusing = run_blocking(cx, move |_| refuse_while_running(&*probe));
        let win = self.win;
        cx.spawn(async move |page, cx| {
            let refused = refusing.await;
            let _ = page.update(cx, |page, cx| match refused {
                Ok(()) => page.replace_with(old, kind, file, was_installed, cx),
                Err(err) => {
                    page.busy = None;
                    cx.notify();
                    let _ = win.update(cx, |_, window, cx| toast_error(window, cx, &err));
                }
            });
        })
        .detach();
    }

    // Downloads `file` beside or over `old`, then swaps it in through `swap_download`. It needs
    // no window, so the store detail's file pick can call it too.
    fn replace_with(
        &mut self,
        old: HudEntry,
        kind: StoreKind,
        file: StoreFile,
        was_installed: bool,
        cx: &mut Context<Self>,
    ) {
        let busy = Busy::Update(old.folder_name().to_owned());
        self.busy = Some(busy.clone());
        cx.notify();
        if !tokio_bridge::is_running(cx) {
            tokio_bridge::init(cx);
        }
        let store = cx.global::<Services>().store.clone();
        let (old_id, name) = (old.id().clone(), old.name().to_owned());
        let replaces = old_id.clone();
        let fetching = tokio_bridge::spawn(cx, async move {
            (store
                .download_replacing(kind, &file, &replaces, &|_| {})
                .await)
                .map_err(|e| describe_download(kind, &e).message)
        });
        let tf2 = tf2_state(cx).read(cx).install().cloned();
        let win = self.win;
        cx.spawn(async move |page, cx| {
            let fetched = fetching.await.unwrap_or_else(|_| {
                let failure = download_stopped("the HUD update task stopped unexpectedly");
                failure.log("HUD update");
                Err(failure.message)
            });
            let new = fetched.map(|entries| {
                entries.into_iter().find_map(|entry| match entry {
                    LibraryEntry::Hud(hud) => Some(hud.id().clone()),
                    LibraryEntry::Sound(_)
                    | LibraryEntry::Crosshair(_)
                    | LibraryEntry::Addon(_)
                    | _ => None,
                })
            });
            let _ = page.update(cx, |page, cx| match new {
                Ok(Some(new)) => page.run(
                    busy,
                    move |s| swap_download(s, &old_id, &new, &name, tf2.as_ref(), was_installed),
                    cx,
                    None,
                ),
                failed => {
                    let message = failed.err().unwrap_or_else(|| download_gone().to_string());
                    let err = OpError::core(update_failed(), message);
                    page.busy = None;
                    cx.notify();
                    let _ = win.update(cx, |_, window, cx| toast_error(window, cx, &err));
                }
            });
        })
        .detach();
    }
}

// Imports the HUD archive at `path` into the library as a local HUD and logs it by name.
fn hud_import_job(s: &Services, path: &Path) -> Result<Done, OpError> {
    let hud = (s.library.import_hud(path, Provenance::Local))
        .map_err(|e| describe_import(&e).into_op(tr!("messages.action.import_hud")))?;
    let message = tr!("huds.activity.imported", name = hud.name()).to_string();
    // The source path is developer detail, so it goes to tracing only.
    tracing::info!(source = %path.display(), "imported a HUD");
    let entry = NewLogEntry::new(LogLevel::Info, "hud", "import", message);
    activity::write(s, &entry);
    let added = added_message(&hud);
    Ok((ToastKind::Success, tr!("huds.toast.imported"), added.into()))
}

// Keeps the outside HUD in `folder` as the keep question's Keep would, activity row included.
fn keep_job(s: &Services, tf2: &Tf2Install, folder: &str) -> Result<Done, OpError> {
    let failed = || tr!("huds.error.keep_failed");
    let mut huds =
        (s.library.external_huds(tf2)).map_err(|e| describe_library(&e).into_op(failed()))?;
    huds.retain(|hud| hud.folder_name() == folder);
    // A card drawn before the folder left TF2 has nothing to copy, so it must not report a keep.
    let Some(name) = huds.first().map(|hud| hud.name().to_owned()) else {
        return Err(OpError::core(failed(), tr!("messages.huds.keep_gone")));
    };
    let plan = ExternalPlan::from_answer(ExternalAnswer::Keep, huds).unwrap_or_default();
    plan.prepare(s, tf2, failed())?;
    Ok((
        ToastKind::Success,
        tr!("huds.toast.kept", name = name),
        "".into(),
    ))
}

// Puts downloaded HUD `new` in place of `old`: installed when `old` was, then `old` deleted.
// While `old` still exists a failed install keeps it; a download over `old`'s folder has
// already replaced its row, so a failed install there only warns.
fn swap_download(
    s: &Services,
    old: &HudId,
    new: &HudId,
    name: &str,
    tf2: Option<&Tf2Install>,
    was_installed: bool,
) -> Result<Done, OpError> {
    let listed =
        (s.library.list_huds()).map_err(|e| describe_library(&e).into_op(update_failed()))?;
    let old_exists = listed.iter().any(|h| h.id() == old);
    let updated = tr!("huds.toast.updated", name = name);
    let mut done: Done = (ToastKind::Success, tr!("huds.toast.updated_title"), updated);
    if let (true, Some(tf2)) = (was_installed, tf2) {
        match install_job(s, new, tf2, &ExternalPlan::default()) {
            Ok(_) => {}
            Err(err) if old_exists => return Err(err),
            Err(_) => {
                done.0 = ToastKind::Warning;
                done.2 = format!("{} {}", done.2, not_reinstalled()).into();
            }
        }
    }
    if old_exists && old != new {
        s.library
            .delete_hud(old)
            .map_err(|e| describe_library(&e).into_op(update_failed()))?;
    }
    let message = tr!("huds.activity.updated", name = name).to_string();
    activity::write(
        s,
        &NewLogEntry::new(LogLevel::Info, "hud", "update", message),
    );
    Ok(done)
}

/// A finished operation's toast: its kind, title and description.
type Done = (ToastKind, SharedString, SharedString);

/// Work `HudsPage::run` does in the window right after a success toast.
type AfterRun = Box<dyn FnOnce(&mut Window, &mut App)>;

/// What the installed card shows: the one HUD in tf/custom, read from the last scan.
struct Installed {
    name: String,
    /// Its folder under `tf/custom`.
    folder: String,
    managed: bool,
    /// The library's entry and whether it opens as it is; None for a hand-placed folder.
    entry: Option<(HudEntry, bool)>,
}

impl HudsPage {
    // Managed HUDs show their library name; a hand-placed folder shows its folder name.
    // Several HUDs at once is a conflict, which `conflict_card` lists instead.
    fn installed(&self) -> Option<Installed> {
        let (_, status) = self.status.as_ref()?;
        let (folder, managed_id) = match status {
            HudStatus::Managed { folder_name, id } => (folder_name, Some(id)),
            HudStatus::Unmanaged { folder_name } => (folder_name, None),
            HudStatus::NotInstalled | HudStatus::Multiple { .. } | _ => return None,
        };
        let entry = managed_id.and_then(|id| self.huds.iter().find(|h| h.id() == id));
        let name = entry.map_or(folder.as_str(), HudEntry::name);
        Some(Installed {
            name: name.to_owned(),
            folder: folder.clone(),
            managed: managed_id.is_some(),
            entry: entry.map(|h| (h.clone(), self.made.contains(h.folder_name()))),
        })
    }

    // The HUDs a conflict lists, as folder and name; `None` outside a conflict.
    fn conflicts(&self) -> Option<Vec<(String, String)>> {
        let Some((_, HudStatus::Multiple { folder_names })) = &self.status else {
            return None;
        };
        let named = |folder: &str| (folder.to_owned(), self.hud_name(folder).to_owned());
        Some(folder_names.iter().map(|f| named(f)).collect())
    }

    // The library's name for the HUD in `folder`, else the folder's own name.
    fn hud_name<'a>(&'a self, folder: &'a str) -> &'a str {
        (self.huds.iter())
            .find(|hud| hud.folder_name() == folder)
            .map_or(folder, HudEntry::name)
    }
}

// v5's EmptyState inside a Card: a monitor icon, the title and a muted description.
fn empty_card(cx: &App) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    card_frame(cx)
        .id(ids::HUDS_INSTALLED)
        .test_support()
        .py_6()
        .child(
            v_flex()
                .items_center()
                .px_6()
                .py_8()
                .child(
                    Icon::new(IconName::Monitor)
                        .with_size(Size::Size(px(48.)))
                        .text_color(muted)
                        .mb_4(),
                )
                .child(labelled(
                    div().text_lg().font_weight(FontWeight::SEMIBOLD),
                    ids::HUDS_INSTALLED_EMPTY,
                    tr!("huds.installed.empty"),
                ))
                .child(
                    div()
                        .mt_1()
                        .max_w(px(384.))
                        .text_sm()
                        .text_center()
                        .text_color(muted)
                        .child(tr!("huds.installed.empty_body")),
                ),
        )
        .into_any_element()
}

// v5's InstalledHud: the name and its badge beside Uninstall, then where it came from in
// plain words (v5 showed the folder path).
fn installed_card(
    hud: Installed,
    busy: Option<&Busy>,
    has_tf2: bool,
    cx: &mut Context<HudsPage>,
) -> AnyElement {
    let theme = cx.theme();
    // Managed is shadcn's borderless secondary badge; External is its outline badge.
    let (badge, border, text, place) = if hud.managed {
        let place = tr!("huds.installed.active");
        (
            Tag::secondary(),
            transparent_black(),
            tr!("huds.badge.managed"),
            place,
        )
    } else {
        let outline = Tag::secondary().outline().text_color(theme.foreground);
        let place = tr!("huds.installed.external");
        (outline, theme.border, tr!("huds.badge.external"), place)
    };
    // Edit is a library action, so it stays enabled without TF2; it waits out any other action.
    let edit = hud.entry.map(|(entry, made)| {
        let copying = busy == Some(&Busy::Copy(entry.folder_name().to_owned()));
        Button::new(ids::HUDS_INSTALLED_EDIT)
            .outline()
            .px(SM_ICON_PX)
            .icon(IconName::Pencil)
            .label(tr!("huds.button.edit"))
            .tooltip(match busy {
                Some(_) if !copying => edit_wait(),
                _ => tr!("huds.button.edit_in_maker"),
            })
            .loading(copying)
            .disabled(busy.is_some() && !copying)
            .on_click(cx.listener(move |page, _, _, cx| page.edit_installed(&entry, made, cx)))
    });
    // An outside HUD can be kept in the library where it stands; once kept it reads Managed.
    let keep = (!hud.managed).then(|| {
        let folder = hud.folder.clone();
        needs_tf2(
            Button::new(ids::HUDS_INSTALLED_KEEP)
                .outline()
                .px(SM_ICON_PX)
                .icon(IconName::Save)
                .label(tr!("huds.button.keep"))
                .tooltip(tr!("external_huds.dialog.keep"))
                .loading(busy == Some(&Busy::Keep))
                .disabled(busy.is_some())
                .on_click(
                    cx.listener(move |page, _, window, cx| page.keep(folder.clone(), window, cx)),
                ),
            has_tf2,
        )
    });
    card_frame(cx)
        .id(ids::HUDS_INSTALLED)
        .test_support()
        .py_6()
        .child(
            v_flex()
                .gap_6()
                .child(
                    h_flex()
                        .px_6()
                        .justify_between()
                        .child(
                            h_flex()
                                .gap_2()
                                .child(labelled(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .line_height(relative(1.)),
                                    ids::HUDS_INSTALLED_NAME,
                                    hud.name,
                                ))
                                .child(badge_of(ids::HUDS_INSTALLED_BADGE, badge, border, text)),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .children(edit)
                                .children(keep)
                                .child(needs_tf2(
                                    Button::new(ids::HUDS_UNINSTALL)
                                        .outline()
                                        .px(SM_ICON_PX)
                                        .icon(IconName::Unplug)
                                        .label(tr!("huds.button.uninstall"))
                                        .loading(busy == Some(&Busy::Uninstall))
                                        .disabled(busy.is_some_and(|b| *b != Busy::Uninstall))
                                        .on_click(cx.listener(|page, _, window, cx| {
                                            page.uninstall(None, window, cx)
                                        })),
                                    has_tf2,
                                )),
                        ),
                )
                .child(labelled(
                    div().px_6().text_sm().text_color(theme.muted_foreground),
                    ids::HUDS_INSTALLED_PATH,
                    place,
                )),
        )
        .into_any_element()
}

// The installed card during a conflict: every HUD found, each with its own Uninstall, so the
// player can get down to one. `huds` holds each one's folder and name.
fn conflict_card(
    huds: Vec<(String, String)>,
    busy: Option<&Busy>,
    has_tf2: bool,
    cx: &mut Context<HudsPage>,
) -> AnyElement {
    let mut rows = v_flex().px_6().gap_4();
    for (folder, name) in huds {
        let removing = Busy::UninstallOne(folder.clone());
        let button = Button::new(ids::hud_uninstall(&folder))
            .outline()
            .px(SM_ICON_PX)
            .icon(IconName::Unplug)
            .label(tr!("huds.button.uninstall"))
            .accessibility_label(tr!("huds.button.uninstall_named", name = name))
            .loading(busy == Some(&removing))
            .disabled(busy.is_some_and(|b| *b != removing));
        let button = needs_tf2(button, has_tf2);
        let name = labelled(
            div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD),
            ids::hud_installed_name(&folder),
            name,
        );
        rows = rows.child(
            h_flex()
                .gap_4()
                .justify_between()
                .child(name)
                .child(button.on_click(cx.listener(move |page, _, window, cx| {
                    page.uninstall(Some(folder.clone()), window, cx)
                }))),
        );
    }
    card_frame(cx)
        .id(ids::HUDS_INSTALLED)
        .test_support()
        .py_6()
        .child(rows)
        .into_any_element()
}

// v5's orange-500 warning box; the card above it names the HUDs.
fn conflict_box(cx: &App) -> AnyElement {
    let orange: Hsla = rgb(ORANGE_500).into();
    let (title, message) = (tr!("huds.conflict.title"), tr!("huds.conflict.body"));
    h_flex()
        .id(ids::HUDS_CONFLICTS)
        .role(Role::Alert)
        .aria_label(format!("{title}. {message}"))
        .test_support()
        .items_start()
        .gap_3()
        .p_4()
        .rounded(cx.theme().radius_lg)
        .border_1()
        .border_color(orange.opacity(0.5))
        .bg(orange.opacity(0.1))
        .child(
            Icon::new(IconName::TriangleAlert)
                .with_size(Size::Size(px(20.)))
                .text_color(orange)
                .mt_0p5()
                .flex_none(),
        )
        .child(
            v_flex()
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(orange)
                        .child(title),
                )
                .child(
                    div()
                        .mt_1()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(message),
                ),
        )
        .into_any_element()
}

/// Makes, off the UI thread, the card pictures a library from before them lacks (once per
/// library), and refreshes the library views when any were made.
pub fn make_missing_thumbnails(cx: &mut App) {
    let making = run_blocking(cx, |s| {
        (s.library.make_missing_hud_thumbnails())
            .map_err(|e| describe_library(&e).into_op(tr!("messages.action.make_hud_pictures")))
    });
    cx.spawn(async move |cx| match making.await {
        Ok(0) => {}
        Ok(_) => cx.update(LibraryEvents::changed),
        Err(e) => tracing::warn!("making HUD pictures failed: {e:?}"),
    })
    .detach();
}

/// The toast line for a HUD just added to the library, naming the numbered name it took
/// when another library HUD already had the one it wanted.
pub(crate) fn added_message(hud: &HudEntry) -> String {
    match hud.wanted_name() {
        Some(_) => tr!("huds.toast.added_as", name = hud.name()).to_string(),
        None => tr!("huds.toast.added", name = hud.name()).to_string(),
    }
}

fn is_store(hud: &HudEntry) -> bool {
    !matches!(hud.provenance(), Provenance::Local)
}

// The cached store row a store HUD came from; a local HUD, a missing row or a failed read is None.
fn store_row(s: &Services, provenance: &Provenance) -> Option<StoreItem> {
    let (kind, id) = match provenance {
        Provenance::Curated { hud_id } => {
            (StoreKind::CuratedHuds, StoreItemId::Curated(hud_id.clone()))
        }
        Provenance::GameBanana { gb_id, .. } => {
            (StoreKind::GameBananaHuds, StoreItemId::GameBanana(*gb_id))
        }
        Provenance::Local | _ => return None,
    };
    s.store.store_item(kind, &id).ok().flatten()
}

/// Card pictures and store pages by library folder, read from cached store rows and the library.
#[derive(Debug, Clone, Default)]
struct StoreLinks {
    /// Card pictures: a store screenshot, else the HUD's own picture; none keeps the plain card.
    images: HashMap<String, String>,
    /// The HUD's own page: a curated HUD's repository, a GameBanana HUD's GameBanana page.
    pages: HashMap<String, String>,
    /// Store galleries of more than one screenshot; the first is the card picture's full size.
    galleries: HashMap<String, Vec<String>>,
    /// The HUD Store detail the Store badge opens, for a HUD the store still lists.
    details: HashMap<String, DetailItem>,
}

/// What picture each library card shows: its first one, or the gallery screenshot it was stepped to.
#[derive(Clone)]
struct CardPictures {
    urls: Rc<HashMap<String, String>>,
    galleries: Rc<HashMap<String, Vec<String>>>,
    shot_index: Rc<HashMap<String, usize>>,
}

impl CardPictures {
    // A card at its first screenshot keeps its card picture; a step shows the gallery's own.
    fn url(&self, folder: &str) -> Option<&str> {
        match (self.galleries.get(folder), self.index(folder)) {
            (Some(gallery), at) if at > 0 => Some(gallery[at].as_str()),
            _ => self.urls.get(folder).map(String::as_str),
        }
    }

    fn index(&self, folder: &str) -> usize {
        match (self.galleries.get(folder), self.shot_index.get(folder)) {
            (Some(gallery), Some(at)) => at % gallery.len(),
            _ => 0,
        }
    }

    /// The card's (index, gallery length) when it has arrows to show.
    fn steps(&self, folder: &str) -> Option<(usize, usize)> {
        let len = self.galleries.get(folder)?.len();
        Some((self.index(folder), len))
    }
}

// Each HUD's card picture and store page. A GameBanana id always names a page, even before the
// store has synced its row; a curated HUD's repository is known only from its row.
fn store_links(s: &Services, huds: &[HudEntry]) -> StoreLinks {
    let mut links = StoreLinks::default();
    for hud in huds {
        let item = store_row(s, hud.provenance());
        let folder = hud.folder_name().to_owned();
        // The first full-size screenshot, since the store's thumbnail is too small for a card.
        let image = item
            .as_ref()
            .and_then(|item| {
                (item.images().first().map(String::as_str)).or_else(|| item.thumbnail_url())
            })
            .map(str::to_owned)
            .or_else(|| {
                let path = s.library.hud_thumbnail(hud)?;
                Some(local_image_url(&path, hud.updated_at()))
            });
        if let Some(url) = image {
            links.images.insert(folder.clone(), url);
        }
        if let Some(images) = item.as_ref().map(StoreItem::images).filter(|i| i.len() > 1) {
            links.galleries.insert(folder.clone(), images.to_vec());
        }
        let page = match hud.provenance() {
            Provenance::Curated { .. } => item
                .as_ref()
                .and_then(StoreItem::repo)
                .and_then(web_page)
                .map(str::to_owned),
            Provenance::GameBanana { gb_id, .. } => Some(gamebanana_page(
                item.as_ref().map_or("", StoreItem::profile_url),
                *gb_id,
            )),
            Provenance::Local | _ => None,
        };
        if let Some(page) = page.filter(|url| !url.is_empty()) {
            links.pages.insert(folder.clone(), page);
        }
        if let Some(item) = item {
            let detail = DetailItem {
                kind: item.kind(),
                id: item.id().clone(),
                name: item.name().to_owned(),
                in_library: true,
            };
            links.details.insert(folder, detail);
        }
    }
    links
}

impl HudsPage {
    // Reads the HUD's gallery off the UI thread, then opens the lightbox over it; a row that is
    // gone gives an empty gallery. A click while a read is pending is ignored, so a double click
    // opens one lightbox. The flag clears however the read ends, so it can never stick.
    fn open_gallery(
        &mut self,
        title: SharedString,
        provenance: Provenance,
        start: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.gallery_pending {
            return;
        }
        self.gallery_pending = true;
        let gallery = run_blocking(cx, move |s| {
            Ok(store_row(s, &provenance)
                .map(|item| item.images().to_vec())
                .unwrap_or_default())
        });
        let win = window.window_handle();
        cx.spawn(async move |page, cx| {
            let urls = gallery.await.unwrap_or_default();
            let _ = cx.update(|cx| {
                win.update(cx, |_, window, cx| {
                    open_lightbox(title, urls, start, window, cx)
                })
            });
            let _ = page.update(cx, |page, _| page.gallery_pending = false);
        })
        .detach();
    }
}

/// The 16:9 picture area with the image under `key` once ready, else the muted placeholder.
pub(crate) fn hud_picture(
    area_id: ElementId,
    image_id: ElementId,
    key: Option<&ImageKey>,
    cx: &App,
) -> ObservedElement<Stateful<Div>> {
    rounded_picture(area_id, image_id, key, None, cx)
}

/// `hud_picture` with its area and image rounded by `radius`, square when `None`.
pub(crate) fn rounded_picture(
    area_id: ElementId,
    image_id: ElementId,
    key: Option<&ImageKey>,
    radius: Option<Pixels>,
    cx: &App,
) -> ObservedElement<Stateful<Div>> {
    picture(area_id, image_id, key, radius.map(Rounding::All), cx)
}

/// `hud_picture` with only its top corners rounded by `radius`, to sit at the top of a card.
pub(crate) fn top_rounded_picture(
    area_id: ElementId,
    image_id: ElementId,
    key: Option<&ImageKey>,
    radius: Pixels,
    cx: &App,
) -> ObservedElement<Stateful<Div>> {
    picture(area_id, image_id, key, Some(Rounding::Top(radius)), cx)
}

/// Which corners of a picture are rounded, and by how much.
#[derive(Debug, Clone, Copy)]
enum Rounding {
    All(Pixels),
    Top(Pixels),
}

fn round<E: gpui_kit::Styled>(element: E, rounding: Option<Rounding>) -> E {
    match rounding {
        Some(Rounding::All(r)) => element.rounded(r),
        Some(Rounding::Top(r)) => element.rounded_t(r),
        None => element,
    }
}

fn picture(
    area_id: ElementId,
    image_id: ElementId,
    key: Option<&ImageKey>,
    rounding: Option<Rounding>,
    cx: &App,
) -> ObservedElement<Stateful<Div>> {
    let area = picture_area(area_id, rounding, cx.theme().muted).test_support();
    let ready = key
        .zip(RemoteImages::global(cx))
        .map(|(key, images)| images.read(cx).image(key));
    match ready {
        Some(RemoteImage::Ready(image)) => {
            area.child(picture_image(image, image_id, rounding).test_support())
        }
        _ => area,
    }
}

/// The picture's 16:9 box in `fill`, rounded by `rounding`.
fn picture_area(area_id: ElementId, rounding: Option<Rounding>, fill: Hsla) -> Stateful<Div> {
    let area = div()
        .id(area_id)
        .flex_none()
        .w_full()
        .aspect_ratio(16. / 9.)
        .overflow_hidden()
        .bg(fill);
    round(area, rounding)
}

/// The image covering its box. The radius goes on the image itself, since a parent's
/// rounding clips only to a rectangle.
fn picture_image(
    image: impl Into<ImageSource>,
    image_id: ElementId,
    rounding: Option<Rounding>,
) -> Stateful<Img> {
    round(
        img(image).size_full().object_fit(ObjectFit::Cover),
        rounding,
    )
    .id(image_id)
}

/// The HUD's name, truncated, semibold.
pub(crate) fn hud_title(hud: &HudEntry) -> Div {
    div()
        .truncate()
        .font_weight(FontWeight::SEMIBOLD)
        .child(hud.name().to_owned())
}

/// Card picture URLs by library folder: a store screenshot, else the HUD's own picture.
pub(crate) fn card_images(s: &Services, huds: &[HudEntry]) -> HashMap<String, String> {
    store_links(s, huds).images
}

// A library card's picture area. On a store card a click opens the HUD's gallery in the
// lightbox at the screenshot shown; a HUD of the player's has none. A gallery of several
// screenshots gets v5's round arrows over the picture's edges, shown while it is hovered.
fn screenshot(
    hud: &HudEntry,
    url: Option<&str>,
    steps: Option<(usize, usize)>,
    page: &WeakEntity<HudsPage>,
    cx: &App,
) -> AnyElement {
    let folder = hud.folder_name();
    let title = SharedString::from(hud.name().to_owned());
    let provenance = hud.provenance().clone();
    let start = steps.map_or(0, |(at, _)| at);
    let opener = page.clone();
    let key = url.map(ImageKey::card);
    // A card with no picture at all shows the empty-card icon in its area, as store cards do.
    let placeholder = url.is_none().then(|| {
        div()
            .id(ids::hud_shot_placeholder(folder))
            .test_support()
            .child(
                Icon::new(IconName::Paintbrush)
                    .large()
                    .text_color(cx.theme().muted_foreground),
            )
    });
    hud_picture(
        ids::hud_shot(folder),
        ids::hud_image(folder),
        key.as_ref(),
        cx,
    )
    .relative()
    .flex()
    .items_center()
    .justify_center()
    .children(placeholder)
    .group(SHOT_GROUP)
    .when(is_store(hud), |area| {
        area.cursor_pointer().on_click(move |_, window, cx| {
            let _ = opener.update(cx, |page, cx| {
                page.open_gallery(title.clone(), provenance.clone(), start, window, cx)
            });
        })
    })
    .when(steps.is_some(), |area| {
        area.child(
            h_flex()
                .absolute()
                .inset_0()
                .px_2()
                .justify_between()
                .opacity(0.)
                .group_hover(SHOT_GROUP, |style| style.opacity(1.))
                .child(shot_arrow(folder, -1, page, cx))
                .child(shot_arrow(folder, 1, page, cx)),
        )
    })
    .into_any_element()
}

/// The hover group of a card's picture, which shows its arrows.
const SHOT_GROUP: &str = "hud-shot";

// One of a card picture's arrows, on the store carousel's dark backdrop. Kit buttons let clicks
// bubble, and the picture behind would open the lightbox, so the click stops here.
fn shot_arrow(folder: &str, delta: isize, page: &WeakEntity<HudsPage>, cx: &App) -> Button {
    let (id, icon, name) = if delta < 0 {
        (
            ids::hud_shot_prev(folder),
            IconName::ArrowLeft,
            tr!("widgets.carousel.previous"),
        )
    } else {
        (
            ids::hud_shot_next(folder),
            IconName::ArrowRight,
            tr!("widgets.carousel.next"),
        )
    };
    let (page, folder) = (page.clone(), folder.to_owned());
    overlay_arrow(id, icon, name, cx).on_click(move |_, _, cx| {
        cx.stop_propagation();
        let _ = page.update(cx, |page, cx| page.step_shot(&folder, delta, cx));
    })
}

/// What one library card shows beyond its HUD entry.
struct CardState<'a> {
    /// The card picture's URL: a store screenshot or the HUD's own picture.
    url: Option<&'a str>,
    /// The shown screenshot and the gallery's length, when it has several to step through.
    steps: Option<(usize, usize)>,
    /// Made in the HUD Maker, so it offers Edit.
    made: bool,
    /// A copy's base name and its update check.
    copy: Option<(&'a str, Option<&'a CopyUpdate>)>,
    /// The GameBanana item a copy's base came from, which its store offer opens.
    copy_item: Option<GbId>,
    /// An unedited store HUD whose store version is newer.
    behind_store: bool,
    /// The HUD's own web page, where its author posts help and updates.
    page_url: Option<&'a str>,
    /// The HUD Store detail its Store badge opens; None opens the store alone.
    detail: Option<&'a DetailItem>,
    /// The HUD in tf/custom now, so its card shows Installed in place of Install.
    active: bool,
    /// Some card in the grid has a picture, so every card keeps the picture area.
    pictured: bool,
    /// The card is too narrow for the name beside its marks, so the marks take their own row.
    narrow: bool,
}

// v5's Store badge links to the HUD Store: a click there opens this HUD's detail over the
// store, or the store alone when it no longer lists the HUD. A local HUD's badge is plain.
fn source_badge(
    hud: &HudEntry,
    detail: Option<&DetailItem>,
    page: &WeakEntity<HudsPage>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    // Store and Local read as one badge style in one place; only the Store one is a link.
    let id = ids::hud_badge(hud.folder_name());
    if !is_store(hud) {
        let text = tr!("huds.badge.local");
        return badge_of(id, Tag::secondary(), transparent_black(), text).into_any_element();
    }
    // The store shows the source the HUD came from, so its detail never sits over another one.
    let source = match hud.provenance() {
        Provenance::Curated { .. } => HudStoreSource::Curated,
        Provenance::Local | Provenance::GameBanana { .. } | _ => HudStoreSource::GameBanana,
    };
    let (page, detail) = (page.clone(), detail.cloned());
    let open: OnTag = Rc::new(move |_, window, cx| {
        let _ = page.update(cx, |_, cx| cx.emit(OpenHudStoreSource(source)));
        if let Some(item) = detail.clone() {
            let body = match item.kind {
                StoreKind::CuratedHuds => curated_body(None),
                StoreKind::GameBananaHuds
                | StoreKind::Sounds
                | StoreKind::Crosshairs
                | StoreKind::Addons
                | _ => gamebanana_body(None),
            };
            open_detail(item, body, window, cx);
        }
    });
    let text = tr!("huds.badge.store");
    styled_tag_button(
        id,
        text,
        Tag::secondary(),
        transparent_black(),
        open,
        window,
        cx,
    )
}

// v5's HudCard: name, author and source badge, then delete and Install bottom right.
// When any card in the grid has a picture, every card leads with a 16:9 picture area.
fn hud_card(
    hud: &HudEntry,
    state: CardState<'_>,
    busy: Option<&Busy>,
    page: &WeakEntity<HudsPage>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let CardState {
        url,
        steps,
        made,
        copy,
        copy_item,
        behind_store,
        page_url,
        detail,
        active,
        pictured,
        narrow,
    } = state;
    let folder = hud.folder_name();
    let badge = source_badge(hud, detail, page, window, cx);
    let theme = cx.theme();
    let has_tf2 = tf2_state(cx).read(cx).install().is_some();
    let installing = busy == Some(&Busy::Install(folder.to_owned()));
    let deleting = busy == Some(&Busy::Delete(folder.to_owned()));
    let copying = busy == Some(&Busy::Copy(folder.to_owned()));
    let updating = busy == Some(&Busy::Update(folder.to_owned()));
    let update = copy.and_then(|(_, update)| update);
    let store_note = matches!(update, Some(CopyUpdate::InStore)).then(|| {
        labelled(
            update_note(theme.muted_foreground),
            ids::hud_update_note(folder),
            copy_in_store_text(copy.map_or("", |(base, _)| base)),
        )
    });
    let update_mark = behind_store.then(|| {
        labelled(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.primary),
            ids::hud_update_mark(folder),
            tr!("huds.card.update_available"),
        )
    });
    // The card buttons call back into the page through a weak handle and a clone of the entry.
    let on_page = |act: fn(&mut HudsPage, &HudEntry, &mut Window, &mut Context<HudsPage>)| {
        let (page, entry) = (page.clone(), hud.clone());
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |page, cx| act(page, &entry, window, cx));
        }
    };
    let update_button = match update {
        Some(CopyUpdate::InLibrary { from, .. }) => {
            let (page, entry, from) = (page.clone(), hud.clone(), from.clone());
            Some(
                Button::new(ids::hud_update(folder))
                    .ghost()
                    .icon(IconName::RefreshCw)
                    .tooltip(tr!("huds.button.update"))
                    .accessibility_label(tr!("huds.button.update"))
                    .loading(updating)
                    .disabled(busy.is_some() && !updating)
                    .on_click(move |_, window, cx| {
                        let _ = page.update(cx, |page, cx| {
                            page.update_copy(&entry, from.clone(), window, cx)
                        });
                    }),
            )
        }
        Some(CopyUpdate::InStore) if copy_item.is_some() => Some(
            Button::new(ids::hud_update(folder))
                .ghost()
                .icon(IconName::RefreshCw)
                .tooltip(tr!("huds.button.update"))
                .accessibility_label(tr!("huds.button.update"))
                .loading(updating)
                .disabled(busy.is_some() && !updating)
                .on_click(on_page(HudsPage::open_copy_store)),
        ),
        _ if behind_store => Some(
            Button::new(ids::hud_update(folder))
                .ghost()
                .icon(IconName::RefreshCw)
                .tooltip(tr!("huds.button.update"))
                .accessibility_label(tr!("huds.button.update"))
                .loading(updating)
                .disabled(busy.is_some() && !updating)
                .on_click(on_page(HudsPage::update_download)),
        ),
        _ => None,
    };
    // A copy names the HUD it came from in place of its author.
    let byline = div()
        .text_sm()
        .truncate()
        .text_color(theme.muted_foreground);
    let author = match copy {
        Some((base, _)) => Some(labelled(
            byline,
            ids::hud_copy_of(folder),
            tr!("huds.card.copy_of", base = base),
        )),
        None => (!hud.author().is_empty()).then(|| {
            labelled(
                byline,
                ids::hud_author(folder),
                tr!(
                    "huds.card.by",
                    author = crate::i18n::format::credit(hud.author())
                ),
            )
        }),
    };
    card_frame(cx)
        .id(ids::hud_card(folder))
        .accessibility_id(ids::hud_card(folder).to_string())
        .aria_label(hud.name().to_owned())
        .test_support()
        .size_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .children(pictured.then(|| screenshot(hud, url, steps, page, cx)))
        .child({
            let text = v_flex()
                .min_w_0()
                .child(hud_title(hud))
                .children(author)
                .children(store_note)
                .children(update_mark);
            // The page link and "Add to profile" sit by the badge, since the action row is
            // full on a narrow card; the row keeps to the top so every badge sits alike.
            let marks = h_flex()
                .flex_none()
                .items_center()
                .gap_1()
                .children(page_url.map(|url| {
                    let url = url.to_owned();
                    Button::new(ids::hud_visit(folder))
                        .ghost()
                        .icon(IconName::ExternalLink)
                        .named(tr!("huds.button.visit"))
                        .on_click(move |_, _, cx| cx.open_url(&url))
                }))
                .child(add_to_profile_button(hud, busy, page))
                .child(badge);
            // A narrow card gives the name the whole width and puts the marks on a row above.
            if narrow {
                v_flex()
                    .px_6()
                    .pt_6()
                    .gap(NARROW_MARKS_GAP)
                    .child(marks.h(NARROW_MARKS_ROW).justify_end())
                    .child(text)
            } else {
                h_flex()
                    .px_6()
                    .pt_6()
                    .gap_2()
                    .items_start()
                    .justify_between()
                    .child(text)
                    .child(marks)
            }
        })
        .child(
            h_flex()
                .mt_auto()
                .px_6()
                .pb_6()
                .gap_2()
                .justify_end()
                .children(made.then(|| {
                    let (page, id) = (page.clone(), hud.id().clone());
                    // Opening a copy mid-update would edit files about to be swapped out.
                    let tip = match busy {
                        Some(_) => edit_wait(),
                        None => tr!("huds.button.edit_in_maker"),
                    };
                    Button::new(ids::hud_edit(folder))
                        .ghost()
                        .icon(IconName::Pencil)
                        .tooltip(tip)
                        .accessibility_label(tr!("huds.button.edit_in_maker"))
                        .disabled(busy.is_some())
                        .on_click(move |_, _, cx| {
                            let _ = page.update(cx, |_, cx| cx.emit(EditInHudMaker(id.clone())));
                        })
                }))
                .children(update_button)
                .children((!made).then(|| {
                    Button::new(ids::hud_copy(folder))
                        .ghost()
                        .icon(IconName::Copy)
                        .tooltip(tr!("huds.button.edit_copy"))
                        .accessibility_label(tr!("huds.button.edit_copy"))
                        .loading(copying)
                        .disabled(busy.is_some() && !copying)
                        .on_click(on_page(HudsPage::copy))
                }))
                .child(
                    Button::new(ids::hud_delete(folder))
                        .ghost()
                        .icon(Icon::new(IconName::Trash).text_color(cx.theme().danger))
                        .named(tr!("huds.button.delete"))
                        .loading(deleting)
                        .disabled(busy.is_some() && !deleting)
                        .on_click(on_page(HudsPage::delete)),
                )
                .child(if active {
                    installed_mark(folder, window, cx)
                } else {
                    needs_tf2(
                        install_button(folder, window, cx)
                            .loading(installing)
                            .disabled(busy.is_some() && !installing)
                            .on_click(on_page(HudsPage::install)),
                        has_tf2,
                    )
                }),
        )
        .into_any_element()
}

// The card's Install button, icon-only when the label outgrows its room.
fn install_button(folder: &str, window: &Window, cx: &App) -> Button {
    let button = Button::new(ids::hud_install(folder))
        .primary()
        .px(SM_ICON_PX)
        .icon(IconName::Download);
    label_or_named(
        button,
        tr!("huds.button.install"),
        INSTALL_LABEL_BUDGET,
        window,
        cx,
    )
}

// The active HUD's mark where Install would be: installing it again would only redo the install.
fn installed_mark(folder: &str, window: &Window, cx: &App) -> Button {
    let button = Button::new(ids::hud_active(folder))
        .outline()
        .px(SM_ICON_PX)
        .icon(IconName::CircleCheck)
        .disabled(true);
    label_or_named(
        button,
        tr!("huds.button.installed"),
        INSTALL_LABEL_BUDGET,
        window,
        cx,
    )
}

// The card's "Add to profile" menu. A pick saves through the page, so it waits behind any
// other HUD action like the card's other buttons.
fn add_to_profile_button(
    hud: &HudEntry,
    busy: Option<&Busy>,
    page: &WeakEntity<HudsPage>,
) -> impl IntoElement {
    let (page, entry) = (page.clone(), hud.clone());
    let on_new: OnNew = {
        let (page, seed) = (page.clone(), NewProfileSeed::Hud(hud.clone()));
        Rc::new(move |_: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |_, cx| cx.emit(NewProfileWith(seed.clone())));
        })
    };
    let on_pick = Rc::new(move |id: ProfileId, _: &mut Window, cx: &mut App| {
        let _ = page.update(cx, |page, cx| page.add_to_profile(&entry, id, cx));
    });
    Button::new(ids::hud_add_to_profile(hud.folder_name()))
        .ghost()
        .icon(IconName::LayersPlus)
        .named(tr!("huds.button.add_to_profile"))
        .loading(busy == Some(&Busy::AddToProfile(hud.folder_name().to_owned())))
        .disabled(busy.is_some())
        .dropdown_menu(profile_menu(vec![Section {
            heading: None,
            item_id: ids::hud_profile_pick,
            on_pick,
            new_profile: Some((ids::profile_menu_new("hud"), on_new)),
        }]))
}

// v5's library EmptyState: an empty library, or a search that matched nothing. `actions`
// sits under the description, as v5's action slot did.
fn empty_library(searching: bool, actions: Option<AnyElement>, cx: &App) -> AnyElement {
    let (id, title, description) = if searching {
        (
            ids::HUDS_NO_MATCH,
            tr!("huds.empty.no_match_title"),
            tr!("huds.empty.no_match_body"),
        )
    } else {
        (
            ids::HUDS_EMPTY,
            tr!("huds.empty.title"),
            tr!("huds.empty.body"),
        )
    };
    let icon = IconName::PackageOpen;
    library_empty_state(id, icon, title, Some(description), actions, cx)
}

impl HudsPage {
    // v5's way forward from an empty library: Add HUD runs the header button's import, and
    // Browse Store goes where the sidebar's HUD Store does.
    fn empty_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let importing = self.busy == Some(Busy::Import);
        h_flex()
            .gap_2()
            .child(
                Button::new(ids::HUDS_EMPTY_ADD)
                    .primary()
                    .icon(IconName::Plus)
                    .label(tr!("huds.button.add"))
                    .loading(importing)
                    .disabled(self.busy.is_some())
                    .on_click(cx.listener(|page, _, _, cx| page.add(cx))),
            )
            .child(
                Button::new(ids::HUDS_EMPTY_BROWSE)
                    .outline()
                    .icon(IconName::Store)
                    .label(tr!("huds.button.browse_store"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(NavigateTo(Page::HudStore)))),
            )
            .into_any_element()
    }

    // The "Your Library" row, then the grid of HUDs whose name holds the search text.
    // The filter is read from the input on every render, so a reload keeps it.
    fn library(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.search.read(cx).value().to_lowercase();
        let shown = self.shown(cx);
        let grid_shown = self.loaded && !shown.is_empty();
        let body = if !self.loaded {
            None
        } else if shown.is_empty() {
            let searching = !query.is_empty();
            let actions = (!searching).then(|| self.empty_actions(cx));
            Some(empty_library(searching, actions, cx))
        } else {
            // One card with a picture makes every card tall enough for its 16:9 picture,
            // matching `hud_card`'s rule: a store HUD, or any HUD with a picture URL.
            let any_picture = shown.iter().any(|&ix| {
                let hud = &self.huds[ix];
                is_store(hud) || self.image_urls.contains_key(hud.folder_name())
            });
            let any_note = (shown.iter()).any(|&ix| {
                let folder = self.huds[ix].folder_name();
                matches!(self.updates.get(folder), Some(CopyUpdate::InStore))
                    || self.behind_store.contains(folder)
            });
            let height = move |width: Pixels| {
                let image = if any_picture {
                    width * (9. / 16.)
                } else {
                    px(0.)
                };
                let note = if any_note { STORE_NOTE_HEIGHT } else { px(0.) };
                let marks = if width < ROOMY_CARD {
                    NARROW_MARKS_ROW + NARROW_MARKS_GAP
                } else {
                    px(0.)
                };
                image + CARD_TEXT_HEIGHT + note + marks
            };
            let (busy, page) = (self.busy.clone(), cx.entity().downgrade());
            let active = match &self.status {
                Some((_, HudStatus::Managed { id, .. })) => Some(id.clone()),
                _ => None,
            };
            let (huds, pictures, pages, details) = (
                Rc::clone(&self.huds),
                self.card_pictures(),
                Rc::clone(&self.page_urls),
                Rc::clone(&self.store_details),
            );
            let (made, copies, copy_items, updates, behind) = (
                Rc::clone(&self.made),
                Rc::clone(&self.copies),
                Rc::clone(&self.copy_items),
                Rc::clone(&self.updates),
                Rc::clone(&self.behind_store),
            );
            Some(
                self.grid
                    .render_cells(shown.len(), height, move |ix, width, window, cx| {
                        let hud = &huds[shown[ix]];
                        let folder = hud.folder_name();
                        let state = CardState {
                            url: pictures.url(folder),
                            steps: pictures.steps(folder),
                            made: made.contains(folder),
                            copy: (copies.get(folder))
                                .map(|base| (base.as_str(), updates.get(folder))),
                            copy_item: copy_items.get(folder).copied(),
                            behind_store: behind.contains(folder),
                            page_url: pages.get(folder).map(String::as_str),
                            detail: details.get(folder),
                            active: active.as_ref() == Some(hud.id()),
                            pictured: any_picture,
                            narrow: width < ROOMY_CARD,
                        };
                        hud_card(hud, state, busy.as_ref(), &page, window, cx)
                    }),
            )
        };
        let muted = cx.theme().muted_foreground;
        let importing = self.busy == Some(Busy::Import);
        // The search box gives up width before Add HUD, so a narrow page keeps its margin.
        v_flex()
            .map(|library| fill_unless_grid(library, grid_shown, CARD_TEXT_HEIGHT))
            .gap_4()
            .child(
                h_flex()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .flex_none()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr!("huds.heading.library")),
                    )
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .justify_end()
                            .gap_3()
                            .child(
                                div()
                                    .id(ids::HUDS_SEARCH)
                                    .test_support()
                                    .flex_1()
                                    .min_w_0()
                                    .max_w(px(256.))
                                    .child(
                                        search_input(
                                            &self.search,
                                            ids::HUDS_SEARCH_CLEAR,
                                            muted,
                                            cx,
                                        )
                                        .h_9(),
                                    ),
                            )
                            .child(
                                Button::new(ids::HUDS_ADD)
                                    .flex_none()
                                    .primary()
                                    .h_9()
                                    .px_3()
                                    .icon(IconName::Plus)
                                    // The label stays put while importing, so the search box
                                    // beside it never moves; the spinner and tooltip tell.
                                    .label(tr!("huds.button.add"))
                                    .when(importing, |button| {
                                        button.tooltip(tr!("huds.button.importing"))
                                    })
                                    .loading(importing)
                                    .disabled(self.busy.is_some() && !importing)
                                    .on_click(cx.listener(|page, _, _, cx| page.add(cx))),
                            ),
                    ),
            )
            .child(
                div()
                    .id(ids::HUDS_LIBRARY)
                    .test_support()
                    .map(|library| fill_unless_grid(library, grid_shown, CARD_TEXT_HEIGHT))
                    .children(body),
            )
    }
}

impl Render for HudsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = tf2_state(cx).read(cx);
        let has_tf2 = state.install().is_some();
        let missing = matches!(state, Tf2State::Missing { .. });
        let conflicts = self.conflicts();
        let conflicted = conflicts.is_some();
        let installed = match (conflicts, self.installed()) {
            (Some(huds), _) => conflict_card(huds, self.busy.as_ref(), has_tf2, cx),
            (None, Some(hud)) => installed_card(hud, self.busy.as_ref(), has_tf2, cx),
            (None, None) => empty_card(cx),
        };
        let warning = missing.then(|| {
            no_tf2_notice(
                ids::HUDS_NO_TF2,
                ids::HUDS_NO_TF2_SETTINGS,
                tr!("huds.no_tf2"),
                cx,
            )
        });
        let content =
            v_flex()
                .id(ids::page(Page::Huds))
                .test_support()
                .size_full()
                .track_scroll(&self.scroll)
                .overflow_y_scroll()
                .p(CONTENT_PADDING)
                .gap_6()
                .children(warning)
                .child(
                    v_flex()
                        .flex_none()
                        .gap_3()
                        .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(
                            if conflicted {
                                tr!("huds.heading.installed_many")
                            } else {
                                tr!("huds.heading.installed_one")
                            },
                        ))
                        .child(installed),
                )
                .children(conflicted.then(|| conflict_box(cx)))
                .child(self.library(cx));
        self.file_drop.settle(cx);
        let target = (self.file_drop.over())
            .then(|| FileDrop::overlay(ids::HUDS_DROP_TARGET, tr!("huds.drop_hint"), cx));
        // The overlay sits beside the scroll area, so it covers the viewport however far it scrolled.
        div()
            .relative()
            .size_full()
            .on_drag_move(cx.listener(|page, ev, _, cx| page.file_drag(ev, cx)))
            .on_drop(cx.listener(|page, paths, window, cx| page.drop_files(paths, window, cx)))
            .child(scroll_area(ids::page_scrollbar(Page::Huds), &self.scroll, content).size_full())
            .children(target)
    }
}

// Toasts a finished job through the window handle, then clears `busy` and reloads if the page
// still exists. `after` runs in the same window update, right after a success toast.
async fn finish_run(
    running: Task<Result<Done, OpError>>,
    win: AnyWindowHandle,
    page: WeakEntity<HudsPage>,
    after: Option<AfterRun>,
    cx: &mut AsyncApp,
) {
    let ok = announce(running, win, after, cx).await;
    let _ = page.update(cx, |page, cx| {
        page.busy = None;
        cx.notify();
        if !ok {
            page.reload(cx)
        }
    });
}

// Toasts a finished job's outcome and, on success, runs `after` and announces the library
// change. True when the job succeeded.
async fn announce(
    running: Task<Result<Done, OpError>>,
    win: AnyWindowHandle,
    after: Option<AfterRun>,
    cx: &mut AsyncApp,
) -> bool {
    let done = running.await;
    let ok = done.is_ok();
    cx.update(|cx| {
        let _ = win.update(cx, |_, window, cx| match done {
            Ok((kind, title, description)) => {
                toast(window, cx, kind, title, description);
                if let Some(after) = after {
                    after(window, cx);
                }
            }
            Err(err) => toast_error(window, cx, &err),
        });
        // Outside the page, so a success is announced even when the page is gone; a
        // surviving page reloads through its own LibraryChanged subscription.
        if ok {
            LibraryEvents::changed(cx);
        }
    });
    ok
}

/// Puts library HUD `id`, called `name`, into TF2 with every check the HUDs page makes: the
/// TF2 folder, the question about HUDs the library cannot put back, the install and its toast
/// on `win`, the library-changed signal and the font check. True once the HUD is installed;
/// false after an error toast or a cancelled question.
pub(crate) fn install_hud(
    id: HudId,
    name: String,
    win: AnyWindowHandle,
    cx: &mut App,
) -> Task<bool> {
    cx.spawn(async move |cx| {
        let tf2 = match cx.update(|cx| require_tf2(cx)) {
            Ok(tf2) => tf2,
            Err(err) => {
                let _ =
                    cx.update(|cx| win.update(cx, |_, window, cx| toast_error(window, cx, &err)));
                return false;
            }
        };
        let asked = check_external(
            HudAction::Install,
            None,
            tf2.clone(),
            win,
            install_failed(),
            cx,
        );
        let Some(plan) = asked.await else {
            return false;
        };
        // The job fills `installed` with the tf/custom folder, which can differ from the
        // library folder. Only a success asks about fonts (and claims that folder ahead of the
        // reload it causes); a failed install leaves it to the page-load check.
        let installed = Arc::new(Mutex::new(None::<String>));
        let (tf2_for_fonts, installed_for_fonts) = (tf2.clone(), Arc::clone(&installed));
        let ask: AfterRun = Box::new(move |window, cx| {
            let folder = installed_for_fonts.lock().ok().and_then(|mut f| f.take());
            if let Some(folder) = folder {
                ask_about_fonts(window.window_handle(), tf2_for_fonts, folder, cx)
            }
        });
        let running = cx.update(|cx| {
            run_blocking(cx, move |s| {
                let done = install_job(s, &id, &tf2, &plan)?;
                if let Ok(mut slot) = installed.lock() {
                    *slot = Some(done.folder().to_owned());
                }
                Ok(install_toast(&name, &done, &plan))
            })
        });
        announce(running, win, Some(ask), cx).await
    })
}

/// A store HUD's copy in the library: the HUD to install, and whether it is the HUD in TF2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HudPlace {
    pub id: HudId,
    pub name: String,
    pub active: bool,
}

/// Finds the library HUD downloaded as store item `item` and whether it is the one HUD in
/// `tf2`. Of several copies it takes the one in TF2, then the one changed last.
pub(crate) fn hud_place(
    s: &Services,
    item: &StoreItemId,
    tf2: Option<&Tf2Install>,
) -> Result<Option<HudPlace>, OpError> {
    let failed = |e: LibraryError| describe_library(&e).into_op(tr!("messages.action.load_huds"));
    let huds = s.library.list_huds().map_err(failed)?;
    let status = tf2.map(|t| s.library.hud_status(t)).transpose();
    let active = match status.map_err(failed)? {
        Some(HudStatus::Managed { id, .. }) => Some(id),
        _ => None,
    };
    let from_item = |hud: &HudEntry| match (hud.provenance(), item) {
        (Provenance::GameBanana { gb_id, .. }, StoreItemId::GameBanana(id)) => gb_id == id,
        (Provenance::Curated { hud_id }, StoreItemId::Curated(id)) => hud_id == id,
        _ => false,
    };
    let is_active = |hud: &HudEntry| active.as_ref() == Some(hud.id());
    let found = (huds.iter())
        .filter(|hud| from_item(hud))
        .max_by_key(|hud| (is_active(hud), hud.updated_at().to_owned()));
    Ok(found.map(|hud| HudPlace {
        id: hud.id().clone(),
        name: hud.name().to_owned(),
        active: is_active(hud),
    }))
}

/// The toast for a finished install of the HUD called `name`: a warning when the player's
/// own folder held the name the HUD expects, since parts of it may then not show.
pub(crate) fn install_toast(name: &str, done: &HudInstall, plan: &ExternalPlan) -> Done {
    let note = plan.note();
    match done.blocked_name() {
        None => {
            let active = tr!("huds.toast.active", name = name).to_string();
            let description = match note {
                Some(note) => format!("{active}. {note}"),
                None => active,
            };
            (
                ToastKind::Success,
                tr!("huds.toast.installed_title"),
                description.into(),
            )
        }
        Some(blocked) => {
            let description = blocked_description(blocked);
            (
                ToastKind::Warning,
                tr!("huds.toast.installed", name = name),
                match note {
                    Some(note) => format!("{description} {note}").into(),
                    None => description.into(),
                },
            )
        }
    }
}

/// The warning text for a HUD that went under its library folder because the player's own
/// folder or file held `blocked`, the name it expects.
pub(crate) fn blocked_description(blocked: &str) -> String {
    tr!("huds.toast.blocked", blocked = blocked).to_string()
}

/// Carries out `plan`, installs library HUD `id` into `tf2`, writes the activity row naming the
/// HUD and returns where it went; the HUDs page and the HUD Maker share it.
pub(crate) fn install_job(
    s: &Services,
    id: &HudId,
    tf2: &Tf2Install,
    plan: &ExternalPlan,
) -> Result<HudInstall, OpError> {
    let discard = plan.prepare(s, tf2, install_failed())?;
    let installed = s
        .library
        .install_hud_discarding(id, tf2, discard)
        .map_err(|e| describe_tf2_install(&e).into_op(install_failed()))?;
    plan.log_discarded(s);
    // The player's log names the HUD; the folder it landed in is developer detail.
    let target = tf2.custom_dir().join(installed.folder());
    tracing::info!(target = %target.display(), "installed a HUD");
    let listed = s.library.list_huds().ok().into_iter().flatten();
    let name = (listed.into_iter().find(|hud| hud.id() == id)).map_or_else(
        || installed.folder().to_owned(),
        |hud| hud.name().to_owned(),
    );
    let entry = NewLogEntry::new(
        LogLevel::Info,
        "hud",
        "install",
        tr!("huds.activity.installed", name = name).to_string(),
    );
    activity::write(s, &entry);
    Ok(installed)
}

// The box of a copy's "newer in the store" note: small muted text, at most three lines.
fn update_note(color: Hsla) -> Div {
    clamp_lines(div().text_xs(), 3).text_color(color)
}

#[cfg(test)]
mod tests {
    use super::{Rounding, picture_area, picture_image, update_note};
    use gpui_kit::{Styled as _, TextOverflow, px, transparent_black};

    // A long base name can run the store note past three lines; it ends in an ellipsis rather
    // than a last line the card edge cuts mid-word.
    #[test]
    fn the_update_note_ends_its_third_line_with_an_ellipsis() {
        let mut note = update_note(transparent_black());
        let text = note.text_style().clone();
        assert_eq!(text.line_clamp, Some(3));
        assert!(
            matches!(text.text_overflow, Some(TextOverflow::Truncate(ref affix)) if affix.as_ref() == "…"),
            "{:?}",
            text.text_overflow
        );
    }

    #[test]
    fn a_rounded_picture_rounds_its_area_and_its_image() {
        let r = Some(px(7.).into());
        let all = Some(Rounding::All(px(7.)));
        let mut area = picture_area("area".into(), all, transparent_black());
        let mut image = picture_image("x.png", "image".into(), all);
        for corners in [&area.style().corner_radii, &image.style().corner_radii] {
            assert_eq!(
                (corners.top_left, corners.top_right),
                (r, r),
                "a parent's rounding never clips an image, so both carry the radius"
            );
            assert_eq!((corners.bottom_left, corners.bottom_right), (r, r));
        }
        let mut square = picture_image("x.png", "image".into(), None);
        assert_eq!(square.style().corner_radii.top_left, None);
    }

    #[test]
    fn a_top_rounded_picture_keeps_its_bottom_corners_square() {
        let r = Some(px(12.).into());
        let top = Some(Rounding::Top(px(12.)));
        let mut area = picture_area("area".into(), top, transparent_black());
        let mut image = picture_image("x.png", "image".into(), top);
        for corners in [&area.style().corner_radii, &image.style().corner_radii] {
            assert_eq!((corners.top_left, corners.top_right), (r, r));
            assert_eq!((corners.bottom_left, corners.bottom_right), (None, None));
        }
    }
}
