//! GameBanana add-on installs: the installed list and the one running operation, as an app
//! global so leaving a page never drops (and so aborts) an install.

use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Context, Entity, Global, SharedString, Task,
    WeakEntity,
};
use tf2tools_core::{
    AddonProfile, AddonSection, BrowseError, DownloadProgress, GbAddonCheck, GbAddonDownload,
    GbAddonEntry, GbAddonInstallError, GbId, GbMapDownload, GbMapInstallError, LogLevel, MapSource,
    NewLogEntry, StoreClient, Tf2Install,
};

use crate::activity;
use crate::i18n::tr;
use crate::library_events::LibraryEvents;
use crate::local_messages::{
    LocalFailure, already_have, describe_library, gb_install_op, gb_map_install_op,
    gb_map_remove_op, map_restart, map_skipped,
};
use crate::pages::profiles::probe::Tf2Probe;
use crate::payload_checklist::{ChecklistItem, open_map_checklist, open_payload_checklist};
use crate::services::{OpError, Services, require_tf2, run_blocking, tf2_state};
use crate::shell::toast::{ToastKind, toast, toast_error};
use crate::store_messages::{
    describe_browse, describe_gb_fetch, describe_gb_map_fetch, download_stopped,
};
use crate::tokio_bridge;

/// What the running operation is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GbAddonStage {
    Downloading { downloaded: u64, total: Option<u64> },
    Choosing,
    Installing,
    Removing,
}

/// What an add-on's install control offers, from its library entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GbAddonOffer {
    Install,
    Update,
    InstallAgain,
    Installed,
}

impl GbAddonOffer {
    /// Update when a newer file is known and the item is still on GameBanana, Install again
    /// when out of TF2, Installed when in it, and Install with no entry.
    pub fn of(entry: Option<&GbAddonEntry>) -> Self {
        match entry {
            None => Self::Install,
            Some(e) if e.has_update() && !e.is_gone() => Self::Update,
            Some(e) if !e.is_installed() => Self::InstallAgain,
            Some(_) => Self::Installed,
        }
    }

    /// A map's offer puts a missing folder before an update, since `update_gb_map` never
    /// runs on a missing folder: Install with no entry, Install again when out of TF2,
    /// Update when newer and still on GameBanana, Installed otherwise.
    pub fn of_map(entry: Option<&GbAddonEntry>) -> Self {
        match entry {
            None => Self::Install,
            Some(e) if !e.is_installed() => Self::InstallAgain,
            Some(e) if e.has_update() && !e.is_gone() => Self::Update,
            Some(_) => Self::Installed,
        }
    }

    /// The control's label.
    pub fn label(self) -> SharedString {
        match self {
            Self::Install => tr!("addon_store.offer.install"),
            Self::Update => tr!("addon_store.button.update"),
            Self::InstallAgain => tr!("addon_store.offer.install_again"),
            Self::Installed => tr!("addon_store.badge.installed"),
        }
    }

    /// The card's badge: "Update" or "Installed", none otherwise; the same words as `CardBadge`.
    pub fn badge(self) -> Option<SharedString> {
        match self {
            Self::Update => Some(tr!("addon_store.badge.update")),
            Self::Installed => Some(tr!("addon_store.badge.installed")),
            Self::Install | Self::InstallAgain => None,
        }
    }

    /// Whether the offer downloads GameBanana's newest file; the rest use the library copy.
    pub fn downloads(self) -> bool {
        matches!(self, Self::Install | Self::Update)
    }
}

/// The toast titles of one kind of operation, on success and on failure, and whether it
/// updates an install (a map update refuses while TF2 runs).
#[derive(Clone)]
struct Titles {
    done: SharedString,
    failed: SharedString,
    update: bool,
    /// The Activity Log row's category and action.
    log: (&'static str, &'static str),
}

fn install() -> Titles {
    Titles {
        done: tr!("messages.action.addon_installed"),
        failed: tr!("messages.action.addon_install_failed"),
        update: false,
        log: ("addon_store", "install"),
    }
}

fn update() -> Titles {
    Titles {
        done: tr!("messages.action.addon_updated"),
        failed: tr!("messages.action.addon_update_failed"),
        update: true,
        log: ("addon_store", "update"),
    }
}

fn map_install() -> Titles {
    Titles {
        done: tr!("messages.action.map_installed"),
        failed: tr!("messages.action.map_install_failed"),
        update: false,
        log: ("maps", "install"),
    }
}

fn map_update() -> Titles {
    Titles {
        done: tr!("messages.action.map_updated"),
        failed: tr!("messages.action.map_update_failed"),
        update: true,
        log: ("maps", "update"),
    }
}

fn map_remove() -> Titles {
    Titles {
        done: tr!("messages.action.map_removed"),
        failed: tr!("messages.action.map_remove_failed"),
        update: false,
        log: ("maps", "remove"),
    }
}

fn uninstall() -> Titles {
    Titles {
        done: tr!("messages.action.addon_uninstalled"),
        failed: tr!("messages.action.addon_uninstall_failed"),
        update: false,
        log: ("addon_store", "uninstall"),
    }
}

fn remove() -> Titles {
    Titles {
        done: tr!("messages.action.addon_removed"),
        failed: tr!("messages.action.addon_remove_failed"),
        update: false,
        log: ("addon_store", "remove"),
    }
}

/// One download-choose-install run: what to fetch, the payloads chosen last time, where to
/// install, and the window that asked.
struct Run {
    section: AddonSection,
    profile: AddonProfile,
    previous: Vec<String>,
    tf2: Tf2Install,
    titles: Titles,
    win: AnyWindowHandle,
}

/// How a download-choose-install run ended.
enum Outcome {
    Installed(GbAddonEntry),
    /// `restart` when TF2 ran as the maps went in; `skipped` when extra files were left out.
    MapInstalled {
        entry: GbAddonEntry,
        restart: bool,
        skipped: bool,
    },
    Removed {
        id: GbId,
        name: String,
    },
    /// The card stays: `entry` is its row read back, or None when that read failed and the
    /// reload that follows has to bring it.
    Uninstalled {
        name: String,
        entry: Option<GbAddonEntry>,
    },
    Cancelled,
    Failed(OpError),
}

/// The recorded GameBanana add-ons and the one operation running on them.
pub struct GbAddonInstalls {
    entries: Rc<[GbAddonEntry]>,
    active: Option<(GbId, GbAddonStage)>,
    /// The running operation's item name, for its Activity Log row.
    subject: String,
    task: Option<Task<()>>,
    reload_task: Option<Task<()>>,
    check_task: Option<Task<()>>,
    checked_this_session: bool,
}

struct InstallsGlobal(Entity<GbAddonInstalls>);

impl Global for InstallsGlobal {}

impl GbAddonInstalls {
    /// The app-wide instance, created and loaded on first use. Needs `Services` and the
    /// TF2 state.
    pub fn global(cx: &mut App) -> Entity<Self> {
        if let Some(existing) = cx.try_global::<InstallsGlobal>() {
            return existing.0.clone();
        }
        let installs = cx.new(|cx| {
            let mut installs = Self {
                entries: Rc::from([]),
                active: None,
                subject: String::new(),
                task: None,
                reload_task: None,
                check_task: None,
                checked_this_session: false,
            };
            installs.reload(cx);
            installs
        });
        cx.set_global(InstallsGlobal(installs.clone()));
        installs
    }

    pub fn entries(&self) -> &[GbAddonEntry] {
        &self.entries
    }

    pub fn entry(&self, id: GbId) -> Option<&GbAddonEntry> {
        self.entries.iter().find(|e| e.gb_id() == id)
    }

    /// The running operation's stage when it works on `id`.
    pub fn stage(&self, id: GbId) -> Option<GbAddonStage> {
        self.active
            .filter(|(active, _)| *active == id)
            .map(|(_, s)| s)
    }

    pub fn is_busy(&self) -> bool {
        self.active.is_some()
    }

    /// Downloads `profile`'s newest file and installs it for `section`, toasting the outcome
    /// in `win`. Returns false, doing nothing, while another operation runs, and false after
    /// a "TF2 not found" toast when no TF2 is set.
    pub fn install(
        &mut self,
        section: AddonSection,
        profile: AddonProfile,
        win: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tf2) = self.begin(profile.id(), profile.name(), DOWNLOADING, win, cx) else {
            return false;
        };
        let titles = if section == AddonSection::MAPS {
            map_install()
        } else {
            install()
        };
        self.task = Some(cx.spawn(async move |this, cx| {
            let run = Run {
                section,
                profile,
                previous: Vec::new(),
                tf2,
                titles: titles.clone(),
                win,
            };
            let outcome = fetch_and_install(&this, cx, run).await;
            let _ = this.update(cx, |me, cx| me.finish(outcome, titles, win, cx));
        }));
        cx.notify();
        true
    }

    /// Reads `id`'s profile again, then installs its newest file, keeping the chosen
    /// payloads when they are still offered and asking otherwise. An item gone from
    /// GameBanana is recorded as gone. Returns false, doing nothing, while another operation
    /// runs or when `id` is not recorded, and false after a toast when no TF2 is set.
    pub fn update(&mut self, id: GbId, win: AnyWindowHandle, cx: &mut Context<Self>) -> bool {
        let Some(entry) = self.entry(id).cloned() else {
            return false;
        };
        let Some(tf2) = self.begin(id, entry.name(), DOWNLOADING, win, cx) else {
            return false;
        };
        let map = is_map(&entry);
        let titles = if map { map_update() } else { update() };
        let probe = Tf2Probe::get(cx);
        self.task = Some(cx.spawn(async move |this, cx| {
            // Core refuses a map update while TF2 runs, so ask first rather than download for nothing.
            let outcome = if map && cx.background_spawn(async move { probe() }).await {
                let refused = GbMapInstallError::Tf2Running;
                Outcome::Failed(gb_map_install_op(&refused, titles.failed.clone()))
            } else {
                refetch(&this, cx, entry, tf2, win, titles.clone(), None).await
            };
            let _ = this.update(cx, |me, cx| me.finish(outcome, titles, win, cx));
        }));
        cx.notify();
        true
    }

    /// Copies `id`'s library copy back into TF2. A copy that cannot serve the row is
    /// replaced by downloading the newest file with the same payloads, as `update` does.
    /// Returns false as `update` does.
    pub fn reinstall(&mut self, id: GbId, win: AnyWindowHandle, cx: &mut Context<Self>) -> bool {
        let Some(entry) = self.entry(id).cloned() else {
            return false;
        };
        if is_map(&entry) {
            return self.reinstall_map(entry, win, cx);
        }
        let Some(tf2) = self.begin(id, entry.name(), GbAddonStage::Installing, win, cx) else {
            return false;
        };
        let probe = Tf2Probe::get(cx);
        let copy_tf2 = tf2.clone();
        // NotInLibrary comes back as None: the download below is the way out, not an error.
        let job = run_blocking(cx, move |s: &Services| {
            match s.library.reinstall_gb_addon(id, &copy_tf2, &*probe) {
                Ok(entry) => Ok(Some(entry)),
                Err(GbAddonInstallError::NotInLibrary { .. }) => Ok(None),
                Err(e) => Err(gb_install_op(&e, install().failed)),
            }
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let outcome = match job.await {
                Ok(Some(entry)) => Outcome::Installed(entry),
                Ok(None) => {
                    tracing::info!("add-on {id}'s library copy is incomplete; downloading it");
                    let _ = this.update(cx, |me, cx| me.set_stage(DOWNLOADING, cx));
                    let gone = Some(tr!("messages.addon_install.reinstall_gone"));
                    refetch(&this, cx, entry, tf2, win, install(), gone).await
                }
                Err(err) => Outcome::Failed(err),
            };
            let _ = this.update(cx, |me, cx| me.finish(outcome, install(), win, cx));
        }));
        cx.notify();
        true
    }

    /// Install again for a map: maps keep no library copy, so it always downloads the
    /// newest file, and a map gone from GameBanana can only be removed.
    fn reinstall_map(
        &mut self,
        entry: GbAddonEntry,
        win: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tf2) = self.begin(entry.gb_id(), entry.name(), DOWNLOADING, win, cx) else {
            return false;
        };
        self.task = Some(cx.spawn(async move |this, cx| {
            let gone = Some(tr!("messages.addon_install.map_reinstall_gone"));
            let outcome = refetch(&this, cx, entry, tf2, win, map_install(), gone).await;
            let _ = this.update(cx, |me, cx| me.finish(outcome, map_install(), win, cx));
        }));
        cx.notify();
        true
    }

    /// Takes add-on `id`'s files out of TF2, keeping its library copy and card so Install
    /// brings it back without a download. Returns false for a map, which keeps no copy,
    /// and otherwise as `update` does.
    pub fn uninstall(&mut self, id: GbId, win: AnyWindowHandle, cx: &mut Context<Self>) -> bool {
        let Some(entry) = self.entry(id) else {
            return false;
        };
        if is_map(entry) {
            return false;
        }
        let name = entry.name().to_owned();
        let Some(tf2) = self.begin(id, &name, GbAddonStage::Removing, win, cx) else {
            return false;
        };
        let probe = Tf2Probe::get(cx);
        // The row is read back in the same job, so the card turns "Not installed" at once.
        let job = run_blocking(cx, move |s: &Services| {
            s.library
                .uninstall_gb_addon(id, &tf2, &*probe)
                .map_err(|e| gb_install_op(&e, uninstall().failed))?;
            let entry = s
                .library
                .list_gb_addons(Some(&tf2))
                .ok()
                .and_then(|all| all.into_iter().find(|e| e.gb_id() == id));
            Ok(entry)
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let outcome = match job.await {
                Ok(entry) => Outcome::Uninstalled { name, entry },
                Err(err) => Outcome::Failed(err),
            };
            let _ = this.update(cx, |me, cx| me.finish(outcome, uninstall(), win, cx));
        }));
        cx.notify();
        true
    }

    /// Removes `id` from TF2 and the library; the caller has asked the player first.
    /// Returns false as `update` does. Reads only the library row, so an item gone from
    /// GameBanana can still be removed.
    pub fn remove(&mut self, id: GbId, win: AnyWindowHandle, cx: &mut Context<Self>) -> bool {
        let Some(entry) = self.entry(id) else {
            return false;
        };
        let name = entry.name().to_owned();
        if is_map(entry) {
            return self.remove_map(id, name, win, cx);
        }
        let Some(tf2) = self.begin(id, &name, GbAddonStage::Removing, win, cx) else {
            return false;
        };
        let probe = Tf2Probe::get(cx);
        let job = run_blocking(cx, move |s: &Services| {
            s.library
                .delete_gb_addon(id, &tf2, &*probe)
                .map_err(|e| gb_install_op(&e, remove().failed))
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let outcome = match job.await {
                Ok(()) => Outcome::Removed { id, name },
                Err(err) => Outcome::Failed(err),
            };
            let _ = this.update(cx, |me, cx| me.finish(outcome, remove(), win, cx));
        }));
        cx.notify();
        true
    }

    /// Remove for a map: core also clears any copy an interrupted update left in staging.
    fn remove_map(
        &mut self,
        id: GbId,
        name: String,
        win: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tf2) = self.begin(id, &name, GbAddonStage::Removing, win, cx) else {
            return false;
        };
        let probe = Tf2Probe::get(cx);
        let job = run_blocking(cx, move |s: &Services| {
            s.library
                .remove_gb_map(id, &tf2, &*probe)
                .map_err(|e| gb_map_remove_op(&e, map_remove().failed))
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let outcome = match job.await {
                Ok(()) => Outcome::Removed { id, name },
                Err(err) => Outcome::Failed(err),
            };
            let _ = this.update(cx, |me, cx| me.finish(outcome, map_remove(), win, cx));
        }));
        cx.notify();
        true
    }

    /// Runs core's update check once per app session when any add-on is due, then lists the
    /// library again. A failure is logged and the stored update state stays as it was.
    pub fn check_updates(&mut self, cx: &mut Context<Self>) {
        if self.checked_this_session {
            return;
        }
        self.checked_this_session = true;
        // Asks the library first, so a page with nothing due never starts the network runtime.
        let due = run_blocking(cx, |s: &Services| {
            s.library
                .gb_addons_due_for_check(unix_now())
                .map_err(|e| describe_library(&e).into_op(tr!("messages.action.list_addons")))
        });
        self.check_task = Some(cx.spawn(async move |this, cx| {
            if !due.await.is_ok_and(|due| !due.is_empty()) {
                return;
            }
            let job = cx.update(|cx| {
                tokio_bridge::init(cx);
                let store = cx.global::<Services>().store.clone();
                tokio_bridge::spawn(
                    cx,
                    async move { store.check_gb_addon_updates(unix_now()).await },
                )
            });
            match job.await {
                Ok(Ok(_)) => {}
                Ok(Err(err)) => tracing::warn!("add-on update check failed: {err}"),
                Err(join) => tracing::warn!("add-on update check stopped: {join}"),
            }
            let _ = this.update(cx, |me, cx| me.reload(cx));
        }));
    }

    /// Marks `id` (called `name`) busy at `stage` and returns the TF2 install to work on.
    /// None, doing nothing, while another operation runs, and None after a "TF2 not found"
    /// toast in `win`.
    fn begin(
        &mut self,
        id: GbId,
        name: &str,
        stage: GbAddonStage,
        win: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) -> Option<Tf2Install> {
        if self.is_busy() {
            return None;
        }
        let tf2 = match require_tf2(cx) {
            Ok(tf2) => tf2,
            Err(err) => {
                let _ = win.update(cx, |_, window, cx| toast_error(window, cx, &err));
                return None;
            }
        };
        tokio_bridge::init(cx);
        self.active = Some((id, stage));
        name.clone_into(&mut self.subject);
        Some(tf2)
    }

    /// Lists the library again off the UI thread (catches hand-deleted files).
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let tf2 = tf2_state(cx).read(cx).install().cloned();
        let list = run_blocking(cx, move |s: &Services| {
            s.library
                .list_gb_addons(tf2.as_ref())
                .map_err(|e| describe_library(&e).into_op(tr!("messages.action.list_addons")))
        });
        self.reload_task = Some(cx.spawn(async move |this, cx| {
            // A failed listing is already logged; the list on screen stays as it was.
            if let Ok(entries) = list.await {
                let _ = this.update(cx, |me, cx| {
                    me.entries = entries.into();
                    cx.notify();
                });
            }
        }));
    }

    /// Records the outcome before going idle, so the list is current when busy ends; then
    /// toasts in `win` (if still open), keeps an Activity Log row and lists the library again.
    fn finish(
        &mut self,
        outcome: Outcome,
        titles: Titles,
        win: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        self.task = None;
        let shown = match outcome {
            Outcome::Installed(entry) => {
                let name = entry.name().to_owned();
                self.put(entry);
                Some((ToastKind::Success, titles.done.to_string(), name))
            }
            Outcome::MapInstalled {
                entry,
                restart,
                skipped,
            } => {
                let name = entry.name();
                let description = if skipped {
                    format!("{name}. {}", map_skipped())
                } else {
                    name.to_owned()
                };
                self.put(entry);
                let title = if restart {
                    map_restart().to_string()
                } else {
                    titles.done.to_string()
                };
                Some((ToastKind::Success, title, description))
            }
            Outcome::Removed { id, name } => {
                self.entries = self
                    .entries
                    .iter()
                    .filter(|e| e.gb_id() != id)
                    .cloned()
                    .collect();
                Some((ToastKind::Success, titles.done.to_string(), name))
            }
            Outcome::Uninstalled { name, entry } => {
                if let Some(entry) = entry {
                    self.put(entry);
                }
                Some((ToastKind::Success, titles.done.to_string(), name))
            }
            Outcome::Failed(err) => Some((
                ToastKind::Error,
                err.title().to_string(),
                err.description().to_string(),
            )),
            Outcome::Cancelled => None,
        };
        // The toast fades within seconds, so every ending but the player's own cancel also
        // leaves a row in the Activity Log.
        if let (Some((kind, _, description)), Some((id, _))) = (&shown, self.active) {
            activity::record(cx, log_row(&titles, *kind, &self.subject, description, id));
        }
        self.active = None;
        if let Some((kind, title, description)) = shown {
            let _ = win.update(cx, |_, window, cx| {
                toast(window, cx, kind, title, description)
            });
            if kind == ToastKind::Success {
                LibraryEvents::changed(cx);
            }
        }
        self.reload(cx);
        cx.notify();
    }

    /// Replaces the entry with `entry`'s id, or adds it.
    fn put(&mut self, entry: GbAddonEntry) {
        let mut entries: Vec<GbAddonEntry> = self.entries.to_vec();
        match entries.iter_mut().find(|e| e.gb_id() == entry.gb_id()) {
            Some(slot) => *slot = entry,
            None => entries.push(entry),
        }
        self.entries = entries.into();
    }

    fn set_stage(&mut self, stage: GbAddonStage, cx: &mut Context<Self>) {
        if let Some((_, current)) = &mut self.active {
            *current = stage;
            cx.notify();
        }
    }
}

/// The Activity Log row for an operation on `id` (called `name`) that ended as `kind`:
/// the operation and item as the message, the toast's reason on a failure as the details.
fn log_row(
    titles: &Titles,
    kind: ToastKind,
    name: &str,
    description: &str,
    id: GbId,
) -> NewLogEntry {
    let (category, action) = titles.log;
    let id_line = tr!("activity_log.row.gamebanana_id", id = id.get()).to_string();
    let (level, title, details) = if kind == ToastKind::Error {
        let details = format!("{description}\n{id_line}");
        (LogLevel::Error, &titles.failed, details)
    } else {
        (LogLevel::Info, &titles.done, id_line)
    };
    NewLogEntry::new(level, category, action, format!("{title}: {name}")).with_details(details)
}

/// The stage an operation starts in when it downloads first.
const DOWNLOADING: GbAddonStage = GbAddonStage::Downloading {
    downloaded: 0,
    total: None,
};

/// The current time in Unix seconds, as core's update records take it.
fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Reads `entry`'s profile again and runs the install with its payloads as the previous
/// choice, toasting under `titles`. An item GameBanana reports gone is recorded so, and
/// `this` lists it as gone before the failure, worded as `gone` when given, is returned.
async fn refetch(
    this: &WeakEntity<GbAddonInstalls>,
    cx: &mut AsyncApp,
    entry: GbAddonEntry,
    tf2: Tf2Install,
    win: AnyWindowHandle,
    titles: Titles,
    gone: Option<SharedString>,
) -> Outcome {
    let id = entry.gb_id();
    let store = cx.update(|cx| cx.global::<Services>().store.clone());
    let job = cx.update(|cx| {
        tokio_bridge::spawn(cx, async move { store.addon_catalog().profile(id).await })
    });
    let (mut failure, is_gone) = match job.await {
        Ok(Ok(profile)) => {
            let Some(section) = AddonSection::by_key(entry.section()) else {
                // Only a tampered row names a section this build does not know.
                tracing::warn!("add-on {id} has an unknown section {:?}", entry.section());
                return Outcome::Failed(OpError::core(
                    titles.failed,
                    tr!("messages.addon_install.unknown_section"),
                ));
            };
            let run = Run {
                section,
                profile,
                previous: entry.payloads().to_vec(),
                tf2,
                titles,
                win,
            };
            return fetch_and_install(this, cx, run).await;
        }
        Ok(Err(err)) => (
            describe_browse(&err),
            matches!(err, BrowseError::Gone { .. }),
        ),
        Err(join) => (download_stopped(&join.to_string()), false),
    };
    failure.log("add-on profile");
    if is_gone {
        mark_gone(this, cx, id, tf2).await;
        if let Some(gone) = gone {
            failure.message = gone.into();
        }
    }
    Outcome::Failed(OpError::core(titles.failed, failure.message))
}

/// Whether `entry` is a map item, which installs, updates and removes through core's map path.
fn is_map(entry: &GbAddonEntry) -> bool {
    entry.section() == AddonSection::MAPS.key()
}

/// Records `id` as gone from GameBanana and puts the listed result into `this`, so the
/// list shows it before busy ends. A failed write is logged and the list stays as it was.
async fn mark_gone(
    this: &WeakEntity<GbAddonInstalls>,
    cx: &mut AsyncApp,
    id: GbId,
    tf2: Tf2Install,
) {
    let job = cx.update(|cx| {
        run_blocking(cx, move |s: &Services| {
            let fail = |e: &tf2tools_core::LibraryError| {
                describe_library(e).into_op(tr!("messages.action.record_addon_gone"))
            };
            s.library
                .record_gb_addon_check(id, GbAddonCheck::Gone, unix_now())
                .map_err(|e| fail(&e))?;
            s.library.list_gb_addons(Some(&tf2)).map_err(|e| fail(&e))
        })
    });
    if let Ok(entries) = job.await {
        let _ = this.update(cx, |me, _| me.entries = entries.into());
    }
}

/// Downloads `profile`'s newest file, picks its payloads (keeping `previous` when it still
/// fits, else asking in `win`) and installs them, reporting each stage on `this`.
async fn fetch_and_install(
    this: &WeakEntity<GbAddonInstalls>,
    cx: &mut AsyncApp,
    run: Run,
) -> Outcome {
    if run.section == AddonSection::MAPS {
        return fetch_and_install_map(this, cx, run).await;
    }
    let Run {
        section,
        profile,
        previous,
        tf2,
        titles,
        win,
    } = run;
    // The progress callback runs on a tokio worker, so it only sends; the channel closes
    // when the download future ends.
    let (tx, rx) = async_channel::unbounded::<DownloadProgress>();
    let store = cx.update(|cx| cx.global::<Services>().store.clone());
    let job = cx.update(|cx| {
        tokio_bridge::spawn(cx, async move {
            let report = move |p: DownloadProgress| {
                let _ = tx.try_send(p);
            };
            store.download_gb_addon(section, &profile, &report).await
        })
    });
    while let Ok(p) = rx.recv().await {
        let stage = GbAddonStage::Downloading {
            downloaded: p.downloaded(),
            total: p.total(),
        };
        let _ = this.update(cx, |me, cx| me.set_stage(stage, cx));
    }
    let failure = match job.await {
        Ok(Ok(download)) => Ok(download),
        Ok(Err(err)) => Err(describe_gb_fetch(&err)),
        Err(join) => Err(download_stopped(&join.to_string())),
    };
    let download = match failure {
        Ok(download) => download,
        Err(failure) => {
            failure.log("add-on download");
            return Outcome::Failed(OpError::core(titles.failed, failure.message));
        }
    };

    let chosen = match download.kept_payloads(&previous) {
        Some(kept) => kept,
        None => {
            let _ = this.update(cx, |me, cx| me.set_stage(GbAddonStage::Choosing, cx));
            match ask_payloads(&download, win, cx).await {
                Some(chosen) => chosen,
                None => {
                    // Dropping the download deletes its extracted files, which for a big
                    // pack is slow disk work that must stay off the UI thread.
                    cx.background_spawn(async move { drop(download) }).detach();
                    return Outcome::Cancelled;
                }
            }
        }
    };

    let _ = this.update(cx, |me, cx| me.set_stage(GbAddonStage::Installing, cx));
    let install = cx.update(|cx| {
        let probe = Tf2Probe::get(cx);
        run_blocking(cx, move |s: &Services| {
            s.library
                .install_gb_addon(download, &chosen, &tf2, &*probe)
                .map_err(|e| gb_install_op(&e, titles.failed))
        })
    });
    match install.await {
        Ok(entry) => Outcome::Installed(entry),
        Err(err) => Outcome::Failed(err),
    }
}

/// The map path of [`fetch_and_install`]: downloads `run.profile`'s maps, asks which to install
/// only when the item holds several and the game lacks at least one, and installs them.
async fn fetch_and_install_map(
    this: &WeakEntity<GbAddonInstalls>,
    cx: &mut AsyncApp,
    run: Run,
) -> Outcome {
    let Run {
        profile,
        tf2,
        titles,
        win,
        ..
    } = run;
    let (tx, rx) = async_channel::unbounded::<DownloadProgress>();
    let store = cx.update(|cx| cx.global::<Services>().store.clone());
    let job = cx.update(|cx| {
        tokio_bridge::spawn(cx, async move {
            let report = move |p: DownloadProgress| {
                let _ = tx.try_send(p);
            };
            store.download_gb_map(&profile, &report).await
        })
    });
    while let Ok(p) = rx.recv().await {
        let stage = GbAddonStage::Downloading {
            downloaded: p.downloaded(),
            total: p.total(),
        };
        let _ = this.update(cx, |me, cx| me.set_stage(stage, cx));
    }
    let download = match job.await {
        Ok(Ok(download)) => download,
        Ok(Err(err)) => {
            let failure = describe_gb_map_fetch(&err);
            failure.log("map download");
            return Outcome::Failed(OpError::core(titles.failed, failure.message));
        }
        Err(join) => {
            let failure = download_stopped(&join.to_string());
            failure.log("map download");
            return Outcome::Failed(OpError::core(titles.failed, failure.message));
        }
    };

    let names: Vec<String> = download
        .maps()
        .iter()
        .map(|m| m.name().to_owned())
        .collect();
    let sources = map_sources(cx, &tf2, download.gb_id(), names.clone()).await;
    let serveme = sources.contains(&Some(MapSource::Serveme));
    let all_present = sources.iter().all(Option::is_some);
    // One map, or a pack the game has whole, goes straight to core: the checklist would offer
    // nothing to choose, and core's AlreadyPresent says what the player already has.
    let chosen = if names.len() < 2 || all_present {
        names
    } else {
        let _ = this.update(cx, |me, cx| me.set_stage(GbAddonStage::Choosing, cx));
        match ask_maps(&download, &sources, win, cx).await {
            Some(chosen) => chosen,
            None => {
                // The scratch dir can hold hundreds of megabytes; deleting it stays off the UI thread.
                cx.background_spawn(async move { drop(download) }).detach();
                return Outcome::Cancelled;
            }
        }
    };

    let skipped = download
        .maps()
        .iter()
        .any(|m| m.skipped() > 0 && chosen.iter().any(|c| c == m.name()));
    let _ = this.update(cx, |me, cx| me.set_stage(GbAddonStage::Installing, cx));
    let install = cx.update(|cx| {
        let probe = Tf2Probe::get(cx);
        run_blocking(cx, move |s: &Services| {
            // An update refuses while TF2 runs; a first install goes ahead and asks the probe
            // afterwards whether the game needs a restart to see the new folder.
            let written = if titles.update {
                s.library
                    .update_gb_map(download, &chosen, &tf2, &*probe)
                    .map(|entry| (entry, false))
            } else {
                s.library
                    .install_gb_map(download, &chosen, &tf2, &*probe)
                    .map(|entry| (entry, probe()))
            };
            written.map_err(|e| {
                // Only here is it known whether one of the maps came from serveme.tf.
                if let GbMapInstallError::AlreadyPresent { names } = &e {
                    LocalFailure::new(already_have(names, serveme), e.to_string())
                        .into_op(titles.failed)
                } else {
                    gb_map_install_op(&e, titles.failed)
                }
            })
        })
    });
    match install.await {
        Ok((entry, restart)) => Outcome::MapInstalled {
            entry,
            restart,
            skipped,
        },
        Err(err) => Outcome::Failed(err),
    }
}

/// Where the game already has each of `names`, skipping item `gb_id`'s own folder, read on a
/// pool thread. A map whose presence can't be read counts as absent, so core decides.
async fn map_sources(
    cx: &mut AsyncApp,
    tf2: &Tf2Install,
    gb_id: GbId,
    names: Vec<String>,
) -> Vec<Option<MapSource>> {
    let tf2 = tf2.clone();
    let count = names.len();
    let job = cx.update(|cx| {
        run_blocking(cx, move |s: &Services| {
            Ok(names
                .iter()
                .map(|name| {
                    s.library
                        .map_presence(&tf2, name, Some(gb_id))
                        .unwrap_or_else(|e| {
                            tracing::warn!("couldn't tell whether the game has {name}: {e}");
                            None
                        })
                })
                .collect())
        })
    });
    job.await.unwrap_or_else(|_| vec![None; count])
}

/// Asks in `win` which of `download`'s maps to install, showing the ones in `sources` the
/// game already has as disabled. None when the player backs out or the dialog goes away.
async fn ask_maps(
    download: &GbMapDownload,
    sources: &[Option<MapSource>],
    win: AnyWindowHandle,
    cx: &mut AsyncApp,
) -> Option<Vec<String>> {
    let items = download
        .maps()
        .iter()
        .zip(sources)
        .map(|(m, source)| ChecklistItem {
            name: m.name().to_owned(),
            label: m.name().to_owned(),
            present: source.is_some(),
        })
        .collect();
    // Only maps the player can keep count: a present map is never installed.
    let skipped = download
        .maps()
        .iter()
        .zip(sources)
        .any(|(m, source)| source.is_none() && m.skipped() > 0);
    let name = download.name().to_owned();
    // As in `ask_payloads`, the entity's handle is dropped before waiting.
    let answer = win
        .update(cx, |_, window, cx| {
            open_map_checklist(&name, items, skipped, window, cx).1
        })
        .ok()?;
    answer.recv().await.ok().flatten()
}

/// Asks in `win` which of `download`'s payloads to install. None when the player backs out,
/// the dialog goes away or `win` is closed.
async fn ask_payloads(
    download: &GbAddonDownload,
    win: AnyWindowHandle,
    cx: &mut AsyncApp,
) -> Option<Vec<String>> {
    let items = download
        .payloads()
        .iter()
        .map(|p| ChecklistItem {
            name: p.name().to_owned(),
            label: p.label().to_owned(),
            present: false,
        })
        .collect();
    let name = download.name().to_owned();
    // The checklist entity holds its own sender, so its handle is dropped before waiting:
    // a dialog that goes away without answering then closes the channel instead of hanging.
    let answer = win
        .update(cx, |_, window, cx| {
            open_payload_checklist(&name, items, window, cx).1
        })
        .ok()?;
    answer.recv().await.ok().flatten()
}

/// Why `profile`'s newest file can't be installed through `store`, in player words; None
/// when it can. These are core's own refusals before downloading, with the store's cap.
pub fn install_blocker(store: &StoreClient, profile: &AddonProfile) -> Option<String> {
    store
        .gb_addon_refusal(profile)
        .map(|err| describe_gb_fetch(&err).message)
}

/// `install_blocker` for a map: core's refusals judged against the map size cap.
pub fn map_install_blocker(store: &StoreClient, profile: &AddonProfile) -> Option<String> {
    store
        .gb_map_refusal(profile)
        .map(|err| describe_gb_map_fetch(&err).message)
}
