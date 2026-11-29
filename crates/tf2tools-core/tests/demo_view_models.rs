//! Posing on a real demo; run with `--ignored`, TF2TOOLS_DEMO set to a .dem and TF2TOOLS_TF2_GAME to the game folder.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use tf2tools_core::{
    AnimInput, AnimSlots, BoneMatrix, ClassRig, MoveState, TfClass, read_demo_tracks,
};

fn env_path(name: &str) -> PathBuf {
    PathBuf::from(std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set")))
}

#[test]
#[ignore = "needs TF2TOOLS_DEMO and TF2TOOLS_TF2_GAME"]
fn a_real_demo_poses_the_same_after_a_seek_as_after_playing() {
    let tracks =
        read_demo_tracks(&env_path("TF2TOOLS_DEMO"), &AtomicBool::new(false)).expect("tracks");
    let tf = env_path("TF2TOOLS_TF2_GAME").join("tf");
    let slots = AnimSlots::read(&tf).expect("items_game");
    let rigs: Vec<ClassRig> = TfClass::ALL
        .iter()
        .map(|&c| ClassRig::load(&tf, c).expect("rig"))
        .collect();
    let rig = |class: TfClass| {
        &rigs[TfClass::ALL
            .iter()
            .position(|&c| c == class)
            .expect("a class")]
    };
    let pose = |input: &AnimInput| {
        let mut out: Vec<BoneMatrix> = vec![[[0.; 4]; 3]; 128];
        rig(input.class()).pose(input, &mut out);
        out
    };
    let ids: Vec<_> = tracks.players().iter().map(|p| p.id()).collect();
    let start = f64::from(tracks.first_tick()) + 20_000.;
    let ticks: Vec<f64> = (0..3000).map(|i| start + f64::from(i) * 1.37).collect();
    let at = |tick: f64, id| tracks.anim_input(id, tick, &slots).map(|a| (a, pose(&a)));
    let played: Vec<_> = ticks
        .iter()
        .flat_map(|&k| ids.iter().map(move |&id| (k, id)))
        .map(|(k, id)| at(k, id))
        .collect();
    assert!(
        played
            .iter()
            .flatten()
            .all(|(_, m)| m.iter().flatten().flatten().all(|v| v.is_finite())),
        "NaN never equals"
    );
    let mut order: Vec<usize> = (0..ticks.len()).rev().collect();
    order.rotate_left(1234);
    for t in order {
        for (p, &id) in ids.iter().enumerate() {
            assert_eq!(
                at(ticks[t], id),
                played[t * ids.len() + p],
                "player {p} at {}",
                ticks[t]
            );
        }
    }
    let inputs: Vec<AnimInput> = played.iter().flatten().map(|(a, _)| *a).collect();
    assert!(!inputs.is_empty(), "no player alive at any sampled tick");
    let with_slot = inputs.iter().filter(|a| a.slot().is_some()).count();
    assert!(
        with_slot * 10 >= inputs.len() * 9,
        "{with_slot} of {} have a slot",
        inputs.len()
    );
    assert!(inputs.iter().any(|a| a.state() == MoveState::Run));
    assert!(inputs.iter().any(|a| matches!(
        a.state(),
        MoveState::JumpStart | MoveState::JumpFloat | MoveState::Airwalk
    )));
    assert!(inputs.iter().any(|a| a.since_landed().is_some()));
}
