//! A kit tooltip leaves the screen as soon as its button leaves the pointer, rather than
//! floating over whatever a page change, a scroll or a click put in its place.

use crate::support;

use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, ElementId, TestAppContext};
use tf2tools_app::ids;
use tf2tools_app::pages::hud_store::{HudStorePage, HudStoreSource};
use tf2tools_app::services::Tf2State;
use tf2tools_app::shell::route::Page;
use tf2tools_core::{AddonName, PartKey, Scene, StoreKind, Tf2Install};

const PYRO: &str = "mastercomfig-addon-no-pyroland.vpk";
const HV: &str = "HudPlayerStatus/HudPlayerHealth/PlayerStatusHealthValue";

/// The kit tooltip boxes in the last frame: one-line boxes in the popover colour, told apart
/// from the pages' large popover-coloured panels by their height.
fn tooltip_boxes(cx: &mut TestAppContext, win: AnyWindowHandle) -> Vec<String> {
    support::settle(cx, win);
    cx.update_window(win, |_, w, cx| {
        use gpui_kit::component::ActiveTheme as _;
        let popover: gpui_kit::Background = cx.theme().tokens.popover.into();
        let line = gpui_kit::px(40.).scale(w.scale_factor());
        let mut boxes: Vec<String> = w
            .painted_quads()
            .iter()
            .filter(|q| q.background == popover && q.bounds.size.height < line)
            .map(|q| format!("{:?}", q.bounds))
            .collect();
        boxes.dedup();
        boxes
    })
    .unwrap()
}

/// Lets a pointer resting on a button outwait the tooltip's show delay.
fn outwait_show_delay(cx: &mut TestAppContext, win: AnyWindowHandle) {
    support::settle(cx, win);
    cx.executor().advance_clock(Duration::from_millis(600));
    support::settle(cx, win);
}

fn hover(cx: &mut TestAppContext, win: AnyWindowHandle, id: ElementId) {
    support::settle(cx, win);
    cx.update_window(win, |_, w, cx| w.hover(id, cx)).unwrap();
    outwait_show_delay(cx, win);
}

fn found(env: &support::Env) -> Tf2State {
    Tf2State::Found(Tf2Install::from_path(&env.game).unwrap())
}

// The clock stands still after each gesture below, so a tooltip that only goes once some
// delay runs out still shows when the boxes are read.

#[gpui_kit::test]
fn leaving_the_addons_page_takes_its_tooltip_with_it(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    let vpk = support::vpk_bytes(&[("cfg/addons/x.cfg", b"x".as_slice())]);
    support::seed_library_addon(&s.services, &env, PYRO, "9.0.0", &vpk, false);
    support::click_id(cx, s.win, ids::nav(Page::Addons));
    let delete = ids::addon_delete(&AddonName::new(PYRO).unwrap());
    support::wait_real(cx, "the delete button", |cx| {
        support::present(cx, s.win, delete.clone())
    });
    hover(cx, s.win, delete);
    assert_eq!(tooltip_boxes(cx, s.win).len(), 1, "the tooltip shows");
    support::click_nav(cx, s.win, Page::AddonStore);
    assert_eq!(tooltip_boxes(cx, s.win), Vec::<String>::new());
}

#[gpui_kit::test]
fn scrolling_the_store_takes_the_favorites_tooltip_with_it(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = support::store_window(
        cx,
        &env,
        &server,
        |env| {
            for id in [
                "ahud", "bhud", "chud", "dhud", "ehud", "fhud", "ghud", "hhud",
            ] {
                support::seed_curated(
                    env,
                    id,
                    id,
                    "Someone",
                    None,
                    r#"{"tags":["minimal"],"traits":{"os":["windows","mac","linux"]}}"#,
                );
            }
        },
        |w, cx| HudStorePage::showing(HudStoreSource::Curated, w, cx),
    );
    let tab = cx.update(|cx| page.read(cx).curated()).unwrap();
    support::wait_real(cx, "the curated list", |cx| {
        cx.update(|cx| tab.read(cx).is_loaded())
    });
    // Favorites keeps its place when Clear goes, so the pointer is moved onto it.
    support::click_id(cx, win, ids::STORE_FILTER_CLEAR);
    let favorites = ids::store_favorites_filter(StoreKind::CuratedHuds);
    hover(cx, win, favorites.clone());
    assert_eq!(
        tooltip_boxes(cx, win).len(),
        1,
        "the Favorites tooltip shows"
    );
    let down = gpui_kit::ScrollDelta::Lines(gpui_kit::point(0., -5.));
    cx.update_window(win, |_, w, cx| w.scroll(ids::STORE_GRID, down, cx))
        .unwrap();
    assert_eq!(tooltip_boxes(cx, win), Vec::<String>::new());
    assert!(support::present(cx, win, favorites));
}

#[gpui_kit::test]
fn undoing_back_to_installable_then_picking_a_scene_leaves_no_tooltip(cx: &mut TestAppContext) {
    let env = support::env();
    support::seed_stock_game(&env.game);
    let s = support::shell_window(cx, &env, found(&env));
    support::click_nav(cx, s.win, Page::HudMaker);
    let page = cx.update(|cx| s.shell.read(cx).hud_maker_page()).unwrap();
    support::wait_real(cx, "the HUD to load", |cx| {
        cx.update(|cx| page.read(cx).is_loaded())
    });
    let recolour = |cx: &mut TestAppContext, colour: &str| {
        cx.update(|cx| {
            page.update(cx, |p, cx| {
                let e = p.editor_mut().unwrap();
                e.select(Some(PartKey::new(HV)));
                e.recolour_selected(colour).unwrap();
                cx.notify();
            })
        })
    };
    recolour(cx, "255 0 0 255");
    let input = cx.update(|cx| page.read(cx).name_input().clone());
    cx.update_window(s.win, |_, window, cx| {
        input.update(cx, |st, cx| st.set_value("My HUD", window, cx))
    })
    .unwrap();
    support::click_id(cx, s.win, ids::HUD_MAKER_SAVE);
    support::wait_real(cx, "the save", |cx| {
        cx.update(|cx| !page.read(cx).is_saving())
    });
    recolour(cx, "0 255 0 255");
    recolour(cx, "0 0 255 255");
    hover(cx, s.win, ids::HUD_MAKER_INSTALL.into());
    assert_eq!(tooltip_boxes(cx, s.win).len(), 1, "the tooltip shows");
    support::press(cx, s.win, "ctrl-z");
    assert!(support::disabled_of(cx, s.win, ids::HUD_MAKER_INSTALL));
    support::press(cx, s.win, "ctrl-z");
    assert!(!support::disabled_of(cx, s.win, ids::HUD_MAKER_INSTALL));
    support::click_id(cx, s.win, ids::hud_maker_scene(Scene::ClassSelect));
    assert_eq!(tooltip_boxes(cx, s.win), Vec::<String>::new());
}
