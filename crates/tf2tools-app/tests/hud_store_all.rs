use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use crate::support;

use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};
use tf2tools_app::ids;
use tf2tools_app::pages::hud_store::all_view::{AllView, AllViewEvent};
use tf2tools_app::pages::hud_store::curated::Facet;
use tf2tools_app::remote_images::{ImageFetch, RemoteImages};
use tf2tools_app::shell::route::Page;
use tf2tools_app::store_grid::SEARCH_DEBOUNCE;
use tf2tools_core::{GbId, StoreItemId, StoreKind};

const STORE: Page = Page::HudStore;
const GB: StoreKind = StoreKind::GameBananaHuds;
const CURATED: StoreKind = StoreKind::CuratedHuds;

fn cid(id: &str) -> StoreItemId {
    StoreItemId::Curated(id.into())
}

fn gb(id: u64) -> StoreItemId {
    StoreItemId::GameBanana(GbId::new(id))
}

/// budhud (Windows only) and rayshud (every OS) show; prehud is a prerelease and stays hidden.
fn seed_curated(env: &support::Env) {
    support::seed_curated(
        env,
        "budhud",
        "budhud",
        "Whisker",
        None,
        r#"{"flags":["menus"],"traits":{"os":["windows"]}}"#,
    );
    support::seed_curated(
        env,
        "prehud",
        "prehud",
        "Pre",
        None,
        r#"{"prerelease":true}"#,
    );
    support::seed_curated(
        env,
        "rayshud",
        "rayshud",
        "raysfire",
        None,
        r#"{"flags":["menus"],"traits":{"os":["windows","mac","linux"]}}"#,
    );
}

fn open(
    cx: &mut TestAppContext,
    env: &support::Env,
    server: &support::StoreServer,
    gb_rows: &[(i64, &str)],
) -> (AnyWindowHandle, Entity<AllView>) {
    open_with(cx, env, server, gb_rows, |_| {})
}

/// As `open`, with `more` seeded after the HUDs and before the view opens.
fn open_with(
    cx: &mut TestAppContext,
    env: &support::Env,
    server: &support::StoreServer,
    gb_rows: &[(i64, &str)],
    more: impl FnOnce(&support::Env),
) -> (AnyWindowHandle, Entity<AllView>) {
    let (win, page) = support::store_window(
        cx,
        env,
        server,
        |env| {
            seed_curated(env);
            support::seed_gb_huds(env, gb_rows);
            more(env);
        },
        |w, cx| support::TestPage::around(w, cx, AllView::new, AllView::set_page),
    );
    let all = cx.update(|cx| page.read(cx).child.clone());
    support::wait_real(cx, "both sections", |cx| {
        cx.update(|cx| {
            let all = all.read(cx);
            all.curated().read(cx).is_loaded()
                && all.gamebanana().read(cx).is_loaded()
                && all.gamebanana().read(cx).shown().is_some()
        })
    });
    (win, all)
}

/// Scrolls the page so row `row` of All's grid sits at the viewport top, then settles.
fn to_row(cx: &mut TestAppContext, win: AnyWindowHandle, all: &Entity<AllView>, row: usize) {
    cx.update(|cx| {
        let grid = all.read(cx).grid();
        grid.set_scrolled_past_top(grid.row_top(row).unwrap());
    });
    support::settle(cx, win);
}

fn count(cx: &mut TestAppContext, win: AnyWindowHandle, source: &str) -> Option<String> {
    support::label_of(cx, win, ids::store_section_count(STORE, source))
}

fn search(cx: &mut TestAppContext, all: &Entity<AllView>, text: &str) {
    cx.update(|cx| all.update(cx, |a, cx| a.set_search(text.into(), cx)));
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    let grid = cx.update(|cx| all.read(cx).gamebanana().clone());
    support::wait_real(cx, "the GameBanana search", |cx| {
        cx.update(|cx| grid.read(cx).search() == text && !grid.read(cx).is_loading())
    });
}

#[gpui_kit::test]
fn all_shows_curated_then_gamebanana_with_counts(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, _all) = open(cx, &env, &server, &[(7, "FlawHUD"), (8, "Rayon HUD")]);
    assert_eq!(
        support::label_of(cx, win, ids::store_section(STORE, "curated")).as_deref(),
        Some("Curated")
    );
    assert_eq!(
        support::label_of(cx, win, ids::store_section(STORE, "gamebanana")).as_deref(),
        Some("GameBanana")
    );
    assert_eq!(count(cx, win, "curated").as_deref(), Some("2"));
    assert_eq!(count(cx, win, "gamebanana").as_deref(), Some("2"));
    let curated = support::bounds_of(cx, win, ids::store_section(STORE, "curated")).unwrap();
    let rayshud = support::bounds_of(cx, win, ids::store_card(CURATED, &cid("rayshud"))).unwrap();
    let gamebanana = support::bounds_of(cx, win, ids::store_section(STORE, "gamebanana")).unwrap();
    assert!(curated.origin.y < rayshud.origin.y && rayshud.origin.y < gamebanana.origin.y);
    assert!(support::present(cx, win, ids::store_card(GB, &gb(7))));
    assert!(!support::present(
        cx,
        win,
        ids::store_card(CURATED, &cid("prehud"))
    ));
}

#[gpui_kit::test]
fn one_search_narrows_both_sections(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, all) = open(cx, &env, &server, &[(7, "FlawHUD"), (8, "Rayon HUD")]);
    search(cx, &all, "ray");
    assert_eq!(
        cx.update(|cx| all.read(cx).curated().read(cx).shown_ids()),
        ["rayshud"]
    );
    assert_eq!(count(cx, win, "curated").as_deref(), Some("1"));
    assert_eq!(count(cx, win, "gamebanana").as_deref(), Some("1"));
    assert!(support::present(cx, win, ids::store_card(GB, &gb(8))));
    assert!(!support::present(cx, win, ids::store_card(GB, &gb(7))));
    assert!(!support::present(
        cx,
        win,
        ids::store_card(CURATED, &cid("budhud"))
    ));
}

#[gpui_kit::test]
fn a_search_matching_nothing_leaves_each_header_over_an_empty_line(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, all) = open(cx, &env, &server, &[(7, "FlawHUD")]);
    search(cx, &all, "zzzq");
    assert_eq!(count(cx, win, "curated").as_deref(), Some("0"));
    assert_eq!(count(cx, win, "gamebanana").as_deref(), Some("0"));
    for source in ["curated", "gamebanana"] {
        assert_eq!(
            support::label_of(cx, win, ids::store_section_empty(STORE, source)).as_deref(),
            Some("No HUDs match your search"),
            "{source}"
        );
    }
}

#[gpui_kit::test]
fn scrolling_to_the_end_pages_gamebanana_without_a_jump(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let names: Vec<String> = (1..=130).map(|i| format!("Hud {i:03}")).collect();
    let rows: Vec<(i64, &str)> = names
        .iter()
        .enumerate()
        .map(|(i, n)| (i as i64 + 1, n.as_str()))
        .collect();
    let (win, all) = open(cx, &env, &server, &rows);
    assert_eq!(count(cx, win, "gamebanana").as_deref(), Some("130"));
    let grid = cx.update(|cx| all.read(cx).gamebanana().clone());
    assert_eq!(cx.update(|cx| grid.read(cx).cards().len()), 60);
    let rows_before = cx.update(|cx| all.read(cx).grid().rows().len());
    to_row(cx, win, &all, rows_before - 1);
    let last = cx.update(|cx| grid.read(cx).cards()[59].id.clone());
    let watched = support::bounds_of(cx, win, ids::store_card(GB, &last))
        .expect("the first page's last card is drawn");
    support::wait_real(cx, "the second page", |cx| {
        cx.update(|cx| grid.read(cx).cards().len() == 120)
    });
    support::settle(cx, win);
    assert!(cx.update(|cx| all.read(cx).grid().rows().len()) > rows_before);
    assert_eq!(
        support::bounds_of(cx, win, ids::store_card(GB, &last)),
        Some(watched)
    );
}

#[gpui_kit::test]
fn card_chips_in_all_ask_for_their_own_source(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, all) = open(cx, &env, &server, &[(7, "FlawHUD")]);
    let events: Rc<RefCell<Vec<AllViewEvent>>> = Rc::default();
    let sink = Rc::clone(&events);
    let _subscription = cx.update(|cx| {
        cx.subscribe(&all, move |_, event: &AllViewEvent, _| {
            sink.borrow_mut().push(event.clone())
        })
    });
    // The GameBanana card's chips sit below a 900 px window, so each click first brings its
    // card's row to the top.
    let rows = cx.update(|cx| all.read(cx).grid().rows().len());
    to_row(cx, win, &all, rows - 1);
    support::click_id(cx, win, ids::store_card_tag(GB, &gb(7), 0));
    to_row(cx, win, &all, 0);
    support::click_id(cx, win, ids::store_card_tag(CURATED, &cid("rayshud"), 0));
    assert_eq!(
        *events.borrow(),
        vec![
            AllViewEvent::Tag("Minimal".into()),
            AllViewEvent::Facet(Facet::Flag, "menus".into())
        ]
    );
}

#[gpui_kit::test]
fn a_gamebanana_list_never_loaded_offers_to_load_it_beside_the_curated_huds(
    cx: &mut TestAppContext,
) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, _all) = open(cx, &env, &server, &[]);
    let (_hub, runs) = support::fake_hub(cx);
    assert_eq!(
        support::label_of(cx, win, ids::store_section_empty(STORE, "gamebanana")).as_deref(),
        Some("This list hasn't been loaded yet.")
    );
    assert_eq!(
        support::label_of(cx, win, ids::store_section_retry(STORE, "gamebanana")).as_deref(),
        Some("Load now")
    );
    assert!(support::present(
        cx,
        win,
        ids::store_card(CURATED, &cid("rayshud"))
    ));
    support::click_id(cx, win, ids::store_section_retry(STORE, "gamebanana"));
    let run = runs
        .recv_timeout(Duration::from_secs(5))
        .expect("the GameBanana sync starts");
    assert_eq!(run.kind, GB);
    assert_eq!(
        support::label_of(cx, win, ids::store_section_empty(STORE, "gamebanana")).as_deref(),
        Some("Updating the HUD list...")
    );
    assert!(!support::present(
        cx,
        win,
        ids::store_section_retry(STORE, "gamebanana")
    ));
}

#[gpui_kit::test]
fn a_failed_gamebanana_load_says_why_and_offers_retry(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, _all) = open(cx, &env, &server, &[]);
    let (_hub, runs) = support::fake_hub(cx);
    support::settle(cx, win);
    support::click_id(cx, win, ids::store_section_retry(STORE, "gamebanana"));
    let run = runs.recv_timeout(Duration::from_secs(5)).expect("the load");
    run.finish(Err(support::offline_failure()));
    let message = support::offline_failure().message.text().to_string();
    support::wait_hub(cx, "the failure line", |cx| {
        support::label_of(cx, win, ids::store_section_empty(STORE, "gamebanana"))
            == Some(message.clone())
    });
    let retry = ids::store_section_retry(STORE, "gamebanana");
    assert_eq!(
        support::label_of(cx, win, retry.clone()).as_deref(),
        Some("Retry")
    );
    support::click_id(cx, win, retry);
    let again = runs.recv_timeout(Duration::from_secs(5)).expect("another");
    assert_eq!(again.kind, GB);
}

#[gpui_kit::test]
fn showing_all_again_asks_for_the_drawn_cards_images(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    // Fetches never finish, so a want stays held until its viewer drops it.
    let fetch: ImageFetch = Arc::new(|_| Box::pin(std::future::pending()));
    cx.update(|cx| RemoteImages::install(cx, fetch));
    let (win, all) = open(cx, &env, &server, &[(7, "FlawHUD"), (8, "Rayon HUD")]);
    support::settle(cx, win);
    let images = cx.update(|cx| RemoteImages::global(cx)).unwrap();
    let viewers = |cx: &mut TestAppContext| cx.update(|cx| images.read(cx).viewers());
    assert!(
        viewers(cx) > 0,
        "the drawn GameBanana cards want thumbnails"
    );
    cx.update(|cx| all.update(cx, |a, cx| a.set_hidden(true, cx)));
    cx.run_until_parked();
    assert_eq!(viewers(cx), 0);
    cx.update(|cx| all.update(cx, |a, cx| a.set_hidden(false, cx)));
    support::settle(cx, win);
    assert!(
        viewers(cx) > 0,
        "showing All again asks for the drawn cards' images"
    );
}

#[gpui_kit::test]
fn a_sync_leaves_the_gamebanana_cards_under_the_pointer_in_place_until_it_leaves(
    cx: &mut TestAppContext,
) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (hub, runs) = support::fake_hub(cx);
    let (win, all) = open(cx, &env, &server, &[(7, "FlawHUD"), (8, "Rayon HUD")]);
    support::settle(cx, win);
    let grid = cx.update(|cx| all.read(cx).gamebanana().clone());
    let over = support::bounds_of(cx, win, ids::store_card(GB, &gb(7)))
        .unwrap()
        .center();
    support::point_at(cx, win, over);

    cx.update(|cx| hub.update(cx, |h, cx| h.start(GB, false, cx)));
    let run = runs.recv_timeout(Duration::from_secs(5)).unwrap();
    support::seed_gb_huds(&env, &[(9, "ToonHUD")]);
    run.report(1, 3);
    // Well past the throttle's second: nothing re-reads while the player looks at the cards.
    for _ in 0..15 {
        support::next_repaint(cx);
    }
    assert_eq!(cx.update(|cx| grid.read(cx).requeries()), 0);

    // The pointer leaves the cards for the search box: the owed re-read runs.
    let away = support::bounds_of(cx, win, ids::STORE_SEARCH)
        .unwrap()
        .center();
    support::point_at(cx, win, away);
    support::wait_hub(cx, "the owed re-query", |cx| {
        cx.update(|cx| grid.read(cx).requeries() == 1)
    });
    run.finish(Ok(tf2tools_app::sync::SyncSummary::default()));
}

#[gpui_kit::test]
fn a_typed_search_shows_gamebanana_busy_until_its_results_land(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, all) = open(cx, &env, &server, &[(7, "FlawHUD"), (8, "Rayon HUD")]);
    let busy = ids::store_section_busy(STORE, "gamebanana");
    assert!(!support::present(cx, win, busy.clone()), "idle once loaded");

    cx.update(|cx| all.update(cx, |a, cx| a.set_search("ray".into(), cx)));
    cx.run_until_parked();
    assert!(
        support::present(cx, win, busy.clone()),
        "busy while the search waits for its pause"
    );
    assert_eq!(
        count(cx, win, "gamebanana"),
        None,
        "no stale count while busy"
    );

    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    let grid = cx.update(|cx| all.read(cx).gamebanana().clone());
    support::wait_real(cx, "the GameBanana search", |cx| {
        cx.update(|cx| grid.read(cx).search() == "ray" && !grid.read(cx).is_loading())
    });
    support::wait_real(cx, "the busy mark to go", |cx| {
        !support::present(cx, win, busy.clone())
    });
    assert_eq!(count(cx, win, "gamebanana").as_deref(), Some("1"));
}

fn favorites_loaded(cx: &mut TestAppContext) {
    use tf2tools_app::favorites::Favorites;
    support::wait_real(cx, "the favorites", |cx| {
        cx.update(|cx| Favorites::global(cx).is_some_and(|f| f.read(cx).is_loaded()))
    });
}

fn section_keys(cx: &mut TestAppContext, all: &Entity<AllView>) -> Vec<String> {
    cx.update(|cx| {
        let sections = all.read(cx).grid().sections();
        sections.iter().map(|s| s.key.to_string()).collect()
    })
}

// All's Favorites toggle sits right of the search, lists only the starred HUDs of each source,
// and works with the search: a source the two leave empty loses its section.
#[gpui_kit::test]
fn favorites_narrows_each_section_and_hides_an_empty_one(cx: &mut TestAppContext) {
    use crate::store_favorites::star_row;
    let env = support::env();
    let server = support::StoreServer::start();
    let rows = [(7, "FlawHUD"), (8, "ToonHUD")];
    let (win, all) = open_with(cx, &env, &server, &rows, |env| {
        star_row(env, "curated", "curated", "rayshud", "rayshud");
        star_row(env, "huds_gb", "gb", "8", "ToonHUD");
    });
    favorites_loaded(cx);
    let toggle = ids::store_all_favorites(STORE);
    let search_box = support::bounds_of(cx, win, ids::STORE_SEARCH).unwrap();
    let button = support::bounds_of(cx, win, toggle.clone()).expect("the Favorites toggle");
    assert_eq!(button.left() - search_box.right(), gpui_kit::px(8.));
    assert_eq!(button.center().y, search_box.center().y);
    assert_eq!(
        support::label_of(cx, win, toggle.clone()).as_deref(),
        Some("Favorites")
    );

    support::click_id(cx, win, toggle.clone());
    assert!(cx.update(|cx| all.read(cx).favorites_only()));
    support::wait_real(cx, "both sections narrowed", |cx| {
        count(cx, win, "curated").as_deref() == Some("1")
            && count(cx, win, "gamebanana").as_deref() == Some("1")
    });
    assert_eq!(
        cx.update(|cx| all.read(cx).curated().read(cx).shown_ids()),
        ["rayshud"]
    );
    assert!(support::present(cx, win, ids::store_card(GB, &gb(8))));
    assert!(!support::present(cx, win, ids::store_card(GB, &gb(7))));
    assert_eq!(section_keys(cx, &all), ["curated", "gamebanana"]);

    // "toon" matches no starred curated HUD, so only GameBanana keeps its section.
    search(cx, &all, "toon");
    support::wait_real(cx, "the curated section gone", |cx| {
        !support::present(cx, win, ids::store_section(STORE, "curated"))
    });
    assert_eq!(section_keys(cx, &all), ["gamebanana"]);
    assert_eq!(count(cx, win, "gamebanana").as_deref(), Some("1"));
    assert!(support::present(cx, win, ids::store_card(GB, &gb(8))));

    // Off again with the search cleared, every HUD is back.
    search(cx, &all, "");
    support::click_id(cx, win, toggle);
    support::wait_real(cx, "every HUD back", |cx| {
        count(cx, win, "curated").as_deref() == Some("2")
            && count(cx, win, "gamebanana").as_deref() == Some("2")
    });
    assert_eq!(section_keys(cx, &all), ["curated", "gamebanana"]);
}

// With nothing starred both sections go, and the page says how to star a HUD.
#[gpui_kit::test]
fn favorites_with_nothing_starred_says_so(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, all) = open(cx, &env, &server, &[(7, "FlawHUD")]);
    favorites_loaded(cx);
    support::click_id(cx, win, ids::store_all_favorites(STORE));
    support::wait_real(cx, "the favorites hint", |cx| {
        support::label_of(cx, win, ids::STORE_EMPTY_HINT).as_deref()
            == Some("Click the star on a card to keep it here.")
    });
    assert_eq!(
        support::label_of(cx, win, ids::STORE_EMPTY).as_deref(),
        Some("No favorites yet")
    );
    assert!(section_keys(cx, &all).is_empty());
    assert!(!support::present(
        cx,
        win,
        ids::store_section(STORE, "curated")
    ));
    assert!(support::present(cx, win, ids::STORE_SEARCH));
}
