//! The viewmodel's arms and weapon palette blocks, with no GPU.

use tf2tools_app::viewer::math::{BLU, RED, WEAPON_GREY};
use tf2tools_app::viewer::skin::{MAX_BONES, PALETTE_BLOCK, compose};
use tf2tools_app::viewer::viewmodel;
use tf2tools_core::{BoneMatrix, Team, TfClass};

use crate::support::fake_rig::{FakeArms, FakeRig, Lift, view_input};

fn floats(block: &[u8]) -> Vec<f32> {
    block
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_ne_bytes(*c))
        .collect()
}

fn posed(team: Team, shown: bool) -> (bool, Vec<u8>, Vec<BoneMatrix>) {
    let arms = FakeArms::cube([30., 0., -41.], shown);
    let mut bones = vec![[[0.; 4]; 3]; MAX_BONES];
    let mut out = Vec::new();
    let drawn = viewmodel::push_arms(
        &arms,
        &view_input(team, TfClass::Scout, false),
        &mut bones,
        PALETTE_BLOCK,
        &mut out,
    );
    (drawn, out, bones)
}

#[test]
fn the_arms_block_holds_the_team_colour_and_the_bones_in_eye_space() {
    let (drawn, out, bones) = posed(Team::Red, true);
    assert!(drawn);
    assert_eq!(out.len(), PALETTE_BLOCK);
    let f = floats(&out);
    assert_eq!(&f[..4], &[RED[0], RED[1], RED[2], 1.]);
    // No world transform: bone 0 is the fake's offset as posed.
    assert_eq!(
        &f[4..16],
        &[1., 0., 0., 30., 0., 1., 0., 0., 0., 0., 1., -41.]
    );
    assert_eq!(bones[0], FakeRig::bone([30., 0., -41.]));
    let (_, blu, _) = posed(Team::Blue, true);
    assert_eq!(&floats(&blu)[..3], &BLU);
}

#[test]
fn arms_without_an_idle_clip_append_no_block() {
    let (drawn, out, _) = posed(Team::Red, false);
    assert!(!drawn);
    assert!(out.is_empty());
}

#[test]
fn the_weapon_block_is_grey_and_follows_the_posed_arms() {
    let (_, _, arms_bones) = posed(Team::Red, true);
    let mut weapon_bones = vec![[[0.; 4]; 3]; MAX_BONES];
    let mut out = Vec::new();
    viewmodel::push_weapon(
        &Lift(5.),
        &arms_bones,
        &mut weapon_bones,
        PALETTE_BLOCK,
        &mut out,
    );
    assert_eq!(out.len(), PALETTE_BLOCK);
    let f = floats(&out);
    assert_eq!(
        &f[..4],
        &[WEAPON_GREY[0], WEAPON_GREY[1], WEAPON_GREY[2], 1.]
    );
    let lifted = compose(
        &FakeRig::bone([30., 0., -41.]),
        &FakeRig::bone([0., 0., 5.]),
    );
    assert_eq!(&f[4..16], &lifted.concat()[..]);
    assert!(
        f[16..].iter().all(|x| *x == 0.),
        "bones past the merge's one"
    );
}
