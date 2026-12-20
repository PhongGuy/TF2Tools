//! The Curated tab's Sort control: Name and Newest, kept across filters and tab switches.

use crate::support;

// `update_window` is a trait method on the test context.
use gpui_kit::AppContext as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, Entity, TestAppContext, px, size};
use tf2tools_app::favorites::Favorites;
use tf2tools_app::ids;
use tf2tools_app::pages::hud_store::curated::CuratedSort;
use tf2tools_app::pages::hud_store::curated_tab::CuratedTab;
use tf2tools_app::pages::hud_store::{HudStorePage, HudStoreSource};
use tf2tools_app::shell::route::Page;
use tf2tools_core::{StoreItemId, StoreKind};

const CURATED: StoreKind = StoreKind::CuratedHuds;
const BY_NAME: [&str; 5] = ["alpha", "bravo", "charlie", "delta", "echo"];
const NEWEST: [&str; 5] = ["bravo", "echo", "alpha", "charlie", "delta"];

fn cid(id: &str) -> StoreItemId {
    StoreItemId::Curated(id.into())
}

/// alphaHUD (2020), BravoHUD (2024), charlie (no date), Delta (a date that is no date) and
/// echo (2022), all on every OS; FlawHUD on GameBanana.
fn seed(env: &support::Env) {
    let hud = |id: &str, name: &str, date: &str| {
        let json = format!(r#"{{{date}"traits":{{"os":["windows","mac","linux"]}}}}"#);
        support::seed_curated(env, id, name, "a", None, &json);
    };
    hud("alpha", "alphaHUD", r#""releaseDate":"2020-01-01","#);
    hud("bravo", "BravoHUD", r#""releaseDate":"2024-05-05","#);
    hud("charlie", "charlie", "");
    hud("delta", "Delta", r#""releaseDate":"soon","#);
    hud("echo", "echo", r#""releaseDate":"2022-02-02","#);
    support::seed_gb_huds(env, &[(7, "FlawHUD")]);
}

fn open(
    cx: &mut TestAppContext,
    env: &support::Env,
    server: &support::StoreServer,
    source: HudStoreSource,
) -> (AnyWindowHandle, Entity<HudStorePage>) {
    support::store_window(cx, env, server, seed, move |w, cx| {
        HudStorePage::showing(source, w, cx)
    })
}

fn curated(cx: &mut TestAppContext, page: &Entity<HudStorePage>) -> Entity<CuratedTab> {
    let tab = cx
        .update(|cx| page.read(cx).curated())
        .expect("the curated tab");
    support::wait_real(cx, "the curated list", |cx| {
        cx.update(|cx| tab.read(cx).is_loaded())
    });
    tab
}

fn shown(cx: &mut TestAppContext, tab: &Entity<CuratedTab>) -> Vec<String> {
    cx.update(|cx| tab.read(cx).shown_ids())
}

// The title the Sort select shows.
fn select_text(cx: &mut TestAppContext, win: AnyWindowHandle) -> Option<String> {
    support::settle(cx, win);
    cx.update_window(win, |_, w, _| {
        w.within(ids::STORE_SORT)
            .elements()
            .iter()
            .find_map(|e| e.placeholder().or(e.value()).map(str::to_owned))
    })
    .unwrap()
}

fn pick(cx: &mut TestAppContext, win: AnyWindowHandle, key: &str) {
    support::click_id(cx, win, ids::STORE_SORT);
    support::click_id(cx, win, ids::select_option(ids::STORE_SORT, key));
}

#[gpui_kit::test]
fn curated_opens_by_name_whatever_the_case(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, page) = open(cx, &env, &server, HudStoreSource::Curated);
    let tab = curated(cx, &page);
    assert_eq!(cx.update(|cx| tab.read(cx).sort()), CuratedSort::Name);
    assert_eq!(shown(cx, &tab), BY_NAME);
    assert_eq!(
        support::label_of(cx, win, ids::STORE_SORT_LABEL).as_deref(),
        Some("Sort:")
    );
}

#[gpui_kit::test]
fn the_sort_rows_carry_ids_and_newest_reorders_the_huds(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, page) = open(cx, &env, &server, HudStoreSource::Curated);
    let tab = curated(cx, &page);
    support::click_id(cx, win, ids::STORE_SORT);
    for key in ["Name", "Newest"] {
        assert!(
            support::present(cx, win, ids::select_option(ids::STORE_SORT, key)),
            "the {key} row"
        );
    }
    support::click_id(cx, win, ids::select_option(ids::STORE_SORT, "Newest"));
    assert_eq!(cx.update(|cx| tab.read(cx).sort()), CuratedSort::Newest);
    assert_eq!(shown(cx, &tab), NEWEST);
    pick(cx, win, "Name");
    assert_eq!(shown(cx, &tab), BY_NAME);
}

// The Sort control sits where the GameBanana tab's does: on the filter row, before the actions.
#[gpui_kit::test]
fn sort_sits_on_the_filter_row_before_the_actions(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, page) = open(cx, &env, &server, HudStoreSource::Curated);
    let _tab = curated(cx, &page);
    cx.simulate_window_resize(win, size(px(1400.), px(900.)));
    let label = support::bounds_of(cx, win, ids::STORE_SORT_LABEL).unwrap();
    let sort = support::bounds_of(cx, win, ids::STORE_SORT).unwrap();
    let more = support::bounds_of(cx, win, ids::STORE_FILTER_MORE).unwrap();
    let os = support::bounds_of(cx, win, ids::STORE_FILTER_OS_LABEL).unwrap();
    let search = support::bounds_of(cx, win, ids::STORE_SEARCH).unwrap();
    assert_eq!(sort.size.width, px(144.));
    assert_eq!(sort.size.height, px(36.));
    assert_eq!(sort.left() - label.right(), px(8.), "{label:?} {sort:?}");
    assert!(
        (sort.center().y - os.center().y).abs() <= px(1.),
        "{sort:?} beside {os:?}"
    );
    assert!(sort.top() >= search.bottom(), "{sort:?} under {search:?}");
    assert!(sort.right() <= more.left(), "{sort:?} before {more:?}");
}

#[gpui_kit::test]
fn the_order_survives_a_favorites_toggle_and_a_search(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, page) = open(cx, &env, &server, HudStoreSource::Curated);
    let tab = curated(cx, &page);
    support::wait_real(cx, "the favorites", |cx| {
        cx.update(|cx| Favorites::global(cx).is_some_and(|f| f.read(cx).is_loaded()))
    });
    pick(cx, win, "Newest");
    for id in ["alpha", "echo", "charlie"] {
        support::click_id(cx, win, ids::store_favorite(CURATED, &cid(id)));
    }
    support::click_id(cx, win, ids::store_favorites_filter(CURATED));
    support::wait_real(cx, "the starred HUDs, newest first", |cx| {
        shown(cx, &tab) == ["echo", "alpha", "charlie"]
    });
    support::click_id(cx, win, ids::store_favorites_filter(CURATED));
    support::wait_real(cx, "every HUD, newest first", |cx| {
        shown(cx, &tab) == NEWEST
    });
    // "h" matches alphaHUD, BravoHUD, charlie and echo.
    cx.update(|cx| tab.update(cx, |t, cx| t.set_search("h".into(), cx)));
    assert_eq!(shown(cx, &tab), ["bravo", "echo", "alpha", "charlie"]);
    assert_eq!(cx.update(|cx| tab.read(cx).sort()), CuratedSort::Newest);
}

#[gpui_kit::test]
fn clear_filters_leaves_the_sort_alone(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, page) = open(cx, &env, &server, HudStoreSource::Curated);
    let tab = curated(cx, &page);
    pick(cx, win, "Newest");
    cx.update(|cx| tab.update(cx, |t, cx| t.set_search("h".into(), cx)));
    support::click_id(cx, win, ids::STORE_FILTER_CLEAR);
    assert_eq!(shown(cx, &tab), NEWEST);
    assert_eq!(cx.update(|cx| tab.read(cx).sort()), CuratedSort::Newest);
}

#[gpui_kit::test]
fn the_sort_survives_a_visit_to_gamebanana(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, page) = open(cx, &env, &server, HudStoreSource::Curated);
    let tab = curated(cx, &page);
    pick(cx, win, "Newest");
    support::click_id(
        cx,
        win,
        ids::store_source_chip(Page::HudStore, "gamebanana"),
    );
    assert_eq!(
        cx.update(|cx| page.read(cx).source()),
        HudStoreSource::GameBanana
    );
    support::click_id(cx, win, ids::store_source_chip(Page::HudStore, "curated"));
    support::wait_real(cx, "the curated list again", |cx| shown(cx, &tab) == NEWEST);
    assert_eq!(cx.update(|cx| tab.read(cx).sort()), CuratedSort::Newest);
    assert_eq!(
        select_text(cx, win).as_deref(),
        Some("Newest"),
        "the select still names the chosen sort"
    );
}

#[gpui_kit::test]
fn the_same_sort_again_changes_nothing(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (_win, page) = open(cx, &env, &server, HudStoreSource::Curated);
    let tab = curated(cx, &page);
    cx.run_until_parked();
    let notified = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = std::rc::Rc::clone(&notified);
    let _watch = cx.update(|cx| cx.observe(&tab, move |_, _| seen.set(seen.get() + 1)));
    cx.update(|cx| tab.update(cx, |t, cx| t.set_sort(CuratedSort::Name, cx)));
    cx.run_until_parked();
    assert_eq!(notified.get(), 0, "the default sort picked again");
    cx.update(|cx| tab.update(cx, |t, cx| t.set_sort(CuratedSort::Newest, cx)));
    cx.run_until_parked();
    assert!(notified.get() > 0);
    assert_eq!(shown(cx, &tab), NEWEST);
}

// All keeps the default order and offers no Sort control.
#[gpui_kit::test]
fn all_has_no_sort_control_and_lists_curated_by_name(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, page) = open(cx, &env, &server, HudStoreSource::All);
    let all = cx.update(|cx| page.read(cx).all()).expect("the All view");
    support::wait_real(cx, "the All view", |cx| {
        cx.update(|cx| {
            all.read(cx).curated().read(cx).is_loaded()
                && all.read(cx).gamebanana().read(cx).is_loaded()
        })
    });
    support::settle(cx, win);
    assert!(!support::present(cx, win, ids::STORE_SORT));
    assert!(!support::present(cx, win, ids::STORE_SORT_LABEL));
    assert_eq!(
        cx.update(|cx| all.read(cx).curated().read(cx).shown_ids()),
        BY_NAME
    );
}
