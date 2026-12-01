//! Posing a class rig: TF2's player animation state and Source's bone setup as behaviour.

mod activity;
mod blend;
mod input;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the first-person arms rig is its first caller")
)]
mod view;
mod view_input;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the first-person arms rig is its first caller")
)]
pub(crate) mod view_table;

pub(crate) use blend::AL_POSE;
pub(crate) use input::LOOKBACK_S;
pub use input::{AnimInput, AnimSlot, MoveState};
pub(crate) use view_input::{MAX_ACTION_WALK, MAX_VIEW_EVENTS};
pub use view_input::{ViewAction, ViewEvent, ViewInput};
#[cfg(test)]
mod real_install;
#[cfg(test)]
pub(crate) mod test_model;

use std::cell::Cell;

use self::activity::ActivityTable;
use self::blend::{Clip, Clips, Layers, MAX_LAYER_VISITS, SEQ_LOOPING, accumulate, lerp};
use crate::demo_view::studio::values::{mul34, pose_matrix};
use crate::demo_view::studio::{Animation, BonePose, MAX_BONES, PoseParam, RigBone, Sequence};

/// One bone's skinning matrix: its model-space transform times poseToBone, rows [r0, r1, r2, t].
pub type BoneMatrix = [[f32; 4]; 3];

/// Below this horizontal speed, in units/s, a player stands (TF2's MOVING_MINIMUM_SPEED).
pub(crate) const MOVE_SPEED: f32 = 0.5;

/// A loop walking at most this far, in units, plays by time rather than by stride.
pub(crate) const MIN_STRIDE: f32 = 1.0;

/// One sequence's loop: units walked per loop, units/s at full blend, seconds per loop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SeqMotion {
    pub(crate) stride: f32,
    pub(crate) ground_speed: f32,
    pub(crate) duration: f32,
}

/// What posing precomputes per rig: the activity table, the TF2 pose parameter indices, and
/// each sequence's stride, ground speed and duration.
#[derive(Debug, Clone)]
pub(crate) struct Poser {
    pub(crate) table: ActivityTable,
    pub(crate) body_pitch: Option<usize>,
    pub(crate) body_yaw: Option<usize>,
    pub(crate) move_x: Option<usize>,
    pub(crate) move_y: Option<usize>,
    pub(crate) motion: Vec<SeqMotion>,
}

impl Poser {
    /// Builds the activity table, finds TF2's pose parameters case-blind and measures each
    /// sequence's loop from its clips.
    pub(crate) fn new(params: &[PoseParam], sequences: &[Sequence], clips: &dyn Clips) -> Poser {
        let find = |name: &str| {
            params
                .iter()
                .position(|p| p.name.eq_ignore_ascii_case(name))
        };
        let motion = sequences.iter().map(|seq| motion(seq, clips)).collect();
        Poser {
            table: ActivityTable::new(sequences),
            body_pitch: find("body_pitch"),
            body_yaw: find("body_yaw"),
            move_x: find("move_x"),
            move_y: find("move_y"),
            motion,
        }
    }

    /// Bytes this poser holds on the heap.
    pub(crate) fn heap_bytes(&self) -> usize {
        self.motion.capacity() * size_of::<SeqMotion>()
    }
}

/// Seconds one loop of a clip lasts, 0 when it has no span.
fn loop_seconds(frames: usize, fps: f32) -> f32 {
    if frames < 2 || fps.is_nan() || fps <= 0. {
        return 0.;
    }
    let s = (frames - 1) as f32 / fps;
    if s.is_finite() { s } else { 0. }
}

/// The longest stride and fastest ground speed over the grid's cells; duration from the first.
fn motion(seq: &Sequence, clips: &dyn Clips) -> SeqMotion {
    let mut m = SeqMotion {
        stride: 0.,
        ground_speed: 0.,
        duration: 0.,
    };
    for clip in seq.animations.iter().filter_map(|&a| clips.clip(a)) {
        if !clip.stride.is_finite() {
            continue;
        }
        m.stride = m.stride.max(clip.stride);
        let seconds = loop_seconds(clip.frames, clip.fps);
        if seconds > 0. {
            m.ground_speed = m.ground_speed.max(clip.stride / seconds);
        }
    }
    if let Some(first) = seq.animation(0, 0).and_then(|a| clips.clip(a)) {
        m.duration = loop_seconds(first.frames, first.fps);
    }
    m
}

/// One rig as posing reads it.
pub(crate) struct Model<'a> {
    pub(crate) bones: &'a [RigBone],
    pub(crate) params: &'a [PoseParam],
    pub(crate) sequences: &'a [Sequence],
    pub(crate) clips: &'a dyn Clips,
    pub(crate) poser: &'a Poser,
}

/// Poses `input` into `out`, one matrix per bone as far as both reach (at most `MAX_BONES`);
/// entries past that are left untouched. Pure: equal inputs give equal bits.
pub(crate) fn pose(model: &Model<'_>, input: &AnimInput, out: &mut [BoneMatrix]) {
    pose_counted(model, input, out);
}

/// `pose`, returning the layer visits left of the pose's one shared budget.
pub(crate) fn pose_counted(model: &Model<'_>, input: &AnimInput, out: &mut [BoneMatrix]) -> u16 {
    let input = finite(input);
    let n = model.bones.len().min(MAX_BONES);
    let mut local = [BonePose::IDENTITY; MAX_BONES];
    for (p, bone) in local.iter_mut().zip(&model.bones[..n]) {
        *p = bone.bind;
    }
    let poser = model.poser;
    let Some(main) = poser.table.main(input.state, input.slot) else {
        model_space(model.bones, &local[..n], out);
        return MAX_LAYER_VISITS;
    };
    let values = param_values(model, &input, main);
    let layers = Layers {
        sequences: model.sequences,
        clips: model.clips,
        values: &values,
        time: input.time,
        budget: Cell::new(MAX_LAYER_VISITS),
    };
    let bind = local;
    accumulate(
        &layers,
        main,
        cycle(model, &input, main),
        1.,
        0,
        &mut local[..n],
    );

    // A fresh change fades from where the old sequence left off over the new one's fade-in.
    let fade_in = model.sequences.get(main).map_or(0., |s| s.fade_in);
    let prev = poser.table.main(input.prev_state, input.prev_slot);
    if let Some(prev) = prev.filter(|&p| p != main)
        && input.since_change < fade_in
    {
        let mut from = bind;
        accumulate(
            &layers,
            prev,
            prev_cycle(model, &input, prev),
            1.,
            0,
            &mut from[..n],
        );
        lerp(&mut from[..n], &local[..n], input.since_change / fade_in);
        local = from;
    }

    // The landing plays once over the pose, ramping in and out by its own fades.
    if let (Some(s), Some(land)) = (input.since_landed, poser.table.land(input.slot))
        && let Some(seq) = model.sequences.get(land)
    {
        let d = poser.motion.get(land).map_or(0., |m| m.duration);
        if s < d {
            let ramp = |num: f32, fade: f32| if fade > 0. { (num / fade).min(1.) } else { 1. };
            let weight = ramp(s, seq.fade_in) * ramp(d - s, seq.fade_out);
            accumulate(&layers, land, s / d, weight, 0, &mut local[..n]);
        }
    }
    model_space(model.bones, &local[..n], out);
    layers.budget.get()
}

/// Where the previous sequence stood at the change: its running cycle when it loops or
/// strides, the last frame when it plays once.
fn prev_cycle(model: &Model<'_>, input: &AnimInput, prev: usize) -> f32 {
    let strides = model
        .poser
        .motion
        .get(prev)
        .is_some_and(|m| m.stride > MIN_STRIDE);
    let looping = model
        .sequences
        .get(prev)
        .is_some_and(|s| s.flags & SEQ_LOOPING != 0);
    if strides || looping {
        cycle(model, input, prev)
    } else {
        1.
    }
}

/// Part A's animations as clips; stride is the horizontal length of the last movement block's position.
pub(crate) struct RigClips<'a>(pub(crate) &'a [Animation]);

impl Clips for RigClips<'_> {
    fn clip(&self, anim: usize) -> Option<Clip> {
        let a = self.0.get(anim)?;
        let stride = a
            .movements()
            .last()
            .map_or(0., |m| m.position()[0].hypot(m.position()[1]));
        Some(Clip {
            frames: a.frames(),
            fps: a.fps(),
            stride,
        })
    }

    fn sample(&self, anim: usize, frame: f32, out: &mut [BonePose]) {
        if let Some(a) = self.0.get(anim) {
            a.sample(frame, out);
        }
    }
}

/// The input with every non-finite number replaced by 0, so nothing poisons the matrices.
fn finite(input: &AnimInput) -> AnimInput {
    let f = |v: f32| if v.is_finite() { v } else { 0. };
    let d = |v: f64| if v.is_finite() { v } else { 0. };
    AnimInput {
        feet: input.feet.map(f),
        feet_yaw: f(input.feet_yaw),
        eye_yaw: f(input.eye_yaw),
        eye_pitch: f(input.eye_pitch),
        velocity: input.velocity.map(f),
        jump: input.jump.map(f),
        stride: d(input.stride),
        time: d(input.time),
        since_change: f(input.since_change).max(0.),
        since_landed: input.since_landed.map(f),
        ..*input
    }
}

/// Every pose parameter's world value for `main`: aim from the eyes against the feet, travel
/// relative to the feet, the rest at 0, all clamped to their ranges.
fn param_values(model: &Model<'_>, input: &AnimInput, main: usize) -> Vec<f32> {
    let poser = model.poser;
    let mut values = vec![0.; model.params.len()];
    let mut set = |index: Option<usize>, v: f32| {
        if let Some(slot) = index.and_then(|i| values.get_mut(i)) {
            *slot = v;
        }
    };
    set(poser.body_yaw, wrap(input.feet_yaw - input.eye_yaw));
    set(poser.body_pitch, -input.eye_pitch);
    let [vx, vy] = input.velocity;
    let speed = vx.hypot(vy);
    if speed > MOVE_SPEED {
        let rel = (vy.atan2(vx).to_degrees() - input.feet_yaw).to_radians();
        let (x, y) = (rel.cos(), -rel.sin());
        // Push the direction out to the edge of the -1..1 box, then slow it below ground speed.
        let edge = x.abs().max(y.abs());
        let ground = poser.motion.get(main).map_or(0., |m| m.ground_speed);
        let scale = if ground > speed { speed / ground } else { 1. };
        set(poser.move_x, x / edge * scale);
        set(poser.move_y, y / edge * scale);
    }
    clamp_values(model.params, &mut values);
    values
}

/// Clamps each value into its parameter's range; a hostile file's bounds can be NaN, which
/// clamp refuses, so such a parameter stays at 0.
fn clamp_values(params: &[PoseParam], values: &mut [f32]) {
    for (v, p) in values.iter_mut().zip(params) {
        let clamped = if p.start.is_finite() && p.end.is_finite() {
            v.clamp(p.start.min(p.end), p.start.max(p.end))
        } else {
            0.
        };
        *v = if clamped.is_finite() { clamped } else { 0. };
    }
}

/// An angle in degrees brought into -180..180.
fn wrap(deg: f32) -> f32 {
    (deg + 180.).rem_euclid(360.) - 180.
}

/// Where in its loop `main` is: by distance walked when it strides, by time when it loops in
/// place, and by seconds since it began when it plays once.
fn cycle(model: &Model<'_>, input: &AnimInput, main: usize) -> f32 {
    let Some(m) = model.poser.motion.get(main) else {
        return 0.;
    };
    if m.stride > MIN_STRIDE {
        return (input.stride / f64::from(m.stride)).rem_euclid(1.) as f32;
    }
    if m.duration <= 0. {
        return 0.;
    }
    let looping = model
        .sequences
        .get(main)
        .is_some_and(|s| s.flags & SEQ_LOOPING != 0);
    if looping {
        return (input.time / f64::from(m.duration)).rem_euclid(1.) as f32;
    }
    let seconds = if input.state == MoveState::JumpStart {
        input.jump.unwrap_or(input.since_change)
    } else {
        input.since_change
    };
    (seconds / m.duration).clamp(0., 1.)
}

/// Chains each local pose onto its parent and applies poseToBone, writing the first
/// min(bones, `MAX_BONES`, `out.len()`) matrices; any past that are left untouched.
fn model_space(bones: &[RigBone], local: &[BonePose], out: &mut [BoneMatrix]) {
    let mut world = [[[0.; 4]; 3]; MAX_BONES];
    for (b, (bone, p)) in bones.iter().zip(local).enumerate() {
        let own = pose_matrix(p.pos, p.quat);
        // Bones are parent-first; a parent at or after its child is treated as a root.
        world[b] = match bone.parent.filter(|&parent| parent < b) {
            Some(parent) => mul34(&world[parent], &own),
            None => own,
        };
    }
    for ((o, w), bone) in out.iter_mut().zip(&world[..local.len()]).zip(bones) {
        *o = mul34(w, &bone.pose_to_bone);
    }
}

#[cfg(test)]
mod tests {
    use super::test_model::{FakeClip, FakeClips, TestRig, grid, near, quat_z, seq};
    use super::*;
    use crate::hud_maker::Team;
    use crate::weapons::TfClass;

    fn input(state: MoveState) -> AnimInput {
        AnimInput {
            state,
            prev_state: state,
            slot: Some(AnimSlot::Melee),
            prev_slot: Some(AnimSlot::Melee),
            ..AnimInput::still(TfClass::Scout, Team::Red)
        }
    }

    fn two(a: &str, b: &str) -> TestRig {
        TestRig::new(
            vec![seq(a, 0), seq(b, 1)],
            FakeClips(vec![FakeClip::at([0.; 3]), FakeClip::at([10., 0., 0.])]),
        )
    }

    #[test]
    fn each_state_gets_its_sequence_and_a_missing_one_stands() {
        let rig = two("ACT_MP_STAND_MELEE", "ACT_MP_RUN_MELEE");
        assert!(near(
            &rig.root(&input(MoveState::Stand)),
            &[0., 0., 0.],
            1e-5
        ));
        assert!(near(
            &rig.root(&input(MoveState::Run)),
            &[10., 0., 0.],
            1e-5
        ));
        assert!(
            near(&rig.root(&input(MoveState::Airwalk)), &[0., 0., 0.], 1e-5),
            "no airwalk: stand"
        );
        let bare = TestRig::new(Vec::new(), FakeClips(Vec::new()));
        let m = bare.pose(&input(MoveState::Run));
        assert!(
            near(&[m[2][0][3], m[2][1][3], m[2][2][3]], &[0., 0., 20.], 1e-5),
            "bind pose {m:?}"
        );
    }

    #[test]
    fn body_yaw_and_pitch_are_the_eye_against_the_feet_negated() {
        // Root x reads body_yaw and y reads body_pitch.
        let corners = [
            [-45., -45., 0.],
            [45., -45., 0.],
            [-45., 90., 0.],
            [45., 90., 0.],
        ];
        let clips = FakeClips(corners.iter().map(|&c| FakeClip::at(c)).collect());
        let aim = grid(
            "ACT_MP_STAND_MELEE",
            [2, 2],
            [Some(1), Some(0)],
            [-45., -45.],
            [45., 90.],
            vec![0, 1, 2, 3],
        );
        let rig = TestRig::new(vec![aim], clips);
        let up = AnimInput {
            eye_yaw: 30.,
            eye_pitch: -60.,
            ..input(MoveState::Stand)
        };
        assert!(
            near(&rig.root(&up), &[-30., 60., 0.], 1e-3),
            "{:?}",
            rig.root(&up)
        );
        let down = AnimInput {
            eye_pitch: 89.,
            ..input(MoveState::Stand)
        };
        assert!(
            near(&rig.root(&down), &[0., -45., 0.], 1e-3),
            "looking down stops at -45"
        );
        let wrap = AnimInput {
            eye_yaw: 350.,
            feet_yaw: 10.,
            ..input(MoveState::Stand)
        };
        assert!(
            near(&rig.root(&wrap), &[20., 0., 0.], 1e-3),
            "the short way round"
        );
    }

    #[test]
    fn travel_sets_move_x_and_move_y_in_the_feet_frame() {
        // Root x reads move_x * 10, y reads move_y * 10; every cell strides 300 units in its 1 s loop.
        let corners = [
            [-10., -10., 0.],
            [10., -10., 0.],
            [-10., 10., 0.],
            [10., 10., 0.],
        ];
        let clips = FakeClips(
            corners
                .iter()
                .map(|&c| FakeClip {
                    stride: 300.,
                    ..FakeClip::at(c)
                })
                .collect(),
        );
        let run = grid(
            "ACT_MP_RUN_MELEE",
            [2, 2],
            [Some(2), Some(3)],
            [-1., -1.],
            [1., 1.],
            vec![0, 1, 2, 3],
        );
        let rig = TestRig::new(vec![run], clips);
        let left = AnimInput {
            velocity: [0., 300.],
            ..input(MoveState::Run)
        };
        assert!(
            near(&rig.root(&left), &[0., -10., 0.], 1e-3),
            "{:?}",
            rig.root(&left)
        );
        let slow = AnimInput {
            velocity: [150., 0.],
            ..input(MoveState::Run)
        };
        assert!(
            near(&rig.root(&slow), &[5., 0., 0.], 1e-3),
            "half the ground speed"
        );
        let diagonal = AnimInput {
            velocity: [400., 400.],
            feet_yaw: 45.,
            ..input(MoveState::Run)
        };
        assert!(
            near(&rig.root(&diagonal), &[10., 0., 0.], 1e-3),
            "straight ahead of the feet"
        );
        let still = AnimInput {
            velocity: [0.4, 0.],
            ..input(MoveState::Run)
        };
        assert!(
            near(&rig.root(&still), &[0., 0., 0.], 1e-3),
            "under 0.5 u/s the grid centres"
        );
    }

    #[test]
    fn a_moving_cycle_follows_the_stride_and_a_still_one_follows_time() {
        let clips = FakeClips(vec![
            FakeClip {
                stride: 100.,
                ..FakeClip::at([0.; 3]).moving([1., 0., 0.])
            },
            FakeClip::at([0.; 3]).moving([0., 1., 0.]),
        ]);
        let rig = TestRig::new(
            vec![seq("ACT_MP_RUN_MELEE", 0), seq("ACT_MP_STAND_MELEE", 1)],
            clips,
        );
        let run = AnimInput {
            stride: 250.,
            velocity: [300., 0.],
            ..input(MoveState::Run)
        };
        assert!(
            near(&rig.root(&run), &[5., 0., 0.], 1e-3),
            "cycle 0.5 is frame 5"
        );
        let stand = AnimInput {
            time: 12.25,
            ..input(MoveState::Stand)
        };
        assert!(
            near(&rig.root(&stand), &[0., 2.5, 0.], 1e-3),
            "12.25 s into a 1 s loop"
        );
    }

    #[test]
    fn bone_matrices_chain_parents_then_apply_pose_to_bone() {
        let clips = FakeClips(vec![FakeClip::at([1., 2., 3.]).turned(0, quat_z(90.))]);
        let mut rig = TestRig::new(vec![seq("ACT_MP_STAND_MELEE", 0)], clips);
        rig.bones[2].pose_to_bone = [[1., 0., 0., -5.], [0., 1., 0., 0.], [0., 0., 1., 0.]];
        let m = rig.pose(&input(MoveState::Stand));
        // Bone 2 sits 20 up the turned root; poseToBone's -5 along x turns to -5 along y.
        assert!(
            near(&[m[2][0][3], m[2][1][3], m[2][2][3]], &[1., -3., 23.], 1e-4),
            "{:?}",
            m[2]
        );
    }

    #[test]
    fn posing_is_pure_and_survives_nan_input() {
        let clips = FakeClips(vec![FakeClip {
            stride: 64.,
            ..FakeClip::at([1., 0., 0.]).moving([0., 1., 0.])
        }]);
        let rig = TestRig::new(vec![seq("ACT_MP_RUN_MELEE", 0)], clips);
        let run = AnimInput {
            stride: 37.5,
            velocity: [200., 10.],
            eye_yaw: 12.,
            ..input(MoveState::Run)
        };
        assert_eq!(rig.pose(&run), rig.pose(&run));
        let bad = AnimInput {
            eye_yaw: f32::NAN,
            eye_pitch: f32::INFINITY,
            feet_yaw: f32::NAN,
            velocity: [f32::NAN, f32::INFINITY],
            stride: f64::NAN,
            time: f64::INFINITY,
            since_change: f32::NAN,
            since_landed: Some(f32::NAN),
            jump: Some(f32::NAN),
            ..run
        };
        assert!(
            rig.pose(&bad)
                .iter()
                .flatten()
                .flatten()
                .all(|v| v.is_finite())
        );
        let mut short = vec![[[7.; 4]; 3]; 1];
        rig.pose_into(&run, &mut short);
        assert_eq!(
            short[0],
            rig.pose(&run)[0],
            "a short buffer gets the first bones"
        );
    }

    #[test]
    fn hostile_parameter_ranges_and_huge_angles_stay_finite() {
        let mut rig = two("ACT_MP_STAND_MELEE", "ACT_MP_RUN_MELEE");
        rig.params[1] = test_model::param("body_yaw", f32::NAN, f32::NAN);
        rig.params[0] = test_model::param("body_pitch", f32::NEG_INFINITY, 90.);
        let m = rig.pose(&input(MoveState::Stand));
        assert!(m.iter().flatten().flatten().all(|v| v.is_finite()), "{m:?}");
        // Finite ranges, so the overflowed body_yaw reaches the clamp and only the guard after it saves it.
        let fine = two("ACT_MP_STAND_MELEE", "ACT_MP_RUN_MELEE");
        let model = Model {
            bones: &fine.bones,
            params: &fine.params,
            sequences: &fine.seqs,
            clips: &fine.clips,
            poser: &fine.poser,
        };
        let huge = AnimInput {
            eye_yaw: f32::MAX,
            feet_yaw: -f32::MAX,
            eye_pitch: -f32::MAX,
            ..input(MoveState::Stand)
        };
        let values = param_values(&model, &huge, 0);
        assert!(values.iter().all(|v| v.is_finite()), "{values:?}");
    }

    #[test]
    fn a_parent_after_its_child_is_treated_as_a_root() {
        let mut rig = two("ACT_MP_STAND_MELEE", "ACT_MP_RUN_MELEE");
        rig.bones[1].parent = Some(5);
        let m = rig.pose(&input(MoveState::Stand));
        assert!(
            near(&[m[1][0][3], m[1][1][3], m[1][2][3]], &[0., 0., 10.], 1e-5),
            "{:?}",
            m[1]
        );
        assert!(
            near(&[m[2][0][3], m[2][1][3], m[2][2][3]], &[0., 0., 20.], 1e-5),
            "{:?}",
            m[2]
        );
    }

    #[test]
    fn a_fresh_change_crossfades_over_the_new_fade_in() {
        let rig = two("ACT_MP_STAND_MELEE", "ACT_MP_CROUCH_MELEE");
        let at = |since_change| AnimInput {
            prev_state: MoveState::Stand,
            since_change,
            ..input(MoveState::Crouch)
        };
        assert!(near(&rig.root(&at(0.)), &[0., 0., 0.], 1e-4));
        assert!(near(&rig.root(&at(0.1)), &[5., 0., 0.], 1e-4));
        assert!(near(&rig.root(&at(0.2)), &[10., 0., 0.], 1e-4));
        assert!(
            near(&rig.root(&at(-0.1)), &rig.root(&at(0.)), 1e-6),
            "a negative age poses as a fresh change"
        );
        let same = AnimInput {
            prev_slot: Some(AnimSlot::Primary),
            since_change: 0.05,
            ..input(MoveState::Crouch)
        };
        assert!(
            near(&rig.root(&same), &[10., 0., 0.], 1e-4),
            "a slot change onto the same sequence does not fade"
        );
    }

    #[test]
    fn the_land_layer_fades_in_plays_and_fades_out() {
        let mut rig = two("ACT_MP_STAND_MELEE", "ACT_MP_JUMP_LAND_MELEE");
        rig.seqs[1].flags = 0;
        let at = |s: f32| {
            rig.root(&AnimInput {
                since_landed: Some(s),
                ..input(MoveState::Stand)
            })[0]
        };
        for (s, want) in [(0.1, 5.), (0.5, 10.), (0.9, 5.), (1.0, 0.), (2.0, 0.)] {
            assert!((at(s) - want).abs() < 1e-3, "{s}: {}", at(s));
        }
    }
}
