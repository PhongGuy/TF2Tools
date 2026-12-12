//! A library HUD's "Store" badge opens the HUD Store on that HUD; one the store lacks opens the
//! store alone.

use crate::support;

use gpui_kit::TestAppContext;
use tf2tools_app::ids;
use tf2tools_app::pages::hud_store::HudStoreSource;
use tf2tools_app::services::Tf2State;
use tf2tools_app::shell::route::Page;
use tf2tools_core::{GbId, HudEntry, Provenance, Tf2Install};

// An opened detail lists its files over the tokio bridge, whose workers wake GPUI tasks, so
// the shell is store-ready like every store test: real parking, and a local fake server.
fn shell(
    cx: &mut TestAppContext,
    env: &support::Env,
) -> (support::ShellWindow, support::StoreServer) {
    let server = support::StoreServer::start();
    let s = support::shell_window(
        cx,
        env,
        Tf2State::Found(Tf2Install::from_path(&env.game).unwrap()),
    );
    support::store_ready(cx, &server);
    (s, server)
}

fn import(
    s: &support::ShellWindow,
    env: &support::Env,
    root: &str,
    provenance: Provenance,
) -> HudEntry {
    support::hud_copies::import_stock_hud(&s.services, env.tmp.path(), root, &[], provenance)
}

fn revisit_huds(cx: &mut TestAppContext, s: &support::ShellWindow) {
    support::click_id(cx, s.win, ids::nav(Page::Sounds));
    support::click_id(cx, s.win, ids::nav(Page::Huds));
}

// Clicks `hud`'s badge once its store rows have landed, which the Visit page button of a
// GameBanana HUD in the same library marks.
fn click_badge(
    cx: &mut TestAppContext,
    s: &support::ShellWindow,
    hud: &HudEntry,
    ready: &HudEntry,
) {
    support::wait_real(cx, "the store links", |cx| {
        support::present(cx, s.win, ids::hud_visit(ready.folder_name()))
    });
    support::click_id(cx, s.win, ids::hud_badge(hud.folder_name()));
}

#[gpui_kit::test]
fn store_badge_opens_a_curated_hud_in_the_hud_store(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _server) = shell(cx, &env);
    support::seed_curated(&env, "rayshud", "rayshud", "raysfire", None, "{}");
    support::seed_gb_huds(&env, &[(7, "vexhud")]);
    let curated = import(
        &s,
        &env,
        "rayshud",
        Provenance::Curated {
            hud_id: "rayshud".into(),
        },
    );
    let gb = import(
        &s,
        &env,
        "vexhud",
        Provenance::GameBanana {
            gb_id: GbId::new(7),
            author: "vex".into(),
        },
    );
    revisit_huds(cx, &s);
    click_badge(cx, &s, &curated, &gb);
    support::wait_real(cx, "the store detail", |cx| {
        support::present(cx, s.win, ids::STORE_DETAIL)
    });
    assert!(support::present(cx, s.win, ids::page(Page::HudStore)));
    assert_eq!(
        support::label_of(cx, s.win, ids::STORE_DETAIL_NAME).as_deref(),
        Some("rayshud")
    );
}

#[gpui_kit::test]
fn store_badge_opens_a_gamebanana_hud_in_the_hud_store(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _server) = shell(cx, &env);
    support::seed_gb_huds(&env, &[(7, "vexhud")]);
    let gb = import(
        &s,
        &env,
        "vexhud",
        Provenance::GameBanana {
            gb_id: GbId::new(7),
            author: "vex".into(),
        },
    );
    revisit_huds(cx, &s);
    click_badge(cx, &s, &gb, &gb);
    support::wait_real(cx, "the store detail", |cx| {
        support::present(cx, s.win, ids::STORE_DETAIL)
    });
    assert!(support::present(cx, s.win, ids::page(Page::HudStore)));
    assert_eq!(
        support::label_of(cx, s.win, ids::STORE_DETAIL_NAME).as_deref(),
        Some("vexhud")
    );
}

// A HUD the store no longer lists, or one it has not synced, has no detail to show.
#[gpui_kit::test]
fn store_badge_of_an_unlisted_hud_opens_the_hud_store_alone(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _server) = shell(cx, &env);
    support::seed_gb_huds(&env, &[(7, "vexhud")]);
    let gone = import(
        &s,
        &env,
        "gonehud",
        Provenance::Curated {
            hud_id: "gonehud".into(),
        },
    );
    let gb = import(
        &s,
        &env,
        "vexhud",
        Provenance::GameBanana {
            gb_id: GbId::new(7),
            author: "vex".into(),
        },
    );
    revisit_huds(cx, &s);
    click_badge(cx, &s, &gone, &gb);
    support::wait_real(cx, "the HUD Store", |cx| {
        support::present(cx, s.win, ids::page(Page::HudStore))
    });
    assert!(!support::present(cx, s.win, ids::STORE_DETAIL));
}

// A local HUD's badge is plain text that goes nowhere.
#[gpui_kit::test]
fn local_badge_stays_on_the_huds_page(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _server) = shell(cx, &env);
    let local = import(&s, &env, "myhud", Provenance::Local);
    revisit_huds(cx, &s);
    support::wait_real(cx, "the library", |cx| {
        support::present(cx, s.win, ids::hud_badge(local.folder_name()))
    });
    support::click_id(cx, s.win, ids::hud_badge(local.folder_name()));
    assert!(support::present(cx, s.win, ids::page(Page::Huds)));
    assert!(!support::present(cx, s.win, ids::STORE_DETAIL));
}

// The HUD Store's shown source, once the store has been built.
fn store_source(cx: &mut TestAppContext, s: &support::ShellWindow) -> Option<HudStoreSource> {
    support::settle(cx, s.win);
    cx.update(|cx| {
        let page = s.shell.read(cx).hud_store_page()?;
        Some(page.read(cx).source())
    })
}

// With the store left on Curated, a GameBanana HUD's badge must switch it to GameBanana,
// and closing the detail leaves the store there.
#[gpui_kit::test]
fn store_badge_of_a_gamebanana_hud_shows_the_gamebanana_tab(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _server) = shell(cx, &env);
    support::seed_gb_huds(&env, &[(7, "vexhud")]);
    let gb = import(
        &s,
        &env,
        "vexhud",
        Provenance::GameBanana {
            gb_id: GbId::new(7),
            author: "vex".into(),
        },
    );
    support::click_id(cx, s.win, ids::nav(Page::HudStore));
    support::click_id(cx, s.win, ids::store_source_chip(Page::HudStore, "curated"));
    assert_eq!(store_source(cx, &s), Some(HudStoreSource::Curated));
    revisit_huds(cx, &s);
    click_badge(cx, &s, &gb, &gb);
    support::wait_real(cx, "the store detail", |cx| {
        support::present(cx, s.win, ids::STORE_DETAIL)
    });
    assert_eq!(store_source(cx, &s), Some(HudStoreSource::GameBanana));
    support::click_dialog_x(cx, s.win);
    assert!(!support::present(cx, s.win, ids::STORE_DETAIL));
    assert!(support::present(cx, s.win, ids::page(Page::HudStore)));
    assert_eq!(store_source(cx, &s), Some(HudStoreSource::GameBanana));
}

#[gpui_kit::test]
fn store_badge_of_a_curated_hud_shows_the_curated_tab(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _server) = shell(cx, &env);
    support::seed_curated(&env, "rayshud", "rayshud", "raysfire", None, "{}");
    support::seed_gb_huds(&env, &[(7, "vexhud")]);
    let curated = import(
        &s,
        &env,
        "rayshud",
        Provenance::Curated {
            hud_id: "rayshud".into(),
        },
    );
    let gb = import(
        &s,
        &env,
        "vexhud",
        Provenance::GameBanana {
            gb_id: GbId::new(7),
            author: "vex".into(),
        },
    );
    support::click_id(cx, s.win, ids::nav(Page::HudStore));
    support::click_id(
        cx,
        s.win,
        ids::store_source_chip(Page::HudStore, "gamebanana"),
    );
    assert_eq!(store_source(cx, &s), Some(HudStoreSource::GameBanana));
    revisit_huds(cx, &s);
    click_badge(cx, &s, &curated, &gb);
    support::wait_real(cx, "the store detail", |cx| {
        support::present(cx, s.win, ids::STORE_DETAIL)
    });
    assert_eq!(store_source(cx, &s), Some(HudStoreSource::Curated));
    support::click_dialog_x(cx, s.win);
    assert!(!support::present(cx, s.win, ids::STORE_DETAIL));
    assert_eq!(store_source(cx, &s), Some(HudStoreSource::Curated));
}
