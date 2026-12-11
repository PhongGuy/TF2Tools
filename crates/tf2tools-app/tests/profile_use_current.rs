//! Use current on one slot: each slot takes what is installed now, refuses with its reason when
//! it cannot, and leaves the other four slots alone.

use crate::support;

use support::profiles::{Fixture, PYRO, fixture, label, low_fps60};
use tf2tools_app::pages::profiles::editor_model::{CurrentFill, Draft, Mode, NotCurrent, SlotKind};
use tf2tools_core::{CurrentSetup, SlotMode};

fn modes(d: &Draft) -> [Mode; 5] {
    SlotKind::ALL.map(|s| d.mode(s))
}

// A draft whose every slot is None, so a filled slot always reads as changed.
fn all_none(f: &Fixture) -> Draft {
    Draft::from_profile(&f.every("Bare", true), &label)
}

// What is installed after "Base", and a fresh all-None draft beside it.
fn setup() -> (Fixture, CurrentSetup, Draft) {
    let f = fixture();
    let current = f.current_after_base();
    let draft = all_none(&f);
    (f, current, draft)
}

// Asserts that only `slot` moved from `before`, by mode and by Set content.
fn only_changed(before: &Draft, after: &Draft, slot: SlotKind) {
    for other in SlotKind::ALL.into_iter().filter(|&s| s != slot) {
        assert!(!after.slot_differs(other, before), "{other:?} changed");
    }
}

#[test]
fn hud_takes_the_installed_hud() {
    let (f, current, mut d) = setup();
    let before = d.clone();
    assert_eq!(d.use_current(SlotKind::Hud, &current, &label), Ok(()));
    assert_eq!(d.mode(SlotKind::Hud), Mode::Set);
    assert_eq!(
        d.hud.as_ref().map(|h| h.folder.as_str()),
        Some(f.rayshud.folder_name())
    );
    only_changed(&before, &d, SlotKind::Hud);
}

#[test]
fn hud_takes_none_when_no_hud_is_installed() {
    let (f, mut current, _) = setup();
    current.hud = SlotMode::None;
    let mut d = Draft::from_profile(&f.full("Comp"), &label);
    assert_eq!(d.use_current(SlotKind::Hud, &current, &label), Ok(()));
    assert_eq!(d.mode(SlotKind::Hud), Mode::None);
}

#[test]
fn an_unmanaged_hud_is_refused_and_changes_nothing() {
    let (_f, mut current, mut d) = setup();
    current.hud = SlotMode::Leave;
    let before = d.clone();
    assert_eq!(
        d.use_current(SlotKind::Hud, &current, &label),
        Err(NotCurrent::Unmanaged)
    );
    assert!(!d.differs_from(&before));
}

#[test]
fn sounds_take_both_installed_sounds() {
    let (_f, current, mut d) = setup();
    let before = d.clone();
    assert_eq!(d.use_current(SlotKind::Sounds, &current, &label), Ok(()));
    assert_eq!(d.mode(SlotKind::Sounds), Mode::Set);
    assert_eq!(d.hit.as_ref().map(|p| p.name.as_str()), Some("Ding"));
    assert_eq!(d.kill.as_ref().map(|p| p.name.as_str()), Some("Bell"));
    only_changed(&before, &d, SlotKind::Sounds);
}

#[test]
fn unmanaged_sounds_are_refused() {
    let (_f, mut current, mut d) = setup();
    current.unmanaged_sounds = true;
    assert_eq!(
        d.use_current(SlotKind::Sounds, &current, &label),
        Err(NotCurrent::Unmanaged)
    );
    assert_eq!(d.mode(SlotKind::Sounds), Mode::None);
}

#[test]
fn crosshairs_take_the_installed_assignments() {
    let (_f, current, mut d) = setup();
    let before = d.clone();
    assert_eq!(
        d.use_current(SlotKind::Crosshairs, &current, &label),
        Ok(())
    );
    assert_eq!(d.mode(SlotKind::Crosshairs), Mode::Set);
    let scripts: Vec<&str> = d.crosshairs.iter().map(|c| c.script.as_str()).collect();
    assert_eq!(scripts, ["tf_weapon_scattergun"]);
    only_changed(&before, &d, SlotKind::Crosshairs);
}

#[test]
fn crosshairs_out_of_tf2_or_not_ours_are_refused_with_their_reason() {
    let (_f, current, mut d) = setup();
    let mut out = current.clone();
    out.crosshairs_out_of_game = true;
    assert_eq!(
        d.use_current(SlotKind::Crosshairs, &out, &label),
        Err(NotCurrent::OutOfGame)
    );
    let mut foreign = current;
    foreign.unmanaged_crosshairs = true;
    assert_eq!(
        d.use_current(SlotKind::Crosshairs, &foreign, &label),
        Err(NotCurrent::Unmanaged)
    );
    assert_eq!(d.mode(SlotKind::Crosshairs), Mode::None);
}

#[test]
fn graphics_take_the_managed_choices() {
    let (_f, current, mut d) = setup();
    let before = d.clone();
    assert_eq!(d.use_current(SlotKind::Graphics, &current, &label), Ok(()));
    assert_eq!(d.mode(SlotKind::Graphics), Mode::Set);
    assert_eq!(d.graphics, low_fps60());
    only_changed(&before, &d, SlotKind::Graphics);
}

#[test]
fn no_mastercomfig_sets_graphics_none_and_moves_set_addons_to_none() {
    let (f, mut current, _) = setup();
    current.graphics = SlotMode::None;
    let mut d = Draft::from_profile(&f.full("Comp"), &label);
    assert_eq!(d.use_current(SlotKind::Graphics, &current, &label), Ok(()));
    assert_eq!(d.mode(SlotKind::Graphics), Mode::None);
    assert_eq!(d.mode(SlotKind::Addons), Mode::None);
}

#[test]
fn a_mastercomfig_not_ours_is_refused() {
    let (_f, mut current, mut d) = setup();
    current.graphics = SlotMode::Leave;
    assert_eq!(
        d.use_current(SlotKind::Graphics, &current, &label),
        Err(NotCurrent::GraphicsOutside)
    );
    assert_eq!(d.mode(SlotKind::Graphics), Mode::None);
}

#[test]
fn addons_take_the_installed_ones_with_only_these() {
    let (f, current, _) = setup();
    let mut d = Draft::from_profile(&f.every("Kept", false), &label);
    let before = d.clone();
    assert_eq!(d.use_current(SlotKind::Addons, &current, &label), Ok(()));
    assert_eq!(d.mode(SlotKind::Addons), Mode::Set);
    let folders: Vec<&str> = d.addons.iter().map(|a| a.folder.as_str()).collect();
    assert_eq!(folders, [PYRO]);
    assert!(d.only_these);
    only_changed(&before, &d, SlotKind::Addons);
}

#[test]
fn addons_wait_for_graphics_while_it_is_none() {
    let (_f, current, mut d) = setup();
    assert_eq!(
        d.use_current(SlotKind::Addons, &current, &label),
        Err(NotCurrent::NeedsGraphics)
    );
    assert_eq!(d.mode(SlotKind::Addons), Mode::None);
}

#[test]
fn a_leave_slot_switches_to_set() {
    let (f, current, _) = setup();
    let mut d = Draft::from_profile(&f.every("Kept", false), &label);
    for slot in SlotKind::ALL {
        assert_eq!(d.use_current(slot, &current, &label), Ok(()), "{slot:?}");
    }
    assert_eq!(modes(&d), [Mode::Set; 5]);
}

#[test]
fn the_fill_says_whether_a_click_would_change_the_slot() {
    let (f, current, d) = setup();
    assert_eq!(
        d.current_fill(SlotKind::Hud, &current, &label),
        CurrentFill::Differs
    );
    assert_eq!(
        d.current_fill(SlotKind::Addons, &current, &label),
        CurrentFill::Unavailable(NotCurrent::NeedsGraphics)
    );
    let full = Draft::from_profile(&f.full("Comp"), &label);
    for slot in SlotKind::ALL {
        assert_eq!(
            full.current_fill(slot, &current, &label),
            CurrentFill::Same,
            "{slot:?}"
        );
    }
    let mut outside = current;
    outside.graphics = SlotMode::Leave;
    assert_eq!(
        full.current_fill(SlotKind::Graphics, &outside, &label),
        CurrentFill::Unavailable(NotCurrent::GraphicsOutside)
    );
}
