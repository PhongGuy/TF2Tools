//! The rig seam: class rigs read from a TF2 folder, and players posed into palette blocks.

use std::sync::Arc;

use crate::support::fake_rig::{FakeRig, pose_input};
use tf2tools_app::viewer::math::{BLU, RED};
use tf2tools_app::viewer::rig::{Rig, core_rigs, pose_palettes};
use tf2tools_app::viewer::skin::{self, PALETTE_BLOCK};
use tf2tools_app::viewer::{PlayerBox, PlayerDraw};
use tf2tools_core::{Team, TfClass};

fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_ne_bytes(*b))
        .collect()
}

#[test]
fn a_folder_without_tf2_gives_no_rig() {
    let dir = tempfile::tempdir().unwrap();
    assert!(core_rigs()(dir.path(), TfClass::Scout).is_err());
}

#[test]
fn a_box_alone_has_no_pose_input() {
    let body = PlayerBox {
        feet: [1., 2., 3.],
        yaw_deg: 0.,
        ducked: false,
        team: Team::Red,
    };
    assert_eq!(PlayerDraw::from(body), PlayerDraw { body, anim: None });
}

#[test]
fn players_pose_into_aligned_blocks_in_their_team_colour() {
    let rig: Arc<dyn Rig> = Arc::new(FakeRig::cube([10., 0., 0.]));
    let red = pose_input(Team::Red, TfClass::Scout, [100., 32., 64.]);
    let blu = pose_input(Team::Blue, TfClass::Scout, [300., 32., 64.]);
    let stride = skin::palette_stride(256) as usize;
    let mut out = Vec::new();
    pose_palettes(&[(&*rig, red), (&*rig, blu)], stride, &mut out);
    assert_eq!(out.len(), 2 * stride);
    for (i, (input, colour)) in [(red, RED), (blu, BLU)].into_iter().enumerate() {
        let block = floats(&out[i * stride..i * stride + PALETTE_BLOCK]);
        assert_eq!(block[..4], [colour[0], colour[1], colour[2], 1.]);
        let world = skin::model_to_world(input.feet(), input.feet_yaw());
        let bone = skin::compose(&world, &FakeRig::bone([10., 0., 0.]));
        assert_eq!(block[4..16], bone.concat()[..]);
    }
}
