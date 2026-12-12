//! The Maps page's All source: serveme.tf's rows by most played, then GameBanana's synced
//! maps, in one list under one search.

use crate::support;
use crate::support::maps::{
    fake_maps_sync, maps_shell, maps_shell_found, open_all, open_maps, seed_many_maps, seed_maps,
    shown,
};

use gpui_kit::{AnyWindowHandle, Entity, ListOffset, TestAppContext, px};
use tf2tools_app::ids;
use tf2tools_app::pages::maps::MapsPage;
use tf2tools_app::pages::maps::gb_tab::GbMapsTab;
use tf2tools_app::shell::route::Page;
use tf2tools_app::store_grid::SEARCH_DEBOUNCE;
use tf2tools_app::sync::SyncSummary;
use tf2tools_app::widgets::sectioned_grid::SectionRow;
use tf2tools_core::GbId;

const STORE: Page = Page::Maps;
const MOST_PLAYED: [&str; 5] = [
    "123_okwtfisthis",
    "1cp_cage",
    "ze_gris_skial_5",
    "1Bathrooms",
    "1cp_afkd",
];

fn count(cx: &mut TestAppContext, win: AnyWindowHandle, source: &str) -> Option<String> {
    support::label_of(cx, win, ids::store_section_count(STORE, source))
}

fn names(cx: &mut TestAppContext, page: &Entity<MapsPage>) -> Vec<String> {
    cx.update(|cx| page.read(cx).all_names())
}

fn to_end(cx: &mut TestAppContext, s: &support::ShellWindow, page: &Entity<MapsPage>) {
    let (state, rows) = cx.update(|cx| {
        let all = page.read(cx).all().expect("All");
        (all.grid().list_state().clone(), all.grid().rows().len())
    });
    state.scroll_to(ListOffset {
        item_ix: rows - 1,
        offset_in_item: px(0.),
    });
    support::settle(cx, s.win);
}

#[gpui_kit::test]
fn all_shows_serveme_by_most_played_then_gamebanana_with_counts(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    let tab = open_all(cx, &s, &page);
    assert_eq!(
        support::label_of(cx, s.win, ids::store_section(STORE, "serveme")).as_deref(),
        Some("serveme.tf")
    );
    assert_eq!(
        support::label_of(cx, s.win, ids::store_section(STORE, "gamebanana")).as_deref(),
        Some("GameBanana")
    );
    assert_eq!(count(cx, s.win, "serveme").as_deref(), Some("5"));
    assert_eq!(count(cx, s.win, "gamebanana").as_deref(), Some("3"));
    assert_eq!(names(cx, &page), MOST_PLAYED);
    assert_eq!(
        cx.update(|cx| page.read(cx).shown_names().len()),
        5,
        "the serveme.tf source keeps its own list"
    );
    let rows = cx.update(|cx| page.read(cx).all().unwrap().grid().rows());
    assert_eq!(rows[0], SectionRow::Header { section: 0 });
    assert_eq!(
        rows[1],
        SectionRow::Table {
            section: 0,
            index: 0
        }
    );
    assert_eq!(rows[6], SectionRow::Header { section: 1 });
    assert!(matches!(rows[7], SectionRow::Cards { section: 1, .. }));
    assert!(support::present(cx, s.win, ids::MAPS_COLUMNS));
    let title = support::bounds_of(cx, s.win, ids::store_section(STORE, "serveme")).unwrap();
    let top = support::bounds_of(cx, s.win, ids::map_row("123_okwtfisthis")).unwrap();
    let last = support::bounds_of(cx, s.win, ids::map_row("1cp_afkd")).unwrap();
    assert!(title.origin.y < top.origin.y && top.origin.y < last.origin.y);
    assert!(support::present(cx, s.win, ids::MAPS_NO_TF2));
    assert!(support::disabled_of(
        cx,
        s.win,
        ids::map_download("1cp_cage")
    ));
    to_end(cx, &s, &page);
    assert!(support::present(
        cx,
        s.win,
        ids::addon_gb_card("maps", GbId::new(10))
    ));
    assert_eq!(shown(cx, &tab), [10, 11, 12]);
    assert_eq!(server.requests_where(|p| p.starts_with("/apiv11")), 0);
}

#[gpui_kit::test]
fn a_serveme_row_in_all_downloads_once_tf2_is_found(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell_found(cx, &env, &server);
    let page = open_maps(cx, &s);
    open_all(cx, &s, &page);
    assert!(!support::present(cx, s.win, ids::MAPS_NO_TF2));
    assert!(!support::disabled_of(
        cx,
        s.win,
        ids::map_download("1cp_cage")
    ));
}

fn empty(cx: &mut TestAppContext, win: AnyWindowHandle, source: &str) -> Option<String> {
    support::label_of(cx, win, ids::store_section_empty(STORE, source))
}

fn search(cx: &mut TestAppContext, page: &Entity<MapsPage>, tab: &Entity<GbMapsTab>, text: &str) {
    cx.update(|cx| page.update(cx, |p, cx| p.set_all_search(text.into(), cx)));
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    support::wait_real(cx, "the GameBanana search", |cx| {
        cx.update(|cx| {
            let t = tab.read(cx);
            t.search() == text && t.is_loaded() && t.shown().is_some()
        })
    });
}

#[gpui_kit::test]
fn one_search_narrows_both_sections(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    let tab = open_all(cx, &s, &page);
    search(cx, &page, &tab, "cp");
    assert_eq!(names(cx, &page), ["1cp_cage", "1cp_afkd"]);
    assert_eq!(shown(cx, &tab), [10]);
    assert_eq!(count(cx, s.win, "serveme").as_deref(), Some("2"));
    assert_eq!(count(cx, s.win, "gamebanana").as_deref(), Some("1"));
    assert!(!support::present(
        cx,
        s.win,
        ids::map_row("123_okwtfisthis")
    ));
    assert_eq!(
        cx.update(|cx| page.read(cx).shown_names().len()),
        5,
        "All's search leaves the serveme.tf source's own search alone"
    );
}

#[gpui_kit::test]
fn a_search_matching_nothing_leaves_each_header_over_its_empty_line(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    let tab = open_all(cx, &s, &page);
    search(cx, &page, &tab, "zzzq");
    assert_eq!(count(cx, s.win, "serveme").as_deref(), Some("0"));
    assert_eq!(count(cx, s.win, "gamebanana").as_deref(), Some("0"));
    assert_eq!(
        empty(cx, s.win, "serveme").as_deref(),
        Some("No maps match your search")
    );
    assert_eq!(
        empty(cx, s.win, "gamebanana").as_deref(),
        Some("No maps found")
    );
}

#[gpui_kit::test]
fn scrolling_to_the_end_pages_gamebanana_without_a_jump(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    seed_many_maps(&env, 127);
    let page = open_maps(cx, &s);
    let tab = open_all(cx, &s, &page);
    assert_eq!(count(cx, s.win, "gamebanana").as_deref(), Some("130"));
    assert_eq!(cx.update(|cx| tab.read(cx).cards().len()), 60);
    let rows_before = cx.update(|cx| page.read(cx).all().unwrap().grid().rows().len());
    to_end(cx, &s, &page);
    let last = cx.update(|cx| tab.read(cx).cards()[59].card.id);
    let watched = support::bounds_of(cx, s.win, ids::addon_gb_card("maps", last))
        .expect("the first page's last card is drawn");
    support::wait_real(cx, "the second page", |cx| {
        cx.update(|cx| tab.read(cx).cards().len() == 120)
    });
    support::settle(cx, s.win);
    assert!(cx.update(|cx| page.read(cx).all().unwrap().grid().rows().len()) > rows_before);
    assert_eq!(
        support::bounds_of(cx, s.win, ids::addon_gb_card("maps", last)),
        Some(watched)
    );
}

#[gpui_kit::test]
fn an_unsynced_gamebanana_section_offers_a_sync_beside_the_serveme_rows(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    let (_sync, runs) = fake_maps_sync(cx);
    let page = open_maps(cx, &s);
    open_all(cx, &s, &page);
    assert_eq!(
        empty(cx, s.win, "gamebanana").as_deref(),
        Some("Not synced yet")
    );
    assert!(support::present(cx, s.win, ids::map_row("1cp_cage")));
    support::click_id(cx, s.win, ids::store_section_retry(STORE, "gamebanana"));
    cx.run_until_parked();
    // Held, not dropped: a dropped run ends the sync as failed.
    let run = runs.try_recv().expect("Retry starts a maps sync");
    assert!(!run.force);
    assert_eq!(
        empty(cx, s.win, "gamebanana").as_deref(),
        Some("Maps appear here after a sync with GameBanana.")
    );
    assert!(!support::present(
        cx,
        s.win,
        ids::store_section_retry(STORE, "gamebanana")
    ));
    run.finish(Ok(SyncSummary::default()));
}

#[gpui_kit::test]
fn a_failed_sync_shows_its_message_and_retry_starts_another(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    let (sync, runs) = fake_maps_sync(cx);
    let page = open_maps(cx, &s);
    open_all(cx, &s, &page);
    assert!(cx.update(|cx| sync.update(cx, |s, cx| s.start(false, cx))));
    cx.run_until_parked();
    runs.try_recv()
        .unwrap()
        .finish(Err(support::offline_failure()));
    let message = support::offline_failure().message.text().to_string();
    support::wait_hub(cx, "the failure line", |cx| {
        empty(cx, s.win, "gamebanana") == Some(message.clone())
    });
    support::click_id(cx, s.win, ids::store_section_retry(STORE, "gamebanana"));
    cx.run_until_parked();
    let again = runs.try_recv().expect("Retry starts another run");
    assert!(!again.force);
    again.finish(Ok(SyncSummary::default()));
}

#[gpui_kit::test]
fn a_running_sync_shows_the_maps_banner_over_all(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    let (sync, runs) = fake_maps_sync(cx);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    open_all(cx, &s, &page);
    assert!(!support::present(cx, s.win, ids::SYNC_BANNER));
    assert!(cx.update(|cx| sync.update(cx, |s, cx| s.start(false, cx))));
    cx.run_until_parked();
    let run = runs.try_recv().unwrap();
    run.report(50, 6802);
    support::next_repaint(cx);
    assert_eq!(
        support::label_of(cx, s.win, ids::SYNC_BANNER).as_deref(),
        Some("Syncing maps from GameBanana... Not all items loaded yet.")
    );
    run.finish(Ok(SyncSummary::default()));
}
