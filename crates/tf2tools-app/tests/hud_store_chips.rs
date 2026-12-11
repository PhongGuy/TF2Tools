use crate::support;

use std::collections::BTreeSet;

use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};
use tf2tools_app::ids;
use tf2tools_app::pages::hud_store::curated::Os;
use tf2tools_app::pages::hud_store::{HudStorePage, HudStoreSource};
use tf2tools_app::shell::route::Page;

const STORE: Page = Page::HudStore;

fn chip(key: &str) -> gpui_kit::ElementId {
    ids::store_source_chip(STORE, key)
}

/// rayshud (curated, every OS) and FlawHUD (GameBanana 7, tagged "Minimal"), on `HudStorePage::new`.
fn open(
    cx: &mut TestAppContext,
) -> (
    support::Env,
    support::StoreServer,
    AnyWindowHandle,
    Entity<HudStorePage>,
) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = support::store_window(
        cx,
        &env,
        &server,
        |env| {
            support::seed_curated(
                env,
                "rayshud",
                "rayshud",
                "raysfire",
                None,
                r#"{"flags":["menus"],"traits":{"os":["windows","mac","linux"]}}"#,
            );
            support::seed_gb_huds(env, &[(7, "FlawHUD")]);
        },
        HudStorePage::new,
    );
    (env, server, win, page)
}

fn source(cx: &mut TestAppContext, page: &Entity<HudStorePage>) -> HudStoreSource {
    cx.update(|cx| page.read(cx).source())
}

#[gpui_kit::test]
fn three_chips_name_the_sources(cx: &mut TestAppContext) {
    let (_env, _server, win, _page) = open(cx);
    for (key, label) in [
        ("all", "All"),
        ("curated", "Curated"),
        ("gamebanana", "GameBanana"),
    ] {
        assert_eq!(
            support::label_of(cx, win, chip(key)).as_deref(),
            Some(label),
            "{key}"
        );
    }
}

#[gpui_kit::test]
fn a_single_chip_shows_what_its_old_tab_showed(cx: &mut TestAppContext) {
    let (_env, _server, win, page) = open(cx);
    support::click_id(cx, win, chip("curated"));
    assert_eq!(source(cx, &page), HudStoreSource::Curated);
    // The kit's button group reports each chip's state as pressed (checked), not as selected.
    assert_eq!(support::checked_of(cx, win, chip("curated")), Some(true));
    assert_eq!(support::checked_of(cx, win, chip("all")), Some(false));
    assert!(support::present(cx, win, ids::HUD_STORE_CURATED_SOURCE));
    assert!(support::present(
        cx,
        win,
        ids::store_filter_os(Os::current().key())
    ));
    assert!(!support::present(
        cx,
        win,
        ids::store_section(STORE, "curated")
    ));
    let curated = cx
        .update(|cx| page.read(cx).curated())
        .expect("the curated tab");
    assert_eq!(
        cx.update(|cx| curated.read(cx).filter().os.clone()),
        BTreeSet::from([Os::current()])
    );
    support::click_id(cx, win, chip("gamebanana"));
    assert_eq!(source(cx, &page), HudStoreSource::GameBanana);
    assert!(support::present(cx, win, ids::HUD_STORE_GAMEBANANA_SOURCE));
    assert!(support::present(cx, win, ids::STORE_SORT));
    assert!(!support::present(
        cx,
        win,
        ids::store_section(STORE, "gamebanana")
    ));
    support::click_id(cx, win, chip("all"));
    assert_eq!(source(cx, &page), HudStoreSource::All);
    assert!(support::present(
        cx,
        win,
        ids::store_section(STORE, "gamebanana")
    ));
    assert!(!support::present(cx, win, ids::STORE_SORT));
    assert!(!support::present(cx, win, ids::HUD_STORE_CURATED_SOURCE));
}
