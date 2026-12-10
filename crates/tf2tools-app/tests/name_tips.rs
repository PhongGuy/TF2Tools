//! Long library names: a sound card and a crosshair tile cut a long name to fit, and hovering
//! either shows the whole name in a tooltip.

use crate::support;

use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, ElementId, TestAppContext};
use tf2tools_app::ids;
use tf2tools_app::services::Tf2State;
use tf2tools_app::shell::route::Page;
use tf2tools_core::{Provenance, Tf2Install};

// Hovers `id` until its tooltip would show, and returns the text of tooltip `tip`.
fn tip_of(
    cx: &mut TestAppContext,
    s: &support::ShellWindow,
    id: ElementId,
    tip: &'static str,
) -> Option<String> {
    cx.update_window(s.win, |_, w, cx| w.hover(id, cx)).unwrap();
    support::settle(cx, s.win);
    cx.executor().advance_clock(Duration::from_millis(800));
    support::settle(cx, s.win);
    support::label_of(cx, s.win, tip)
}

const SOUND: &str = "hitsound_final_v2 - The Ultimate Competitive Hitsound Collection";

#[gpui_kit::test]
fn a_long_sound_name_shows_whole_in_its_tooltip(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(
        cx,
        &env,
        Tf2State::Found(Tf2Install::from_path(&env.game).unwrap()),
    );
    let path = env.tmp.path().join("hit.wav");
    std::fs::write(&path, support::wav_bytes()).unwrap();
    let sound = s
        .services
        .library
        .import_sound(&path, SOUND, Provenance::Local)
        .unwrap();
    support::click_id(cx, s.win, ids::nav(Page::Sounds));
    let page = cx.update(|cx| s.shell.read(cx).sounds_page()).unwrap();
    support::wait_real(cx, "Sounds to load", |cx| {
        cx.update(|cx| page.read(cx).is_loaded())
    });
    let name = ids::sound_name(sound.folder_name());
    assert_eq!(
        support::label_of(cx, s.win, name.clone()).as_deref(),
        Some(SOUND)
    );
    assert_eq!(
        tip_of(cx, &s, name, ids::SOUND_NAME_TIP).as_deref(),
        Some(SOUND)
    );
}

const CROSSHAIR: &str = "Competitive Crosshair Pack Volume Two 17";

#[gpui_kit::test]
fn a_long_crosshair_name_shows_whole_in_its_tooltip(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, Tf2State::Missing { saved: None });
    let crosshair = support::seed_crosshair(&s.services, &env, CROSSHAIR);
    support::click_id(cx, s.win, ids::nav(Page::Crosshairs));
    let tile = ids::crosshair_library(crosshair.folder_name());
    support::wait_real(cx, "the tile", |cx| {
        support::present(cx, s.win, tile.clone())
    });
    assert_eq!(
        tip_of(cx, &s, tile, ids::CROSSHAIR_TILE_TIP).as_deref(),
        Some(CROSSHAIR)
    );
}
