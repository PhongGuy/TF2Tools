//! Store favorites in the app: the star, the Favorites toggle and the vanished section.

use crate::support;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, ElementId, Entity, TestAppContext};
use tf2tools_app::favorites::Favorites;
use tf2tools_app::ids;
use tf2tools_app::pages::hud_store::HudStorePage;
use tf2tools_app::store_grid::StoreGridConfig;
use tf2tools_core::{GbId, StoreItemId, StoreKind};

const GB: StoreKind = StoreKind::GameBananaHuds;

fn gb(id: u64) -> StoreItemId {
    StoreItemId::GameBanana(GbId::new(id))
}

/// A favorites row as migration 26 stores it.
pub fn star_row(env: &support::Env, kind: &str, source: &str, key: &str, name: &str) {
    rusqlite::Connection::open(env.data.db_path())
        .unwrap()
        .execute(
            "INSERT INTO store_favorites (kind, source, item_key, name, added_at)
             VALUES (?1, ?2, ?3, ?4, 1)",
            (kind, source, key, name),
        )
        .unwrap();
}

/// The saved item keys of `kind`, sorted.
fn saved(env: &support::Env, kind: &str) -> Vec<String> {
    let conn = rusqlite::Connection::open(env.data.db_path()).unwrap();
    let mut stmt = conn
        .prepare("SELECT item_key FROM store_favorites WHERE kind = ?1 ORDER BY item_key")
        .unwrap();
    stmt.query_map([kind], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn wait_saved(cx: &mut TestAppContext, env: &support::Env, kind: &str, want: &[&str]) {
    support::wait_real(cx, "the saved favorites", |_| saved(env, kind) == want);
}

fn favorites_loaded(cx: &mut TestAppContext) {
    support::wait_real(cx, "the favorites", |cx| {
        cx.update(|cx| Favorites::global(cx).is_some_and(|f| f.read(cx).is_loaded()))
    });
}

/// FlawHUD (7) and ToonHUD (8) on the GameBanana tab, ToonHUD starred before the page opened.
fn gb_huds(
    cx: &mut TestAppContext,
    env: &support::Env,
    server: &support::StoreServer,
) -> (AnyWindowHandle, Entity<HudStorePage>) {
    let (win, page) = support::store_window(
        cx,
        env,
        server,
        |env| {
            support::seed_gb_huds(env, &[(7, "FlawHUD"), (8, "ToonHUD")]);
            star_row(env, "huds_gb", "gb", "8", "ToonHUD");
        },
        HudStorePage::new,
    );
    support::click_id(cx, win, ids::HUD_STORE_TAB_GAMEBANANA);
    let tab = cx
        .update(|cx| page.read(cx).gamebanana())
        .expect("the GameBanana tab");
    support::wait_real(cx, "the grid", |cx| {
        cx.update(|cx| tab.read(cx).grid().read(cx).is_loaded())
    });
    favorites_loaded(cx);
    support::settle(cx, win);
    (win, page)
}

fn star_label(cx: &mut TestAppContext, win: AnyWindowHandle, id: u64) -> Option<String> {
    support::label_of(cx, win, ids::store_favorite(GB, &gb(id)))
}

#[gpui_kit::test]
fn a_star_click_saves_the_favorite_without_opening_the_card(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, _page) = gb_huds(cx, &env, &server);
    assert_eq!(star_label(cx, win, 7).as_deref(), Some("Add to favorites"));
    assert_eq!(
        star_label(cx, win, 8).as_deref(),
        Some("Remove from favorites")
    );
    support::click_id(cx, win, ids::store_favorite(GB, &gb(7)));
    wait_saved(cx, &env, "huds_gb", &["7", "8"]);
    assert!(!support::present(cx, win, ids::STORE_DETAIL));
    assert_eq!(
        star_label(cx, win, 7).as_deref(),
        Some("Remove from favorites")
    );
}

#[gpui_kit::test]
fn enter_and_space_toggle_a_focused_star(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, _page) = gb_huds(cx, &env, &server);
    support::tab_to(cx, win, ids::store_favorite(GB, &gb(7)), 128);
    support::press(cx, win, "enter");
    wait_saved(cx, &env, "huds_gb", &["7", "8"]);
    support::press(cx, win, "space");
    wait_saved(cx, &env, "huds_gb", &["8"]);
    assert!(!support::present(cx, win, ids::STORE_DETAIL));
}

#[gpui_kit::test]
fn a_failed_write_reverts_the_star_and_toasts(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, _page) = gb_huds(cx, &env, &server);
    rusqlite::Connection::open(env.data.db_path())
        .unwrap()
        .execute_batch("DROP TABLE store_favorites;")
        .unwrap();
    support::click_id(cx, win, ids::store_favorite(GB, &gb(7)));
    support::wait_real(cx, "the toast", |cx| support::present(cx, win, ids::TOAST));
    let toasts = support::toast_labels(cx, win);
    assert!(
        toasts.iter().any(|t| t == "Couldn't save your favorites"),
        "{toasts:?}"
    );
    assert_eq!(star_label(cx, win, 7).as_deref(), Some("Add to favorites"));
    let starred = cx.update(|cx| Favorites::global(cx).unwrap().read(cx).contains(GB, &gb(7)));
    assert!(!starred);
}

#[gpui_kit::test]
fn the_detail_header_star_toggles_the_same_favorite(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, _page) = gb_huds(cx, &env, &server);
    support::click_id(cx, win, ids::store_card(GB, &gb(7)));
    support::wait_real(cx, "the detail star", |cx| {
        support::present(cx, win, ids::store_detail_favorite(GB, &gb(7)))
    });
    support::click_id(cx, win, ids::store_detail_favorite(GB, &gb(7)));
    wait_saved(cx, &env, "huds_gb", &["7", "8"]);
    assert!(
        support::present(cx, win, ids::STORE_DETAIL),
        "the dialog stays open"
    );
}

#[gpui_kit::test]
fn a_sound_card_has_its_star(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = support::sound_store_window(cx, &env, &server, |env| {
        support::seed_sounds(env, &[(3, "Blip", "hitsound", None)]);
    });
    favorites_loaded(cx);
    let id = ids::store_favorite(StoreKind::Sounds, &gb(3));
    assert_eq!(
        support::label_of(cx, w.win, id).as_deref(),
        Some("Add to favorites")
    );
}

#[gpui_kit::test]
fn a_grid_without_the_favorites_entity_still_loads(cx: &mut TestAppContext) {
    let env = support::env();
    let (win, grid) =
        support::store_grid_window(cx, &env, StoreGridConfig::new(StoreKind::Sounds), |env| {
            support::seed_sounds(env, &[(1, "Ding", "hitsound", None)])
        });
    support::wait_real(cx, "the grid", |cx| {
        cx.update(|cx| grid.read(cx).is_loaded())
    });
    support::settle(cx, win);
    assert!(cx.update(|cx| Favorites::global(cx).is_none()));
    assert_eq!(cx.update(|cx| grid.read(cx).cards().len()), 1);
}

/// Clicks `id` `times` times inside one window update, so no write can finish in between.
fn click_burst(cx: &mut TestAppContext, win: AnyWindowHandle, id: ElementId, times: usize) {
    support::settle(cx, win);
    cx.update_window(win, |_, w, cx| {
        for _ in 0..times {
            w.click(id.clone(), cx);
        }
    })
    .unwrap();
    support::wait_real(cx, "the favorites to save", |cx| {
        cx.update(|cx| !Favorites::global(cx).unwrap().read(cx).is_saving())
    });
    support::settle(cx, win);
}

fn starred(cx: &mut TestAppContext, id: u64) -> bool {
    cx.update(|cx| {
        Favorites::global(cx)
            .unwrap()
            .read(cx)
            .contains(GB, &gb(id))
    })
}

#[gpui_kit::test]
fn quick_clicks_save_the_last_state_in_click_order(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, _page) = gb_huds(cx, &env, &server);
    let star = ids::store_favorite(GB, &gb(7));
    click_burst(cx, win, star.clone(), 2);
    assert_eq!(saved(&env, "huds_gb"), ["8"]);
    assert_eq!(star_label(cx, win, 7).as_deref(), Some("Add to favorites"));
    assert!(!starred(cx, 7));
    click_burst(cx, win, star, 3);
    assert_eq!(saved(&env, "huds_gb"), ["7", "8"]);
    assert_eq!(
        star_label(cx, win, 7).as_deref(),
        Some("Remove from favorites")
    );
    assert!(starred(cx, 7));
}
