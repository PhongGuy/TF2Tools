use crate::support;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ScrollDelta, TestAppContext, point, px, size};
use tf2tools_app::ids;
use tf2tools_app::pages::addon_store::InfoLink;
use tf2tools_app::pages::addon_store::mastercomfig_tab::{MC_CARD_HEIGHT, MastercomfigTab};
use tf2tools_app::services::Tf2State;
use tf2tools_app::shell::route::Page;
use tf2tools_app::sync::SyncSummary;
use tf2tools_core::{AddonName, StoreItemId, StoreKind, Tf2Install};

const A: StoreKind = StoreKind::Addons;
const FLAT: &str = "mastercomfig-addon-flat-mouse.vpk";
const LOW: &str = "mastercomfig-addon-low-memory.vpk";
const TUT: &str = "mastercomfig-addon-no-tutorial.vpk";
const PYRO: &str = "mastercomfig-addon-no-pyroland.vpk";

fn addon(asset: &str) -> StoreItemId {
    StoreItemId::Addon(AddonName::new(asset).unwrap())
}

fn found(env: &support::Env) -> Tf2State {
    Tf2State::Found(Tf2Install::from_path(&env.game).unwrap())
}

/// Three store addons; Low Memory in the library, No Tutorial installed.
fn seed(uri: String) -> impl FnOnce(&support::Env, &tf2tools_app::services::Services) {
    move |env, s| {
        support::seed_addons(
            env,
            &uri,
            &[
                (FLAT, "Flat Mouse", "9.100.1"),
                (LOW, "Low Memory", "9.100.1"),
                (TUT, "No Tutorial", "9.100.1"),
            ],
        );
        let vpk = support::vpk_bytes(&[("cfg/addons/x.cfg", b"v1".as_slice())]);
        support::seed_library_addon(s, env, LOW, "9.100.1", &vpk, false);
        support::seed_library_addon(s, env, TUT, "9.100.1", &vpk, true);
    }
}

#[gpui_kit::test]
fn the_page_shows_v5_s_header_and_card_states(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::addon_store_window(cx, &env, &server, found(&env), seed(server.uri()));
    for asset in [FLAT, LOW, TUT] {
        assert!(
            support::present(cx, w.win, ids::store_card(A, &addon(asset))),
            "card {asset}"
        );
    }
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_STORE_TAG).as_deref(),
        Some("9.100.1")
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_REFRESH).as_deref(),
        Some("Refresh")
    );
    assert!(support::present(cx, w.win, ids::ADDON_STORE_INFO));
    support::assert_starts_under_top_bar(
        cx,
        w.win,
        ids::page(Page::AddonStore),
        ids::store_source_chip(Page::AddonStore, "mastercomfig"),
    );
    assert!(!support::present(cx, w.win, ids::ADDON_STORE_NO_TF2));
    assert_eq!(
        support::label_of(cx, w.win, ids::store_download(A, &addon(FLAT))).as_deref(),
        Some("Download")
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::store_state(A, &addon(LOW))).as_deref(),
        Some("In Library")
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::store_state(A, &addon(TUT))).as_deref(),
        Some("In TF2")
    );
    assert!(
        !support::present(cx, w.win, ids::store_download(A, &addon(TUT))),
        "a badge, not a button"
    );
}

#[gpui_kit::test]
fn the_installed_check_is_v5_s_16_px(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::addon_store_window(cx, &env, &server, found(&env), seed(server.uri()));
    let check = support::bounds_of(cx, w.win, ids::store_check(A, &addon(TUT))).expect("installed");
    assert_eq!((check.size.width, check.size.height), (px(16.), px(16.)));
    assert!(
        !support::present(cx, w.win, ids::store_check(A, &addon(LOW))),
        "in the library, not installed"
    );
}

/// The three addons, none in the library, so every card has the same Download footer.
fn seed_store_only(uri: String) -> impl FnOnce(&support::Env, &tf2tools_app::services::Services) {
    move |env, _| {
        support::seed_addons(
            env,
            &uri,
            &[
                (FLAT, "Flat Mouse", "9.100.1"),
                (LOW, "Low Memory", "9.100.1"),
                (TUT, "No Tutorial", "9.100.1"),
            ],
        )
    }
}

// v5's store AddonCard is the library card plus its stats line: py-6 and gap-6, a pb-2 header,
// a pb-2 content ending at the 16 px stats line, so a card is as tall as what it holds.
#[gpui_kit::test]
fn addon_store_cards_size_to_their_content(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::addon_store_window(
        cx,
        &env,
        &server,
        found(&env),
        seed_store_only(server.uri()),
    );
    let id = addon(FLAT);
    support::assert_full_width_download(
        cx,
        w.win,
        ids::store_card(A, &id),
        ids::store_download(A, &id),
    );
    let win = w.win;
    let at = |cx: &mut TestAppContext, el: gpui_kit::ElementId| {
        support::bounds_of(cx, win, el).expect("drawn")
    };
    let card = at(cx, ids::store_card(A, &id));
    let name = at(cx, ids::store_card_name(A, &id));
    let tag = at(cx, ids::store_release_tag(A, &id));
    let desc = at(cx, ids::store_description(A, &id));
    let button = at(cx, ids::store_download(A, &id));
    assert_eq!(
        name.top() - card.top(),
        px(25.),
        "the 1 px border plus py-6"
    );
    assert_eq!(
        tag.top() - name.bottom(),
        px(4.),
        "the pill's row sits gap-1 under the name"
    );
    assert_eq!(desc.top() - tag.bottom(), px(32.), "header pb-2 then gap-6");
    // mt-2, the 16 px stats line, content pb-2, gap-6: nothing else above Download.
    assert_eq!(button.top() - desc.bottom(), px(56.));
    for asset in [LOW, TUT] {
        let other = at(cx, ids::store_card(A, &addon(asset)));
        assert_eq!(
            (other.top(), other.size.height),
            (card.top(), card.size.height),
            "{asset} shares the row"
        );
    }
}

// A long name keeps the header row to itself; the release pill sits on its own line below.
#[gpui_kit::test]
fn a_long_addon_name_gets_the_header_and_the_version_its_own_line(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let uri = server.uri();
    let w = support::addon_store_window(cx, &env, &server, found(&env), move |env, _| {
        support::seed_addons(
            env,
            &uri,
            &[
                (FLAT, "Transparent Viewmodels Everywhere", "9.100.1"),
                (LOW, "Low Memory", "9.100.1"),
            ],
        )
    });
    let win = w.win;
    let at = |cx: &mut TestAppContext, el: gpui_kit::ElementId| {
        support::bounds_of(cx, win, el).expect("drawn")
    };
    let id = addon(FLAT);
    let card = at(cx, ids::store_card(A, &id));
    let name = at(cx, ids::store_card_name(A, &id));
    let tag = at(cx, ids::store_release_tag(A, &id));
    let star = at(cx, ids::store_favorite(A, &id));
    assert!(
        tag.top() >= name.bottom(),
        "the version sits under the name: {name:?} {tag:?}"
    );
    assert!(
        star.left() - name.right() <= px(8.),
        "only the gap before the star: {name:?} {star:?}"
    );
    assert!(
        name.size.width >= card.size.width * 0.6,
        "the name has most of the card: {name:?} in {card:?}"
    );
}

// The store renders every card unvirtualized and the page scrolls the long list. The wheel goes
// over the first card: the grid runs past the window, so its center is off screen.
#[gpui_kit::test]
fn a_long_addon_store_scrolls(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let assets: Vec<String> = (0..30)
        .map(|i| format!("mastercomfig-addon-a{i:02}.vpk"))
        .collect();
    let uri = server.uri();
    let rows = assets.clone();
    let w = support::addon_store_window(cx, &env, &server, found(&env), move |env, _| {
        let rows: Vec<(&str, &str, &str)> = rows
            .iter()
            .map(|a| (a.as_str(), "Addon", "9.100.1"))
            .collect();
        support::seed_addons(env, &uri, &rows);
    });
    let first = ids::store_card(A, &addon(&assets[0]));
    let before = support::bounds_of(cx, w.win, first.clone()).expect("drawn");
    cx.update_window(w.win, |_, win, cx| {
        let down = ScrollDelta::Pixels(point(px(0.), px(-500.)));
        win.scroll(first.clone(), down, cx)
    })
    .unwrap();
    let after = support::bounds_of(cx, w.win, first).expect("drawn");
    assert_eq!(before.top() - after.top(), px(500.));
}

// A wide window shows four cards to a row, as every other store does.
#[gpui_kit::test]
fn mastercomfig_shows_four_columns_when_wide(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let assets: Vec<String> = (0..6)
        .map(|i| format!("mastercomfig-addon-a{i:02}.vpk"))
        .collect();
    let uri = server.uri();
    let rows = assets.clone();
    let w = support::addon_store_window(cx, &env, &server, found(&env), move |env, _| {
        let rows: Vec<(&str, &str, &str)> = rows
            .iter()
            .map(|a| (a.as_str(), "Addon", "9.100.1"))
            .collect();
        support::seed_addons(env, &uri, &rows);
    });
    cx.simulate_window_resize(w.win, size(px(1400.), px(900.)));
    let mut cards: Vec<_> = assets
        .iter()
        .map(|a| support::bounds_of(cx, w.win, ids::store_card(A, &addon(a))).expect("a card"))
        .collect();
    cards.sort_by(|a, b| {
        (a.top(), a.left())
            .partial_cmp(&(b.top(), b.left()))
            .unwrap()
    });
    for card in &cards[1..4] {
        assert_eq!(card.top(), cards[0].top(), "four share the first row");
    }
    assert!(cards[3].left() > cards[2].left());
    assert!(cards[4].top() > cards[0].top(), "the fifth starts row two");
    assert_eq!(cards[4].left(), cards[0].left());
    // At v5's 1200 px the grid keeps three columns.
    cx.simulate_window_resize(w.win, size(px(1200.), px(900.)));
    let mut tops: Vec<_> = assets
        .iter()
        .map(|a| support::bounds_of(cx, w.win, ids::store_card(A, &addon(a))).expect("a card"))
        .map(|b| b.top())
        .collect();
    tops.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(tops[2], tops[0]);
    assert!(tops[3] > tops[0], "three to a row at 1200 px");
}

// In the real shell the default 1200 px window keeps three 272 px cards to a row; four start
// at 1280 px, where a card is 220 px wide. At both, every part of a card stays inside it.
#[gpui_kit::test]
fn mastercomfig_cards_hold_their_parts_at_the_default_and_the_first_four_column_width(
    cx: &mut TestAppContext,
) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = support::maps::maps_shell(cx, &env, &server);
    let assets: Vec<String> = (0..6)
        .map(|i| format!("mastercomfig-addon-a{i:02}.vpk"))
        .collect();
    let names = [
        "Flat Mouse",
        "Low Memory",
        "No Tutorial",
        "Disable Pyroland Vision",
        "Transparent Viewmodels",
        "Null Canceling Movement",
    ];
    let rows: Vec<(&str, &str, &str)> = assets
        .iter()
        .zip(names)
        .map(|(asset, name)| (asset.as_str(), name, "9.100.1"))
        .collect();
    support::seed_addons(&env, &server.uri(), &rows);
    support::click_nav(cx, s.win, Page::AddonStore);
    support::click_id(
        cx,
        s.win,
        ids::store_source_chip(Page::AddonStore, "mastercomfig"),
    );
    let first = ids::store_card(A, &addon(&assets[0]));
    support::wait_real(cx, "the cards", |cx| {
        support::present(cx, s.win, first.clone())
    });
    for (window, columns, width) in [(1200., 3, 272.), (1280., 4, 220.)] {
        cx.simulate_window_resize(s.win, size(px(window), px(900.)));
        let cards: Vec<_> = assets
            .iter()
            .map(|a| support::bounds_of(cx, s.win, ids::store_card(A, &addon(a))).expect("a card"))
            .collect();
        let mut tops: Vec<_> = cards.iter().map(|c| c.top()).collect();
        tops.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let top = tops[0];
        let in_first_row = cards.iter().filter(|c| c.top() == top).count();
        assert_eq!(in_first_row, columns, "columns at {window} px");
        for (asset, card) in assets.iter().zip(&cards) {
            assert!(
                (card.size.width - px(width)).abs() <= px(1.),
                "{card:?} at {window} px"
            );
            let id = addon(asset);
            let parts = [
                ids::store_card_name(A, &id),
                ids::store_release_tag(A, &id),
                ids::store_description(A, &id),
                ids::store_download(A, &id),
            ];
            for part in parts {
                let b = support::bounds_of(cx, s.win, part.clone())
                    .unwrap_or_else(|| panic!("{part:?} is not drawn"));
                assert!(
                    b.left() >= card.left()
                        && b.right() <= card.right()
                        && b.top() >= card.top()
                        && b.bottom() <= card.bottom(),
                    "{part:?} {b:?} leaves {card:?} at {window} px"
                );
            }
            // The footer button keeps its 32 px.
            let button = support::bounds_of(cx, s.win, ids::store_download(A, &id)).unwrap();
            assert_eq!(button.size.height, px(32.), "{button:?} at {window} px");
        }
    }
}

// The shared header: the release badge and subtitle first, Favorites on the next row at the
// left, then Refresh at the right edge; both still click.
#[gpui_kit::test]
fn the_header_stacks_the_intro_favorites_and_refresh(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (_hub, runs) = support::fake_hub(cx);
    let w = support::addon_store_window(cx, &env, &server, found(&env), seed(server.uri()));
    let header = support::bounds_of(cx, w.win, ids::STORE_HEADER).unwrap();
    let tag = support::bounds_of(cx, w.win, ids::ADDON_STORE_TAG).unwrap();
    let favorites = support::bounds_of(cx, w.win, ids::store_favorites_filter(A)).unwrap();
    let refresh = support::bounds_of(cx, w.win, ids::STORE_REFRESH).unwrap();
    assert!(tag.bottom() < favorites.top(), "{tag:?} {favorites:?}");
    assert_eq!(favorites.left(), header.left());
    assert_eq!(favorites.size.height, px(36.));
    assert!(
        favorites.bottom() < refresh.top(),
        "{favorites:?} {refresh:?}"
    );
    assert_eq!(refresh.right(), header.right());
    assert!(!support::present(cx, w.win, ids::STORE_SEARCH));
    support::click_id(cx, w.win, ids::store_favorites_filter(A));
    assert!(cx.update(|cx| w.page.read(cx).mastercomfig_favorites_only(cx)));
    support::click_id(cx, w.win, ids::store_favorites_filter(A));
    assert!(!cx.update(|cx| w.page.read(cx).mastercomfig_favorites_only(cx)));
    support::click_id(cx, w.win, ids::STORE_REFRESH);
    let run = runs
        .recv_timeout(Duration::from_secs(5))
        .expect("a sync run");
    assert_eq!((run.kind, run.force), (A, true));
    run.finish(Ok(SyncSummary::default()));
}

// v5's store skeletons sit in `grid-cols-1 sm:grid-cols-2 lg:grid-cols-3`.
#[gpui_kit::test]
fn the_addon_skeletons_follow_v5_s_responsive_columns(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (hub, _runs) = support::fake_hub(cx);
    let w = support::addon_store_window(cx, &env, &server, found(&env), |_, _| {});
    cx.update(|cx| hub.update(cx, |h, cx| h.start(A, false, cx)));
    support::next_repaint(cx);
    assert!(support::present(cx, w.win, ids::STORE_SYNCING));
    let win = w.win;
    for (width, columns) in [(1200., 3), (800., 2), (500., 1)] {
        cx.simulate_window_resize(win, size(px(width), px(900.)));
        let card = |cx: &mut TestAppContext, ix: usize| {
            support::bounds_of(cx, win, ids::skeleton_card(ix)).expect("a skeleton")
        };
        let first = card(cx, 0);
        let row_end = card(cx, columns - 1);
        let next = card(cx, columns);
        assert_eq!(row_end.top(), first.top(), "{width} px: {columns} to a row");
        assert!(
            next.top() > first.top(),
            "{width} px: skeleton {columns} starts row two"
        );
        assert_eq!(next.left(), first.left(), "{width} px");
    }
}

#[gpui_kit::test]
fn without_tf2_the_page_warns_and_nothing_reads_installed(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::addon_store_window(
        cx,
        &env,
        &server,
        Tf2State::Missing { saved: None },
        seed(server.uri()),
    );
    assert!(support::present(cx, w.win, ids::ADDON_STORE_NO_TF2));
    assert_eq!(
        support::label_of(cx, w.win, ids::store_state(A, &addon(TUT))).as_deref(),
        Some("In Library")
    );
}

#[gpui_kit::test]
fn an_empty_store_says_it_could_not_load(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::addon_store_window(cx, &env, &server, found(&env), |_, _| {});
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_EMPTY).as_deref(),
        Some("Could not load add-ons")
    );
    assert!(!support::present(cx, w.win, ids::ADDON_STORE_TAG));
}

#[gpui_kit::test]
fn a_failed_load_shows_the_inline_error_with_retry(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::addon_store_window(cx, &env, &server, found(&env), |env, _| {
        rusqlite::Connection::open(env.data.db_path())
            .unwrap()
            .execute("DROP TABLE store_addons", [])
            .unwrap();
    });
    assert!(support::present(cx, w.win, ids::STORE_ERROR));
    assert!(support::present(cx, w.win, ids::STORE_RETRY));
    assert!(!support::present(cx, w.win, ids::STORE_EMPTY));
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_ERROR).as_deref(),
        Some("TF2Tools couldn't read the store. Restart TF2Tools and try again.")
    );
}

#[gpui_kit::test]
fn refresh_forces_an_addon_sync_and_reloads_when_it_ends(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (_hub, runs) = support::fake_hub(cx);
    let w = support::addon_store_window(cx, &env, &server, found(&env), seed(server.uri()));
    support::click_id(cx, w.win, ids::STORE_REFRESH);
    let run = runs.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!((run.kind, run.force), (A, true));
    support::next_repaint(cx);
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_REFRESH).as_deref(),
        Some("Syncing...")
    );
    let before = cx.update(|cx| w.page.read(cx).reloads(cx));
    support::seed_addons(&env, &server.uri(), &[(PYRO, "No Pyroland", "9.100.1")]);
    run.finish(Ok(SyncSummary::default()));
    support::wait_hub(cx, "the reload", |cx| {
        support::present(cx, w.win, ids::store_card(A, &addon(PYRO)))
    });
    assert_eq!(
        cx.update(|cx| w.page.read(cx).reloads(cx)),
        before + 1,
        "one reload per run"
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_REFRESH).as_deref(),
        Some("Refresh")
    );
}

#[gpui_kit::test]
fn the_addon_store_is_a_real_page(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    assert!(!Page::AddonStore.is_placeholder());
    support::click_id(cx, s.win, ids::nav(Page::AddonStore));
    assert!(
        cx.update(|cx| s.shell.read(cx).addon_store_page())
            .is_some()
    );
    assert!(support::present(cx, s.win, ids::page(Page::AddonStore)));
    support::click_id(cx, s.win, ids::nav(Page::Huds));
    assert!(
        cx.update(|cx| s.shell.read(cx).addon_store_page())
            .is_none()
    );
}

// v5's info banner wraps its sentence onto a second line at 1200 px instead of running past the box.
#[gpui_kit::test]
fn the_info_banner_wraps_inside_its_box(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::addon_store_window(cx, &env, &server, found(&env), seed(server.uri()));
    let info = support::bounds_of(cx, w.win, ids::ADDON_STORE_INFO).unwrap();
    assert!(info.size.height > px(70.), "one-line banner: {info:?}");
}

#[gpui_kit::test]
fn refresh_is_v5_s_32_px(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::addon_store_window(cx, &env, &server, found(&env), seed(server.uri()));
    let b = support::bounds_of(cx, w.win, ids::STORE_REFRESH).unwrap();
    assert_eq!(b.size.height, px(32.));
}

#[test]
fn the_info_links_are_v5_s() {
    assert_eq!(
        InfoLink::Mastercomfig.url(),
        Some("https://mastercomfig.com")
    );
    assert_eq!(InfoLink::Addons.url(), None);
}

#[gpui_kit::test]
fn an_empty_store_shows_v5_s_wifi_off_card(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::addon_store_window(cx, &env, &server, found(&env), |_, _| {});
    let icon = support::bounds_of(cx, w.win, ids::STORE_EMPTY_ICON).expect("the icon");
    assert_eq!(icon.size.height, px(48.));
    let card = support::bounds_of(cx, w.win, ids::STORE_EMPTY_CARD).expect("the card");
    let title = support::bounds_of(cx, w.win, ids::STORE_EMPTY).unwrap();
    assert!(card.contains(&title.origin));
    assert!(!support::present(cx, w.win, ids::skeleton_card(0)));
    // v5 pads three layers (Card py-6, CardContent py-12, EmptyState py-12) inside a 1 px border.
    assert_eq!(icon.origin.y - card.origin.y, px(121.));
    assert_eq!(card.size.height, px(361.5));
}

#[gpui_kit::test]
fn a_sync_into_an_empty_store_shows_six_skeleton_cards(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (hub, _runs) = support::fake_hub(cx);
    let w = support::addon_store_window(cx, &env, &server, found(&env), |_, _| {});
    cx.update(|cx| hub.update(cx, |h, cx| h.start(A, false, cx)));
    support::next_repaint(cx);
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_SYNCING).as_deref(),
        Some("Syncing add-ons...")
    );
    for ix in 0..6 {
        assert!(support::present(cx, w.win, ids::skeleton_card(ix)), "{ix}");
    }
    assert!(!support::present(cx, w.win, ids::skeleton_card(6)));
    assert!(!support::present(cx, w.win, ids::STORE_EMPTY));
}

#[gpui_kit::test]
fn the_addons_link_opens_the_addons_page(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    support::click_id(cx, s.win, ids::nav(Page::AddonStore));
    let page = cx.update(|cx| s.shell.read(cx).addon_store_page()).unwrap();
    cx.update(|cx| page.update(cx, |p, cx| p.follow_info_link(InfoLink::Addons, cx)));
    support::settle(cx, s.win);
    assert_eq!(cx.update(|cx| s.shell.read(cx).page()), Page::Addons);
}

// The kit's Button exposes no a11y disabled flag, so the test reads what disabling does: a
// click while syncing starts nothing, and once the sync and its reload end a click starts a run.
#[gpui_kit::test]
fn refresh_is_disabled_while_syncing_and_enabled_after(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (_hub, runs) = support::fake_hub(cx);
    let w = support::addon_store_window(cx, &env, &server, found(&env), seed(server.uri()));
    support::click_id(cx, w.win, ids::STORE_REFRESH);
    let run = runs.recv_timeout(Duration::from_secs(5)).unwrap();
    support::next_repaint(cx);
    assert!(cx.update(|cx| w.page.read(cx).is_syncing(cx)));
    support::click_id(cx, w.win, ids::STORE_REFRESH);
    assert!(runs.try_recv().is_err(), "a syncing Refresh starts nothing");
    let before = cx.update(|cx| w.page.read(cx).reloads(cx));
    run.finish(Ok(SyncSummary::default()));
    support::wait_hub(cx, "the reload", |cx| {
        cx.update(|cx| w.page.read(cx).reloads(cx)) > before
    });
    assert!(!cx.update(|cx| w.page.read(cx).is_syncing(cx)));
    support::click_id(cx, w.win, ids::STORE_REFRESH);
    let again = runs
        .recv_timeout(Duration::from_secs(5))
        .expect("Refresh is enabled again");
    assert_eq!((again.kind, again.force), (A, true));
}

// v5 holds `syncing` until the post-sync load returns, so the empty card cannot flash between.
#[gpui_kit::test]
fn the_store_stays_syncing_until_the_post_sync_reload_lands(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (_hub, runs) = support::fake_hub(cx);
    let w = support::addon_store_window(cx, &env, &server, found(&env), |_, _| {});
    support::click_id(cx, w.win, ids::STORE_REFRESH);
    let run = runs.recv_timeout(Duration::from_secs(5)).unwrap();
    support::next_repaint(cx);
    assert!(cx.update(|cx| w.page.read(cx).is_syncing(cx)));
    let before = cx.update(|cx| w.page.read(cx).reloads(cx));
    let idle_before_reload = Rc::new(Cell::new(false));
    let seen = Rc::clone(&idle_before_reload);
    let _watch = cx.update(|cx| {
        cx.observe(&w.page, move |page, cx| {
            let page = page.read(cx);
            if !page.is_syncing(cx) && page.reloads(cx) == before {
                seen.set(true);
            }
        })
    });
    support::seed_addons(&env, &server.uri(), &[(PYRO, "No Pyroland", "9.100.1")]);
    run.finish(Ok(SyncSummary::default()));
    support::wait_hub(cx, "the reload", |cx| {
        cx.update(|cx| w.page.read(cx).reloads(cx)) > before
    });
    assert!(!idle_before_reload.get(), "idle before the reload landed");
    assert!(!cx.update(|cx| w.page.read(cx).is_syncing(cx)));
}

/// Thirty seeded mastercomfig add-ons, `addon_store_window` on the mastercomfig chip.
fn long_store(
    cx: &mut TestAppContext,
    env: &support::Env,
    server: &support::StoreServer,
) -> (support::AddonStoreWindow, Vec<String>) {
    let assets: Vec<String> = (0..30)
        .map(|i| format!("mastercomfig-addon-a{i:02}.vpk"))
        .collect();
    let uri = server.uri();
    let rows = assets.clone();
    let w = support::addon_store_window(cx, env, server, found(env), move |env, _| {
        let rows: Vec<(&str, &str, &str)> = rows
            .iter()
            .map(|a| (a.as_str(), "Addon", "9.100.1"))
            .collect();
        support::seed_addons(env, &uri, &rows);
    });
    (w, assets)
}

// The mastercomfig cards grow the page, so the page's one bar scrolls them with the chips.
#[gpui_kit::test]
fn a_long_mastercomfig_tab_scrolls_with_the_page_on_one_bar(cx: &mut TestAppContext) {
    use support::scroll::assert_clear_of_bar;
    let (env, server) = (support::env(), support::StoreServer::start());
    let (w, assets) = long_store(cx, &env, &server);
    support::scroll::assert_one_bar(
        cx,
        w.win,
        ids::page(Page::AddonStore),
        ids::page_scrollbar(Page::AddonStore),
        ids::STORE_GRID,
        ids::store_card(A, &addon(&assets[0])),
    );
    // Three columns at 1200 px: the third card ends the first row clear of the page bar.
    assert_clear_of_bar(
        cx,
        w.win,
        ids::store_card(A, &addon(&assets[2])),
        ids::page_scrollbar(Page::AddonStore),
    );
}

// All's sections draw as one block in the page, so it too scrolls on the page's one bar.
#[gpui_kit::test]
fn a_long_all_tab_scrolls_with_the_page_on_one_bar(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (w, assets) = long_store(cx, &env, &server);
    support::click_id(cx, w.win, ids::store_source_chip(Page::AddonStore, "all"));
    support::settle(cx, w.win);
    let card = ids::store_card(A, &addon(&assets[0]));
    support::wait_real(cx, "the All cards", |cx| {
        support::present(cx, w.win, card.clone())
    });
    support::scroll::assert_one_bar(
        cx,
        w.win,
        ids::page(Page::AddonStore),
        ids::page_scrollbar(Page::AddonStore),
        ids::STORE_GRID,
        card,
    );
}

#[gpui_kit::test]
fn the_page_and_its_mastercomfig_tab_read_the_same_load(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let uri = server.uri();
    let w = support::addon_store_window(cx, &env, &server, Tf2State::Detecting, |env, _| {
        support::seed_addons(
            env,
            &uri,
            &[(FLAT, "Flat Mouse", "v1"), (LOW, "Low Memory", "v1")],
        );
    });
    let tab = cx.update(|cx| w.page.read(cx).mastercomfig());
    let names: Vec<String> = cx.update(|cx| {
        tab.read(cx)
            .items()
            .iter()
            .map(|i| i.name().to_owned())
            .collect()
    });
    assert_eq!(names.len(), 2);
    assert_eq!(
        cx.update(|cx| w.page.read(cx).shown_items(cx)),
        cx.update(|cx| tab.read(cx).shown_items())
    );
    assert_eq!(
        cx.update(|cx| w.page.read(cx).reloads(cx)),
        cx.update(|cx| tab.read(cx).reloads())
    );
}

#[gpui_kit::test]
fn a_fixed_height_card_keeps_its_footer_inside_its_cell(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let uri = server.uri();
    let long = "A very long add-on description that runs on and on. ".repeat(8);
    let (win, host) = support::addons::addons_window(
        cx,
        &env,
        &server,
        |env| {
            support::seed_addons(env, &uri, &[(FLAT, "Flat Mouse", "v1")]);
            support::addons::sql(
                env,
                &format!("UPDATE store_addons SET description = '{long}'"),
            );
        },
        |window, cx| {
            let tab = cx.new(|cx| MastercomfigTab::new(window, cx));
            support::addons::McCellHost::new(tab, cx)
        },
    );
    support::wait_real(cx, "the load", |cx| {
        cx.update(|cx| host.read(cx).tab().read(cx).is_loaded())
    });
    support::settle(cx, win);
    let id = cx.update(|cx| host.read(cx).tab().read(cx).items()[0].id().clone());
    let card = support::bounds_of(cx, win, ids::store_card(StoreKind::Addons, &id)).unwrap();
    let button = support::bounds_of(cx, win, ids::store_download(StoreKind::Addons, &id)).unwrap();
    assert!((card.size.height - MC_CARD_HEIGHT).abs() < gpui_kit::px(1.));
    // Pinned from both sides: the footer ends one bottom padding (py-6) above the card's edge,
    // so nothing overflows, and the clamped description sits its fixed distance (size row,
    // pb-2, gap-6) above the footer, so a too-tall constant leaves no slack between them.
    let gap = card.bottom() - button.bottom();
    assert!(
        (gap - gpui_kit::px(24.)).abs() <= gpui_kit::px(1.),
        "gap {gap:?}"
    );
    let description =
        support::bounds_of(cx, win, ids::store_description(StoreKind::Addons, &id)).unwrap();
    let slack = button.top() - description.bottom();
    assert!(
        (slack - gpui_kit::px(56.)).abs() <= gpui_kit::px(1.),
        "slack {slack:?}"
    );
}

#[gpui_kit::test]
fn a_card_cell_past_the_loaded_add_ons_does_not_panic(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let uri = server.uri();
    let (_win, host) = support::addons::addons_window(
        cx,
        &env,
        &server,
        move |env| support::seed_addons(env, &uri, &[(FLAT, "Flat Mouse", "v1")]),
        |window, cx| {
            let tab = cx.new(|cx| MastercomfigTab::new(window, cx));
            support::addons::McCellHost::new(tab, cx)
        },
    );
    support::wait_real(cx, "the load", |cx| {
        cx.update(|cx| host.read(cx).tab().read(cx).is_loaded())
    });
    // A reload that shrinks the list lands before All rebuilds its sections; the stale index
    // must not panic.
    cx.update(|cx| {
        let tab = host.read(cx).tab().clone();
        drop(MastercomfigTab::card_cell(&tab, 5, cx));
    });
}
