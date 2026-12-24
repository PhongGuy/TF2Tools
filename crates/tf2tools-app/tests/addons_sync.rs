//! The app-wide GameBanana add-ons sync: one run at a time, its progress, failure and banner text.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::{Entity, TestAppContext};
use tf2tools_app::addons_sync::{AddonsSync, AddonsSyncEvent, addons_sync};
use tf2tools_app::sync::{SyncSummary, SyncTick};
use tf2tools_app::widgets::sync_banner::addons_banner_text;

use crate::support;
use crate::support::addons::fake_addons_sync;

const SUMMARY: SyncSummary = SyncSummary {
    fresh: false,
    fetched: 25000,
    rows: 25000,
};

fn start(cx: &mut TestAppContext, sync: &Entity<AddonsSync>, force: bool) -> bool {
    cx.update(|cx| sync.update(cx, |s, cx| s.start(force, cx)))
}

fn read<R>(
    cx: &mut TestAppContext,
    sync: &Entity<AddonsSync>,
    f: impl FnOnce(&AddonsSync) -> R,
) -> R {
    cx.update(|cx| f(sync.read(cx)))
}

#[gpui_kit::test]
fn install_makes_it_the_apps_and_a_second_start_is_ignored(cx: &mut TestAppContext) {
    let (sync, runs) = fake_addons_sync(cx);
    assert!(cx.update(|cx| addons_sync(cx)).is_some());
    assert!(start(cx, &sync, false));
    assert!(!start(cx, &sync, true));
    cx.run_until_parked();
    assert!(!runs.try_recv().expect("one run").force);
    assert!(runs.try_recv().is_err());
}

#[gpui_kit::test]
fn progress_shows_while_running_and_a_finish_keeps_the_summary(cx: &mut TestAppContext) {
    let (sync, runs) = fake_addons_sync(cx);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&seen);
    cx.update(|cx| {
        cx.subscribe(&sync, move |_, ev: &AddonsSyncEvent, _| {
            sink.borrow_mut().push(ev.clone())
        })
        .detach()
    });
    start(cx, &sync, false);
    let run = runs.try_recv().unwrap();
    run.report(50, 20170);
    support::next_repaint(cx);
    assert_eq!(
        read(cx, &sync, |s| s.progress()),
        Some(SyncTick {
            fetched: 50,
            total: 20170,
            part: None,
        })
    );
    run.finish(Ok(SUMMARY));
    support::wait_hub(cx, "the finish", |cx| !read(cx, &sync, |s| s.is_running()));
    assert_eq!(read(cx, &sync, |s| s.last()), Some(SUMMARY));
    assert_eq!(*seen.borrow(), vec![AddonsSyncEvent::Finished]);
}

#[gpui_kit::test]
fn a_failure_stays_through_a_retry_until_a_run_succeeds(cx: &mut TestAppContext) {
    let (sync, runs) = fake_addons_sync(cx);
    let offline = support::offline_failure();
    start(cx, &sync, false);
    runs.try_recv().unwrap().finish(Err(offline.clone()));
    support::wait_hub(cx, "the failure", |cx| !read(cx, &sync, |s| s.is_running()));
    let error = |cx: &mut TestAppContext| read(cx, &sync, |s| s.error().map(|t| t.to_string()));
    assert_eq!(error(cx), Some(offline.message.text().to_string()));
    assert!(start(cx, &sync, false));
    assert_eq!(error(cx), Some(offline.message.text().to_string()));
    cx.run_until_parked();
    runs.try_recv().unwrap().finish(Ok(SUMMARY));
    support::wait_hub(cx, "the retry", |cx| !read(cx, &sync, |s| s.is_running()));
    assert_eq!(error(cx), None);
}

#[test]
fn the_banner_names_add_ons() {
    assert_eq!(
        addons_banner_text(false),
        "Updating the add-on list from GameBanana..."
    );
    assert_eq!(
        addons_banner_text(true),
        "Updating the add-on list from GameBanana... Not all items loaded yet."
    );
}
