use crate::support;

use std::time::Duration;

use gpui_kit::{AppContext as _, Entity, TestAppContext};
use tf2tools_app::ids;
use tf2tools_app::pages::crosshair_store::CrosshairStorePage;
use tf2tools_app::services::Services;
use tf2tools_app::store_pack::{PackDialog, PackFlavour, PackState, PackTarget, open_pack_dialog};
use tf2tools_app::tokio_bridge;
use tf2tools_core::{GbId, RgbaImage, StoreItemId, StoreKind, rgba_to_vtf};

fn vtf() -> Vec<u8> {
    rgba_to_vtf(&RgbaImage::from_pixels(16, 16, vec![255; 16 * 16 * 4]).unwrap()).unwrap()
}

/// A Crosshair Store window over crosshair 7, whose only file holds a.vtf and a garbled b.vtf,
/// with the pack dialog open on it.
fn opened(
    cx: &mut TestAppContext,
) -> (
    gpui_kit::AnyWindowHandle,
    Entity<PackDialog>,
    support::Env,
    support::StoreServer,
) {
    let env = support::env();
    let server = support::StoreServer::start();
    let body = support::zip_of(&[
        ("x/a.vtf", vtf().as_slice()),
        ("x/b.vtf", b"VTF\0garbage".as_slice()),
    ]);
    server.mount_gb_files(7, &[("pack.zip", body)], Duration::ZERO);
    let (win, _page) = support::store_window(
        cx,
        &env,
        &server,
        |env| support::seed_crosshairs(env, [7], 0, false),
        CrosshairStorePage::new,
    );
    let store = cx.update(|cx| cx.global::<Services>().store.clone());
    let rt = cx.update(|cx| tokio_bridge::handle(cx));
    let file = rt
        .block_on(store.item_files(
            StoreKind::Crosshairs,
            &StoreItemId::GameBanana(GbId::new(7)),
        ))
        .unwrap()
        .remove(0);
    let target = PackTarget {
        gb: GbId::new(7),
        name: "Cross 7".into(),
        file_index: 0,
        file,
    };
    let dialog = cx
        .update_window(win, |_, window, cx| {
            open_pack_dialog(target, PackFlavour::Crosshairs, window, cx)
        })
        .unwrap();
    (win, dialog, env, server)
}

#[gpui_kit::test]
fn crosshair_rows_show_a_thumbnail_or_placeholder_and_no_play_button(cx: &mut TestAppContext) {
    let (win, dialog, _env, _server) = opened(cx);
    support::wait_real(cx, "the pack to open", |cx| {
        cx.update(|cx| matches!(dialog.read(cx).state(), PackState::Ready))
    });
    support::wait_real(cx, "the rows", |cx| {
        support::present(cx, win, ids::store_pack_check(1))
    });
    assert!(support::present(cx, win, ids::store_pack_thumb(0)));
    assert!(
        support::present(cx, win, ids::store_pack_thumb(1)),
        "a placeholder keeps the row's shape"
    );
    assert!(!support::present(cx, win, ids::store_pack_play(0)));
    assert_eq!(
        support::label_of(cx, win, ids::STORE_PACK_TITLE).as_deref(),
        Some("Choose crosshairs")
    );
}
