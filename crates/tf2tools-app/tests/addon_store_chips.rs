//! The Add-on Store's source chips: All first and the default, then mastercomfig and GameBanana.

use crate::support;
use crate::support::addons::{fake_addons_sync, mark_synced, seed_gb_addons, shown, sql};

use std::time::Duration;

use gpui_kit::{AppContext as _, Entity, TestAppContext};
use tf2tools_app::ids;
use tf2tools_app::pages::addon_store::{AddonStorePage, AddonStoreSource};
use tf2tools_app::services::Tf2State;
use tf2tools_app::shell::route::Page;
use tf2tools_app::sync::SyncSummary;
use tf2tools_core::{AddonName, GbId, StoreItemId, StoreKind, Tf2Install};

const FLAT: &str = "mastercomfig-addon-flat-mouse.vpk";

fn chip(key: &str) -> gpui_kit::ElementId {
    ids::store_source_chip(Page::AddonStore, key)
}

// The page as the shell builds it, opening on All, with TF2 found.
fn window(
    cx: &mut TestAppContext,
    env: &support::Env,
    server: &support::StoreServer,
    seed: impl FnOnce(&support::Env),
) -> support::AddonStoreWindow {
    let state = Tf2State::Found(Tf2Install::from_path(&env.game).unwrap());
    support::addon_store_window_with(
        cx,
        env,
        server,
        state,
        |env, _| seed(env),
        AddonStorePage::new,
    )
}

// Picks `source` as a keyboard or the shell would, leaving the pointer where it rests.
fn select(cx: &mut TestAppContext, w: &support::AddonStoreWindow, source: AddonStoreSource) {
    let page = w.page.clone();
    cx.update_window(w.win, |_, window, cx| {
        page.update(cx, |p, cx| p.select(source, window, cx));
    })
    .unwrap();
    support::settle(cx, w.win);
}

// The All view once its GameBanana source holds `n` cards.
fn all_with_cards(
    cx: &mut TestAppContext,
    w: &support::AddonStoreWindow,
    n: usize,
) -> Entity<tf2tools_app::pages::addon_store::all_view::AllView> {
    let all = cx.update(|cx| w.page.read(cx).all()).unwrap();
    support::wait_real(cx, "All's GameBanana cards", |cx| {
        cx.update(|cx| all.read(cx).gamebanana().read(cx).cards().len() == n)
    });
    support::settle(cx, w.win);
    all
}

#[gpui_kit::test]
fn the_store_opens_on_all_with_three_chips(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |_| {});
    assert_eq!(
        cx.update(|cx| w.page.read(cx).source()),
        AddonStoreSource::All
    );
    for key in ["all", "mastercomfig", "gamebanana"] {
        assert!(support::present(cx, w.win, chip(key)), "{key}");
    }
    assert_eq!(
        support::label_of(cx, w.win, chip("all")).as_deref(),
        Some("All")
    );
    assert_eq!(
        support::label_of(cx, w.win, chip("mastercomfig")).as_deref(),
        Some("mastercomfig")
    );
    assert_eq!(
        support::label_of(cx, w.win, chip("gamebanana")).as_deref(),
        Some("GameBanana")
    );
    assert!(support::present(
        cx,
        w.win,
        ids::store_section(Page::AddonStore, "mastercomfig")
    ));
    assert!(
        !support::present(cx, w.win, ids::ADDON_STORE_INFO),
        "the info box is mastercomfig's"
    );
}

#[gpui_kit::test]
fn a_single_chip_shows_what_its_old_tab_showed(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |env| {
        seed_gb_addons(env, &[(1, "skins", None, 1)]);
        mark_synced(env, &["skins"]);
    });
    support::click_id(cx, w.win, chip("mastercomfig"));
    assert!(support::present(cx, w.win, ids::ADDON_STORE_INFO));
    assert!(support::present(cx, w.win, ids::STORE_REFRESH));
    assert!(!support::present(cx, w.win, ids::ADDON_SECTION));
    support::click_id(cx, w.win, chip("gamebanana"));
    let tab = cx.update(|cx| w.page.read(cx).gamebanana()).unwrap();
    support::addons::settled(cx, &tab);
    support::settle(cx, w.win);
    assert!(support::present(cx, w.win, ids::ADDON_SECTION));
    assert!(support::present(cx, w.win, ids::ADDON_SORT));
    assert!(support::present(
        cx,
        w.win,
        ids::addon_gb_card("skins", GbId::new(1))
    ));
    assert!(!support::present(cx, w.win, ids::ADDON_STORE_INFO));
}

#[gpui_kit::test]
fn a_tag_in_all_opens_gamebanana_narrowed_to_it(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |env| {
        seed_gb_addons(env, &[(1, "skins", None, 1), (2, "skins", None, 2)]);
        sql(
            env,
            "UPDATE store_gb_addons SET tags_json = '[\"Pack\"]' WHERE gb_id = 1",
        );
        mark_synced(env, &["skins"]);
    });
    all_with_cards(cx, &w, 2);
    let item = StoreItemId::GameBanana(GbId::new(1));
    support::click_id(cx, w.win, ids::store_card_tag(StoreKind::Addons, &item, 0));
    assert_eq!(
        cx.update(|cx| w.page.read(cx).source()),
        AddonStoreSource::GameBanana
    );
    let tab = cx.update(|cx| w.page.read(cx).gamebanana()).unwrap();
    assert_eq!(
        cx.update(|cx| tab.read(cx).tag().map(str::to_owned))
            .as_deref(),
        Some("Pack")
    );
    support::wait_real(cx, "the tagged card", |cx| shown(cx, &tab) == [1]);
}

#[gpui_kit::test]
fn leaving_all_by_a_card_chip_releases_its_pointer_hold(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |env| {
        seed_gb_addons(env, &[(1, "skins", None, 1)]);
        sql(env, "UPDATE store_gb_addons SET tags_json = '[\"Pack\"]'");
        mark_synced(env, &["skins"]);
    });
    let all = all_with_cards(cx, &w, 1);
    let gb = cx.update(|cx| all.read(cx).gamebanana().clone());
    cx.update(|cx| gb.update(cx, |t, cx| t.set_pointer_over(true, cx)));
    let item = StoreItemId::GameBanana(GbId::new(1));
    support::click_id(cx, w.win, ids::store_card_tag(StoreKind::Addons, &item, 0));
    assert!(cx.update(|cx| gb.read(cx).is_hidden()));
    assert!(
        !cx.update(|cx| gb.read(cx).pointer_over()),
        "hiding All let go of the hold"
    );
}

// The mastercomfig cards in All hold GameBanana's re-reads too; the mastercomfig chip draws the
// same tab, so leaving All for it must not carry the hold along.
#[gpui_kit::test]
fn leaving_all_for_mastercomfig_releases_a_hold_from_its_cards(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let uri = server.uri();
    let w = window(cx, &env, &server, move |env| {
        support::seed_addons(env, &uri, &[(FLAT, "Flat Mouse", "v1")]);
        seed_gb_addons(env, &[(1, "skins", None, 1)]);
        mark_synced(env, &["skins"]);
    });
    let all = all_with_cards(cx, &w, 1);
    let gb = cx.update(|cx| all.read(cx).gamebanana().clone());
    let flat = StoreItemId::Addon(AddonName::new(FLAT).unwrap());
    let card = support::bounds_of(cx, w.win, ids::store_card(StoreKind::Addons, &flat)).unwrap();
    support::point_at(cx, w.win, card.center());
    assert!(
        cx.update(|cx| gb.read(cx).pointer_over()),
        "the mastercomfig card holds"
    );
    select(cx, &w, AddonStoreSource::Mastercomfig);
    assert!(support::present(
        cx,
        w.win,
        ids::store_card(StoreKind::Addons, &flat)
    ));
    assert!(cx.update(|cx| gb.read(cx).is_hidden()));
    assert!(
        !cx.update(|cx| gb.read(cx).pointer_over()),
        "the hold stayed in All"
    );
}

// A re-read owed under the pointer stays owed while All is away and runs when it shows again.
#[gpui_kit::test]
fn a_held_re_read_waits_for_all_to_show_again(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    // All's GameBanana source follows the sync installed before it is built, as the app's is.
    let (sync, runs) = fake_addons_sync(cx);
    let w = window(cx, &env, &server, |env| {
        seed_gb_addons(env, &[(1, "skins", None, 1)]);
        mark_synced(env, &["skins"]);
    });
    let all = all_with_cards(cx, &w, 1);
    let gb = cx.update(|cx| all.read(cx).gamebanana().clone());
    cx.update(|cx| gb.update(cx, |t, cx| t.set_pointer_over(true, cx)));
    assert!(cx.update(|cx| sync.update(cx, |s, cx| s.start(false, cx))));
    cx.run_until_parked();
    let run = runs.try_recv().unwrap();
    seed_gb_addons(&env, &[(9, "skins", None, 0)]);
    run.report(50, 600);
    for _ in 0..5 {
        support::next_repaint(cx);
    }
    cx.executor().advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    let before = cx.update(|cx| gb.read(cx).requeries());
    assert_eq!(shown(cx, &gb), [1], "no card moves under the pointer");

    select(cx, &w, AddonStoreSource::GameBanana);
    cx.executor().advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    assert_eq!(
        cx.update(|cx| gb.read(cx).requeries()),
        before,
        "hiding runs no re-read"
    );
    assert_eq!(shown(cx, &gb), [1]);

    select(cx, &w, AddonStoreSource::All);
    support::wait_hub(cx, "the owed re-read", |cx| shown(cx, &gb) == [9, 1]);
    run.finish(Ok(SyncSummary::default()));
}

// The mastercomfig tab sleeps only while GameBanana alone shows, and All draws it on return.
#[gpui_kit::test]
fn all_draws_the_mastercomfig_cards_again_after_gamebanana(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let uri = server.uri();
    let w = window(cx, &env, &server, move |env| {
        support::seed_addons(env, &uri, &[(FLAT, "Flat Mouse", "v1")]);
    });
    let mc = cx.update(|cx| w.page.read(cx).mastercomfig());
    let flat = ids::store_card(
        StoreKind::Addons,
        &StoreItemId::Addon(AddonName::new(FLAT).unwrap()),
    );
    all_with_cards(cx, &w, 0);
    assert!(support::present(cx, w.win, flat.clone()));

    support::click_id(cx, w.win, chip("gamebanana"));
    assert!(
        cx.update(|cx| mc.read(cx).is_hidden()),
        "GameBanana alone sleeps mastercomfig"
    );
    support::click_id(cx, w.win, chip("all"));
    assert!(!cx.update(|cx| mc.read(cx).is_hidden()));
    support::wait_real(cx, "the reload", |cx| {
        cx.update(|cx| mc.read(cx).is_loaded())
    });
    support::settle(cx, w.win);
    assert!(
        support::present(cx, w.win, flat.clone()),
        "All draws mastercomfig again"
    );

    support::click_id(cx, w.win, chip("mastercomfig"));
    assert!(!cx.update(|cx| mc.read(cx).is_hidden()));
    assert!(support::present(cx, w.win, flat));
}
