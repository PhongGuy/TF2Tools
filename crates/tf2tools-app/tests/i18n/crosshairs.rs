//! The Crosshairs page's status row in every language, on the smallest window.

use gpui_kit::{TestAppContext, px, size};
use tf2tools_app::crosshair_sync::{CrosshairSync, SyncStatus};
use tf2tools_app::ids;
use tf2tools_app::loadout::BoardTarget;
use tf2tools_app::pages::profiles::probe::Tf2Probe;
use tf2tools_app::services::Tf2State;
use tf2tools_app::shell::route::Page;
use tf2tools_core::{CrosshairRef, Tf2Install, TfClass, WeaponSlot};

use crate::LocaleGuard;
use crate::support;

// The row holds its text and both buttons without overlap, and ends above what follows it.
fn assert_row_fits(cx: &mut TestAppContext, s: &support::ShellWindow, button: &str, what: &str) {
    support::settle(cx, s.win);
    let at = |cx: &mut TestAppContext, id: &str| {
        support::bounds_of(cx, s.win, id.to_owned())
            .unwrap_or_else(|| panic!("{what}: no {id} on the page"))
    };
    let page = support::bounds_of(cx, s.win, ids::page(Page::Crosshairs)).unwrap();
    let row = at(cx, ids::CROSSHAIRS_STATUS);
    let text = at(cx, ids::CROSSHAIRS_WAITING);
    let import = at(cx, ids::CROSSHAIRS_IMPORT);
    assert!(row.top() >= page.top(), "{what}: {row:?} leaves {page:?}");
    assert!(
        row.bottom() <= import.top(),
        "{what}: {row:?} runs into Import at {import:?}"
    );
    assert!(
        text.size.width >= px(200.),
        "{what}: the text is squeezed into {text:?}"
    );
    let buttons = [at(cx, ids::CROSSHAIRS_BOARD_RESET_ALL), at(cx, button)];
    for part in [text, buttons[0], buttons[1]] {
        assert!(
            part.top() >= row.top()
                && part.bottom() <= row.bottom()
                && part.left() >= row.left()
                && part.right() <= row.right(),
            "{what}: {part:?} leaves the row {row:?}"
        );
    }
    for button in buttons {
        assert!(
            !text.intersects(&button),
            "{what}: {text:?} runs into {button:?}"
        );
    }
    assert!(!buttons[0].intersects(&buttons[1]), "{what}: {buttons:?}");
}

fn request(cx: &mut TestAppContext, s: &support::ShellWindow, want: fn(&SyncStatus) -> bool) {
    let sync = cx.update(|cx| CrosshairSync::global(cx)).unwrap();
    cx.update(|cx| sync.update(cx, |sync, cx| sync.request(cx)));
    support::wait_real(cx, "the status", |cx| {
        cx.update(|cx| want(sync.read(cx).status()))
    });
    support::settle(cx, s.win);
}

fn the_status_row_keeps_clear_of_its_neighbours(cx: &mut TestAppContext, lang: &str) {
    let _guard = LocaleGuard::switch(lang);
    let env = support::env();
    let found = || Tf2State::Found(Tf2Install::from_path(&env.game).unwrap());
    let s = support::shell_window(cx, &env, found());
    cx.update(|cx| Tf2Probe::install(cx, || false));
    let library = &s.services.library;
    let first = s.services.builtins.all()[0].name().to_owned();
    let scripts = BoardTarget::Cell(TfClass::Scout, WeaponSlot::Primary).scripts();
    library
        .assign_many(&scripts, &CrosshairRef::Builtin(first))
        .unwrap();
    cx.simulate_window_resize(s.win, size(px(800.), px(600.)));
    support::click_id(cx, s.win, ids::nav(Page::Crosshairs));
    let page = cx
        .update(|cx| s.shell.read(cx).crosshairs_page())
        .expect("a Crosshairs page");
    support::wait_real(cx, "Crosshairs to load", |cx| {
        cx.update(|cx| page.read(cx).is_loaded())
    });
    let (remove, put_back) = (ids::CROSSHAIRS_UNINSTALL, ids::CROSSHAIRS_PUT_BACK);
    support::wait_real(cx, "Put back in TF2", |cx| {
        support::present(cx, s.win, put_back)
    });
    assert_row_fits(cx, &s, put_back, &format!("{lang}, not in TF2 yet"));

    let set_tf2 = |cx: &mut TestAppContext, state: Tf2State| {
        cx.update(|cx| {
            s.tf2.update(cx, |tf2, cx| {
                *tf2 = state;
                cx.notify();
            })
        });
        support::settle(cx, s.win);
    };
    set_tf2(cx, Tf2State::Missing { saved: None });
    request(cx, &s, |st| *st == SyncStatus::WaitingForTf2);
    assert_row_fits(cx, &s, remove, &format!("{lang}, TF2 not found"));

    cx.update(|cx| Tf2Probe::install(cx, || true));
    set_tf2(cx, found());
    request(cx, &s, |st| *st == SyncStatus::InGameWhileRunning);
    assert_row_fits(cx, &s, remove, &format!("{lang}, TF2 running"));

    // Three missing crosshairs make the longest line, a name per weapon.
    for weapon in ["tf_weapon_bat", "tf_weapon_bat_fish", "tf_weapon_bat_wood"] {
        library
            .assign(weapon, &CrosshairRef::Builtin("nope".into()))
            .unwrap();
    }
    request(cx, &s, |st| matches!(st, SyncStatus::Skipped(_)));
    assert_row_fits(cx, &s, remove, &format!("{lang}, skipped weapons"));

    support::wait_real(cx, "Remove from TF2 to be ready", |cx| {
        !support::disabled_of(cx, s.win, remove)
    });
    support::click_id(cx, s.win, remove);
    support::wait_real(cx, "Put back in TF2", |cx| {
        support::present(cx, s.win, put_back)
    });
    assert_row_fits(cx, &s, put_back, &format!("{lang}, removed"));
}

#[gpui_kit::test]
fn the_english_status_row_keeps_clear_of_its_neighbours(cx: &mut TestAppContext) {
    the_status_row_keeps_clear_of_its_neighbours(cx, "en");
}

#[gpui_kit::test]
fn the_german_status_row_keeps_clear_of_its_neighbours(cx: &mut TestAppContext) {
    the_status_row_keeps_clear_of_its_neighbours(cx, "de");
}

#[gpui_kit::test]
fn the_spanish_status_row_keeps_clear_of_its_neighbours(cx: &mut TestAppContext) {
    the_status_row_keeps_clear_of_its_neighbours(cx, "es");
}

#[gpui_kit::test]
fn the_french_status_row_keeps_clear_of_its_neighbours(cx: &mut TestAppContext) {
    the_status_row_keeps_clear_of_its_neighbours(cx, "fr");
}

#[gpui_kit::test]
fn the_portuguese_status_row_keeps_clear_of_its_neighbours(cx: &mut TestAppContext) {
    the_status_row_keeps_clear_of_its_neighbours(cx, "pt-BR");
}

#[gpui_kit::test]
fn the_russian_status_row_keeps_clear_of_its_neighbours(cx: &mut TestAppContext) {
    the_status_row_keeps_clear_of_its_neighbours(cx, "ru");
}

#[gpui_kit::test]
fn the_chinese_status_row_keeps_clear_of_its_neighbours(cx: &mut TestAppContext) {
    the_status_row_keeps_clear_of_its_neighbours(cx, "zh-CN");
}
