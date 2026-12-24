use crate::support;
use crate::support::Opened as _;

use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use gpui_kit::{AppContext as _, Entity, TestAppContext};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use tf2tools_app::ids;
use tf2tools_app::pages::huds::HudsPage;
use tf2tools_app::remote_images::{ImageFetch, RemoteImages};
use tf2tools_app::services::{Services, Tf2State, install_tf2_state};
use tf2tools_app::shell::Shell;
use tf2tools_app::shell::route::Page;
use tf2tools_core::{GbId, HudEntry, Provenance, Tf2Install};

const RAYS: &str =
    "https://raw.githubusercontent.com/mastercomfig/hud-db/main/hud-resources/rayshud/r1.webp";
const BUD: &str = "https://images.gamebanana.com/img/ss/mods/100-90_bud.jpg";

fn found(env: &support::Env) -> Tf2State {
    Tf2State::Found(Tf2Install::from_path(&env.game).unwrap())
}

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

fn seed(services: &Services, env: &support::Env, name: &str, provenance: Provenance) -> HudEntry {
    services
        .library
        .import_hud(&hud_zip(env.tmp.path(), name), provenance)
        .unwrap()
}

fn store_rows(env: &support::Env) {
    rusqlite::Connection::open(env.data.db_path())
        .unwrap()
        .execute_batch(&format!(
            "INSERT INTO store_huds (hud_id, name, author, repo, hash, data_json, fetched_at)
                 VALUES ('rayshud', 'rayshud', 'raysfire', NULL, NULL, '{{\"resources\":[\"r1\",\"r2\"]}}', 'x');
             INSERT INTO store_huds_gb (gb_id, name, author, thumbnail_url, fetched_at)
                 VALUES (7, 'budhud', 'Bud', '{BUD}', 'x');"
        ))
        .unwrap();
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

/// Leaves for Settings and comes back, which builds a fresh page that has loaded.
fn revisit(cx: &mut TestAppContext, s: &support::ShellWindow) -> Entity<HudsPage> {
    support::click_id(cx, s.win, ids::nav(Page::Settings));
    support::click_id(cx, s.win, ids::nav(Page::Huds));
    let page = cx
        .update(|cx| s.shell.read(cx).huds_page())
        .expect("a HUDs page");
    support::wait_real(cx, "HUDs to load", |cx| {
        cx.update(|cx| page.read(cx).is_loaded())
    });
    support::settle(cx, s.win);
    page
}

#[gpui_kit::test]
fn store_hud_cards_show_their_screenshots(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    cx.executor().allow_parking();
    let (fetch, asked) = fetch_log();
    let images = cx.update(|cx| RemoteImages::install(cx, fetch));
    store_rows(&env);
    seed(
        &s.services,
        &env,
        "rayshud",
        Provenance::Curated {
            hud_id: "rayshud".into(),
        },
    );
    seed(
        &s.services,
        &env,
        "budhud",
        Provenance::GameBanana {
            gb_id: GbId::new(7),
            author: "Bud".into(),
        },
    );
    let _page = revisit(cx, &s);
    support::wait_real(cx, "two screenshots", |cx| {
        cx.update(|cx| images.read(cx).stats().decodes == 2)
    });
    let mut asked_for = asked.lock().unwrap().clone();
    asked_for.sort();
    let mut expected = vec![RAYS.to_owned(), BUD.to_owned()];
    expected.sort();
    assert_eq!(asked_for, expected);
    assert!(support::present(cx, s.win, ids::hud_image("rayshud")));
    assert!(support::present(cx, s.win, ids::hud_image("budhud")));
    let card = support::bounds_of(cx, s.win, ids::hud_card("rayshud")).unwrap();
    let expected = (card.size.width * (9. / 16.)).floor() + gpui_kit::px(136.);
    assert!(
        (card.size.height - expected).abs() <= gpui_kit::px(1.),
        "{card:?}"
    );
}

// The card never clips to its rounded border, so the picture's own top corners follow it.
#[gpui_kit::test]
fn a_cards_picture_follows_its_rounded_top_corners(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    cx.executor().allow_parking();
    let (fetch, _) = fetch_log();
    cx.update(|cx| RemoteImages::install(cx, fetch));
    store_rows(&env);
    let curated = Provenance::Curated {
        hud_id: "rayshud".into(),
    };
    seed(&s.services, &env, "rayshud", curated);
    let _page = revisit(cx, &s);
    let shot = support::bounds_of(cx, s.win, ids::hud_shot("rayshud")).unwrap();
    let (radius, corners) = cx
        .update_window(s.win, |_, w, cx| {
            let scale = w.scale_factor();
            let near = |a: f32, b: gpui_kit::Pixels| (a - f32::from(b) * scale).abs() <= 0.5;
            let corners: Vec<[f32; 4]> = w
                .painted_quads()
                .iter()
                .filter(|q| {
                    near(q.bounds.origin.x.0, shot.origin.x)
                        && near(q.bounds.origin.y.0, shot.origin.y)
                        && near(q.bounds.size.width.0, shot.size.width)
                        && near(q.bounds.size.height.0, shot.size.height)
                })
                .map(|q| {
                    let c = &q.corner_radii;
                    [c.top_left, c.top_right, c.bottom_left, c.bottom_right].map(|r| r.0 / scale)
                })
                .collect();
            let radius = gpui_kit::component::Theme::global(cx).radius_lg;
            (f32::from(radius) - 1., corners)
        })
        .unwrap();
    // The scene paints a rounded fill in same-bounds pieces, and only the corner ones are round.
    assert!(
        corners.contains(&[radius, radius, 0., 0.]),
        "the picture's corners are {corners:?}"
    );
}

#[gpui_kit::test]
fn a_store_hud_without_a_store_row_and_a_local_hud_fetch_nothing(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    cx.executor().allow_parking();
    let (fetch, asked) = fetch_log();
    cx.update(|cx| RemoteImages::install(cx, fetch));
    seed(
        &s.services,
        &env,
        "flawhud",
        Provenance::Curated {
            hud_id: "flawhud".into(),
        },
    );
    seed(&s.services, &env, "mine", Provenance::Local);
    let _page = revisit(cx, &s);
    support::settle(cx, s.win);
    assert!(asked.lock().unwrap().is_empty());
    assert!(!support::present(cx, s.win, ids::hud_image("flawhud")));
    assert!(support::present(cx, s.win, ids::hud_card("flawhud")));
}

// Startup hands the shell its HUD list while TF2 is still being detected, so the page skips
// the load and must resolve its screenshot URLs on its own.
#[gpui_kit::test]
fn a_preloaded_library_shows_screenshots_before_tf2_is_found(cx: &mut TestAppContext) {
    let env = support::env();
    support::init(cx);
    let services = support::services(&env, support::no_steam());
    support::install_services(cx, services.clone());
    cx.executor().allow_parking();
    let (fetch, asked) = fetch_log();
    let images = cx.update(|cx| RemoteImages::install(cx, fetch));
    store_rows(&env);
    let huds = vec![
        seed(
            &services,
            &env,
            "rayshud",
            Provenance::Curated {
                hud_id: "rayshud".into(),
            },
        ),
        seed(
            &services,
            &env,
            "budhud",
            Provenance::GameBanana {
                gb_id: GbId::new(7),
                author: "Bud".into(),
            },
        ),
    ];
    cx.update(|cx| install_tf2_state(cx, Tf2State::Detecting));
    let (win, shell) = cx
        .update(|cx| {
            gpui_kit::open_window(support::window_options(), cx, |window, cx| {
                cx.new(|cx| Shell::with_huds(false, Some(huds), window, cx))
            })
        })
        .opened(cx)
        .unwrap();
    support::wait_real(cx, "two screenshots", |cx| {
        support::settle(cx, win);
        cx.update(|cx| images.read(cx).stats().decodes == 2)
    });
    let page = cx
        .update(|cx| shell.read(cx).huds_page())
        .expect("a HUDs page");
    assert!(cx.update(|cx| page.read(cx).is_loaded()));
    let mut asked_for = asked.lock().unwrap().clone();
    asked_for.sort();
    let mut expected = vec![RAYS.to_owned(), BUD.to_owned()];
    expected.sort();
    assert_eq!(asked_for, expected);
    assert!(support::present(cx, win, ids::hud_image("rayshud")));
    assert!(support::present(cx, win, ids::hud_image("budhud")));
}

#[gpui_kit::test]
fn an_old_page_released_late_keeps_the_new_pages_wants(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    cx.executor().allow_parking();
    let (fetch, _asked) = fetch_log();
    let images = cx.update(|cx| RemoteImages::install(cx, fetch));
    store_rows(&env);
    seed(
        &s.services,
        &env,
        "rayshud",
        Provenance::Curated {
            hud_id: "rayshud".into(),
        },
    );
    let old = revisit(cx, &s);
    support::wait_real(cx, "the first page's want", |cx| {
        cx.update(|cx| images.read(cx).viewers() == 1)
    });
    // The shell has moved on, but a handle keeps the old page alive past the new one's want.
    let new = revisit(cx, &s);
    assert_ne!(old.entity_id(), new.entity_id());
    support::wait_real(cx, "both pages' wants", |cx| {
        cx.update(|cx| images.read(cx).viewers() == 2)
    });
    drop(old);
    support::settle(cx, s.win);
    assert_eq!(cx.update(|cx| images.read(cx).viewers()), 1);
}

/// A HUD archive like `hud_zip`'s that also ships a widescreen menu background.
fn hud_zip_with_background(dir: &Path, name: &str) -> PathBuf {
    let pixels = [200u8, 30, 30, 255].repeat(64 * 32);
    let texture = tf2tools_core::RgbaImage::from_pixels(64, 32, pixels).unwrap();
    let path = dir.join(format!("{name}.zip"));
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file(format!("{name}/info.vdf"), options).unwrap();
    write!(zip, "\"{name}\"\n{{\n}}\n").unwrap();
    zip.start_file(
        format!("{name}/materials/console/background_upward_widescreen.vtf"),
        options,
    )
    .unwrap();
    zip.write_all(&tf2tools_core::rgba_to_vtf(&texture).unwrap())
        .unwrap();
    zip.finish().unwrap();
    path
}

#[gpui_kit::test]
fn a_local_hud_with_a_menu_background_shows_its_own_picture(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    cx.executor().allow_parking();
    let (fetch, asked) = fetch_log();
    let images = cx.update(|cx| RemoteImages::install(cx, fetch));
    let archive = hud_zip_with_background(env.tmp.path(), "mine");
    let hud = s
        .services
        .library
        .import_hud(&archive, Provenance::Local)
        .unwrap();
    assert!(hud.has_thumbnail());
    seed(&s.services, &env, "plain", Provenance::Local);
    let _page = revisit(cx, &s);
    support::wait_real(cx, "the local picture", |cx| {
        cx.update(|cx| images.read(cx).stats().decodes == 1)
    });
    support::settle(cx, s.win);
    // The picture is read from disk, never asked of the image hosts.
    assert!(asked.lock().unwrap().is_empty());
    assert!(support::present(cx, s.win, ids::hud_image("mine")));
    assert!(!support::present(cx, s.win, ids::hud_image("plain")));
    // Beside a pictured card, a HUD with no picture keeps the area, with the placeholder in it.
    assert!(support::present(
        cx,
        s.win,
        ids::hud_shot_placeholder("plain")
    ));
    // With no store HUD shown, the row still makes room for the 16:9 picture.
    let card = support::bounds_of(cx, s.win, ids::hud_card("mine")).unwrap();
    let expected = (card.size.width * (9. / 16.)).floor() + gpui_kit::px(136.);
    assert!(
        (card.size.height - expected).abs() <= gpui_kit::px(1.),
        "{card:?}"
    );
}

#[gpui_kit::test]
fn a_library_from_before_pictures_gets_them_made_in_the_background(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    cx.executor().allow_parking();
    let (fetch, _asked) = fetch_log();
    let images = cx.update(|cx| RemoteImages::install(cx, fetch));
    let archive = hud_zip_with_background(env.tmp.path(), "older");
    let hud = s
        .services
        .library
        .import_hud(&archive, Provenance::Local)
        .unwrap();
    // As a library from before pictures: no file and the flag clear.
    let path = s.services.library.hud_thumbnail(&hud).unwrap();
    std::fs::remove_file(path).unwrap();
    rusqlite::Connection::open(env.data.db_path())
        .unwrap()
        .execute("UPDATE library_huds SET has_thumbnail = 0", [])
        .unwrap();
    let _page = revisit(cx, &s);
    assert!(!support::present(cx, s.win, ids::hud_image("older")));

    cx.update(tf2tools_app::pages::huds::make_missing_thumbnails);
    support::wait_real(cx, "the made picture", |cx| {
        support::settle(cx, s.win);
        cx.update(|cx| images.read(cx).stats().decodes == 1)
    });
    support::settle(cx, s.win);
    assert!(support::present(cx, s.win, ids::hud_image("older")));
}
