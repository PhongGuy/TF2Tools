use crate::support;

use std::time::Duration;

use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext};
use tf2tools_app::ids;
use tf2tools_app::pages::sound_store::body::sound_body;
use tf2tools_app::services::Services;
use tf2tools_app::store_detail::{DetailItem, has_screenshots, open_detail};
use tf2tools_app::store_download::StoreDownloads;
use tf2tools_core::{GbId, Provenance, StoreItemId, StoreKind};

const S: StoreKind = StoreKind::Sounds;

fn gb(id: u64) -> StoreItemId {
    StoreItemId::GameBanana(GbId::new(id))
}

/// A 16-bit stereo 44.1 kHz WAV of `frames` silent frames.
pub(crate) fn wav(frames: u32) -> Vec<u8> {
    let data_len = frames * 4;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&44_100u32.to_le_bytes());
    out.extend_from_slice(&(44_100u32 * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.resize(out.len() + data_len as usize, 0);
    out
}

fn store(
    cx: &mut TestAppContext,
    env: &support::Env,
    server: &support::StoreServer,
) -> support::SoundStoreWindow {
    let url = server.mount_preview(5, vec![9, 9]);
    server.mount_sound_files(5, &[("boop.wav", wav(4_410))], Duration::from_millis(300));
    support::sound_store_window(cx, env, server, |env| {
        support::seed_sounds(env, &[(5, "Boop", "hitsound", Some(url.as_str()))]);
    })
}

#[test]
fn only_huds_and_crosshairs_have_screenshots() {
    assert!(has_screenshots(StoreKind::CuratedHuds));
    assert!(has_screenshots(StoreKind::GameBananaHuds));
    assert!(has_screenshots(StoreKind::Crosshairs));
    assert!(!has_screenshots(StoreKind::Sounds));
    assert!(!has_screenshots(StoreKind::Addons));
}

#[gpui_kit::test]
fn the_detail_lists_files_plays_the_preview_and_has_no_carousel(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = store(cx, &env, &server);
    assert_eq!(
        support::label_of(cx, w.win, ids::store_download(S, &gb(5))).as_deref(),
        Some("Download")
    );
    support::click_id(cx, w.win, ids::store_card_image(S, &gb(5)));
    support::wait_real(cx, "the file row", |cx| {
        support::present(cx, w.win, ids::store_file(0))
    });
    assert!(support::present(cx, w.win, ids::STORE_DETAIL));
    assert!(
        !support::present(cx, w.win, ids::CAROUSEL_EMPTY),
        "sounds have no carousel"
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_PREVIEW).as_deref(),
        Some("Play Preview")
    );
    support::click_id(cx, w.win, ids::STORE_PREVIEW);
    support::wait_real(cx, "the preview", |_| w.audio.plays().len() == 1);
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_PREVIEW).as_deref(),
        Some("Stop Preview")
    );
    assert_eq!(
        cx.update(|cx| w.page.read(cx).playing(cx)),
        Some(GbId::new(5))
    );
}

#[gpui_kit::test]
fn a_downloaded_sound_lands_in_the_library_and_the_card_flips(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = store(cx, &env, &server);
    support::click_id(cx, w.win, ids::store_card_image(S, &gb(5)));
    support::wait_real(cx, "the file row", |cx| {
        support::present(cx, w.win, ids::store_file(0))
    });
    // The fake server's delay is real time and a settle can outlast it, so click without
    // settling past the click and check the download is running straight away.
    support::settle(cx, w.win);
    cx.update_window(w.win, |_, win, cx| win.click(ids::store_file(0), cx))
        .unwrap();
    let dl = cx.update(|cx| StoreDownloads::global(cx)).unwrap();
    assert!(
        cx.update(|cx| dl.read(cx).is_busy()),
        "the click starts the download"
    );
    support::wait_real(cx, "the download", |cx| {
        cx.update(|cx| !dl.read(cx).is_busy())
    });
    support::wait_real(cx, "the toast", |cx| {
        support::present(cx, w.win, ids::TOAST)
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::TOAST).as_deref(),
        Some("Sound downloaded. Boop added to your library")
    );
    cx.update_window(w.win, |_, window, cx| window.close_dialog(cx))
        .unwrap();
    let card = cx.update(|cx| w.page.read(cx).grid().read(cx).cards()[0].clone());
    assert!(cx.update(|cx| w.page.read(cx).is_in_library(&card)));
    assert_eq!(
        support::label_of(cx, w.win, ids::store_download(S, &gb(5))).as_deref(),
        Some("In Library")
    );
    let sounds = cx
        .update(|cx| cx.global::<Services>().library.list_sounds())
        .unwrap();
    assert_eq!(sounds.len(), 1);
    assert!(
        matches!(sounds[0].provenance(), Provenance::GameBanana { gb_id, .. } if gb_id.get() == 5)
    );
}

#[gpui_kit::test]
fn a_play_click_on_the_card_opens_no_detail(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = store(cx, &env, &server);
    support::click_id(cx, w.win, ids::store_play(S, &gb(5)));
    support::wait_real(cx, "the preview", |_| w.audio.plays().len() == 1);
    support::settle(cx, w.win);
    assert!(!support::present(cx, w.win, ids::STORE_DETAIL));
}

// v5's sound detail draws its category and tags as the cards' 21 px badges, which never dim.
#[gpui_kit::test]
fn the_sound_detail_badges_are_the_cards_21_px_badges(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = store(cx, &env, &server);
    support::click_id(cx, w.win, ids::store_card_image(S, &gb(5)));
    support::wait_real(cx, "the detail tags", |cx| {
        support::present(cx, w.win, ids::store_detail_tag("tags", 0))
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_DETAIL_CATEGORY).as_deref(),
        Some("Hitsound")
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::store_detail_tag("tags", 0)).as_deref(),
        Some("Mood: Fun")
    );
    for id in [
        gpui_kit::ElementId::from(ids::STORE_DETAIL_CATEGORY),
        ids::store_detail_tag("tags", 0),
    ] {
        let badge = support::bounds_of(cx, w.win, id.clone()).expect("a badge");
        assert_eq!(badge.size.height, gpui_kit::px(21.), "{id:?}");
    }
}

/// a.zip/hitsound.wav and b.zip/hitsound.wav, both ready.
fn nested_pack() -> Vec<u8> {
    let wav = wav(4_410);
    let a = support::zip_of(&[("hitsound.wav", wav.as_slice())]);
    let b = support::zip_of(&[("hitsound.wav", wav.as_slice())]);
    support::zip_of(&[("a.zip", a.as_slice()), ("b.zip", b.as_slice())])
}

fn pack_store(
    cx: &mut TestAppContext,
    env: &support::Env,
    server: &support::StoreServer,
    delay: Duration,
) -> support::SoundStoreWindow {
    server.mount_sound_files(5, &[("pack.zip", nested_pack())], delay);
    support::sound_store_window(cx, env, server, |env| {
        support::seed_sounds(env, &[(5, "Pack", "hitsound", None)]);
    })
}

#[gpui_kit::test]
fn choose_sounds_opens_the_pack_over_the_detail(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = pack_store(cx, &env, &server, Duration::ZERO);
    support::click_id(cx, w.win, ids::store_card_image(S, &gb(5)));
    support::wait_real(cx, "the file row", |cx| {
        support::present(cx, w.win, ids::store_pack_choose(0))
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::store_pack_choose(0)).as_deref(),
        Some("Choose sounds")
    );
    support::click_id(cx, w.win, ids::store_pack_choose(0));
    support::wait_real(cx, "the members", |cx| {
        support::present(cx, w.win, ids::store_pack_check(1))
    });
    assert!(
        support::present(cx, w.win, ids::STORE_DETAIL),
        "the detail stays under it"
    );
    cx.update_window(w.win, |_, window, cx| window.close_dialog(cx))
        .unwrap();
    support::wait_real(cx, "the pack dialog to close", |cx| {
        !support::present(cx, w.win, ids::STORE_PACK)
    });
    assert!(
        support::present(cx, w.win, ids::STORE_DETAIL),
        "only the top dialog closes"
    );
}

#[gpui_kit::test]
fn choose_sounds_stays_open_for_an_item_in_the_library(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = pack_store(cx, &env, &server, Duration::ZERO);
    let player = cx.update(|cx| w.page.read(cx).player().downgrade());
    let item = DetailItem {
        kind: S,
        id: gb(5),
        name: "Pack".into(),
        in_library: true,
    };
    cx.update_window(w.win, |_, window, cx| {
        open_detail(item, sound_body(player, None), window, cx)
    })
    .unwrap();
    support::wait_real(cx, "the file row", |cx| {
        support::present(cx, w.win, ids::store_pack_choose(0))
    });
    assert!(support::disabled_of(cx, w.win, ids::store_file(0)));
    assert!(!support::disabled_of(cx, w.win, ids::store_pack_choose(0)));
}

#[gpui_kit::test]
fn choose_sounds_waits_while_a_download_runs(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = pack_store(cx, &env, &server, Duration::from_secs(2));
    support::click_id(cx, w.win, ids::store_card_image(S, &gb(5)));
    support::wait_real(cx, "the file row", |cx| {
        support::present(cx, w.win, ids::store_pack_choose(0))
    });
    assert!(!support::disabled_of(cx, w.win, ids::store_pack_choose(0)));
    support::settle(cx, w.win);
    cx.update_window(w.win, |_, win, cx| win.click(ids::store_file(0), cx))
        .unwrap();
    let dl = cx.update(|cx| StoreDownloads::global(cx)).unwrap();
    assert!(cx.update(|cx| dl.read(cx).is_busy()));
    assert!(support::disabled_of(cx, w.win, ids::store_pack_choose(0)));
    support::wait_real(cx, "the download", |cx| {
        cx.update(|cx| !dl.read(cx).is_busy())
    });
}

/// A Sound Store over `pack_store`'s two-sound pack whose library already holds `held` of it.
pub(crate) fn partly_held_store(
    cx: &mut TestAppContext,
    env: &support::Env,
    server: &support::StoreServer,
    held: &[&str],
) -> support::SoundStoreWindow {
    server.mount_sound_files(5, &[("pack.zip", nested_pack())], Duration::ZERO);
    let held: Vec<String> = held.iter().map(|k| (*k).to_owned()).collect();
    support::sound_store_window(cx, env, server, move |env| {
        support::seed_sounds(env, &[(5, "Pack", "hitsound", None)]);
        let conn = rusqlite::Connection::open(env.data.db_path()).unwrap();
        for (i, key) in held.iter().enumerate() {
            conn.execute(
                "INSERT INTO library_sounds (id, folder_name, name, original_filename, created_at,
                     source, store_gb_id, sound_type, store_member, store_pack_size)
                 VALUES (?1, ?1, 'Pack', 'hitsound.wav', 'x', 'store', 5, 'wav', ?2, 2)",
                (format!("held-{i}"), key),
            )
            .unwrap();
        }
    })
}

#[gpui_kit::test]
fn a_partly_held_pack_says_how_much_is_in_and_stays_downloadable(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = partly_held_store(cx, &env, &server, &["a.zip/hitsound.wav"]);
    assert_eq!(
        support::label_of(cx, w.win, ids::store_download(S, &gb(5))).as_deref(),
        Some("1 of 2 in library")
    );
    support::click_id(cx, w.win, ids::store_download(S, &gb(5)));
    support::wait_real(cx, "the share badge", |cx| {
        support::label_of(cx, w.win, ids::STORE_DETAIL_BADGE).as_deref()
            == Some("1 of 2 in library")
    });
    support::wait_real(cx, "the file row", |cx| {
        support::present(cx, w.win, ids::store_file(0))
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::store_file(0)).as_deref(),
        Some("Download")
    );
    assert!(!support::disabled_of(cx, w.win, ids::store_file(0)));
    // The picker marks the sound already in and offers only the other one.
    support::click_id(cx, w.win, ids::store_pack_choose(0));
    support::wait_real(cx, "the members", |cx| {
        support::present(cx, w.win, ids::store_pack_check(1))
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::store_pack_status(0)).as_deref(),
        Some("In Library")
    );
    assert!(support::disabled_of(cx, w.win, ids::store_pack_check(0)));
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_PACK_DOWNLOAD).as_deref(),
        Some("Download selected (1)")
    );
    support::click_id(cx, w.win, ids::STORE_PACK_DOWNLOAD);
    let dl = cx.update(|cx| StoreDownloads::global(cx)).unwrap();
    support::wait_real(cx, "the import", |cx| {
        cx.update(|cx| !dl.read(cx).is_busy())
    });
    let sounds = cx
        .update(|cx| cx.global::<Services>().library.list_sounds())
        .unwrap();
    assert_eq!(sounds.len(), 2, "only the new pick was imported");
    // The whole pack is in now, so the detail and card read In Library.
    cx.update_window(w.win, |_, window, cx| window.close_dialog(cx))
        .unwrap();
    support::wait_real(cx, "the detail In Library", |cx| {
        support::label_of(cx, w.win, ids::STORE_DETAIL_BADGE).as_deref() == Some("In Library")
    });
    assert!(support::disabled_of(cx, w.win, ids::store_file(0)));
    cx.update_window(w.win, |_, window, cx| window.close_dialog(cx))
        .unwrap();
    support::wait_real(cx, "the card In Library", |cx| {
        support::label_of(cx, w.win, ids::store_download(S, &gb(5))).as_deref()
            == Some("In Library")
    });
}

// The reported case: picking some of a pack's sounds leaves the rest downloadable.
#[gpui_kit::test]
fn picking_part_of_a_pack_leaves_the_rest_downloadable(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = partly_held_store(cx, &env, &server, &[]);
    support::click_id(cx, w.win, ids::store_card_image(S, &gb(5)));
    support::wait_real(cx, "the file row", |cx| {
        support::present(cx, w.win, ids::store_pack_choose(0))
    });
    support::click_id(cx, w.win, ids::store_pack_choose(0));
    support::wait_real(cx, "the members", |cx| {
        support::present(cx, w.win, ids::store_pack_check(1))
    });
    support::click_id(cx, w.win, ids::store_pack_check(1));
    support::click_id(cx, w.win, ids::STORE_PACK_DOWNLOAD);
    let dl = cx.update(|cx| StoreDownloads::global(cx)).unwrap();
    support::wait_real(cx, "the import", |cx| {
        cx.update(|cx| !dl.read(cx).is_busy())
    });
    cx.update_window(w.win, |_, window, cx| window.close_dialog(cx))
        .unwrap();
    support::wait_real(cx, "the detail share", |cx| {
        support::label_of(cx, w.win, ids::STORE_DETAIL_BADGE).as_deref()
            == Some("1 of 2 in library")
    });
    assert!(!support::disabled_of(cx, w.win, ids::store_file(0)));
    cx.update_window(w.win, |_, window, cx| window.close_dialog(cx))
        .unwrap();
    support::wait_real(cx, "the card share", |cx| {
        support::label_of(cx, w.win, ids::store_download(S, &gb(5))).as_deref()
            == Some("1 of 2 in library")
    });
}

// The player's own download re-reads the cards even with the pointer still over them, as it
// is after clicking a card's Download; only a sync's re-reads wait for the pointer to leave.
#[gpui_kit::test]
fn a_download_with_the_pointer_over_the_cards_updates_the_card_at_once(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = partly_held_store(cx, &env, &server, &[]);
    support::click_id(cx, w.win, ids::store_card_image(S, &gb(5)));
    support::wait_real(cx, "the file row", |cx| {
        support::present(cx, w.win, ids::store_pack_choose(0))
    });
    support::click_id(cx, w.win, ids::store_pack_choose(0));
    support::wait_real(cx, "the members", |cx| {
        support::present(cx, w.win, ids::store_pack_check(1))
    });
    support::click_id(cx, w.win, ids::store_pack_check(1));
    let grid = cx.update(|cx| w.page.read(cx).grid().clone());
    cx.update(|cx| grid.update(cx, |g, cx| g.set_pointer_over(true, cx)));
    support::click_id(cx, w.win, ids::STORE_PACK_DOWNLOAD);
    let dl = cx.update(|cx| StoreDownloads::global(cx)).unwrap();
    support::wait_real(cx, "the import", |cx| {
        cx.update(|cx| !dl.read(cx).is_busy())
    });
    support::wait_real(cx, "the card share", |cx| {
        cx.update(|cx| {
            grid.read(cx)
                .cards()
                .first()
                .and_then(|card| card.partly_in_library)
                .is_some_and(|share| (share.held, share.total) == (1, 2))
        })
    });
}

// A sound that is neither a hitsound nor a killsound has no category badge, on its card or in
// its detail.
#[gpui_kit::test]
fn a_plain_sound_has_no_category_badge(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, |env| {
        support::seed_sounds(env, &[(5, "Ding", "sound", None)]);
    });
    assert!(support::present(cx, w.win, ids::store_card(S, &gb(5))));
    assert!(!support::present(
        cx,
        w.win,
        ids::store_card_category(S, &gb(5))
    ));
    support::click_id(cx, w.win, ids::store_card_image(S, &gb(5)));
    support::wait_real(cx, "the detail tags", |cx| {
        support::present(cx, w.win, ids::store_detail_tag("tags", 0))
    });
    assert!(!support::present(cx, w.win, ids::STORE_DETAIL_CATEGORY));
}
