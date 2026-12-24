//! The Maps page's All source: serveme.tf's rows by most played, then GameBanana's synced
//! maps, in one list under one search.

use std::sync::Arc;

use crate::support;
use crate::support::maps::{
    fake_maps_sync, maps_shell, maps_shell_found, open_all, open_maps, seed_many_maps, seed_maps,
    shown,
};

use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext, px};
use tf2tools_app::ids;
use tf2tools_app::pages::maps::MapsPage;
use tf2tools_app::pages::maps::MapsSource;
use tf2tools_app::pages::maps::gb_tab::GbMapsTab;
use tf2tools_app::remote_images::{ImageFetch, RemoteImages};
use tf2tools_app::shell::route::Page;
use tf2tools_app::store_grid::SEARCH_DEBOUNCE;
use tf2tools_app::sync::SyncSummary;
use tf2tools_app::widgets::sectioned_grid::SectionRow;
use tf2tools_core::{GbId, StoreItemId, StoreKind};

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
    cx.update(|cx| {
        let g = page.read(cx).all().expect("All").grid();
        let rows = g.rows().len();
        g.set_scrolled_past_top(g.row_top(rows - 1).unwrap());
    });
    support::settle(cx, s.win);
}

#[gpui_kit::test]
fn at_1280x800_all_scrolls_as_one_with_one_bar(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    seed_many_maps(&env, 127);
    cx.simulate_window_resize(s.win, gpui_kit::size(px(1280.), px(800.)));
    let page = open_maps(cx, &s);
    let tab = open_all(cx, &s, &page);
    let first = cx.update(|cx| tab.read(cx).cards()[0].card.id);
    support::scroll::assert_one_bar(
        cx,
        s.win,
        ids::page(Page::Maps),
        ids::page_scrollbar(Page::Maps),
        ids::STORE_GRID,
        ids::addon_gb_card("maps", first),
    );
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
fn a_gamebanana_list_never_loaded_offers_to_load_it_beside_the_serveme_rows(
    cx: &mut TestAppContext,
) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    let (_sync, runs) = fake_maps_sync(cx);
    let page = open_maps(cx, &s);
    open_all(cx, &s, &page);
    assert_eq!(
        empty(cx, s.win, "gamebanana").as_deref(),
        Some("This list hasn't been loaded yet.")
    );
    assert_eq!(
        support::label_of(cx, s.win, ids::store_section_retry(STORE, "gamebanana")).as_deref(),
        Some("Load now")
    );
    assert!(support::present(cx, s.win, ids::map_row("1cp_cage")));
    support::click_id(cx, s.win, ids::store_section_retry(STORE, "gamebanana"));
    cx.run_until_parked();
    // Held, not dropped: a dropped run ends the sync as failed.
    let run = runs.try_recv().expect("Load now starts a maps sync");
    assert!(!run.force);
    assert_eq!(
        empty(cx, s.win, "gamebanana").as_deref(),
        Some("Maps appear here once the list is loaded.")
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
    assert_eq!(
        support::label_of(cx, s.win, ids::store_section_retry(STORE, "gamebanana")).as_deref(),
        Some("Retry")
    );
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
        Some("Updating the map list from GameBanana... Not all items loaded yet.")
    );
    support::assert_banner_over_search(cx, s.win, ids::STORE_SEARCH);
    run.finish(Ok(SyncSummary::default()));
}

fn select(
    cx: &mut TestAppContext,
    s: &support::ShellWindow,
    page: &Entity<MapsPage>,
    source: MapsSource,
) {
    cx.update_window(s.win, |_, window, cx| {
        page.update(cx, |p, cx| p.select_source(source, window, cx))
    })
    .unwrap();
    support::settle(cx, s.win);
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
fn showing_all_again_asks_for_the_drawn_cards_images(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    support::sql(&env)
        .execute_batch(
            "UPDATE store_gb_maps SET thumbnail_url =
                'https://images.gamebanana.com/img/ss/mods/' || gb_id || '.jpg';",
        )
        .unwrap();
    // Fetches never finish, so a want stays held until its viewer drops it.
    let fetch: ImageFetch = Arc::new(|_| Box::pin(std::future::pending()));
    cx.update(|cx| RemoteImages::install(cx, fetch));
    let page = open_maps(cx, &s);
    open_all(cx, &s, &page);
    to_end(cx, &s, &page);
    let images = cx.update(|cx| RemoteImages::global(cx)).unwrap();
    let viewers = |cx: &mut TestAppContext| cx.update(|cx| images.read(cx).viewers());
    assert!(
        viewers(cx) > 0,
        "the drawn GameBanana cards want thumbnails"
    );
    cx.update(|cx| page.update(cx, |p, cx| p.set_hidden(true, cx)));
    cx.run_until_parked();
    assert_eq!(viewers(cx), 0);
    cx.update(|cx| page.update(cx, |p, cx| p.set_hidden(false, cx)));
    support::settle(cx, s.win);
    assert!(
        viewers(cx) > 0,
        "showing All again asks for the drawn cards' images"
    );
}

#[gpui_kit::test]
fn a_sync_leaves_the_cards_under_the_pointer_in_place_until_it_leaves(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    let (sync, runs) = fake_maps_sync(cx);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    let tab = open_all(cx, &s, &page);
    to_end(cx, &s, &page);
    let card = ids::addon_gb_card("maps", GbId::new(10));
    let over = support::bounds_of(cx, s.win, card).unwrap().center();
    support::point_at(cx, s.win, over);
    assert!(cx.update(|cx| sync.update(cx, |s, cx| s.start(false, cx))));
    cx.run_until_parked();
    let run = runs.try_recv().unwrap();
    add_map_13(&env);
    run.report(1, 4);
    for _ in 0..15 {
        support::next_repaint(cx);
    }
    assert_eq!(cx.update(|cx| tab.read(cx).requeries()), 0);
    let away = support::bounds_of(cx, s.win, ids::STORE_SEARCH)
        .unwrap()
        .center();
    support::point_at(cx, s.win, away);
    support::wait_hub(cx, "the owed re-read", |cx| {
        cx.update(|cx| tab.read(cx).requeries() == 1)
    });
    run.finish(Ok(SyncSummary::default()));
}

#[gpui_kit::test]
fn leaving_all_releases_its_pointer_hold(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    let (sync, runs) = fake_maps_sync(cx);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    let tab = open_all(cx, &s, &page);
    to_end(cx, &s, &page);
    let card = ids::addon_gb_card("maps", GbId::new(10));
    let over = support::bounds_of(cx, s.win, card).unwrap().center();
    support::point_at(cx, s.win, over);
    // All leaves under a still pointer, and the pointer then moves while All is not drawn, so
    // the grid area never hears it go.
    select(cx, &s, &page, MapsSource::Serveme);
    assert!(cx.update(|cx| tab.read(cx).is_hidden()));
    let strip = support::bounds_of(cx, s.win, ids::MAPS_SOURCE_TABS)
        .unwrap()
        .center();
    support::point_at(cx, s.win, strip);
    assert!(cx.update(|cx| sync.update(cx, |s, cx| s.start(false, cx))));
    cx.run_until_parked();
    let run = runs.try_recv().unwrap();
    add_map_13(&env);
    run.report(1, 4);
    for _ in 0..15 {
        support::next_repaint(cx);
    }
    assert_eq!(
        cx.update(|cx| tab.read(cx).requeries()),
        0,
        "a hidden All holds its re-reads"
    );
    select(cx, &s, &page, MapsSource::All);
    assert!(!cx.update(|cx| tab.read(cx).is_hidden()));
    let again = cx.update(|cx| page.read(cx).all().unwrap().gamebanana().clone());
    assert_eq!(
        again.entity_id(),
        tab.entity_id(),
        "All is kept, not rebuilt"
    );
    support::wait_hub(cx, "All's owed re-read", |cx| {
        cx.update(|cx| tab.read(cx).requeries() >= 1)
    });
    run.finish(Ok(SyncSummary::default()));
}

fn chip(key: &str) -> gpui_kit::ElementId {
    ids::store_source_chip(STORE, key)
}

#[gpui_kit::test]
fn the_page_opens_on_all_with_its_three_source_chips(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    assert_eq!(cx.update(|cx| page.read(cx).source()), MapsSource::All);
    for (source, label) in MapsSource::ORDER
        .into_iter()
        .zip(["All", "serveme.tf", "GameBanana"])
    {
        assert_eq!(
            support::label_of(cx, s.win, chip(source.key())).as_deref(),
            Some(label)
        );
    }
    assert_eq!(support::checked_of(cx, s.win, chip("all")), Some(true));
    assert_eq!(support::checked_of(cx, s.win, chip("serveme")), Some(false));
    assert!(support::present(cx, s.win, ids::STORE_SEARCH));
    assert!(!support::present(cx, s.win, ids::MAPS_SEARCH));
    assert!(!support::present(cx, s.win, ids::MAPS_GB_SEARCH));
    assert!(!support::present(cx, s.win, ids::MAPS_GB_INFO));
    assert!(cx.update(|cx| page.read(cx).gamebanana()).is_none());
    assert!(cx.update(|cx| page.read(cx).all().is_some()));
    assert_eq!(server.requests_where(|p| p.starts_with("/apiv11")), 0);
}

#[gpui_kit::test]
fn each_chip_shows_its_own_source_and_all_comes_back_as_it_was(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    let tab = open_all(cx, &s, &page);
    support::click_id(cx, s.win, chip("serveme"));
    assert_eq!(cx.update(|cx| page.read(cx).source()), MapsSource::Serveme);
    assert!(support::present(cx, s.win, ids::MAPS_SEARCH));
    assert!(support::present(cx, s.win, ids::MAPS_SORT));
    assert!(!support::present(cx, s.win, ids::STORE_SEARCH));
    assert!(cx.update(|cx| tab.read(cx).is_hidden()));
    support::click_id(cx, s.win, chip("gamebanana"));
    assert!(support::present(cx, s.win, ids::MAPS_GB_SORT));
    assert!(!support::present(cx, s.win, ids::MAPS_SORT));
    support::click_id(cx, s.win, chip("all"));
    support::settle(cx, s.win);
    assert!(!cx.update(|cx| tab.read(cx).is_hidden()));
    assert_eq!(names(cx, &page), MOST_PLAYED);
    assert!(
        !support::present(cx, s.win, ids::MAPS_SORT),
        "All has no sort select"
    );
}

// serveme.tf's empty line tells the player to press Refresh, so All puts one beside it.
#[gpui_kit::test]
fn an_empty_serveme_section_offers_a_refresh_that_fetches_the_list(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    let _sync = fake_maps_sync(cx);
    server.reset();
    server.mount_status("/serveme/maps", 500);
    let asked = |server: &support::StoreServer| server.requests_where(|p| p == "/serveme/maps");
    support::click_id(cx, s.win, ids::nav(Page::Maps));
    let page = cx
        .update(|cx| s.shell.read(cx).maps_page())
        .expect("a Maps page");
    support::wait_real(cx, "the failed fetch", |cx| {
        asked(&server) >= 1
            && cx.update(|cx| {
                let p = page.read(cx);
                p.is_loaded() && !p.is_syncing()
            })
    });
    open_all(cx, &s, &page);
    assert_eq!(
        empty(cx, s.win, "serveme").as_deref(),
        Some("No maps yet. Press Refresh to get the list from serveme.tf.")
    );
    assert_eq!(
        support::label_of(cx, s.win, ids::store_section_retry(STORE, "serveme")).as_deref(),
        Some("Refresh")
    );
    let before = asked(&server);
    support::click_id(cx, s.win, ids::store_section_retry(STORE, "serveme"));
    support::wait_real(cx, "the refetch", |_| asked(&server) > before);
}

// All draws the same cards as the GameBanana source, so a star set here is set there too.
#[gpui_kit::test]
fn a_star_on_a_map_in_all_shows_on_the_gamebanana_source(cx: &mut TestAppContext) {
    use tf2tools_app::favorites::Favorites;
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    cx.update(|cx| {
        Favorites::install(cx);
    });
    support::wait_real(cx, "the favorites", |cx| {
        cx.update(|cx| Favorites::global(cx).is_some_and(|f| f.read(cx).is_loaded()))
    });
    let page = open_maps(cx, &s);
    open_all(cx, &s, &page);
    assert!(
        !support::present(cx, s.win, ids::MAPS_GB_FAVORITES),
        "All draws its own Favorites toggle, not the GameBanana source's"
    );
    to_end(cx, &s, &page);
    let star = ids::store_favorite(StoreKind::Addons, &StoreItemId::GameBanana(GbId::new(10)));
    assert_eq!(
        support::label_of(cx, s.win, star.clone()).as_deref(),
        Some("Add to favorites"),
        "a map card in All has its star"
    );
    support::click_id(cx, s.win, star.clone());
    support::wait_real(cx, "the filled star in All", |cx| {
        support::label_of(cx, s.win, star.clone()).as_deref() == Some("Remove from favorites")
    });
    // All has scrolled its chips away, so the source is switched directly.
    cx.update_window(s.win, |_, window, cx| {
        page.update(cx, |p, cx| {
            p.select_source(MapsSource::GameBanana, window, cx)
        })
    })
    .unwrap();
    let tab = cx
        .update(|cx| page.read(cx).gamebanana())
        .expect("the tab is built on first show");
    support::wait_real(cx, "the first map page", |cx| {
        cx.update(|cx| tab.read(cx).is_loaded())
    });
    support::wait_real(cx, "the filled star on GameBanana", |cx| {
        support::label_of(cx, s.win, star.clone()).as_deref() == Some("Remove from favorites")
    });
}

// All's Favorites toggle sits right of the search. Only GameBanana's maps carry a star, so
// with it on the serveme.tf section goes and GameBanana lists the starred maps alone.
#[gpui_kit::test]
fn favorites_lists_only_the_starred_maps(cx: &mut TestAppContext) {
    use tf2tools_app::favorites::Favorites;
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    crate::store_favorites::star_map_row(&env, 11);
    cx.update(|cx| {
        Favorites::install(cx);
    });
    support::wait_real(cx, "the favorites", |cx| {
        cx.update(|cx| Favorites::global(cx).is_some_and(|f| f.read(cx).is_loaded()))
    });
    let page = open_maps(cx, &s);
    let tab = open_all(cx, &s, &page);
    let keys = |cx: &mut TestAppContext| -> Vec<String> {
        cx.update(|cx| {
            let sections = page.read(cx).all().expect("All").grid().sections();
            sections.iter().map(|s| s.key.to_string()).collect()
        })
    };
    assert_eq!(keys(cx), ["serveme", "gamebanana"]);
    let toggle = ids::store_all_favorites(STORE);
    let search_box = support::bounds_of(cx, s.win, ids::STORE_SEARCH).unwrap();
    let button = support::bounds_of(cx, s.win, toggle.clone()).expect("the Favorites toggle");
    assert_eq!(button.left() - search_box.right(), px(8.));
    assert_eq!(button.center().y, search_box.center().y);

    support::click_id(cx, s.win, toggle.clone());
    assert!(cx.update(|cx| page.read(cx).all().expect("All").favorites_only()));
    support::wait_real(cx, "the starred map alone", |cx| {
        count(cx, s.win, "gamebanana").as_deref() == Some("1")
    });
    assert_eq!(keys(cx), ["gamebanana"]);
    assert!(!support::present(
        cx,
        s.win,
        ids::store_section(STORE, "serveme")
    ));
    assert_eq!(shown(cx, &tab), [11]);

    // A search that matches no starred map leaves nothing to list.
    cx.update(|cx| page.update(cx, |p, cx| p.set_all_search("alpha".into(), cx)));
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    support::wait_real(cx, "no starred map matching", |cx| {
        support::label_of(cx, s.win, ids::STORE_EMPTY).as_deref() == Some("No maps found")
    });
    assert!(keys(cx).is_empty());

    // Off again with the search cleared, both sections are back.
    cx.update(|cx| page.update(cx, |p, cx| p.set_all_search(String::new(), cx)));
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    support::click_id(cx, s.win, toggle);
    support::wait_real(cx, "every map back", |cx| {
        count(cx, s.win, "gamebanana").as_deref() == Some("3")
    });
    assert_eq!(keys(cx), ["serveme", "gamebanana"]);
}

// With no map starred the grid goes, and the page says how to star one.
#[gpui_kit::test]
fn favorites_with_no_map_starred_says_so(cx: &mut TestAppContext) {
    use tf2tools_app::favorites::Favorites;
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    cx.update(|cx| {
        Favorites::install(cx);
    });
    let page = open_maps(cx, &s);
    open_all(cx, &s, &page);
    support::click_id(cx, s.win, ids::store_all_favorites(STORE));
    support::wait_real(cx, "the favorites hint", |cx| {
        support::label_of(cx, s.win, ids::STORE_EMPTY_HINT).as_deref()
            == Some("Click the star on a card to keep it here.")
    });
    assert_eq!(
        support::label_of(cx, s.win, ids::STORE_EMPTY).as_deref(),
        Some("No favorites yet")
    );
    assert!(support::present(cx, s.win, ids::STORE_SEARCH));
}
