use crate::support;

use std::time::Duration;

use gpui_kit::component::WindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext};
use tf2tools_app::ids;
use tf2tools_app::services::Services;
use tf2tools_app::store_pack::{PackDialog, PackState, PackTarget, open_pack_dialog, pack_key};
use tf2tools_app::tokio_bridge;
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
            open_pack_dialog(target, player, window, cx)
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
