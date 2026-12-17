//! Saving a demos.tf demo to a file the player picks, shared by every page with a Download
//! demo button, and showing that file again from any of them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui_kit::{App, Context, Global, Window};
use tf2tools_core::{DemoSummary, DemosError};

use crate::i18n::tr;
use crate::pages::logs_tf::text::{
    demo_down, demo_download_failed, demo_downloaded, demo_file_name, demo_percent, demo_reason,
};
use crate::picker::PickKind;
use crate::services::Services;
use crate::shell::toast::{ToastKind, toast};
use crate::tokio_bridge;

// Where this session saved each demos.tf demo, by demo id, so every page listing that demo
// offers Show file. A restart forgets them.
#[derive(Default)]
struct SavedDemos(HashMap<u64, PathBuf>);

impl Global for SavedDemos {}

/// The file this session saved demos.tf demo `demo_id` to, if any.
pub(crate) fn saved_demo(demo_id: u64, cx: &App) -> Option<&Path> {
    let saved = cx.try_global::<SavedDemos>()?;
    saved.0.get(&demo_id).map(PathBuf::as_path)
}

/// Shows demo `demo_id`'s saved file in the file manager. A file moved or deleted since is
/// forgotten with a toast, so its rows go back to offering Download alone.
pub(crate) fn show_saved_demo<T: 'static>(demo_id: u64, window: &mut Window, cx: &mut Context<T>) {
    let Some(path) = saved_demo(demo_id, cx).map(Path::to_owned) else {
        return;
    };
    if path.is_file() {
        cx.global::<Services>().picker.reveal(&path, cx);
        return;
    }
    cx.default_global::<SavedDemos>().0.remove(&demo_id);
    let name = file_name(&path);
    toast(
        window,
        cx,
        ToastKind::Warning,
        tr!("demos_tf.file_gone"),
        name,
    );
    cx.notify();
}

// The name a toast gives a saved demo: its file name, without the folder.
fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// Asks where to save `demo`, then downloads it straight to that file on tokio, tracking
/// progress under `key` in the map `in_flight` returns. Cancel is quiet; the end is a toast,
/// a saved file is kept for Show file, and `gone` hears of a demo demos.tf no longer has.
pub(crate) fn save_demo<T: 'static>(
    demo: DemoSummary,
    key: u64,
    in_flight: fn(&mut T) -> &mut HashMap<u64, Option<u8>>,
    gone: fn(&mut T, u64),
    window: &mut Window,
    cx: &mut Context<T>,
) {
    let demo_id = demo.id();
    let suggested = demo_file_name(demo.name(), demo_id, demo.time());
    let picking = cx
        .global::<Services>()
        .picker
        .save_to(PickKind::Demo, &suggested, cx);
    cx.spawn_in(window, async move |page, cx| {
        let Some(path) = picking.await else {
            return;
        };
        let dest = path.clone();
        // A second click while the dialog was up may already have started this demo.
        let started = page.update(cx, |page, cx| {
            if in_flight(page).contains_key(&key) {
                return None;
            }
            in_flight(page).insert(key, None);
            cx.notify();
            if !tokio_bridge::is_running(cx) {
                tokio_bridge::init(cx);
            }
            let (tx, rx) = tokio::sync::watch::channel(None::<u8>);
            let services = cx.global::<Services>();
            let client = services.demos.clone();
            // Only a changed whole percent crosses to the page, so the UI wakes at most 100 times.
            let job = tokio_bridge::spawn(cx, async move {
                let report = move |done, total| {
                    tx.send_if_modified(|shown| {
                        let percent = demo_percent(done, total);
                        let changed = *shown != percent;
                        *shown = percent;
                        changed
                    });
                };
                client.download_demo(&demo, &dest, &report).await
            });
            Some((rx, job))
        });
        let Ok(Some((mut rx, job))) = started else {
            return;
        };
        while rx.changed().await.is_ok() {
            let percent = *rx.borrow_and_update();
            let _ = page.update(cx, |page, cx| {
                in_flight(page).insert(key, percent);
                cx.notify();
            });
        }
        let joined = job.await;
        let _ = page.update_in(cx, |page, window, cx| {
            in_flight(page).remove(&key);
            cx.notify();
            let why = match joined {
                Ok(Ok(())) => {
                    cx.default_global::<SavedDemos>()
                        .0
                        .insert(demo_id, path.clone());
                    toast(
                        window,
                        cx,
                        ToastKind::Success,
                        demo_downloaded(),
                        file_name(&path),
                    );
                    return;
                }
                Ok(Err(error)) => {
                    tracing::warn!(%error, key, "saving a demo failed");
                    if matches!(error, DemosError::Gone) {
                        gone(page, key);
                    }
                    demo_reason(&error)
                }
                Err(error) => {
                    tracing::warn!(%error, key, "the demo save stopped");
                    demo_down()
                }
            };
            toast(window, cx, ToastKind::Error, demo_download_failed(), why);
        });
    })
    .detach();
}
