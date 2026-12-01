//! A player's first-person view input at any tick: the held weapon, its switch and the latest
//! weapon actions, read from the tracks alone so a seek and a play agree.

use super::anim::FALLBACK_TICKS;
use super::{
    ActionKind, DemoTracks, FollowPose, GAP_HOLD, PlayerId, PlayerTrack, TAUNTING, TrackRun,
    WeaponAction, run_at, run_index_at,
};
use crate::demo_view::anim_slots::AnimSlots;
use crate::demo_view::studio::pose::view_table::VIEW_LOOKBACK_S;
use crate::demo_view::studio::pose::{MAX_ACTION_WALK, MAX_VIEW_EVENTS};
use crate::demo_view::studio::{ViewAction, ViewEvent, ViewInput};

/// The most earlier runs a switch is carried back through across dropped frames.
const MAX_RUN_CARRY: usize = 8;

impl DemoTracks {
    /// Player `id`'s first-person view input at `tick`; None for an unknown player or a NaN tick.
    pub fn view_input(&self, id: PlayerId, tick: f64, slots: &AnimSlots) -> Option<ViewInput> {
        let track = self.players.iter().find(|p| p.entity == id.0)?;
        let (alive, pose) = match self.eye_at(id, tick) {
            FollowPose::Alive(pose) => (true, pose),
            FollowPose::Dead(pose) => (false, pose),
            FollowPose::Absent => return None,
        };
        // An unusable tick length falls back to 66 ticks a second, as the body's input does.
        let spt = if self.seconds_per_tick.is_finite() && self.seconds_per_tick > 0. {
            f64::from(self.seconds_per_tick)
        } else {
            1. / FALLBACK_TICKS
        };
        let age = |at: u32| ((tick - f64::from(at)) * spt) as f32;
        let found = run_index_at(track, tick);
        let held = found.and_then(|r| {
            let run = &track.runs[r];
            let k = run.weapons.partition_point(|w| f64::from(w.tick) <= tick);
            Some((r, k.checked_sub(1)?))
        });
        let defindex = held.map(|(r, k)| track.runs[r].weapons[k].defindex);
        let mut view = ViewInput {
            class: pose.class(),
            team: pose.team(),
            defindex,
            slot: defindex.and_then(|d| slots.slot(d, pose.class())),
            eye: pose.eye(),
            yaw: pose.yaw(),
            pitch: pose.pitch(),
            time: tick * spt,
            since_switch: None,
            events: [ViewEvent::new(ViewAction::Idle, 0, 0.); MAX_VIEW_EVENTS],
            len: 0,
            hidden: true,
        };
        // A dead player shows no arms, so they need no switch and no events.
        let (true, Some(r)) = (alive, found) else {
            return Some(view);
        };
        let run = &track.runs[r];
        // Inside the run its sample at the tick; in a short gap the last one, which eye_at holds.
        let sample = run_at(track, tick).map_or(run.samples.last(), |(run, i)| run.samples.get(i));
        let zoomed = run.zoomed.partition_point(|&(at, _)| f64::from(at) <= tick);
        let zoomed = zoomed.checked_sub(1).is_some_and(|z| run.zoomed[z].1);
        let taunting = sample.is_some_and(|s| s.flags & TAUNTING != 0);
        view.hidden = zoomed || taunting;

        let (oldest, switch) = match held {
            Some((r, k)) => {
                let (oldest, k) = self.carry_back(track, r, k);
                let at = track.runs[oldest].weapons[k].tick;
                (oldest, Some(at))
            }
            None => (r, None),
        };
        view.since_switch = switch.map(age).filter(|&s| s <= VIEW_LOOKBACK_S);

        // Walk the actions after the switch newest first, across the carried runs, then fold
        // them oldest first so a FireStart is seen before the fires and FireEnd it frames.
        let from = switch.unwrap_or(0);
        let mut walked = [WeaponAction {
            tick: 0,
            kind: ActionKind::Fire,
        }; MAX_ACTION_WALK];
        let mut n = 0;
        // Only the posed run holds actions after the tick; a binary search skips them.
        let posed = &track.runs[r].actions;
        let upto = posed.partition_point(|a| f64::from(a.tick) <= tick);
        let newest_first = posed[..upto]
            .iter()
            .rev()
            .chain(
                (oldest..r)
                    .rev()
                    .flat_map(|q| track.runs[q].actions.iter().rev()),
            )
            .take_while(|a| a.tick >= from)
            .take(MAX_ACTION_WALK);
        for a in newest_first {
            walked[n] = *a;
            n += 1;
        }
        let mut emitted = [(ViewAction::Idle, 0u32); MAX_ACTION_WALK];
        let mut m = 0;
        let mut open: Option<u32> = None;
        for a in walked[..n].iter().rev() {
            let action = match a.kind {
                ActionKind::Fire if open.is_some() => None,
                ActionKind::Fire => Some(ViewAction::Fire),
                ActionKind::AltFire => Some(ViewAction::AltFire),
                ActionKind::Reload => Some(ViewAction::Reload),
                ActionKind::ReloadLoop => Some(ViewAction::ReloadLoop),
                ActionKind::ReloadEnd => None,
                ActionKind::FireStart => {
                    open = Some(a.tick);
                    Some(ViewAction::FireLoop)
                }
                ActionKind::FireEnd => open.take().map(|_| ViewAction::Idle),
            };
            if let Some(action) = action {
                emitted[m] = (action, a.tick);
                m += 1;
            }
        }
        // Old events are forgotten, except a loop still running, which keeps its true age.
        let kept = emitted[..m].iter().rev().filter(|&&(action, at)| {
            age(at) <= VIEW_LOOKBACK_S || (action == ViewAction::FireLoop && open == Some(at))
        });
        for (slot, &(action, at)) in view.events.iter_mut().zip(kept) {
            *slot = ViewEvent::new(action, at, age(at));
            view.len += 1;
        }
        Some(view)
    }

    // Follows the switch `k` of run `r` back while it only restarts an earlier run split off by a
    // dropped frame, so the draw and the actions in flight carry over; returns the run and change.
    fn carry_back(&self, track: &PlayerTrack, mut r: usize, mut k: usize) -> (usize, usize) {
        let usable = self.seconds_per_tick.is_finite() && self.seconds_per_tick > 0.;
        for _ in 0..MAX_RUN_CARRY {
            let run = &track.runs[r];
            let Some(prev) = r.checked_sub(1).map(|p| &track.runs[p]) else {
                break;
            };
            let continues = |prev: &TrackRun| {
                let (Some(first), Some(last)) = (run.samples.first(), prev.samples.last()) else {
                    return false;
                };
                let gap = f64::from(first.tick.saturating_sub(last.tick))
                    * f64::from(self.seconds_per_tick);
                k == 0
                    && run.weapons[0].tick == first.tick
                    && usable
                    && gap < f64::from(GAP_HOLD)
                    && (prev.team, prev.class) == (run.team, run.class)
                    && prev.weapons.last().map(|w| w.defindex) == Some(run.weapons[0].defindex)
            };
            if !continues(prev) {
                break;
            }
            (r, k) = (r - 1, prev.weapons.len() - 1);
        }
        (r, k)
    }
}

#[cfg(test)]
mod tests {
    use crate::demo_view::anim_slots::AnimSlots;
    use crate::demo_view::studio::ViewInput;
    use crate::demo_view::studio::pose::test_model::{FakeClip, FakeClips, TestRig, seq};
    use crate::demo_view::studio::pose::view_table::ViewTable;
    use crate::demo_view::studio::{AnimSlot, ViewAction};
    use crate::demo_view::test_support::{self, SPT};
    use crate::demo_view::tracks::{ActionKind, DemoTracks, FollowPose, PlayerId, WeaponAction};
    use crate::hud_maker::Team;
    use crate::weapons::TfClass;

    const SLOTS: &str = r#""items_game" { "items" {"13" { "item_slot" "primary" } "23" { "item_slot" "secondary" }} }"#;

    fn slots() -> AnimSlots {
        AnimSlots::from_items_game(SLOTS)
    }

    // Player 1 runs along +x for ticks 0..n except `skip`, holding `weapon(t)`, taunting on `taunt(t)`.
    fn runner_skipping(
        n: u32,
        skip: std::ops::Range<u32>,
        weapon: impl Fn(u32) -> Option<u32>,
        taunt: impl Fn(u32) -> bool,
    ) -> DemoTracks {
        test_support::tracks(
            (0..n)
                .map(|t| {
                    // A skipped tick is an empty frame, so the builder sees the player missing.
                    if skip.contains(&t) {
                        return (t, vec![]);
                    }
                    let mut r = test_support::row(1, [100. + 5. * t as f32, 0., 64.], 0.);
                    (r.weapon, r.taunting) = (weapon(t), taunt(t));
                    (t, vec![r])
                })
                .collect(),
        )
    }

    fn runner(
        n: u32,
        weapon: impl Fn(u32) -> Option<u32>,
        taunt: impl Fn(u32) -> bool,
    ) -> DemoTracks {
        runner_skipping(n, 0..0, weapon, taunt)
    }

    fn with_actions(mut t: DemoTracks, actions: &[(u32, ActionKind)]) -> DemoTracks {
        assert_eq!(t.players[0].runs.len(), 1, "one run");
        t.players[0].runs[0].actions = actions
            .iter()
            .map(|&(tick, kind)| WeaponAction { tick, kind })
            .collect();
        t
    }

    fn events(t: &DemoTracks, tick: f64) -> Vec<(ViewAction, u32)> {
        let v = t.view_input(PlayerId(1), tick, &slots()).expect("tracked");
        v.events().iter().map(|e| (e.action(), e.tick())).collect()
    }

    #[test]
    fn nothing_for_an_unknown_player_or_a_nan_tick() {
        let t = runner(50, |_| Some(13), |_| false);
        assert!(t.view_input(PlayerId(2), 10., &slots()).is_none());
        assert!(t.view_input(PlayerId(1), f64::NAN, &slots()).is_none());
        let v = t.view_input(PlayerId(1), 10., &slots()).expect("alive");
        assert_eq!(
            (v.weapon(), v.slot(), v.hidden()),
            (Some(13), Some(AnimSlot::Primary), false)
        );
        assert_eq!((v.class(), v.team()), (TfClass::Soldier, Team::Blue));
        assert!((v.time() - 10. * f64::from(SPT)).abs() < 1e-12);
    }

    #[test]
    fn an_idle_view_input_carries_what_it_was_given() {
        let v = ViewInput::idle(TfClass::Scout, Team::Red, AnimSlot::Primary, Some(13), true);
        assert_eq!(
            (v.class(), v.team(), v.weapon(), v.hidden()),
            (TfClass::Scout, Team::Red, Some(13), true)
        );
        assert_eq!(
            (v.slot(), v.since_switch(), v.events().len()),
            (Some(AnimSlot::Primary), None, 0)
        );
    }

    #[test]
    fn the_eye_is_the_cameras_eye() {
        let t = runner(50, |_| Some(13), |_| false);
        let v = t.view_input(PlayerId(1), 20.5, &slots()).expect("alive");
        let FollowPose::Alive(eye) = t.eye_at(PlayerId(1), 20.5) else {
            panic!("alive")
        };
        assert_eq!(
            (v.eye(), v.yaw(), v.pitch()),
            (eye.eye(), eye.yaw(), eye.pitch())
        );
    }

    #[test]
    fn a_switch_draws_and_is_forgotten_past_the_lookback() {
        let t = runner(300, |t| Some(if t < 40 { 13 } else { 23 }), |_| false);
        let since = |k: f64| {
            t.view_input(PlayerId(1), k, &slots())
                .expect("alive")
                .since_switch()
        };
        assert!((since(10.).expect("a spawn draws") - 10. * SPT).abs() < 1e-6);
        assert!((since(100.).expect("switch") - 60. * SPT).abs() < 1e-6);
        assert_eq!(since(175.), None);
        let v = t.view_input(PlayerId(1), 100., &slots()).expect("alive");
        assert_eq!(
            (v.weapon(), v.slot()),
            (Some(23), Some(AnimSlot::Secondary))
        );
    }

    #[test]
    fn a_fire_before_the_last_switch_is_ignored_and_one_on_it_counts() {
        let t = with_actions(
            runner(100, |t| Some(if t < 40 { 13 } else { 23 }), |_| false),
            &[
                (30, ActionKind::Fire),
                (40, ActionKind::AltFire),
                (50, ActionKind::Fire),
            ],
        );
        assert_eq!(events(&t, 45.), vec![(ViewAction::AltFire, 40)]);
        assert_eq!(
            events(&t, 55.),
            vec![(ViewAction::Fire, 50), (ViewAction::AltFire, 40)]
        );
        let v = t.view_input(PlayerId(1), 55., &slots()).expect("alive");
        assert!((v.events()[0].since() - 5. * SPT).abs() < 1e-6);
    }

    #[test]
    fn fire_start_loops_until_fire_end_and_swallows_the_fires_between() {
        use ActionKind::*;
        let t = with_actions(
            runner(100, |_| Some(13), |_| false),
            &[
                (20, FireStart),
                (25, Fire),
                (30, Fire),
                (40, FireEnd),
                (50, Fire),
            ],
        );
        assert_eq!(events(&t, 35.), vec![(ViewAction::FireLoop, 20)]);
        assert_eq!(
            events(&t, 45.),
            vec![(ViewAction::Idle, 40), (ViewAction::FireLoop, 20)]
        );
        assert_eq!(
            events(&t, 55.),
            vec![
                (ViewAction::Fire, 50),
                (ViewAction::Idle, 40),
                (ViewAction::FireLoop, 20)
            ]
        );
    }

    #[test]
    fn a_long_spin_keeps_its_loop_past_the_lookback() {
        let mut actions = vec![(10, ActionKind::FireStart)];
        actions.extend((13..300).step_by(3).map(|k| (k, ActionKind::Fire)));
        let t = with_actions(runner(400, |_| Some(13), |_| false), &actions);
        assert_eq!(events(&t, 300.), vec![(ViewAction::FireLoop, 10)]);
        let v = t.view_input(PlayerId(1), 300., &slots()).expect("alive");
        assert!(
            (v.events()[0].since() - 290. * SPT).abs() < 1e-4,
            "the loop keeps its true age"
        );
    }

    #[test]
    fn a_fire_end_without_its_start_after_the_switch_is_dropped() {
        let t = with_actions(
            runner(100, |t| Some(if t < 40 { 15 } else { 13 }), |_| false),
            &[(30, ActionKind::FireStart), (42, ActionKind::FireEnd)],
        );
        assert_eq!(events(&t, 45.), vec![]);
        assert!(
            t.view_input(PlayerId(1), 45., &slots())
                .expect("alive")
                .since_switch()
                .is_some()
        );
    }

    #[test]
    fn reload_end_starts_nothing_and_the_newest_four_are_kept() {
        use ActionKind::*;
        let t = with_actions(
            runner(200, |_| Some(13), |_| false),
            &[
                (20, Reload),
                (22, ReloadLoop),
                (60, ReloadEnd),
                (80, AltFire),
                (81, Fire),
                (82, Fire),
                (83, Fire),
            ],
        );
        assert_eq!(
            events(&t, 70.),
            vec![(ViewAction::ReloadLoop, 22), (ViewAction::Reload, 20)]
        );
        assert_eq!(
            events(&t, 90.),
            vec![
                (ViewAction::Fire, 83),
                (ViewAction::Fire, 82),
                (ViewAction::Fire, 81),
                (ViewAction::AltFire, 80)
            ]
        );
    }

    #[test]
    fn hidden_when_zoomed_taunting_or_dead() {
        let mut t = runner(100, |_| Some(13), |k| (80..90).contains(&k));
        t.players[0].runs[0].zoomed = vec![(30, true), (60, false)];
        let hidden = |t: &DemoTracks, k: f64| {
            t.view_input(PlayerId(1), k, &slots())
                .expect("tracked")
                .hidden()
        };
        assert!(!hidden(&t, 20.));
        assert!(hidden(&t, 40.), "zoomed");
        assert!(!hidden(&t, 70.));
        assert!(hidden(&t, 85.), "taunting");
        let dead = t.view_input(PlayerId(1), 300., &slots()).expect("tracked");
        assert!(dead.hidden(), "dead");
        let FollowPose::Dead(spot) = t.eye_at(PlayerId(1), 300.) else {
            panic!("dead")
        };
        assert_eq!(dead.eye(), spot.eye());
    }

    #[test]
    fn the_action_walk_stops_at_512() {
        use ActionKind::*;
        let run = |fires: u32| {
            let mut actions = vec![(10, FireStart)];
            actions.extend((11..11 + fires).map(|k| (k, Fire)));
            with_actions(runner(600, |_| Some(13), |_| false), &actions)
        };
        // 511 swallowed fires plus the start fill the walk: the loop is found.
        assert_eq!(events(&run(511), 521.), vec![(ViewAction::FireLoop, 10)]);
        // 513 push the start out of the walk: the newest fires show as plain fires.
        assert_eq!(
            events(&run(513), 523.),
            vec![
                (ViewAction::Fire, 523),
                (ViewAction::Fire, 522),
                (ViewAction::Fire, 521),
                (ViewAction::Fire, 520)
            ]
        );
    }

    #[test]
    fn a_dropped_frame_carries_the_switch_and_actions_over() {
        let mut t = runner_skipping(
            200,
            50..52,
            |t| Some(if t < 40 { 13 } else { 23 }),
            |_| false,
        );
        assert_eq!(t.players[0].runs.len(), 2, "a dropped frame splits the run");
        t.players[0].runs[0].actions = vec![WeaponAction {
            tick: 45,
            kind: ActionKind::Reload,
        }];
        let v = t.view_input(PlayerId(1), 55., &slots()).expect("alive");
        assert!(
            (v.since_switch().expect("the switch carries over") - 15. * SPT).abs() < 1e-6,
            "no re-draw"
        );
        assert_eq!(
            events(&t, 55.),
            vec![(ViewAction::Reload, 45)],
            "the reload in flight carries over"
        );
        // A real respawn, past GAP_HOLD, draws again.
        let respawn = runner_skipping(300, 50..120, |_| Some(13), |_| false);
        assert_eq!(respawn.players[0].runs.len(), 2);
        let since = respawn
            .view_input(PlayerId(1), 125., &slots())
            .expect("alive")
            .since_switch();
        assert!((since.expect("spawn draws") - 5. * SPT).abs() < 1e-6);
    }

    #[test]
    fn a_short_gap_follows_eye_at() {
        let t = runner_skipping(100, 50..60, |_| Some(13), |_| false);
        let alive = matches!(t.eye_at(PlayerId(1), 55.), FollowPose::Alive(_));
        let v = t.view_input(PlayerId(1), 55., &slots()).expect("tracked");
        assert_eq!(v.hidden(), !alive);
        assert_eq!(v.weapon(), Some(13));
    }

    #[test]
    fn seeking_and_playing_reach_the_same_view_inputs_and_poses() {
        use ActionKind::*;
        let mut t = with_actions(
            runner(
                400,
                |t| Some(if t < 150 { 13 } else { 23 }),
                |k| (300..320).contains(&k),
            ),
            &[
                (20, Reload),
                (21, ReloadLoop),
                (70, ReloadEnd),
                (90, Fire),
                (100, FireStart),
                (104, Fire),
                (130, FireEnd),
                (152, Fire),
                (160, AltFire),
                (200, Fire),
                (201, Fire),
            ],
        );
        t.players[0].runs[0].zoomed = vec![(250, true), (280, false)];
        let once = |activity: &str, anim: usize| {
            let mut s = seq(activity, anim);
            s.flags = 0;
            s
        };
        let clips = FakeClips(vec![
            FakeClip::at([0.; 3]),
            FakeClip::at([1., 0., 0.]).moving([0., 1., 0.]),
            FakeClip::at([2., 0., 0.]).moving([1., 0., 0.]),
        ]);
        let seqs = vec![
            seq("ACT_PRIMARY_VM_IDLE", 0),
            once("ACT_PRIMARY_VM_PRIMARYATTACK", 1),
            once("ACT_PRIMARY_VM_RELOAD", 2),
            once("ACT_PRIMARY_VM_DRAW", 2),
            seq("ACT_SECONDARY_VM_IDLE", 0),
            once("ACT_SECONDARY_VM_DRAW", 2),
            once("ACT_SECONDARY_VM_SECONDARYATTACK", 1),
        ];
        let table = ViewTable::new(&seqs);
        let rig = TestRig::new(seqs, clips);
        let slots = slots();
        let ticks: Vec<f64> = (0..1600).map(|i| f64::from(i) * 0.2475).collect();
        let played: Vec<_> = ticks
            .iter()
            .map(|&k| {
                t.view_input(PlayerId(1), k, &slots)
                    .map(|v| (v, rig.pose_view(&table, &v)))
            })
            .collect();
        assert!(
            played.iter().flatten().all(|(_, (_, m))| m
                .iter()
                .flatten()
                .flatten()
                .all(|x| x.is_finite())),
            "NaN never equals"
        );
        assert!(
            played.iter().flatten().any(|(v, _)| v.events().len() > 1),
            "the timeline is exercised"
        );
        let mut order: Vec<usize> = (0..ticks.len()).rev().collect();
        order.rotate_left(137);
        for i in order {
            let seek = t
                .view_input(PlayerId(1), ticks[i], &slots)
                .map(|v| (v, rig.pose_view(&table, &v)));
            assert_eq!(seek, played[i], "tick {}", ticks[i]);
        }
    }
}
