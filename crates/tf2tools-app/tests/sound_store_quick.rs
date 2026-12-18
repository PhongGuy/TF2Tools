use crate::sound_store_download::{partly_held_store, wav};
use crate::support;

use std::time::Duration;

use gpui_kit::TestAppContext;
use tf2tools_app::ids;
use tf2tools_app::services::{Services, Tf2State};
use tf2tools_app::shell::route::Page;
use tf2tools_app::store_download::{DownloadJob, DownloadTarget, StoreDownloads};
use tf2tools_core::{GbId, StoreItemId, StoreKind, Tf2Install};

const S: StoreKind = StoreKind::Sounds;

/// How long the slow listing takes, and a wait that surely outlasts it.
const LISTING: Duration = Duration::from_millis(400);
const LANDED: Duration = Duration::from_millis(900);

fn gb(id: u64) -> StoreItemId {
    StoreItemId::GameBanana(GbId::new(id))
}

fn listings(server: &support::StoreServer) -> usize {
    server.requests_where(|p| p == "/apiv11/Sound/5")
}

fn fetches(server: &support::StoreServer) -> usize {
    server.requests_where(|p| p.starts_with("/dl/5/"))
}

fn library_sounds(cx: &mut TestAppContext) -> usize {
    cx.update(|cx| cx.global::<Services>().library.list_sounds())
        .unwrap()
        .len()
}

/// A Sound Store holding Boop (5), which the library has none of; the test mounts its files.
fn boop(
    cx: &mut TestAppContext,
    env: &support::Env,
    server: &support::StoreServer,
) -> support::SoundStoreWindow {
    support::sound_store_window(cx, env, server, |env| {
        support::seed_sounds(env, &[(5, "Boop", "hitsound", None)]);
    })
}

/// Boop's listing of its one sound answers only after `LISTING`.
fn mount_slow_boop(server: &support::StoreServer) {
    server.mount_slow_listing("Sound", 5, "boop.wav", wav(4_410), LISTING);
}

fn wait_in_library(cx: &mut TestAppContext, w: &support::SoundStoreWindow) {
    support::wait_real(cx, "the card to read In Library", |cx| {
        support::label_of(cx, w.win, ids::store_download(S, &gb(5))).as_deref()
            == Some("In Library")
    });
}

#[gpui_kit::test]
fn a_one_file_sound_downloads_straight_from_its_card(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_sound_files(5, &[("boop.wav", wav(4_410))], Duration::ZERO);
    let w = boop(cx, &env, &server);
    support::click_id(cx, w.win, ids::store_download(S, &gb(5)));
    wait_in_library(cx, &w);
    assert!(
        !support::present(cx, w.win, ids::STORE_DETAIL),
        "no dialog in between"
    );
    support::wait_real(cx, "the toast", |cx| {
        support::present(cx, w.win, ids::TOAST)
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::TOAST).as_deref(),
        Some("Sound downloaded. Boop added to your library")
    );
    assert_eq!(listings(&server), 1);
    assert_eq!(library_sounds(cx), 1);
}

#[gpui_kit::test]
fn a_sound_with_several_files_opens_the_detail_from_its_button(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_sound_files(
        5,
        &[("boop.wav", wav(4_410)), ("boop-loud.wav", wav(4_410))],
        Duration::ZERO,
    );
    let w = boop(cx, &env, &server);
    support::click_id(cx, w.win, ids::store_download(S, &gb(5)));
    support::wait_real(cx, "both file rows", |cx| {
        support::present(cx, w.win, ids::store_file(1))
    });
    assert_eq!(fetches(&server), 0, "the player picks the file");
    assert_eq!(library_sounds(cx), 0);
}

#[gpui_kit::test]
fn a_sound_without_files_opens_the_detail_from_its_button(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_sound_files(5, &[], Duration::ZERO);
    let w = boop(cx, &env, &server);
    support::click_id(cx, w.win, ids::store_download(S, &gb(5)));
    support::wait_real(cx, "the detail", |cx| {
        support::present(cx, w.win, ids::STORE_DETAIL)
    });
    assert_eq!(library_sounds(cx), 0);
}

// The listing is left unmounted, so the fake server answers it with a 404.
#[gpui_kit::test]
fn a_failed_listing_opens_the_detail_from_the_button(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = boop(cx, &env, &server);
    support::click_id(cx, w.win, ids::store_download(S, &gb(5)));
    support::wait_real(cx, "the detail's own failure", |cx| {
        support::present(cx, w.win, ids::STORE_FILES_ERROR)
    });
    assert_eq!(listings(&server), 2, "the card asked, then the detail");
    assert_eq!(library_sounds(cx), 0);
}

// The player chose part of this pack, so the rest is theirs to pick in the dialog: the card
// asks for no listing of its own.
#[gpui_kit::test]
fn a_partly_held_pack_opens_the_detail_without_a_card_listing(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = partly_held_store(cx, &env, &server, &["a.zip/hitsound.wav"]);
    support::click_id(cx, w.win, ids::store_download(S, &gb(5)));
    assert_eq!(cx.update(|cx| w.page.read(cx).listing(cx)), None);
    support::wait_real(cx, "the share badge", |cx| {
        support::label_of(cx, w.win, ids::STORE_DETAIL_BADGE).as_deref()
            == Some("1 of 2 in library")
    });
    support::wait_real(cx, "the file row", |cx| {
        support::present(cx, w.win, ids::store_file(0))
    });
    assert_eq!(listings(&server), 1, "only the detail asked");
    assert_eq!(fetches(&server), 0);
    assert_eq!(library_sounds(cx), 1);
}

#[gpui_kit::test]
fn an_owned_sound_opens_the_detail_from_its_button(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = partly_held_store(
        cx,
        &env,
        &server,
        &["a.zip/hitsound.wav", "b.zip/hitsound.wav"],
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::store_download(S, &gb(5))).as_deref(),
        Some("In Library")
    );
    support::click_id(cx, w.win, ids::store_download(S, &gb(5)));
    assert_eq!(cx.update(|cx| w.page.read(cx).listing(cx)), None);
    support::wait_real(cx, "the file row", |cx| {
        support::present(cx, w.win, ids::store_file(0))
    });
    assert_eq!(listings(&server), 1, "only the detail asked");
    assert_eq!(fetches(&server), 0);
}

// The header is the card's own surface: it has no handler, so the click is the card's.
#[gpui_kit::test]
fn a_click_on_a_one_file_card_still_opens_the_detail(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_sound_files(5, &[("boop.wav", wav(4_410))], Duration::ZERO);
    let w = boop(cx, &env, &server);
    support::click_id(cx, w.win, ids::store_card_image(S, &gb(5)));
    support::wait_real(cx, "the file row", |cx| {
        support::present(cx, w.win, ids::store_file(0))
    });
    assert_eq!(cx.update(|cx| w.page.read(cx).listing(cx)), None);
    assert_eq!(fetches(&server), 0);
    assert_eq!(library_sounds(cx), 0);
}

#[gpui_kit::test]
fn a_listing_that_lands_after_the_page_is_left_does_nothing(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    mount_slow_boop(&server);
    let s = support::shell_window(
        cx,
        &env,
        Tf2State::Found(Tf2Install::from_path(&env.game).unwrap()),
    );
    support::store_ready(cx, &server);
    support::seed_sounds(&env, &[(5, "Boop", "hitsound", None)]);
    support::click_id(cx, s.win, ids::nav(Page::SoundStore));
    let page = cx
        .update(|cx| s.shell.read(cx).sound_store_page())
        .expect("the page");
    support::wait_real(cx, "the grid", |cx| {
        cx.update(|cx| page.read(cx).grid().read(cx).is_loaded())
    });
    support::click_id(cx, s.win, ids::store_download(S, &gb(5)));
    assert_eq!(cx.update(|cx| page.read(cx).listing(cx)), Some(gb(5)));
    support::click_id(cx, s.win, ids::nav(Page::Sounds));
    assert_eq!(cx.update(|cx| page.read(cx).listing(cx)), None);
    support::let_pass(cx, LANDED);
    assert_eq!(fetches(&server), 0, "nothing downloads behind the player");
    assert!(!support::present(cx, s.win, ids::STORE_DETAIL));
    assert_eq!(library_sounds(cx), 0);
}

#[gpui_kit::test]
fn a_listing_that_lands_behind_an_open_detail_starts_nothing(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    mount_slow_boop(&server);
    let w = boop(cx, &env, &server);
    support::click_id(cx, w.win, ids::store_download(S, &gb(5)));
    assert_eq!(cx.update(|cx| w.page.read(cx).listing(cx)), Some(gb(5)));
    support::click_id(cx, w.win, ids::store_card_image(S, &gb(5)));
    assert!(support::present(cx, w.win, ids::STORE_DETAIL));
    support::let_pass(cx, LANDED);
    assert_eq!(fetches(&server), 0, "the player picks in the dialog");
    // The detail's own listing is as slow as the card's, so its row is waited for.
    support::wait_real(cx, "the detail's file row", |cx| {
        support::present(cx, w.win, ids::store_file(0))
    });
    assert_eq!(library_sounds(cx), 0);
}

#[gpui_kit::test]
fn a_listing_card_shows_it_is_working_until_the_download_starts(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    mount_slow_boop(&server);
    let w = boop(cx, &env, &server);
    let listing = |cx: &mut TestAppContext| cx.update(|cx| w.page.read(cx).listing(cx));
    assert_eq!(listing(cx), None);
    support::click_id(cx, w.win, ids::store_download(S, &gb(5)));
    assert_eq!(listing(cx), Some(gb(5)));
    // The redrawn button is inert while it works, so a second click asks for nothing.
    support::click_id(cx, w.win, ids::store_download(S, &gb(5)));
    wait_in_library(cx, &w);
    assert_eq!(listing(cx), None);
    assert_eq!(listings(&server), 1);
    assert!(!support::present(cx, w.win, ids::STORE_DETAIL));
}

/// Starts the slow download of sound 9, which the test mounted, as another card's would run.
fn start_other_download(cx: &mut TestAppContext, w: &support::SoundStoreWindow) {
    let slow = {
        let store = cx.update(|cx| cx.global::<Services>().store.clone());
        let rt = cx.update(|cx| tf2tools_app::tokio_bridge::handle(cx));
        rt.block_on(store.item_files(S, &gb(9))).unwrap().remove(0)
    };
    let dl = cx.update(|cx| StoreDownloads::global(cx)).unwrap();
    let target = DownloadTarget {
        kind: S,
        item: gb(9),
        name: "Slow".into(),
    };
    let started = cx.update(|cx| {
        dl.update(cx, |d, cx| {
            d.start(target, slow, DownloadJob::Whole, w.win, cx)
        })
    });
    assert!(started, "nothing else was downloading");
}

#[gpui_kit::test]
fn a_listing_that_lands_while_another_download_runs_leaves_the_card(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    mount_slow_boop(&server);
    server.mount_sound_files(9, &[("slow.wav", wav(4_410))], Duration::from_secs(2));
    let w = boop(cx, &env, &server);
    support::click_id(cx, w.win, ids::store_download(S, &gb(5)));
    start_other_download(cx, &w);
    support::let_pass(cx, LANDED);
    assert!(
        !support::present(cx, w.win, ids::STORE_DETAIL),
        "no dialog out of nowhere"
    );
    assert_eq!(fetches(&server), 0);
    assert_eq!(
        support::description_of(cx, w.win, ids::store_download(S, &gb(5))).as_deref(),
        Some("Another download is running. You can start this one when it finishes.")
    );
}

#[gpui_kit::test]
fn an_owned_sound_has_no_busy_tip_while_another_download_runs(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_sound_files(9, &[("slow.wav", wav(4_410))], Duration::from_secs(1));
    let w = partly_held_store(
        cx,
        &env,
        &server,
        &["a.zip/hitsound.wav", "b.zip/hitsound.wav"],
    );
    start_other_download(cx, &w);
    cx.update(|cx| {
        let grid = w.page.read(cx).grid().clone();
        grid.update(cx, |_, cx| cx.notify());
    });
    assert_eq!(
        support::description_of(cx, w.win, ids::store_download(S, &gb(5))),
        None,
        "In Library starts nothing"
    );
}
