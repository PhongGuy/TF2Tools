//! First-person arms: which viewmodel clip plays now, which one it fades from, and the pose.

use std::cell::Cell;

use super::blend::{Layers, MAX_LAYER_VISITS, accumulate, lerp};
use super::view_table::{ALT_FIRE, DRAW, FIRE, RELOAD, ViewTable, VmName};
use super::{
    AnimSlot, BoneMatrix, MAX_VIEW_EVENTS, Model, ViewAction, ViewInput, clamp_values, model_space,
};
use crate::demo_view::studio::{BonePose, MAX_BONES};

/// Seconds a viewmodel clip fades in from the one before it.
pub(crate) const VIEW_FADE_S: f32 = 0.12;

/// One event, or the draw, resolved to the clip it plays. `action` is None for the draw.
#[derive(Debug, Clone, Copy)]
struct Candidate {
    action: Option<ViewAction>,
    seq: usize,
    since: f32,
    duration: f32,
    looping: bool,
    idle: bool,
}

/// A sequence and the cycle it plays at.
type Playing = (usize, f32);

/// Poses the arms for `input` into `out`; false, with `out` untouched, when the slot is unknown
/// or has no IDLE. Pure: equal inputs give equal bits.
pub(crate) fn pose_view(
    model: &Model<'_>,
    table: &ViewTable,
    input: &ViewInput,
    out: &mut [BoneMatrix],
) -> bool {
    let Some(slot) = input.slot else {
        return false;
    };
    let Some(idle) = table.first(slot, &[VmName::Idle], 0) else {
        return false;
    };
    let f = |v: f32| if v.is_finite() { v.max(0.) } else { 0. };
    let time = if input.time.is_finite() {
        input.time
    } else {
        0.
    };
    let duration = |seq: usize| model.poser.motion.get(seq).map_or(0., |m| m.duration);
    let resolve = |action: Option<ViewAction>, tick: u32, since: f32| {
        let (names, pick): (&[VmName], u32) = match action {
            None => (&DRAW, 0),
            Some(ViewAction::Idle) => (&[VmName::Idle], 0),
            Some(ViewAction::Fire | ViewAction::FireLoop) => (&FIRE, tick),
            Some(ViewAction::AltFire) => (&ALT_FIRE, tick),
            Some(ViewAction::Reload | ViewAction::ReloadLoop) => (&RELOAD, tick),
        };
        // A fallback to IDLE plays its first variant, as idle itself does, never one by tick.
        let seq = table
            .first(slot, names, pick)
            .filter(|&s| !is_idle(table, slot, s))
            .unwrap_or(idle);
        let is_idle = is_idle(table, slot, seq);
        Candidate {
            action,
            seq,
            since: f(since),
            duration: duration(seq),
            looping: is_idle || action == Some(ViewAction::FireLoop),
            idle: is_idle,
        }
    };

    // Newest first: the events after the switch, then the draw that began them.
    let mut cands = [None; MAX_VIEW_EVENTS + 1];
    let events = input
        .events()
        .iter()
        .map(|e| resolve(Some(e.action), e.tick, e.since));
    let draw = input.since_switch.map(|s| resolve(None, 0, s));
    for (cell, c) in cands.iter_mut().zip(events.chain(draw)) {
        *cell = Some(c);
    }

    // A reload loop that arrives while its reload still plays never restarts it. Replay the
    // newest run of loops oldest first, so each loop is measured against the reload start that
    // was really playing, and a restart fades from that start rather than an absorbed loop.
    let is_loop =
        |c: Option<Candidate>| c.is_some_and(|c| c.action == Some(ViewAction::ReloadLoop));
    let mut end = 0;
    while is_loop(cands[end])
        && cands
            .get(end + 1)
            .copied()
            .flatten()
            .is_some_and(|c| matches!(c.action, Some(ViewAction::Reload | ViewAction::ReloadLoop)))
    {
        end += 1;
    }
    let (mut at, mut from) = (end, end + 1);
    for i in (0..end).rev() {
        if let (Some(start), Some(c)) = (cands[at], cands[i])
            && start.since - c.since >= start.duration
        {
            (at, from) = (i, at);
        }
    }

    let idle_now = (idle, idle_cycle(duration(idle), time));
    let state = |c: &Candidate| now(c, time).unwrap_or(idle_now);
    // What plays, and what it fades from with the fade's age.
    let (play, fade): (Playing, Option<(Playing, f32)>) = match cands[at] {
        None => (idle_now, None),
        Some(cur) => match now(&cur, time) {
            None => (idle_now, Some(((cur.seq, 1.), cur.since - cur.duration))),
            Some(p) if cur.action.is_none() => (p, None),
            Some(p) => (
                p,
                cands
                    .get(from)
                    .copied()
                    .flatten()
                    .map(|older| (state(&older), cur.since)),
            ),
        },
    };

    let n = model.bones.len().min(MAX_BONES);
    let mut local = [BonePose::IDENTITY; MAX_BONES];
    for (p, bone) in local.iter_mut().zip(&model.bones[..n]) {
        *p = bone.bind;
    }
    let mut values = vec![0.; model.params.len()];
    clamp_values(model.params, &mut values);
    let layers = Layers {
        sequences: model.sequences,
        clips: model.clips,
        values: &values,
        time,
        budget: Cell::new(MAX_LAYER_VISITS),
    };
    let bind = local;
    accumulate(&layers, play.0, play.1, 1., 0, &mut local[..n]);
    if let Some(((seq, cycle), age)) = fade
        && age < VIEW_FADE_S
    {
        let mut from = bind;
        accumulate(&layers, seq, cycle, 1., 0, &mut from[..n]);
        lerp(&mut from[..n], &local[..n], age.max(0.) / VIEW_FADE_S);
        local = from;
    }
    model_space(model.bones, &local[..n], out);
    true
}

fn is_idle(table: &ViewTable, slot: AnimSlot, seq: usize) -> bool {
    table
        .variants(slot, VmName::Idle)
        .iter()
        .any(|&v| usize::from(v) == seq)
}

/// Where a loop on demo time stands; 0 for a clip of no length.
fn idle_cycle(duration: f32, time: f64) -> f32 {
    if duration > 0. {
        (time / f64::from(duration)).rem_euclid(1.) as f32
    } else {
        0.
    }
}

/// What a candidate plays now, or None once a one-shot has finished. A clip of no length
/// plays at cycle 0 when it loops and has finished at once when it does not.
fn now(c: &Candidate, time: f64) -> Option<Playing> {
    if c.idle {
        return Some((c.seq, idle_cycle(c.duration, time)));
    }
    if c.looping {
        let cycle = if c.duration > 0. {
            (c.since / c.duration).rem_euclid(1.)
        } else {
            0.
        };
        return Some((c.seq, cycle));
    }
    (c.duration > 0. && c.since < c.duration).then(|| (c.seq, c.since / c.duration))
}

#[cfg(test)]
mod tests {
    use super::super::test_model::{FakeClip, FakeClips, TestRig, near, seq};
    use super::super::view_table::ViewTable;
    use super::super::{AnimSlot, ViewAction, ViewEvent, ViewInput};
    use crate::demo_view::studio::Sequence;
    use crate::weapons::TfClass;

    fn once(activity: &str, anim: usize) -> Sequence {
        let mut s = seq(activity, anim);
        s.flags = 0;
        s
    }

    // Root x names the clip; fire and reload walk +y one unit a frame (frame = cycle * 10).
    fn rig() -> (TestRig, ViewTable) {
        let mut clips: Vec<FakeClip> = (0..8).map(|x| FakeClip::at([x as f32, 0., 0.])).collect();
        clips[2] = clips[2].clone().moving([0., 1., 0.]);
        clips[3] = clips[3].clone().moving([0., 1., 0.]);
        let clips = FakeClips(clips);
        let seqs = vec![
            seq("ACT_PRIMARY_VM_IDLE", 0),
            once("act_primary_vm_draw", 1),
            once("ACT_PRIMARY_VM_PRIMARYATTACK", 2),
            once("ACT_PRIMARY_VM_RELOAD", 3),
            once("ACT_PRIMARY_VM_SECONDARYATTACK", 7),
            seq("ACT_MELEE_VM_IDLE", 0),
            once("ACT_MELEE_VM_HITCENTER", 4),
            once("ACT_MELEE_VM_HITCENTER", 5),
            once("ACT_MELEE_VM_SWINGHARD", 6),
            once("ACT_SECONDARY_VM_DRAW", 1),
            seq("ACT_ITEM1_VM_IDLE", 0),
        ];
        let table = ViewTable::new(&seqs);
        (TestRig::new(seqs, clips), table)
    }

    fn input(
        slot: AnimSlot,
        since_switch: Option<f32>,
        events: &[(ViewAction, u32, f32)],
    ) -> ViewInput {
        let events: Vec<ViewEvent> = events
            .iter()
            .map(|&(a, t, s)| ViewEvent::new(a, t, s))
            .collect();
        ViewInput::test(TfClass::Scout, Some(slot), since_switch, &events)
    }

    fn root(
        slot: AnimSlot,
        since_switch: Option<f32>,
        events: &[(ViewAction, u32, f32)],
    ) -> [f32; 3] {
        let (rig, table) = rig();
        let (drawn, m) = rig.pose_view(&table, &input(slot, since_switch, events));
        assert!(drawn, "{slot:?} {events:?}");
        [m[0][0][3], m[0][1][3], m[0][2][3]]
    }

    #[test]
    fn a_draw_plays_without_a_fade_then_fades_into_idle() {
        use AnimSlot::Primary;
        assert!(
            near(&root(Primary, Some(0.05), &[]), &[1., 0., 0.], 1e-4),
            "no fade into a draw"
        );
        assert!(near(&root(Primary, Some(0.5), &[]), &[1., 0., 0.], 1e-4));
        assert!(
            near(&root(Primary, Some(1.06), &[]), &[0.5, 0., 0.], 1e-3),
            "half way to idle"
        );
        assert!(near(&root(Primary, Some(1.5), &[]), &[0.; 3], 1e-4));
        assert!(near(&root(Primary, None, &[]), &[0.; 3], 1e-4));
    }

    #[test]
    fn a_fire_plays_its_clip_and_fades_from_what_played_before() {
        use AnimSlot::Primary;
        use ViewAction::{Fire, FireLoop, Idle};
        assert!(near(
            &root(Primary, Some(1.9), &[(Fire, 100, 0.5)]),
            &[2., 5., 0.],
            1e-3
        ));
        assert!(
            near(
                &root(Primary, Some(1.9), &[(Fire, 100, 0.06)]),
                &[1., 0.3, 0.],
                1e-3
            ),
            "from idle"
        );
        assert!(
            near(
                &root(Primary, None, &[(Fire, 120, 0.06), (Fire, 100, 0.3)]),
                &[2., 1.8, 0.],
                1e-3
            ),
            "a newer fire restarts and fades from the older one's frame"
        );
        assert!(
            near(&root(Primary, None, &[(Fire, 100, 1.5)]), &[0.; 3], 1e-4),
            "finished: idle"
        );
        assert!(
            near(
                &root(Primary, None, &[(FireLoop, 10, 2.5)]),
                &[2., 5., 0.],
                1e-3
            ),
            "loops"
        );
        assert!(
            near(
                &root(Primary, None, &[(Idle, 50, 0.06), (FireLoop, 10, 2.5)]),
                &[1., 2.5, 0.],
                1e-3
            ),
            "a fire end fades the loop into idle"
        );
    }

    #[test]
    fn alt_fire_prefers_its_own_clip_and_melee_swings_go_by_tick() {
        use ViewAction::{AltFire, Fire};
        assert!(near(
            &root(AnimSlot::Primary, None, &[(AltFire, 10, 0.5)]),
            &[7., 0., 0.],
            1e-4
        ));
        assert!(near(
            &root(AnimSlot::Melee, None, &[(Fire, 10, 0.5)]),
            &[4., 0., 0.],
            1e-4
        ));
        assert!(near(
            &root(AnimSlot::Melee, None, &[(Fire, 11, 0.5)]),
            &[5., 0., 0.],
            1e-4
        ));
        assert!(near(
            &root(AnimSlot::Melee, None, &[(AltFire, 11, 0.5)]),
            &[5., 0., 0.],
            1e-4
        ));
    }

    #[test]
    fn a_reload_loop_never_restarts_a_playing_reload() {
        use ViewAction::{Reload, ReloadLoop};
        let p = AnimSlot::Primary;
        assert!(near(
            &root(p, None, &[(ReloadLoop, 30, 0.3), (Reload, 20, 0.5)]),
            &[3., 5., 0.],
            1e-3
        ));
        assert!(
            near(
                &root(p, None, &[(ReloadLoop, 120, 0.3), (Reload, 20, 1.6)]),
                &[3., 3., 0.],
                1e-3
            ),
            "the first reload had finished: the loop starts it again"
        );
        assert!(
            near(
                &root(
                    p,
                    None,
                    &[
                        (ReloadLoop, 40, 0.2),
                        (ReloadLoop, 30, 1.1),
                        (Reload, 20, 1.7)
                    ]
                ),
                &[3., 2., 0.],
                1e-3
            ),
            "absorbed loops never count as starts: the reload ended, so the newest loop restarts it"
        );
        assert!(
            near(
                &root(
                    p,
                    None,
                    &[
                        (ReloadLoop, 40, 0.06),
                        (ReloadLoop, 30, 0.96),
                        (Reload, 20, 1.56)
                    ]
                ),
                &[1.5, 0.3, 0.],
                1e-3
            ),
            "the restart fades from what played, idle, never from an absorbed loop"
        );
    }

    #[test]
    fn missing_activities_fall_back_and_no_idle_draws_nothing() {
        use ViewAction::*;
        for action in [Fire, AltFire, Reload, FireLoop] {
            assert!(
                near(
                    &root(AnimSlot::Item1, None, &[(action, 10, 0.5)]),
                    &[0.; 3],
                    1e-4
                ),
                "{action:?}"
            );
        }
        let (rig, table) = rig();
        for slot in [Some(AnimSlot::Secondary), Some(AnimSlot::Pda), None] {
            let mut v = input(AnimSlot::Primary, Some(0.2), &[]);
            v.slot = slot;
            let (drawn, m) = rig.pose_view(&table, &v);
            assert!(!drawn, "{slot:?}");
            assert!(
                m.iter().flatten().flatten().all(|&x| x == 7.),
                "out untouched, never the bind pose"
            );
        }
    }

    #[test]
    fn a_fallback_to_idle_plays_the_first_idle_variant() {
        let seqs = vec![seq("ACT_PRIMARY_VM_IDLE", 0), seq("ACT_PRIMARY_VM_IDLE", 1)];
        let table = ViewTable::new(&seqs);
        let rig = TestRig::new(
            seqs,
            FakeClips(vec![FakeClip::at([0.; 3]), FakeClip::at([5., 0., 0.])]),
        );
        for action in [ViewAction::Fire, ViewAction::AltFire, ViewAction::Reload] {
            let (drawn, m) = rig.pose_view(
                &table,
                &input(AnimSlot::Primary, None, &[(action, 11, 0.5)]),
            );
            assert!(drawn, "{action:?}");
            assert!(
                near(&[m[0][0][3], m[0][1][3], m[0][2][3]], &[0.; 3], 1e-4),
                "{action:?} at an odd tick"
            );
        }
    }

    #[test]
    fn zero_length_clips_count_as_finished_and_pose_finite() {
        let mut idle = FakeClip::at([0.; 3]);
        idle.frames = 1;
        let mut fire = FakeClip::at([2., 0., 0.]);
        fire.frames = 1;
        let seqs = vec![
            seq("ACT_PRIMARY_VM_IDLE", 0),
            once("ACT_PRIMARY_VM_PRIMARYATTACK", 1),
        ];
        let table = ViewTable::new(&seqs);
        let rig = TestRig::new(seqs, FakeClips(vec![idle, fire]));
        for since in [0., 0.05, 1.] {
            let (drawn, m) = rig.pose_view(
                &table,
                &input(
                    AnimSlot::Primary,
                    Some(0.01),
                    &[(ViewAction::Fire, 3, since)],
                ),
            );
            assert!(drawn, "{since}");
            assert!(
                m.iter().flatten().flatten().all(|x| x.is_finite()),
                "{since}"
            );
        }
        let (_, m) = rig.pose_view(
            &table,
            &input(AnimSlot::Primary, None, &[(ViewAction::Fire, 3, 1.)]),
        );
        assert!(
            near(&[m[0][0][3], m[0][1][3], m[0][2][3]], &[0.; 3], 1e-4),
            "finished at once: idle"
        );
    }

    #[test]
    fn non_finite_ages_pose_finite_matrices() {
        let (rig, table) = rig();
        let mut v = input(
            AnimSlot::Primary,
            Some(f32::NAN),
            &[(ViewAction::Fire, 1, f32::INFINITY)],
        );
        v.time = f64::NAN;
        let (drawn, m) = rig.pose_view(&table, &v);
        assert!(drawn);
        assert!(m.iter().flatten().flatten().all(|x| x.is_finite()));
    }
}
