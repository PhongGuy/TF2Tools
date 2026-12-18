use crate::crosshair_store_download::pack_zip;
use crate::support;

use std::time::Duration;

use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};
use tf2tools_app::ids;
use tf2tools_app::pages::crosshair_store::CrosshairStorePage;
use tf2tools_app::services::{Services, Tf2State};
use tf2tools_app::shell::route::Page;
use tf2tools_app::store_download::{DownloadJob, DownloadTarget, StoreDownloads};
use tf2tools_core::{GbId, StoreItemId, StoreKind, Tf2Install};

const C: StoreKind = StoreKind::Crosshairs;

/// How long the slow listing takes, and a wait that surely outlasts it.
const LISTING: Duration = Duration::from_millis(400);
const LANDED: Duration = Duration::from_millis(900);

type Store = (AnyWindowHandle, Entity<CrosshairStorePage>);

fn gb(id: u64) -> StoreItemId {
    StoreItemId::GameBanana(GbId::new(id))
}

fn listings(server: &support::StoreServer) -> usize {
    server.requests_where(|p| p == "/apiv11/Mod/7")
}

fn fetches(server: &support::StoreServer) -> usize {
    server.requests_where(|p| p.starts_with("/dl/7/"))
}

fn library_crosshairs(cx: &mut TestAppContext) -> usize {
    cx.update(|cx| cx.global::<Services>().library.list_crosshairs())
        .unwrap()
        .len()
}

/// A loaded Crosshair Store holding Cross 7, with the library already holding `members` of its
/// two-crosshair pack; the test mounts its files.
fn cross(
    cx: &mut TestAppContext,
    env: &support::Env,
    server: &support::StoreServer,
    members: &[&str],
) -> Store {
    let (win, page) = support::store_window(
        cx,
        env,
        server,
        |env| {
            support::seed_crosshairs(env, [7], 0, false);
            let conn = rusqlite::Connection::open(env.data.db_path()).unwrap();
            for member in members {
                conn.execute(
                    "INSERT INTO library_crosshairs (id, folder_name, name, source_type, created_at,
                         source, store_gb_id, store_member, store_pack_size)
                     VALUES (?1, ?1, 'Cross 7 - ' || ?1, 'vtf', 'x', 'store', 7, ?1, 2)",
                    [member],
                )
                .unwrap();
            }
        },
        CrosshairStorePage::new,
    );
    support::wait_real(cx, "the grid", |cx| {
        cx.update(|cx| page.read(cx).grid().read(cx).is_loaded())
    });
    (win, page)
}

/// Cross 7's listing of its one crosshair answers only after `LISTING`.
fn mount_slow_cross(server: &support::StoreServer) {
    server.mount_slow_listing(
        "Mod",
        7,
        "cross.zip",
        support::crosshair_zip_bytes(),
        LISTING,
    );
}

fn wait_in_library(cx: &mut TestAppContext, win: AnyWindowHandle) {
    support::wait_real(cx, "the card to read In Library", |cx| {
        support::label_of(cx, win, ids::store_download(C, &gb(7))).as_deref() == Some("In Library")
    });
}

fn listing(cx: &mut TestAppContext, page: &Entity<CrosshairStorePage>) -> Option<StoreItemId> {
    cx.update(|cx| page.read(cx).listing(cx))
}

#[gpui_kit::test]
fn a_one_file_crosshair_downloads_straight_from_its_card(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_gb_files(
        7,
        &[("cross.zip", support::crosshair_zip_bytes())],
        Duration::ZERO,
    );
    let (win, _page) = cross(cx, &env, &server, &[]);
    support::click_id(cx, win, ids::store_download(C, &gb(7)));
    wait_in_library(cx, win);
    assert!(
        !support::present(cx, win, ids::STORE_DETAIL),
        "no dialog in between"
    );
    support::wait_real(cx, "the toast", |cx| support::present(cx, win, ids::TOAST));
    assert_eq!(
        support::label_of(cx, win, ids::TOAST).as_deref(),
        Some("Crosshair downloaded. Cross 7 added to your library")
    );
    assert_eq!(listings(&server), 1);
    assert_eq!(library_crosshairs(cx), 1);
}

#[gpui_kit::test]
fn a_crosshair_with_several_files_opens_the_detail_from_its_button(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_gb_files(
        7,
        &[
            ("cross.zip", support::crosshair_zip_bytes()),
            ("cross-thin.zip", support::crosshair_zip_bytes()),
        ],
        Duration::ZERO,
    );
    let (win, _page) = cross(cx, &env, &server, &[]);
    support::click_id(cx, win, ids::store_download(C, &gb(7)));
    support::wait_real(cx, "both file rows", |cx| {
        support::present(cx, win, ids::store_file(1))
    });
    assert_eq!(fetches(&server), 0, "the player picks the file");
    assert_eq!(library_crosshairs(cx), 0);
}

#[gpui_kit::test]
fn a_crosshair_without_files_opens_the_detail_from_its_button(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_gb_files(7, &[], Duration::ZERO);
    let (win, _page) = cross(cx, &env, &server, &[]);
    support::click_id(cx, win, ids::store_download(C, &gb(7)));
    support::wait_real(cx, "the detail", |cx| {
        support::present(cx, win, ids::STORE_DETAIL)
    });
    assert_eq!(library_crosshairs(cx), 0);
}

// The listing is left unmounted, so the fake server answers it with a 404.
#[gpui_kit::test]
fn a_failed_listing_opens_the_detail_from_the_button(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, _page) = cross(cx, &env, &server, &[]);
    support::click_id(cx, win, ids::store_download(C, &gb(7)));
    support::wait_real(cx, "the detail's own failure", |cx| {
        support::present(cx, win, ids::STORE_FILES_ERROR)
    });
    assert_eq!(listings(&server), 2, "the card asked, then the detail");
    assert_eq!(library_crosshairs(cx), 0);
}

// The player chose part of this pack, so the rest is theirs to pick in the dialog: the card
// asks for no listing of its own.
#[gpui_kit::test]
fn a_partly_held_pack_opens_the_detail_without_a_card_listing(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_gb_files(7, &[("pack.zip", pack_zip())], Duration::ZERO);
    let (win, page) = cross(cx, &env, &server, &["x/a.vtf"]);
    assert_eq!(
        support::label_of(cx, win, ids::store_download(C, &gb(7))).as_deref(),
        Some("1 of 2 in library")
    );
    support::click_id(cx, win, ids::store_download(C, &gb(7)));
    assert_eq!(listing(cx, &page), None);
    support::wait_real(cx, "the share badge", |cx| {
        support::label_of(cx, win, ids::STORE_DETAIL_BADGE).as_deref() == Some("1 of 2 in library")
    });
    support::wait_real(cx, "the file row", |cx| {
        support::present(cx, win, ids::store_file(0))
    });
    assert_eq!(listings(&server), 1, "only the detail asked");
    assert_eq!(fetches(&server), 0);
    assert_eq!(library_crosshairs(cx), 1);
}

#[gpui_kit::test]
fn an_owned_crosshair_opens_the_detail_from_its_button(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_gb_files(7, &[("pack.zip", pack_zip())], Duration::ZERO);
    let (win, page) = cross(cx, &env, &server, &["x/a.vtf", "x/b.vtf"]);
    assert_eq!(
        support::label_of(cx, win, ids::store_download(C, &gb(7))).as_deref(),
        Some("In Library")
    );
    support::click_id(cx, win, ids::store_download(C, &gb(7)));
    assert_eq!(listing(cx, &page), None);
    support::wait_real(cx, "the file row", |cx| {
        support::present(cx, win, ids::store_file(0))
    });
    assert_eq!(listings(&server), 1, "only the detail asked");
    assert_eq!(fetches(&server), 0);
}

#[gpui_kit::test]
fn a_click_on_a_one_file_card_still_opens_the_detail(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_gb_files(
        7,
        &[("cross.zip", support::crosshair_zip_bytes())],
        Duration::ZERO,
    );
    let (win, page) = cross(cx, &env, &server, &[]);
    support::click_id(cx, win, ids::store_card(C, &gb(7)));
    support::wait_real(cx, "the file row", |cx| {
        support::present(cx, win, ids::store_file(0))
    });
    assert_eq!(listing(cx, &page), None);
    assert_eq!(fetches(&server), 0);
    assert_eq!(library_crosshairs(cx), 0);
}

#[gpui_kit::test]
fn a_listing_that_lands_after_the_page_is_left_does_nothing(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    mount_slow_cross(&server);
    let s = support::shell_window(
        cx,
        &env,
        Tf2State::Found(Tf2Install::from_path(&env.game).unwrap()),
    );
    support::store_ready(cx, &server);
    support::seed_crosshairs(&env, [7], 0, false);
    support::click_id(cx, s.win, ids::nav(Page::CrosshairStore));
    let page = cx
        .update(|cx| s.shell.read(cx).crosshair_store_page())
        .expect("the page");
    support::wait_real(cx, "the grid", |cx| {
        cx.update(|cx| page.read(cx).grid().read(cx).is_loaded())
    });
    support::click_id(cx, s.win, ids::store_download(C, &gb(7)));
    assert_eq!(listing(cx, &page), Some(gb(7)));
    support::click_id(cx, s.win, ids::nav(Page::Crosshairs));
    assert_eq!(listing(cx, &page), None);
    support::let_pass(cx, LANDED);
    assert_eq!(fetches(&server), 0, "nothing downloads behind the player");
    assert!(!support::present(cx, s.win, ids::STORE_DETAIL));
    assert_eq!(library_crosshairs(cx), 0);
}

#[gpui_kit::test]
fn a_listing_that_lands_behind_an_open_detail_starts_nothing(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    mount_slow_cross(&server);
    let (win, page) = cross(cx, &env, &server, &[]);
    support::click_id(cx, win, ids::store_download(C, &gb(7)));
    assert_eq!(listing(cx, &page), Some(gb(7)));
    support::click_id(cx, win, ids::store_card(C, &gb(7)));
    assert!(support::present(cx, win, ids::STORE_DETAIL));
    support::let_pass(cx, LANDED);
    assert_eq!(fetches(&server), 0, "the player picks in the dialog");
    // The detail's own listing is as slow as the card's, so its row is waited for.
    support::wait_real(cx, "the detail's file row", |cx| {
        support::present(cx, win, ids::store_file(0))
    });
    assert_eq!(library_crosshairs(cx), 0);
}

#[gpui_kit::test]
fn a_listing_card_shows_it_is_working_until_the_download_starts(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    mount_slow_cross(&server);
    let (win, page) = cross(cx, &env, &server, &[]);
    assert_eq!(listing(cx, &page), None);
    support::click_id(cx, win, ids::store_download(C, &gb(7)));
    assert_eq!(listing(cx, &page), Some(gb(7)));
    // The redrawn button is inert while it works, so a second click asks for nothing.
    support::click_id(cx, win, ids::store_download(C, &gb(7)));
    wait_in_library(cx, win);
    assert_eq!(listing(cx, &page), None);
    assert_eq!(listings(&server), 1);
    assert!(!support::present(cx, win, ids::STORE_DETAIL));
}

/// Starts the slow download of crosshair 9, which the test mounted, as another card's would run.
fn start_other_download(cx: &mut TestAppContext, win: AnyWindowHandle) {
    let slow = {
        let store = cx.update(|cx| cx.global::<Services>().store.clone());
        let rt = cx.update(|cx| tf2tools_app::tokio_bridge::handle(cx));
        rt.block_on(store.item_files(C, &gb(9))).unwrap().remove(0)
    };
    let dl = cx.update(|cx| StoreDownloads::global(cx)).unwrap();
    let target = DownloadTarget {
        kind: C,
        item: gb(9),
        name: "Slow".into(),
    };
    let started = cx.update(|cx| {
        dl.update(cx, |d, cx| {
            d.start(target, slow, DownloadJob::Whole, win, cx)
        })
    });
    assert!(started, "nothing else was downloading");
}

#[gpui_kit::test]
fn a_listing_that_lands_while_another_download_runs_leaves_the_card(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    mount_slow_cross(&server);
    server.mount_gb_files(
        9,
        &[("slow.zip", support::crosshair_zip_bytes())],
        Duration::from_secs(2),
    );
    let (win, _page) = cross(cx, &env, &server, &[]);
    support::click_id(cx, win, ids::store_download(C, &gb(7)));
    start_other_download(cx, win);
    support::let_pass(cx, LANDED);
    assert!(
        !support::present(cx, win, ids::STORE_DETAIL),
        "no dialog out of nowhere"
    );
    assert_eq!(fetches(&server), 0);
    assert_eq!(
        support::description_of(cx, win, ids::store_download(C, &gb(7))).as_deref(),
        Some("Another download is running. You can start this one when it finishes.")
    );
}
