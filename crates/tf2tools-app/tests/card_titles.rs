//! Card names in the stores and the Add-ons library: a long name takes a second line before it
//! is cut, shows whole in a tooltip, and leaves its card the height of its neighbours.

use crate::support;

use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Bounds, ElementId, Pixels, TestAppContext, px};
use tf2tools_app::ids;
use tf2tools_app::pages::addon_store::card::card_height;
use tf2tools_app::pages::addon_store::mastercomfig_tab::MC_CARD_HEIGHT;
use tf2tools_app::pages::crosshair_store::CrosshairStorePage;
use tf2tools_app::pages::hud_store::all_view::AllView;
use tf2tools_app::services::Tf2State;
use tf2tools_app::shell::route::Page;
use tf2tools_core::{AddonName, GbId, StoreItemId, StoreKind, Tf2Install};

/// Longer than two lines of any card at the test window's width.
const LONG: &str = "The Ultimate Competitive Collection Final Version Two Remastered Edition \
                    With Every Extra Variant Included And Then Some More";

fn gb(id: u64) -> StoreItemId {
    StoreItemId::GameBanana(GbId::new(id))
}

fn bounds(cx: &mut TestAppContext, win: AnyWindowHandle, id: ElementId) -> Bounds<Pixels> {
    support::bounds_of(cx, win, id.clone()).unwrap_or_else(|| panic!("{id:?} is not drawn"))
}

// Hovers `id` until its tooltip would show, and returns the card name tooltip's text.
fn tip_of(cx: &mut TestAppContext, win: AnyWindowHandle, id: ElementId) -> Option<String> {
    cx.update_window(win, |_, w, cx| w.hover(id, cx)).unwrap();
    support::settle(cx, win);
    cx.executor().advance_clock(Duration::from_millis(800));
    support::settle(cx, win);
    support::label_of(cx, win, ids::CARD_NAME_TIP)
}

// The long name fills exactly two `line` lines, a short one a single line, both cards are as
// tall as each other, and hovering the long name shows it whole.
fn assert_two_lines(
    cx: &mut TestAppContext,
    win: AnyWindowHandle,
    long: (ElementId, ElementId),
    short: (ElementId, ElementId),
    line: f32,
) {
    let long_name = bounds(cx, win, long.1.clone());
    let short_name = bounds(cx, win, short.1);
    assert_eq!(long_name.size.height, px(line * 2.), "{long_name:?}");
    assert_eq!(short_name.size.height, px(line), "{short_name:?}");
    let long_card = bounds(cx, win, long.0);
    let short_card = bounds(cx, win, short.0);
    assert_eq!(
        long_card.size.height, short_card.size.height,
        "{long_card:?} beside {short_card:?}"
    );
    assert!(
        long_name.right() <= long_card.right() - px(24.),
        "{long_name:?} leaves {long_card:?}"
    );
    assert_eq!(
        support::label_of(cx, win, long.1.clone()).as_deref(),
        Some(LONG),
        "the label is the whole name"
    );
    assert_eq!(
        tip_of(cx, win, long.1).as_deref(),
        Some(LONG),
        "the tooltip is the whole name"
    );
}

fn rename(env: &support::Env, table: &str, key: &str, id: i64) {
    support::addons::sql(
        env,
        &format!("UPDATE {table} SET name = '{LONG}' WHERE {key} = {id}"),
    );
}

#[gpui_kit::test]
fn a_long_sound_store_name_takes_two_lines(cx: &mut TestAppContext) {
    const S: StoreKind = StoreKind::Sounds;
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, |env| {
        support::seed_sounds(
            env,
            &[(1, LONG, "hitsound", None), (2, "Boom", "hitsound", None)],
        );
    });
    assert_two_lines(
        cx,
        w.win,
        (ids::store_card(S, &gb(1)), ids::store_card_name(S, &gb(1))),
        (ids::store_card(S, &gb(2)), ids::store_card_name(S, &gb(2))),
        24.,
    );
    // The button keeps its place under two name lines and both badge rows' room.
    let card = bounds(cx, w.win, ids::store_card(S, &gb(1)));
    let button = bounds(cx, w.win, ids::store_download(S, &gb(1)));
    let likes = bounds(cx, w.win, ids::store_likes(S, &gb(1)));
    assert_eq!(card.bottom() - button.bottom(), px(25.));
    assert!(likes.bottom() <= button.top(), "{likes:?} over {button:?}");
}

#[gpui_kit::test]
fn a_long_crosshair_store_name_takes_two_lines(cx: &mut TestAppContext) {
    const C: StoreKind = StoreKind::Crosshairs;
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = support::store_window(
        cx,
        &env,
        &server,
        |env| {
            support::seed_crosshairs(env, 1..=2, 0, false);
            rename(env, "store_crosshairs", "gb_id", 1);
            support::set_gb_tags(env, "store_crosshairs", 1, &["Dot"]);
        },
        CrosshairStorePage::new,
    );
    support::wait_real(cx, "the grid", |cx| {
        cx.update(|cx| page.read(cx).grid().read(cx).is_loaded())
    });
    support::settle(cx, win);
    assert_two_lines(
        cx,
        win,
        (ids::store_card(C, &gb(1)), ids::store_card_name(C, &gb(1))),
        (ids::store_card(C, &gb(2)), ids::store_card_name(C, &gb(2))),
        24.,
    );
    let card = bounds(cx, win, ids::store_card(C, &gb(1)));
    let button = bounds(cx, win, ids::store_download(C, &gb(1)));
    let likes = bounds(cx, win, ids::store_likes(C, &gb(1)));
    assert_eq!(card.bottom() - button.bottom(), px(25.));
    assert!(likes.bottom() <= button.top(), "{likes:?} over {button:?}");
}

#[gpui_kit::test]
fn long_hud_store_names_take_two_lines(cx: &mut TestAppContext) {
    const GB: StoreKind = StoreKind::GameBananaHuds;
    const CURATED: StoreKind = StoreKind::CuratedHuds;
    let cid = |id: &str| StoreItemId::Curated(id.into());
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = support::store_window(
        cx,
        &env,
        &server,
        |env| {
            let flags = r#"{"flags":["menus","streamer-mode","minmode","closed-captions"]}"#;
            support::seed_curated(env, "budhud", LONG, "Whisker", None, flags);
            support::seed_curated(env, "rayshud", "rayshud", "raysfire", None, "{}");
            support::seed_gb_huds(env, &[(7, LONG), (8, "ToonHUD")]);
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
    support::settle(cx, win);
    assert_two_lines(
        cx,
        win,
        (
            ids::store_card(CURATED, &cid("budhud")),
            ids::store_card_name(CURATED, &cid("budhud")),
        ),
        (
            ids::store_card(CURATED, &cid("rayshud")),
            ids::store_card_name(CURATED, &cid("rayshud")),
        ),
        24.,
    );
    // Two name lines and both flag rows still clear the button.
    let flags = bounds(cx, win, ids::store_card_tags(CURATED, &cid("budhud")));
    let button = bounds(cx, win, ids::store_download(CURATED, &cid("budhud")));
    assert!(flags.bottom() <= button.top(), "{flags:?} over {button:?}");
    // The GameBanana section starts a card row further down the page.
    cx.update(|cx| {
        let grid = all.read(cx).grid();
        grid.set_scrolled_past_top(grid.row_top(1).unwrap());
    });
    support::settle(cx, win);
    assert_two_lines(
        cx,
        win,
        (
            ids::store_card(GB, &gb(7)),
            ids::store_card_name(GB, &gb(7)),
        ),
        (
            ids::store_card(GB, &gb(8)),
            ids::store_card_name(GB, &gb(8)),
        ),
        24.,
    );
    let likes = bounds(cx, win, ids::store_likes(GB, &gb(7)));
    let button = bounds(cx, win, ids::store_download(GB, &gb(7)));
    assert!(likes.bottom() <= button.top(), "{likes:?} over {button:?}");
}

#[gpui_kit::test]
fn a_long_gamebanana_add_on_name_takes_two_lines(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, _tab) = support::addons::tab_window(cx, &env, &server, Some("skins"), |env| {
        support::addons::seed_gb_addons(env, &[(1, "skins", None, 1), (2, "skins", None, 2)]);
        rename(env, "store_gb_addons", "gb_id", 1);
    });
    let (one, two) = (GbId::new(1), GbId::new(2));
    assert_two_lines(
        cx,
        win,
        (
            ids::addon_gb_card("skins", one),
            ids::addon_gb_card_name("skins", one),
        ),
        (
            ids::addon_gb_card("skins", two),
            ids::addon_gb_card_name("skins", two),
        ),
        24.,
    );
    let card = bounds(cx, win, ids::addon_gb_card("skins", one));
    assert_eq!(
        card.size.height,
        card_height(card.size.width, true),
        "{card:?}"
    );
}

#[gpui_kit::test]
fn a_long_mastercomfig_add_on_name_takes_two_lines(cx: &mut TestAppContext) {
    const A: StoreKind = StoreKind::Addons;
    const FLAT: &str = "mastercomfig-addon-flat-mouse.vpk";
    const LOW: &str = "mastercomfig-addon-low-memory.vpk";
    let addon = |asset: &str| StoreItemId::Addon(AddonName::new(asset).unwrap());
    let env = support::env();
    let server = support::StoreServer::start();
    let uri = server.uri();
    let state = Tf2State::Found(Tf2Install::from_path(&env.game).unwrap());
    let w = support::addon_store_window(cx, &env, &server, state, move |env, _| {
        support::seed_addons(
            env,
            &uri,
            &[(FLAT, LONG, "9.100.1"), (LOW, "Low Memory", "9.100.1")],
        );
    });
    assert_two_lines(
        cx,
        w.win,
        (
            ids::store_card(A, &addon(FLAT)),
            ids::store_card_name(A, &addon(FLAT)),
        ),
        (
            ids::store_card(A, &addon(LOW)),
            ids::store_card_name(A, &addon(LOW)),
        ),
        20.,
    );
    // All's fixed card holds two 20 px name lines where it held one of 16 px.
    assert_eq!(MC_CARD_HEIGHT, px(255.));
}

#[gpui_kit::test]
fn a_long_library_add_on_name_takes_two_lines(cx: &mut TestAppContext) {
    const WORDY: &str = "mastercomfig-addon-the-ultimate-competitive-collection-final-version-\
                         two-remastered-edition-with-every-extra-variant-included.vpk";
    const PYRO: &str = "mastercomfig-addon-no-pyroland.vpk";
    let env = support::env();
    let state = Tf2State::Found(Tf2Install::from_path(&env.game).unwrap());
    let s = support::shell_window(cx, &env, state);
    let vpk = support::vpk_bytes(&[("cfg/addons/x.cfg", b"x".as_slice())]);
    for asset in [WORDY, PYRO] {
        support::seed_library_addon(&s.services, &env, asset, "9.100.1", &vpk, false);
    }
    support::click_id(cx, s.win, ids::nav(Page::Addons));
    let page = cx
        .update(|cx| s.shell.read(cx).addons_page())
        .expect("an Addons page");
    support::wait_real(cx, "Addons to load", |cx| {
        cx.update(|cx| page.read(cx).is_loaded())
    });
    support::settle(cx, s.win);
    let (wordy, pyro) = (
        AddonName::new(WORDY).unwrap(),
        AddonName::new(PYRO).unwrap(),
    );
    let whole = support::label_of(cx, s.win, ids::addon_name(&wordy)).expect("a labelled name");
    let name = bounds(cx, s.win, ids::addon_name(&wordy));
    let short = bounds(cx, s.win, ids::addon_name(&pyro));
    assert_eq!(name.size.height, px(40.), "{name:?}");
    assert_eq!(short.size.height, px(20.), "{short:?}");
    let card = bounds(cx, s.win, ids::addon_card(&wordy));
    let other = bounds(cx, s.win, ids::addon_card(&pyro));
    assert_eq!(card.size.height, other.size.height);
    cx.update_window(s.win, |_, w, cx| w.hover(ids::addon_name(&wordy), cx))
        .unwrap();
    support::settle(cx, s.win);
    cx.executor().advance_clock(Duration::from_millis(800));
    support::settle(cx, s.win);
    assert_eq!(
        support::label_of(cx, s.win, ids::CARD_NAME_TIP),
        Some(whole)
    );
}
