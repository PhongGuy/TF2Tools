//! Dropping files from the desktop onto the Crosshairs page.

use crate::support;
use crate::support::file_drop;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Entity, InputEvent, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, TestAppContext,
};
use tf2tools_app::ids;
use tf2tools_app::pages::crosshairs::CrosshairsPage;
use tf2tools_app::picker::ScriptedPicker;
use tf2tools_app::services::Tf2State;
use tf2tools_app::shell::route::Page;
use tf2tools_core::{Tf2Install, TfClass, WeaponSlot};

fn found(env: &support::Env) -> Tf2State {
    Tf2State::Found(Tf2Install::from_path(&env.game).unwrap())
}

fn shell(
    cx: &mut TestAppContext,
    env: &support::Env,
    picker: Arc<ScriptedPicker>,
) -> support::ShellWindow {
    support::shell_window_with(cx, env, found(env), picker, support::no_steam())
}

/// Opens the Crosshairs page (the shell starts on HUDs) and waits for its load.
fn open_crosshairs(cx: &mut TestAppContext, s: &support::ShellWindow) -> Entity<CrosshairsPage> {
    support::click_id(cx, s.win, ids::nav(Page::Crosshairs));
    let page = cx
        .update(|cx| s.shell.read(cx).crosshairs_page())
        .expect("a Crosshairs page");
    support::wait_real(cx, "Crosshairs to load", |cx| {
        cx.update(|cx| page.read(cx).is_loaded())
    });
    support::settle(cx, s.win);
    page
}

/// A green crosshair `<name>.png` written into `dir`.
fn png_file(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(format!("{name}.png"));
    std::fs::write(&path, support::crosshair_png([0, 255, 0, 255])).unwrap();
    path
}

/// Drags `paths` over Import and lets go.
fn drop_files(cx: &mut TestAppContext, s: &support::ShellWindow, paths: &[&Path]) {
    file_drop::drag_in(cx, s, ids::CROSSHAIRS_IMPORT, paths);
    file_drop::release(cx, s, ids::CROSSHAIRS_IMPORT);
}

fn library_crosshairs(s: &support::ShellWindow) -> usize {
    s.services.library.list_crosshairs().unwrap().len()
}

/// Import reads "Import" again once no import is running; it stays enabled while one does.
fn import_idle(cx: &mut TestAppContext, s: &support::ShellWindow) -> bool {
    support::label_of(cx, s.win, ids::CROSSHAIRS_IMPORT).as_deref() == Some("Import")
}

#[gpui_kit::test]
fn dragging_a_file_over_crosshairs_shows_the_drop_target(cx: &mut TestAppContext) {
    let env = support::env();
    let ring = png_file(env.tmp.path(), "Ring");
    let s = shell(cx, &env, Arc::new(ScriptedPicker::empty()));
    let _page = open_crosshairs(cx, &s);
    assert!(!support::present(cx, s.win, ids::CROSSHAIRS_DROP_TARGET));
    file_drop::drag_in(cx, &s, ids::CROSSHAIRS_IMPORT, &[&ring]);
    assert!(support::present(cx, s.win, ids::CROSSHAIRS_DROP_TARGET));
    assert_eq!(
        support::label_of(cx, s.win, ids::CROSSHAIRS_DROP_TARGET).as_deref(),
        Some("Drop crosshairs to import them")
    );
    file_drop::leave(cx, &s);
    assert!(!support::present(cx, s.win, ids::CROSSHAIRS_DROP_TARGET));
}

#[gpui_kit::test]
fn a_dropped_crosshair_imports_like_the_button(cx: &mut TestAppContext) {
    let env = support::env();
    let ring = png_file(env.tmp.path(), "Ring");
    let picker = Arc::new(ScriptedPicker::empty());
    let s = shell(cx, &env, Arc::clone(&picker));
    let _page = open_crosshairs(cx, &s);
    drop_files(cx, &s, &[&ring]);
    support::wait_real(cx, "the import toast", |cx| {
        support::present(cx, s.win, ids::TOAST)
    });
    assert_eq!(
        support::toast_labels(cx, s.win),
        vec!["Crosshair imported. Ring added to your library".to_owned()]
    );
    assert_eq!(library_crosshairs(&s), 1);
    assert!(picker.asked().is_empty());
    assert!(!support::present(cx, s.win, ids::CROSSHAIRS_DROP_TARGET));
}

#[gpui_kit::test]
fn dropping_several_files_imports_each_and_toasts_the_bad_one(cx: &mut TestAppContext) {
    let env = support::env();
    let first = png_file(env.tmp.path(), "Ring");
    let notes = env.tmp.path().join("notes.txt");
    std::fs::write(&notes, "not a crosshair").unwrap();
    let last = png_file(env.tmp.path(), "Dot");
    let s = shell(cx, &env, Arc::new(ScriptedPicker::empty()));
    let _page = open_crosshairs(cx, &s);
    drop_files(cx, &s, &[&first, &notes, &last]);
    support::wait_real(cx, "both crosshairs and the end of the import", |cx| {
        library_crosshairs(&s) == 2 && import_idle(cx, &s)
    });
    let failed: Vec<String> = (support::toast_labels(cx, s.win).into_iter())
        .filter(|t| t.starts_with("Failed to import crosshair. "))
        .collect();
    assert_eq!(failed.len(), 1, "{failed:?}");
}

#[gpui_kit::test]
fn a_drop_while_busy_is_turned_away(cx: &mut TestAppContext) {
    let env = support::env();
    let picked = png_file(env.tmp.path(), "Ring");
    let dropped = png_file(env.tmp.path(), "Dot");
    let (picker, release) = ScriptedPicker::held([picked]);
    let s = shell(cx, &env, Arc::new(picker));
    let _page = open_crosshairs(cx, &s);
    support::click_id(cx, s.win, ids::CROSSHAIRS_IMPORT);
    drop_files(cx, &s, &[&dropped]);
    assert!(
        support::toast_labels(cx, s.win)
            .iter()
            .any(|t| t.starts_with("Wait for TF2Tools to finish, then try again.")),
        "{:?}",
        support::toast_labels(cx, s.win)
    );
    release.release();
    support::wait_real(cx, "the picked import", |cx| {
        library_crosshairs(&s) == 1 && import_idle(cx, &s)
    });
    support::settle(cx, s.win);
    let names: Vec<String> = (s.services.library.list_crosshairs().unwrap().iter())
        .map(|c| c.name().to_owned())
        .collect();
    assert_eq!(names, vec!["Ring".to_owned()]);
}

/// Dispatches one pointer event to the shell window and lets it settle.
fn send(cx: &mut TestAppContext, s: &support::ShellWindow, event: impl InputEvent) {
    cx.update_window(s.win, |_, w, cx| {
        let _ = w.dispatch_event(event.to_platform_input(), cx);
        w.render_frame(cx);
    })
    .unwrap();
    support::settle(cx, s.win);
}

fn centre(
    cx: &mut TestAppContext,
    s: &support::ShellWindow,
    id: impl Into<gpui_kit::ElementId>,
) -> Point<Pixels> {
    support::bounds_of(cx, s.win, id).unwrap().center()
}

// An in-app drag of a gallery tile is not a file drag, so the board never shows the drop target.
#[gpui_kit::test]
fn dragging_a_crosshair_on_the_board_never_shows_the_drop_target(cx: &mut TestAppContext) {
    let env = support::env();
    let s = shell(cx, &env, Arc::new(ScriptedPicker::empty()));
    let _page = open_crosshairs(cx, &s);
    let first = s.services.builtins.all()[0].clone();
    let from = centre(cx, &s, ids::crosshair_builtin(first.name()));
    let to = centre(cx, &s, ids::loadout_cell(TfClass::Heavy, WeaponSlot::Melee));
    let left = MouseButton::Left;
    let modifiers = Modifiers::default();
    let down = MouseDownEvent {
        button: left,
        position: from,
        modifiers,
        click_count: 1,
        first_mouse: false,
    };
    send(cx, &s, down);
    // Moving in steps starts the drag, then carries the tile over the board's cell.
    for step in 1..=8 {
        let fraction = step as f32 / 8.;
        let position = Point {
            x: from.x + (to.x - from.x) * fraction,
            y: from.y + (to.y - from.y) * fraction,
        };
        let pressed_button = Some(left);
        send(
            cx,
            &s,
            MouseMoveEvent {
                position,
                pressed_button,
                modifiers,
            },
        );
    }
    assert!(
        cx.update(|cx| cx.has_active_drag()),
        "the tile drag started"
    );
    assert!(!support::present(cx, s.win, ids::CROSSHAIRS_DROP_TARGET));
    let up = MouseUpEvent {
        button: left,
        position: to,
        modifiers,
        click_count: 1,
    };
    send(cx, &s, up);
    assert!(!support::present(cx, s.win, ids::CROSSHAIRS_DROP_TARGET));
}

// The open file picker has nothing to import yet, so the button keeps its own label.
#[gpui_kit::test]
fn the_button_reads_importing_only_once_a_file_is_picked(cx: &mut TestAppContext) {
    let env = support::env();
    let picked = png_file(env.tmp.path(), "Ring");
    let (picker, release) = ScriptedPicker::held([picked]);
    let s = shell(cx, &env, Arc::new(picker));
    let _page = open_crosshairs(cx, &s);
    support::click_id(cx, s.win, ids::CROSSHAIRS_IMPORT);
    assert_eq!(
        support::label_of(cx, s.win, ids::CROSSHAIRS_IMPORT).as_deref(),
        Some("Import")
    );
    release.release();
    support::wait_real(cx, "the picked import", |cx| {
        library_crosshairs(&s) == 1 && import_idle(cx, &s)
    });
}
