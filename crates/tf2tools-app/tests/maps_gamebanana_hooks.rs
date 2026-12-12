//! The GameBanana maps tab's hooks for a grid drawn elsewhere: its count, paging and the
//! pointer's hold on a sync's re-reads.

use crate::support;
use crate::support::maps::{
    fake_maps_sync, maps_shell, maps_shell_found, open_gamebanana, open_maps, seed_many_maps,
    seed_map_library, seed_maps, shown,
};

use gpui_kit::{Entity, TestAppContext};
use tf2tools_app::ids;
use tf2tools_app::pages::maps::gb_tab::GbMapsTab;
use tf2tools_app::store_grid::SEARCH_DEBOUNCE;
use tf2tools_app::sync::SyncSummary;
use tf2tools_core::{GbId, GbMapShow};

fn wait(
    cx: &mut TestAppContext,
    what: &str,
    tab: &Entity<GbMapsTab>,
    done: impl Fn(&GbMapsTab) -> bool,
) {
    support::wait_real(cx, what, |cx| cx.update(|cx| done(tab.read(cx))));
}

fn add_map_13(env: &support::Env) {
    support::sql(env)
        .execute(
            "INSERT INTO store_gb_maps (gb_id, name, author, date_added, download_rank,
                profile_url, fetched_at)
             VALUES (13, 'pl_new', 'kai', 600, 4, 'https://gamebanana.com/mods/13', 'x')",
            [],
        )
        .unwrap();
}

#[gpui_kit::test]
fn the_tab_counts_what_its_query_lists(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    let tab = open_gamebanana(cx, &s, &page);
    wait(cx, "the count", &tab, |t| t.shown() == Some(3));
    let before = cx.update(|cx| tab.read(cx).generation());
    cx.update(|cx| tab.update(cx, |t, cx| t.search_typed("vex".into(), cx)));
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    wait(cx, "the new query", &tab, |t| t.search() == "vex");
    // The old query's 3 must be gone the moment the new query starts, not when its count lands.
    let early = cx.update(|cx| tab.read(cx).shown());
    assert!(matches!(early, None | Some(2)), "stale count {early:?}");
    wait(cx, "the search's count", &tab, |t| {
        t.is_loaded() && t.shown() == Some(2)
    });
    assert_eq!(shown(cx, &tab), [10, 12]);
    assert!(cx.update(|cx| tab.read(cx).generation()) > before);
}

#[gpui_kit::test]
fn load_more_pages_to_the_end_and_then_reads_nothing(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    seed_many_maps(&env, 127);
    let page = open_maps(cx, &s);
    let tab = open_gamebanana(cx, &s, &page);
    wait(cx, "the count", &tab, |t| t.shown() == Some(130));
    assert_eq!(cx.update(|cx| tab.read(cx).cards().len()), 60);
    for expected in [120, 130] {
        cx.update(|cx| tab.update(cx, |t, cx| t.load_more(cx)));
        wait(cx, "the next page", &tab, |t| t.cards().len() == expected);
    }
    assert!(
        !cx.update(|cx| tab.read(cx).is_end()),
        "only an empty page ends the feed"
    );
    cx.update(|cx| tab.update(cx, |t, cx| t.load_more(cx)));
    wait(cx, "the empty last page", &tab, |t| t.is_end());
    cx.update(|cx| tab.update(cx, |t, cx| t.load_more(cx)));
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| tab.read(cx).cards().len()), 130);
}

#[gpui_kit::test]
fn the_pointer_over_the_cards_holds_a_syncs_re_reads_until_it_leaves(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    let (sync, runs) = fake_maps_sync(cx);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    let tab = open_gamebanana(cx, &s, &page);
    cx.update(|cx| tab.update(cx, |t, cx| t.set_pointer_over(true, cx)));
    assert!(cx.update(|cx| sync.update(cx, |s, cx| s.start(false, cx))));
    cx.run_until_parked();
    let run = runs.try_recv().unwrap();
    add_map_13(&env);
    run.report(1, 4);
    // Well past the throttle's interval: nothing re-reads while the pointer is on the cards.
    for _ in 0..15 {
        support::next_repaint(cx);
    }
    assert_eq!(cx.update(|cx| tab.read(cx).requeries()), 0);
    cx.update(|cx| tab.update(cx, |t, cx| t.set_pointer_over(false, cx)));
    support::wait_hub(cx, "the owed re-read", |cx| {
        cx.update(|cx| tab.read(cx).requeries() == 1)
    });
    assert_eq!(shown(cx, &tab), [10, 11, 12, 13]);
    run.finish(Ok(SyncSummary::default()));
}

#[gpui_kit::test]
fn an_empty_tab_fills_under_the_pointer(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    let (sync, runs) = fake_maps_sync(cx);
    let page = open_maps(cx, &s);
    let tab = open_gamebanana(cx, &s, &page);
    cx.update(|cx| tab.update(cx, |t, cx| t.set_pointer_over(true, cx)));
    assert!(cx.update(|cx| sync.update(cx, |s, cx| s.start(false, cx))));
    cx.run_until_parked();
    let run = runs.try_recv().unwrap();
    add_map_13(&env);
    run.report(1, 1);
    support::wait_hub(cx, "the first rows", |cx| {
        cx.update(|cx| !tab.read(cx).cards().is_empty())
    });
    run.finish(Ok(SyncSummary::default()));
}

#[gpui_kit::test]
fn the_installed_view_relists_after_a_removal_under_the_pointer(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell_found(cx, &env, &server);
    seed_maps(&env);
    seed_map_library(&env);
    let page = open_maps(cx, &s);
    let tab = open_gamebanana(cx, &s, &page);
    support::click_id(cx, s.win, ids::MAPS_GB_SHOW);
    support::click_id(
        cx,
        s.win,
        ids::select_option(ids::MAPS_GB_SHOW, "Installed"),
    );
    support::wait_real(cx, "the library", |cx| shown(cx, &tab).contains(&99));
    assert_eq!(cx.update(|cx| tab.read(cx).show()), GbMapShow::Installed);
    cx.update(|cx| tab.update(cx, |t, cx| t.set_pointer_over(true, cx)));
    let before = cx.update(|cx| tab.read(cx).requeries());
    // The player's own removal relists at once; only a sync's re-reads wait for the pointer.
    support::click_id(cx, s.win, ids::addon_gb_card("maps", GbId::new(99)));
    support::wait_real(cx, "Remove", |cx| {
        support::present(cx, s.win, ids::ADDON_DETAIL_REMOVE)
    });
    support::click_id(cx, s.win, ids::ADDON_DETAIL_REMOVE);
    support::wait_real(cx, "the confirm", |cx| {
        support::present(cx, s.win, ids::CONFIRM_DIALOG)
    });
    support::click_id(cx, s.win, ids::CONFIRM_OK);
    support::wait_real(cx, "the card gone", |cx| shown(cx, &tab) == [10, 11, 12]);
    assert!(cx.update(|cx| tab.read(cx).requeries()) > before);
}
