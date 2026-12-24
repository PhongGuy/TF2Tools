use crate::support;

use std::time::Duration;

use gpui_kit::component::WindowExt as _;
use gpui_kit::px;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};
use support::scroll::{assert_bar_beside, assert_clear_of_bar, assert_track_scrolls, bounds};
use tf2tools_app::ids;
use tf2tools_app::pages::hud_store::bodies::{
    VERIFIED_ICON, curated_body, gamebanana_body, social_icon,
};
use tf2tools_app::store_detail::VanishedCheck;
use tf2tools_app::store_detail::detail_width;
use tf2tools_app::store_detail::{DetailItem, FilesState, StoreDetail, open_detail};
use tf2tools_app::store_download::StoreDownloads;
use tf2tools_core::{GbId, StoreItemId, StoreKind};

const GB: StoreKind = StoreKind::GameBananaHuds;
/// rayshud's repository, for tests that show the link but never download.
const RAYSHUD_REPO: &str = "https://github.com/raysfire/rayshud";

fn gb(id: u64) -> StoreItemId {
    StoreItemId::GameBanana(GbId::new(id))
}

fn item(kind: StoreKind, id: StoreItemId, name: &str, in_library: bool) -> DetailItem {
    DetailItem {
        kind,
        id,
        name: name.into(),
        in_library,
    }
}

fn detail(
    cx: &mut TestAppContext,
    win: AnyWindowHandle,
    item: DetailItem,
    curated: bool,
) -> Entity<StoreDetail> {
    let body = if curated {
        curated_body(None)
    } else {
        gamebanana_body(None)
    };
    let d = cx
        .update_window(win, |_, window, cx| open_detail(item, body, window, cx))
        .unwrap();
    assert!(
        support::present(cx, win, ids::STORE_DETAIL),
        "opening an item should show the store detail dialog"
    );
    d
}

fn downloads(cx: &mut TestAppContext) -> Entity<StoreDownloads> {
    cx.update(|cx| StoreDownloads::global(cx)).unwrap()
}

#[gpui_kit::test]
fn a_gamebanana_item_lists_its_files_and_downloads_one(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let files = [
        ("flawhud.zip", support::hud_zip_bytes("flawhud")),
        ("flawhud.rar", b"rar".to_vec()),
    ];
    server.mount_gb_files(7, &files, Duration::ZERO);
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| support::seed_gb_huds(env, &[(7, "FlawHUD")]),
        |_, _| support::Blank,
    );
    let d = detail(cx, win, item(GB, gb(7), "FlawHUD", false), false);
    support::wait_real(cx, "the files", |cx| {
        support::present(cx, win, ids::store_file(1))
    });
    assert_eq!(
        cx.update(|cx| d.read(cx).carousel().read(cx).len()),
        2,
        "the item's gallery"
    );
    let dl = downloads(cx);
    support::click_id(cx, win, ids::store_file(0));
    support::wait_real(cx, "the download", |cx| {
        cx.update(|cx| !dl.read(cx).is_busy())
    });
    support::wait_real(cx, "the badge", |cx| {
        support::present(cx, win, ids::STORE_DETAIL_BADGE)
    });
    assert_eq!(
        support::label_of(cx, win, ids::STORE_DETAIL_BADGE).as_deref(),
        Some("In Library")
    );
    assert!(cx.update(|cx| d.read(cx).item().in_library));
}

// The toast lands outside the dialog's box at this size, so a click that reached the dimming
// behind it would close the dialog.
#[gpui_kit::test]
fn a_click_on_a_failure_toast_leaves_the_detail_open(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| {
            support::seed_gb_huds(env, &[(9, "Gone")]);
            support::rename_table(env, "store_huds_gb", "store_huds_gb_hidden");
        },
        |_, _| support::Blank,
    );
    let _d = detail(cx, win, item(GB, gb(9), "Gone", false), false);
    support::wait_real(cx, "the toast", |cx| support::present(cx, win, ids::TOAST));
    support::click_id(cx, win, ids::TOAST);
    assert!(support::present(cx, win, ids::STORE_DETAIL));
}

// The dialog already shows a failed listing inline with Retry, so a toast would say it twice.
#[gpui_kit::test]
fn a_failed_listing_shows_inline_only_and_retries(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| support::seed_gb_huds(env, &[(9, "Gone")]),
        |_, _| support::Blank,
    );
    let d = detail(cx, win, item(GB, gb(9), "Gone", false), false);
    support::wait_real(cx, "the inline error", |cx| {
        support::present(cx, win, ids::STORE_FILES_ERROR)
    });
    let inline = support::label_of(cx, win, ids::STORE_FILES_ERROR).unwrap();
    support::assert_plain(&inline);
    assert!(inline.contains("GameBanana"), "{inline}");
    assert!(
        !inline.to_lowercase().contains("download"),
        "opening a detail downloads nothing: {inline}"
    );
    assert!(support::present(cx, win, ids::STORE_FILES_RETRY));
    assert_eq!(support::toast_labels(cx, win), Vec::<String>::new());
    // A retry that fails again still shows the one message and no toast.
    support::click_id(cx, win, ids::STORE_FILES_RETRY);
    support::wait_real(cx, "the second failure", |cx| {
        cx.update(|cx| matches!(d.read(cx).files(), FilesState::Failed(_)))
    });
    assert_eq!(
        support::label_of(cx, win, ids::STORE_FILES_ERROR).as_deref(),
        Some(inline.as_str())
    );
    assert_eq!(support::toast_labels(cx, win), Vec::<String>::new());
    server.mount_gb_files(
        9,
        &[("gone.zip", support::hud_zip_bytes("gone"))],
        Duration::ZERO,
    );
    support::click_id(cx, win, ids::STORE_FILES_RETRY);
    support::wait_real(cx, "the files", |cx| {
        support::present(cx, win, ids::store_file(0))
    });
    assert!(!support::present(cx, win, ids::STORE_FILES_ERROR));
}

// The test keeps the view alive past Esc, so the late failure really lands on a closed dialog.
#[gpui_kit::test]
fn a_listing_that_fails_after_the_dialog_closes_stays_quiet(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_gb_missing(9, Duration::from_millis(300));
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| support::seed_gb_huds(env, &[(9, "Gone")]),
        |_, _| support::Blank,
    );
    let d = detail(cx, win, item(GB, gb(9), "Gone", false), false);
    assert!(cx.update(|cx| matches!(d.read(cx).files(), FilesState::Loading)));
    support::press(cx, win, "escape");
    assert!(!support::present(cx, win, ids::STORE_DETAIL));
    support::wait_real(cx, "the late failure", |cx| {
        cx.update(|cx| matches!(d.read(cx).files(), FilesState::Failed(_)))
    });
    assert_eq!(support::toast_labels(cx, win), Vec::<String>::new());
}

#[gpui_kit::test]
fn the_detail_keeps_its_height_when_the_listing_fails(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_gb_missing(9, Duration::from_millis(300));
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| support::seed_gb_huds(env, &[(9, "Gone")]),
        |_, _| support::Blank,
    );
    let d = detail(cx, win, item(GB, gb(9), "Gone", false), false);
    let loading = bounds(cx, win, ids::STORE_DETAIL);
    assert!(cx.update(|cx| matches!(d.read(cx).files(), FilesState::Loading)));
    support::wait_real(cx, "the inline error", |cx| {
        support::present(cx, win, ids::STORE_FILES_ERROR)
    });
    let failed = bounds(cx, win, ids::STORE_DETAIL);
    assert_eq!(
        loading.size.height, failed.size.height,
        "{loading:?} -> {failed:?}"
    );
    assert_eq!(loading.origin.y, failed.origin.y);
}

#[gpui_kit::test]
fn a_running_download_disables_other_file_buttons(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_gb_files(
        7,
        &[("a.zip", support::hud_zip_bytes("ahud"))],
        Duration::ZERO,
    );
    server.mount_gb_files(
        8,
        &[("b.zip", support::hud_zip_bytes("bhud"))],
        Duration::from_millis(800),
    );
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| support::seed_gb_huds(env, &[(7, "A"), (8, "B")]),
        |_, _| support::Blank,
    );
    let other = detail(cx, win, item(GB, gb(8), "B", false), false);
    support::wait_real(cx, "B's files", |cx| {
        support::present(cx, win, ids::store_file(0))
    });
    assert!(cx.update(|cx| other.update(cx, |d, cx| d.download(0, cx))));
    cx.update_window(win, |_, window, cx| window.close_dialog(cx))
        .unwrap();
    let d = detail(cx, win, item(GB, gb(7), "A", false), false);
    support::wait_real(cx, "A's files", |cx| {
        cx.update(|cx| matches!(d.read(cx).files(), FilesState::Ready(_)))
    });
    support::click_id(cx, win, ids::store_file(0));
    let dl = downloads(cx);
    assert_eq!(
        cx.update(|cx| dl.read(cx).active().map(|t| t.item.clone())),
        Some(gb(8)),
        "A did not start"
    );
    assert!(!cx.update(|cx| d.update(cx, |d, cx| d.download(0, cx))));
    support::wait_real(cx, "B to finish", |cx| {
        cx.update(|cx| !dl.read(cx).is_busy())
    });
    assert!(cx.update(|cx| d.update(cx, |d, cx| d.download(0, cx))));
}

const BUSY_TIP: &str = "Another download is running. You can start this one when it finishes.";

#[gpui_kit::test]
fn a_file_button_held_by_another_download_says_why(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_gb_files(
        7,
        &[("a.zip", support::hud_zip_bytes("ahud"))],
        Duration::ZERO,
    );
    server.mount_gb_files(
        8,
        &[("b.zip", support::hud_zip_bytes("bhud"))],
        Duration::from_millis(800),
    );
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| support::seed_gb_huds(env, &[(7, "A"), (8, "B")]),
        |_, _| support::Blank,
    );
    let other = detail(cx, win, item(GB, gb(8), "B", false), false);
    support::wait_real(cx, "B's files", |cx| {
        support::present(cx, win, ids::store_file(0))
    });
    assert_eq!(
        support::description_of(cx, win, ids::store_file(0)),
        None,
        "nothing runs"
    );
    assert!(cx.update(|cx| other.update(cx, |d, cx| d.download(0, cx))));
    cx.update_window(win, |_, window, cx| window.close_dialog(cx))
        .unwrap();
    let d = detail(cx, win, item(GB, gb(7), "A", false), false);
    support::wait_real(cx, "A's files", |cx| {
        cx.update(|cx| matches!(d.read(cx).files(), FilesState::Ready(_)))
    });
    assert_eq!(
        support::description_of(cx, win, ids::store_file(0)).as_deref(),
        Some(BUSY_TIP)
    );
    let dl = downloads(cx);
    support::wait_real(cx, "B to finish", |cx| {
        cx.update(|cx| !dl.read(cx).is_busy())
    });
    assert_eq!(support::description_of(cx, win, ids::store_file(0)), None);
}

#[gpui_kit::test]
fn an_owned_file_button_has_no_busy_tip(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_gb_files(
        7,
        &[("a.zip", support::hud_zip_bytes("ahud"))],
        Duration::ZERO,
    );
    server.mount_gb_files(
        8,
        &[("b.zip", support::hud_zip_bytes("bhud"))],
        Duration::from_millis(800),
    );
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| support::seed_gb_huds(env, &[(7, "A"), (8, "B")]),
        |_, _| support::Blank,
    );
    let other = detail(cx, win, item(GB, gb(8), "B", false), false);
    support::wait_real(cx, "B's files", |cx| {
        support::present(cx, win, ids::store_file(0))
    });
    assert!(cx.update(|cx| other.update(cx, |d, cx| d.download(0, cx))));
    cx.update_window(win, |_, window, cx| window.close_dialog(cx))
        .unwrap();
    let d = detail(cx, win, item(GB, gb(7), "A", true), false);
    support::wait_real(cx, "A's files", |cx| {
        cx.update(|cx| matches!(d.read(cx).files(), FilesState::Ready(_)))
    });
    let dl = downloads(cx);
    assert!(cx.update(|cx| dl.read(cx).is_busy()), "B still runs");
    assert!(support::disabled_of(cx, win, ids::store_file(0)));
    assert_eq!(support::description_of(cx, win, ids::store_file(0)), None);
}

#[gpui_kit::test]
fn a_curated_item_shows_its_data_and_one_archive(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let repo = server.mount_curated("rayshud", support::hud_zip_bytes("rayshud"), Duration::ZERO);
    let json = r#"{"flags":["minmode"],"traits":{"os":["linux"]},"resources":["banner","menu"]}"#;
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        move |env| support::seed_curated(env, "rayshud", "rayshud", "raysfire", Some(&repo), json),
        |_, _| support::Blank,
    );
    let d = detail(
        cx,
        win,
        item(
            StoreKind::CuratedHuds,
            StoreItemId::Curated("rayshud".into()),
            "rayshud",
            true,
        ),
        true,
    );
    support::wait_real(cx, "the archive", |cx| {
        support::present(cx, win, ids::store_file(0))
    });
    assert!(!support::present(cx, win, ids::store_file(1)));
    assert_eq!(
        support::label_of(cx, win, ids::STORE_DETAIL_BADGE).as_deref(),
        Some("In Library")
    );
    assert_eq!(
        cx.update(|cx| d.read(cx).carousel().read(cx).len()),
        2,
        "one screenshot per resource"
    );
}

// Opens the curated "rayshud" by raysfire with hud-db `json`, waiting for its store row.
fn curated_detail(cx: &mut TestAppContext, json: &'static str) -> AnyWindowHandle {
    let env = support::env();
    let server = support::StoreServer::start();
    let repo = RAYSHUD_REPO.to_owned();
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        move |env| support::seed_curated(env, "rayshud", "rayshud", "raysfire", Some(&repo), json),
        |_, _| support::Blank,
    );
    let _d = detail(
        cx,
        win,
        item(
            StoreKind::CuratedHuds,
            StoreItemId::Curated("rayshud".into()),
            "rayshud",
            false,
        ),
        true,
    );
    support::wait_real(cx, "the repository link", |cx| {
        support::present(cx, win, ids::store_detail_link("repo"))
    });
    win
}

// v5's verified HUD: a check 8 px after the name, centred on it, that says why on hover.
#[gpui_kit::test]
fn a_verified_curated_hud_shows_a_check_after_its_name(cx: &mut TestAppContext) {
    let win = curated_detail(cx, r#"{"verified":true}"#);
    assert_eq!(
        support::label_of(cx, win, ids::STORE_DETAIL_VERIFIED).as_deref(),
        Some("Verified by hud-db, the list these HUDs come from")
    );
    let name = support::bounds_of(cx, win, ids::STORE_DETAIL_NAME).unwrap();
    let check = support::bounds_of(cx, win, ids::STORE_DETAIL_VERIFIED).unwrap();
    assert_eq!(check.origin.x - (name.origin.x + name.size.width), px(8.));
    assert_eq!(check.size.width, px(20.), "v5's size-5 icon");
    let mid = |y: gpui_kit::Pixels, h: gpui_kit::Pixels| y + h / 2.;
    assert!(
        (mid(check.origin.y, check.size.height) - mid(name.origin.y, name.size.height)).abs()
            <= px(1.)
    );
    cx.update_window(win, |_, w, cx| w.hover(ids::STORE_DETAIL_VERIFIED, cx))
        .unwrap();
    support::settle(cx, win);
    cx.executor().advance_clock(Duration::from_millis(800));
    support::settle(cx, win);
    assert_eq!(
        support::label_of(cx, win, ids::STORE_DETAIL_VERIFIED_TIP).as_deref(),
        Some("Verified by hud-db, the list these HUDs come from")
    );
}

#[gpui_kit::test]
fn an_unverified_curated_hud_has_no_check(cx: &mut TestAppContext) {
    let win = curated_detail(cx, r#"{"verified":false}"#);
    assert!(!support::present(cx, win, ids::STORE_DETAIL_VERIFIED));
}

// v5's "by author, contributors" line.
#[gpui_kit::test]
fn the_author_line_lists_the_contributors_after_the_author(cx: &mut TestAppContext) {
    let win = curated_detail(cx, r#"{"contributors":["alice","bob"]}"#);
    assert_eq!(
        support::label_of(cx, win, ids::STORE_DETAIL_AUTHOR).as_deref(),
        Some("by raysfire, alice, bob")
    );
}

#[gpui_kit::test]
fn a_curated_hud_without_contributors_reads_by_its_author(cx: &mut TestAppContext) {
    let win = curated_detail(cx, "{}");
    assert_eq!(
        support::label_of(cx, win, ids::STORE_DETAIL_AUTHOR).as_deref(),
        Some("by raysfire")
    );
}

// The library's own check would read as "already installed" beside a name.
#[test]
fn the_verified_mark_is_not_the_library_check() {
    use tf2tools_app::pages::sound_store::model::LibraryMark;
    assert!(VERIFIED_ICON != LibraryMark::Whole.icon());
}

#[gpui_kit::test]
fn a_detail_by_nobody_known_has_no_author_line(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let repo = RAYSHUD_REPO.to_owned();
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        move |env| support::seed_curated(env, "rayshud", "rayshud", "Unknown", Some(&repo), "{}"),
        |_, _| support::Blank,
    );
    let rayshud = StoreItemId::Curated("rayshud".into());
    let _d = detail(
        cx,
        win,
        item(StoreKind::CuratedHuds, rayshud, "rayshud", false),
        true,
    );
    support::wait_real(cx, "the repository link", |cx| {
        support::present(cx, win, ids::store_detail_link("repo"))
    });
    assert!(!support::present(cx, win, ids::STORE_DETAIL_AUTHOR));
}

#[test]
fn sound_details_are_v5_s_lg_and_the_rest_2xl() {
    assert_eq!(detail_width(StoreKind::Sounds), px(512.));
    for kind in [
        StoreKind::GameBananaHuds,
        StoreKind::CuratedHuds,
        StoreKind::Crosshairs,
        StoreKind::Addons,
    ] {
        assert_eq!(detail_width(kind), px(672.), "{kind:?}");
    }
}

#[gpui_kit::test]
fn the_detail_is_2xl_centred_with_the_badge_after_the_name(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| support::seed_gb_huds(env, &[(7, "FlawHUD")]),
        |_, _| support::Blank,
    );
    let _d = detail(cx, win, item(GB, gb(7), "FlawHUD", true), false);
    let b = support::dialog_box(cx, win);
    let view = support::viewport(cx, win);
    assert_eq!(b.size.width, px(672.));
    let off = b.origin.y + b.size.height / 2. - view.height / 2.;
    assert!(off.abs() <= px(1.), "box {b:?} in {view:?}");
    let name = support::bounds_of(cx, win, ids::STORE_DETAIL_NAME).unwrap();
    let badge = support::bounds_of(cx, win, ids::STORE_DETAIL_BADGE).unwrap();
    assert_eq!(badge.origin.x - (name.origin.x + name.size.width), px(8.));
    let mid = |y: gpui_kit::Pixels, h: gpui_kit::Pixels| y + h / 2.;
    assert!(
        (mid(badge.origin.y, badge.size.height) - mid(name.origin.y, name.size.height)).abs()
            <= px(1.)
    );
}

// v5's curated detail: flags as secondary badges, tags as outline ones, both 21 px.
#[gpui_kit::test]
fn a_curated_detail_draws_flags_and_tags_as_21_px_badges(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let repo = server.mount_curated("rayshud", support::hud_zip_bytes("rayshud"), Duration::ZERO);
    let json = r#"{"flags":["minmode"],"tags":["menus"],"traits":{"os":["linux"]},"resources":["banner"]}"#;
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        move |env| support::seed_curated(env, "rayshud", "rayshud", "raysfire", Some(&repo), json),
        |_, _| support::Blank,
    );
    let _d = detail(
        cx,
        win,
        item(
            StoreKind::CuratedHuds,
            StoreItemId::Curated("rayshud".into()),
            "rayshud",
            false,
        ),
        true,
    );
    support::wait_real(cx, "the flags", |cx| {
        support::present(cx, win, ids::store_detail_tag("flags", 0))
    });
    for (id, text) in [
        (ids::store_detail_tag("flags", 0), "minmode"),
        (ids::store_detail_tag("tags", 0), "menus"),
    ] {
        assert_eq!(
            support::label_of(cx, win, id.clone()).as_deref(),
            Some(text)
        );
        let badge = support::bounds_of(cx, win, id).expect("a badge");
        assert_eq!(badge.size.height, px(21.), "{text}");
    }
}

// `text` shaped semibold in the theme font at `size`, as the window lays it out.
fn semibold_width(
    cx: &mut TestAppContext,
    win: AnyWindowHandle,
    text: &str,
    size: gpui_kit::Pixels,
) -> gpui_kit::Pixels {
    use gpui_kit::component::ActiveTheme as _;
    cx.update_window(win, |_, w, cx| {
        let font = gpui_kit::Font {
            weight: gpui_kit::FontWeight::SEMIBOLD,
            ..gpui_kit::font(cx.theme().font_family.clone())
        };
        let run = gpui_kit::TextRun {
            len: text.len(),
            font,
            ..Default::default()
        };
        w.text_system()
            .shape_line(text.to_owned().into(), size, &[run], None)
            .width
    })
    .unwrap()
}

// v5's detail name is `text-xl font-semibold`: 20 px text on a 28 px line.
#[gpui_kit::test]
fn the_detail_name_is_v5_s_text_xl(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| support::seed_gb_huds(env, &[(7, "FlawHUD")]),
        |_, _| support::Blank,
    );
    let _d = detail(cx, win, item(GB, gb(7), "FlawHUD", false), false);
    let name = support::bounds_of(cx, win, ids::STORE_DETAIL_NAME).unwrap();
    assert_eq!(name.size.height, px(28.), "text-xl's line");
    let xl = semibold_width(cx, win, "FlawHUD", px(20.));
    assert!(
        (name.size.width - xl).abs() <= px(0.5),
        "the name is {:?} wide; at 20 px it is {xl:?}",
        name.size.width
    );
}

// v5's detail badge rows are `flex flex-wrap gap-1.5`: 6 px between badges.
#[gpui_kit::test]
fn detail_badges_sit_v5_s_6_px_apart(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let repo = server.mount_curated("rayshud", support::hud_zip_bytes("rayshud"), Duration::ZERO);
    let json =
        r#"{"flags":["minmode","widescreen"],"tags":["menus","minimal"],"resources":["banner"]}"#;
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        move |env| support::seed_curated(env, "rayshud", "rayshud", "raysfire", Some(&repo), json),
        |_, _| support::Blank,
    );
    let d = detail(
        cx,
        win,
        item(
            StoreKind::CuratedHuds,
            StoreItemId::Curated("rayshud".into()),
            "rayshud",
            false,
        ),
        true,
    );
    // Wait for both rows and for the file listing, whose landing re-centres the dialog, then
    // take each row's two badges from one frame so a late move cannot land between them.
    support::wait_real(cx, "both badge rows and the file listing", |cx| {
        ["flags", "tags"]
            .iter()
            .all(|row| support::present(cx, win, ids::store_detail_tag(row, 1)))
            && cx.update(|cx| !matches!(d.read(cx).files(), FilesState::Loading))
    });
    support::settle(cx, win);
    for row in ["flags", "tags"] {
        let [first, second] = cx
            .update_window(win, |_, w, _| {
                [0, 1].map(|i| {
                    w.try_find(ids::store_detail_tag(row, i))
                        .map(|e| e.bounds())
                        .expect("a badge")
                })
            })
            .unwrap();
        assert_eq!(second.top(), first.top(), "{row}: one line");
        assert_eq!(second.left() - first.right(), px(6.), "{row}");
    }
}

// v5's detail header: the name block left, its outline link button at the top right beside it.
fn assert_link_beside_name(
    cx: &mut TestAppContext,
    win: AnyWindowHandle,
    d: &Entity<StoreDetail>,
    key: &str,
) {
    // The dialog re-centres whenever the file listing lands and changes its height, so wait for
    // the listing to finish, then take every box from one frame so a late landing cannot tear them.
    support::wait_real(cx, "the link button and the file listing", |cx| {
        support::present(cx, win, ids::store_detail_link(key))
            && cx.update(|cx| !matches!(d.read(cx).files(), FilesState::Loading))
    });
    support::settle(cx, win);
    let [detail, name, link, close] = cx
        .update_window(win, |_, w, _| {
            let dialog = w.within("dialog");
            [
                ids::STORE_DETAIL.into(),
                ids::STORE_DETAIL_NAME.into(),
                ids::store_detail_link(key),
                "close".into(),
            ]
            .map(|id| {
                dialog
                    .try_find(id)
                    .map(|e| e.bounds())
                    .expect("a header box")
            })
        })
        .unwrap();
    assert_eq!(
        link.top(),
        name.top(),
        "{key}: top-aligned with the name block"
    );
    assert!(
        link.left() > name.right(),
        "{key}: {link:?} right of {name:?}"
    );
    assert!(link.right() < detail.right(), "{key}: inside {detail:?}");
    assert_eq!(
        close.left() - link.right(),
        px(8.),
        "{key}: right-most, 8 px clear of the close X"
    );
    assert_eq!(link.size.height, px(32.), "{key}: v5's sm button");
}

#[gpui_kit::test]
fn the_repository_button_sits_beside_the_curated_name(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let repo = RAYSHUD_REPO.to_owned();
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        move |env| {
            support::seed_curated(
                env,
                "rayshud",
                "rayshud",
                "raysfire",
                Some(&repo),
                r#"{"resources":["banner"]}"#,
            )
        },
        |_, _| support::Blank,
    );
    let d = detail(
        cx,
        win,
        item(
            StoreKind::CuratedHuds,
            StoreItemId::Curated("rayshud".into()),
            "rayshud",
            false,
        ),
        true,
    );
    assert_link_beside_name(cx, win, &d, "repo");
}

#[gpui_kit::test]
fn the_gamebanana_button_sits_beside_the_name(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| {
            support::seed_gb_huds(env, &[(7, "FlawHUD")]);
            rusqlite::Connection::open(env.data.db_path())
                .unwrap()
                .execute(
                    "UPDATE store_huds_gb SET profile_url = 'https://gamebanana.com/mods/7' WHERE gb_id = 7",
                    (),
                )
                .unwrap();
        },
        |_, _| support::Blank,
    );
    let d = detail(cx, win, item(GB, gb(7), "FlawHUD", false), false);
    assert_link_beside_name(cx, win, &d, "gamebanana");
}

const LONG_NAME: &str = "Paysus' Engineer First Person Animation Overhaul Deluxe Edition";

// A long name wraps beside the header button instead of running under it.
#[gpui_kit::test]
fn a_long_name_wraps_clear_of_the_gamebanana_button(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| {
            support::seed_gb_huds(env, &[(7, "FlawHUD")]);
            rusqlite::Connection::open(env.data.db_path())
                .unwrap()
                .execute(
                    "UPDATE store_huds_gb SET profile_url = 'https://gamebanana.com/mods/7' WHERE gb_id = 7",
                    (),
                )
                .unwrap();
        },
        |_, _| support::Blank,
    );
    cx.simulate_window_resize(win, gpui_kit::size(gpui_kit::px(544.), gpui_kit::px(600.)));
    detail(cx, win, item(GB, gb(7), LONG_NAME, false), false);
    let name = support::bounds_of(cx, win, ids::STORE_DETAIL_NAME).unwrap();
    let link = support::bounds_of(cx, win, ids::store_detail_link("gamebanana")).unwrap();
    assert!(
        name.right() <= link.left(),
        "name {name:?} runs under {link:?}"
    );
    assert!(
        name.size.height > link.size.height,
        "the name should wrap: {name:?}"
    );
}

// A GameBanana row without a profile page has nothing to open, so its header draws no button.
#[gpui_kit::test]
fn a_gamebanana_item_without_a_profile_url_has_no_header_button(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| support::seed_gb_huds(env, &[(7, "FlawHUD")]),
        |_, _| support::Blank,
    );
    let _d = detail(cx, win, item(GB, gb(7), "FlawHUD", false), false);
    support::wait_real(cx, "the stats row", |cx| {
        support::present(cx, win, ids::STORE_DETAIL_LIKES)
    });
    assert!(!support::present(
        cx,
        win,
        ids::store_detail_link("gamebanana")
    ));
}

// The socials keep their ghost row under `social:<key>` ids, so a social named "repo" and the
// header's Repository button are two elements.
#[gpui_kit::test]
fn curated_socials_are_keyed_apart_from_the_header_button(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let repo = RAYSHUD_REPO.to_owned();
    let json =
        r#"{"social":{"discord":"https://example.invalid/d","repo":"https://example.invalid/r"}}"#;
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        move |env| support::seed_curated(env, "rayshud", "rayshud", "raysfire", Some(&repo), json),
        |_, _| support::Blank,
    );
    let _d = detail(
        cx,
        win,
        item(
            StoreKind::CuratedHuds,
            StoreItemId::Curated("rayshud".into()),
            "rayshud",
            false,
        ),
        true,
    );
    support::wait_real(cx, "the socials", |cx| {
        support::present(cx, win, ids::store_detail_link("social:discord"))
    });
    let header = support::bounds_of(cx, win, ids::store_detail_link("repo")).unwrap();
    let social = support::bounds_of(cx, win, ids::store_detail_link("social:repo")).unwrap();
    assert!(
        social.top() > header.bottom(),
        "{social:?} below {header:?}"
    );
}

// A repository or social that is no https web page is left out rather than handed to the
// system, which would open a file, a share or a search for it.
#[gpui_kit::test]
fn curated_links_that_are_no_web_page_are_left_out(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let json = r#"{"social":{"discord":"https://discord.gg/x","site":"http://example.com","mirror":"https://user@evil","share":"file:///C:/x.exe"}}"#;
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        move |env| {
            support::seed_curated(
                env,
                "rayshud",
                "rayshud",
                "raysfire",
                Some(r"\\host\share\x.exe"),
                json,
            )
        },
        |_, _| support::Blank,
    );
    let _d = detail(
        cx,
        win,
        item(
            StoreKind::CuratedHuds,
            StoreItemId::Curated("rayshud".into()),
            "rayshud",
            false,
        ),
        true,
    );
    support::wait_real(cx, "the socials", |cx| {
        support::present(cx, win, ids::store_detail_link("social:discord"))
    });
    for key in ["repo", "social:site", "social:mirror", "social:share"] {
        assert!(
            !support::present(cx, win, ids::store_detail_link(key)),
            "{key}"
        );
    }
}

// hud-db's raw handles open their full pages under readable labels, and a social that is no
// page at all is left out.
#[gpui_kit::test]
fn curated_social_handles_open_their_pages(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let repo = server.mount_curated("rayshud", support::hud_zip_bytes("rayshud"), Duration::ZERO);
    let json = r#"{"social":{"steam_group":"rayshud","discord":"/hTdtK9vBhE","album":"abc"}}"#;
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        move |env| support::seed_curated(env, "rayshud", "rayshud", "raysfire", Some(&repo), json),
        |_, _| support::Blank,
    );
    let _d = detail(
        cx,
        win,
        item(
            StoreKind::CuratedHuds,
            StoreItemId::Curated("rayshud".into()),
            "rayshud",
            false,
        ),
        true,
    );
    support::wait_real(cx, "the socials", |cx| {
        support::present(cx, win, ids::store_detail_link("social:discord"))
    });
    assert_eq!(
        support::label_of(cx, win, ids::store_detail_link("social:steam_group")).as_deref(),
        Some("Steam group")
    );
    assert!(!support::present(
        cx,
        win,
        ids::store_detail_link("social:album")
    ));
    support::click_id(cx, win, ids::store_detail_link("social:discord"));
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://discord.gg/hTdtK9vBhE")
    );
    support::click_id(cx, win, ids::store_detail_link("social:steam_group"));
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://steamcommunity.com/groups/rayshud")
    );
}

#[gpui_kit::test]
fn a_failed_row_read_toasts_and_still_lists_the_files(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_gb_files(
        7,
        &[("flawhud.zip", support::hud_zip_bytes("flawhud"))],
        Duration::ZERO,
    );
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| {
            support::seed_gb_huds(env, &[(7, "FlawHUD")]);
            support::rename_table(env, "store_huds_gb", "store_huds_gb_hidden");
        },
        |_, _| support::Blank,
    );
    let d = detail(cx, win, item(GB, gb(7), "FlawHUD", false), false);
    support::wait_real(cx, "the files", |cx| {
        support::present(cx, win, ids::store_file(0))
    });
    support::wait_real(cx, "the toast", |cx| support::present(cx, win, ids::TOAST));
    let toasts = support::toast_labels(cx, win);
    assert_eq!(
        toasts,
        [
            "Failed to load details. TF2Tools couldn't read the store. Restart TF2Tools and try again."
        ]
    );
    support::assert_plain(&toasts[0]);
    assert!(cx.update(|cx| d.read(cx).store_item().is_none()));
    assert_eq!(cx.update(|cx| d.read(cx).carousel().read(cx).len()), 0);
}

#[test]
fn each_social_kind_gets_its_v5_icon() {
    for (key, want) in [
        ("discord", "MessageCircle"),
        ("support", "Heart"),
        ("twitter", "ExternalLink"),
        ("steam_group", "ExternalLink"),
    ] {
        assert_eq!(format!("{:?}", social_icon(key)), want, "{key}");
    }
}

// v5's social buttons lead with a size-3.5 icon, gap-1.5 (6 px) before the label. All boxes
// come from one frame inside the dialog, so a late file listing that re-centres it cannot tear them.
#[gpui_kit::test]
fn curated_socials_lead_with_a_14_px_icon(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let repo = server.mount_curated("rayshud", support::hud_zip_bytes("rayshud"), Duration::ZERO);
    let json = r#"{"social":{"discord":"https://example.invalid/d","support":"https://example.invalid/s","twitter":"https://example.invalid/t"}}"#;
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        move |env| support::seed_curated(env, "rayshud", "rayshud", "raysfire", Some(&repo), json),
        |_, _| support::Blank,
    );
    let _d = detail(
        cx,
        win,
        item(
            StoreKind::CuratedHuds,
            StoreItemId::Curated("rayshud".into()),
            "rayshud",
            false,
        ),
        true,
    );
    support::wait_real(cx, "the socials", |cx| {
        support::present(cx, win, ids::store_detail_link("social:twitter"))
    });
    assert_eq!(
        support::label_of(cx, win, ids::store_detail_link("social:discord")).as_deref(),
        Some("Discord")
    );
    support::settle(cx, win);
    let boxes = cx
        .update_window(win, |_, w, _| {
            let dialog = w.within("dialog");
            ["discord", "support", "twitter"].map(|key| {
                let button = dialog
                    .try_find(ids::store_detail_link(&format!("social:{key}")))
                    .map(|e| e.bounds());
                let icon = dialog
                    .try_find(ids::store_detail_social_icon(key))
                    .map(|e| e.bounds());
                let label = dialog
                    .try_find(ids::store_detail_social_label(key))
                    .map(|e| e.bounds());
                (key, button, icon, label)
            })
        })
        .unwrap();
    for (key, button, icon, label) in boxes {
        let button = button.unwrap_or_else(|| panic!("{key}: the button"));
        let icon = icon.unwrap_or_else(|| panic!("{key}: the icon"));
        let label = label.unwrap_or_else(|| panic!("{key}: the label"));
        assert_eq!(
            (icon.size.width, icon.size.height),
            (px(14.), px(14.)),
            "{key}"
        );
        assert!(
            button.contains(&icon.center()),
            "{key}: {icon:?} in {button:?}"
        );
        assert!(
            icon.center().x < button.center().x,
            "{key}: the icon leads the label, {icon:?} in {button:?}"
        );
        assert_eq!(label.left() - icon.right(), px(6.), "{key}: v5's gap-1.5");
        // v5's sm button: 32 px high, 10 px either side once it holds an icon, label inside.
        assert_eq!(button.size.height, px(32.), "{key}: v5's h-8");
        assert_eq!(icon.left() - button.left(), px(10.), "{key}: v5's px-2.5");
        assert_eq!(
            button.right() - label.right(),
            px(10.),
            "{key}: v5's px-2.5"
        );
    }
}

// v5 caps a detail at 90% of the window and scrolls its body, so in a window shorter than
// the minimum the box fills that cap and the carousel keeps its 16:9 height.
#[gpui_kit::test]
fn a_short_window_scrolls_the_detail_instead_of_squashing_the_carousel(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let repo = server.mount_curated("rayshud", support::hud_zip_bytes("rayshud"), Duration::ZERO);
    let json = r#"{"flags":["minmode"],"traits":{"os":["linux"]},"resources":["banner","menu"]}"#;
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        move |env| support::seed_curated(env, "rayshud", "rayshud", "raysfire", Some(&repo), json),
        |_, _| support::Blank,
    );
    cx.simulate_window_resize(win, gpui_kit::size(px(1280.), px(420.)));
    let rayshud = StoreItemId::Curated("rayshud".into());
    detail(
        cx,
        win,
        item(StoreKind::CuratedHuds, rayshud, "rayshud", true),
        true,
    );
    support::wait_real(cx, "the archive", |cx| {
        support::present(cx, win, ids::store_file(0))
    });
    let b = support::dialog_box(cx, win);
    assert!((b.size.height - px(378.)).abs() <= px(1.), "box {b:?}");
    let image = support::bounds_of(cx, win, ids::CAROUSEL_IMAGE).unwrap();
    let want = image.size.width * (9. / 16.);
    assert!(
        (image.size.height - want).abs() <= px(1.),
        "carousel {image:?}"
    );
}

// The header stays while the files, carousel and body scroll beside a bar in the box padding,
// below the close X and clear of the Download buttons.
#[gpui_kit::test]
fn a_short_window_shows_a_bar_beside_the_detail_body(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let repo = server.mount_curated("rayshud", support::hud_zip_bytes("rayshud"), Duration::ZERO);
    let json = r#"{"flags":["minmode"],"traits":{"os":["linux"]},"resources":["banner","menu"]}"#;
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        move |env| support::seed_curated(env, "rayshud", "rayshud", "raysfire", Some(&repo), json),
        |_, _| support::Blank,
    );
    cx.simulate_window_resize(win, gpui_kit::size(px(1280.), px(420.)));
    let rayshud = StoreItemId::Curated("rayshud".into());
    detail(
        cx,
        win,
        item(StoreKind::CuratedHuds, rayshud, "rayshud", true),
        true,
    );
    support::wait_real(cx, "the archive", |cx| {
        support::present(cx, win, ids::store_file(0))
    });
    support::dialog_box(cx, win);
    let bar = ids::STORE_DETAIL_SCROLLBAR;
    assert_bar_beside(cx, win, ids::STORE_DETAIL_BODY, bar);
    assert_clear_of_bar(cx, win, ids::store_file(0), bar);
    let close = cx
        .update_window(win, |_, w, _| {
            w.within("dialog").try_find("close").map(|e| e.bounds())
        })
        .unwrap()
        .expect("the close X");
    let track = bounds(cx, win, bar);
    assert!(
        close.bottom() <= track.top(),
        "the X {close:?} sits over the bar {track:?}"
    );
    let name = bounds(cx, win, ids::STORE_DETAIL_NAME);
    assert_track_scrolls(cx, win, bar, ids::store_file(0));
    assert_eq!(
        bounds(cx, win, ids::STORE_DETAIL_NAME),
        name,
        "the header stays"
    );
}

#[gpui_kit::test]
fn update_mode_offers_every_file_even_for_an_owned_item(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let files = [
        ("flawhud.zip", support::hud_zip_bytes("flawhud")),
        ("flawhud-4k.zip", support::hud_zip_bytes("flawhud-4k")),
    ];
    server.mount_gb_files(7, &files, Duration::ZERO);
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| support::seed_gb_huds(env, &[(7, "FlawHUD")]),
        |_, _| support::Blank,
    );
    let picked = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let seen = std::rc::Rc::clone(&picked);
    let body = gamebanana_body(None)
        .with_update(move |file, _, _| seen.borrow_mut().push(file.file_name().to_owned()));
    cx.update_window(win, |_, window, cx| {
        open_detail(item(GB, gb(7), "FlawHUD", true), body, window, cx)
    })
    .unwrap();
    support::wait_real(cx, "the files", |cx| {
        support::present(cx, win, ids::store_file(1))
    });
    for i in 0..2 {
        assert_eq!(
            support::label_of(cx, win, ids::store_file(i)).as_deref(),
            Some("Update with this file")
        );
        assert!(!support::disabled_of(cx, win, ids::store_file(i)));
    }
    assert!(
        !support::present(cx, win, ids::STORE_DETAIL_BADGE),
        "update mode shows no In Library badge"
    );
    assert!(
        !support::present(cx, win, ids::STORE_DETAIL_SHOW),
        "update mode keeps the player in the picker"
    );
    support::click_id(cx, win, ids::store_file(1));
    assert_eq!(*picked.borrow(), ["flawhud-4k.zip"]);
    assert!(
        !support::present(cx, win, ids::STORE_DETAIL),
        "picking closes the detail"
    );
}

#[gpui_kit::test]
fn a_detail_without_a_tag_handler_keeps_its_tags_inert(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| {
            support::seed_gb_huds(env, &[(7, "FlawHUD")]);
            support::set_gb_tags(env, "store_huds_gb", 7, &["Dark"]);
        },
        |_, _| support::Blank,
    );
    detail(cx, win, item(GB, gb(7), "FlawHUD", false), false);
    support::wait_real(cx, "the detail's tags", |cx| {
        support::present(cx, win, ids::store_detail_tag("tags", 0))
    });
    support::click_id(cx, win, ids::store_detail_tag("tags", 0));
    support::settle(cx, win);
    let open = cx
        .update_window(win, |_, window, cx| window.has_active_dialog(cx))
        .unwrap();
    assert!(open, "an inert tag closed the detail");
}

const ARCHIVE: &str = "/repo/gonehud/archive/abc123.zip";

/// Curated GoneHUD starred with its archive on `server`; the store has synced without it.
fn seed_vanished(env: &support::Env, uri: &str) {
    let conn = rusqlite::Connection::open(env.data.db_path()).unwrap();
    conn.execute(
        "INSERT INTO store_favorites (kind, source, item_key, name, download_url, added_at)
         VALUES ('curated', 'curated', 'gonehud', 'GoneHUD', ?1, 1)",
        [format!("{uri}{ARCHIVE}")],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO store_cache_meta (key, value) VALUES ('curated_last_synced', 'x')",
        [],
    )
    .unwrap();
}

fn open_vanished(cx: &mut TestAppContext, win: AnyWindowHandle) -> Entity<StoreDetail> {
    // A reopen follows a close, as the player sees it; two open dialogs would share one id.
    cx.update_window(win, |_, window, cx| window.close_dialog(cx))
        .unwrap();
    support::settle(cx, win);
    let id = StoreItemId::Curated("gonehud".into());
    let d = detail(
        cx,
        win,
        item(StoreKind::CuratedHuds, id, "GoneHUD", false),
        true,
    );
    cx.update(|cx| d.update(cx, |d, cx| d.mark_vanished(cx)));
    d
}

fn wait_check(cx: &mut TestAppContext, d: &Entity<StoreDetail>, want: VanishedCheck) {
    support::wait_real(cx, "the check", |cx| {
        cx.update(|cx| d.read(cx).vanished_check() == Some(&want))
    });
}

fn archive_requests(server: &support::StoreServer) -> usize {
    server.requests_where(|p| p == ARCHIVE)
}

#[gpui_kit::test]
fn a_vanished_item_still_served_offers_its_download(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_curated("gonehud", support::hud_zip_bytes("gonehud"), Duration::ZERO);
    let uri = server.uri();
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| seed_vanished(env, &uri),
        |_, _| support::Blank,
    );
    let d = open_vanished(cx, win);
    wait_check(cx, &d, VanishedCheck::Available);
    support::wait_real(cx, "the files", |cx| {
        support::present(cx, win, ids::store_file(0))
    });
    assert!(!support::disabled_of(cx, win, ids::store_file(0)));
    assert_eq!(
        support::label_of(cx, win, ids::STORE_DETAIL_CHECK).as_deref(),
        Some(
            "No longer listed in the store, but still downloadable. Download it now to keep a copy."
        )
    );
    let again = open_vanished(cx, win);
    assert_eq!(
        cx.update(|cx| again.read(cx).vanished_check().copied()),
        Some(VanishedCheck::Available)
    );
    assert_eq!(
        archive_requests(&server),
        1,
        "the session cache answers the second open"
    );
}

#[gpui_kit::test]
fn a_vanished_item_gone_upstream_turns_download_off(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_status(ARCHIVE, 404);
    let uri = server.uri();
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| seed_vanished(env, &uri),
        |_, _| support::Blank,
    );
    let d = open_vanished(cx, win);
    wait_check(cx, &d, VanishedCheck::Unavailable);
    support::wait_real(cx, "the files", |cx| {
        support::present(cx, win, ids::store_file(0))
    });
    assert!(support::disabled_of(cx, win, ids::store_file(0)));
    assert_eq!(
        support::label_of(cx, win, ids::STORE_DETAIL_CHECK).as_deref(),
        Some("No longer available.")
    );
}

#[gpui_kit::test]
fn a_failed_check_offers_retry_and_asks_again(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_status(ARCHIVE, 500);
    let uri = server.uri();
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| seed_vanished(env, &uri),
        |_, _| support::Blank,
    );
    let d = open_vanished(cx, win);
    wait_check(cx, &d, VanishedCheck::Failed);
    assert_eq!(
        support::label_of(cx, win, ids::STORE_DETAIL_CHECK).as_deref(),
        Some("Couldn't check")
    );
    support::wait_real(cx, "the files", |cx| {
        support::present(cx, win, ids::store_file(0))
    });
    assert!(support::disabled_of(cx, win, ids::store_file(0)));
    let retry = ids::store_detail_retry_check(
        StoreKind::CuratedHuds,
        &StoreItemId::Curated("gonehud".into()),
    );
    support::click_id(cx, win, retry);
    support::wait_real(cx, "the second ask", |_| archive_requests(&server) == 2);
    wait_check(cx, &d, VanishedCheck::Failed);
}

#[gpui_kit::test]
fn a_failed_check_is_not_cached_so_a_reopen_asks_again(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_status(ARCHIVE, 500);
    let uri = server.uri();
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| seed_vanished(env, &uri),
        |_, _| support::Blank,
    );
    let first = open_vanished(cx, win);
    wait_check(cx, &first, VanishedCheck::Failed);
    assert_eq!(archive_requests(&server), 1);
    let again = open_vanished(cx, win);
    assert_ne!(
        cx.update(|cx| again.read(cx).vanished_check().copied()),
        Some(VanishedCheck::Failed),
        "a reopen starts a new check instead of showing the old failure"
    );
    support::wait_real(cx, "the reopen's ask", |_| archive_requests(&server) == 2);
    wait_check(cx, &again, VanishedCheck::Failed);
}

#[gpui_kit::test]
fn a_vanished_gamebanana_item_without_files_is_unavailable(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_gb_profile(
        7,
        serde_json::json!({"_idRow": 7, "_sName": "FlawHUD", "_aFiles": []}),
    );
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| crate::store_favorites::star_row(env, "huds_gb", "gb", "7", "FlawHUD"),
        |_, _| support::Blank,
    );
    let d = detail(cx, win, item(GB, gb(7), "FlawHUD", false), false);
    cx.update(|cx| d.update(cx, |d, cx| d.mark_vanished(cx)));
    wait_check(cx, &d, VanishedCheck::Unavailable);
}

#[gpui_kit::test]
fn a_second_mark_while_checking_asks_once(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_curated(
        "gonehud",
        support::hud_zip_bytes("gonehud"),
        Duration::from_millis(400),
    );
    let uri = server.uri();
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| seed_vanished(env, &uri),
        |_, _| support::Blank,
    );
    let d = open_vanished(cx, win);
    cx.update(|cx| d.update(cx, |d, cx| d.mark_vanished(cx)));
    wait_check(cx, &d, VanishedCheck::Available);
    assert_eq!(archive_requests(&server), 1, "the running check is reused");
}

#[gpui_kit::test]
fn a_blocked_vanished_item_refuses_a_download(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_status(ARCHIVE, 404);
    let uri = server.uri();
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| seed_vanished(env, &uri),
        |_, _| support::Blank,
    );
    let d = open_vanished(cx, win);
    wait_check(cx, &d, VanishedCheck::Unavailable);
    support::wait_real(cx, "the files", |cx| {
        support::present(cx, win, ids::store_file(0))
    });
    let started = cx.update(|cx| d.update(cx, |d, cx| d.download(0, cx)));
    assert!(!started, "a file the check found gone is not downloaded");
    let downloads = downloads(cx);
    assert!(!cx.update(|cx| downloads.read(cx).is_busy()));
}

// The detail's screenshots step on Left and Right as soon as it opens, wrapping like its buttons.
#[gpui_kit::test]
fn the_detail_carousel_steps_with_the_arrow_keys(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| support::seed_gb_huds(env, &[(7, "FlawHUD")]),
        |_, _| support::Blank,
    );
    let d = detail(cx, win, item(GB, gb(7), "FlawHUD", false), false);
    let carousel = cx.update(|cx| d.read(cx).carousel().clone());
    support::wait_real(cx, "the gallery", |cx| {
        cx.update(|cx| carousel.read(cx).len()) == 2
    });
    let index = |cx: &mut TestAppContext| cx.update(|cx| carousel.read(cx).index());
    support::press(cx, win, "right");
    assert_eq!(index(cx), 1);
    support::press(cx, win, "right");
    assert_eq!(index(cx), 0, "right from the last wraps to the first");
    support::press(cx, win, "left");
    assert_eq!(index(cx), 1);
    support::press(cx, win, "escape");
    assert!(
        !support::present(cx, win, ids::STORE_DETAIL),
        "Escape still closes it"
    );
}
