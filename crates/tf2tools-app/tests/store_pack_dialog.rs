use crate::support;

use std::time::Duration;

use gpui_kit::component::WindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext};
use tf2tools_app::audio::AudioCall;
use tf2tools_app::ids;
use tf2tools_app::pages::sound_store::body::sound_body;
use tf2tools_app::services::Services;
use tf2tools_app::store_detail::{DetailItem, open_detail};
use tf2tools_app::store_download::{DownloadJob, DownloadTarget, StoreDownloads};
use tf2tools_app::store_pack::{
    PackDialog, PackFlavour, PackState, PackTarget, open_pack_dialog, pack_key,
};
use tf2tools_app::tokio_bridge;
use tf2tools_core::to_tf2_wav;
use tf2tools_core::{GbId, StoreFile, StoreItemId, StoreKind};

/// 441 frames of 44.1 kHz mono 16-bit silence: listed Converted.
fn mono_wav() -> Vec<u8> {
    let data_len: u32 = 441 * 2;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&44_100u32.to_le_bytes());
    out.extend_from_slice(&(44_100u32 * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.resize(out.len() + data_len as usize, 0);
    out
}

/// a.zip/hitsound.wav (ready), b.zip/hitsound.wav (converted), evil.zip (an unsafe path, so
/// skipped) and extra.mp3 (refused): rows a, b, extra.
fn pack() -> Vec<u8> {
    let (ready, mono) = (support::wav_bytes(), mono_wav());
    let a = support::zip_of(&[("hitsound.wav", ready.as_slice())]);
    let b = support::zip_of(&[("hitsound.wav", mono.as_slice())]);
    let evil = support::zip_of(&[("../evil.wav", ready.as_slice())]);
    support::zip_of(&[
        ("a.zip", a.as_slice()),
        ("b.zip", b.as_slice()),
        ("evil.zip", evil.as_slice()),
        ("extra.mp3", b"ID3".as_slice()),
    ])
}

/// The names under `<data>/tmp` that are open packs' scratch dirs.
fn pack_dirs(env: &support::Env) -> usize {
    std::fs::read_dir(env.data.tmp_dir())
        .map(|dir| {
            dir.filter(|e| {
                e.as_ref()
                    .is_ok_and(|e| e.file_name().to_string_lossy().starts_with("pack-"))
            })
            .count()
        })
        .unwrap_or(0)
}

/// A Sound Store window over `body` served as Sound 5's only file (Sound 6 serves one slow WAV),
/// with the pack dialog open on file 0 of Sound 5 and the page's player.
fn opened(
    cx: &mut TestAppContext,
    env: &support::Env,
    server: &support::StoreServer,
    body: Vec<u8>,
) -> (support::SoundStoreWindow, Entity<PackDialog>) {
    server.mount_sound_files(5, &[("pack.zip", body)], Duration::ZERO);
    server.mount_sound_files(
        6,
        &[("slow.wav", support::wav_bytes())],
        Duration::from_secs(2),
    );
    let w = support::sound_store_window(cx, env, server, |env| {
        support::seed_sounds(
            env,
            &[(5, "Pack", "hitsound", None), (6, "Slow", "hitsound", None)],
        );
    });
    let file = sound_file(cx, 5);
    let target = PackTarget {
        gb: GbId::new(5),
        name: "Pack".into(),
        file_index: 0,
        file,
    };
    let player = cx.update(|cx| w.page.read(cx).player().downgrade());
    let dialog = cx
        .update_window(w.win, |_, window, cx| {
            open_pack_dialog(target, PackFlavour::Sounds(player), window, cx)
        })
        .unwrap();
    (w, dialog)
}

fn sound_file(cx: &mut TestAppContext, gb: u64) -> StoreFile {
    let store = cx.update(|cx| cx.global::<Services>().store.clone());
    let rt = cx.update(|cx| tokio_bridge::handle(cx));
    rt.block_on(store.item_files(StoreKind::Sounds, &StoreItemId::GameBanana(GbId::new(gb))))
        .unwrap()
        .remove(0)
}

fn wait_ready(cx: &mut TestAppContext, dialog: &Entity<PackDialog>) {
    support::wait_real(cx, "the pack to open", |cx| {
        cx.update(|cx| matches!(dialog.read(cx).state(), PackState::Ready))
    });
}

fn ticks(cx: &mut TestAppContext, dialog: &Entity<PackDialog>) -> Vec<bool> {
    cx.update(|cx| {
        let s = dialog.read(cx).selection().expect("listed");
        (0..s.rows().len()).map(|i| s.is_ticked(i)).collect()
    })
}

#[test]
fn a_pack_members_player_key_names_item_file_and_row() {
    assert_eq!(pack_key(GbId::new(5), 0, 2), "store-pack:5:0:2");
}

#[gpui_kit::test]
fn the_dialog_opens_the_pack_and_selects_its_usable_members(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (w, dialog) = opened(cx, &env, &server, pack());
    assert!(support::present(cx, w.win, ids::STORE_PACK));
    wait_ready(cx, &dialog);
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_PACK_TITLE).as_deref(),
        Some("Choose sounds")
    );
    assert!(!support::present(cx, w.win, ids::STORE_PACK_PROGRESS));
    assert_eq!(ticks(cx, &dialog), [true, true, false]);
    assert_eq!(pack_dirs(&env), 1);
}

#[gpui_kit::test]
fn a_pack_that_fails_to_open_says_why_and_retries(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let body = support::zip_of(&[("readme.txt", b"hi".as_slice())]);
    let (w, dialog) = opened(cx, &env, &server, body);
    support::wait_real(cx, "the failure", |cx| {
        support::present(cx, w.win, ids::STORE_PACK_ERROR)
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_PACK_ERROR).as_deref(),
        Some("This download has nothing TF2Tools can use. Pick another file.")
    );
    assert_eq!(server.requests_where(|p| p == "/dl/5/0"), 1);
    support::click_id(cx, w.win, ids::STORE_PACK_RETRY);
    support::wait_real(cx, "the second try", |cx| {
        server.requests_where(|p| p == "/dl/5/0") == 2
            && support::present(cx, w.win, ids::STORE_PACK_ERROR)
    });
    // Retry leaves Failed at once, so a Retry that only redraws the failure is caught.
    let opening = cx.update(|cx| {
        dialog.update(cx, |d, cx| {
            d.retry(cx);
            matches!(d.state(), PackState::Opening)
        })
    });
    assert!(opening, "Retry starts a new open");
    support::wait_real(cx, "the third try", |cx| {
        server.requests_where(|p| p == "/dl/5/0") == 3
            && support::present(cx, w.win, ids::STORE_PACK_ERROR)
    });
}

#[gpui_kit::test]
fn closing_the_dialog_closes_its_pack(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (w, dialog) = opened(cx, &env, &server, pack());
    wait_ready(cx, &dialog);
    assert_eq!(pack_dirs(&env), 1);
    drop(dialog);
    cx.update_window(w.win, |_, window, cx| window.close_dialog(cx))
        .unwrap();
    // Frames must be drawn for the kit to finish closing and drop the dialog's builder.
    support::wait_real(cx, "the pack's scratch to go", |cx| {
        support::settle(cx, w.win);
        pack_dirs(&env) == 0
    });
    assert!(!support::present(cx, w.win, ids::STORE_PACK));
}

fn wait_rows(cx: &mut TestAppContext, w: &support::SoundStoreWindow) {
    support::wait_real(cx, "the pack's members", |cx| {
        support::present(cx, w.win, ids::store_pack_check(0))
    });
}

#[gpui_kit::test]
fn the_dialog_lists_every_member_with_its_tick_and_status(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (w, dialog) = opened(cx, &env, &server, pack());
    wait_rows(cx, &w);
    for (i, label) in ["a", "b", "extra"].iter().enumerate() {
        assert_eq!(
            support::label_of(cx, w.win, ids::store_pack_check(i)).as_deref(),
            Some(*label)
        );
    }
    assert_eq!(ticks(cx, &dialog), [true, true, false]);
    assert!(!support::present(cx, w.win, ids::store_pack_status(0)));
    assert_eq!(
        support::label_of(cx, w.win, ids::store_pack_status(1)).as_deref(),
        Some("Converted for TF2")
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::store_pack_status(2)).as_deref(),
        Some("MP3 or OGG file. TF2 only plays WAV.")
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_PACK_DOWNLOAD).as_deref(),
        Some("Download selected (2)")
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_PACK_SKIPPED).as_deref(),
        Some("Some archives in this pack didn't open, so their sounds are missing:")
    );
    let line = support::label_of(cx, w.win, ids::store_pack_skip(0)).unwrap();
    assert!(
        line.starts_with("evil.zip: ") && line.contains("../evil.wav"),
        "{line}"
    );
}

#[gpui_kit::test]
fn ticks_and_select_all_drive_the_download_count(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (w, dialog) = opened(cx, &env, &server, pack());
    wait_rows(cx, &w);
    let download =
        |cx: &mut TestAppContext| support::label_of(cx, w.win, ids::STORE_PACK_DOWNLOAD).unwrap();
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_PACK_SELECT_ALL).as_deref(),
        Some("Select none")
    );
    support::click_id(cx, w.win, ids::store_pack_check(0));
    assert_eq!(download(cx), "Download selected (1)");
    support::click_id(cx, w.win, ids::store_pack_check(2));
    assert_eq!(
        ticks(cx, &dialog),
        [false, true, false],
        "a refused row never ticks"
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_PACK_SELECT_ALL).as_deref(),
        Some("Select all")
    );
    support::click_id(cx, w.win, ids::STORE_PACK_SELECT_ALL);
    assert_eq!(download(cx), "Download selected (2)");
    support::click_id(cx, w.win, ids::STORE_PACK_SELECT_ALL);
    assert_eq!(download(cx), "Download selected (0)");
    assert!(support::disabled_of(cx, w.win, ids::STORE_PACK_DOWNLOAD));
}

#[gpui_kit::test]
fn download_selected_imports_the_ticks_and_marks_them(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (w, dialog) = opened(cx, &env, &server, pack());
    wait_rows(cx, &w);
    support::click_id(cx, w.win, ids::store_pack_check(0));
    support::click_id(cx, w.win, ids::STORE_PACK_DOWNLOAD);
    let d = cx.update(|cx| StoreDownloads::global(cx)).unwrap();
    support::wait_real(cx, "the import", |cx| cx.update(|cx| !d.read(cx).is_busy()));
    let sounds = cx
        .update(|cx| cx.global::<Services>().library.list_sounds())
        .unwrap();
    let names: Vec<String> = sounds.iter().map(|s| s.name().to_string()).collect();
    assert_eq!(names, ["b - Pack"]);
    support::wait_real(cx, "the row marked", |cx| {
        support::label_of(cx, w.win, ids::store_pack_status(1)).as_deref() == Some("In Library")
    });
    assert_eq!(ticks(cx, &dialog), [false, true, false]);
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_PACK_DOWNLOAD).as_deref(),
        Some("Download selected (0)")
    );
    assert!(support::disabled_of(cx, w.win, ids::STORE_PACK_DOWNLOAD));
    assert_eq!(
        server.requests_where(|p| p == "/dl/5/0"),
        1,
        "the open pack is reused"
    );
}

#[gpui_kit::test]
fn select_all_is_disabled_once_every_usable_member_is_in_the_library(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (w, _dialog) = opened(cx, &env, &server, pack());
    wait_rows(cx, &w);
    assert!(!support::disabled_of(cx, w.win, ids::STORE_PACK_SELECT_ALL));
    support::click_id(cx, w.win, ids::STORE_PACK_DOWNLOAD);
    let d = cx.update(|cx| StoreDownloads::global(cx)).unwrap();
    support::wait_real(cx, "the import", |cx| cx.update(|cx| !d.read(cx).is_busy()));
    support::wait_real(cx, "both rows marked", |cx| {
        (0..2).all(|i| {
            support::label_of(cx, w.win, ids::store_pack_status(i)).as_deref() == Some("In Library")
        })
    });
    assert!(support::disabled_of(cx, w.win, ids::STORE_PACK_DOWNLOAD));
    assert!(
        support::disabled_of(cx, w.win, ids::STORE_PACK_SELECT_ALL),
        "no row can be ticked, so select all has nothing to do"
    );
}

#[gpui_kit::test]
fn another_download_disables_download_selected(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (w, _dialog) = opened(cx, &env, &server, pack());
    wait_rows(cx, &w);
    assert!(!support::disabled_of(cx, w.win, ids::STORE_PACK_DOWNLOAD));
    let slow = sound_file(cx, 6);
    let d = cx.update(|cx| StoreDownloads::global(cx)).unwrap();
    let target = DownloadTarget {
        kind: StoreKind::Sounds,
        item: StoreItemId::GameBanana(GbId::new(6)),
        name: "Slow".into(),
    };
    let win = w.win;
    assert!(cx.update(|cx| d.update(cx, |d, cx| d.start(
        target,
        slow,
        DownloadJob::Whole,
        win,
        cx
    ))));
    assert!(support::disabled_of(cx, w.win, ids::STORE_PACK_DOWNLOAD));
    assert_eq!(
        support::description_of(cx, w.win, ids::STORE_PACK_DOWNLOAD).as_deref(),
        Some("Another download is running. You can start this one when it finishes.")
    );
    support::wait_real(cx, "the slow download", |cx| {
        cx.update(|cx| !d.read(cx).is_busy())
    });
    assert!(!support::disabled_of(cx, w.win, ids::STORE_PACK_DOWNLOAD));
    assert_eq!(
        support::description_of(cx, w.win, ids::STORE_PACK_DOWNLOAD),
        None
    );
}

#[gpui_kit::test]
fn another_download_says_why_choose_sounds_waits(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_sound_files(5, &[("pack.zip", pack())], Duration::ZERO);
    server.mount_sound_files(
        6,
        &[("slow.wav", support::wav_bytes())],
        Duration::from_secs(2),
    );
    let w = support::sound_store_window(cx, &env, &server, |env| {
        support::seed_sounds(
            env,
            &[(5, "Pack", "hitsound", None), (6, "Slow", "hitsound", None)],
        );
    });
    let player = cx.update(|cx| w.page.read(cx).player().downgrade());
    let item = DetailItem {
        kind: StoreKind::Sounds,
        id: StoreItemId::GameBanana(GbId::new(5)),
        name: "Pack".into(),
        in_library: false,
    };
    cx.update_window(w.win, |_, window, cx| {
        open_detail(item, sound_body(player, None), window, cx)
    })
    .unwrap();
    support::wait_real(cx, "the file row", |cx| {
        support::present(cx, w.win, ids::store_pack_choose(0))
    });
    assert_eq!(
        support::description_of(cx, w.win, ids::store_pack_choose(0)),
        None
    );
    let slow = sound_file(cx, 6);
    let d = cx.update(|cx| StoreDownloads::global(cx)).unwrap();
    let target = DownloadTarget {
        kind: StoreKind::Sounds,
        item: StoreItemId::GameBanana(GbId::new(6)),
        name: "Slow".into(),
    };
    let win = w.win;
    assert!(cx.update(|cx| d.update(cx, |d, cx| d.start(
        target,
        slow,
        DownloadJob::Whole,
        win,
        cx
    ))));
    assert_eq!(
        support::description_of(cx, w.win, ids::store_pack_choose(0)).as_deref(),
        Some("Another download is running. You can start this one when it finishes.")
    );
}

fn now_playing(
    cx: &mut TestAppContext,
    w: &support::SoundStoreWindow,
) -> Option<(String, String, String)> {
    cx.update(|cx| {
        w.page.read(cx).player().read(cx).now_playing().map(|n| {
            (
                n.key.to_string(),
                n.name.to_string(),
                n.subtitle.to_string(),
            )
        })
    })
}

#[gpui_kit::test]
fn each_member_plays_what_import_would_write(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (w, _dialog) = opened(cx, &env, &server, pack());
    wait_rows(cx, &w);
    support::click_id(cx, w.win, ids::store_pack_play(0));
    support::wait_real(cx, "the ready member", |_| w.audio.plays().len() == 1);
    assert_eq!(w.audio.plays()[0].0, support::wav_bytes());
    support::click_id(cx, w.win, ids::store_pack_play(1));
    support::wait_real(cx, "the converted member", |_| w.audio.plays().len() == 2);
    let converted = to_tf2_wav(&mono_wav()).unwrap().into_owned();
    assert_eq!(w.audio.plays()[1].0, converted);
    assert_ne!(w.audio.plays()[1].0, mono_wav());
    support::click_id(cx, w.win, ids::store_pack_play(2));
    support::wait_real(cx, "the refused member", |_| w.audio.plays().len() == 3);
    assert_eq!(w.audio.plays()[2].0, b"ID3".to_vec());
    assert_eq!(
        now_playing(cx, &w),
        Some(("store-pack:5:0:2".into(), "extra".into(), "Pack".into()))
    );
    support::click_id(cx, w.win, ids::store_pack_play(2));
    assert_eq!(now_playing(cx, &w), None, "a second click stops it");
}

#[gpui_kit::test]
fn a_vpk_member_has_no_play_button(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let wav = support::wav_bytes();
    let vpk = support::vpk_bytes(&[("sound/ui/hitsound.wav", wav.as_slice())]);
    let body = support::zip_of(&[("pack/hit.vpk", vpk.as_slice())]);
    let (w, _dialog) = opened(cx, &env, &server, body);
    wait_rows(cx, &w);
    assert!(!support::present(cx, w.win, ids::store_pack_play(0)));
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_PACK_DESCRIPTION).as_deref(),
        Some("Pick the sounds in pack.zip to add."),
        "no row plays, so the line must not offer to"
    );
}

#[gpui_kit::test]
fn a_pack_with_a_playable_member_offers_to_play_it(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (w, _dialog) = opened(cx, &env, &server, pack());
    wait_rows(cx, &w);
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_PACK_DESCRIPTION).as_deref(),
        Some("Play any sound in pack.zip, then pick the ones to add.")
    );
}

#[gpui_kit::test]
fn closing_the_dialog_stops_its_member(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (w, dialog) = opened(cx, &env, &server, pack());
    wait_rows(cx, &w);
    support::click_id(cx, w.win, ids::store_pack_play(0));
    support::wait_real(cx, "the member", |_| w.audio.plays().len() == 1);
    drop(dialog);
    cx.update_window(w.win, |_, window, cx| window.close_dialog(cx))
        .unwrap();
    support::wait_real(cx, "the player to stop", |cx| {
        support::settle(cx, w.win);
        now_playing(cx, &w).is_none()
    });
    assert_eq!(w.audio.calls().last(), Some(&AudioCall::Stop));
}
