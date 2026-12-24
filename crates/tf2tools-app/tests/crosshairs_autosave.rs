//! The Crosshairs page saves into TF2 on its own: every board change applies in the
//! background, rapid changes coalesce, and without TF2 the change waits for the game.

use crate::support;

use std::path::PathBuf;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext};
use tf2tools_app::crosshair_sync::{CrosshairSync, SyncStatus};
use tf2tools_app::ids;
use tf2tools_app::loadout::BoardTarget;
use tf2tools_app::pages::crosshairs::CrosshairsPage;
use tf2tools_app::pages::profiles::probe::Tf2Probe;
use tf2tools_app::services::Tf2State;
use tf2tools_app::shell::route::Page;
use tf2tools_core::{CrosshairRef, Tf2Install, TfClass, WeaponSlot};

const REMOVED: &str = "Removed from TF2. The button or your next change puts them back";

fn found(env: &support::Env) -> Tf2State {
    Tf2State::Found(Tf2Install::from_path(&env.game).unwrap())
}

fn managed(env: &support::Env) -> PathBuf {
    env.game.join("tf/custom/tf2tools-crosshairs")
}

fn script(env: &support::Env, name: &str) -> PathBuf {
    managed(env).join("scripts").join(format!("{name}.txt"))
}

fn window(cx: &mut TestAppContext, env: &support::Env, state: Tf2State) -> support::ShellWindow {
    let s = support::shell_window(cx, env, state);
    cx.update(|cx| Tf2Probe::install(cx, || false));
    s
}

fn open(cx: &mut TestAppContext, s: &support::ShellWindow) -> Entity<CrosshairsPage> {
    support::click_id(cx, s.win, ids::nav(Page::Crosshairs));
    let page = cx
        .update(|cx| s.shell.read(cx).crosshairs_page())
        .expect("a Crosshairs page");
    support::wait_real(cx, "Crosshairs to load", |cx| {
        cx.update(|cx| page.read(cx).is_loaded())
    });
    support::settle(cx, s.win);
    page
}

fn sync(cx: &mut TestAppContext) -> Entity<CrosshairSync> {
    cx.update(|cx| CrosshairSync::global(cx))
        .expect("the apply queue")
}

/// Waits until `n` applies have finished and none runs.
fn wait_applied(cx: &mut TestAppContext, n: usize) {
    let sync = sync(cx);
    support::wait_real(cx, "the applies", |cx| {
        cx.update(|cx| {
            let sync = sync.read(cx);
            sync.finished() >= n && !sync.is_saving()
        })
    });
}

fn line(cx: &mut TestAppContext, s: &support::ShellWindow) -> Option<String> {
    support::label_of(cx, s.win, ids::CROSSHAIRS_WAITING)
}

fn select_first(cx: &mut TestAppContext, s: &support::ShellWindow) {
    let first = s.services.builtins.all()[0].name().to_owned();
    support::click_id(cx, s.win, ids::crosshair_builtin(&first));
}

#[gpui_kit::test]
fn there_is_no_install_button(cx: &mut TestAppContext) {
    let env = support::env();
    let s = window(cx, &env, found(&env));
    let _page = open(cx, &s);
    assert!(!support::present(cx, s.win, ids::CROSSHAIRS_INSTALL));
    assert_eq!(
        line(cx, &s).as_deref(),
        Some("TF2 is using its own crosshairs")
    );
}

#[gpui_kit::test]
fn a_cell_click_puts_its_weapons_in_tf2(cx: &mut TestAppContext) {
    let env = support::env();
    let s = window(cx, &env, found(&env));
    let _page = open(cx, &s);
    select_first(cx, &s);
    support::click_id(
        cx,
        s.win,
        ids::loadout_cell(TfClass::Scout, WeaponSlot::Primary),
    );
    wait_applied(cx, 1);
    for weapon in BoardTarget::Cell(TfClass::Scout, WeaponSlot::Primary).scripts() {
        assert!(script(&env, weapon).is_file(), "{weapon}");
    }
    support::wait_real(cx, "the line", |cx| {
        line(cx, &s).as_deref() == Some("In TF2")
    });
}

#[gpui_kit::test]
fn every_kind_of_change_applies(cx: &mut TestAppContext) {
    let env = support::env();
    let s = window(cx, &env, found(&env));
    let _page = open(cx, &s);
    select_first(cx, &s);
    let first = s.services.builtins.all()[0].name().to_owned();
    let mut applies = 0;
    let mut expect_apply = |cx: &mut TestAppContext, what: &str| {
        applies += 1;
        wait_applied(cx, applies);
        let queue = sync(cx);
        assert_eq!(cx.update(|cx| queue.read(cx).started()), applies, "{what}");
    };
    support::click_id(cx, s.win, ids::loadout_class(TfClass::Soldier));
    expect_apply(cx, "class");
    support::click_id(cx, s.win, ids::loadout_slot(WeaponSlot::Melee));
    expect_apply(cx, "slot");
    support::click_id(cx, s.win, ids::CROSSHAIRS_BOARD_EVERYTHING);
    expect_apply(cx, "everything");
    // Everything's Undo toast sits over the board's bottom-right cells, so it goes first.
    cx.update_window(s.win, |_, window, cx| {
        tf2tools_app::shell::toast::clear_toasts(window, cx)
    })
    .unwrap();
    for _ in 0..20 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(50));
    }
    support::settle(cx, s.win);
    cx.update_window(s.win, |_, w, cx| {
        w.drag_to(
            ids::crosshair_builtin(&first),
            ids::loadout_cell(TfClass::Spy, WeaponSlot::Melee),
            cx,
        )
    })
    .unwrap();
    expect_apply(cx, "drag");
    support::click_id(
        cx,
        s.win,
        ids::loadout_cell_menu(TfClass::Pyro, WeaponSlot::Primary),
    );
    let weapon = BoardTarget::Cell(TfClass::Pyro, WeaponSlot::Primary).scripts()[0];
    support::click_id(cx, s.win, ids::weapon_row(weapon));
    expect_apply(cx, "per weapon");
    support::click_id(cx, s.win, ids::CROSSHAIRS_DETAILS_RESET);
    expect_apply(cx, "reset");
}

#[gpui_kit::test]
fn rapid_changes_coalesce_into_one_rerun(cx: &mut TestAppContext) {
    let env = support::env();
    let s = window(cx, &env, found(&env));
    let _page = open(cx, &s);
    let sync = sync(cx);
    // Three asks before the first apply can finish: one runs, one rerun follows.
    cx.update(|cx| {
        sync.update(cx, |sync, cx| {
            sync.request(cx);
            sync.request(cx);
            sync.request(cx);
        })
    });
    wait_applied(cx, 2);
    support::settle(cx, s.win);
    assert_eq!(cx.update(|cx| sync.read(cx).started()), 2);
}

#[gpui_kit::test]
fn reset_takes_the_weapons_out_of_the_game(cx: &mut TestAppContext) {
    let env = support::env();
    let s = window(cx, &env, found(&env));
    let _page = open(cx, &s);
    select_first(cx, &s);
    support::click_id(
        cx,
        s.win,
        ids::loadout_cell(TfClass::Heavy, WeaponSlot::Primary),
    );
    wait_applied(cx, 1);
    support::click_id(
        cx,
        s.win,
        ids::loadout_cell(TfClass::Heavy, WeaponSlot::Melee),
    );
    wait_applied(cx, 2);
    let melee = BoardTarget::Cell(TfClass::Heavy, WeaponSlot::Melee).scripts();
    assert!(script(&env, melee[0]).is_file());

    support::click_id(
        cx,
        s.win,
        ids::loadout_cell_menu(TfClass::Heavy, WeaponSlot::Melee),
    );
    support::click_id(cx, s.win, ids::CROSSHAIRS_DETAILS_RESET);
    wait_applied(cx, 3);
    assert!(!script(&env, melee[0]).exists());
    let primary = BoardTarget::Cell(TfClass::Heavy, WeaponSlot::Primary).scripts();
    assert!(script(&env, primary[0]).is_file());

    // With nothing left on the board, the managed folder goes.
    support::click_id(
        cx,
        s.win,
        ids::loadout_cell_menu(TfClass::Heavy, WeaponSlot::Primary),
    );
    support::click_id(cx, s.win, ids::CROSSHAIRS_DETAILS_RESET);
    wait_applied(cx, 4);
    assert!(!managed(&env).exists());
}

#[gpui_kit::test]
fn without_tf2_a_change_saves_and_applies_once_tf2_is_found(cx: &mut TestAppContext) {
    let env = support::env();
    let s = window(cx, &env, Tf2State::Missing { saved: None });
    let _page = open(cx, &s);
    assert!(support::present(cx, s.win, ids::CROSSHAIRS_NO_TF2));
    select_first(cx, &s);
    support::click_id(
        cx,
        s.win,
        ids::loadout_cell(TfClass::Medic, WeaponSlot::Primary),
    );
    let medic = BoardTarget::Cell(TfClass::Medic, WeaponSlot::Primary).scripts();
    support::wait_real(cx, "the save", |_| {
        s.services.library.assignments().unwrap().len() == medic.len()
    });
    support::wait_real(cx, "the line", |cx| {
        line(cx, &s).as_deref() == Some("Saved. It goes into TF2 once TF2 is found")
    });
    assert!(!managed(&env).exists());

    cx.update(|cx| {
        s.tf2.update(cx, |tf2, cx| {
            *tf2 = found(&env);
            cx.notify();
        })
    });
    wait_applied(cx, 1);
    assert!(script(&env, medic[0]).is_file());
}

#[gpui_kit::test]
fn a_change_while_tf2_runs_says_when_it_takes_effect(cx: &mut TestAppContext) {
    let env = support::env();
    let s = window(cx, &env, found(&env));
    cx.update(|cx| Tf2Probe::install(cx, || true));
    let _page = open(cx, &s);
    select_first(cx, &s);
    support::click_id(
        cx,
        s.win,
        ids::loadout_cell(TfClass::Sniper, WeaponSlot::Primary),
    );
    wait_applied(cx, 1);
    support::wait_real(cx, "the line", |cx| {
        line(cx, &s).as_deref()
            == Some("Saved. TF2 is running, so it takes effect next time TF2 starts")
    });
}

#[gpui_kit::test]
fn skipped_weapons_show_in_the_line(cx: &mut TestAppContext) {
    let env = support::env();
    let s = window(cx, &env, found(&env));
    s.services
        .library
        .assign(
            "tf_weapon_bat",
            &tf2tools_core::CrosshairRef::Builtin("nope".into()),
        )
        .unwrap();
    let _page = open(cx, &s);
    select_first(cx, &s);
    support::click_id(
        cx,
        s.win,
        ids::loadout_cell(TfClass::Spy, WeaponSlot::Primary),
    );
    wait_applied(cx, 1);
    support::wait_real(cx, "the line", |cx| {
        line(cx, &s).as_deref() == Some("In TF2. Skipped 1: tf_weapon_bat (unknown builtin nope)")
    });
}

#[cfg(unix)]
#[gpui_kit::test]
fn a_failed_apply_toasts_once(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt as _;
    use tf2tools_app::crosshair_sync::SyncStatus;
    let env = support::env();
    let s = window(cx, &env, found(&env));
    let _page = open(cx, &s);
    let custom = env.game.join("tf/custom");
    std::fs::set_permissions(&custom, std::fs::Permissions::from_mode(0o555)).unwrap();
    // Root ignores the mode, so the apply could not fail; nothing to test then.
    if std::fs::write(custom.join("probe"), b"").is_ok() {
        std::fs::set_permissions(&custom, std::fs::Permissions::from_mode(0o755)).unwrap();
        return;
    }
    select_first(cx, &s);
    support::click_id(
        cx,
        s.win,
        ids::loadout_cell(TfClass::Scout, WeaponSlot::Melee),
    );
    wait_applied(cx, 1);
    std::fs::set_permissions(&custom, std::fs::Permissions::from_mode(0o755)).unwrap();
    support::wait_real(cx, "the toast", |cx| {
        support::present(cx, s.win, ids::TOAST)
    });
    let toast = support::label_of(cx, s.win, ids::TOAST).unwrap();
    assert!(
        toast.starts_with("Couldn't save your crosshairs to TF2"),
        "{toast}"
    );
    let queue = sync(cx);
    assert_eq!(
        cx.update(|cx| queue.read(cx).status().clone()),
        SyncStatus::Failed
    );
    // No retry loop: the failure ends the work.
    support::settle(cx, s.win);
    assert_eq!(cx.update(|cx| queue.read(cx).started()), 1);
}

#[gpui_kit::test]
fn remove_from_tf2_keeps_the_board_and_the_next_change_reapplies(cx: &mut TestAppContext) {
    let env = support::env();
    let s = window(cx, &env, found(&env));
    let _page = open(cx, &s);
    select_first(cx, &s);
    support::click_id(
        cx,
        s.win,
        ids::loadout_cell(TfClass::Scout, WeaponSlot::Primary),
    );
    wait_applied(cx, 1);
    assert!(managed(&env).exists());
    support::click_id(cx, s.win, ids::CROSSHAIRS_UNINSTALL);
    support::wait_real(cx, "the removal", |_| !managed(&env).exists());
    support::wait_real(cx, "the line", |cx| {
        line(cx, &s).as_deref() == Some(REMOVED)
    });
    assert!(!s.services.library.assignments().unwrap().is_empty());
    // The board keeps the choice, marked as not in TF2, and nothing is left to remove.
    let scout = ids::loadout_cell_not_in_tf2(TfClass::Scout, WeaponSlot::Primary);
    support::wait_real(cx, "the board to mark it", |cx| {
        support::present(cx, s.win, scout.clone())
    });
    assert_eq!(
        support::label_of(cx, s.win, scout).as_deref(),
        Some("Not in TF2")
    );
    assert!(!support::present(cx, s.win, ids::CROSSHAIRS_UNINSTALL));
    assert!(!support::disabled_of(cx, s.win, ids::CROSSHAIRS_PUT_BACK));
    support::click_id(
        cx,
        s.win,
        ids::loadout_cell(TfClass::Scout, WeaponSlot::Melee),
    );
    wait_applied(cx, 2);
    assert!(managed(&env).exists());
    support::wait_real(cx, "the marks to go", |cx| {
        !support::present(
            cx,
            s.win,
            ids::loadout_cell_not_in_tf2(TfClass::Scout, WeaponSlot::Primary),
        )
    });
    assert!(!support::disabled_of(cx, s.win, ids::CROSSHAIRS_UNINSTALL));
}

#[gpui_kit::test]
fn with_nothing_in_tf2_remove_is_disabled(cx: &mut TestAppContext) {
    let env = support::env();
    let s = window(cx, &env, found(&env));
    let _page = open(cx, &s);
    assert!(!support::present(cx, s.win, ids::CROSSHAIRS_BOARD_LEGEND));
    assert_eq!(
        line(cx, &s).as_deref(),
        Some("TF2 is using its own crosshairs")
    );
    assert!(support::disabled_of(cx, s.win, ids::CROSSHAIRS_UNINSTALL));
}

#[gpui_kit::test]
fn saved_choices_not_in_tf2_say_so_on_the_line_and_the_board(cx: &mut TestAppContext) {
    let env = support::env();
    let s = window(cx, &env, found(&env));
    let first = s.services.builtins.all()[0].name().to_owned();
    for weapon in BoardTarget::Cell(TfClass::Soldier, WeaponSlot::Primary).scripts() {
        s.services
            .library
            .assign(weapon, &CrosshairRef::Builtin(first.clone()))
            .unwrap();
    }
    let _page = open(cx, &s);
    assert_eq!(
        support::label_of(cx, s.win, ids::CROSSHAIRS_BOARD_LEGEND).as_deref(),
        Some("Not in TF2 yet. TF2 keeps what it had on these weapons until they're put in")
    );
    assert_eq!(
        line(cx, &s).as_deref(),
        Some("Not in TF2 yet. The button or your next change puts them in")
    );
    assert!(support::present(
        cx,
        s.win,
        ids::loadout_cell_not_in_tf2(TfClass::Soldier, WeaponSlot::Primary)
    ));
    assert!(!support::present(
        cx,
        s.win,
        ids::loadout_cell_not_in_tf2(TfClass::Scout, WeaponSlot::Primary)
    ));
    // They may have been removed before a restart, so the button is offered here too.
    assert!(!support::present(cx, s.win, ids::CROSSHAIRS_UNINSTALL));
    assert!(!support::disabled_of(cx, s.win, ids::CROSSHAIRS_PUT_BACK));
}

#[gpui_kit::test]
fn saved_choices_partly_in_tf2_say_some_and_remove_stays_on(cx: &mut TestAppContext) {
    let env = support::env();
    let s = window(cx, &env, found(&env));
    let first = s.services.builtins.all()[0].name().to_owned();
    let crosshair = CrosshairRef::Builtin(first);
    let tf2 = Tf2Install::from_path(&env.game).unwrap();
    s.services
        .library
        .assign_many(
            &BoardTarget::Cell(TfClass::Scout, WeaponSlot::Primary).scripts(),
            &crosshair,
        )
        .unwrap();
    s.services
        .library
        .apply_crosshairs(&tf2, &s.services.builtins)
        .unwrap();
    s.services
        .library
        .assign_many(
            &BoardTarget::Cell(TfClass::Soldier, WeaponSlot::Primary).scripts(),
            &crosshair,
        )
        .unwrap();
    let _page = open(cx, &s);
    assert_eq!(
        line(cx, &s).as_deref(),
        Some("Some weapons aren't in TF2 yet. Your next change puts them in")
    );
    assert!(!support::disabled_of(cx, s.win, ids::CROSSHAIRS_UNINSTALL));
}

#[test]
fn only_a_status_with_the_board_in_tf2_shows_a_check() {
    use gpui_kit::assets::IconName;
    assert_eq!(SyncStatus::InGame.icon(0), IconName::Check);
    assert_eq!(SyncStatus::InGameWhileRunning.icon(0), IconName::Check);
    assert_eq!(SyncStatus::Idle.icon(0), IconName::Check);
    for (status, waiting) in [
        (SyncStatus::Idle, 3),
        (SyncStatus::Removed, 0),
        (SyncStatus::Removed, 3),
        (SyncStatus::WaitingForTf2, 0),
    ] {
        assert_eq!(status.icon(waiting), IconName::CircleDashed, "{status:?}");
    }
    assert_eq!(SyncStatus::Saving.icon(0), IconName::Loader);
    assert_eq!(SyncStatus::Failed.icon(0), IconName::TriangleAlert);
}

/// Opens the page with the first builtin on Scout's primaries, in the game, then removes it.
fn removed(cx: &mut TestAppContext, env: &support::Env) -> support::ShellWindow {
    let s = window(cx, env, found(env));
    let first = s.services.builtins.all()[0].name().to_owned();
    s.services
        .library
        .assign_many(
            &BoardTarget::Cell(TfClass::Scout, WeaponSlot::Primary).scripts(),
            &CrosshairRef::Builtin(first),
        )
        .unwrap();
    s.services
        .library
        .apply_crosshairs(
            &Tf2Install::from_path(&env.game).unwrap(),
            &s.services.builtins,
        )
        .unwrap();
    let _page = open(cx, &s);
    support::click_id(cx, s.win, ids::CROSSHAIRS_UNINSTALL);
    support::wait_real(cx, "the put back button", |cx| {
        support::present(cx, s.win, ids::CROSSHAIRS_PUT_BACK)
            && !support::disabled_of(cx, s.win, ids::CROSSHAIRS_PUT_BACK)
    });
    assert!(!managed(env).exists(), "the removal left files behind");
    // The removal's own toast goes first, so the next one is the only one.
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(30));
    support::wait_real(cx, "the removal's toast to go", |cx| {
        !support::present(cx, s.win, ids::TOAST)
    });
    s
}

fn toasts(cx: &mut TestAppContext, s: &support::ShellWindow, text: &str) -> bool {
    support::label_of(cx, s.win, ids::TOAST).is_some_and(|t| t.starts_with(text))
}

#[gpui_kit::test]
fn put_back_installs_the_board_as_shown_and_says_so(cx: &mut TestAppContext) {
    let env = support::env();
    let s = removed(cx, &env);
    let before = s.services.library.assignments().unwrap();
    assert_eq!(line(cx, &s).as_deref(), Some(REMOVED));
    support::click_id(cx, s.win, ids::CROSSHAIRS_PUT_BACK);
    wait_applied(cx, 1);
    for weapon in BoardTarget::Cell(TfClass::Scout, WeaponSlot::Primary).scripts() {
        assert!(script(&env, weapon).is_file(), "{weapon}");
    }
    assert_eq!(s.services.library.assignments().unwrap(), before);
    support::wait_real(cx, "the toast", |cx| {
        toasts(cx, &s, "Crosshairs put back in TF2")
    });
    support::wait_real(cx, "Remove from TF2 to return", |cx| {
        support::present(cx, s.win, ids::CROSSHAIRS_UNINSTALL)
            && !support::disabled_of(cx, s.win, ids::CROSSHAIRS_UNINSTALL)
    });
    assert!(!support::present(cx, s.win, ids::CROSSHAIRS_PUT_BACK));
    assert_eq!(line(cx, &s).as_deref(), Some("In TF2"));
}

#[gpui_kit::test]
fn put_back_while_tf2_runs_says_when_it_takes_effect(cx: &mut TestAppContext) {
    let env = support::env();
    let s = removed(cx, &env);
    cx.update(|cx| Tf2Probe::install(cx, || true));
    support::click_id(cx, s.win, ids::CROSSHAIRS_PUT_BACK);
    support::wait_real(cx, "the toast", |cx| {
        support::label_of(cx, s.win, ids::TOAST).is_some_and(|t| {
            t.contains("Crosshairs put back in TF2") && t.contains("next time TF2 starts")
        })
    });
}

#[gpui_kit::test]
fn put_back_names_the_weapons_it_had_to_skip(cx: &mut TestAppContext) {
    let env = support::env();
    let s = removed(cx, &env);
    s.services
        .library
        .assign("tf_weapon_bat", &CrosshairRef::Builtin("nope".into()))
        .unwrap();
    support::click_id(cx, s.win, ids::CROSSHAIRS_PUT_BACK);
    support::wait_real(cx, "the toast", |cx| {
        support::label_of(cx, s.win, ids::TOAST).is_some_and(|t| {
            t.contains("Crosshairs put back in TF2") && t.contains("Skipped 1: tf_weapon_bat")
        })
    });
}

#[gpui_kit::test]
fn put_back_waits_for_tf2_to_be_found(cx: &mut TestAppContext) {
    let env = support::env();
    let s = removed(cx, &env);
    cx.update(|cx| {
        s.tf2.update(cx, |tf2, cx| {
            *tf2 = Tf2State::Missing { saved: None };
            cx.notify();
        })
    });
    support::settle(cx, s.win);
    assert!(support::disabled_of(cx, s.win, ids::CROSSHAIRS_PUT_BACK));
}

#[gpui_kit::test]
fn removing_leftovers_of_an_empty_board_offers_nothing_to_put_back(cx: &mut TestAppContext) {
    let env = support::env();
    let s = window(cx, &env, found(&env));
    let first = s.services.builtins.all()[0].name().to_owned();
    let library = &s.services.library;
    library
        .assign("tf_weapon_bat", &CrosshairRef::Builtin(first))
        .unwrap();
    library
        .apply_crosshairs(
            &Tf2Install::from_path(&env.game).unwrap(),
            &s.services.builtins,
        )
        .unwrap();
    library.unassign_many(&["tf_weapon_bat"]).unwrap();
    let _page = open(cx, &s);
    support::click_id(cx, s.win, ids::CROSSHAIRS_UNINSTALL);
    support::wait_real(cx, "the removal", |_| !managed(&env).exists());
    support::wait_real(cx, "the line", |cx| {
        line(cx, &s).as_deref() == Some("TF2 is using its own crosshairs")
    });
    assert!(!support::present(cx, s.win, ids::CROSSHAIRS_PUT_BACK));
    assert!(support::disabled_of(cx, s.win, ids::CROSSHAIRS_UNINSTALL));
}
