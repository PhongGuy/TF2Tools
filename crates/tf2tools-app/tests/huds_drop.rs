//! Dropping files from the desktop onto the HUDs page.

use crate::support;
use crate::support::file_drop;

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::{Entity, TestAppContext};
use tf2tools_app::ids;
use tf2tools_app::pages::huds::HudsPage;
use tf2tools_app::picker::ScriptedPicker;
use tf2tools_app::services::Tf2State;
use tf2tools_core::Tf2Install;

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

/// The HUDs page, the shell's start page, once its first load is done.
fn open_huds(cx: &mut TestAppContext, s: &support::ShellWindow) -> Entity<HudsPage> {
    let page = cx
        .update(|cx| s.shell.read(cx).huds_page())
        .expect("a HUDs page");
    support::wait_real(cx, "HUDs to load", |cx| {
        cx.update(|cx| page.read(cx).is_loaded())
    });
    support::settle(cx, s.win);
    page
}

/// A minimal HUD archive, `<name>/info.vdf` plus a layout file, written into `dir`.
fn hud_zip(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(format!("{name}.zip"));
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file(format!("{name}/info.vdf"), options).unwrap();
    write!(zip, "\"{name}\"\n{{\n\t\"ui_version\"\t\"3\"\n}}\n").unwrap();
    zip.start_file(format!("{name}/resource/ui/hudlayout.res"), options)
        .unwrap();
    write!(zip, "\"Resource/HudLayout.res\"\n{{\n}}\n").unwrap();
    zip.finish().unwrap();
    path
}

/// Drags `paths` over Add HUD and lets go.
fn drop_files(cx: &mut TestAppContext, s: &support::ShellWindow, paths: &[&Path]) {
    file_drop::drag_in(cx, s, ids::HUDS_ADD, paths);
    file_drop::release(cx, s, ids::HUDS_ADD);
}

fn library_huds(s: &support::ShellWindow) -> usize {
    s.services.library.list_huds().unwrap().len()
}

#[gpui_kit::test]
fn dragging_a_file_over_huds_shows_the_drop_target(cx: &mut TestAppContext) {
    let env = support::env();
    let zip = hud_zip(env.tmp.path(), "budhud");
    let s = shell(cx, &env, Arc::new(ScriptedPicker::empty()));
    let _page = open_huds(cx, &s);
    assert!(!support::present(cx, s.win, ids::HUDS_DROP_TARGET));
    file_drop::drag_in(cx, &s, ids::HUDS_ADD, &[&zip]);
    assert!(support::present(cx, s.win, ids::HUDS_DROP_TARGET));
    assert_eq!(
        support::label_of(cx, s.win, ids::HUDS_DROP_TARGET).as_deref(),
        Some("Drop HUDs to import them")
    );
    file_drop::leave(cx, &s);
    assert!(!support::present(cx, s.win, ids::HUDS_DROP_TARGET));
}

#[gpui_kit::test]
fn a_dropped_hud_imports_like_the_button(cx: &mut TestAppContext) {
    let env = support::env();
    let zip = hud_zip(env.tmp.path(), "budhud");
    let picker = Arc::new(ScriptedPicker::empty());
    let s = shell(cx, &env, Arc::clone(&picker));
    let _page = open_huds(cx, &s);
    drop_files(cx, &s, &[&zip]);
    support::wait_real(cx, "the import toast", |cx| {
        support::present(cx, s.win, ids::TOAST)
    });
    assert_eq!(
        support::toast_labels(cx, s.win),
        vec!["HUD imported. budhud added to your library".to_owned()]
    );
    assert_eq!(library_huds(&s), 1);
    assert!(picker.asked().is_empty());
    assert!(!support::present(cx, s.win, ids::HUDS_DROP_TARGET));
}

#[gpui_kit::test]
fn dropping_several_files_imports_each_and_toasts_the_bad_one(cx: &mut TestAppContext) {
    let env = support::env();
    let first = hud_zip(env.tmp.path(), "budhud");
    let notes = env.tmp.path().join("notes.txt");
    std::fs::write(&notes, "not a hud").unwrap();
    let last = hud_zip(env.tmp.path(), "rayshud");
    let s = shell(cx, &env, Arc::new(ScriptedPicker::empty()));
    let _page = open_huds(cx, &s);
    drop_files(cx, &s, &[&first, &notes, &last]);
    support::wait_real(cx, "both HUDs and the end of the import", |cx| {
        library_huds(&s) == 2 && !support::disabled_of(cx, s.win, ids::HUDS_ADD)
    });
    let failed: Vec<String> = (support::toast_labels(cx, s.win).into_iter())
        .filter(|t| t.starts_with("Failed to import HUD. "))
        .collect();
    assert_eq!(failed.len(), 1, "{failed:?}");
}

#[gpui_kit::test]
fn a_drop_while_busy_is_turned_away(cx: &mut TestAppContext) {
    let env = support::env();
    let picked = hud_zip(env.tmp.path(), "budhud");
    let dropped = hud_zip(env.tmp.path(), "rayshud");
    let (picker, release) = ScriptedPicker::held([picked]);
    let s = shell(cx, &env, Arc::new(picker));
    let _page = open_huds(cx, &s);
    support::click_id(cx, s.win, ids::HUDS_ADD);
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
        library_huds(&s) == 1 && !support::disabled_of(cx, s.win, ids::HUDS_ADD)
    });
    support::settle(cx, s.win);
    let names: Vec<String> = (s.services.library.list_huds().unwrap().iter())
        .map(|h| h.name().to_owned())
        .collect();
    assert_eq!(names, vec!["budhud".to_owned()]);
}

// The open file picker has nothing to import yet, so the button keeps its own label.
#[gpui_kit::test]
fn the_button_reads_importing_only_once_a_file_is_picked(cx: &mut TestAppContext) {
    let env = support::env();
    let picked = hud_zip(env.tmp.path(), "budhud");
    let (picker, release) = ScriptedPicker::held([picked]);
    let s = shell(cx, &env, Arc::new(picker));
    let _page = open_huds(cx, &s);
    support::click_id(cx, s.win, ids::HUDS_ADD);
    assert_eq!(
        support::label_of(cx, s.win, ids::HUDS_ADD).as_deref(),
        Some("Add HUD")
    );
    release.release();
    support::wait_real(cx, "the picked import", |cx| {
        library_huds(&s) == 1 && !support::disabled_of(cx, s.win, ids::HUDS_ADD)
    });
}

/// The same minimal HUD as `hud_zip`, unpacked as the folder `<name>` in `dir`.
fn hud_folder(dir: &Path, name: &str) -> PathBuf {
    let root = dir.join(name);
    std::fs::create_dir_all(root.join("resource/ui")).unwrap();
    std::fs::write(root.join("info.vdf"), "\"hud\"\n{\n}\n").unwrap();
    std::fs::write(root.join("resource/ui/hudlayout.res"), "\"r\"\n{\n}\n").unwrap();
    root
}

#[gpui_kit::test]
fn a_dropped_hud_folder_is_added_to_the_library(cx: &mut TestAppContext) {
    let env = support::env();
    let folder = hud_folder(env.tmp.path(), "budhud");
    let s = shell(cx, &env, Arc::new(ScriptedPicker::empty()));
    let _page = open_huds(cx, &s);
    drop_files(cx, &s, &[&folder]);
    support::wait_real(cx, "the import toast", |cx| {
        support::present(cx, s.win, ids::TOAST)
    });
    assert_eq!(
        support::toast_labels(cx, s.win),
        vec!["HUD imported. budhud added to your library".to_owned()]
    );
    assert_eq!(library_huds(&s), 1);
    assert!(folder.join("resource/ui/hudlayout.res").is_file());
}

#[gpui_kit::test]
fn a_dropped_folder_without_a_hud_says_none_was_found(cx: &mut TestAppContext) {
    let env = support::env();
    let folder = env.tmp.path().join("holiday");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("notes.txt"), "not a hud").unwrap();
    let s = shell(cx, &env, Arc::new(ScriptedPicker::empty()));
    let _page = open_huds(cx, &s);
    drop_files(cx, &s, &[&folder]);
    support::wait_real(cx, "the import toast", |cx| {
        support::present(cx, s.win, ids::TOAST)
    });
    assert_eq!(
        support::toast_labels(cx, s.win),
        vec![
            "Failed to import HUD. No HUD was found in this folder. Drop the folder with the HUD's files in it."
                .to_owned()
        ]
    );
    assert_eq!(library_huds(&s), 0);
}
