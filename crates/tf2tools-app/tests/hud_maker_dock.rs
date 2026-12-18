//! The HUD Maker's default panel layout: docked beside the screen, slim rails in narrow windows.

use crate::support;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Bounds, ElementId, Entity, Pixels, TestAppContext, px, size};
use tf2tools_app::ids;
use tf2tools_app::pages::hud_maker::HudMakerPage;
use tf2tools_app::pages::hud_maker::view::{Panel, PanelMode, Places};
use tf2tools_app::services::Tf2State;
use tf2tools_app::shell::route::Page;
use tf2tools_core::{PartKey, Tf2Install};

// A rail is a slim strip at the area's edge, far narrower than either open panel.
const RAIL_MAX: f32 = 48.;

fn stock_shell(cx: &mut TestAppContext, env: &support::Env) -> support::ShellWindow {
    support::seed_stock_game(&env.game);
    let found = Tf2State::Found(Tf2Install::from_path(&env.game).unwrap());
    support::shell_window(cx, env, found)
}

fn open_maker(cx: &mut TestAppContext, s: &support::ShellWindow) -> Entity<HudMakerPage> {
    support::click_nav(cx, s.win, Page::HudMaker);
    let page = cx
        .update(|cx| s.shell.read(cx).hud_maker_page())
        .expect("a HUD Maker page");
    support::wait_real(cx, "the HUD to load", |cx| {
        cx.update(|cx| page.read(cx).is_loaded())
    });
    support::settle(cx, s.win);
    page
}

fn resize(cx: &mut TestAppContext, s: &support::ShellWindow, w: f32, h: f32) {
    cx.simulate_window_resize(s.win, size(px(w), px(h)));
    support::settle(cx, s.win);
}

fn bounds(cx: &mut TestAppContext, s: &support::ShellWindow, id: &'static str) -> Bounds<Pixels> {
    support::bounds_of(cx, s.win, ElementId::from(id)).unwrap_or_else(|| panic!("no {id}"))
}

fn saved_places(s: &support::ShellWindow) -> Option<Places> {
    let settings = s.services.db.settings().unwrap();
    settings.hud_maker_panel().and_then(Places::from_setting)
}

// Neither panel, open or a rail, may lie over the screen.
fn assert_uncovered(cx: &mut TestAppContext, s: &support::ShellWindow, at: (f32, f32)) {
    let canvas = bounds(cx, s, ids::HUD_MAKER_CANVAS);
    for id in [ids::HUD_MAKER_PANEL, ids::HUD_MAKER_PARTS_PANEL] {
        let panel = bounds(cx, s, id);
        assert!(
            !panel.intersects(&canvas),
            "{at:?}: {id} {panel:?} covers the canvas {canvas:?}"
        );
    }
}

#[gpui_kit::test]
fn the_default_panels_dock_beside_the_canvas_in_roomy_windows(cx: &mut TestAppContext) {
    let env = support::env();
    let s = stock_shell(cx, &env);
    let page = open_maker(cx, &s);
    for (w, h) in [(1280., 800.), (1440., 900.)] {
        resize(cx, &s, w, h);
        assert_uncovered(cx, &s, (w, h));
        let shown = cx.update(|cx| page.read(cx).mode_shown(Panel::Options));
        assert_eq!(shown, PanelMode::DockLeft, "{w}x{h}");
        // The part settings stand open on the left; the part list waits as a rail on the right.
        assert!(support::present(cx, s.win, ids::HUD_MAKER_PANEL_BODY));
        let area = bounds(cx, &s, ids::HUD_MAKER_CANVAS_AREA);
        let parts = bounds(cx, &s, ids::HUD_MAKER_PARTS_PANEL);
        assert!(parts.size.width <= px(RAIL_MAX), "{w}x{h}: {parts:?}");
        assert!((parts.right() - area.right()).abs() <= px(1.), "{parts:?}");
    }
}

#[gpui_kit::test]
fn the_open_part_list_docks_beside_the_canvas_too(cx: &mut TestAppContext) {
    let env = support::env();
    let s = stock_shell(cx, &env);
    let _page = open_maker(cx, &s);
    resize(cx, &s, 1440., 900.);
    support::click_id(cx, s.win, ids::HUD_MAKER_PARTS_PANEL_COLLAPSE);
    assert!(support::present(cx, s.win, ids::HUD_MAKER_PARTS));
    assert_uncovered(cx, &s, (1440., 900.));
}

#[gpui_kit::test]
fn narrow_windows_fold_the_panels_to_rails(cx: &mut TestAppContext) {
    let env = support::env();
    let s = stock_shell(cx, &env);
    let _page = open_maker(cx, &s);
    resize(cx, &s, 800., 600.);
    assert_uncovered(cx, &s, (800., 600.));
    assert!(!support::present(cx, s.win, ids::HUD_MAKER_PANEL_BODY));
    for id in [ids::HUD_MAKER_PANEL, ids::HUD_MAKER_PARTS_PANEL] {
        let rail = bounds(cx, &s, id);
        assert!(rail.size.width <= px(RAIL_MAX), "{id} {rail:?}");
    }
    // Growing the window docks the side panel open again.
    resize(cx, &s, 1280., 800.);
    assert!(support::present(cx, s.win, ids::HUD_MAKER_PANEL_BODY));
}

#[gpui_kit::test]
fn a_rail_opens_its_panel_on_demand_without_saving_it(cx: &mut TestAppContext) {
    let env = support::env();
    let s = stock_shell(cx, &env);
    let page = open_maker(cx, &s);
    resize(cx, &s, 800., 600.);
    let before = cx.update(|cx| page.read(cx).place_of(Panel::Options));
    support::click_id(cx, s.win, ids::HUD_MAKER_PANEL_COLLAPSE);
    assert!(support::present(cx, s.win, ids::HUD_MAKER_PANEL_BODY));
    assert_eq!(
        cx.update(|cx| page.read(cx).place_of(Panel::Options)),
        before
    );
    support::click_id(cx, s.win, ids::HUD_MAKER_PANEL_COLLAPSE);
    assert!(!support::present(cx, s.win, ids::HUD_MAKER_PANEL_BODY));
    assert_uncovered(cx, &s, (800., 600.));
    assert_eq!(saved_places(&s), None);
}

#[gpui_kit::test]
fn a_collapsed_docked_panel_gives_its_column_to_the_canvas(cx: &mut TestAppContext) {
    let env = support::env();
    let s = stock_shell(cx, &env);
    let _page = open_maker(cx, &s);
    resize(cx, &s, 1440., 900.);
    let open = bounds(cx, &s, ids::HUD_MAKER_CANVAS);
    support::click_id(cx, s.win, ids::HUD_MAKER_PANEL_COLLAPSE);
    let railed = bounds(cx, &s, ids::HUD_MAKER_CANVAS);
    assert!(
        railed.size.width > open.size.width,
        "{railed:?} vs {open:?}"
    );
    assert_uncovered(cx, &s, (1440., 900.));
    support::wait_real(cx, "the setting", |_| {
        saved_places(&s).is_some_and(|p| p.options.collapsed)
    });
}

#[gpui_kit::test]
fn the_players_float_choice_is_remembered(cx: &mut TestAppContext) {
    let env = support::env();
    let s = stock_shell(cx, &env);
    let _page = open_maker(cx, &s);
    support::click_id(cx, s.win, ids::HUD_MAKER_PANEL_FLOAT);
    support::wait_real(cx, "the setting", |_| {
        saved_places(&s).is_some_and(|p| p.options.mode == PanelMode::Floating)
    });
    support::click_id(cx, s.win, ids::nav(Page::Huds));
    let page = open_maker(cx, &s);
    let shown = cx.update(|cx| page.read(cx).mode_shown(Panel::Options));
    assert_eq!(shown, PanelMode::Floating);
}

// At 1280x800 with the default docks, every toolbar control shares the first row.
#[gpui_kit::test]
fn the_docked_toolbar_fits_one_row_at_1280(cx: &mut TestAppContext) {
    let env = support::env();
    let s = stock_shell(cx, &env);
    let page = open_maker(cx, &s);
    resize(cx, &s, 1280., 800.);
    let shown = cx.update(|cx| page.read(cx).mode_shown(Panel::Options));
    assert_eq!(shown, PanelMode::DockLeft);
    let row = [
        ids::HUD_MAKER_SCREEN_MENU,
        ids::HUD_MAKER_UNDO,
        ids::HUD_MAKER_NAME,
        ids::HUD_MAKER_SAVE,
        ids::HUD_MAKER_INSTALL,
        ids::HUD_MAKER_ZOOM,
        ids::HUD_MAKER_MORE,
        ids::HUD_MAKER_TOOLBAR_COLLAPSE,
    ]
    .map(|id| (id, bounds(cx, &s, id)));
    let bar = bounds(cx, &s, ids::HUD_MAKER_TOOLBAR);
    let first = bounds(cx, &s, ids::HUD_MAKER_UNDO).top();
    for (id, b) in &row {
        assert!(
            (b.top() - first).abs() <= px(1.),
            "{id} wrapped to a second row; toolbar {bar:?}, controls {row:?}"
        );
    }
    // The name gives way only as far as it must, and never past a usable width.
    let name = bounds(cx, &s, ids::HUD_MAKER_NAME).size.width;
    assert!(
        name >= px(160.) && name <= px(200.),
        "name is {name:?} wide"
    );
}

const HEALTH: &str = "HudPlayerStatus/HudPlayerHealth/PlayerStatusHealthValue";

// Hovers a toolbar button's holder and reads the tooltip it shows.
fn tip_of(cx: &mut TestAppContext, s: &support::ShellWindow, id: &'static str) -> Option<String> {
    let holder = ids::hud_maker_tip_for(&id.into());
    cx.update_window(s.win, |_, w, cx| w.hover(holder, cx))
        .unwrap();
    support::settle(cx, s.win);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(800));
    support::settle(cx, s.win);
    support::label_of(cx, s.win, ids::HUD_MAKER_TIP)
}

// At 1280x800 docked, Save and Install are icon squares that still say what they do, to a
// screen reader and on hover; a wide window gives them their words back.
#[gpui_kit::test]
fn save_and_install_drop_their_words_at_1280_and_keep_their_names(cx: &mut TestAppContext) {
    let env = support::env();
    let s = stock_shell(cx, &env);
    let page = open_maker(cx, &s);
    resize(cx, &s, 1280., 800.);
    // A saved, unchanged HUD with a name, so neither button has a more pressing tip to show.
    cx.update(|cx| {
        page.update(cx, |p, cx| {
            let e = p.editor_mut().unwrap();
            e.select(Some(PartKey::new(HEALTH)));
            e.recolour_selected("255 0 0 255").unwrap();
            cx.notify();
        })
    });
    let input = cx.update(|cx| page.read(cx).name_input().clone());
    cx.update_window(s.win, |_, window, cx| {
        input.update(cx, |st, cx| st.set_value("My HUD", window, cx))
    })
    .unwrap();
    support::click_id(cx, s.win, ids::HUD_MAKER_SAVE);
    support::wait_real(cx, "the save", |cx| {
        cx.update(|cx| !page.read(cx).is_saving())
    });
    for (id, name) in [
        (ids::HUD_MAKER_SAVE, "Save"),
        (ids::HUD_MAKER_INSTALL, "Install"),
    ] {
        let b = bounds(cx, &s, id);
        assert!(
            b.size.width <= b.size.height + px(1.),
            "{id} still shows its words at 1280: {b:?}"
        );
        assert_eq!(
            support::label_of(cx, s.win, id).as_deref(),
            Some(name),
            "{id}"
        );
        assert_eq!(tip_of(cx, &s, id).as_deref(), Some(name), "{id}");
    }
    resize(cx, &s, 1920., 1080.);
    for (id, name) in [
        (ids::HUD_MAKER_SAVE, "Save"),
        (ids::HUD_MAKER_INSTALL, "Install"),
    ] {
        let b = bounds(cx, &s, id);
        assert!(
            b.size.width >= b.size.height * 1.5,
            "{id} shows no words in a wide window: {b:?}"
        );
        assert_eq!(
            support::label_of(cx, s.win, id).as_deref(),
            Some(name),
            "{id}"
        );
    }
}
