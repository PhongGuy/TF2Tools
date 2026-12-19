//! The store detail dialog's "Install to TF2" button for a HUD the library holds.

use crate::support;

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext};
use support::fonts::{FONTS, FakeFontHost, font_hud_zip_bytes};
use tf2tools_app::ids;
use tf2tools_app::library_events::LibraryEvents;
use tf2tools_app::pages::hud_store::bodies::{curated_body, gamebanana_body};
use tf2tools_app::services::Tf2State;
use tf2tools_app::store_detail::{DetailItem, StoreDetail, open_detail};
use tf2tools_app::store_download::StoreDownloads;
use tf2tools_core::{GbId, HudEntry, LibraryKind, Provenance, StoreItemId, StoreKind, Tf2Install};

const GB: StoreKind = StoreKind::GameBananaHuds;

fn tf2(env: &support::Env) -> Tf2Install {
    Tf2Install::from_path(&env.game).unwrap()
}

fn found(env: &support::Env) -> Tf2State {
    Tf2State::Found(tf2(env))
}

fn gb(id: u64) -> StoreItemId {
    StoreItemId::GameBanana(GbId::new(id))
}

/// A shell on `state` with the store pointed at a fake server that lists one file for
/// GameBanana HUDs 7 and 8, both seeded as store rows.
fn store_shell(
    cx: &mut TestAppContext,
    env: &support::Env,
    state: Tf2State,
    fonts: Option<Arc<FakeFontHost>>,
) -> (support::ShellWindow, support::StoreServer) {
    let s = match fonts {
        Some(host) => support::shell_window_fonts(cx, env, state, host),
        None => support::shell_window(cx, env, state),
    };
    let server = support::StoreServer::start();
    for id in [7, 8] {
        let files = [("hud.zip", support::hud_zip_bytes("storehud"))];
        server.mount_gb_files(id, &files, Duration::from_millis(600));
    }
    support::store_ready(cx, &server);
    support::seed_gb_huds(env, &[(7, "FlawHUD"), (8, "Other")]);
    (s, server)
}

/// Imports archive `bytes` as the library's copy of GameBanana HUD `gb_id`.
fn seed_bytes(
    s: &support::ShellWindow,
    env: &support::Env,
    bytes: Vec<u8>,
    gb_id: u64,
) -> HudEntry {
    let path = env.tmp.path().join(format!("gb-{gb_id}.zip"));
    std::fs::write(&path, bytes).unwrap();
    let provenance = Provenance::GameBanana {
        gb_id: GbId::new(gb_id),
        author: "vex".into(),
    };
    s.services.library.import_hud(&path, provenance).unwrap()
}

fn seed(s: &support::ShellWindow, env: &support::Env, name: &str, gb_id: u64) -> HudEntry {
    seed_bytes(s, env, support::hud_zip_bytes(name), gb_id)
}

/// Opens the detail of `kind`'s item `id` and waits for its library lookup to land.
fn open(
    cx: &mut TestAppContext,
    s: &support::ShellWindow,
    kind: StoreKind,
    id: StoreItemId,
    in_library: bool,
) -> Entity<StoreDetail> {
    let item = DetailItem {
        kind,
        id,
        name: "FlawHUD".into(),
        in_library,
    };
    let body = match kind {
        StoreKind::CuratedHuds => curated_body(None),
        _ => gamebanana_body(None),
    };
    let d = cx
        .update_window(s.win, |_, window, cx| open_detail(item, body, window, cx))
        .unwrap();
    support::wait_real(cx, "the library lookup", |cx| {
        cx.update(|cx| d.read(cx).hud_checked())
    });
    assert!(
        support::present(cx, s.win, ids::STORE_DETAIL),
        "opening an item should show the store detail dialog"
    );
    d
}

fn close(cx: &mut TestAppContext, s: &support::ShellWindow) {
    cx.update_window(s.win, |_, window, cx| window.close_dialog(cx))
        .unwrap();
    support::settle(cx, s.win);
}

fn installed(env: &support::Env, folder: &str) -> bool {
    env.game
        .join("tf/custom")
        .join(folder)
        .join("info.vdf")
        .is_file()
}

#[gpui_kit::test]
fn only_a_hud_in_the_library_offers_install_to_tf2(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _server) = store_shell(cx, &env, found(&env), None);
    seed(&s, &env, "flawhud", 7);
    let _d = open(cx, &s, GB, gb(7), true);
    assert_eq!(
        support::label_of(cx, s.win, ids::STORE_DETAIL_INSTALL).as_deref(),
        Some("Install to TF2")
    );
    assert!(!support::disabled_of(cx, s.win, ids::STORE_DETAIL_INSTALL));
    assert!(!support::present(cx, s.win, ids::STORE_DETAIL_IN_TF2));
    close(cx, &s);
    // A HUD the library does not hold.
    let _d = open(cx, &s, GB, gb(8), false);
    assert!(!support::present(cx, s.win, ids::STORE_DETAIL_INSTALL));
    assert!(!support::present(cx, s.win, ids::STORE_DETAIL_IN_TF2));
    close(cx, &s);
    // A sound and a crosshair sharing the library HUD's GameBanana id keep Show in library alone.
    for kind in [StoreKind::Sounds, StoreKind::Crosshairs] {
        let _d = open(cx, &s, kind, gb(7), true);
        assert!(
            support::present(cx, s.win, ids::STORE_DETAIL_SHOW),
            "{kind:?}"
        );
        assert!(
            !support::present(cx, s.win, ids::STORE_DETAIL_INSTALL),
            "{kind:?}"
        );
        assert!(
            !support::present(cx, s.win, ids::STORE_DETAIL_IN_TF2),
            "{kind:?}"
        );
        close(cx, &s);
    }
}

#[gpui_kit::test]
fn a_click_installs_the_hud_and_the_dialog_says_in_tf2(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _server) = store_shell(cx, &env, found(&env), None);
    seed(&s, &env, "flawhud", 7);
    let _d = open(cx, &s, GB, gb(7), true);
    support::click_id(cx, s.win, ids::STORE_DETAIL_INSTALL);
    support::wait_real(cx, "the In TF2 state", |cx| {
        support::present(cx, s.win, ids::STORE_DETAIL_IN_TF2)
    });
    assert!(installed(&env, "flawhud"));
    assert_eq!(
        support::label_of(cx, s.win, ids::STORE_DETAIL_IN_TF2).as_deref(),
        Some("In TF2")
    );
    assert!(!support::present(cx, s.win, ids::STORE_DETAIL_INSTALL));
    assert!(support::present(cx, s.win, ids::STORE_DETAIL));
    assert_eq!(
        support::toast_labels(cx, s.win),
        ["HUD installed. FlawHUD is now active"]
    );
}

#[gpui_kit::test]
fn a_hud_added_outside_tf2tools_is_asked_about_over_the_dialog(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _server) = store_shell(cx, &env, found(&env), None);
    seed(&s, &env, "flawhud", 7);
    let manual = env.game.join("tf/custom/manual");
    std::fs::create_dir_all(&manual).unwrap();
    std::fs::write(manual.join("info.vdf"), "\"manual\"\n{\n}\n").unwrap();
    let _d = open(cx, &s, GB, gb(7), true);
    support::click_id(cx, s.win, ids::STORE_DETAIL_INSTALL);
    support::wait_real(cx, "the question", |cx| {
        support::present(cx, s.win, ids::EXTERNAL_HUDS_DIALOG)
    });
    assert!(
        support::present(cx, s.win, ids::STORE_DETAIL),
        "the question stacks over the detail"
    );
    assert!(support::disabled_of(cx, s.win, ids::STORE_DETAIL_INSTALL));
    support::click_id(cx, s.win, ids::EXTERNAL_HUDS_CANCEL);
    support::wait_real(cx, "the button to come back", |cx| {
        !support::disabled_of(cx, s.win, ids::STORE_DETAIL_INSTALL)
    });
    assert!(!support::present(cx, s.win, ids::EXTERNAL_HUDS_DIALOG));
    assert!(support::present(cx, s.win, ids::STORE_DETAIL));
    assert!(!support::present(cx, s.win, ids::TOAST));
    assert!(installed(&env, "manual"));
    assert!(!installed(&env, "flawhud"));
    // The keyboard stays inside the detail dialog once the question is gone.
    support::press(cx, s.win, "escape");
    assert!(!support::present(cx, s.win, ids::STORE_DETAIL));
}

#[gpui_kit::test]
fn without_a_tf2_folder_the_click_toasts_and_the_dialog_stays(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _server) = store_shell(cx, &env, Tf2State::Missing { saved: None }, None);
    seed(&s, &env, "flawhud", 7);
    let _d = open(cx, &s, GB, gb(7), true);
    support::click_id(cx, s.win, ids::STORE_DETAIL_INSTALL);
    support::wait_real(cx, "the toast", |cx| {
        support::present(cx, s.win, ids::TOAST)
    });
    assert_eq!(
        support::label_of(cx, s.win, ids::TOAST).as_deref(),
        Some("TF2 not found. Set the TF2 folder in Settings, then try again.")
    );
    assert!(support::present(cx, s.win, ids::STORE_DETAIL));
    assert!(!support::disabled_of(cx, s.win, ids::STORE_DETAIL_INSTALL));
    assert!(!installed(&env, "flawhud"));
}

#[gpui_kit::test]
fn a_failed_install_toasts_and_leaves_the_button_clickable(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _server) = store_shell(cx, &env, found(&env), None);
    let hud = seed(&s, &env, "flawhud", 7);
    let _d = open(cx, &s, GB, gb(7), true);
    // Without its library folder the install fails before touching tf/custom.
    std::fs::remove_dir_all(
        env.data
            .library_dir(LibraryKind::Huds)
            .join(hud.folder_name()),
    )
    .unwrap();
    support::click_id(cx, s.win, ids::STORE_DETAIL_INSTALL);
    support::wait_real(cx, "the failure toast", |cx| {
        support::toast_labels(cx, s.win)
            .iter()
            .any(|t| t.starts_with("Failed to install HUD"))
    });
    support::wait_real(cx, "the button to come back", |cx| {
        support::present(cx, s.win, ids::STORE_DETAIL_INSTALL)
            && !support::disabled_of(cx, s.win, ids::STORE_DETAIL_INSTALL)
    });
    assert!(support::present(cx, s.win, ids::STORE_DETAIL));
    assert!(!support::present(cx, s.win, ids::STORE_DETAIL_IN_TF2));
}

#[gpui_kit::test]
fn a_successful_install_checks_the_huds_fonts(cx: &mut TestAppContext) {
    let env = support::env();
    let host = Arc::new(FakeFontHost::new(&[], &env.tmp.path().join("user-fonts")));
    let (s, _server) = store_shell(cx, &env, found(&env), Some(host));
    seed_bytes(&s, &env, font_hud_zip_bytes("fonthud", FONTS), 7);
    let _d = open(cx, &s, GB, gb(7), true);
    support::click_id(cx, s.win, ids::STORE_DETAIL_INSTALL);
    support::wait_real(cx, "the font dialog", |cx| {
        support::present(cx, s.win, ids::HUD_FONTS_DIALOG)
    });
    assert!(
        support::present(cx, s.win, ids::STORE_DETAIL),
        "the font dialog stacks over the detail"
    );
    support::click_id(cx, s.win, ids::HUD_FONTS_SKIP);
    assert!(support::present(cx, s.win, ids::STORE_DETAIL_IN_TF2));
}

#[gpui_kit::test]
fn the_dialog_follows_what_is_in_tf2(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _server) = store_shell(cx, &env, found(&env), None);
    let hud = seed(&s, &env, "flawhud", 7);
    s.services
        .library
        .install_hud(hud.id(), &tf2(&env))
        .unwrap();
    let _d = open(cx, &s, GB, gb(7), true);
    assert!(support::present(cx, s.win, ids::STORE_DETAIL_IN_TF2));
    assert!(support::disabled_of(cx, s.win, ids::STORE_DETAIL_IN_TF2));
    assert!(!support::present(cx, s.win, ids::STORE_DETAIL_INSTALL));
    // Removed from TF2 elsewhere, as the HUDs page announces it.
    s.services.library.uninstall_hud(&tf2(&env)).unwrap();
    cx.update(LibraryEvents::changed);
    support::wait_real(cx, "the button to come back", |cx| {
        support::present(cx, s.win, ids::STORE_DETAIL_INSTALL)
    });
    assert!(!support::present(cx, s.win, ids::STORE_DETAIL_IN_TF2));
    // Deleted from the library elsewhere: nothing is left to install.
    s.services.library.delete_hud(hud.id()).unwrap();
    cx.update(LibraryEvents::changed);
    support::wait_real(cx, "the button to go", |cx| {
        !support::present(cx, s.win, ids::STORE_DETAIL_INSTALL)
    });
}

#[gpui_kit::test]
fn the_dialog_follows_the_tf2_folder(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _server) = store_shell(cx, &env, Tf2State::Missing { saved: None }, None);
    let hud = seed(&s, &env, "flawhud", 7);
    s.services
        .library
        .install_hud(hud.id(), &tf2(&env))
        .unwrap();
    let _d = open(cx, &s, GB, gb(7), true);
    assert!(support::present(cx, s.win, ids::STORE_DETAIL_INSTALL));
    let state = found(&env);
    cx.update(|cx| {
        s.tf2.update(cx, |tf2, cx| {
            *tf2 = state;
            cx.notify();
        })
    });
    support::wait_real(cx, "the In TF2 state", |cx| {
        support::present(cx, s.win, ids::STORE_DETAIL_IN_TF2)
    });
}

// A curated HUD downloads again over its library copy, so its button has a download to wait for.
#[gpui_kit::test]
fn the_button_waits_while_the_item_downloads(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, server) = store_shell(cx, &env, found(&env), None);
    let archive = support::hud_zip_bytes("rayshud");
    let repo = server.mount_curated("rayshud", archive.clone(), Duration::from_millis(600));
    support::seed_curated(&env, "rayshud", "rayshud", "raysfire", Some(&repo), "{}");
    let path = env.tmp.path().join("rayshud.zip");
    std::fs::write(&path, archive).unwrap();
    let provenance = Provenance::Curated {
        hud_id: "rayshud".into(),
    };
    s.services.library.import_hud(&path, provenance).unwrap();
    let id = StoreItemId::Curated("rayshud".into());
    let _d = open(cx, &s, StoreKind::CuratedHuds, id.clone(), true);
    assert!(!support::disabled_of(cx, s.win, ids::STORE_DETAIL_INSTALL));
    support::wait_real(cx, "the archive", |cx| {
        support::present(cx, s.win, ids::store_file(0))
    });
    support::click_id(cx, s.win, ids::store_file(0));
    let downloads = cx.update(|cx| StoreDownloads::global(cx)).unwrap();
    assert!(
        cx.update(|cx| downloads
            .read(cx)
            .is_downloading(StoreKind::CuratedHuds, &id)),
        "the download did not start"
    );
    assert!(support::disabled_of(cx, s.win, ids::STORE_DETAIL_INSTALL));
    support::wait_real(cx, "the download to end", |cx| {
        cx.update(|cx| !downloads.read(cx).is_busy())
    });
    support::wait_real(cx, "the button to come back", |cx| {
        support::present(cx, s.win, ids::STORE_DETAIL_INSTALL)
            && !support::disabled_of(cx, s.win, ids::STORE_DETAIL_INSTALL)
    });
}

#[gpui_kit::test]
fn an_install_survives_closing_the_dialog(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _server) = store_shell(cx, &env, found(&env), None);
    seed(&s, &env, "flawhud", 7);
    let d = open(cx, &s, GB, gb(7), true);
    // Click and close in one update, so the dialog is gone when the install resumes.
    cx.update_window(s.win, |_, window, cx| {
        window.click(ids::STORE_DETAIL_INSTALL, cx);
        window.close_dialog(cx);
    })
    .unwrap();
    drop(d);
    support::wait_real(cx, "the install toast", |cx| {
        support::present(cx, s.win, ids::TOAST)
    });
    assert!(installed(&env, "flawhud"));
}
