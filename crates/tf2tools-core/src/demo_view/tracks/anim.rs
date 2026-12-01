//! A player's animation input at any tick, read from their run alone so a seek and a play agree.

use super::hermite::monotone_slope;
use super::{
    DemoTracks, LANDED, ON_GROUND, PlayerId, STATE_MASK, STATE_SHIFT, STRIDE_EVERY, TrackRun,
    TrackSample, player_in, run_at,
};
use crate::demo_view::anim_slots::AnimSlots;
use crate::demo_view::studio::pose::LOOKBACK_S;
use crate::demo_view::studio::{AnimInput, AnimSlot, MoveState};

/// The most weapon changes one slot lookup walks back over.
const MAX_WEAPON_WALK: usize = 64;
/// The lookback in ticks when the tick length is unusable.
pub(super) const FALLBACK_TICKS: f64 = 66.;

impl DemoTracks {
    /// Player `id`'s animation input at the fractional `tick`, or None where `at` would not draw
    /// them.
    pub fn anim_input(&self, id: PlayerId, tick: f64, slots: &AnimSlots) -> Option<AnimInput> {
        let track = self.players.iter().find(|p| p.entity == id.0)?;
        let (run, i) = run_at(track, tick)?;
        let player = player_in(track, run, i, tick);
        // An unusable tick length falls back to 66 ticks a second, so nothing divides by zero.
        let spt = if self.seconds_per_tick.is_finite() && self.seconds_per_tick > 0. {
            f64::from(self.seconds_per_tick)
        } else {
            1. / FALLBACK_TICKS
        };
        let back = f64::from(LOOKBACK_S) / spt;
        let s = &run.samples;
        let age = |from: u32| (((tick - f64::from(from)) * spt) as f32).min(LOOKBACK_S);
        let inside = |at: u32| f64::from(at) >= tick - back;

        let state = state_of(&s[i]);
        let (slot, slot_change) = slot_at(run, tick, slots, &inside);
        // The last change at or before the tick names the weapon, however long ago it came.
        let held = run.weapons.partition_point(|w| f64::from(w.tick) <= tick);
        let weapon = held.checked_sub(1).map(|k| run.weapons[k].defindex);
        // The latest sample inside the lookback whose state differs from the one before it.
        let state_change = (1..=i)
            .rev()
            .take_while(|&k| inside(s[k].tick))
            .find(|&k| state_of(&s[k]) != state_of(&s[k - 1]))
            .map(|k| (s[k].tick, state_of(&s[k - 1])));
        // The later change sets the crossfade; the other half keeps its value now.
        let (prev_state, prev_slot, since_change) = match (state_change, slot_change) {
            (Some((a, st)), Some((b, sl))) if a == b => (st, sl, age(a)),
            (Some((a, st)), Some((b, _))) if a > b => (st, slot, age(a)),
            (Some((a, st)), None) => (st, slot, age(a)),
            (_, Some((b, sl))) => (state, sl, age(b)),
            (None, None) => (state, slot, LOOKBACK_S),
        };

        let jumping =
            |x: &TrackSample| matches!(state_of(x), MoveState::JumpStart | MoveState::JumpFloat);
        let jump = jumping(&s[i]).then(|| {
            let mut k = i;
            while k > 0 && jumping(&s[k - 1]) && inside(s[k - 1].tick) {
                k -= 1;
            }
            if k > 0 && jumping(&s[k - 1]) {
                LOOKBACK_S
            } else {
                age(s[k].tick)
            }
        });
        let since_landed = (0..=i)
            .rev()
            .take_while(|&k| inside(s[k].tick))
            .find(|&k| s[k].flags & LANDED != 0)
            .map(|k| age(s[k].tick));

        let next = s.get(i + 1);
        let frac = next.map_or(0., |n| {
            (tick - f64::from(s[i].tick)) / f64::from(n.tick - s[i].tick)
        });
        Some(AnimInput {
            class: run.class,
            team: run.team,
            feet: player.feet(),
            feet_yaw: feet_yaw(&s[i], next, frac as f32),
            eye_yaw: player.yaw(),
            eye_pitch: player.pitch(),
            velocity: velocity(s, i, tick, spt),
            ducked: player.ducked(),
            on_ground: s[i].flags & ON_GROUND != 0,
            jump,
            slot,
            weapon,
            stride: stride(run, i, frac),
            time: tick * spt,
            state,
            prev_state,
            prev_slot,
            since_change,
            since_landed,
        })
    }
}

fn state_of(s: &TrackSample) -> MoveState {
    MoveState::from_bits((s.flags & STATE_MASK) >> STATE_SHIFT)
}

// The slot held at `tick`, from the latest weapon the class knows, and the latest change inside
// the lookback from one known slot to a different one, as its tick and the slot before it.
fn slot_at(
    run: &TrackRun,
    tick: f64,
    slots: &AnimSlots,
    inside: &dyn Fn(u32) -> bool,
) -> (Option<AnimSlot>, Option<(u32, Option<AnimSlot>)>) {
    let held = run.weapons.partition_point(|w| f64::from(w.tick) <= tick);
    let mut now = None;
    let mut later: Option<(u32, AnimSlot)> = None;
    for w in run.weapons[..held].iter().rev().take(MAX_WEAPON_WALK) {
        let Some(slot) = slots.slot(w.defindex, run.class) else {
            continue;
        };
        match later {
            None => now = Some(slot),
            Some((at, after)) if after != slot => return (now, Some((at, Some(slot)))),
            Some(_) => {}
        }
        // A known weapon from before the lookback can only be the slot before a change.
        if !inside(w.tick) {
            break;
        }
        later = Some((w.tick, slot));
    }
    (now, None)
}

// The body yaw between samples `a` and `b` along the short arc, in degrees -180..180.
fn feet_yaw(a: &TrackSample, b: Option<&TrackSample>, t: f32) -> f32 {
    let from = f32::from(a.feet_yaw) / 100.;
    let Some(b) = b else {
        return from;
    };
    let turn = (f32::from(b.feet_yaw) / 100. - from + 180.).rem_euclid(360.) - 180.;
    (from + turn * t + 180.).rem_euclid(360.) - 180.
}

// The horizontal velocity in units/s: the slope of the same cubic `player_at` blends the feet
// with, zero on the held last sample.
fn velocity(s: &[TrackSample], i: usize, tick: f64, spt: f64) -> [f32; 2] {
    if i + 1 >= s.len() {
        return [0.; 2];
    }
    let window = &s[i.saturating_sub(1)..=(i + 2).min(s.len() - 1)];
    let w = window.len();
    let mut xs = [0f64; 4];
    for (x, k) in xs.iter_mut().zip(window) {
        *x = f64::from(k.tick);
    }
    [0, 1].map(|c| {
        let mut ys = [0f64; 4];
        for (y, k) in ys.iter_mut().zip(window) {
            *y = f64::from(k.feet[c]);
        }
        (monotone_slope(&xs[..w], &ys[..w], tick) / spt) as f32
    })
}

// Units walked from the run's start: the checkpoint at or before sample `i`, the steps from it
// to `i`, and `frac` of the step after.
fn stride(run: &TrackRun, i: usize, frac: f64) -> f64 {
    let s = &run.samples;
    let step = |k: usize| {
        f64::from(s[k + 1].feet[0] - s[k].feet[0]).hypot(f64::from(s[k + 1].feet[1] - s[k].feet[1]))
    };
    let c = i / STRIDE_EVERY;
    let base = run.strides.get(c).copied().unwrap_or(0.);
    let walked: f64 = (c * STRIDE_EVERY..i).map(step).sum();
    let partial = if i + 1 < s.len() { frac * step(i) } else { 0. };
    base + walked + partial
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_view::anim_slots::AnimSlots;
    use crate::demo_view::studio::pose::test_model::{FakeClip, FakeClips, TestRig, seq};
    use crate::demo_view::studio::{AnimSlot, MoveState};
    use crate::demo_view::test_support::{self, SPT};
    use crate::hud_maker::Team;
    use crate::weapons::TfClass;

    const SLOTS: &str = r#""items_game" { "items" {
        "13" { "item_slot" "primary" }
        "23" { "item_slot" "secondary" }
    } }"#;

    fn slots() -> AnimSlots {
        AnimSlots::from_items_game(SLOTS)
    }

    // Player 1 runs along +x at 5 units a tick for `n` ticks, holding `weapon(t)`.
    fn runner(n: u32, weapon: impl Fn(u32) -> Option<u32>) -> DemoTracks {
        test_support::tracks(
            (0..n)
                .map(|t| {
                    let mut r = test_support::row(1, [100. + 5. * t as f32, 0., 64.], 0.);
                    r.weapon = weapon(t);
                    (t, vec![r])
                })
                .collect(),
        )
    }

    #[test]
    fn nothing_is_posed_off_a_run_or_for_an_unknown_player() {
        let t = runner(10, |_| Some(13));
        assert!(t.anim_input(PlayerId(1), 5., &slots()).is_some());
        assert!(t.anim_input(PlayerId(1), 10., &slots()).is_none());
        assert!(t.anim_input(PlayerId(2), 5., &slots()).is_none());
        assert!(t.anim_input(PlayerId(1), f64::NAN, &slots()).is_none());
    }

    #[test]
    fn the_input_names_the_active_defindex_even_without_a_slot() {
        let t = runner(100, |t| match t {
            0..20 => None,
            20..40 => Some(13),
            _ => Some(999),
        });
        let at = |k: f64| {
            t.anim_input(PlayerId(1), k, &slots())
                .expect("alive")
                .weapon()
        };
        assert_eq!(at(10.), None, "not named yet");
        assert_eq!(at(39.5), Some(13));
        assert_eq!(at(40.), Some(999), "a defindex with no slot is still named");
        assert_eq!(at(99.), Some(999), "no lookback limit");
        assert_eq!(AnimInput::still(TfClass::Scout, Team::Red).weapon(), None);
    }

    #[test]
    fn a_runner_moves_at_its_track_speed_and_its_stride_grows() {
        let t = runner(100, |_| Some(13));
        let a = t.anim_input(PlayerId(1), 50.5, &slots()).expect("alive");
        assert_eq!(a.state(), MoveState::Run);
        assert!(
            (a.velocity()[0] - 5. / SPT).abs() < 1e-2 && a.velocity()[1].abs() < 1e-6,
            "{:?}",
            a.velocity()
        );
        assert!((a.stride() - 252.5).abs() < 1e-9, "{}", a.stride());
        assert_eq!(a.slot(), Some(AnimSlot::Primary));
        assert_eq!(
            (a.class(), a.team(), a.on_ground()),
            (TfClass::Soldier, Team::Blue, true)
        );
        assert!((a.feet()[0] - 352.5).abs() < 1e-3);
        assert!((a.time() - 50.5 * f64::from(SPT)).abs() < 1e-12);
    }

    #[test]
    fn a_weapon_switch_changes_the_slot_and_starts_a_crossfade() {
        let t = runner(150, |t| Some(if t < 40 { 13 } else { 23 }));
        let a = t.anim_input(PlayerId(1), 45., &slots()).expect("alive");
        assert_eq!(
            (a.slot(), a.prev_slot()),
            (Some(AnimSlot::Secondary), Some(AnimSlot::Primary))
        );
        assert_eq!(
            (a.state(), a.prev_state()),
            (MoveState::Run, MoveState::Run)
        );
        assert!((a.since_change() - 5. * SPT).abs() < 1e-6);
        let later = t.anim_input(PlayerId(1), 140., &slots()).expect("alive");
        assert_eq!(
            later.since_change(),
            LOOKBACK_S,
            "past the lookback nothing fades"
        );
        assert_eq!(later.prev_slot(), Some(AnimSlot::Secondary));
    }

    #[test]
    fn an_unknown_weapon_keeps_the_slot_before_it() {
        let t = runner(100, |t| Some(if t < 40 { 23 } else { 999 }));
        let a = t.anim_input(PlayerId(1), 45., &slots()).expect("alive");
        assert_eq!(a.slot(), Some(AnimSlot::Secondary));
        assert_eq!(
            a.since_change(),
            LOOKBACK_S,
            "neither an unknown weapon nor the first one is a change"
        );
        let none = runner(10, |_| None)
            .anim_input(PlayerId(1), 5., &slots())
            .expect("alive");
        assert_eq!(none.slot(), None);
    }

    #[test]
    fn a_landing_reports_its_age_and_a_jump_reports_its_own() {
        let t = test_support::tracks(test_support::jump_rows());
        let mid = t.anim_input(PlayerId(1), 20., &slots()).expect("alive");
        assert_eq!(mid.state(), MoveState::JumpStart);
        assert!((mid.jump().expect("jumping") - 10. * SPT).abs() < 1e-6);
        assert!(!mid.on_ground());
        let after = t.anim_input(PlayerId(1), 70., &slots()).expect("alive");
        assert!((after.since_landed().expect("landed") - 10. * SPT).abs() < 1e-6);
        assert_eq!(
            (after.state(), after.prev_state()),
            (MoveState::Stand, MoveState::JumpFloat)
        );
        assert!((after.since_change() - 10. * SPT).abs() < 1e-6);
        assert!(
            t.anim_input(PlayerId(1), 5., &slots())
                .expect("alive")
                .since_landed()
                .is_none()
        );
    }

    #[test]
    fn the_slot_switches_on_the_tick_the_weapon_changes() {
        let t = runner(100, |t| Some(if t < 40 { 13 } else { 23 }));
        let slot = |k: f64| {
            t.anim_input(PlayerId(1), k, &slots())
                .expect("alive")
                .slot()
        };
        assert_eq!(slot(39.9), Some(AnimSlot::Primary));
        assert_eq!(slot(40.), Some(AnimSlot::Secondary));
        assert_eq!(slot(40.5), Some(AnimSlot::Secondary));
    }

    #[test]
    fn a_jump_starts_and_lands_on_its_own_samples() {
        let t = test_support::tracks(test_support::jump_rows());
        let state = |k: f64| {
            t.anim_input(PlayerId(1), k, &slots())
                .expect("alive")
                .state()
        };
        assert_eq!(state(9.5), MoveState::Stand);
        assert_eq!(state(10.), MoveState::JumpStart, "the first jumping sample");
        assert_eq!(state(59.5), MoveState::JumpFloat);
        assert_eq!(state(60.), MoveState::Stand, "the landing sample");
    }

    #[test]
    fn a_repeated_tick_never_puts_two_samples_on_one_tick() {
        // A frame repeating tick 20 in place has no speed for the teleport guard to catch, so
        // only the builder's tick guard keeps a zero-length segment out of the run.
        let frames = (0..40u32)
            .flat_map(|t| {
                let r = (
                    t,
                    vec![test_support::row(1, [100. + 5. * t as f32, 0., 64.], 0.)],
                );
                let again = (t == 20).then(|| r.clone());
                std::iter::once(r).chain(again)
            })
            .collect();
        let t = test_support::tracks(frames);
        for run in &t.players[0].runs {
            let s = &run.samples;
            assert!(
                s.windows(2).all(|w| w[0].tick < w[1].tick),
                "ticks strictly increase"
            );
        }
        for k in [19.5, 20., 20.5] {
            let a = t.anim_input(PlayerId(1), k, &slots()).expect("alive");
            assert!(
                a.stride().is_finite() && a.feet_yaw().is_finite(),
                "tick {k}"
            );
            assert!(a.velocity().iter().all(|v| v.is_finite()), "tick {k}");
        }
    }

    #[test]
    fn seeking_and_playing_reach_the_same_inputs_and_poses() {
        let mut rows = test_support::jump_rows();
        for (t, row) in &mut rows {
            row[0].weapon = Some(if *t < 50 { 13 } else { 23 });
        }
        let t = test_support::tracks(rows);
        let slots = slots();
        let clips = FakeClips(vec![
            FakeClip::at([0.; 3]).moving([0., 1., 0.]),
            FakeClip {
                stride: 80.,
                ..FakeClip::at([1., 0., 0.]).moving([1., 0., 0.])
            },
            FakeClip::at([2., 0., 0.]),
        ]);
        let mut land = seq("ACT_MP_JUMP_LAND_SECONDARY", 2);
        land.flags = 0;
        let rig = TestRig::new(
            vec![
                seq("ACT_MP_STAND_PRIMARY", 0),
                seq("ACT_MP_JUMP_START_PRIMARY", 1),
                seq("ACT_MP_STAND_SECONDARY", 1),
                land,
            ],
            clips,
        );
        let ticks: Vec<f64> = (0..400).map(|i| f64::from(i) * 0.2475).collect();
        let played: Vec<_> = ticks
            .iter()
            .map(|&k| {
                t.anim_input(PlayerId(1), k, &slots)
                    .map(|a| (a, rig.pose(&a)))
            })
            .collect();
        assert!(
            played.iter().flatten().all(|(_, m)| m
                .iter()
                .flatten()
                .flatten()
                .all(|v| v.is_finite())),
            "NaN never equals"
        );
        let mut order: Vec<usize> = (0..ticks.len()).rev().collect();
        order.rotate_left(137);
        for i in order {
            let seek = t
                .anim_input(PlayerId(1), ticks[i], &slots)
                .map(|a| (a, rig.pose(&a)));
            assert_eq!(seek, played[i], "tick {}", ticks[i]);
        }
    }
}
