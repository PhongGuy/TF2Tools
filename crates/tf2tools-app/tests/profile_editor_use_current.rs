//! The editor's Use current buttons: each fills its own slot from what is installed now, says
//! why when it cannot, and never writes the game.

use crate::support;

use gpui_kit::{Entity, TestAppContext};
use support::graphics::found;
use support::profiles::{PYRO, addon, edit, game_files, low_fps60, page, seed};
use tf2tools_app::ids;
use tf2tools_app::pages::profiles::draft_editor::ProfileDraftEditor;
use tf2tools_app::pages::profiles::editor_model::{Mode, SlotKind};
use tf2tools_core::{CrosshairRef, DraftCrosshair, DraftItem, ProfileDraft, SlotMode};

fn modes(cx: &mut TestAppContext, e: &Entity<ProfileDraftEditor>) -> [Mode; 5] {
    cx.update(|cx| SlotKind::ALL.map(|slot| e.read(cx).draft().mode(slot)))
}

// Installs rayshud, Ding and Bell and builtin 0 on the scattergun through a profile Apply.
fn install_base(s: &support::ShellWindow, env: &support::Env, seeded: &support::profiles::Seeded) {
    let lib = &s.services.library;
    let builtin = CrosshairRef::Builtin(s.services.builtins.all()[0].name().to_owned());
    let base = lib
        .create_profile(
            &ProfileDraft::new("Base")
                .with_hud(SlotMode::Set(DraftItem::Pick(seeded.rayshud.id().clone())))
                .with_sounds(SlotMode::Set((
                    Some(DraftItem::Pick(seeded.ding.id().clone())),
                    Some(DraftItem::Pick(seeded.bell.id().clone())),
                )))
                .with_crosshairs(SlotMode::Set(vec![DraftCrosshair::Set {
                    weapon_script: "tf_weapon_scattergun".into(),
                    crosshair: builtin,
                }]))
                .with_graphics(SlotMode::Leave)
                .with_addons(SlotMode::Leave),
        )
        .unwrap();
    let tf2 = tf2tools_core::Tf2Install::from_path(&env.game).unwrap();
    lib.apply_profile(base.id(), &tf2, &s.services.builtins, false)
        .unwrap();
}

fn bare(s: &support::ShellWindow) -> tf2tools_core::Profile {
    let draft = ProfileDraft::new("Bare")
        .with_hud(SlotMode::None)
        .with_sounds(SlotMode::None)
        .with_crosshairs(SlotMode::None)
        .with_graphics(SlotMode::None)
        .with_addons(SlotMode::None);
    s.services.library.create_profile(&draft).unwrap()
}

fn button(slot: SlotKind) -> gpui_kit::ElementId {
    ids::profile_slot_use_current(slot.key())
}

#[gpui_kit::test]
fn each_click_fills_only_its_own_slot(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    let seeded = seed(&s, &env);
    install_base(&s, &env, &seeded);
    let p = bare(&s);
    let page = page(cx, &s);
    let before = game_files(&env);
    let e = edit(cx, &s, &page, p.id());
    support::wait_real(cx, "what is installed", |cx| {
        !support::disabled_of(cx, s.win, button(SlotKind::Hud))
    });
    let mut want = [Mode::None; 5];
    for slot in [SlotKind::Hud, SlotKind::Sounds, SlotKind::Crosshairs] {
        support::click_id(cx, s.win, ids::profile_rail(slot.key()));
        support::click_id(cx, s.win, button(slot));
        want[slot as usize] = Mode::Set;
        support::wait_real(cx, "the fill", |cx| modes(cx, &e) == want);
    }
    let d = cx.update(|cx| e.read(cx).draft().clone());
    assert_eq!(
        d.hud.as_ref().map(|h| h.folder.as_str()),
        Some(seeded.rayshud.folder_name())
    );
    assert_eq!(d.hit.as_ref().map(|p| p.name.as_str()), Some("Ding"));
    assert_eq!(d.kill.as_ref().map(|p| p.name.as_str()), Some("Bell"));
    assert_eq!(d.crosshairs.len(), 1);
    assert!(cx.update(|cx| e.read(cx).is_dirty()));
    assert_eq!(game_files(&env), before);
}

#[gpui_kit::test]
fn a_button_that_would_change_nothing_says_why(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    let seeded = seed(&s, &env);
    install_base(&s, &env, &seeded);
    let p = bare(&s);
    let page = page(cx, &s);
    edit(cx, &s, &page, p.id());
    support::wait_real(cx, "what is installed", |cx| {
        !support::disabled_of(cx, s.win, button(SlotKind::Hud))
    });
    // No mastercomfig is installed, so Graphics None already matches and Add-ons waits for it.
    assert!(support::disabled_of(cx, s.win, button(SlotKind::Graphics)));
    assert_eq!(
        support::description_of(cx, s.win, button(SlotKind::Graphics)).as_deref(),
        Some("Already matches what's installed")
    );
    assert!(support::disabled_of(cx, s.win, button(SlotKind::Addons)));
    assert_eq!(
        support::description_of(cx, s.win, button(SlotKind::Addons)).as_deref(),
        Some("Set Graphics first")
    );
    support::click_id(cx, s.win, button(SlotKind::Hud));
    support::wait_real(cx, "the HUD fill", |cx| {
        support::disabled_of(cx, s.win, button(SlotKind::Hud))
    });
    assert_eq!(
        support::description_of(cx, s.win, button(SlotKind::Hud)).as_deref(),
        Some("Already matches what's installed")
    );
}

#[gpui_kit::test]
fn an_unmanaged_hud_cannot_be_used(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    let dir = env.game.join("tf/custom/foreign");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("info.vdf"), b"not ours").unwrap();
    let p = bare(&s);
    let page = page(cx, &s);
    edit(cx, &s, &page, p.id());
    support::wait_real(cx, "what is installed", |cx| {
        support::description_of(cx, s.win, button(SlotKind::Hud))
            .is_some_and(|d| d == "Not installed by TF2Tools")
    });
    assert!(support::disabled_of(cx, s.win, button(SlotKind::Hud)));
}

#[gpui_kit::test]
fn graphics_none_moves_set_addons_to_none(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    let vpk = support::vpk_bytes(&[("cfg/addon.cfg", b"echo addon\n")]);
    support::seed_library_addon(&s.services, &env, PYRO, "9.100.1", &vpk, false);
    let draft = ProfileDraft::new("Potato")
        .with_graphics(SlotMode::Set(low_fps60()))
        .with_addons(SlotMode::Set((vec![DraftItem::Pick(addon(PYRO))], true)));
    let p = s.services.library.create_profile(&draft).unwrap();
    let page = page(cx, &s);
    let before = game_files(&env);
    let e = edit(cx, &s, &page, p.id());
    support::wait_real(cx, "what is installed", |cx| {
        !support::disabled_of(cx, s.win, button(SlotKind::Graphics))
    });
    let mut want = modes(cx, &e);
    assert_eq!(want[SlotKind::Addons as usize], Mode::Set);
    support::click_id(cx, s.win, ids::profile_rail("graphics"));
    support::click_id(cx, s.win, button(SlotKind::Graphics));
    support::wait_real(cx, "Graphics None", |cx| {
        modes(cx, &e)[SlotKind::Graphics as usize] == Mode::None
    });
    want[SlotKind::Graphics as usize] = Mode::None;
    want[SlotKind::Addons as usize] = Mode::None;
    assert_eq!(
        modes(cx, &e),
        want,
        "only Graphics and the Add-ons it rules move"
    );
    assert_eq!(game_files(&env), before);
}
