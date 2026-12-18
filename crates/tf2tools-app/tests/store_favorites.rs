//! Store favorites in the app: the star, the Favorites toggle and the vanished section.

use std::rc::Rc;

use crate::support;

use gpui_kit::div;
use gpui_kit::prelude::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, ElementId, Entity, TestAppContext};
use tf2tools_app::favorites::Favorites;
use tf2tools_app::ids;
use tf2tools_app::pages::hud_store::curated::Os;
use tf2tools_app::pages::hud_store::curated_tab::CuratedTab;
use tf2tools_app::pages::hud_store::{HudStorePage, HudStoreSource};
use tf2tools_app::services::Tf2State;
use tf2tools_app::shell::route::Page;
use tf2tools_app::store_grid::{CardRenderer, StoreGrid, StoreGridConfig};
use tf2tools_core::{AddonName, GbId, StoreItemId, StoreKind, Tf2Install};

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

/// A starred GameBanana map, as the Maps page's stars store it.
pub fn star_map_row(env: &support::Env, id: u64) {
    rusqlite::Connection::open(env.data.db_path())
        .unwrap()
        .execute(
            "INSERT INTO store_favorites (kind, source, item_key, name, section, added_at)
             VALUES ('addons', 'gb', ?1, 'a map', 'maps', 1)",
            [id.to_string()],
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
    support::click_id(
        cx,
        win,
        ids::store_source_chip(Page::HudStore, "gamebanana"),
    );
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

/// Sounds 1-4 (likes = id), 4 tagged "Pack"; 2, 4 and the vanished 9 starred; synced once.
/// The grid talks to `server`, so the vanished card's check never leaves the machine.
fn sound_grid(
    cx: &mut TestAppContext,
    env: &support::Env,
    server: &support::StoreServer,
    starred: bool,
) -> (AnyWindowHandle, Entity<StoreGrid>) {
    let render: CardRenderer =
        Rc::new(|card, _, _, _| div().child(card.name.clone()).into_any_element());
    let (win, page) = support::store_window(
        cx,
        env,
        server,
        move |env| {
            support::seed_sounds(
                env,
                &[
                    (1, "Ding", "hitsound", None),
                    (2, "Boom", "killsound", None),
                    (3, "Blip", "hitsound", None),
                    (4, "Hum", "sound", None),
                ],
            );
            support::set_gb_tags(env, "store_sounds", 4, &["Pack"]);
            if starred {
                for (key, name) in [("2", "Boom"), ("4", "Hum"), ("9", "Gone Sound")] {
                    star_row(env, "sounds", "gb", key, name);
                }
            }
            rusqlite::Connection::open(env.data.db_path())
                .unwrap()
                .execute(
                    "INSERT INTO store_cache_meta (key, value) VALUES ('sounds_last_synced', 'x')",
                    [],
                )
                .unwrap();
        },
        move |window, cx| {
            support::TestPage::around(
                window,
                cx,
                move |w, cx| StoreGrid::new(StoreGridConfig::new(StoreKind::Sounds), render, w, cx),
                StoreGrid::set_page,
            )
        },
    );
    let grid = cx.update(|cx| page.read(cx).child.clone());
    wait_ids_loaded(cx, &grid);
    favorites_loaded(cx);
    support::settle(cx, win);
    (win, grid)
}

fn wait_ids_loaded(cx: &mut TestAppContext, grid: &Entity<StoreGrid>) {
    support::wait_real(cx, "the grid", |cx| {
        cx.update(|cx| grid.read(cx).is_loaded() && !grid.read(cx).is_loading())
    });
}

fn shown_ids(cx: &mut TestAppContext, grid: &Entity<StoreGrid>) -> Vec<u64> {
    let mut ids: Vec<u64> = cx.update(|cx| {
        grid.read(cx)
            .cards()
            .iter()
            .filter_map(|c| match &c.id {
                StoreItemId::GameBanana(id) => Some(id.get()),
                _ => None,
            })
            .collect()
    });
    ids.sort_unstable();
    ids
}

fn wait_shown(cx: &mut TestAppContext, grid: &Entity<StoreGrid>, want: &[u64]) {
    support::wait_real(cx, "the filtered grid", |cx| {
        let done = cx.update(|cx| !grid.read(cx).is_loading());
        done && shown_ids(cx, grid) == want
    });
}

const S: StoreKind = StoreKind::Sounds;

#[gpui_kit::test]
fn the_favorites_toggle_shows_only_starred_cards_and_the_vanished_one(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, grid) = sound_grid(cx, &env, &server, true);
    assert_eq!(
        support::label_of(cx, win, ids::store_favorites_filter(S)).as_deref(),
        Some("Favorites")
    );
    assert!(!support::present(cx, win, ids::store_missing_favorites(S)));
    support::click_id(cx, win, ids::store_favorites_filter(S));
    wait_shown(cx, &grid, &[2, 4]);
    assert!(cx.update(|cx| grid.read(cx).favorites_only()));
    support::wait_real(cx, "the vanished section", |cx| {
        support::present(cx, win, ids::store_missing_favorites(S))
    });
    assert!(support::present(
        cx,
        win,
        ids::store_missing_card(S, &gb(9))
    ));
    assert!(support::present(cx, win, ids::store_favorite(S, &gb(9))));
    assert!(support::present(
        cx,
        win,
        ids::store_missing_open(S, &gb(9))
    ));
}

#[gpui_kit::test]
fn a_long_vanished_list_scrolls_in_a_capped_section(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, grid) = sound_grid(cx, &env, &server, true);
    for key in 100..140 {
        star_row(&env, "sounds", "gb", &key.to_string(), "Gone");
    }
    cx.update(|cx| grid.update(cx, |g, cx| g.set_favorites_only(true, cx)));
    support::wait_real(cx, "the long vanished list", |cx| {
        support::present(cx, win, ids::store_missing_card(S, &gb(139)))
    });
    let section = support::bounds_of(cx, win, ids::store_missing_favorites(S)).unwrap();
    assert!(
        section.size.height < gpui_kit::px(360.),
        "the section grew to {:?}",
        section.size.height
    );
}

#[gpui_kit::test]
fn favorites_and_with_the_tag_and_the_tag_hides_the_vanished_section(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, grid) = sound_grid(cx, &env, &server, true);
    cx.update(|cx| grid.update(cx, |g, cx| g.set_favorites_only(true, cx)));
    cx.update(|cx| grid.update(cx, |g, cx| g.set_tag(Some("Pack".into()), cx)));
    wait_shown(cx, &grid, &[4]);
    assert!(!support::present(cx, win, ids::store_missing_favorites(S)));
    assert!(cx.update(|cx| grid.read(cx).missing().is_empty()));
}

#[gpui_kit::test]
fn clear_drops_the_tag_and_the_favorites_filter(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, grid) = sound_grid(cx, &env, &server, true);
    cx.update(|cx| grid.update(cx, |g, cx| g.set_favorites_only(true, cx)));
    cx.update(|cx| grid.update(cx, |g, cx| g.set_tag(Some("Nope".into()), cx)));
    wait_shown(cx, &grid, &[]);
    assert_eq!(
        support::label_of(cx, win, ids::STORE_EMPTY_CLEAR).as_deref(),
        Some("Clear filters")
    );
    support::click_id(cx, win, ids::STORE_EMPTY_CLEAR);
    wait_shown(cx, &grid, &[1, 2, 3, 4]);
    assert!(!cx.update(|cx| grid.read(cx).favorites_only()));
}

#[gpui_kit::test]
fn no_favorites_says_so_and_how_to_add_one(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, grid) = sound_grid(cx, &env, &server, false);
    support::click_id(cx, win, ids::store_favorites_filter(S));
    wait_shown(cx, &grid, &[]);
    assert_eq!(
        support::label_of(cx, win, ids::STORE_EMPTY).as_deref(),
        Some("No favorites yet")
    );
    assert_eq!(
        support::label_of(cx, win, ids::STORE_EMPTY_HINT).as_deref(),
        Some("Click the star on a card to keep it here.")
    );
}

#[gpui_kit::test]
fn unstarring_in_the_favorites_view_keeps_the_card_until_the_next_query(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, grid) = sound_grid(cx, &env, &server, true);
    cx.update(|cx| grid.update(cx, |g, cx| g.set_favorites_only(true, cx)));
    wait_shown(cx, &grid, &[2, 4]);
    cx.update(|cx| {
        let favorites = Favorites::global(cx).unwrap();
        let boom = favorites.read(cx).get(S, &gb(2)).cloned().unwrap();
        favorites.update(cx, |f, cx| f.toggle(boom, win, cx));
    });
    wait_saved(cx, &env, "sounds", &["4", "9"]);
    support::settle(cx, win);
    assert_eq!(shown_ids(cx, &grid), [2, 4]);
    cx.update(|cx| grid.update(cx, |g, cx| g.set_favorites_only(false, cx)));
    wait_shown(cx, &grid, &[1, 2, 3, 4]);
    cx.update(|cx| grid.update(cx, |g, cx| g.set_favorites_only(true, cx)));
    wait_shown(cx, &grid, &[4]);
}

#[gpui_kit::test]
fn a_vanished_card_opens_its_dialog_and_checks(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_status("/apiv11/Sound/9/ProfilePage", 404);
    let (win, grid) = sound_grid(cx, &env, &server, true);
    cx.update(|cx| grid.update(cx, |g, cx| g.set_favorites_only(true, cx)));
    support::wait_real(cx, "the vanished card", |cx| {
        support::present(cx, win, ids::store_missing_card(S, &gb(9)))
    });
    support::click_id(cx, win, ids::store_missing_card(S, &gb(9)));
    support::wait_real(cx, "the check", |cx| {
        support::label_of(cx, win, ids::STORE_DETAIL_CHECK).as_deref()
            == Some("No longer available.")
    });
}

const CUR: StoreKind = StoreKind::CuratedHuds;

fn cur(id: &str) -> StoreItemId {
    StoreItemId::Curated(id.into())
}

/// rayshud and budhud in the curated store; budhud and the vanished gonehud starred.
fn curated(
    cx: &mut TestAppContext,
    env: &support::Env,
    server: &support::StoreServer,
) -> (AnyWindowHandle, Entity<CuratedTab>) {
    let (win, page) = support::store_window(
        cx,
        env,
        server,
        |env| {
            for id in ["budhud", "rayshud"] {
                support::seed_curated(
                    env,
                    id,
                    id,
                    "a",
                    None,
                    r#"{"traits":{"os":["windows","mac","linux"]}}"#,
                );
            }
            star_row(env, "curated", "curated", "budhud", "budhud");
            star_row(env, "curated", "curated", "gonehud", "GoneHUD");
            rusqlite::Connection::open(env.data.db_path())
                .unwrap()
                .execute(
                    "INSERT INTO store_cache_meta (key, value) VALUES ('curated_last_synced', 'x')",
                    [],
                )
                .unwrap();
        },
        |w, cx| HudStorePage::showing(HudStoreSource::Curated, w, cx),
    );
    let tab = cx
        .update(|cx| page.read(cx).curated())
        .expect("the curated tab");
    support::wait_real(cx, "the curated list", |cx| {
        cx.update(|cx| tab.read(cx).is_loaded())
    });
    favorites_loaded(cx);
    support::settle(cx, win);
    (win, tab)
}

fn shown_huds(cx: &mut TestAppContext, tab: &Entity<CuratedTab>) -> Vec<String> {
    let mut ids = cx.update(|cx| tab.read(cx).shown_ids());
    ids.sort();
    ids
}

#[gpui_kit::test]
fn curated_stars_filter_and_list_the_vanished_hud(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, tab) = curated(cx, &env, &server);
    assert_eq!(
        support::label_of(cx, win, ids::store_favorite(CUR, &cur("rayshud"))).as_deref(),
        Some("Add to favorites")
    );
    support::click_id(cx, win, ids::store_favorites_filter(CUR));
    support::wait_real(cx, "the starred HUDs", |cx| {
        shown_huds(cx, &tab) == ["budhud"]
    });
    support::wait_real(cx, "the vanished HUD", |cx| {
        support::present(cx, win, ids::store_missing_card(CUR, &cur("gonehud")))
    });
    assert!(support::present(cx, win, ids::STORE_FILTER_CLEAR));
    support::click_id(cx, win, ids::STORE_FILTER_CLEAR);
    support::wait_real(cx, "every HUD", |cx| shown_huds(cx, &tab).len() == 2);
    assert!(!cx.update(|cx| tab.read(cx).favorites_only()));
    assert!(!support::present(
        cx,
        win,
        ids::store_missing_favorites(CUR)
    ));
    support::click_id(cx, win, ids::store_favorite(CUR, &cur("rayshud")));
    wait_saved(cx, &env, "curated", &["budhud", "gonehud", "rayshud"]);
    assert!(
        !support::present(cx, win, ids::STORE_DETAIL),
        "the star does not open the card"
    );
}

#[gpui_kit::test]
fn a_curated_facet_hides_the_vanished_section(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, tab) = curated(cx, &env, &server);
    cx.update(|cx| tab.update(cx, |t, cx| t.set_favorites_only(true, cx)));
    support::wait_real(cx, "the vanished HUD", |cx| {
        cx.update(|cx| tab.read(cx).missing().len()) == 1
    });
    // Not the host's OS: that one starts selected, and a click would only clear it.
    let other = Os::ALL.into_iter().find(|os| *os != Os::current()).unwrap();
    support::click_id(cx, win, ids::store_filter_os(other.key()));
    support::wait_real(cx, "the section gone", |cx| {
        cx.update(|cx| tab.read(cx).missing().is_empty())
    });
    assert!(!support::present(
        cx,
        win,
        ids::store_missing_favorites(CUR)
    ));
}

#[gpui_kit::test]
fn a_vanished_card_shows_a_byline_only_with_an_author(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, tab) = curated(cx, &env, &server);
    rusqlite::Connection::open(env.data.db_path())
        .unwrap()
        .execute(
            "INSERT INTO store_favorites (kind, source, item_key, name, author, added_at)
             VALUES ('curated', 'curated', 'lefthud', 'LeftHUD', 'vex', 2)",
            [],
        )
        .unwrap();
    cx.update(|cx| tab.update(cx, |t, cx| t.set_favorites_only(true, cx)));
    support::wait_real(cx, "both vanished HUDs", |cx| {
        cx.update(|cx| tab.read(cx).missing().len()) == 2
    });
    support::settle(cx, win);
    assert_eq!(
        support::label_of(cx, win, ids::store_missing_author(CUR, &cur("lefthud"))).as_deref(),
        Some("by vex")
    );
    assert!(!support::present(
        cx,
        win,
        ids::store_missing_author(CUR, &cur("gonehud"))
    ));
}

const LOW: &str = "mastercomfig-addon-low-memory.vpk";
const FLAT: &str = "mastercomfig-addon-flat-mouse.vpk";
const GONE: &str = "mastercomfig-addon-gone.vpk";

fn addon(asset: &str) -> StoreItemId {
    StoreItemId::Addon(AddonName::new(asset).unwrap())
}

#[gpui_kit::test]
fn mastercomfig_stars_filter_and_list_the_vanished_addon(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let uri = server.uri();
    let state = Tf2State::Found(Tf2Install::from_path(&env.game).unwrap());
    let w = support::addon_store_window(cx, &env, &server, state, move |env, _| {
        support::seed_addons(
            env,
            &uri,
            &[
                (FLAT, "Flat Mouse", "9.100.1"),
                (LOW, "Low Memory", "9.100.1"),
            ],
        );
        star_row(env, "addons", "addon", LOW, "Low Memory");
        star_row(env, "addons", "addon", GONE, "Gone");
        rusqlite::Connection::open(env.data.db_path())
            .unwrap()
            .execute(
                "INSERT INTO store_cache_meta (key, value) VALUES ('addons_last_synced', 'x')",
                [],
            )
            .unwrap();
    });
    favorites_loaded(cx);
    let a = StoreKind::Addons;
    assert_eq!(
        support::label_of(cx, w.win, ids::store_favorite(a, &addon(LOW))).as_deref(),
        Some("Remove from favorites")
    );
    support::click_id(cx, w.win, ids::store_favorites_filter(a));
    support::wait_real(cx, "the starred add-ons", |cx| {
        cx.update(|cx| w.page.read(cx).shown_items(cx)) == [addon(LOW)]
    });
    support::wait_real(cx, "the vanished add-on", |cx| {
        support::present(cx, w.win, ids::store_missing_card(a, &addon(GONE)))
    });
    support::click_id(cx, w.win, ids::store_favorite(a, &addon(LOW)));
    wait_saved(cx, &env, "addons", &[GONE]);
    assert_eq!(
        cx.update(|cx| w.page.read(cx).shown_items(cx)),
        [addon(LOW)],
        "an unstarred card stays until the view is rebuilt"
    );
    support::click_id(cx, w.win, ids::store_favorites_filter(a));
    support::wait_real(cx, "every add-on", |cx| {
        cx.update(|cx| w.page.read(cx).shown_items(cx)).len() == 2
    });
}

#[gpui_kit::test]
fn no_starred_mastercomfig_addon_says_there_are_no_favorites_yet(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let uri = server.uri();
    let state = Tf2State::Found(Tf2Install::from_path(&env.game).unwrap());
    let w = support::addon_store_window(cx, &env, &server, state, move |env, _| {
        support::seed_addons(env, &uri, &[(FLAT, "Flat Mouse", "9.100.1")]);
    });
    favorites_loaded(cx);
    support::click_id(cx, w.win, ids::store_favorites_filter(StoreKind::Addons));
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_EMPTY).as_deref(),
        Some("No favorites yet")
    );
}

// A starred map is an Addons favorite too, but it is no mastercomfig add-on.
#[gpui_kit::test]
fn with_only_a_map_starred_the_mastercomfig_favorites_view_says_none_yet(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let uri = server.uri();
    let state = Tf2State::Found(Tf2Install::from_path(&env.game).unwrap());
    let w = support::addon_store_window(cx, &env, &server, state, move |env, _| {
        support::seed_addons(env, &uri, &[(FLAT, "Flat Mouse", "9.100.1")]);
        star_map_row(env, 10);
    });
    favorites_loaded(cx);
    support::click_id(cx, w.win, ids::store_favorites_filter(StoreKind::Addons));
    support::wait_real(cx, "the empty favorites view", |cx| {
        support::present(cx, w.win, ids::STORE_EMPTY)
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_EMPTY).as_deref(),
        Some("No favorites yet")
    );
}
