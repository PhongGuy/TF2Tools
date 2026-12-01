//! Pose checks on the installed game; run with `--ignored` and TF2TOOLS_TF2_GAME set, timing with `--release`.

use std::path::PathBuf;
use std::time::Instant;

use super::activity::Act;
use super::blend::SEQ_DELTA;
use super::view_table::{FIRE, VIEW_LOOKBACK_S, ViewTable, VmName};
use super::{AnimInput, AnimSlot, BoneMatrix, MIN_STRIDE, MoveState, pose_counted};
use super::{Poser, RigClips};
use super::{ViewAction, ViewEvent, ViewInput};
use crate::demo_view::studio::ClassRig;
use crate::hud_maker::Team;
use crate::weapons::TfClass;

fn tf_dir() -> PathBuf {
    PathBuf::from(std::env::var("TF2TOOLS_TF2_GAME").expect("TF2TOOLS_TF2_GAME")).join("tf")
}

/// Eighteen players running diagonally, mid crossfade from standing and mid landing: every layer at once.
fn worst_case_inputs() -> Vec<AnimInput> {
    (0..18)
        .map(|i| AnimInput {
            state: MoveState::Run,
            prev_state: MoveState::Stand,
            slot: Some(AnimSlot::Primary),
            prev_slot: Some(AnimSlot::Primary),
            since_change: 0.1,
            since_landed: Some(0.1),
            velocity: [300., 120.],
            eye_yaw: 30.,
            eye_pitch: -20.,
            stride: 40. * i as f64,
            time: 3.,
            ..AnimInput::still(TfClass::ALL[i % 9], Team::Red)
        })
        .collect()
}

#[test]
#[ignore = "needs a TF2 game folder in TF2TOOLS_TF2_GAME"]
fn every_class_resolves_its_core_activities() {
    // ACT_MP_RUN_MELEE is measured for all nine classes; the other states only for eight, so gaps print.
    let mut gaps = Vec::new();
    for class in TfClass::ALL {
        let rig = ClassRig::load(&tf_dir(), class).expect("rig");
        assert!(
            rig.parts
                .poser
                .table
                .get(Act::Main(MoveState::Run), Some(AnimSlot::Melee))
                .is_some(),
            "{class:?} run"
        );
        for state in [
            MoveState::Stand,
            MoveState::Crouch,
            MoveState::CrouchWalk,
            MoveState::Airwalk,
        ] {
            if rig
                .parts
                .poser
                .table
                .get(Act::Main(state), Some(AnimSlot::Melee))
                .is_none()
            {
                gaps.push((class, state));
            }
            assert!(
                rig.parts
                    .poser
                    .table
                    .main(state, Some(AnimSlot::Melee))
                    .is_some(),
                "{class:?} {state:?} poses nothing"
            );
        }
        // A merge that dropped the delta flag off an animation would add rest offsets as a delta.
        for seq in rig
            .sequences()
            .iter()
            .filter(|s| s.flags() & SEQ_DELTA != 0)
        {
            for &a in seq.animations() {
                assert!(
                    rig.animations()[a].is_delta(),
                    "{class:?} {} anim {a} is not delta",
                    seq.label()
                );
            }
        }
        // Every state and slot, mid crossfade and mid landing, stays inside the layer budget.
        let mut out: Vec<BoneMatrix> = vec![[[0.; 4]; 3]; 128];
        let mut fewest = u16::MAX;
        for state in MoveState::ALL {
            for slot in AnimSlot::ALL.map(Some).into_iter().chain([None]) {
                let input = AnimInput {
                    state,
                    prev_state: MoveState::Stand,
                    slot,
                    prev_slot: Some(AnimSlot::Primary),
                    since_change: 0.05,
                    since_landed: Some(0.1),
                    velocity: [300., 120.],
                    time: 3.,
                    ..AnimInput::still(class, Team::Red)
                };
                fewest = fewest.min(rig.with_model(|model| pose_counted(model, &input, &mut out)));
            }
        }
        println!("{class:?}: fewest layer visits left {fewest}");
        assert!(fewest > 0, "{class:?} exhausted the layer budget");
    }
    println!("activities falling back to stand: {gaps:?}");
    let scout = ClassRig::load(&tf_dir(), TfClass::Scout).expect("rig");
    let run = scout
        .parts
        .poser
        .table
        .main(MoveState::Run, Some(AnimSlot::Primary))
        .expect("scout run");
    let motion = scout.parts.poser.motion[run];
    assert!(
        motion.stride > MIN_STRIDE && motion.ground_speed > 1.,
        "scout run {motion:?}"
    );
    let jump = scout
        .parts
        .poser
        .table
        .get(Act::Main(MoveState::JumpStart), Some(AnimSlot::Primary))
        .expect("scout jump start");
    assert!(
        scout.sequences()[jump]
            .activity()
            .eq_ignore_ascii_case("ACT_MP_JUMP_START_PRIMARY")
    );
}

#[test]
#[ignore = "needs a TF2 game folder in TF2TOOLS_TF2_GAME; time it with --release"]
fn eighteen_worst_case_poses_take_at_most_a_millisecond_at_p95() {
    let rigs: Vec<ClassRig> = TfClass::ALL
        .iter()
        .map(|&c| ClassRig::load(&tf_dir(), c).expect("rig"))
        .collect();
    let inputs = worst_case_inputs();
    let mut out: Vec<BoneMatrix> = vec![[[0.; 4]; 3]; 128];
    let mut rounds = Vec::with_capacity(1000);
    for round in 0..1000 {
        let started = Instant::now();
        for (i, input) in inputs.iter().enumerate() {
            let input = AnimInput {
                stride: input.stride + f64::from(round),
                ..*input
            };
            rigs[i % 9].pose(&input, &mut out);
            std::hint::black_box(&out);
        }
        rounds.push(started.elapsed().as_secs_f64() * 1000.);
    }
    rounds.sort_by(f64::total_cmp);
    let p95 = rounds[949];
    println!(
        "pose 18 players: p50 {:.3} ms p95 {p95:.3} ms max {:.3} ms",
        rounds[499], rounds[999]
    );
    if !cfg!(debug_assertions) {
        assert!(p95 <= 1.0, "p95 {p95:.3} ms");
    }
}

#[test]
#[ignore = "needs a TF2 game folder in TF2TOOLS_TF2_GAME"]
fn every_arms_slot_items_game_draws_has_idle_and_a_fire() {
    let tf = tf_dir();
    let pak = crate::StudioPak::open(&tf).expect("pak");
    let slots = crate::AnimSlots::read(&tf).expect("items_game");
    let weapons = crate::WeaponModels::read(&tf).expect("items_game");
    use AnimSlot::*;
    let required = [
        Primary,
        Secondary,
        Melee,
        MeleeAllclass,
        Primary2,
        Secondary2,
    ];
    let (mut gaps, mut soft) = (Vec::new(), Vec::new());
    let mut longest_draw = 0f32;
    for class in TfClass::ALL {
        let rig = crate::ArmsRig::load(&pak, class).expect("arms");
        let table = ViewTable::new(rig.sequences());
        let poser = Poser::new(
            rig.pose_params(),
            rig.sequences(),
            &RigClips(rig.animations()),
        );
        let mut used: Vec<AnimSlot> = Vec::new();
        for defindex in 0..=u32::from(u16::MAX) {
            if weapons.model(defindex, class).is_none() || !slots.used_by(defindex, class) {
                continue;
            }
            if let Some(slot) = slots.slot(defindex, class)
                && !used.contains(&slot)
            {
                used.push(slot);
            }
        }
        for &slot in &used {
            let mut lines = Vec::new();
            if table.first(slot, &[VmName::Idle], 0).is_none() {
                lines.push(format!("{class:?} {slot:?}: no IDLE"));
            }
            if table.first(slot, &FIRE[..3], 0).is_none() {
                lines.push(format!("{class:?} {slot:?}: no fire"));
            }
            // The sapper has an idle and a draw but no attack clip in the game's own arms model.
            if (class, slot) == (TfClass::Spy, Building) {
                if table.first(slot, &[VmName::Draw], 0).is_none() {
                    lines.push(format!("{class:?} {slot:?}: no DRAW"));
                }
                let (hard, rest): (Vec<_>, Vec<_>) =
                    lines.into_iter().partition(|l| !l.ends_with("no fire"));
                gaps.extend(hard);
                soft.extend(rest);
            } else if required.contains(&slot) {
                gaps.extend(lines)
            } else {
                soft.extend(lines)
            }
            for &d in table.variants(slot, VmName::Draw) {
                longest_draw = longest_draw.max(poser.motion[usize::from(d)].duration);
            }
        }
        println!("{class:?}: slots {used:?}");
    }
    println!("PDA, Building and Item gaps: {soft:?}");
    println!("longest draw {longest_draw:.2} s");
    assert!(gaps.is_empty(), "{gaps:#?}");
    assert!(
        longest_draw <= VIEW_LOOKBACK_S,
        "a draw outlasts the lookback: {longest_draw}"
    );
}

/// Each class's stock primary, in `TfClass::ALL` order.
const STOCK_PRIMARY: [u32; 9] = [13, 18, 21, 19, 15, 9, 17, 14, 24];

#[test]
#[ignore = "needs a TF2 game folder in TF2TOOLS_TF2_GAME"]
fn every_class_arms_pose_their_stock_primary() {
    let tf = tf_dir();
    let pak = crate::StudioPak::open(&tf).expect("pak");
    let slots = crate::AnimSlots::read(&tf).expect("items_game");
    let mut out: Vec<BoneMatrix> = vec![[[0.; 4]; 3]; 128];
    for (class, d) in TfClass::ALL.into_iter().zip(STOCK_PRIMARY) {
        let arms = crate::ArmsRig::load(&pak, class).expect("arms");
        let slot = slots.slot(d, class);
        for events in [
            vec![],
            vec![ViewEvent::new(ViewAction::Fire, 7, 0.05)],
            vec![ViewEvent::new(ViewAction::Reload, 7, 0.3)],
        ] {
            let input = ViewInput::test(class, slot, Some(0.1), &events);
            assert!(arms.pose(&input, &mut out), "{class:?} {slot:?} {events:?}");
            assert!(
                out.iter().flatten().flatten().all(|x| x.is_finite()),
                "{class:?}"
            );
        }
    }
}

#[test]
#[ignore = "needs a TF2 game folder in TF2TOOLS_TF2_GAME; time it with --release"]
fn bodies_merges_and_a_viewmodel_take_at_most_1_2_ms_at_p95() {
    let tf = tf_dir();
    let pak = crate::StudioPak::open(&tf).expect("pak");
    let models = crate::WeaponModels::read(&tf).expect("items_game");
    let rigs: Vec<ClassRig> = TfClass::ALL
        .iter()
        .map(|&c| ClassRig::load_from(&pak, c).expect("rig"))
        .collect();
    let merges: Vec<crate::BoneMerge> = TfClass::ALL
        .iter()
        .zip(STOCK_PRIMARY)
        .enumerate()
        .map(|(i, (&class, d))| {
            let path = models
                .model(d, class)
                .unwrap_or_else(|| panic!("{class:?} {d} has no model"));
            let weapon = crate::WeaponModel::load(&pak, path).expect("weapon");
            crate::BoneMerge::new(rigs[i].skeleton(), &weapon)
        })
        .collect();
    let arms = crate::ArmsRig::load(&pak, TfClass::Scout).expect("arms");
    // A newer fire fading from an older one: two clips and a crossfade.
    let view = ViewInput::test(
        TfClass::Scout,
        Some(AnimSlot::Primary),
        None,
        &[
            ViewEvent::new(ViewAction::Fire, 9, 0.05),
            ViewEvent::new(ViewAction::Fire, 3, 0.3),
        ],
    );
    let inputs = worst_case_inputs();
    let mut body: Vec<BoneMatrix> = vec![[[0.; 4]; 3]; 128];
    let mut held: Vec<BoneMatrix> = vec![[[0.; 4]; 3]; 128];
    let mut vm: Vec<BoneMatrix> = vec![[[0.; 4]; 3]; 128];
    let mut rounds = Vec::with_capacity(1000);
    for round in 0..1000 {
        let started = Instant::now();
        for (i, input) in inputs.iter().enumerate() {
            let input = AnimInput {
                stride: input.stride + f64::from(round),
                ..*input
            };
            rigs[i % 9].pose(&input, &mut body);
            merges[i % 9].apply(&body, &mut held);
            std::hint::black_box(&held);
        }
        let v = ViewInput {
            time: 3. + f64::from(round) * 0.015,
            ..view
        };
        assert!(arms.pose(&v, &mut vm));
        std::hint::black_box(&vm);
        rounds.push(started.elapsed().as_secs_f64() * 1000.);
    }
    rounds.sort_by(f64::total_cmp);
    let p95 = rounds[949];
    println!(
        "18 bodies, 18 merges, 1 viewmodel: p50 {:.3} ms p95 {p95:.3} ms max {:.3} ms",
        rounds[499], rounds[999]
    );
    if !cfg!(debug_assertions) {
        assert!(p95 <= 1.2, "p95 {p95:.3} ms");
    }
}
