//! Feet yaw, movement states and stride checkpoints derived from a run's samples.

use super::{
    DUCKED, JUMPING, LANDED, ON_GROUND, STATE_MASK, STATE_SHIFT, STRIDE_EVERY, TAUNTING, TrackRun,
    TrackSample, hermite,
};
use crate::demo_view::studio::MoveState;
use crate::demo_view::studio::pose::MOVE_SPEED;

use super::anim::FALLBACK_TICKS;

/// How fast the feet turn toward their goal at full stretch, in degrees a second.
pub(crate) const TURN_RATE: f32 = 720.;
/// Above this 3D speed, in units/s, the feet goal is the eye yaw (SDK `ComputePoseParam_AimYaw`).
pub(crate) const FEET_FOLLOW_SPEED: f32 = 1.0;
/// How far the eye may turn from a standing body's goal before the goal steps after it.
pub(crate) const MAX_BODY_YAW: f32 = 45.;
/// A rise faster than this, in units/s, is a launch the body airwalks through.
const AIRWALK_RISE: f32 = 300.;
/// A jump touching ground sooner than this after its start is still taking off.
const JUMP_LAND_AFTER_S: f32 = 0.2;
/// A jump older than this floats.
const JUMP_FLOAT_AFTER_S: f32 = 0.5;

/// Fills every sample's feet yaw, state bits and landing mark, and the run's checkpoints.
pub(crate) fn annotate(run: &mut TrackRun, seconds_per_tick: f32) {
    // An unusable tick length falls back to 66 ticks a second, as `anim_input` does, so a jump
    // still ages and a velocity never divides by zero.
    let seconds_per_tick = if seconds_per_tick.is_finite() && seconds_per_tick > 0. {
        seconds_per_tick
    } else {
        (1. / FALLBACK_TICKS) as f32
    };
    run.strides.clear();
    let Some(first) = run.samples.first() else {
        return;
    };
    let eye0 = f32::from(first.yaw) / 100.;
    let (mut feet, mut goal) = (eye0, eye0);
    let (mut airwalking, mut jump, mut was_jumping) = (false, None::<u32>, false);
    let mut walked = 0f64;
    run.strides
        .reserve_exact(run.samples.len().div_ceil(STRIDE_EVERY));
    for k in 0..run.samples.len() {
        let v = knot_velocity(&run.samples, k, seconds_per_tick);
        let s = run.samples[k];
        let prev = run.samples[k.saturating_sub(1)];
        let dt = (s.tick - prev.tick) as f32 * seconds_per_tick;
        walked += f64::from(s.feet[0] - prev.feet[0]).hypot(f64::from(s.feet[1] - prev.feet[1]));
        if k % STRIDE_EVERY == 0 {
            run.strides.push(walked);
        }

        // A moving body faces where it looks; a standing one keeps its goal until the eye
        // pulls past the body limit, then steps after it. The feet chase the goal, slower
        // as they close in.
        let eye = f32::from(s.yaw) / 100.;
        if (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt() > FEET_FOLLOW_SPEED {
            goal = eye;
        } else {
            let off = wrap(goal - eye);
            if off.abs() > MAX_BODY_YAW {
                goal = wrap(goal - MAX_BODY_YAW.copysign(off));
            }
        }
        let d = wrap(goal - feet);
        let step = d
            .abs()
            .min(TURN_RATE * dt * (d.abs() / 60.).clamp(0.01, 1.));
        feet = wrap(feet + step.copysign(d));

        let flag = |bit: u8| s.flags & bit != 0;
        if flag(JUMPING) && !was_jumping {
            jump = Some(s.tick);
        }
        was_jumping = flag(JUMPING);
        let (state, landed) = movement(&s, v, seconds_per_tick, &mut airwalking, &mut jump);

        let out = &mut run.samples[k];
        out.feet_yaw = (feet * 100.).round() as i16;
        out.flags = (out.flags & !(STATE_MASK | LANDED))
            | (state.bits() << STATE_SHIFT)
            | if landed { LANDED } else { 0 };
    }
}

// The sample's state and whether a landing starts on it: a taunt stands, a fast rise airwalks
// until the ground, a jump starts then floats until it lands, and otherwise the feet's speed and
// the crouch pick it.
fn movement(
    s: &TrackSample,
    v: [f32; 3],
    seconds_per_tick: f32,
    airwalking: &mut bool,
    jump: &mut Option<u32>,
) -> (MoveState, bool) {
    let flag = |bit: u8| s.flags & bit != 0;
    let mut landed = false;
    let mut state = None;
    if flag(TAUNTING) {
        state = Some(MoveState::Stand);
        *airwalking = false;
        *jump = None;
    } else if !flag(DUCKED) && (v[2] > AIRWALK_RISE || *airwalking) {
        if !flag(ON_GROUND) {
            state = Some(MoveState::Airwalk);
            *airwalking = true;
        } else if *airwalking {
            *airwalking = false;
            landed = true;
        }
    } else if let Some(start) = *jump {
        let since = (s.tick - start) as f32 * seconds_per_tick;
        if flag(ON_GROUND) && since > JUMP_LAND_AFTER_S {
            *jump = None;
            landed = true;
        } else if since > JUMP_FLOAT_AFTER_S {
            state = Some(MoveState::JumpFloat);
        } else {
            state = Some(MoveState::JumpStart);
        }
    }
    let moving = v[0].hypot(v[1]) > MOVE_SPEED;
    let state = state.unwrap_or(match (flag(DUCKED), moving) {
        (true, true) => MoveState::CrouchWalk,
        (true, false) => MoveState::Crouch,
        (false, true) => MoveState::Run,
        (false, false) => MoveState::Stand,
    });
    (state, landed)
}

/// The world velocity at sample `k` in units/s: the slope `player_at`'s monotone cubic has at
/// that knot, which is the Hermite tangent there and needs only the knot's two neighbours.
pub(crate) fn knot_velocity(samples: &[TrackSample], k: usize, seconds_per_tick: f32) -> [f32; 3] {
    if samples.len() < 2 || k >= samples.len() {
        return [0.; 3];
    }
    let lo = k.saturating_sub(1);
    let window = &samples[lo..=(k + 1).min(samples.len() - 1)];
    let w = window.len();
    let mut xs = [0f64; 3];
    for (x, s) in xs.iter_mut().zip(window) {
        *x = f64::from(s.tick);
    }
    [0, 1, 2].map(|c| {
        let mut ys = [0f64; 3];
        for (y, s) in ys.iter_mut().zip(window) {
            *y = f64::from(s.feet[c]);
        }
        (hermite::tangent(&xs[..w], &ys[..w], w, k - lo) / f64::from(seconds_per_tick)) as f32
    })
}

// An angle in degrees wrapped to -180..180; an angle already in range skips the slow
// `rem_euclid`, which would return it unchanged.
fn wrap(a: f32) -> f32 {
    let x = a + 180.;
    let x = if (0. ..360.).contains(&x) {
        x
    } else {
        x.rem_euclid(360.)
    };
    x - 180.
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_view::studio::MoveState;
    use crate::demo_view::test_support::{self, SPT};
    use crate::demo_view::tracks::{DemoTracks, TAUNTING, TrackSample};

    fn run(t: &DemoTracks) -> &TrackRun {
        &t.players[0].runs[0]
    }

    fn state(s: &TrackSample) -> MoveState {
        MoveState::from_bits((s.flags & STATE_MASK) >> STATE_SHIFT)
    }

    fn deg(c: i16) -> f32 {
        f32::from(c) / 100.
    }

    fn turn(a: f32, b: f32) -> f32 {
        ((b - a + 180.).rem_euclid(360.) - 180.).abs()
    }

    #[test]
    fn a_track_sample_is_still_24_bytes() {
        assert_eq!(size_of::<TrackSample>(), 24);
    }

    #[test]
    fn feet_yaw_never_turns_faster_than_the_filter_allows() {
        // Spinning 20 degrees a tick, standing for 100 ticks and then running.
        let frames = (0..200u32)
            .map(|t| {
                let x = 100. + if t >= 100 { 5. * (t - 100) as f32 } else { 0. };
                (
                    t,
                    vec![test_support::row(1, [x, 0., 64.], (20 * t) as f32 % 360.)],
                )
            })
            .collect();
        let t = test_support::tracks(frames);
        let limit = TURN_RATE * SPT + 0.011;
        for w in run(&t).samples.windows(2) {
            let step = turn(deg(w[0].feet_yaw), deg(w[1].feet_yaw));
            assert!(step <= limit, "tick {}: {step}", w[1].tick);
        }
    }

    #[test]
    fn standing_feet_hold_within_45_degrees_and_moving_feet_meet_the_eye() {
        let frames = (0..200u32)
            .map(|t| {
                let x = if t < 100 {
                    100.
                } else {
                    100. + 3. * (t - 100) as f32
                };
                (
                    t,
                    vec![test_support::row(
                        1,
                        [x, 0., 64.],
                        if t < 10 { 0. } else { 90. },
                    )],
                )
            })
            .collect();
        let t = test_support::tracks(frames);
        let s = &run(&t).samples;
        assert!(
            (deg(s[90].feet_yaw) - 45.).abs() < 0.02,
            "standing feet {}",
            deg(s[90].feet_yaw)
        );
        assert!(
            (deg(s[199].feet_yaw) - 90.).abs() < 0.5,
            "walking feet {}",
            deg(s[199].feet_yaw)
        );
    }

    #[test]
    fn a_jump_starts_floats_and_lands() {
        let t = test_support::tracks(test_support::jump_rows());
        let s = &run(&t).samples;
        assert_eq!(state(&s[5]), MoveState::Stand);
        assert_eq!(state(&s[12]), MoveState::JumpStart);
        assert_eq!(state(&s[44]), MoveState::JumpFloat, "past 0.5 s");
        assert_eq!(state(&s[61]), MoveState::Stand);
        let landed: Vec<u32> = s
            .iter()
            .filter(|x| x.flags & LANDED != 0)
            .map(|x| x.tick)
            .collect();
        assert_eq!(landed, [60]);
    }

    #[test]
    fn an_unusable_tick_length_still_lets_a_jump_float_and_land() {
        let t = test_support::tracks(test_support::jump_rows());
        for bad in [f32::NAN, 0., -1., f32::INFINITY] {
            let mut r = run(&t).clone();
            annotate(&mut r, bad);
            let s = &r.samples;
            assert_eq!(state(&s[44]), MoveState::JumpFloat, "{bad}");
            assert_eq!(state(&s[61]), MoveState::Stand, "{bad}");
        }
    }

    #[test]
    fn a_fast_rise_airwalks_until_it_lands() {
        let frames = (0..80u32)
            .map(|t| {
                let mut r = test_support::row(1, [100., 0., 64.], 0.);
                if (10..40).contains(&t) {
                    r.feet[2] = 64. + 8. * (t - 10) as f32;
                    r.on_ground = false;
                } else if (40..50).contains(&t) {
                    r.feet[2] = 304. - 24. * (t - 40) as f32;
                    r.on_ground = false;
                }
                (t, vec![r])
            })
            .collect();
        let t = test_support::tracks(frames);
        let s = &run(&t).samples;
        assert_eq!(state(&s[20]), MoveState::Airwalk);
        assert_eq!(
            state(&s[45]),
            MoveState::Airwalk,
            "airwalk holds while falling"
        );
        assert_eq!(state(&s[60]), MoveState::Stand);
        let landed: Vec<u32> = s
            .iter()
            .filter(|x| x.flags & LANDED != 0)
            .map(|x| x.tick)
            .collect();
        assert_eq!(landed, [50]);
    }

    #[test]
    fn crouching_walking_and_taunting_pick_their_states() {
        let frames = (0..40u32)
            .map(|t| {
                let mut r =
                    test_support::row(1, [100. + 3. * t.saturating_sub(5) as f32, 0., 64.], 0.);
                r.ducked = t < 20;
                r.taunting = t >= 30;
                (t, vec![r])
            })
            .collect();
        let t = test_support::tracks(frames);
        let s = &run(&t).samples;
        assert_eq!(state(&s[2]), MoveState::Crouch);
        assert_eq!(state(&s[10]), MoveState::CrouchWalk);
        assert_eq!(state(&s[25]), MoveState::Run);
        assert_eq!(state(&s[35]), MoveState::Stand, "a taunt stands");
        assert_ne!(s[35].flags & TAUNTING, 0);
    }

    #[test]
    fn half_a_unit_a_second_divides_standing_from_running() {
        let at = |speed: f32| {
            let frames = (0..100u32)
                .map(|t| {
                    (
                        t,
                        vec![test_support::row(
                            1,
                            [100. + speed * SPT * t as f32, 0., 64.],
                            0.,
                        )],
                    )
                })
                .collect();
            let t = test_support::tracks(frames);
            state(&run(&t).samples[50])
        };
        assert_eq!(at(0.3), MoveState::Stand);
        assert_eq!(at(1.0), MoveState::Run);
    }

    #[test]
    fn stride_checkpoints_hold_the_distance_every_64_samples() {
        let frames = (0..200u32)
            .map(|t| {
                (
                    t,
                    vec![test_support::row(
                        1,
                        [100. + 3. * t as f32, 4. * t as f32, 64.],
                        0.,
                    )],
                )
            })
            .collect();
        let t = test_support::tracks(frames);
        assert_eq!(run(&t).strides, [0., 320., 640., 960.]);
    }

    #[test]
    fn knot_velocity_is_the_blended_curve_slope_at_each_knot() {
        // Uneven ticks with runs, stops and turns, so every tangent branch is taken.
        let ticks = [3u32, 4, 6, 7, 10, 11, 12, 15, 16, 20];
        let xs = [0f32, 5., 5., 9., 2., -4., -4., 1., 30., 31.];
        let samples: Vec<TrackSample> = ticks
            .iter()
            .zip(xs)
            .map(|(&t, x)| super::super::pack_sample(t, [x, x * 0.5 - 3., -x], 0., 0., 64., false))
            .collect();
        for n in 1..=samples.len() {
            let s = &samples[..n];
            for k in 0..n {
                assert_eq!(knot_velocity(s, k, SPT), windowed(s, k, SPT), "n {n} k {k}");
            }
        }
    }

    // The slope of the four-sample monotone cubic `player_at` blends, read at knot `k`.
    fn windowed(samples: &[TrackSample], k: usize, spt: f32) -> [f32; 3] {
        if samples.len() < 2 {
            return [0.; 3];
        }
        let i = k.min(samples.len() - 2);
        let window = &samples[i.saturating_sub(1)..=(i + 2).min(samples.len() - 1)];
        let xs: Vec<f64> = window.iter().map(|s| f64::from(s.tick)).collect();
        let at = f64::from(samples[k].tick);
        [0, 1, 2].map(|c| {
            let ys: Vec<f64> = window.iter().map(|s| f64::from(s.feet[c])).collect();
            (hermite::monotone_slope(&xs, &ys, at) / f64::from(spt)) as f32
        })
    }

    #[test]
    fn wrap_matches_the_plain_remainder_everywhere() {
        let plain = |a: f32| (a + 180.).rem_euclid(360.) - 180.;
        let mut a = -1000f32;
        while a < 1000. {
            assert_eq!(wrap(a).to_bits(), plain(a).to_bits(), "{a}");
            a += 0.37;
        }
        for a in [-180., 180., 179.99999, -180.00002, 0., -0., 540., f32::NAN] {
            assert_eq!(wrap(a).to_bits(), plain(a).to_bits(), "{a}");
        }
    }
}
