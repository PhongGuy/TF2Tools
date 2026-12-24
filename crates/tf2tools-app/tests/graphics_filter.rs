//! Finding a setting: search, changed only, the empty state and the category rail.

use crate::support;

use gpui_kit::prelude::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ElementId, Entity, TestAppContext, px, size};
use support::graphics::{
    found, idle, open, picture_page, reveal, saved, scroll_to_top, search, toggle_pictures,
    wait_for_list,
};
use tf2tools_app::ids;
use tf2tools_app::pages::graphics::GraphicsPage;
use tf2tools_app::shell::route::Page;

fn full_page(
    cx: &mut TestAppContext,
    env: &support::Env,
    choices: &str,
) -> (support::ShellWindow, Entity<GraphicsPage>) {
    let s = support::shell_window(cx, env, found(env));
    support::seed_managed_mastercomfig(env, "9.100.1", "medium");
    support::seed_full_mastercomfig_catalog(env, "9.100.1");
    support::seed_mastercomfig_choices(env, choices);
    let page = open(cx, &s);
    wait_for_list(cx, &s, &page);
    (s, page)
}

fn at(
    cx: &mut TestAppContext,
    s: &support::ShellWindow,
    id: impl Into<ElementId>,
) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    let id = id.into();
    support::bounds_of(cx, s.win, id.clone()).unwrap_or_else(|| panic!("{id:?} not drawn"))
}

#[gpui_kit::test]
fn a_wide_page_starts_the_rail_beside_the_list_below_the_strip(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _page) = full_page(cx, &env, r#"{"fpscap":"120"}"#);
    cx.simulate_window_resize(s.win, size(px(1400.), px(900.)));
    support::settle(cx, s.win);
    let status = at(cx, &s, ids::GRAPHICS_STATUS);
    let strip = at(cx, &s, ids::GRAPHICS_CHANGES);
    let rail = at(cx, &s, ids::GRAPHICS_RAIL);
    let search = at(cx, &s, ids::GRAPHICS_SEARCH);
    assert!(
        status.left() <= rail.left() + px(1.),
        "the cards span the rail's column: {status:?} {rail:?}"
    );
    assert!(
        strip.right() >= search.right() - px(1.),
        "{strip:?} {search:?}"
    );
    assert!(
        rail.top() >= strip.bottom(),
        "the rail starts below the strip: {rail:?} {strip:?}"
    );
    assert!(
        (rail.top() - search.top()).abs() <= px(6.),
        "the rail lines up with the search: {rail:?} {search:?}"
    );
    assert!(rail.right() <= search.left(), "{rail:?} {search:?}");
}

#[gpui_kit::test]
fn the_list_column_keeps_the_mock_s_width_beside_the_rail(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _page) = full_page(cx, &env, "{}");
    cx.simulate_window_resize(s.win, size(px(1400.), px(900.)));
    support::settle(cx, s.win);
    let section = at(cx, &s, ids::graphics_section("graphics"));
    assert!(
        section.size.width >= px(760.),
        "the list is as wide as the mock's: {section:?}"
    );
}

#[gpui_kit::test]
fn the_rail_stays_in_view_while_the_list_scrolls(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _page) = full_page(cx, &env, "{}");
    cx.simulate_window_resize(s.win, size(px(1400.), px(900.)));
    support::settle(cx, s.win);
    reveal(cx, &s, ids::graphics_section("networking"));
    let view = at(cx, &s, ids::page(Page::Graphics));
    let rail = at(cx, &s, ids::GRAPHICS_RAIL);
    let status = at(cx, &s, ids::GRAPHICS_STATUS);
    assert!(
        status.bottom() < view.top(),
        "scrolled past the status card: {status:?}"
    );
    assert!(
        rail.top() >= view.top() - px(1.)
            && rail.top() <= view.top() + tf2tools_app::shell::CONTENT_PADDING + px(4.),
        "the rail pins at the top: {rail:?} {view:?}"
    );
    support::click_id(cx, s.win, ids::graphics_rail("graphics"));
    let section = at(cx, &s, ids::graphics_section("graphics"));
    let gap = section.top() - view.top();
    assert!(
        gap >= px(-2.) && gap <= tf2tools_app::shell::CONTENT_PADDING + px(4.),
        "{gap:?}"
    );
}

#[gpui_kit::test]
fn search_filters_rows_and_show_all_brings_them_back(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, page) = full_page(cx, &env, "{}");
    search(cx, &s, &page, "shadows");
    assert!(support::present(cx, s.win, ids::graphics_row("shadows")));
    assert!(!support::present(cx, s.win, ids::graphics_row("lod")));
    assert!(!support::present(cx, s.win, ids::GRAPHICS_EMPTY));
    search(cx, &s, &page, "zzz");
    assert_eq!(
        support::label_of(cx, s.win, ids::GRAPHICS_EMPTY).as_deref(),
        Some("No setting matches \"zzz\".")
    );
    support::click_id(cx, s.win, ids::GRAPHICS_SHOW_ALL);
    assert!(support::present(cx, s.win, ids::graphics_row("lod")));
    let query = cx.update(|cx| page.read(cx).search_input().read(cx).value().to_string());
    assert_eq!(query, "");
}

#[gpui_kit::test]
fn changed_only_shows_the_changed_rows_then_says_nothing_differs(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, page) = full_page(cx, &env, r#"{"fpscap":"120"}"#);
    support::click_id(cx, s.win, ids::GRAPHICS_CHANGED_ONLY);
    assert!(cx.update(|cx| page.read(cx).changed_only()));
    assert!(support::present(cx, s.win, ids::graphics_row("fpscap")));
    assert!(!support::present(cx, s.win, ids::graphics_row("lod")));
    support::click_id(cx, s.win, ids::graphics_change_undo("fpscap"));
    support::wait_real(cx, "the undo", |cx| saved(cx, &page, "fpscap").is_none());
    idle(cx, &page);
    assert_eq!(
        support::label_of(cx, s.win, ids::GRAPHICS_EMPTY).as_deref(),
        Some("Nothing differs from Medium.")
    );
    support::click_id(cx, s.win, ids::GRAPHICS_SHOW_ALL);
    assert!(!cx.update(|cx| page.read(cx).changed_only()));
    assert!(support::present(cx, s.win, ids::graphics_row("lod")));
}

#[gpui_kit::test]
fn a_rail_entry_scrolls_its_section_to_the_top(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _page) = full_page(cx, &env, "{}");
    cx.simulate_window_resize(s.win, size(px(1400.), px(900.)));
    support::settle(cx, s.win);
    let top = |cx: &mut TestAppContext| {
        let view = support::bounds_of(cx, s.win, ids::page(Page::Graphics)).expect("page");
        let hud = support::bounds_of(cx, s.win, ids::graphics_section("hud")).expect("hud");
        hud.top() - view.top()
    };
    assert!(top(cx) > px(900.), "HUD starts below the fold");
    let rail = support::bounds_of(cx, s.win, ids::graphics_rail("hud")).unwrap();
    let section = support::bounds_of(cx, s.win, ids::graphics_section("graphics")).unwrap();
    assert!(
        rail.right() <= section.left(),
        "a wide page keeps the rail beside the list"
    );
    support::click_id(cx, s.win, ids::graphics_rail("hud"));
    let gap = top(cx);
    assert!(
        gap >= px(-2.) && gap <= tf2tools_app::shell::CONTENT_PADDING + px(4.),
        "{gap:?}"
    );
}

#[gpui_kit::test]
fn a_narrow_page_puts_the_rail_above_the_settings(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _page) = full_page(cx, &env, "{}");
    cx.simulate_window_resize(s.win, size(px(1000.), px(900.)));
    support::settle(cx, s.win);
    let rail = support::bounds_of(cx, s.win, ids::graphics_rail("graphics")).unwrap();
    let section = support::bounds_of(cx, s.win, ids::graphics_section("graphics")).unwrap();
    assert!(rail.bottom() <= section.top(), "{rail:?} {section:?}");
    let strip = at(cx, &s, ids::GRAPHICS_NO_CHANGES);
    assert!(rail.top() >= strip.bottom(), "{rail:?} {strip:?}");
}

#[gpui_kit::test]
fn every_settings_list_control_has_a_stable_id(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, page) = full_page(cx, &env, r#"{"fpscap":"120","lod":null}"#);
    let mut drawn: Vec<ElementId> = vec![
        ids::graphics_row("vsync"),
        ids::graphics_switch("vsync"),
        ids::graphics_segments("lod"),
        ids::graphics_segment("lod", "low"),
        ids::graphics_module("lod"),
        ids::graphics_module_description("lod"),
        ids::graphics_learn_more("lod"),
        ids::graphics_module_select("fpscap"),
        ids::graphics_segments("decals"),
        ids::graphics_module_preset("fpscap"),
        ids::graphics_module_reset("fpscap"),
        ids::graphics_category("hud"),
        ids::graphics_change("fpscap"),
        ids::graphics_change_undo("fpscap"),
        ids::graphics_rail_dot("graphics"),
        ids::GRAPHICS_CHANGES.into(),
        ids::GRAPHICS_RESET_ALL.into(),
        ids::GRAPHICS_SEARCH.into(),
        ids::GRAPHICS_CHANGED_ONLY.into(),
        ids::GRAPHICS_RAIL.into(),
        ids::GRAPHICS_SETTINGS.into(),
    ];
    for key in ["graphics", "hud", "sound", "misc", "networking"] {
        drawn.extend([
            ids::graphics_rail(key),
            ids::graphics_rail_count(key),
            ids::graphics_section(key),
        ]);
    }
    let missing: Vec<&ElementId> = drawn
        .iter()
        .filter(|id| !support::present(cx, s.win, (*id).clone()))
        .collect();
    assert!(missing.is_empty(), "not drawn: {missing:?}");
    assert!(!support::present(cx, s.win, ids::graphics_rail_dot("hud")));
    assert_eq!(
        support::label_of(cx, s.win, ids::graphics_rail_count("hud")).as_deref(),
        Some("14")
    );
    search(cx, &s, &page, "zzz");
    assert!(support::present(cx, s.win, ids::GRAPHICS_EMPTY));
    assert!(support::present(cx, s.win, ids::GRAPHICS_SHOW_ALL));
    // The always-drawn status detail line puts the empty state below the fold.
    reveal(cx, &s, ids::GRAPHICS_SHOW_ALL.into());
    support::click_id(cx, s.win, ids::GRAPHICS_SHOW_ALL);
    support::click_id(cx, s.win, ids::GRAPHICS_RESET_ALL);
    support::click_id(cx, s.win, ids::CONFIRM_OK);
    support::wait_real(cx, "the reset all", |cx| {
        saved(cx, &page, "fpscap").is_none()
    });
    idle(cx, &page);
    assert!(support::present(cx, s.win, ids::GRAPHICS_NO_CHANGES));
}

#[gpui_kit::test]
fn a_search_that_hides_the_open_row_closes_its_pictures(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, page) = picture_page(cx, &env, "medium", r#"{"lod":"high"}"#);
    toggle_pictures(cx, &s, "lod");
    assert_eq!(
        cx.update(|cx| page.read(cx).open_row().map(str::to_owned))
            .as_deref(),
        Some("lod")
    );
    search(cx, &s, &page, "zzz");
    search(cx, &s, &page, "");
    assert_eq!(
        cx.update(|cx| page.read(cx).open_row().map(str::to_owned)),
        None
    );
    assert!(!support::present(cx, s.win, ids::graphics_compare("lod")));
}

#[gpui_kit::test]
fn changed_only_hiding_the_open_row_closes_its_pictures(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, page) = picture_page(cx, &env, "medium", r#"{"lod":"high"}"#);
    toggle_pictures(cx, &s, "water");
    assert_eq!(
        cx.update(|cx| page.read(cx).open_row().map(str::to_owned))
            .as_deref(),
        Some("water")
    );
    scroll_to_top(cx, &s);
    reveal(cx, &s, ids::GRAPHICS_CHANGED_ONLY.into());
    support::click_id(cx, s.win, ids::GRAPHICS_CHANGED_ONLY);
    support::click_id(cx, s.win, ids::GRAPHICS_CHANGED_ONLY);
    assert_eq!(
        cx.update(|cx| page.read(cx).open_row().map(str::to_owned)),
        None
    );
    assert!(!support::present(cx, s.win, ids::graphics_compare("water")));
}

// Whether the category rail hangs beside the settings list rather than above it as chips.
fn rail_beside_list(cx: &mut TestAppContext, s: &support::ShellWindow) -> bool {
    let rail = at(cx, s, ids::graphics_rail("graphics"));
    let section = at(cx, s, ids::graphics_section("graphics"));
    rail.right() <= section.left()
}

#[gpui_kit::test]
fn the_rail_stays_beside_a_list_at_its_minimum_width(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _page) = full_page(cx, &env, "{}");
    cx.simulate_window_resize(s.win, size(px(1300.), px(900.)));
    support::settle(cx, s.win);
    assert!(rail_beside_list(cx, &s), "1300 px keeps the side rail");
    // The page's unit tests take this column width as the full-sidebar switch point.
    let column = at(cx, &s, ids::page(Page::Graphics));
    assert_eq!(column.size.width, px(1044.), "{column:?}");
    let section = at(cx, &s, ids::graphics_section("graphics"));
    assert!(section.size.width >= px(740.), "{section:?}");
}

#[gpui_kit::test]
fn the_rail_becomes_chips_one_pixel_below_the_list_minimum(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _page) = full_page(cx, &env, "{}");
    cx.simulate_window_resize(s.win, size(px(1299.), px(900.)));
    support::settle(cx, s.win);
    let rail = at(cx, &s, ids::graphics_rail("graphics"));
    let section = at(cx, &s, ids::graphics_section("graphics"));
    assert!(rail.bottom() <= section.top(), "{rail:?} {section:?}");
}

#[gpui_kit::test]
fn a_collapsed_sidebar_keeps_the_rail_beside_the_list(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _page) = full_page(cx, &env, "{}");
    support::click_id(cx, s.win, ids::SIDEBAR_TOGGLE);
    cx.simulate_window_resize(s.win, size(px(1100.), px(900.)));
    support::settle(cx, s.win);
    assert!(
        rail_beside_list(cx, &s),
        "the collapsed sidebar leaves room"
    );
    let section = at(cx, &s, ids::graphics_section("graphics"));
    assert!(section.size.width >= px(740.), "{section:?}");
}

#[gpui_kit::test]
fn the_layout_settles_after_one_extra_frame(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _page) = full_page(cx, &env, "{}");
    support::click_id(cx, s.win, ids::SIDEBAR_TOGGLE);
    cx.simulate_window_resize(s.win, size(px(1000.), px(900.)));
    support::settle(cx, s.win);
    // Growing past the switch point: only the frames the window asks for are drawn. The
    // resize's own frame measures the new column and the next one moves the rail.
    cx.simulate_window_resize(s.win, size(px(1100.), px(900.)));
    cx.run_until_parked();
    cx.update_window(s.win, |_, w, cx| w.simulate_next_frame(cx))
        .unwrap();
    cx.run_until_parked();
    let beside = cx
        .update_window(s.win, |_, w, _| {
            let rail = w
                .try_find(ids::graphics_rail("graphics"))
                .map(|e| e.bounds());
            let section = w
                .try_find(ids::graphics_section("graphics"))
                .map(|e| e.bounds());
            rail.zip(section).map(|(r, s)| r.right() <= s.left())
        })
        .unwrap();
    assert_eq!(beside, Some(true));
}

#[gpui_kit::test]
fn a_page_shorter_than_the_window_does_not_scroll(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, page) = full_page(cx, &env, "{}");
    cx.simulate_window_resize(s.win, size(px(1400.), px(4000.)));
    search(cx, &s, &page, "zzz");
    let before = at(cx, &s, ids::GRAPHICS_STATUS);
    let down = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-500.)));
    cx.update_window(s.win, |_, w, cx| {
        w.scroll(ids::page(Page::Graphics), down, cx)
    })
    .unwrap();
    support::settle(cx, s.win);
    assert_eq!(at(cx, &s, ids::GRAPHICS_STATUS), before);
}

// The page keeps the 48 px gutter every other page has, at both layouts.
#[gpui_kit::test]
fn the_page_uses_the_shared_gutter(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _page) = full_page(cx, &env, "{}");
    for width in [1200., 1400.] {
        cx.simulate_window_resize(s.win, size(px(width), px(900.)));
        support::settle(cx, s.win);
        let column = at(cx, &s, ids::page(Page::Graphics));
        let presets = at(cx, &s, ids::GRAPHICS_PRESETS);
        assert_eq!(
            presets.left() - column.left(),
            px(48.),
            "{width}: {presets:?}"
        );
        assert_eq!(
            column.right() - presets.right(),
            px(48.),
            "{width}: {presets:?}"
        );
    }
}
