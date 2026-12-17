//! The header's ring slots: every running sync, plus a finished one that ran long enough while
//! another still runs, so the rings beside it never jump sideways as it ends.

use std::time::{Duration, Instant};

use gpui_kit::App;

use crate::logs_sync::try_logs_sync;
use crate::pages::settings::SYNC_CARDS;
use crate::sync::{SyncRow, row_progress};

/// How long a sync must run before its finished ring keeps its place.
pub const HOLD_MIN: Duration = Duration::from_secs(1);

/// One place in the header's ring row: a Stores card row, or logs.tf after them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RingSlot {
    Row(SyncRow),
    LogsTf,
}

impl RingSlot {
    // The Stores card order, with logs.tf last.
    fn order(self) -> usize {
        match self {
            RingSlot::Row(row) => SYNC_CARDS
                .iter()
                .position(|(r, _, _)| *r == row)
                .unwrap_or(SYNC_CARDS.len()),
            RingSlot::LogsTf => SYNC_CARDS.len() + 1,
        }
    }
}

/// The slots whose syncs run right now, in ring order.
pub fn running(cx: &App) -> Vec<RingSlot> {
    let rows = SYNC_CARDS
        .iter()
        .filter(|(row, _, _)| row_progress(*row, cx).is_some())
        .map(|(row, _, _)| RingSlot::Row(*row));
    let logs = try_logs_sync(cx).is_some_and(|s| s.read(cx).running().is_some());
    rows.chain(logs.then_some(RingSlot::LogsTf)).collect()
}

/// The slots to draw after a sync change, each with when its sync started: running slots keep
/// their start, a stopped one stays only while something runs and it ran `hold_min`, in ring order.
pub fn next_slots(
    prev: &[(RingSlot, Instant)],
    running: &[RingSlot],
    now: Instant,
    hold_min: Duration,
) -> Vec<(RingSlot, Instant)> {
    if running.is_empty() {
        return Vec::new();
    }
    let started = |slot| prev.iter().find(|(s, _)| *s == slot).map(|&(_, t)| t);
    let mut next: Vec<_> = running
        .iter()
        .map(|&slot| (slot, started(slot).unwrap_or(now)))
        .collect();
    next.extend(prev.iter().copied().filter(|&(slot, start)| {
        !running.contains(&slot) && now.saturating_duration_since(start) >= hold_min
    }));
    next.sort_by_key(|(slot, _)| slot.order());
    next
}

/// The shell's slots after any sync changed, timed by the executor's clock so tests can move it.
pub fn refresh(prev: &[(RingSlot, Instant)], cx: &App) -> Vec<(RingSlot, Instant)> {
    let now = cx.background_executor().now();
    next_slots(prev, &running(cx), now, HOLD_MIN)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tf2tools_core::StoreKind;

    const SOUNDS: RingSlot = RingSlot::Row(SyncRow::Store(StoreKind::Sounds));
    const CROSSHAIRS: RingSlot = RingSlot::Row(SyncRow::Store(StoreKind::Crosshairs));
    const HOLD: Duration = Duration::from_secs(1);

    #[test]
    fn a_long_run_holds_its_slot_while_another_runs() {
        let t0 = Instant::now();
        let prev = [(SOUNDS, t0), (CROSSHAIRS, t0)];
        let next = next_slots(&prev, &[CROSSHAIRS], t0 + HOLD, HOLD);
        assert_eq!(next, vec![(SOUNDS, t0), (CROSSHAIRS, t0)]);
    }

    #[test]
    fn a_short_run_leaves_no_slot() {
        let t0 = Instant::now();
        let prev = [(SOUNDS, t0), (CROSSHAIRS, t0)];
        let next = next_slots(&prev, &[CROSSHAIRS], t0 + HOLD / 2, HOLD);
        assert_eq!(next, vec![(CROSSHAIRS, t0)]);
    }

    #[test]
    fn nothing_running_clears_every_slot() {
        let t0 = Instant::now();
        let prev = [(SOUNDS, t0), (CROSSHAIRS, t0)];
        assert!(next_slots(&prev, &[], t0 + HOLD * 5, HOLD).is_empty());
    }

    #[test]
    fn slots_follow_ring_order_with_logs_tf_last() {
        let t0 = Instant::now();
        let next = next_slots(&[], &[RingSlot::LogsTf, CROSSHAIRS, SOUNDS], t0, HOLD);
        assert_eq!(
            next,
            vec![(SOUNDS, t0), (CROSSHAIRS, t0), (RingSlot::LogsTf, t0)]
        );
    }

    #[test]
    fn a_running_slot_keeps_its_start_and_a_new_one_starts_now() {
        let t0 = Instant::now();
        let now = t0 + HOLD * 3;
        let next = next_slots(&[(CROSSHAIRS, t0)], &[SOUNDS, CROSSHAIRS], now, HOLD);
        assert_eq!(next, vec![(SOUNDS, now), (CROSSHAIRS, t0)]);
    }
}
