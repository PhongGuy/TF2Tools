//! Dropping files from the desktop onto the Sounds page.

use crate::support;
use crate::support::file_drop;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::{Entity, TestAppContext};
use tf2tools_app::ids;
use tf2tools_app::pages::sounds::SoundsPage;
use tf2tools_app::picker::ScriptedPicker;
use tf2tools_app::services::Tf2State;
use tf2tools_app::shell::route::Page;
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

/// Opens the Sounds page (the shell starts on HUDs) and waits for its load and the saved volume.
fn open_sounds(cx: &mut TestAppContext, s: &support::ShellWindow) -> Entity<SoundsPage> {
    support::click_id(cx, s.win, ids::nav(Page::Sounds));
    let page = cx
        .update(|cx| s.shell.read(cx).sounds_page())
        .expect("a Sounds page");
    support::wait_real(cx, "Sounds to load", |cx| {
        cx.update(|cx| {
            let page = page.read(cx);
            page.is_loaded() && page.player().read(cx).is_ready()
        })
    });
    support::settle(cx, s.win);
    page
}

/// A TF2-playable WAV: 16-bit stereo PCM at 44.1 kHz, `frames` frames of silence.
fn wav(frames: u32) -> Vec<u8> {
    let channels: u16 = 2;
    let align = u32::from(channels) * 2;
    let data_len = frames * align;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&44_100u32.to_le_bytes());
    out.extend_from_slice(&(44_100 * align).to_le_bytes());
    out.extend_from_slice(&(align as u16).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.resize(out.len() + data_len as usize, 0);
    out
}

/// A playable `<name>.wav` written into `dir`.
fn wav_file(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(format!("{name}.wav"));
    std::fs::write(&path, wav(441)).unwrap();
    path
}

/// Drags `paths` over Add sound and lets go.
fn drop_files(cx: &mut TestAppContext, s: &support::ShellWindow, paths: &[&Path]) {
    file_drop::drag_in(cx, s, ids::SOUNDS_ADD, paths);
    file_drop::release(cx, s, ids::SOUNDS_ADD);
}

fn library_sounds(s: &support::ShellWindow) -> usize {
    s.services.library.list_sounds().unwrap().len()
}

#[gpui_kit::test]
fn dragging_a_file_over_sounds_shows_the_drop_target(cx: &mut TestAppContext) {
    let env = support::env();
    let ding = wav_file(env.tmp.path(), "Ding");
    let s = shell(cx, &env, Arc::new(ScriptedPicker::empty()));
    let _page = open_sounds(cx, &s);
    assert!(!support::present(cx, s.win, ids::SOUNDS_DROP_TARGET));
    file_drop::drag_in(cx, &s, ids::SOUNDS_ADD, &[&ding]);
    assert!(support::present(cx, s.win, ids::SOUNDS_DROP_TARGET));
    assert_eq!(
        support::label_of(cx, s.win, ids::SOUNDS_DROP_TARGET).as_deref(),
        Some("Drop sounds to import them")
    );
    file_drop::leave(cx, &s);
    assert!(!support::present(cx, s.win, ids::SOUNDS_DROP_TARGET));
}

#[gpui_kit::test]
fn a_dropped_sound_imports_like_the_button(cx: &mut TestAppContext) {
    let env = support::env();
    let ding = wav_file(env.tmp.path(), "Classic Ding");
    let picker = Arc::new(ScriptedPicker::empty());
    let s = shell(cx, &env, Arc::clone(&picker));
    let _page = open_sounds(cx, &s);
    drop_files(cx, &s, &[&ding]);
    support::wait_real(cx, "the import toast", |cx| {
        support::present(cx, s.win, ids::TOAST)
    });
    assert_eq!(
        support::toast_labels(cx, s.win),
        vec!["Sound imported. Classic Ding added to your library".to_owned()]
    );
    assert_eq!(library_sounds(&s), 1);
    assert!(picker.asked().is_empty());
    assert!(!support::present(cx, s.win, ids::SOUNDS_DROP_TARGET));
}

#[gpui_kit::test]
fn dropping_several_files_imports_each_and_toasts_the_bad_one(cx: &mut TestAppContext) {
    let env = support::env();
    let first = wav_file(env.tmp.path(), "Ding");
    let notes = env.tmp.path().join("notes.txt");
    std::fs::write(&notes, "not a sound").unwrap();
    let last = wav_file(env.tmp.path(), "Boom");
    let s = shell(cx, &env, Arc::new(ScriptedPicker::empty()));
    let _page = open_sounds(cx, &s);
    drop_files(cx, &s, &[&first, &notes, &last]);
    support::wait_real(cx, "both sounds and the end of the import", |cx| {
        library_sounds(&s) == 2 && !support::disabled_of(cx, s.win, ids::SOUNDS_ADD)
    });
    let failed: Vec<String> = (support::toast_labels(cx, s.win).into_iter())
        .filter(|t| t.starts_with("Failed to import sound. "))
        .collect();
    assert_eq!(failed.len(), 1, "{failed:?}");
}

#[gpui_kit::test]
fn a_drop_while_busy_is_turned_away(cx: &mut TestAppContext) {
    let env = support::env();
    let picked = wav_file(env.tmp.path(), "Ding");
    let dropped = wav_file(env.tmp.path(), "Boom");
    let (picker, release) = ScriptedPicker::held([picked]);
    let s = shell(cx, &env, Arc::new(picker));
    let _page = open_sounds(cx, &s);
    support::click_id(cx, s.win, ids::SOUNDS_ADD);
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
        library_sounds(&s) == 1 && !support::disabled_of(cx, s.win, ids::SOUNDS_ADD)
    });
    support::settle(cx, s.win);
    let names: Vec<String> = (s.services.library.list_sounds().unwrap().iter())
        .map(|h| h.name().to_owned())
        .collect();
    assert_eq!(names, vec!["Ding".to_owned()]);
}

// The open file picker has nothing to import yet, so the button keeps its own label.
#[gpui_kit::test]
fn the_button_reads_importing_only_once_a_file_is_picked(cx: &mut TestAppContext) {
    let env = support::env();
    let picked = wav_file(env.tmp.path(), "Ding");
    let (picker, release) = ScriptedPicker::held([picked]);
    let s = shell(cx, &env, Arc::new(picker));
    let _page = open_sounds(cx, &s);
    support::click_id(cx, s.win, ids::SOUNDS_ADD);
    assert_eq!(
        support::label_of(cx, s.win, ids::SOUNDS_ADD).as_deref(),
        Some("Add Sound")
    );
    release.release();
    support::wait_real(cx, "the picked import", |cx| {
        library_sounds(&s) == 1 && !support::disabled_of(cx, s.win, ids::SOUNDS_ADD)
    });
}
