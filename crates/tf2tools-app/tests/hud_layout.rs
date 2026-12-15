//! The HUDs page, HUD Store and their dialogs hold still and read alike: shared detail layout,
//! source lines, no layout shifts, one scroll under open filters, and card pictures.

use crate::support;

use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, ScrollDelta, TestAppContext, point, px};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use tf2tools_app::ids;
use tf2tools_app::pages::hud_store::curated_tab::CuratedTab;
use tf2tools_app::pages::hud_store::{HudStorePage, HudStoreSource};
use tf2tools_app::pages::huds::HudsPage;
use tf2tools_app::picker::ScriptedPicker;
use tf2tools_app::remote_images::{ImageFetch, RemoteImages};
use tf2tools_app::services::Tf2State;
use tf2tools_app::shell::CONTENT_PADDING;
use tf2tools_app::shell::route::Page;
use tf2tools_core::{GbId, Provenance, StoreItemId, StoreKind, Tf2Install};

const CURATED: StoreKind = StoreKind::CuratedHuds;
const GB: StoreKind = StoreKind::GameBananaHuds;

fn cid(id: &str) -> StoreItemId {
    StoreItemId::Curated(id.into())
}

fn gb(id: u64) -> StoreItemId {
    StoreItemId::GameBanana(GbId::new(id))
}

fn found(env: &support::Env) -> Tf2State {
    Tf2State::Found(Tf2Install::from_path(&env.game).unwrap())
}

/// rayshud (released 2015-04-01, tagged, in the library) and budhud (served with `delay`) in
/// the curated store; ToonHUD (8, in the library) on GameBanana. The page opens on Curated.
fn store(
    cx: &mut TestAppContext,
    env: &support::Env,
    server: &support::StoreServer,
    delay: Duration,
) -> (AnyWindowHandle, Entity<HudStorePage>, Entity<CuratedTab>) {
    let bud_repo = server.mount_curated("budhud", support::hud_zip_bytes("budhud"), delay);
    server.mount_gb_files(
        8,
        &[("toonhud.zip", support::hud_zip_bytes("toonhud"))],
        Duration::ZERO,
    );
    let (win, page) = support::store_window(
        cx,
        env,
        server,
        move |env| {
            support::seed_curated(
                env,
                "budhud",
                "budhud",
                "Whisker",
                Some(&bud_repo),
                r#"{"flags":["menus"],"traits":{"os":["windows","linux","mac"]},"resources":["banner"]}"#,
            );
            support::seed_curated(
                env,
                "rayshud",
                "rayshud",
                "raysfire",
                None,
                r#"{"releaseDate":"2015-04-01","flags":["menus"],"tags":["minimal"],"traits":{"os":["windows","linux","mac"]}}"#,
            );
            support::seed_gb_huds(env, &[(8, "ToonHUD")]);
            let library = support::services(env, support::no_steam()).library;
            for (name, provenance) in [
                (
                    "rayshud",
                    Provenance::Curated {
                        hud_id: "rayshud".into(),
                    },
                ),
                (
                    "toonhud",
                    Provenance::GameBanana {
                        gb_id: GbId::new(8),
                        author: "vex".into(),
                    },
                ),
            ] {
                let archive = env.tmp.path().join(format!("{name}.zip"));
                std::fs::write(&archive, support::hud_zip_bytes(name)).unwrap();
                library.import_hud(&archive, provenance).unwrap();
            }
        },
        |w, cx| HudStorePage::showing(HudStoreSource::Curated, w, cx),
    );
    let tab = cx
        .update(|cx| page.read(cx).curated())
        .expect("the curated tab");
    support::wait_real(cx, "the curated list", |cx| {
        cx.update(|cx| tab.read(cx).is_loaded())
    });
    (win, page, tab)
}

fn show_gamebanana(cx: &mut TestAppContext, win: AnyWindowHandle, page: &Entity<HudStorePage>) {
    support::click_id(
        cx,
        win,
        ids::store_source_chip(Page::HudStore, "gamebanana"),
    );
    let tab = cx
        .update(|cx| page.read(cx).gamebanana())
        .expect("the GameBanana tab");
    support::wait_real(cx, "the GameBanana grid", |cx| {
        cx.update(|cx| tab.read(cx).grid().read(cx).is_loaded())
    });
    assert_eq!(
        cx.update(|cx| page.read(cx).source()),
        HudStoreSource::GameBanana,
        "the GameBanana tab shows"
    );
}

// Opens a card's detail and waits for its store row, which draws the author line.
fn open_detail(cx: &mut TestAppContext, win: AnyWindowHandle, card: gpui_kit::ElementId) {
    support::click_id(cx, win, card);
    support::wait_real(cx, "the detail's store row", |cx| {
        support::present(cx, win, ids::STORE_DETAIL_AUTHOR)
    });
}

#[gpui_kit::test]
fn the_gamebanana_tab_names_its_source_where_curated_does(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page, _) = store(cx, &env, &server, Duration::ZERO);
    let curated = support::bounds_of(cx, win, ids::HUD_STORE_CURATED_SOURCE).unwrap();
    show_gamebanana(cx, win, &page);
    assert_eq!(
        support::label_of(cx, win, ids::HUD_STORE_GAMEBANANA_SOURCE).as_deref(),
        Some("HUDs from GameBanana.")
    );
    let gamebanana = support::bounds_of(cx, win, ids::HUD_STORE_GAMEBANANA_SOURCE).unwrap();
    assert_eq!(gamebanana.origin, curated.origin);
}

// Both tabs open one detail layout: the same parts under the same ids, the same badge, and a
// date line worded the same way.
#[gpui_kit::test]
fn both_hud_tabs_share_one_detail_layout(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page, _) = store(cx, &env, &server, Duration::ZERO);
    let parts = [
        ids::STORE_DETAIL_NAME,
        ids::STORE_DETAIL_AUTHOR,
        ids::STORE_DETAIL_BADGE,
        ids::STORE_DETAIL_DATE,
    ];
    open_detail(cx, win, ids::store_card(CURATED, &cid("rayshud")));
    for part in parts {
        assert!(support::present(cx, win, part), "curated lacks {part}");
    }
    assert!(support::present(cx, win, ids::store_detail_tag("tags", 0)));
    assert_eq!(
        support::label_of(cx, win, ids::STORE_DETAIL_DATE).as_deref(),
        Some("Released Apr 1, 2015")
    );
    let curated_badge = support::label_of(cx, win, ids::STORE_DETAIL_BADGE);
    support::click_dialog_x(cx, win);

    show_gamebanana(cx, win, &page);
    open_detail(cx, win, ids::store_card(GB, &gb(8)));
    for part in parts {
        assert!(support::present(cx, win, part), "GameBanana lacks {part}");
    }
    assert!(support::present(cx, win, ids::store_detail_tag("tags", 0)));
    let date = support::label_of(cx, win, ids::STORE_DETAIL_DATE).unwrap();
    assert!(date.starts_with("Added "), "{date}");
    assert_eq!(
        support::label_of(cx, win, ids::STORE_DETAIL_BADGE),
        curated_badge
    );
}

#[gpui_kit::test]
fn clear_filters_never_moves_the_favorites_button(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, _, _) = store(cx, &env, &server, Duration::ZERO);
    let favorites = ids::store_favorites_filter(CURATED);
    // The OS preset is a filter, so Clear shows on the first load.
    assert!(support::present(cx, win, ids::STORE_FILTER_CLEAR));
    let with_clear = support::bounds_of(cx, win, favorites.clone()).unwrap();
    support::click_id(cx, win, ids::STORE_FILTER_CLEAR);
    assert!(!support::present(cx, win, ids::STORE_FILTER_CLEAR));
    assert_eq!(support::bounds_of(cx, win, favorites).unwrap(), with_clear);
}

#[gpui_kit::test]
fn download_progress_keeps_the_detail_still(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, _, _) = store(cx, &env, &server, Duration::from_secs(2));
    open_detail(cx, win, ids::store_card(CURATED, &cid("budhud")));
    support::wait_real(cx, "the file listing", |cx| {
        support::present(cx, win, ids::store_file(0))
    });
    let below = ids::store_detail_tag("flags", 0);
    let before = support::bounds_of(cx, win, below.clone()).unwrap();
    support::click_id(cx, win, ids::store_file(0));
    support::wait_real(cx, "the progress", |cx| {
        support::present(cx, win, ids::STORE_DETAIL_PROGRESS)
    });
    assert_eq!(support::bounds_of(cx, win, below).unwrap(), before);
    support::wait_real(cx, "the download to end", |cx| {
        !support::present(cx, win, ids::STORE_DETAIL_PROGRESS)
    });
}

// With the facet rows open, wheeling over the grid carries on into the page, so the last card
// ends up whole inside the page and the grid fills it.
#[gpui_kit::test]
fn with_more_filters_open_the_last_card_is_reachable(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (win, page) = support::store_window(
        cx,
        &env,
        &server,
        |env| {
            for ix in 0..14 {
                let id = format!("hud{ix:02}");
                support::seed_curated(
                    env,
                    &id,
                    &id,
                    "Someone",
                    None,
                    &format!(
                        r#"{{"flags":["menus","flag{ix}"],"tags":["tag{ix}"],"traits":{{"os":["windows","linux","mac"],"gamemode":["mode{ix}"],"res":["16/9"]}}}}"#
                    ),
                );
            }
        },
        |w, cx| HudStorePage::showing(HudStoreSource::Curated, w, cx),
    );
    let tab = cx.update(|cx| page.read(cx).curated()).unwrap();
    support::wait_real(cx, "the curated list", |cx| {
        cx.update(|cx| tab.read(cx).is_loaded())
    });
    support::click_id(cx, win, ids::STORE_FILTER_MORE);
    // The grid scrolls with the page, so one handle moves both; the wheel goes over
    // the page, since the grid block runs past the window.
    let outer = cx.update(|cx| page.read(cx).page_scroll());
    for _ in 0..400 {
        let before = outer.offset();
        cx.update_window(win, |_, w, cx| {
            w.scroll(
                ids::page(Page::HudStore),
                ScrollDelta::Lines(point(0., -3.)),
                cx,
            )
        })
        .unwrap();
        support::settle(cx, win);
        if outer.offset() == before {
            break;
        }
    }
    let last = cx.update(|cx| tab.read(cx).shown_ids()).pop().unwrap();
    let area = support::bounds_of(cx, win, ids::page(Page::HudStore)).unwrap();
    let card = support::bounds_of(cx, win, ids::store_card(CURATED, &cid(&last)))
        .expect("the last card is drawn");
    assert!(
        card.top() >= area.top() - px(1.) && card.bottom() <= area.bottom() + px(1.),
        "the last card {card:?} is cut off by the page {area:?}"
    );
    // The grid is no one-row slot inside the scrolled page: scrolled to its end, the page is
    // all grid (its top scrolled away, its foot at the padding), so the rows read as one list.
    let grid = support::bounds_of(cx, win, ids::STORE_GRID).unwrap();
    assert!(
        grid.top() <= area.top() + px(1.)
            && grid.bottom() >= area.bottom() - CONTENT_PADDING - px(1.),
        "the grid {grid:?} does not fill the page {area:?}"
    );
}

#[gpui_kit::test]
fn importing_keeps_the_search_box_still(cx: &mut TestAppContext) {
    let env = support::env();
    let picked = env.tmp.path().join("budhud.zip");
    std::fs::write(&picked, support::hud_zip_bytes("budhud")).unwrap();
    let (picker, release) = ScriptedPicker::held([picked]);
    let s =
        support::shell_window_with(cx, &env, found(&env), Arc::new(picker), support::no_steam());
    let _page = huds_page(cx, &s);
    let search = support::bounds_of(cx, s.win, ids::HUDS_SEARCH).unwrap();
    let add = support::bounds_of(cx, s.win, ids::HUDS_ADD).unwrap();
    support::click_id(cx, s.win, ids::HUDS_ADD);
    assert_eq!(
        support::bounds_of(cx, s.win, ids::HUDS_SEARCH).unwrap(),
        search
    );
    assert_eq!(support::bounds_of(cx, s.win, ids::HUDS_ADD).unwrap(), add);
    release.release();
    support::wait_real(cx, "the import", |cx| {
        support::present(cx, s.win, ids::hud_card("budhud"))
    });
}

fn huds_page(cx: &mut TestAppContext, s: &support::ShellWindow) -> Entity<HudsPage> {
    let page = cx
        .update(|cx| s.shell.read(cx).huds_page())
        .expect("a HUDs page");
    support::wait_real(cx, "HUDs to load", |cx| {
        cx.update(|cx| page.read(cx).is_loaded() && page.read(cx).is_idle())
    });
    support::settle(cx, s.win);
    page
}

fn revisit_huds(cx: &mut TestAppContext, s: &support::ShellWindow) -> Entity<HudsPage> {
    support::click_id(cx, s.win, ids::nav(Page::Settings));
    support::click_id(cx, s.win, ids::nav(Page::Huds));
    huds_page(cx, s)
}

/// Serves one PNG for every URL and logs what was asked.
fn fetch_log() -> (ImageFetch, Arc<Mutex<Vec<String>>>) {
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(RgbaImage::from_pixel(960, 540, Rgba([1, 2, 3, 255])))
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    let png = Arc::new(out.into_inner());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&asked);
    let fetch: ImageFetch = Arc::new(move |url: String| {
        log.lock().unwrap().push(url);
        let png = Arc::clone(&png);
        Box::pin(async move { Ok(png.to_vec()) })
    });
    (fetch, asked)
}

fn hud_zip(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(format!("{name}.zip"));
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file(format!("{name}/info.vdf"), options).unwrap();
    write!(zip, "\"{name}\"\n{{\n\t\"ui_version\"\t\"3\"\n}}\n").unwrap();
    zip.finish().unwrap();
    path
}

// A store HUD's card shows the store's full-size screenshot, not its small thumbnail.
#[gpui_kit::test]
fn a_library_card_shows_the_full_size_screenshot(cx: &mut TestAppContext) {
    const FULL: &str = "https://images.gamebanana.com/img/ss/mods/bud-a.jpg";
    const THUMB: &str = "https://images.gamebanana.com/img/ss/mods/100-90_bud-a.jpg";
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    cx.executor().allow_parking();
    let (fetch, asked) = fetch_log();
    let images = cx.update(|cx| RemoteImages::install(cx, fetch));
    rusqlite::Connection::open(env.data.db_path())
        .unwrap()
        .execute(
            "INSERT INTO store_huds_gb (gb_id, name, author, thumbnail_url, images_json, fetched_at)
             VALUES (7, 'budhud', 'Bud', ?1, ?2, 'x')",
            (THUMB, format!(r#"["{FULL}"]"#)),
        )
        .unwrap();
    s.services
        .library
        .import_hud(
            &hud_zip(env.tmp.path(), "budhud"),
            Provenance::GameBanana {
                gb_id: GbId::new(7),
                author: "Bud".into(),
            },
        )
        .unwrap();
    let _page = revisit_huds(cx, &s);
    support::wait_real(cx, "the screenshot", |cx| {
        cx.update(|cx| images.read(cx).stats().decodes == 1)
    });
    assert_eq!(asked.lock().unwrap().clone(), [FULL.to_owned()]);
}

// A HUD Maker copy has no picture of its own; beside a store HUD its card keeps the picture
// area, with a placeholder in it.
#[gpui_kit::test]
fn a_maker_copy_card_shows_a_placeholder_picture(cx: &mut TestAppContext) {
    let env = support::env();
    support::seed_stock_game(&env.game);
    let s = support::shell_window(cx, &env, found(&env));
    let base = support::hud_copies::import_stock_hud(
        &s.services,
        env.tmp.path(),
        "rayshud",
        &[],
        Provenance::Curated {
            hud_id: "rayshud".into(),
        },
    );
    let copy = s.services.library.copy_hud(base.id()).unwrap();
    let _page = revisit_huds(cx, &s);
    let folder = copy.folder_name();
    support::wait_real(cx, "the copy's card", |cx| {
        support::present(cx, s.win, ids::hud_copy_of(folder))
    });
    assert!(support::present(cx, s.win, ids::hud_shot(folder)));
    assert!(support::present(
        cx,
        s.win,
        ids::hud_shot_placeholder(folder)
    ));
    let (copy_card, base_card) = (
        support::bounds_of(cx, s.win, ids::hud_shot(folder)).unwrap(),
        support::bounds_of(cx, s.win, ids::hud_shot(base.folder_name())).unwrap(),
    );
    assert_eq!(copy_card.size, base_card.size);
}

// A card's page link matches its neighbours' size, and every source badge sits the same way.
#[gpui_kit::test]
fn card_buttons_and_badges_line_up(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    for (name, provenance) in [
        (
            "budhud",
            Provenance::GameBanana {
                gb_id: GbId::new(7),
                author: "Bud".into(),
            },
        ),
        ("myhud", Provenance::Local),
    ] {
        s.services
            .library
            .import_hud(&hud_zip(env.tmp.path(), name), provenance)
            .unwrap();
    }
    let _page = revisit_huds(cx, &s);
    let visit = support::bounds_of(cx, s.win, ids::hud_visit("budhud")).unwrap();
    let profile = support::bounds_of(cx, s.win, ids::hud_add_to_profile("budhud")).unwrap();
    assert_eq!(visit.size, profile.size);
    let mut badge = |folder: &str| {
        let card = support::bounds_of(cx, s.win, ids::hud_card(folder)).unwrap();
        let badge = support::bounds_of(cx, s.win, ids::hud_badge(folder)).unwrap();
        (
            badge.top() - card.top(),
            badge.size.height,
            card.right() - badge.right(),
        )
    };
    assert_eq!(badge("budhud"), badge("myhud"));
}
