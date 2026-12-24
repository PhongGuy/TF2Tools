use crate::support;

use std::time::Duration;

use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};
use tf2tools_app::ids;
use tf2tools_app::pages::hud_store::gamebanana_tab::GameBananaTab;
use tf2tools_app::pages::hud_store::{HudStorePage, HudStoreSource};
use tf2tools_app::services::{Services, Tf2State};
use tf2tools_app::shell::route::Page;
use tf2tools_app::store_download::{DownloadJob, DownloadTarget, StoreDownloads};
use tf2tools_app::store_grid::SEARCH_DEBOUNCE;
use tf2tools_app::sync::SyncSummary;
use tf2tools_core::{GbId, Provenance, StoreItemId, StoreKind, Tf2Install};

const GB: StoreKind = StoreKind::GameBananaHuds;

fn gb(id: u64) -> StoreItemId {
    StoreItemId::GameBanana(GbId::new(id))
}

fn gamebanana(cx: &mut TestAppContext, page: &Entity<HudStorePage>) -> Entity<GameBananaTab> {
    let tab = cx
        .update(|cx| page.read(cx).gamebanana())
        .expect("the GameBanana tab");
    support::wait_real(cx, "the grid", |cx| {
        cx.update(|cx| tab.read(cx).grid().read(cx).is_loaded())
    });
    tab
}

/// FlawHUD (7) and ToonHUD (8) in the store, ToonHUD imported from GameBanana; on the GameBanana tab.
fn open(
    cx: &mut TestAppContext,
    env: &support::Env,
    server: &support::StoreServer,
) -> (AnyWindowHandle, Entity<HudStorePage>) {
    let (win, page) = support::store_window(
        cx,
        env,
        server,
        |env| {
            support::seed_gb_huds(env, &[(7, "FlawHUD"), (8, "ToonHUD")]);
            let archive = env.tmp.path().join("toonhud.zip");
            std::fs::write(&archive, support::hud_zip_bytes("toonhud")).unwrap();
        },
        HudStorePage::new,
    );
    cx.update(|cx| {
        let s = cx.global::<Services>().clone();
        let gb8 = Provenance::GameBanana {
            gb_id: GbId::new(8),
            author: "vex".into(),
        };
        s.library
            .import_hud(&env.tmp.path().join("toonhud.zip"), gb8)
            .unwrap();
    });
    support::click_id(
        cx,
        win,
        ids::store_source_chip(Page::HudStore, "gamebanana"),
    );
    (win, page)
}

const OVERLONG: &str = "Casual Compatibility: Casual Compatible in every gamemode, for every class and every weapon slot";

/// Three tags that each fit a card's row, no two of them together, and none a resolution.
const LONG_HUD_TAGS: [&str; 3] = [
    "Classic main menu style",
    "Casual compatible mode",
    "Widescreen 16:9 layout",
];

/// FlawHUD (7) with one overlong tag, ToonHUD (8) with `LONG_HUD_TAGS`, NoTags (9) with
/// none; on the GameBanana tab.
fn open_tagged(
    cx: &mut TestAppContext,
    env: &support::Env,
    server: &support::StoreServer,
) -> (AnyWindowHandle, Entity<HudStorePage>) {
    let (win, page) = support::store_window(
        cx,
        env,
        server,
        |env| {
            support::seed_gb_huds(env, &[(7, "FlawHUD"), (8, "ToonHUD"), (9, "NoTags")]);
            support::set_gb_tags(env, "store_huds_gb", 7, &[OVERLONG, "Minimal"]);
            support::set_gb_tags(env, "store_huds_gb", 8, &LONG_HUD_TAGS);
            support::set_gb_tags(env, "store_huds_gb", 9, &[]);
        },
        HudStorePage::new,
    );
    support::click_id(
        cx,
        win,
        ids::store_source_chip(Page::HudStore, "gamebanana"),
    );
    (win, page)
}

#[gpui_kit::test]
fn the_tab_lists_the_store_with_library_state(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = open(cx, &env, &server);
    assert_eq!(
        cx.update(|cx| page.read(cx).source()),
        HudStoreSource::GameBanana
    );
    let _tab = gamebanana(cx, &page);
    assert!(support::present(cx, win, ids::store_card(GB, &gb(7))));
    assert_eq!(
        support::label_of(cx, win, ids::STORE_COUNT).as_deref(),
        Some("2 HUDs")
    );
    assert_eq!(
        support::label_of(cx, win, ids::store_download(GB, &gb(7))).as_deref(),
        Some("Download")
    );
    assert_eq!(
        support::label_of(cx, win, ids::store_download(GB, &gb(8))).as_deref(),
        Some("In Library")
    );
}

#[gpui_kit::test]
fn the_in_library_button_opens_the_detail_with_its_badge(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = open(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    support::click_id(cx, win, ids::store_download(GB, &gb(8)));
    assert!(support::present(cx, win, ids::STORE_DETAIL));
    assert!(support::present(cx, win, ids::STORE_DETAIL_BADGE));
}

#[gpui_kit::test]
fn a_click_on_the_card_opens_the_detail(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = open(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    support::click_id(cx, win, ids::store_card(GB, &gb(7)));
    assert!(support::present(cx, win, ids::STORE_DETAIL));
    assert!(!support::present(cx, win, ids::STORE_DETAIL_BADGE));
}

#[gpui_kit::test]
fn a_download_from_the_store_lands_on_the_huds_page(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_gb_files(
        7,
        &[("flawhud.zip", support::hud_zip_bytes("flawhud"))],
        Duration::from_millis(800),
    );
    let s = support::shell_window(
        cx,
        &env,
        Tf2State::Found(Tf2Install::from_path(&env.game).unwrap()),
    );
    support::store_ready(cx, &server);
    support::seed_gb_huds(&env, &[(7, "FlawHUD")]);
    support::click_id(cx, s.win, ids::nav(Page::HudStore));
    let page = cx
        .update(|cx| s.shell.read(cx).hud_store_page())
        .expect("the page");
    support::click_id(
        cx,
        s.win,
        ids::store_source_chip(Page::HudStore, "gamebanana"),
    );
    let tab = gamebanana(cx, &page);
    support::click_id(cx, s.win, ids::store_card(GB, &gb(7)));
    support::wait_real(cx, "the file row", |cx| {
        support::present(cx, s.win, ids::store_file(0))
    });
    // The fake server's delay is real time and a settle can outlast it, so click without
    // settling past the click and check the download is running straight away.
    support::settle(cx, s.win);
    cx.update_window(s.win, |_, win, cx| win.click(ids::store_file(0), cx))
        .unwrap();
    let dl = cx.update(|cx| StoreDownloads::global(cx)).unwrap();
    assert!(cx.update(|cx| dl.read(cx).is_downloading(GB, &gb(7))));
    // One frame draws the busy card; `label_of` would settle and could outlast the download.
    let label = cx
        .update_window(s.win, |_, win, cx| {
            win.render_frame(cx);
            win.try_find(ids::store_download(GB, &gb(7)))
                .and_then(|e| e.label().map(str::to_owned))
        })
        .unwrap()
        .unwrap();
    assert!(
        label.starts_with("Downloading..."),
        "the card shows progress: {label}"
    );
    support::wait_real(cx, "the download", |cx| {
        cx.update(|cx| !dl.read(cx).is_busy())
    });
    support::wait_real(cx, "the toast", |cx| {
        support::present(cx, s.win, ids::TOAST)
    });
    assert_eq!(
        support::label_of(cx, s.win, ids::TOAST).as_deref(),
        Some("HUD downloaded. FlawHUD added to your library")
    );
    cx.update_window(s.win, |_, window, cx| window.close_dialog(cx))
        .unwrap();
    let card = cx.update(|cx| tab.read(cx).grid().read(cx).cards()[0].clone());
    assert!(cx.update(|cx| tab.read(cx).is_in_library(&card)));
    assert_eq!(
        support::label_of(cx, s.win, ids::store_download(GB, &gb(7))).as_deref(),
        Some("In Library")
    );
    support::click_id(cx, s.win, ids::nav(Page::Huds));
    support::wait_real(cx, "the HUD card", |cx| {
        support::present(cx, s.win, ids::hud_card("flawhud"))
    });
}

#[gpui_kit::test]
fn the_detail_offers_show_in_library_after_its_download(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_gb_files(
        7,
        &[("flawhud.zip", support::hud_zip_bytes("flawhud"))],
        Duration::ZERO,
    );
    let s = support::shell_window(
        cx,
        &env,
        Tf2State::Found(Tf2Install::from_path(&env.game).unwrap()),
    );
    support::store_ready(cx, &server);
    support::seed_gb_huds(&env, &[(7, "FlawHUD")]);
    support::click_id(cx, s.win, ids::nav(Page::HudStore));
    let page = cx
        .update(|cx| s.shell.read(cx).hud_store_page())
        .expect("the page");
    support::click_id(
        cx,
        s.win,
        ids::store_source_chip(Page::HudStore, "gamebanana"),
    );
    let _tab = gamebanana(cx, &page);
    support::click_id(cx, s.win, ids::store_card(GB, &gb(7)));
    support::wait_real(cx, "the file row", |cx| {
        support::present(cx, s.win, ids::store_file(0))
    });
    assert!(
        !support::present(cx, s.win, ids::STORE_DETAIL_SHOW),
        "nothing to show before the download"
    );
    support::click_id(cx, s.win, ids::store_file(0));
    let dl = cx.update(|cx| StoreDownloads::global(cx)).unwrap();
    support::wait_real(cx, "the download", |cx| {
        cx.update(|cx| !dl.read(cx).is_busy())
    });
    support::wait_real(cx, "the badge", |cx| {
        support::present(cx, s.win, ids::STORE_DETAIL_BADGE)
    });
    assert_eq!(
        support::label_of(cx, s.win, ids::STORE_DETAIL_SHOW).as_deref(),
        Some("Show in library")
    );
    support::click_id(cx, s.win, ids::STORE_DETAIL_SHOW);
    assert!(
        !support::present(cx, s.win, ids::STORE_DETAIL),
        "the dialog closes"
    );
    assert_eq!(cx.update(|cx| s.shell.read(cx).page()), Page::Huds);
}

#[gpui_kit::test]
fn the_detail_of_an_owned_hud_offers_show_in_library(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = open(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    support::click_id(cx, win, ids::store_card(GB, &gb(7)));
    assert!(support::present(cx, win, ids::STORE_DETAIL));
    assert!(
        !support::present(cx, win, ids::STORE_DETAIL_SHOW),
        "FlawHUD is not in the library"
    );
    cx.update_window(win, |_, window, cx| window.close_dialog(cx))
        .unwrap();
    support::click_id(cx, win, ids::store_download(GB, &gb(8)));
    assert!(support::present(cx, win, ids::STORE_DETAIL_BADGE));
    assert_eq!(
        support::label_of(cx, win, ids::STORE_DETAIL_SHOW).as_deref(),
        Some("Show in library")
    );
}

fn library_folders(cx: &mut TestAppContext) -> Vec<String> {
    cx.update(|cx| {
        let huds = cx.global::<Services>().library.list_huds().unwrap();
        huds.iter().map(|h| h.folder_name().to_string()).collect()
    })
}

fn listings(server: &support::StoreServer) -> usize {
    server.requests_where(|p| p == "/apiv11/Mod/7")
}

fn fetches(server: &support::StoreServer) -> usize {
    server.requests_where(|p| p.starts_with("/dl/7/"))
}

#[gpui_kit::test]
fn a_one_file_hud_downloads_straight_from_its_card(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_gb_files(
        7,
        &[("flawhud.zip", support::hud_zip_bytes("flawhud"))],
        Duration::ZERO,
    );
    let (win, page) = open(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    support::click_id(cx, win, ids::store_download(GB, &gb(7)));
    support::wait_real(cx, "the HUD in the library", |cx| {
        library_folders(cx).contains(&"flawhud".to_owned())
    });
    let dl = cx.update(|cx| StoreDownloads::global(cx)).unwrap();
    support::wait_real(cx, "the download", |cx| {
        cx.update(|cx| !dl.read(cx).is_busy())
    });
    assert!(
        !support::present(cx, win, ids::STORE_DETAIL),
        "no dialog in between"
    );
    assert_eq!(
        support::label_of(cx, win, ids::store_download(GB, &gb(7))).as_deref(),
        Some("In Library")
    );
    assert_eq!(
        support::label_of(cx, win, ids::TOAST).as_deref(),
        Some("HUD downloaded. FlawHUD added to your library")
    );
    assert_eq!(listings(&server), 1);
}

#[gpui_kit::test]
fn a_hud_with_several_files_opens_the_detail_from_its_button(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_gb_files(
        7,
        &[
            ("flawhud.zip", support::hud_zip_bytes("flawhud")),
            ("flawhud-old.zip", support::hud_zip_bytes("flawhud")),
        ],
        Duration::ZERO,
    );
    let (win, page) = open(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    support::click_id(cx, win, ids::store_download(GB, &gb(7)));
    support::wait_real(cx, "both file rows", |cx| {
        support::present(cx, win, ids::store_file(1))
    });
    assert_eq!(fetches(&server), 0, "the player picks the file");
    assert_eq!(library_folders(cx), ["toonhud"]);
}

#[gpui_kit::test]
fn a_hud_without_files_opens_the_detail_from_its_button(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_gb_files(7, &[], Duration::ZERO);
    let (win, page) = open(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    support::click_id(cx, win, ids::store_download(GB, &gb(7)));
    support::wait_real(cx, "the detail", |cx| {
        support::present(cx, win, ids::STORE_DETAIL)
    });
    assert_eq!(library_folders(cx), ["toonhud"]);
}

// The listing answers slowly, so a second click lands while it is still in flight: the card
// asks once, and the detail it falls back to asks once more.
#[gpui_kit::test]
fn a_failed_listing_opens_the_detail_and_a_second_click_asks_nothing(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_gb_missing(7, Duration::from_millis(500));
    let (win, page) = open(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    support::click_id(cx, win, ids::store_download(GB, &gb(7)));
    assert!(
        !support::present(cx, win, ids::STORE_DETAIL),
        "the card is still asking for the files"
    );
    support::click_id(cx, win, ids::store_download(GB, &gb(7)));
    support::wait_real(cx, "the detail's own failure", |cx| {
        support::present(cx, win, ids::STORE_FILES_ERROR)
    });
    assert_eq!(listings(&server), 2);
    assert_eq!(library_folders(cx), ["toonhud"]);
}

#[gpui_kit::test]
fn a_click_on_a_one_file_card_still_opens_the_detail(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_gb_files(
        7,
        &[("flawhud.zip", support::hud_zip_bytes("flawhud"))],
        Duration::ZERO,
    );
    let (win, page) = open(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    support::click_id(cx, win, ids::store_card(GB, &gb(7)));
    support::wait_real(cx, "the file row", |cx| {
        support::present(cx, win, ids::store_file(0))
    });
    assert_eq!(fetches(&server), 0);
}

/// GameBanana Mod `gb_id` lists its one HUD archive `name` only after `delay`.
fn mount_slow_listing(server: &support::StoreServer, gb_id: u64, name: &str, delay: Duration) {
    let body = support::hud_zip_bytes(name);
    server.mount_slow_listing("Mod", gb_id, &format!("{name}.zip"), body, delay);
}

const LISTING: Duration = Duration::from_millis(400);
const LANDED: Duration = Duration::from_millis(900);

#[gpui_kit::test]
fn a_listing_that_lands_after_the_tab_is_left_does_nothing(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    mount_slow_listing(&server, 7, "flawhud", LISTING);
    let (win, page) = open(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    support::click_id(cx, win, ids::store_download(GB, &gb(7)));
    support::click_id(cx, win, ids::store_source_chip(Page::HudStore, "curated"));
    support::let_pass(cx, LANDED);
    assert_eq!(fetches(&server), 0, "nothing downloads behind the player");
    assert!(!support::present(cx, win, ids::STORE_DETAIL));
    assert_eq!(library_folders(cx), ["toonhud"]);
}

#[gpui_kit::test]
fn a_listing_that_lands_after_all_is_left_does_nothing(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    mount_slow_listing(&server, 7, "flawhud", LISTING);
    let (win, _page) = support::store_window(
        cx,
        &env,
        &server,
        |env| support::seed_gb_huds(env, &[(7, "FlawHUD")]),
        HudStorePage::new,
    );
    support::wait_real(cx, "the card in All", |cx| {
        support::present(cx, win, ids::store_download(GB, &gb(7)))
    });
    support::click_id(cx, win, ids::store_download(GB, &gb(7)));
    support::wait_real(cx, "the button in All to ask for the files", |_| {
        listings(&server) == 1
    });
    support::click_id(cx, win, ids::store_source_chip(Page::HudStore, "curated"));
    support::let_pass(cx, LANDED);
    assert_eq!(fetches(&server), 0, "nothing downloads behind the player");
    assert!(!support::present(cx, win, ids::STORE_DETAIL));
}

#[gpui_kit::test]
fn a_listing_that_lands_behind_an_open_detail_starts_nothing(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    mount_slow_listing(&server, 7, "flawhud", LISTING);
    let (win, page) = open(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    support::click_id(cx, win, ids::store_download(GB, &gb(7)));
    support::click_id(cx, win, ids::store_card(GB, &gb(7)));
    assert!(support::present(cx, win, ids::STORE_DETAIL));
    support::let_pass(cx, LANDED);
    assert_eq!(fetches(&server), 0, "the player picks in the dialog");
    assert!(support::present(cx, win, ids::store_file(0)));
    assert_eq!(library_folders(cx), ["toonhud"]);
}

#[gpui_kit::test]
fn a_listing_that_lands_while_another_download_runs_leaves_the_card(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    mount_slow_listing(&server, 7, "flawhud", LISTING);
    server.mount_gb_files(
        9,
        &[("slow.zip", support::hud_zip_bytes("slowhud"))],
        Duration::from_secs(2),
    );
    let (win, page) = open(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    let slow = {
        let store = cx.update(|cx| cx.global::<Services>().store.clone());
        let rt = cx.update(|cx| tf2tools_app::tokio_bridge::handle(cx));
        rt.block_on(store.item_files(GB, &gb(9))).unwrap().remove(0)
    };
    support::click_id(cx, win, ids::store_download(GB, &gb(7)));
    let dl = cx.update(|cx| StoreDownloads::global(cx)).unwrap();
    let target = DownloadTarget {
        kind: GB,
        item: gb(9),
        name: "Slow".into(),
    };
    assert!(cx.update(|cx| dl.update(cx, |d, cx| d.start(
        target,
        slow,
        DownloadJob::Whole,
        win,
        cx
    ))));
    support::let_pass(cx, LANDED);
    assert!(
        !support::present(cx, win, ids::STORE_DETAIL),
        "no dialog out of nowhere"
    );
    assert_eq!(fetches(&server), 0);
    assert_eq!(
        support::description_of(cx, win, ids::store_download(GB, &gb(7))).as_deref(),
        Some("Another download is running. You can start this one when it finishes.")
    );
}

#[gpui_kit::test]
fn a_listing_card_shows_it_is_working_until_the_download_starts(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    mount_slow_listing(&server, 7, "flawhud", LISTING);
    let (win, page) = open(cx, &env, &server);
    let tab = gamebanana(cx, &page);
    let listing = |cx: &mut TestAppContext| cx.update(|cx| tab.read(cx).listing(cx));
    assert_eq!(listing(cx), None);
    support::click_id(cx, win, ids::store_download(GB, &gb(7)));
    assert_eq!(listing(cx), Some(gb(7)));
    // The redrawn button is inert while it works, so a second click asks for nothing.
    support::click_id(cx, win, ids::store_download(GB, &gb(7)));
    support::wait_real(cx, "the HUD in the library", |cx| {
        library_folders(cx).contains(&"flawhud".to_owned())
    });
    assert_eq!(listing(cx), None);
    assert_eq!(listings(&server), 1);
    // The folder lands before the download settles, so the button may still read "Extracting...".
    support::wait_real(cx, "the card to read In Library", |cx| {
        support::label_of(cx, win, ids::store_download(GB, &gb(7))).as_deref() == Some("In Library")
    });
}

#[gpui_kit::test]
fn a_click_on_another_card_replaces_the_listing_in_flight(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    mount_slow_listing(&server, 7, "flawhud", LISTING);
    server.mount_gb_files(
        9,
        &[("ninehud.zip", support::hud_zip_bytes("ninehud"))],
        Duration::ZERO,
    );
    let (win, page) = open_tagged(cx, &env, &server);
    let tab = gamebanana(cx, &page);
    support::click_id(cx, win, ids::store_download(GB, &gb(7)));
    support::click_id(cx, win, ids::store_download(GB, &gb(9)));
    support::wait_real(cx, "the second HUD in the library", |cx| {
        library_folders(cx).contains(&"ninehud".to_owned())
    });
    support::let_pass(cx, LANDED);
    assert_eq!(fetches(&server), 0, "the first card's listing was dropped");
    assert_eq!(library_folders(cx), ["ninehud"]);
    assert_eq!(cx.update(|cx| tab.read(cx).listing(cx)), None);
}

#[gpui_kit::test]
fn an_owned_card_has_no_busy_tip_while_another_download_runs(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_gb_files(
        9,
        &[("slow.zip", support::hud_zip_bytes("slowhud"))],
        Duration::from_secs(1),
    );
    let (win, page) = open(cx, &env, &server);
    let tab = gamebanana(cx, &page);
    let slow = {
        let store = cx.update(|cx| cx.global::<Services>().store.clone());
        let rt = cx.update(|cx| tf2tools_app::tokio_bridge::handle(cx));
        rt.block_on(store.item_files(GB, &gb(9))).unwrap().remove(0)
    };
    let dl = cx.update(|cx| StoreDownloads::global(cx)).unwrap();
    let target = DownloadTarget {
        kind: GB,
        item: gb(9),
        name: "Slow".into(),
    };
    assert!(cx.update(|cx| dl.update(cx, |d, cx| d.start(
        target,
        slow,
        DownloadJob::Whole,
        win,
        cx
    ))));
    cx.update(|cx| {
        let grid = tab.read(cx).grid().clone();
        grid.update(cx, |_, cx| cx.notify());
    });
    assert_eq!(
        support::description_of(cx, win, ids::store_download(GB, &gb(7))).as_deref(),
        Some("Another download is running. You can start this one when it finishes.")
    );
    assert_eq!(
        support::description_of(cx, win, ids::store_download(GB, &gb(8))),
        None,
        "In Library starts nothing"
    );
}

#[gpui_kit::test]
fn the_card_download_button_spans_the_card_as_v5(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = open(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    support::assert_full_width_download(
        cx,
        win,
        ids::store_card(GB, &gb(7)),
        ids::store_download(GB, &gb(7)),
    );
}

#[gpui_kit::test]
fn cards_and_the_detail_show_compact_counts(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = support::store_window(
        cx,
        &env,
        &server,
        |env| {
            support::seed_gb_huds(env, &[(7, "FlawHUD")]);
            let conn = rusqlite::Connection::open(env.data.db_path()).unwrap();
            conn.execute(
                "UPDATE store_huds_gb SET like_count = 1250, view_count = 1250000 WHERE gb_id = 7",
                [],
            )
            .unwrap();
        },
        HudStorePage::new,
    );
    support::click_id(
        cx,
        win,
        ids::store_source_chip(Page::HudStore, "gamebanana"),
    );
    let _tab = gamebanana(cx, &page);
    assert_eq!(
        support::label_of(cx, win, ids::store_likes(GB, &gb(7))).as_deref(),
        Some("1.3K")
    );
    assert_eq!(
        support::label_of(cx, win, ids::store_views(GB, &gb(7))).as_deref(),
        Some("1.3M")
    );
    support::click_id(cx, win, ids::store_card(GB, &gb(7)));
    support::wait_real(cx, "the detail counts", |cx| {
        support::present(cx, win, ids::STORE_DETAIL_LIKES)
    });
    assert_eq!(
        support::label_of(cx, win, ids::STORE_DETAIL_LIKES).as_deref(),
        Some("1.3K")
    );
    assert_eq!(
        support::label_of(cx, win, ids::STORE_DETAIL_VIEWS).as_deref(),
        Some("1.3M")
    );
}

// The shared header: w-72 search left and the count right; "Sort:" and a w-36 trigger on the
// next row's right.
#[gpui_kit::test]
fn the_header_reads_search_and_count_then_sort_on_the_next_row(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = open(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    let search = support::bounds_of(cx, win, ids::STORE_SEARCH).unwrap();
    let count = support::bounds_of(cx, win, ids::STORE_COUNT).unwrap();
    let label = support::bounds_of(cx, win, ids::STORE_SORT_LABEL).unwrap();
    let sort = support::bounds_of(cx, win, ids::STORE_SORT).unwrap();
    assert_eq!(
        support::label_of(cx, win, ids::STORE_SORT_LABEL).as_deref(),
        Some("Sort:")
    );
    assert_eq!(
        search.size,
        gpui_kit::size(gpui_kit::px(288.), gpui_kit::px(36.))
    );
    assert_eq!(
        sort.size,
        gpui_kit::size(gpui_kit::px(144.), gpui_kit::px(36.))
    );
    let one = gpui_kit::px(1.);
    assert!(
        (support::mid_y(count) - support::mid_y(search)).abs() <= one,
        "{count:?} {search:?}"
    );
    // Search alone on the left with Favorites after it; the count at the row's right edge.
    assert!(
        count.left() - search.right() > gpui_kit::px(100.),
        "{search:?} {count:?}"
    );
    // Sort has the next row, 24 px down, and ends where the count does.
    assert!(
        (sort.top() - search.bottom() - gpui_kit::px(24.)).abs() <= one,
        "{search:?} {sort:?}"
    );
    assert!(
        (support::mid_y(label) - support::mid_y(sort)).abs() <= one,
        "{label:?} {sort:?}"
    );
    assert!(
        (sort.right() - count.right()).abs() <= one,
        "{sort:?} {count:?}"
    );
    let filters = support::bounds_of(cx, win, ids::STORE_HEADER_FILTERS).unwrap();
    assert!(
        (sort.right() - filters.right()).abs() <= one,
        "{sort:?} {filters:?}"
    );
    assert!(
        (sort.left() - label.right() - gpui_kit::px(8.)).abs() <= one,
        "{label:?} {sort:?}"
    );
    let card = support::bounds_of(cx, win, ids::store_card(GB, &gb(8))).unwrap();
    let first = support::bounds_of(cx, win, ids::store_card(GB, &gb(7))).unwrap();
    let left = if card.left() < first.left() {
        card.left()
    } else {
        first.left()
    };
    assert!(
        (search.left() - left).abs() <= one,
        "{search:?} cards from {left:?}"
    );
}

#[gpui_kit::test]
fn the_gamebanana_card_tags_are_v5_s_21_px_badges(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = open(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    let card = support::bounds_of(cx, win, ids::store_card(GB, &gb(7))).unwrap();
    let tag = support::bounds_of(cx, win, ids::store_card_tag(GB, &gb(7), 0)).unwrap();
    let button = support::bounds_of(cx, win, ids::store_download(GB, &gb(7))).unwrap();
    assert_eq!(tag.size.height, gpui_kit::px(21.));
    assert!(
        tag.bottom() + gpui_kit::px(8.) <= button.top(),
        "{tag:?} crowds {button:?}"
    );
    assert_eq!(
        card.bottom() - button.bottom(),
        gpui_kit::px(25.),
        "{button:?} in {card:?}"
    );
    assert_eq!(
        support::label_of(cx, win, ids::store_card_tag(GB, &gb(7), 0)).as_deref(),
        Some("Minimal")
    );
}

#[gpui_kit::test]
fn the_gamebanana_card_image_starts_at_its_top_edge(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = open(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    let card = support::bounds_of(cx, win, ids::store_card(GB, &gb(7))).unwrap();
    let image = support::bounds_of(cx, win, ids::store_card_image(GB, &gb(7))).unwrap();
    assert_eq!(
        image.top() - card.top(),
        gpui_kit::px(1.),
        "{image:?} in {card:?}"
    );
}

// v5's card body: px-6 under a gap-6 and over a py-6 inside the 1 px border, so the button sits
// 25 px from the card's sides and bottom.
#[gpui_kit::test]
fn the_gamebanana_card_body_pads_24_px(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = open(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    let id = gb(7);
    let card = support::bounds_of(cx, win, ids::store_card(GB, &id)).unwrap();
    let image = support::bounds_of(cx, win, ids::store_card_image(GB, &id)).unwrap();
    let button = support::bounds_of(cx, win, ids::store_download(GB, &id)).unwrap();
    assert_eq!(
        button.left() - card.left(),
        gpui_kit::px(25.),
        "{button:?} in {card:?}"
    );
    assert_eq!(
        card.right() - button.right(),
        gpui_kit::px(25.),
        "{button:?} in {card:?}"
    );
    assert_eq!(
        card.bottom() - button.bottom(),
        gpui_kit::px(25.),
        "{button:?} in {card:?}"
    );
    let name = support::bounds_of(cx, win, ids::store_card_name(GB, &id)).expect("the name");
    assert_eq!(
        name.top() - image.bottom(),
        gpui_kit::px(24.),
        "{name:?} under {image:?}"
    );
    assert_eq!(name.left(), button.left());
    assert_eq!(
        support::label_of(cx, win, ids::store_card_name(GB, &id)).as_deref(),
        Some("FlawHUD")
    );
    let likes = support::bounds_of(cx, win, ids::store_likes(GB, &id)).unwrap();
    assert!(
        likes.bottom() + gpui_kit::px(8.) <= button.top(),
        "{likes:?} crowds {button:?}"
    );
    assert_eq!(card.size.height, gpui_kit::px(417.), "{card:?}");
}

#[gpui_kit::test]
// v5's Card body: the 24 px name and 20 px author, 14 px under them (the header's 6 px row gap
// and pb-2), gap-6 to the tags, then mt-2 to the 16 px stats.
fn the_gamebanana_card_spaces_its_sections_like_v5(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = open(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    let id = gb(7);
    let name = support::bounds_of(cx, win, ids::store_card_name(GB, &id)).unwrap();
    let tag = support::bounds_of(cx, win, ids::store_card_tag(GB, &id, 0)).unwrap();
    let likes = support::bounds_of(cx, win, ids::store_likes(GB, &id)).unwrap();
    assert_eq!(name.size.height, gpui_kit::px(24.), "{name:?}");
    assert_eq!(
        tag.top() - name.top(),
        gpui_kit::px(82.),
        "{tag:?} under {name:?}"
    );
    assert_eq!(
        likes.top() - tag.bottom(),
        gpui_kit::px(8.),
        "{likes:?} under {tag:?}"
    );
    assert_eq!(likes.size.height, gpui_kit::px(16.), "{likes:?}");
}

#[gpui_kit::test]
// The card holds one row of tags, so it is only as tall as most HUDs need: tags that do not
// fit the row are left out whole, and the stats sit right under it.
fn long_tags_keep_to_one_whole_row(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = open_tagged(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    let id = gb(8);
    let card = support::bounds_of(cx, win, ids::store_card(GB, &id)).unwrap();
    let button = support::bounds_of(cx, win, ids::store_download(GB, &id)).unwrap();
    let rows = support::bounds_of(cx, win, ids::store_card_tags(GB, &id)).expect("the tag row");
    assert_eq!(rows.size.height, gpui_kit::px(21.), "{rows:?}");
    let shown: Vec<_> = (0..3)
        .filter_map(|ix| support::bounds_of(cx, win, ids::store_card_tag(GB, &id, ix)))
        .collect();
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert!(support::inside(shown[0], rows), "{shown:?} in {rows:?}");
    let likes = support::bounds_of(cx, win, ids::store_likes(GB, &id)).unwrap();
    assert_eq!(
        likes.top() - rows.bottom(),
        gpui_kit::px(8.),
        "{likes:?} under {rows:?}"
    );
    assert!(
        likes.bottom() + gpui_kit::px(32.) <= button.top(),
        "{likes:?} crowds {button:?}"
    );
    assert_eq!(card.size.height, gpui_kit::px(417.), "{card:?}");
}

/// FlawHUD (7) tagged with three resolutions around one ordinary tag, ToonHUD (8) with the
/// three alone; on the GameBanana tab.
fn open_with_resolutions(
    cx: &mut TestAppContext,
    env: &support::Env,
    server: &support::StoreServer,
) -> (AnyWindowHandle, Entity<HudStorePage>) {
    let (win, page) = support::store_window(
        cx,
        env,
        server,
        |env| {
            support::seed_gb_huds(env, &[(7, "FlawHUD"), (8, "ToonHUD")]);
            let only = [
                "Resolution: 1920x1080",
                "Resolution: 1280x720",
                "Resolution: 2560x1440",
            ];
            support::set_gb_tags(env, "store_huds_gb", 8, &only);
            let tags = [
                "Resolution: 1920x1080",
                "Minimal",
                "Resolution: 1280x720",
                "Resolution: 2560x1440",
            ];
            support::set_gb_tags(env, "store_huds_gb", 7, &tags);
        },
        HudStorePage::new,
    );
    support::click_id(
        cx,
        win,
        ids::store_source_chip(Page::HudStore, "gamebanana"),
    );
    (win, page)
}

const RESOLUTIONS: &str = "Resolutions: 1920x1080, 1280x720, 2560x1440";

// The card has one line for tags: real tags take it, and resolutions are never chips.
#[gpui_kit::test]
fn a_card_with_real_tags_leaves_its_resolutions_to_the_dialog(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = open_with_resolutions(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    let id = gb(7);
    assert_eq!(
        support::label_of(cx, win, ids::store_card_tag(GB, &id, 0)).as_deref(),
        Some("Minimal")
    );
    assert!(
        !support::present(cx, win, ids::store_card_tag(GB, &id, 1)),
        "a resolution is no chip"
    );
    assert!(!support::present(
        cx,
        win,
        ids::store_card_resolutions(GB, &id)
    ));
}

// Without real tags the resolutions read as one muted line in the tags' place.
#[gpui_kit::test]
fn a_card_tagged_only_with_resolutions_lists_them_on_one_line(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = open_with_resolutions(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    let id = gb(8);
    assert_eq!(
        support::label_of(cx, win, ids::store_card_resolutions(GB, &id)).as_deref(),
        Some(RESOLUTIONS)
    );
    let card = support::bounds_of(cx, win, ids::store_card(GB, &id)).unwrap();
    let button = support::bounds_of(cx, win, ids::store_download(GB, &id)).unwrap();
    let line = support::bounds_of(cx, win, ids::store_card_resolutions(GB, &id)).unwrap();
    let likes = support::bounds_of(cx, win, ids::store_likes(GB, &id)).unwrap();
    assert_eq!(line.size.height, gpui_kit::px(16.), "one line: {line:?}");
    assert!(
        line.left() >= button.left() && line.right() <= button.right(),
        "{line:?} past {button:?}"
    );
    assert_eq!(
        likes.top() - line.bottom(),
        gpui_kit::px(8.),
        "{likes:?} under {line:?}"
    );
    assert_eq!(card.size.height, gpui_kit::px(417.), "{card:?}");
}

#[gpui_kit::test]
fn the_detail_lists_the_resolutions_on_one_line_and_not_as_chips(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = open_with_resolutions(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    support::click_id(cx, win, ids::store_card(GB, &gb(7)));
    support::wait_real(cx, "the detail", |cx| {
        support::present(cx, win, ids::STORE_DETAIL_LIKES)
    });
    assert_eq!(
        support::label_of(cx, win, ids::STORE_DETAIL_RESOLUTIONS).as_deref(),
        Some(RESOLUTIONS)
    );
    assert_eq!(
        support::label_of(cx, win, ids::store_detail_tag("tags", 0)).as_deref(),
        Some("Minimal")
    );
    assert!(
        !support::present(cx, win, ids::store_detail_tag("tags", 1)),
        "a resolution is no chip"
    );
}

#[gpui_kit::test]
// A tag wider than the card is left out, never cut to an ellipsis, and the next one that fits
// still shows; the dialog has every tag.
fn a_tag_wider_than_the_card_is_left_out(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = open_tagged(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    let id = gb(7);
    assert!(!support::present(cx, win, ids::store_card_tag(GB, &id, 0)));
    let next = support::bounds_of(cx, win, ids::store_card_tag(GB, &id, 1)).expect("the next tag");
    let rows = support::bounds_of(cx, win, ids::store_card_tags(GB, &id)).unwrap();
    assert!(support::inside(next, rows), "{next:?} in {rows:?}");
}

#[gpui_kit::test]
// v5 leaves out the tag row of a card without tags, so its stats sit mt-2 under the header block.
fn a_card_without_tags_puts_its_stats_under_the_header(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = open_tagged(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    let id = gb(9);
    let name = support::bounds_of(cx, win, ids::store_card_name(GB, &id)).unwrap();
    let likes = support::bounds_of(cx, win, ids::store_likes(GB, &id)).unwrap();
    assert_eq!(
        likes.top() - name.top(),
        gpui_kit::px(90.),
        "{likes:?} under {name:?}"
    );
    assert!(!support::present(cx, win, ids::store_card_tags(GB, &id)));
}

#[gpui_kit::test]
// v5's gap-6 column puts the grid 24 px under the header's last row, which holds Sort.
fn the_grid_starts_24_px_under_the_sort_row(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = open(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    let sort = support::bounds_of(cx, win, ids::STORE_SORT).unwrap();
    let card = support::bounds_of(cx, win, ids::store_card(GB, &gb(7))).unwrap();
    assert_eq!(
        card.top() - sort.bottom(),
        gpui_kit::px(24.),
        "{card:?} under {sort:?}"
    );
}

#[gpui_kit::test]
fn the_banner_shows_while_gamebanana_huds_sync(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (hub, runs) = support::fake_hub(cx);
    let (win, page) = open(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    assert!(!support::present(cx, win, ids::SYNC_BANNER));
    cx.update(|cx| hub.update(cx, |h, cx| h.start(GB, false, cx)));
    let run = runs.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(run.kind, GB);
    run.report(12, 90);
    support::next_repaint(cx);
    assert_eq!(
        support::label_of(cx, win, ids::SYNC_BANNER).as_deref(),
        Some("Updating the HUD list from GameBanana... Not all items loaded yet.")
    );
    assert_eq!(
        support::label_of(cx, win, ids::SYNC_BANNER_COUNT).as_deref(),
        Some("12 of 90 checked")
    );
    // The source line leads, then the banner, then the search row.
    support::assert_banner_over_search(cx, win, ids::STORE_SEARCH);
    let source = support::bounds_of(cx, win, ids::HUD_STORE_GAMEBANANA_SOURCE).unwrap();
    let banner = support::bounds_of(cx, win, ids::SYNC_BANNER).unwrap();
    assert!(banner.top() > source.bottom(), "{banner:?} {source:?}");
    run.finish(Ok(SyncSummary::default()));
    support::wait_hub(cx, "the banner to go", |cx| {
        !support::present(cx, win, ids::SYNC_BANNER)
    });
}

#[gpui_kit::test]
fn a_search_with_no_match_says_v5_s_hint(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = open(cx, &env, &server);
    let tab = gamebanana(cx, &page);
    let grid = cx.update(|cx| tab.read(cx).grid().clone());
    cx.update(|cx| grid.update(cx, |g, cx| g.search_typed("zzzq".into(), cx)));
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    support::wait_real(cx, "the search", |cx| {
        cx.update(|cx| grid.read(cx).shown() == Some(0) && !grid.read(cx).is_loading())
    });
    assert_eq!(
        support::label_of(cx, win, ids::STORE_EMPTY).as_deref(),
        Some("No HUDs match your search")
    );
    assert_eq!(
        support::label_of(cx, win, ids::STORE_EMPTY_HINT).as_deref(),
        Some("Try adjusting your search criteria.")
    );
}

#[gpui_kit::test]
fn a_gamebanana_card_tag_filters_the_tab(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    // ToonHUD (8) carries LONG_HUD_TAGS; only it has "Classic main menu style".
    let (win, page) = open_tagged(cx, &env, &server);
    let tab = gamebanana(cx, &page);
    support::click_id(cx, win, ids::store_card_tag(GB, &gb(8), 0));
    support::wait_real(cx, "the tag filter", |cx| {
        cx.update(|cx| {
            let grid = tab.read(cx).grid().read(cx);
            grid.tag() == Some("Classic main menu style")
                && grid.shown() == Some(1)
                && !grid.is_loading()
        })
    });
    assert!(!support::present(cx, win, ids::STORE_DETAIL));
}

#[gpui_kit::test]
fn escape_and_the_clear_button_empty_the_search(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = open(cx, &env, &server);
    let tab = gamebanana(cx, &page);
    let input = cx.update(|cx| tab.read(cx).grid().read(cx).search_input().clone());
    support::assert_search_clears(cx, win, &input, ids::STORE_SEARCH_CLEAR);
}

#[gpui_kit::test]
fn a_card_credits_its_author_and_nobody_when_unknown(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = support::store_window(
        cx,
        &env,
        &server,
        |env| {
            support::seed_gb_huds(env, &[(7, "FlawHUD"), (8, "ToonHUD")]);
            support::addons::sql(
                env,
                "UPDATE store_huds_gb SET author = 'Unknown' WHERE gb_id = 8",
            );
        },
        HudStorePage::new,
    );
    support::click_id(
        cx,
        win,
        ids::store_source_chip(Page::HudStore, "gamebanana"),
    );
    let _tab = gamebanana(cx, &page);
    assert_eq!(
        support::label_of(cx, win, ids::store_card_author(GB, &gb(7))).as_deref(),
        Some("by vex")
    );
    assert!(support::present(cx, win, ids::store_card(GB, &gb(8))));
    assert!(!support::present(
        cx,
        win,
        ids::store_card_author(GB, &gb(8))
    ));
}

// The narrowest window has the narrowest cards: every tag drawn there is whole, and the button
// keeps its place under the stats.
#[gpui_kit::test]
fn a_card_at_800_px_shows_only_whole_tags(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = open_tagged(cx, &env, &server);
    let _tab = gamebanana(cx, &page);
    cx.simulate_window_resize(win, gpui_kit::size(gpui_kit::px(800.), gpui_kit::px(600.)));
    support::settle(cx, win);
    let mut drawn = 0;
    for id in [gb(7), gb(8), gb(9)] {
        for ix in 0..3 {
            let Some(tag) = support::bounds_of(cx, win, ids::store_card_tag(GB, &id, ix)) else {
                continue;
            };
            let rows = support::bounds_of(cx, win, ids::store_card_tags(GB, &id)).unwrap();
            assert!(support::inside(tag, rows), "{tag:?} cut in {rows:?}");
            drawn += 1;
        }
    }
    assert!(drawn > 0, "a tag shows");
}
