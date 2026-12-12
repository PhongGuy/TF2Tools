//! The Maps page's All source: serveme.tf's rows by most played, then GameBanana's synced
//! maps, in one list under one search.

use crate::support;
use crate::support::maps::{maps_shell, maps_shell_found, open_all, open_maps, seed_maps, shown};

use gpui_kit::{AnyWindowHandle, Entity, ListOffset, TestAppContext, px};
use tf2tools_app::ids;
use tf2tools_app::pages::maps::MapsPage;
use tf2tools_app::shell::route::Page;
use tf2tools_app::widgets::sectioned_grid::SectionRow;
use tf2tools_core::GbId;

const STORE: Page = Page::Maps;
const MOST_PLAYED: [&str; 5] = [
    "123_okwtfisthis",
    "1cp_cage",
    "ze_gris_skial_5",
    "1Bathrooms",
    "1cp_afkd",
];

fn count(cx: &mut TestAppContext, win: AnyWindowHandle, source: &str) -> Option<String> {
    support::label_of(cx, win, ids::store_section_count(STORE, source))
}

fn names(cx: &mut TestAppContext, page: &Entity<MapsPage>) -> Vec<String> {
    cx.update(|cx| page.read(cx).all_names())
}

fn to_end(cx: &mut TestAppContext, s: &support::ShellWindow, page: &Entity<MapsPage>) {
    let (state, rows) = cx.update(|cx| {
        let all = page.read(cx).all().expect("All");
        (all.grid().list_state().clone(), all.grid().rows().len())
    });
    state.scroll_to(ListOffset {
        item_ix: rows - 1,
        offset_in_item: px(0.),
    });
    support::settle(cx, s.win);
}

#[gpui_kit::test]
fn all_shows_serveme_by_most_played_then_gamebanana_with_counts(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    let tab = open_all(cx, &s, &page);
    assert_eq!(
        support::label_of(cx, s.win, ids::store_section(STORE, "serveme")).as_deref(),
        Some("serveme.tf")
    );
    assert_eq!(
        support::label_of(cx, s.win, ids::store_section(STORE, "gamebanana")).as_deref(),
        Some("GameBanana")
    );
    assert_eq!(count(cx, s.win, "serveme").as_deref(), Some("5"));
    assert_eq!(count(cx, s.win, "gamebanana").as_deref(), Some("3"));
    assert_eq!(names(cx, &page), MOST_PLAYED);
    assert_eq!(
        cx.update(|cx| page.read(cx).shown_names().len()),
        5,
        "the serveme.tf source keeps its own list"
    );
    let rows = cx.update(|cx| page.read(cx).all().unwrap().grid().rows());
    assert_eq!(rows[0], SectionRow::Header { section: 0 });
    assert_eq!(
        rows[1],
        SectionRow::Table {
            section: 0,
            index: 0
        }
    );
    assert_eq!(rows[6], SectionRow::Header { section: 1 });
    assert!(matches!(rows[7], SectionRow::Cards { section: 1, .. }));
    assert!(support::present(cx, s.win, ids::MAPS_COLUMNS));
    let title = support::bounds_of(cx, s.win, ids::store_section(STORE, "serveme")).unwrap();
    let top = support::bounds_of(cx, s.win, ids::map_row("123_okwtfisthis")).unwrap();
    let last = support::bounds_of(cx, s.win, ids::map_row("1cp_afkd")).unwrap();
    assert!(title.origin.y < top.origin.y && top.origin.y < last.origin.y);
    assert!(support::present(cx, s.win, ids::MAPS_NO_TF2));
    assert!(support::disabled_of(
        cx,
        s.win,
        ids::map_download("1cp_cage")
    ));
    to_end(cx, &s, &page);
    assert!(support::present(
        cx,
        s.win,
        ids::addon_gb_card("maps", GbId::new(10))
    ));
    assert_eq!(shown(cx, &tab), [10, 11, 12]);
    assert_eq!(server.requests_where(|p| p.starts_with("/apiv11")), 0);
}

#[gpui_kit::test]
fn a_serveme_row_in_all_downloads_once_tf2_is_found(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell_found(cx, &env, &server);
    let page = open_maps(cx, &s);
    open_all(cx, &s, &page);
    assert!(!support::present(cx, s.win, ids::MAPS_NO_TF2));
    assert!(!support::disabled_of(
        cx,
        s.win,
        ids::map_download("1cp_cage")
    ));
}
