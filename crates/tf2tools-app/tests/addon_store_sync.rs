//! The GameBanana add-ons while the add-ons sync runs, fails and commits pages.

use crate::support;
use crate::support::addons::{
    fake_addons_sync, mark_synced, open_section, seed_gb_addons, shown, sql, window,
};

use gpui_kit::{Entity, TestAppContext};
use tf2tools_app::addons_sync::AddonsSync;
use tf2tools_app::i18n::Phrase;
use tf2tools_app::ids;
use tf2tools_app::sync::SyncSummary;
use tf2tools_app::sync_messages::SyncFailure;

const DONE: SyncSummary = SyncSummary {
    fresh: false,
    fetched: 3,
    rows: 3,
};

fn start(cx: &mut TestAppContext, sync: &Entity<AddonsSync>) {
    let started = cx.update(|cx| sync.update(cx, |s, cx| s.start(false, cx)));
    assert!(started, "an idle sync starts");
    cx.run_until_parked();
}

#[gpui_kit::test]
fn an_unsynced_section_offers_a_sync_and_shows_the_banner_while_it_runs(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |_| {});
    let (_sync, runs) = fake_addons_sync(cx);
    let _tab = open_section(cx, &w, "skins");
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_EMPTY).as_deref(),
        Some("This list hasn't been loaded yet.")
    );
    support::click_id(cx, w.win, ids::ADDON_SYNC);
    cx.run_until_parked();
    let run = runs.try_recv().expect("Sync starts a run");
    assert!(!run.force);
    run.report(10, 20170);
    support::next_repaint(cx);
    support::settle(cx, w.win);
    assert_eq!(
        support::label_of(cx, w.win, ids::SYNC_BANNER).as_deref(),
        Some("Updating the add-on list from GameBanana...")
    );
    assert!(!support::present(cx, w.win, ids::ADDON_EMPTY));
    support::assert_banner_over_search(cx, w.win, ids::ADDON_SEARCH);
    run.finish(Ok(DONE));
    support::wait_hub(cx, "the banner to go", |cx| {
        support::settle(cx, w.win);
        !support::present(cx, w.win, ids::SYNC_BANNER)
    });
}

#[gpui_kit::test]
fn a_committed_page_reloads_the_cards(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |env| {
        seed_gb_addons(env, &[(1, "textures", None, 1)]);
        mark_synced(env, &["textures"]);
    });
    let (sync, runs) = fake_addons_sync(cx);
    let tab = open_section(cx, &w, "textures");
    start(cx, &sync);
    let run = runs.try_recv().unwrap();
    sql(
        &env,
        "UPDATE store_gb_addons SET download_rank = 2 WHERE gb_id = 1",
    );
    seed_gb_addons(&env, &[(9, "textures", None, 1)]);
    run.report(50, 600);
    support::wait_hub(cx, "the new top add-on", |cx| shown(cx, &tab) == [9, 1]);
    assert!(
        cx.update(|cx| tab.read(cx).requeries()) >= 1,
        "a re-read ran"
    );
    run.finish(Ok(DONE));
}

#[gpui_kit::test]
fn the_pointer_over_the_cards_holds_a_re_read_until_it_leaves(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |env| {
        seed_gb_addons(env, &[(1, "textures", None, 1)]);
        mark_synced(env, &["textures"]);
    });
    let (sync, runs) = fake_addons_sync(cx);
    let tab = open_section(cx, &w, "textures");
    cx.update(|cx| tab.update(cx, |t, cx| t.set_pointer_over(true, cx)));
    start(cx, &sync);
    let run = runs.try_recv().unwrap();
    seed_gb_addons(&env, &[(9, "textures", None, 0)]);
    run.report(50, 600);
    for _ in 0..5 {
        support::next_repaint(cx);
    }
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(3));
    cx.run_until_parked();
    assert_eq!(shown(cx, &tab), [1], "no card moves under the pointer");
    cx.update(|cx| tab.update(cx, |t, cx| t.set_pointer_over(false, cx)));
    support::wait_hub(cx, "the owed re-read", |cx| shown(cx, &tab) == [9, 1]);
    run.finish(Ok(DONE));
}

#[gpui_kit::test]
fn a_hidden_tab_re_reads_once_when_shown(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |env| {
        seed_gb_addons(env, &[(1, "textures", None, 1)]);
        mark_synced(env, &["textures"]);
    });
    let (sync, runs) = fake_addons_sync(cx);
    let tab = open_section(cx, &w, "textures");
    cx.update(|cx| tab.update(cx, |t, cx| t.set_hidden(true, cx)));
    start(cx, &sync);
    let run = runs.try_recv().unwrap();
    seed_gb_addons(&env, &[(9, "textures", None, 0)]);
    run.report(50, 600);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(3));
    cx.run_until_parked();
    assert_eq!(shown(cx, &tab), [1]);
    cx.update(|cx| tab.update(cx, |t, cx| t.set_hidden(false, cx)));
    support::wait_hub(cx, "the owed re-read", |cx| shown(cx, &tab) == [9, 1]);
    run.finish(Ok(DONE));
}

#[gpui_kit::test]
fn a_tab_hidden_under_the_pointer_re_reads_when_shown(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |env| {
        seed_gb_addons(env, &[(1, "textures", None, 1)]);
        mark_synced(env, &["textures"]);
    });
    let (sync, runs) = fake_addons_sync(cx);
    let tab = open_section(cx, &w, "textures");
    cx.update(|cx| tab.update(cx, |t, cx| t.set_pointer_over(true, cx)));
    cx.update(|cx| tab.update(cx, |t, cx| t.set_hidden(true, cx)));
    start(cx, &sync);
    let run = runs.try_recv().unwrap();
    seed_gb_addons(&env, &[(9, "textures", None, 0)]);
    run.report(50, 600);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(3));
    cx.run_until_parked();
    assert_eq!(shown(cx, &tab), [1]);
    cx.update(|cx| tab.update(cx, |t, cx| t.set_hidden(false, cx)));
    support::wait_hub(cx, "the owed re-read", |cx| shown(cx, &tab) == [9, 1]);
    run.finish(Ok(DONE));
}

#[gpui_kit::test]
fn a_finished_sync_replaces_not_synced_with_the_rows(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |_| {});
    let (sync, runs) = fake_addons_sync(cx);
    let tab = open_section(cx, &w, "skins");
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_EMPTY).as_deref(),
        Some("This list hasn't been loaded yet.")
    );
    start(cx, &sync);
    let run = runs.try_recv().unwrap();
    seed_gb_addons(&env, &[(4, "skins", None, 1)]);
    mark_synced(&env, &["skins"]);
    run.finish(Ok(DONE));
    support::wait_hub(cx, "the synced rows", |cx| shown(cx, &tab) == [4]);
    support::settle(cx, w.win);
    assert!(
        !support::present(cx, w.win, ids::ADDON_EMPTY),
        "the empty state goes"
    );
}

#[gpui_kit::test]
fn a_failed_sync_shows_why_on_the_tab_and_retry_runs_again(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |_| {});
    let (sync, runs) = fake_addons_sync(cx);
    let _tab = open_section(cx, &w, "skins");
    support::click_id(cx, w.win, ids::ADDON_SYNC);
    cx.run_until_parked();
    runs.try_recv()
        .expect("Sync starts a run")
        .finish(Err(SyncFailure::new(
            Phrase::new(|| "GameBanana did not answer".into()),
            "connection refused",
        )));
    support::wait_hub(cx, "the failure on the tab", |cx| {
        support::label_of(cx, w.win, ids::ADDON_SYNC_ERROR).as_deref()
            == Some("GameBanana did not answer")
    });
    assert!(
        !support::present(cx, w.win, ids::ADDON_EMPTY),
        "the error replaces the not loaded line"
    );
    support::click_id(cx, w.win, ids::ADDON_SYNC_RETRY);
    cx.run_until_parked();
    runs.try_recv().expect("Retry starts another run");
    assert!(cx.update(|cx| sync.read(cx).is_running()));
}
