//! Writes v5's activity-log rows. A failed append is a diagnostics `warn!`, never an error the
//! operation reports, since the log is a record of work and not part of it.

use gpui_kit::App;
use gpui_kit::AppContext as _;
use tf2tools_core::{LOG_KEEP, LogLevel, NewLogEntry, StoreItemId, StoreKind};

use crate::i18n::{plural, tr};
use crate::services::Services;
use crate::store_download::{DownloadEvent, StoreDownloads};
use crate::sync::{SyncEvent, SyncSummary, sync_hub};

/// Appends `entry` now (call inside a `run_blocking` job); a failure is a `warn!`, never an error.
pub fn write(services: &Services, entry: &NewLogEntry) {
    if let Err(err) = services.activity.append(entry) {
        tracing::warn!(%err, "could not append an activity log row");
    }
}

/// Appends `entry` on the background executor; without a `Services` global it warns and drops it.
pub fn record(cx: &App, entry: NewLogEntry) {
    let Some(services) = cx.try_global::<Services>().cloned() else {
        tracing::warn!("no services installed; dropping an activity log row");
        return;
    };
    cx.background_spawn(async move { write(&services, &entry) })
        .detach();
}

/// After the first frame: appends v5's startup row, then trims to `LOG_KEEP`, on the background
/// executor (detached). Either failure is a `warn!`.
pub fn startup(cx: &App) {
    let Some(services) = cx.try_global::<Services>().cloned() else {
        tracing::warn!("no services installed; skipping the startup log row");
        return;
    };
    cx.background_spawn(async move {
        // The database path is developer detail, so it goes to tracing, not the player's log.
        tracing::info!(database = %services.data.db_path().display(), "TF2Tools started");
        let message = tr!("activity_log.row.started");
        let entry = NewLogEntry::new(LogLevel::Info, "system", "startup", message);
        write(&services, &entry);
        // Trimming after the append keeps the table at exactly the cap, newest row included.
        if let Err(err) = services.activity.trim(LOG_KEEP) {
            tracing::warn!(%err, "could not trim the activity log");
        }
    })
    .detach();
}

/// v5's row for a finished sync, or None when it was skipped as fresh.
pub fn sync_entry(kind: StoreKind, summary: SyncSummary) -> Option<NewLogEntry> {
    if summary.fresh {
        return None;
    }
    // Every kind counts the rows its store holds afterwards, the figure Settings shows as
    // cached; a walk fetches some items twice, so its fetched count runs higher.
    let rows = summary.rows;
    let (category, message) = match kind {
        StoreKind::GameBananaHuds => ("hud_store", plural("activity_log.row.synced.huds", rows)),
        StoreKind::Sounds => (
            "sound_store",
            plural("activity_log.row.synced.sounds", rows),
        ),
        StoreKind::Crosshairs => (
            "crosshair_store",
            plural("activity_log.row.synced.crosshairs", rows),
        ),
        StoreKind::Addons => (
            "addon_store",
            plural("activity_log.row.synced.addons", rows),
        ),
        StoreKind::CuratedHuds | _ => ("store", plural("activity_log.row.synced.curated", rows)),
    };
    Some(NewLogEntry::new(LogLevel::Info, category, "sync", message))
}

/// v5's row for a finished or failed store download.
pub fn download_entry(event: &DownloadEvent) -> NewLogEntry {
    let (target, failure) = match event {
        DownloadEvent::Finished { target } => (target, None),
        DownloadEvent::Failed { target, message } => (target, Some(message)),
    };
    let name = &target.name;
    let id = match &target.item {
        StoreItemId::GameBanana(id) => id.to_string(),
        StoreItemId::Curated(id) => id.to_string(),
        StoreItemId::Addon(asset) => asset.as_str().to_owned(),
        _ => name.clone(),
    };
    // GameBanana kinds name the failed item by its id and add it to a finished row's details.
    let name = name.as_str();
    let id = id.as_str();
    let (category, done, failed, gb) = match target.kind {
        StoreKind::GameBananaHuds => (
            "hud_store",
            tr!("activity_log.row.downloaded.gb_hud", name = name),
            tr!("activity_log.row.failed.gb_hud", id = id),
            true,
        ),
        StoreKind::Sounds => (
            "sound_store",
            tr!("activity_log.row.downloaded.sound", name = name),
            tr!("activity_log.row.failed.sound", id = id),
            true,
        ),
        StoreKind::Crosshairs => (
            "crosshair_store",
            tr!("activity_log.row.downloaded.crosshair", name = name),
            tr!("activity_log.row.failed.crosshair", id = id),
            true,
        ),
        StoreKind::Addons => (
            "addon_store",
            tr!("activity_log.row.downloaded.addon", name = name),
            tr!("activity_log.row.failed.addon", name = name),
            false,
        ),
        StoreKind::CuratedHuds | _ => (
            "store",
            tr!("activity_log.row.downloaded.hud", name = name),
            tr!("activity_log.row.failed.hud", name = name),
            false,
        ),
    };
    match failure {
        Some(message) => NewLogEntry::new(LogLevel::Error, category, "download", failed)
            .with_details(message.clone()),
        None if gb => NewLogEntry::new(LogLevel::Info, category, "download", done)
            .with_details(tr!("activity_log.row.gamebanana_id", id = id)),
        None => NewLogEntry::new(LogLevel::Info, category, "download", done),
    }
}

/// Subscribes (detached) to the app's `SyncHub` and `StoreDownloads`, whichever exist, and
/// `record`s a row for each `SyncEvent::Finished` (reading `SyncHub::last`) and `DownloadEvent`.
pub fn watch_stores(cx: &mut App) {
    if let Some(hub) = sync_hub(cx) {
        cx.subscribe(&hub, |hub, event: &SyncEvent, cx| {
            // The hub stores the summary before it emits, so `last` is this run's.
            if let SyncEvent::Finished { kind } = event
                && let Some(entry) = hub.read(cx).last(*kind).and_then(|s| sync_entry(*kind, s))
            {
                record(cx, entry);
            }
        })
        .detach();
    }
    if let Some(downloads) = StoreDownloads::global(cx) {
        cx.subscribe(&downloads, |_, event: &DownloadEvent, cx| {
            record(cx, download_entry(event));
        })
        .detach();
    }
}
