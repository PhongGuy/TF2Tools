//! Weapon actions: what each player's weapon did, read from the game's player anim events.

use super::TrackRun;

/// The most weapon actions one demo's tracks hold.
pub(crate) const MAX_ACTIONS: usize = 2_000_000;

/// What a player's weapon did, from the game's player anim events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ActionKind {
    Fire,
    AltFire,
    Reload,
    ReloadLoop,
    ReloadEnd,
    FireStart,
    FireEnd,
}

impl ActionKind {
    /// The kind for anim event id `event`: 0 Fire, 1 AltFire, 3 Reload, 4 ReloadLoop,
    /// 5 ReloadEnd, 23 FireStart, 24 FireEnd; None for any other id.
    pub(crate) fn from_event(event: i64) -> Option<ActionKind> {
        Some(match event {
            0 => ActionKind::Fire,
            1 => ActionKind::AltFire,
            3 => ActionKind::Reload,
            4 => ActionKind::ReloadLoop,
            5 => ActionKind::ReloadEnd,
            23 => ActionKind::FireStart,
            24 => ActionKind::FireEnd,
            _ => return None,
        })
    }
}

/// One weapon action of a run at `tick`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WeaponAction {
    pub tick: u32,
    pub kind: ActionKind,
}

/// Appends `(tick, kind)` to `run` unless `tick` is before the run's first sample or its last
/// action, or the run already holds `kind` at `tick`.
pub(super) fn note_action(run: &mut TrackRun, tick: u32, kind: ActionKind) {
    if run.samples.first().is_none_or(|s| tick < s.tick)
        || run.actions.last().is_some_and(|a| tick < a.tick)
    {
        return;
    }
    // Only the trailing actions at this same tick can repeat it, and there are at most seven
    // kinds, so the scan back stays short.
    let repeated = run
        .actions
        .iter()
        .rev()
        .take_while(|a| a.tick == tick)
        .any(|a| a.kind == kind);
    if !repeated {
        run.actions.push(WeaponAction { tick, kind });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_view::snapshot::{ActionRow, TickFrame, TickRow};
    use crate::demo_view::test_support::{self, SPT};
    use crate::demo_view::tracks::{DemoTracks, MAX_TRACK_SAMPLES, TrackBuilder};
    use crate::hud_maker::Team;
    use ActionKind::*;

    fn act(tick: u32, entity: u32, kind: ActionKind) -> ActionRow {
        ActionRow { tick, entity, kind }
    }

    fn alive(entity: u32) -> TickRow {
        test_support::row(entity, [100. + 50. * entity as f32, 0., 64.], 0.)
    }

    // One frame per (tick, rows, actions), through the real builder.
    fn build(frames: Vec<(u32, Vec<TickRow>, Vec<ActionRow>)>) -> DemoTracks {
        let mut builder = TrackBuilder::new(MAX_TRACK_SAMPLES);
        for (tick, rows, actions) in frames {
            let frame = TickFrame {
                tick,
                round_state: 4,
                rows,
                actions,
                ..Default::default()
            };
            builder.push(&frame, SPT);
        }
        builder.finish(SPT, 0, false).expect("samples")
    }

    // Each run of `entity` as its (tick, kind) actions.
    fn actions_of(t: &DemoTracks, entity: u32) -> Vec<Vec<(u32, ActionKind)>> {
        let player = t
            .players
            .iter()
            .find(|p| p.entity == entity)
            .expect("player");
        player
            .runs
            .iter()
            .map(|r| r.actions.iter().map(|a| (a.tick, a.kind)).collect())
            .collect()
    }

    #[test]
    fn a_live_players_actions_land_on_its_run_in_tick_order() {
        let t = build(vec![
            (10, vec![alive(1)], vec![act(10, 1, Fire)]),
            (11, vec![alive(1)], vec![]),
            (
                12,
                vec![alive(1)],
                vec![act(12, 1, Reload), act(12, 1, ReloadLoop)],
            ),
        ]);
        assert_eq!(
            actions_of(&t, 1),
            [vec![(10, Fire), (12, Reload), (12, ReloadLoop)]]
        );
    }

    #[test]
    fn same_tick_duplicates_collapse_but_other_kinds_stay() {
        let t = build(vec![(
            5,
            vec![alive(1)],
            vec![
                act(5, 1, Fire),
                act(5, 1, Reload),
                act(5, 1, Fire),
                act(5, 1, Fire),
            ],
        )]);
        assert_eq!(actions_of(&t, 1), [vec![(5, Fire), (5, Reload)]]);
    }

    #[test]
    fn an_action_for_a_missing_or_dead_entity_is_dropped() {
        let mut dead = alive(2);
        dead.life_alive = false;
        let t = build(vec![
            (
                1,
                vec![alive(1), dead],
                vec![act(1, 2, Fire), act(1, 3, Fire), act(1, 0, Fire)],
            ),
            (2, vec![alive(1), alive(2)], vec![act(2, 2, AltFire)]),
        ]);
        assert_eq!(actions_of(&t, 1), [Vec::<(u32, ActionKind)>::new()]);
        assert_eq!(actions_of(&t, 2), [vec![(2, AltFire)]]);
    }

    #[test]
    fn an_action_older_than_its_run_or_from_a_repeated_frame_is_dropped() {
        let t = build(vec![
            (20, vec![alive(1)], vec![act(15, 1, Fire)]),
            (21, vec![alive(1)], vec![act(21, 1, Reload)]),
            (21, vec![alive(1)], vec![act(21, 1, Fire)]),
            (22, vec![alive(1)], vec![act(19, 1, AltFire)]),
        ]);
        assert_eq!(actions_of(&t, 1), [vec![(21, Reload)]]);
    }

    #[test]
    fn a_new_run_starts_with_its_own_actions() {
        let mut red = alive(1);
        red.team = Some(Team::Red);
        let t = build(vec![
            (1, vec![alive(1)], vec![act(1, 1, Fire)]),
            (2, vec![red], vec![act(2, 1, FireStart)]),
        ]);
        assert_eq!(actions_of(&t, 1), [vec![(1, Fire)], vec![(2, FireStart)]]);
    }

    #[test]
    fn heap_bytes_counts_the_actions() {
        let frames = |with: bool| {
            (0..10)
                .map(|t| {
                    let actions = if with { vec![act(t, 1, Fire)] } else { vec![] };
                    (t, vec![alive(1)], actions)
                })
                .collect::<Vec<_>>()
        };
        let extra = build(frames(true)).heap_bytes() - build(frames(false)).heap_bytes();
        assert!(extra >= 10 * size_of::<WeaponAction>(), "{extra}");
    }
}

/// Real-demo checks; run with `--ignored` and TF2TOOLS_DEMO set to a full koth_product match demo.
#[cfg(test)]
mod real_demo {
    use std::sync::atomic::AtomicBool;
    use std::time::Instant;

    use super::*;

    #[test]
    #[ignore = "needs TF2TOOLS_DEMO set to a koth_product match demo"]
    fn fire_actions_per_player_minute_sit_near_the_measured_median() {
        let path = std::path::PathBuf::from(std::env::var("TF2TOOLS_DEMO").expect("TF2TOOLS_DEMO"));
        let started = Instant::now();
        let tracks =
            crate::demo_view::read_demo_tracks(&path, &AtomicBool::new(false)).expect("tracks");
        let parse = started.elapsed();
        let per_minute = f64::from(tracks.seconds_per_tick) / 60.;
        let mut rates: Vec<f64> = tracks
            .players
            .iter()
            .filter_map(|p| {
                let first = p.runs.first()?.samples.first()?.tick;
                let last = p.runs.last()?.samples.last()?.tick;
                let minutes = f64::from(last - first) * per_minute;
                let fires = p
                    .runs
                    .iter()
                    .flat_map(|r| &r.actions)
                    .filter(|a| a.kind == ActionKind::Fire)
                    .count();
                (minutes >= 5.).then(|| fires as f64 / minutes)
            })
            .collect();
        rates.sort_by(f64::total_cmp);
        let median = rates[rates.len() / 2];
        let total: usize = tracks.runs().map(|r| r.actions.len()).sum();
        println!(
            "{} players, median {median:.1} fires per player-minute, {total} actions, parse {parse:?}",
            rates.len()
        );
        assert!(rates.len() >= 12, "{}", rates.len());
        assert!((14.0..=21.5).contains(&median), "{median}");
        assert!(total <= MAX_ACTIONS);
        for run in tracks.runs() {
            assert!(run.actions.windows(2).all(|w| w[0].tick <= w[1].tick));
        }
    }
}
