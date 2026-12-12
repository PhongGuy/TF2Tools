use crate::support;

use std::collections::BTreeSet;

use gpui_kit::{AnyWindowHandle, Entity, ListOffset, TestAppContext, px};
use tf2tools_app::ids;
use tf2tools_app::pages::hud_store::curated::{Facet, Os};
use tf2tools_app::pages::hud_store::{HudStorePage, HudStoreSource};
use tf2tools_app::shell::route::Page;
use tf2tools_core::{GbId, StoreItemId, StoreKind};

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

fn wait_all(cx: &mut TestAppContext, page: &Entity<HudStorePage>) {
    let all = cx.update(|cx| page.read(cx).all()).expect("the All view");
    support::wait_real(cx, "the All view", |cx| {
        cx.update(|cx| {
            all.read(cx).curated().read(cx).is_loaded()
                && all.read(cx).gamebanana().read(cx).is_loaded()
        })
    });
}

#[gpui_kit::test]
fn the_store_opens_on_all(cx: &mut TestAppContext) {
    let (_env, _server, win, page) = open(cx);
    assert_eq!(source(cx, &page), HudStoreSource::All);
    wait_all(cx, &page);
    assert_eq!(support::checked_of(cx, win, chip("all")), Some(true));
    assert_eq!(support::checked_of(cx, win, chip("curated")), Some(false));
    assert!(support::present(
        cx,
        win,
        ids::store_section(STORE, "curated")
    ));
    assert!(support::present(
        cx,
        win,
        ids::store_section(STORE, "gamebanana")
    ));
    assert!(!support::present(cx, win, ids::HUD_STORE_CURATED_SOURCE));
    assert!(!support::present(cx, win, ids::STORE_SORT));
}

#[gpui_kit::test]
fn a_tag_in_all_opens_gamebanana_narrowed_to_it(cx: &mut TestAppContext) {
    let (_env, _server, win, page) = open(cx);
    wait_all(cx, &page);
    let id = StoreItemId::GameBanana(GbId::new(7));
    // The GameBanana card's chips sit below a 900 px window, so its row is brought to the top.
    let all = cx.update(|cx| page.read(cx).all()).expect("the All view");
    let state = cx.update(|cx| all.read(cx).grid().list_state().clone());
    let rows = cx.update(|cx| all.read(cx).grid().rows().len());
    state.scroll_to(ListOffset {
        item_ix: rows - 1,
        offset_in_item: px(0.),
    });
    support::click_id(
        cx,
        win,
        ids::store_card_tag(StoreKind::GameBananaHuds, &id, 0),
    );
    assert_eq!(source(cx, &page), HudStoreSource::GameBanana);
    let tab = cx
        .update(|cx| page.read(cx).gamebanana())
        .expect("the GameBanana tab");
    assert_eq!(
        cx.update(|cx| tab.read(cx).grid().read(cx).tag().map(str::to_owned)),
        Some("Minimal".into())
    );
}

#[gpui_kit::test]
fn a_flag_in_all_opens_curated_with_it_selected(cx: &mut TestAppContext) {
    let (_env, _server, win, page) = open(cx);
    wait_all(cx, &page);
    let id = StoreItemId::Curated("rayshud".into());
    support::click_id(cx, win, ids::store_card_tag(StoreKind::CuratedHuds, &id, 0));
    assert_eq!(source(cx, &page), HudStoreSource::Curated);
    let tab = cx
        .update(|cx| page.read(cx).curated())
        .expect("the curated tab");
    assert!(cx.update(|cx| tab.read(cx).filter().is_selected(Facet::Flag, "menus")));
}
