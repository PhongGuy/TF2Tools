//! Store downloads: the one running download as an app global, and the wording its button
//! and toasts show.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::progress::Progress as ProgressBar;
use gpui_kit::component::{Disableable as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, EventEmitter, Global,
    InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString, Styled as _,
    Subscription, Task, TestSupportExt as _, Window, div,
};
use tf2tools_core::{
    DownloadError, DownloadPhase, DownloadProgress, GbId, LibraryEntry, StoreCard, StoreFile,
    StoreItemId, StoreKind,
};

use crate::i18n::{format, plural, tr};
use crate::ids;
use crate::library_events::LibraryEvents;
use crate::services::Services;
use crate::shell::route::Page;
use crate::shell::toast::{ToastAction, ToastKind, toast, toast_with_action};
use crate::store_grid::StoreGrid;
use crate::store_messages::{describe_download, download_stopped};
use crate::tokio_bridge::{self, JoinError};
use crate::widgets::labelled;

/// A copy of core's download progress the UI can match on and build in tests.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Progress {
    pub phase: DownloadPhase,
    pub downloaded: u64,
    pub total: Option<u64>,
}

impl From<DownloadProgress> for Progress {
    fn from(p: DownloadProgress) -> Self {
        Self {
            phase: p.phase(),
            downloaded: p.downloaded(),
            total: p.total(),
        }
    }
}

/// A byte count in binary units: whole bytes below 1 KB, else one decimal ("1.5 KB", "2.0 GB").
pub fn format_bytes(bytes: u64) -> String {
    format::bytes(bytes).to_string()
}

/// None or Downloading: "Downloading..." plus " {done} / {total}" or " {done}"; Importing: "Extracting...".
pub fn progress_label(p: Option<Progress>) -> String {
    let Some(p) = p else {
        return tr!("common.size.downloading").to_string();
    };
    match p.phase {
        DownloadPhase::Importing => tr!("common.size.extracting").to_string(),
        DownloadPhase::Downloading | _ => match p.total {
            Some(total) => tr!(
                "common.size.progress",
                done = format_bytes(p.downloaded),
                total = format_bytes(total)
            )
            .to_string(),
            None => tr!(
                "common.size.progress_no_total",
                done = format_bytes(p.downloaded)
            )
            .to_string(),
        },
    }
}

/// 0..=100 of a known total, 100 while importing; None while downloading without a total
/// (or with a zero total), when only an indeterminate bar is honest.
pub fn progress_percent(p: Option<Progress>) -> Option<f32> {
    let p = p?;
    match (p.phase, p.total) {
        (DownloadPhase::Importing, _) => Some(100.0),
        (_, Some(total)) if total > 0 => {
            Some((p.downloaded as f64 / total as f64 * 100.0).clamp(0.0, 100.0) as f32)
        }
        _ => None,
    }
}

/// The kit bar for `p`: filled to its percent, or the sliding indeterminate bar when the
/// size is unknown (the kit holds it still under reduce motion).
pub fn download_bar(id: &'static str, p: Option<Progress>) -> ProgressBar {
    match progress_percent(p) {
        Some(percent) => ProgressBar::new(id).value(percent),
        None => ProgressBar::new(id).loading(true),
    }
}

/// The success toast's title for a download from `kind`'s store that added `count` entries:
/// the item alone for one, the count for more.
pub fn downloaded_title(kind: StoreKind, count: usize) -> SharedString {
    if count <= 1 {
        return match kind {
            StoreKind::CuratedHuds | StoreKind::GameBananaHuds => {
                tr!("store_download.toast.downloaded.huds")
            }
            StoreKind::Sounds => tr!("store_download.toast.downloaded.sounds"),
            StoreKind::Crosshairs => tr!("store_download.toast.downloaded.crosshairs"),
            StoreKind::Addons => tr!("store_download.toast.downloaded.addons"),
            _ => tr!("store_download.toast.downloaded.items"),
        };
    }
    let n = u64::try_from(count).unwrap_or(u64::MAX);
    match kind {
        StoreKind::CuratedHuds | StoreKind::GameBananaHuds => {
            plural("store_download.toast.downloaded_many.huds", n)
        }
        StoreKind::Sounds => plural("store_download.toast.downloaded_many.sounds", n),
        StoreKind::Crosshairs => plural("store_download.toast.downloaded_many.crosshairs", n),
        StoreKind::Addons => plural("store_download.toast.downloaded_many.addons", n),
        _ => plural("store_download.toast.downloaded_many.items", n),
    }
}

/// The failure toast's title for a download from `kind`'s store.
pub fn download_failed_title(kind: StoreKind) -> SharedString {
    match kind {
        StoreKind::CuratedHuds | StoreKind::GameBananaHuds => {
            tr!("store_download.toast.failed.huds")
        }
        StoreKind::Sounds => tr!("store_download.toast.failed.sounds"),
        StoreKind::Crosshairs => tr!("store_download.toast.failed.crosshairs"),
        StoreKind::Addons => tr!("store_download.toast.failed.addons"),
        _ => tr!("store_download.toast.failed.items"),
    }
}

/// The player message, followed by the entries a failed rollback left in the library, if any.
pub fn stayed_description(message: &str, stayed: &[String]) -> String {
    if stayed.is_empty() {
        message.to_string()
    } else {
        // The plain separator, not `i18n::list`, so the names read "a, b" in every language.
        let items = stayed.join(&*tr!("common.list.separator"));
        tr!("store_download.stayed", message = message, items = items).to_string()
    }
}

/// The store item a download is for, as its buttons and toasts name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadTarget {
    pub kind: StoreKind,
    pub item: StoreItemId,
    pub name: String,
}

/// What a download imports from its file: all of it, or the pack members these keys name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadJob {
    Whole,
    Members(Vec<String>),
}

/// How a download ended, emitted after its toast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadEvent {
    Finished {
        target: DownloadTarget,
    },
    Failed {
        target: DownloadTarget,
        message: String,
    },
}

/// A "Show in library" click on a toast or in the detail dialog: the shell of window `win`
/// opens `page`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShowInLibrary {
    pub page: Page,
    pub win: AnyWindowHandle,
}

/// Asks the shell of window `win` to open `page`, as every "Show in library" click does.
pub fn show_in_library(page: Page, win: AnyWindowHandle, cx: &mut App) {
    if let Some(downloads) = StoreDownloads::global(cx) {
        downloads.update(cx, |_, cx| cx.emit(ShowInLibrary { page, win }));
    }
}

/// The library page that lists what `kind`'s store downloads, if it has one.
pub fn library_page(kind: StoreKind) -> Option<Page> {
    match kind {
        StoreKind::CuratedHuds | StoreKind::GameBananaHuds => Some(Page::Huds),
        StoreKind::Sounds => Some(Page::Sounds),
        StoreKind::Crosshairs => Some(Page::Crosshairs),
        StoreKind::Addons => Some(Page::Addons),
        _ => None,
    }
}

/// GameBanana items of one kind downloaded this session. A grid re-queries only during a sync,
/// so its cards' `in_library` lags a download; clones share one set.
#[derive(Clone)]
pub struct SessionDownloads {
    kind: StoreKind,
    ids: Rc<RefCell<HashSet<GbId>>>,
}

impl SessionDownloads {
    pub fn new(kind: StoreKind) -> Self {
        Self {
            kind,
            ids: Rc::default(),
        }
    }

    /// Records a `Finished` of this kind's GameBanana item; true when it did.
    pub fn record(&self, event: &DownloadEvent) -> bool {
        if let DownloadEvent::Finished { target } = event
            && target.kind == self.kind
            && let StoreItemId::GameBanana(id) = &target.item
        {
            self.ids.borrow_mut().insert(*id);
            return true;
        }
        false
    }

    pub fn contains(&self, id: GbId) -> bool {
        self.ids.borrow().contains(&id)
    }

    /// The downloads recorded so far.
    pub fn snapshot(&self) -> HashSet<GbId> {
        self.ids.borrow().clone()
    }

    /// Drops `ids`, once a store read taken after they were recorded speaks for them.
    pub fn forget(&self, ids: &HashSet<GbId>) {
        self.ids.borrow_mut().retain(|id| !ids.contains(id));
    }

    /// `card.in_library`, or downloaded this session.
    pub fn in_library(&self, card: &StoreCard) -> bool {
        card.in_library || matches!(&card.id, StoreItemId::GameBanana(id) if self.contains(*id))
    }

    /// Redraws `grid` on every `StoreDownloads` notify, and records then redraws on a finished
    /// download of this kind; `grid`'s re-reads then retire the downloads they cover. Empty
    /// without the `StoreDownloads` global.
    #[must_use = "dropping the subscriptions stops the grid redraws and the In Library flip"]
    pub fn track<T: 'static>(
        &self,
        grid: &Entity<StoreGrid>,
        cx: &mut Context<T>,
    ) -> Vec<Subscription> {
        // The grid's re-reads carry the library's word, so each one retires what it covers.
        let session = self.clone();
        grid.update(cx, |grid, _| grid.track_session(session));
        let Some(downloads) = StoreDownloads::global(cx) else {
            return Vec::new();
        };
        // The cards draw inside the grid, so progress redraws the grid itself; a finished
        // item flips its card to "In Library" without a re-query.
        let observed = grid.clone();
        let progress = cx.observe(&downloads, move |_, _, cx| {
            observed.update(cx, |_, cx| cx.notify());
        });
        let (session, finished_grid) = (self.clone(), grid.clone());
        let finished = cx.subscribe(&downloads, move |_, _, event, cx| {
            if session.record(event) {
                finished_grid.update(cx, |_, cx| cx.notify());
            }
        });
        vec![progress, finished]
    }

    /// For the pack stores: re-reads `grid` on every finished download of this kind, since a
    /// pick from a pack may leave part of it out and only the library can say how much. None
    /// without the `StoreDownloads` global.
    #[must_use]
    pub fn track_shares<T: 'static>(
        &self,
        grid: &Entity<StoreGrid>,
        cx: &mut Context<T>,
    ) -> Option<Subscription> {
        let downloads = StoreDownloads::global(cx)?;
        let (kind, grid) = (self.kind, grid.clone());
        Some(cx.subscribe(&downloads, move |_, _, event, cx| {
            if let DownloadEvent::Finished { target } = event
                && target.kind == kind
            {
                grid.update(cx, |grid, cx| grid.refresh(cx));
            }
        }))
    }
}

/// The app's one running store download. It lives in a global so leaving a page never drops
/// (and so aborts) the download task.
pub struct StoreDownloads {
    active: Option<DownloadTarget>,
    progress: Option<Progress>,
    task: Option<Task<()>>,
}

struct DownloadsGlobal(Entity<StoreDownloads>);

impl Global for DownloadsGlobal {}

impl EventEmitter<DownloadEvent> for StoreDownloads {}

impl EventEmitter<ShowInLibrary> for StoreDownloads {}

impl StoreDownloads {
    /// Makes the app's download entity, once; later calls return the existing one.
    pub fn install(cx: &mut App) -> Entity<Self> {
        if let Some(existing) = Self::global(cx) {
            return existing;
        }
        let downloads = cx.new(|_| Self {
            active: None,
            progress: None,
            task: None,
        });
        cx.set_global(DownloadsGlobal(downloads.clone()));
        downloads
    }

    /// The app's download entity, if installed.
    pub fn global(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<DownloadsGlobal>().map(|g| g.0.clone())
    }

    /// The item downloading now, if any.
    pub fn active(&self) -> Option<&DownloadTarget> {
        self.active.as_ref()
    }

    /// Whether a download runs, so every other download button rests disabled.
    pub fn is_busy(&self) -> bool {
        self.active.is_some()
    }

    /// Whether `item` of `kind` is the one downloading.
    pub fn is_downloading(&self, kind: StoreKind, item: &StoreItemId) -> bool {
        self.active
            .as_ref()
            .is_some_and(|t| t.kind == kind && &t.item == item)
    }

    /// Whether a download other than `item`'s runs, so `item`'s buttons wait for it.
    pub fn holds(&self, kind: StoreKind, item: &StoreItemId) -> bool {
        self.is_busy() && !self.is_downloading(kind, item)
    }

    /// The running download's latest progress; None before its first report or when idle.
    pub fn progress(&self) -> Option<Progress> {
        self.progress
    }

    /// Starts `job` on `file` unless a download runs (false); toasts in `win` when it ends.
    pub fn start(
        &mut self,
        target: DownloadTarget,
        file: StoreFile,
        job: DownloadJob,
        win: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.is_busy() {
            return false;
        }
        if !tokio_bridge::is_running(cx) {
            tokio_bridge::init(cx);
        }
        // The progress callback runs on a tokio worker, so it only sends; the sender lives in
        // the download future, so the channel closes when the download ends.
        let (tx, rx) = async_channel::unbounded::<Progress>();
        let store = cx.global::<Services>().store.clone();
        let kind = target.kind;
        let run = tokio_bridge::spawn(cx, async move {
            let report = move |p: DownloadProgress| {
                let _ = tx.try_send(p.into());
            };
            match job {
                DownloadJob::Whole => store.download(kind, &file, &report).await,
                DownloadJob::Members(keys) => store.download_members(&file, &keys, &report).await,
            }
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            while let Ok(p) = rx.recv().await {
                let _ = this.update(cx, |d, cx| {
                    d.progress = Some(p);
                    cx.notify();
                });
            }
            let result = run.await;
            let _ = this.update(cx, |d, cx| d.finish(result, win, cx));
        }));
        self.active = Some(target);
        self.progress = None;
        cx.notify();
        true
    }

    /// Returns to idle, toasts the outcome in `win` (if still open), then emits it.
    fn finish(
        &mut self,
        result: Result<Result<Vec<LibraryEntry>, DownloadError>, JoinError>,
        win: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        self.task = None;
        self.progress = None;
        let Some(target) = self.active.take() else {
            return;
        };
        // A HUD or crosshair that had to take a numbered name says so; anything else names
        // the store item.
        let added = match &result {
            Ok(Ok(entries)) => entries.iter().find_map(|entry| match entry {
                LibraryEntry::Hud(hud) if hud.wanted_name().is_some() => {
                    Some(crate::pages::huds::added_message(hud))
                }
                LibraryEntry::Crosshair(c) if c.wanted_name().is_some() => {
                    Some(crate::pages::crosshairs::added_message(c))
                }
                LibraryEntry::Hud(_)
                | LibraryEntry::Sound(_)
                | LibraryEntry::Crosshair(_)
                | LibraryEntry::Addon(_)
                | _ => None,
            }),
            _ => None,
        };
        let added_count = match &result {
            Ok(Ok(entries)) => entries.len(),
            _ => 0,
        };
        let failure = match result {
            Ok(Ok(_)) => None,
            Ok(Err(err)) => Some(failure_description(target.kind, &err)),
            Err(_) => {
                let failure = download_stopped("the download task stopped unexpectedly");
                failure.log("store download");
                Some(failure.message)
            }
        };
        let (kind, title, description) = match &failure {
            None => (
                ToastKind::Success,
                downloaded_title(target.kind, added_count),
                added.unwrap_or_else(|| {
                    tr!("store_download.toast.added", name = target.name).to_string()
                }),
            ),
            Some(message) => (
                ToastKind::Error,
                download_failed_title(target.kind),
                message.clone(),
            ),
        };
        // A success offers the way to the item's library page; the shell owning `win` hears it.
        let show = library_page(target.kind).filter(|_| failure.is_none());
        let _ = win.update(cx, |_, window, cx| match show {
            Some(page) => {
                let action = ToastAction {
                    id: ids::STORE_DOWNLOAD_SHOW,
                    label: tr!("store_download.toast.show_in_library"),
                    on_click: Rc::new(move |_, cx| show_in_library(page, win, cx)),
                };
                toast_with_action(window, cx, kind, title, description, action);
            }
            None => toast(window, cx, kind, title, description),
        });
        let finished = failure.is_none();
        cx.emit(match failure {
            None => DownloadEvent::Finished { target },
            Some(message) => DownloadEvent::Failed { target, message },
        });
        if finished {
            LibraryEvents::changed(cx);
        }
        cx.notify();
    }
}

/// Starts the whole of `file` for `target`, toasting in `win`; false when a download already
/// runs or the downloads are not installed.
pub fn start_whole(
    target: DownloadTarget,
    file: StoreFile,
    win: AnyWindowHandle,
    cx: &mut App,
) -> bool {
    let Some(downloads) = StoreDownloads::global(cx) else {
        return false;
    };
    downloads.update(cx, |d, cx| {
        d.start(target, file, DownloadJob::Whole, win, cx)
    })
}

/// Logs the raw error and returns its player message, naming what a failed rollback left in
/// the library.
fn failure_description(kind: StoreKind, err: &DownloadError) -> String {
    let failure = describe_download(kind, err);
    failure.log("store download");
    let stayed: Vec<String> = match err {
        DownloadError::RollbackFailed { imported, .. } => imported.iter().map(entry_name).collect(),
        DownloadError::AlreadyInLibrary { .. }
        | DownloadError::WrongKind { .. }
        | DownloadError::NothingSelected
        | DownloadError::RateLimited { .. }
        | DownloadError::Http { .. }
        | DownloadError::Network { .. }
        | DownloadError::TooLarge { .. }
        | DownloadError::ChecksumMismatch { .. }
        | DownloadError::EmptyBody { .. }
        | DownloadError::NoUsableFiles { .. }
        | DownloadError::Interrupted { .. }
        | DownloadError::Io { .. }
        | DownloadError::Archive(_)
        | DownloadError::Import(_)
        | DownloadError::Database { .. }
        | _ => Vec::new(),
    };
    stayed_description(&failure.message, &stayed)
}

// A kind this match does not know yet reads as "an item", so no Debug text reaches the player.
fn entry_name(entry: &LibraryEntry) -> String {
    match entry {
        LibraryEntry::Hud(e) => e.name().to_string(),
        LibraryEntry::Sound(e) => e.name().to_string(),
        LibraryEntry::Crosshair(e) => e.name().to_string(),
        LibraryEntry::Addon(e) => e.name().as_str().to_string(),
        _ => tr!("store_download.unknown_item").to_string(),
    }
}

/// The style a resting download button takes: secondary for an item the player already has,
/// primary otherwise.
pub fn download_variant(secondary: bool) -> ButtonVariant {
    if secondary {
        ButtonVariant::Secondary
    } else {
        ButtonVariant::Primary
    }
}

/// `button` saying on hover that another download holds it shut, while `waiting`. A button
/// shut for a reason of its own passes false, so the line never promises a start it cannot keep.
pub fn busy_tip(button: Button, waiting: bool) -> Button {
    button.when(waiting, |b| b.tooltip(tr!("store_download.busy_tip")))
}

/// What a resting card button is doing besides waiting for another download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonHold {
    /// Nothing: the button starts a download, so it says on hover why it waits for another.
    Free,
    /// Shut by its page for a reason of its own.
    Blocked,
    /// Its own click is still being worked on, so it spins and takes no further click.
    Working,
    /// It only opens the item, so it waits without promising a start.
    Opens,
}

/// The hold of a store card's button: `working` while its own click is being answered, else
/// open-only once the item is `owned`, else free to start a download.
pub fn card_hold(working: bool, owned: bool) -> ButtonHold {
    match (working, owned) {
        (true, _) => ButtonHold::Working,
        (false, true) => ButtonHold::Opens,
        (false, false) => ButtonHold::Free,
    }
}

/// A card's button: the progress label and bar while this item downloads, else a Button with
/// `icon` labelled `rest`, disabled while another download runs (which it says on hover) or the
/// caller's `blocked` holds.
/// Callers re-render by observing `StoreDownloads`.
#[allow(clippy::too_many_arguments)]
pub fn download_button(
    kind: StoreKind,
    id: &StoreItemId,
    icon: IconName,
    rest: SharedString,
    secondary: bool,
    blocked: bool,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let hold = if blocked {
        ButtonHold::Blocked
    } else {
        ButtonHold::Free
    };
    download_button_held(kind, id, icon, rest, secondary, hold, on_click, cx)
}

/// `download_button` for a card whose resting button may also be `hold`'s working or
/// open-only kind.
#[allow(clippy::too_many_arguments)]
pub fn download_button_held(
    kind: StoreKind,
    id: &StoreItemId,
    icon: IconName,
    rest: SharedString,
    secondary: bool,
    hold: ButtonHold,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    // Without the global (tests, a page built before install) nothing can be running.
    let (mine, busy, progress) = match StoreDownloads::global(cx) {
        Some(d) => {
            let d = d.read(cx);
            (d.is_downloading(kind, id), d.is_busy(), d.progress())
        }
        None => (false, false, None),
    };
    if mine {
        return v_flex()
            .w_full()
            .gap_1()
            .child(labelled(
                div().text_sm(),
                ids::store_download(kind, id),
                progress_label(progress),
            ))
            // Kit Progress does not register for lookup, so a test-supported wrapper holds the id.
            .child(
                div()
                    .id(ids::STORE_PROGRESS)
                    .test_support()
                    .w_full()
                    .child(download_bar(ids::STORE_PROGRESS_BAR, progress)),
            )
            .into_any_element();
    }
    let button = Button::new(ids::store_download(kind, id))
        .w_full()
        .icon(icon)
        .label(rest)
        .loading(hold == ButtonHold::Working)
        .disabled(busy || hold == ButtonHold::Blocked)
        .with_variant(download_variant(secondary))
        .on_click(move |_, window, cx| on_click(window, cx));
    busy_tip(button, busy && hold == ButtonHold::Free).into_any_element()
}
