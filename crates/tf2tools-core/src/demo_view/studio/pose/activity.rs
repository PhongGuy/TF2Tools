//! Activity lookup: which sequence plays for a movement state and weapon slot.

use super::input::{AnimSlot, MoveState};
use crate::demo_view::studio::Sequence;

/// An activity the poser looks up: a main movement state or the landing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    Main(MoveState),
    Land,
}

impl Act {
    fn index(self) -> usize {
        match self {
            Act::Main(state) => usize::from(state.bits()),
            Act::Land => MoveState::ALL.len(),
        }
    }

    fn stem(self) -> &'static str {
        match self {
            Act::Main(state) => state.stem(),
            Act::Land => "ACT_MP_JUMP_LAND",
        }
    }
}

const ACTS: usize = MoveState::ALL.len() + 1;
const SLOT_COLUMNS: usize = AnimSlot::ALL.len() + 1;
const NO_SLOT: usize = AnimSlot::ALL.len();

/// The order a missing slot falls back through.
const FALLBACK: [AnimSlot; 3] = [AnimSlot::Primary, AnimSlot::Secondary, AnimSlot::Melee];

/// Sequence indices by activity and slot, built once per rig.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ActivityTable {
    cells: [[Option<u16>; SLOT_COLUMNS]; ACTS],
}

fn column(slot: Option<AnimSlot>) -> usize {
    slot.and_then(|s| AnimSlot::ALL.iter().position(|a| *a == s))
        .unwrap_or(NO_SLOT)
}

impl ActivityTable {
    /// Finds, for every activity and slot, the heaviest sequence by full name, case-blind.
    pub(crate) fn new(sequences: &[Sequence]) -> ActivityTable {
        let mut cells = [[None; SLOT_COLUMNS]; ACTS];
        let acts = MoveState::ALL
            .into_iter()
            .map(Act::Main)
            .chain(std::iter::once(Act::Land));
        for act in acts {
            for slot in AnimSlot::ALL {
                let name = format!("{}_{}", act.stem(), slot.suffix());
                let mut best: Option<(usize, i32)> = None;
                for (i, seq) in sequences.iter().enumerate() {
                    if !seq.activity().eq_ignore_ascii_case(&name) {
                        continue;
                    }
                    // Strictly greater, so a tie keeps the lowest index.
                    if best.is_none_or(|(_, w)| seq.actweight() > w) {
                        best = Some((i, seq.actweight()));
                    }
                }
                cells[act.index()][column(Some(slot))] =
                    best.and_then(|(i, _)| u16::try_from(i).ok());
            }
        }
        ActivityTable { cells }
    }

    /// The sequence for `<stem>_<SUFFIX>`, else the same act as primary, secondary, melee.
    pub(crate) fn get(&self, act: Act, slot: Option<AnimSlot>) -> Option<usize> {
        let row = &self.cells[act.index()];
        let exact = slot.and_then(|s| row[column(Some(s))]);
        exact
            .or_else(|| FALLBACK.iter().find_map(|s| row[column(Some(*s))]))
            .map(usize::from)
    }

    /// The main activity for `state`, else the standing one.
    pub(crate) fn main(&self, state: MoveState, slot: Option<AnimSlot>) -> Option<usize> {
        self.get(Act::Main(state), slot)
            .or_else(|| self.get(Act::Main(MoveState::Stand), slot))
    }

    /// The landing activity; it never falls back to standing.
    pub(crate) fn land(&self, slot: Option<AnimSlot>) -> Option<usize> {
        self.get(Act::Land, slot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_view::studio::pose::test_model::seq;

    fn table(activities: &[&str]) -> ActivityTable {
        let seqs: Vec<Sequence> = activities.iter().map(|a| seq(a, 0)).collect();
        ActivityTable::new(&seqs)
    }

    #[test]
    fn activities_match_ignoring_case() {
        let t = table(&[
            "ACT_MP_JUMP_START_primary",
            "ACT_MP_JUMP_LAND_SECONDARY",
            "act_mp_run_melee",
        ]);
        assert_eq!(
            t.get(Act::Main(MoveState::JumpStart), Some(AnimSlot::Primary)),
            Some(0)
        );
        assert_eq!(t.get(Act::Land, Some(AnimSlot::Secondary)), Some(1));
        assert_eq!(
            t.get(Act::Main(MoveState::Run), Some(AnimSlot::Melee)),
            Some(2)
        );
        assert_eq!(
            t.get(Act::Main(MoveState::Crouch), Some(AnimSlot::Melee)),
            None,
            "CROUCH is not CROUCHWALK"
        );
    }

    #[test]
    fn the_highest_actweight_wins_and_ties_go_to_the_lowest_index() {
        let mut seqs: Vec<Sequence> = (0..4).map(|_| seq("ACT_MP_STAND_MELEE", 0)).collect();
        seqs[1].actweight = 5;
        seqs[2].actweight = 5;
        seqs[3].actweight = 1;
        let t = ActivityTable::new(&seqs);
        assert_eq!(
            t.get(Act::Main(MoveState::Stand), Some(AnimSlot::Melee)),
            Some(1)
        );
    }

    #[test]
    fn a_missing_slot_tries_primary_then_secondary_then_melee() {
        let spy = table(&["ACT_MP_RUN_MELEE", "ACT_MP_RUN_SECONDARY"]);
        assert_eq!(
            spy.get(Act::Main(MoveState::Run), Some(AnimSlot::Item1)),
            Some(1)
        );
        assert_eq!(
            spy.get(Act::Main(MoveState::Run), None),
            Some(1),
            "an unknown weapon falls back alike"
        );
        let melee = table(&["ACT_MP_RUN_MELEE"]);
        assert_eq!(
            melee.get(Act::Main(MoveState::Run), Some(AnimSlot::Pda)),
            Some(0)
        );
        assert_eq!(
            melee.get(Act::Main(MoveState::Stand), Some(AnimSlot::Melee)),
            None
        );
    }

    #[test]
    fn main_falls_back_to_stand_but_land_never_does() {
        let t = table(&["ACT_MP_STAND_SECONDARY"]);
        assert_eq!(
            t.main(MoveState::Airwalk, Some(AnimSlot::Secondary)),
            Some(0)
        );
        assert_eq!(t.land(Some(AnimSlot::Secondary)), None);
        assert_eq!(table(&[]).main(MoveState::Stand, None), None);
    }

    #[test]
    fn slots_parse_case_blind_and_pda2_folds_to_pda() {
        assert_eq!(AnimSlot::parse("ITEM1"), Some(AnimSlot::Item1));
        assert_eq!(AnimSlot::parse("pda2"), Some(AnimSlot::Pda));
        assert_eq!(
            AnimSlot::parse("Melee_AllClass"),
            Some(AnimSlot::MeleeAllclass)
        );
        assert_eq!(AnimSlot::parse("FORCE_NOT_USED"), None);
        assert_eq!(AnimSlot::parse("action"), None);
        for slot in AnimSlot::ALL {
            assert_eq!(AnimSlot::parse(slot.suffix()), Some(slot), "{slot:?}");
        }
    }

    #[test]
    fn states_round_trip_through_their_bits() {
        for state in MoveState::ALL {
            assert_eq!(MoveState::from_bits(state.bits()), state);
        }
        assert_eq!(MoveState::from_bits(7), MoveState::Stand);
    }
}
