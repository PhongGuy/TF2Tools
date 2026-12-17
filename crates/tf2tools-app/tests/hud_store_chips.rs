use crate::support;

use std::collections::BTreeSet;
use std::time::Duration;

use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};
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
    let rows = cx.update(|cx| all.read(cx).grid().rows().len());
    cx.update(|cx| {
        let grid = all.read(cx).grid();
        grid.set_scrolled_past_top(grid.row_top(rows - 1).unwrap());
    });
    support::settle(cx, win);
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

#[gpui_kit::test]
fn leaving_all_by_a_card_chip_releases_its_pointer_hold(cx: &mut TestAppContext) {
    let (hub, runs) = support::fake_hub(cx);
    let (env, _server, win, page) = open(cx);
    wait_all(cx, &page);
    let all = cx.update(|cx| page.read(cx).all()).expect("the All view");
    let grid = cx.update(|cx| all.read(cx).gamebanana().clone());
    // Bring the GameBanana card into view, rest the pointer on it, then click its tag: the
    // click leaves All under a still pointer, so All never sees the pointer go.
    let rows = cx.update(|cx| all.read(cx).grid().rows().len());
    cx.update(|cx| {
        let grid = all.read(cx).grid();
        grid.set_scrolled_past_top(grid.row_top(rows - 1).unwrap());
    });
    support::settle(cx, win);
    let id = StoreItemId::GameBanana(GbId::new(7));
    let card = ids::store_card(StoreKind::GameBananaHuds, &id);
    let over = support::bounds_of(cx, win, card).unwrap().center();
    support::point_at(cx, win, over);
    support::click_id(
        cx,
        win,
        ids::store_card_tag(StoreKind::GameBananaHuds, &id, 0),
    );
    assert_eq!(source(cx, &page), HudStoreSource::GameBanana);

    cx.update(|cx| hub.update(cx, |h, cx| h.start(StoreKind::GameBananaHuds, false, cx)));
    let run = runs.recv_timeout(Duration::from_secs(5)).unwrap();
    support::seed_gb_huds(&env, &[(9, "ToonHUD")]);
    run.report(1, 2);
    for _ in 0..15 {
        support::next_repaint(cx);
    }
    // Back on All with the pointer on its chip, away from the cards: the held re-read runs.
    support::click_id(cx, win, chip("all"));
    support::wait_hub(cx, "All's owed re-query", |cx| {
        cx.update(|cx| grid.read(cx).requeries() >= 1)
    });
    run.finish(Ok(tf2tools_app::sync::SyncSummary::default()));
}

// A chip clicked deep in All opens its source at the top, so the source's chips and the
// facet it just selected show instead of the middle of a long list.
#[gpui_kit::test]
fn a_flag_deep_in_all_opens_curated_at_the_top(cx: &mut TestAppContext) {
    use gpui_kit::px;
    use tf2tools_app::widgets::sectioned_grid::SectionRow;
    let env = support::env();
    let server = support::StoreServer::start();
    let huds: Vec<String> = (1..=40).map(|i| format!("hud{i:02}")).collect();
    let seeded = huds.clone();
    let (win, page) = support::store_window(
        cx,
        &env,
        &server,
        move |env| {
            for id in &seeded {
                support::seed_curated(
                    env,
                    id,
                    id,
                    "raysfire",
                    None,
                    r#"{"flags":["menus"],"traits":{"os":["windows","mac","linux"]}}"#,
                );
            }
            support::seed_gb_huds(env, &[(7, "FlawHUD")]);
        },
        HudStorePage::new,
    );
    wait_all(cx, &page);
    support::settle(cx, win);
    let all = cx.update(|cx| page.read(cx).all()).expect("the All view");
    // The last curated row at the top of the view, well past the page's chips.
    let row = cx.update(|cx| {
        all.read(cx)
            .grid()
            .rows()
            .iter()
            .rposition(|r| matches!(r, SectionRow::Cards { section: 0, .. }))
            .expect("curated rows")
    });
    cx.update(|cx| {
        let grid = all.read(cx).grid();
        grid.set_scrolled_past_top(grid.row_top(row).unwrap());
    });
    support::settle(cx, win);
    let last = cx
        .update(|cx| all.read(cx).curated().read(cx).shown_ids().last().cloned())
        .expect("curated cards");
    let id = StoreItemId::Curated(last);
    support::click_id(cx, win, ids::store_card_tag(StoreKind::CuratedHuds, &id, 0));
    assert_eq!(source(cx, &page), HudStoreSource::Curated);
    support::settle(cx, win);
    assert_eq!(
        cx.update(|cx| page.read(cx).page_scroll().offset().y),
        px(0.)
    );
}
