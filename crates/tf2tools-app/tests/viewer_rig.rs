//! The rig seam: class rigs read from a TF2 folder, and players posed into palette blocks.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use crate::support::fake_rig::{FakeRig, Lift, pose_input};
use tf2tools_app::viewer::math::{self, BLU, RED, WEAPON_GREY};
use tf2tools_app::viewer::rig::{Posing, Rig, core_rigs, pose_palettes};
use tf2tools_app::viewer::skin::{self, PALETTE_BLOCK};
use tf2tools_app::viewer::{PlayerBox, PlayerDraw};
use tf2tools_core::{AnimSlots, Team, Tf2Install, TfClass, read_demo_tracks};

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
    let weapons = pose_palettes(
        &[
            Posing {
                rig: &*rig,
                input: red,
                held: None,
            },
            Posing {
                rig: &*rig,
                input: blu,
                held: None,
            },
        ],
        stride,
        &mut out,
    );
    assert_eq!(weapons, [None, None]);
    assert_eq!(out.len(), 2 * stride);
    for (i, (input, colour)) in [(red, RED), (blu, BLU)].into_iter().enumerate() {
        let block = floats(&out[i * stride..i * stride + PALETTE_BLOCK]);
        assert_eq!(block[..4], [colour[0], colour[1], colour[2], 1.]);
        let world = skin::model_to_world(input.feet(), input.feet_yaw());
        let bone = skin::compose(&world, &FakeRig::bone([10., 0., 0.]));
        assert_eq!(block[4..16], bone.concat()[..]);
    }
}

#[test]
fn weapons_pose_after_the_bodies_in_their_own_aligned_grey_blocks() {
    let rig: Arc<dyn Rig> = Arc::new(FakeRig::cube([10., 0., 0.]));
    let lift = Lift(85.);
    let red = pose_input(Team::Red, TfClass::Scout, [100., 32., 64.]);
    let blu = pose_input(Team::Blue, TfClass::Scout, [300., 32., 64.]);
    let stride = skin::palette_stride(256) as usize;
    let mut out = Vec::new();
    let players = [
        Posing {
            rig: &*rig,
            input: red,
            held: Some(&lift),
        },
        Posing {
            rig: &*rig,
            input: blu,
            held: None,
        },
    ];
    let weapons = pose_palettes(&players, stride, &mut out);
    assert_eq!(weapons, [Some(2), None]);
    assert_eq!(out.len(), 3 * stride);
    assert_eq!(skin::palette_offset(2, 256) % 256, 0);
    let block = floats(&out[2 * stride..2 * stride + PALETTE_BLOCK]);
    assert_eq!(
        block[..4],
        [WEAPON_GREY[0], WEAPON_GREY[1], WEAPON_GREY[2], 1.]
    );
    let world = skin::model_to_world(red.feet(), red.feet_yaw());
    let merged = skin::compose(&FakeRig::bone([10., 0., 0.]), &FakeRig::bone([0., 0., 85.]));
    assert_eq!(block[4..16], skin::compose(&world, &merged).concat()[..]);
    assert!(
        block[16..].iter().all(|f| *f == 0.),
        "stale bones past the weapon's one"
    );
    let blu_block = floats(&out[stride..stride + PALETTE_BLOCK]);
    assert_eq!(blu_block[..4], [BLU[0], BLU[1], BLU[2], 1.]);
}

fn real_tf() -> PathBuf {
    let game = std::env::var("TF2TOOLS_TF2_GAME").expect("TF2TOOLS_TF2_GAME names the TF2 folder");
    Tf2Install::from_path(Path::new(&game))
        .expect("a TF2 install")
        .tf_dir()
}

#[test]
#[ignore = "needs a TF2 install; run with --release"]
fn all_nine_rigs_with_their_gpu_meshes_fit_in_96_mib() {
    let (tf, loader) = (real_tf(), core_rigs());
    let mut total = skin::palette_stride(256) as usize * 32;
    for class in TfClass::ALL {
        let started = Instant::now();
        let rig = loader(&tf, class).unwrap_or_else(|e| panic!("{class:?}: {e}"));
        let ms = started.elapsed().as_secs_f64() * 1e3;
        let (heap, gpu) = (rig.heap_bytes(), rig.mesh().gpu_bytes());
        println!(
            "{class:?}: {} bones, load {ms:.1} ms, heap {heap} B, gpu {gpu} B",
            rig.bones()
        );
        assert!(
            rig.bones() <= skin::MAX_BONES && !rig.mesh().ranges().is_empty(),
            "{class:?}"
        );
        total += heap + gpu;
    }
    println!("nine rigs: {:.1} MiB", total as f64 / f64::from(1 << 20));
    // The budget is the spec's memory gate for nine rigs and their GPU meshes.
    assert!(total <= 96 << 20, "{total} B");
}

#[test]
#[ignore = "needs a TF2 install and the koth demo"]
fn koth_moments_for_pilot_qa() {
    let dem = std::env::var("TF2TOOLS_DEMO").expect("TF2TOOLS_DEMO names the koth demo");
    let tracks = read_demo_tracks(Path::new(&dem), &AtomicBool::new(false)).expect("tracks");
    let slots = AnimSlots::read(&real_tf()).unwrap_or_default();
    let (first, last) = (tracks.first_tick(), tracks.last_tick());
    let (mut up, mut down, mut landing) = (None, None, None);
    for tick in (first..=last).step_by(33) {
        for draw in math::player_draws(&tracks, f64::from(tick), None, &slots).iter() {
            let Some(a) = draw.anim else { continue };
            let seen = (tick, a.class(), a.team());
            if a.eye_pitch() <= -80. {
                up.get_or_insert(seen);
            }
            if a.eye_pitch() >= 80. {
                down.get_or_insert(seen);
            }
            if a.since_landed().is_some_and(|s| s < 0.1) {
                landing.get_or_insert(seen);
            }
        }
    }
    println!(
        "ticks {first}..{last}; looking up {up:?}; looking down {down:?}; landing {landing:?}"
    );
    assert!(up.is_some() && down.is_some() && landing.is_some());
}
