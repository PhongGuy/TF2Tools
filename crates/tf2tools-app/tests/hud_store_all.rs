use crate::support;

use gpui_kit::{AnyWindowHandle, Entity, ListOffset, TestAppContext, px};
use tf2tools_app::ids;
use tf2tools_app::pages::hud_store::all_view::AllView;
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
    let (win, all) = support::store_window(
        cx,
        env,
        server,
        |env| {
            seed_curated(env);
            support::seed_gb_huds(env, gb_rows);
        },
        AllView::new,
    );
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
    let state = cx.update(|cx| all.read(cx).grid().list_state().clone());
    let rows_before = cx.update(|cx| all.read(cx).grid().rows().len());
    state.scroll_to(ListOffset {
        item_ix: rows_before - 1,
        offset_in_item: px(0.),
    });
    support::settle(cx, win);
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
