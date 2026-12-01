//! Viewmodel activity lookup: which arms sequences play `ACT_<SLOT>_VM_<NAME>` per weapon slot.

use super::input::AnimSlot;
use crate::demo_view::studio::Sequence;

/// The lookback for weapon switches and viewmodel events, in seconds.
pub(crate) const VIEW_LOOKBACK_S: f32 = 2.0;
/// Sequences kept per (slot, name).
pub(crate) const MAX_VARIANTS: usize = 8;

/// The NAME in `ACT_<SLOT>_VM_<NAME>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VmName {
    Idle,
    Draw,
    PrimaryAttack,
    HitCenter,
    SwingHard,
    SecondaryAttack,
    Reload,
}

impl VmName {
    const ALL: [VmName; 7] = [
        VmName::Idle,
        VmName::Draw,
        VmName::PrimaryAttack,
        VmName::HitCenter,
        VmName::SwingHard,
        VmName::SecondaryAttack,
        VmName::Reload,
    ];

    /// "IDLE", "DRAW", "PRIMARYATTACK", "HITCENTER", "SWINGHARD", "SECONDARYATTACK", "RELOAD".
    pub(crate) fn text(self) -> &'static str {
        match self {
            VmName::Idle => "IDLE",
            VmName::Draw => "DRAW",
            VmName::PrimaryAttack => "PRIMARYATTACK",
            VmName::HitCenter => "HITCENTER",
            VmName::SwingHard => "SWINGHARD",
            VmName::SecondaryAttack => "SECONDARYATTACK",
            VmName::Reload => "RELOAD",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// What a shot plays, in order of preference: a gun's attack, else a melee swing, else IDLE.
pub(crate) const FIRE: [VmName; 4] = [
    VmName::PrimaryAttack,
    VmName::HitCenter,
    VmName::SwingHard,
    VmName::Idle,
];
/// What an alt-fire plays, falling back through the fire names.
pub(crate) const ALT_FIRE: [VmName; 5] = [
    VmName::SecondaryAttack,
    VmName::PrimaryAttack,
    VmName::HitCenter,
    VmName::SwingHard,
    VmName::Idle,
];
/// What a reload plays.
pub(crate) const RELOAD: [VmName; 2] = [VmName::Reload, VmName::Idle];
/// What a weapon switch plays.
pub(crate) const DRAW: [VmName; 2] = [VmName::Draw, VmName::Idle];

const NAMES: usize = VmName::ALL.len();

/// Arms sequence indices by weapon slot and viewmodel name, built once per rig.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ViewTable {
    cells: [[Vec<u16>; NAMES]; AnimSlot::ALL.len()],
}

fn column(slot: AnimSlot) -> usize {
    AnimSlot::ALL
        .iter()
        .position(|s| *s == slot)
        .unwrap_or_default()
}

/// The activity a slot plays a name as. PRIMARY2 borrows the primary activities, reloading
/// with the third primary reload, as the game's viewmodel activity table does. That table has
/// no BUILDING rows, so a building tool such as the sapper plays the plain `ACT_VM_<NAME>`.
fn activity(slot: AnimSlot, name: VmName) -> String {
    match (slot, name) {
        (AnimSlot::Building, _) => format!("ACT_VM_{}", name.text()),
        (AnimSlot::Primary2, VmName::Reload) => "ACT_PRIMARY_VM_RELOAD_3".to_owned(),
        (AnimSlot::Primary2, VmName::Idle | VmName::Draw | VmName::PrimaryAttack) => {
            format!("ACT_PRIMARY_VM_{}", name.text())
        }
        _ => format!("ACT_{}_VM_{}", slot.suffix(), name.text()),
    }
}

impl ViewTable {
    /// Every sequence whose activity is exactly `ACT_<slot.suffix()>_VM_<NAME>` (PRIMARY2 and
    /// Building per `activity`), ASCII case-blind.
    pub(crate) fn new(sequences: &[Sequence]) -> ViewTable {
        let mut cells: [[Vec<u16>; NAMES]; AnimSlot::ALL.len()] = Default::default();
        for slot in AnimSlot::ALL {
            for name in VmName::ALL {
                let act = activity(slot, name);
                // Indices past u16 cannot be stored; the cap keeps the lowest ones.
                cells[column(slot)][name.index()] = sequences
                    .iter()
                    .enumerate()
                    .filter(|(_, seq)| seq.activity().eq_ignore_ascii_case(&act))
                    .filter_map(|(i, _)| u16::try_from(i).ok())
                    .take(MAX_VARIANTS)
                    .collect();
            }
        }
        ViewTable { cells }
    }

    /// That slot and name's sequences in index order, at most `MAX_VARIANTS`.
    pub(crate) fn variants(&self, slot: AnimSlot, name: VmName) -> &[u16] {
        &self.cells[column(slot)][name.index()]
    }

    /// Bytes this table holds on the heap.
    pub(crate) fn heap_bytes(&self) -> usize {
        self.cells
            .iter()
            .flatten()
            .map(Vec::capacity)
            .sum::<usize>()
            * size_of::<u16>()
    }

    /// The first name in `names` the slot has, variant `pick % count`.
    pub(crate) fn first(&self, slot: AnimSlot, names: &[VmName], pick: u32) -> Option<usize> {
        names.iter().find_map(|&name| {
            let found = self.variants(slot, name);
            let count = u32::try_from(found.len()).ok().filter(|&n| n > 0)?;
            let at = usize::try_from(pick % count).ok()?;
            found.get(at).copied().map(usize::from)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_view::studio::pose::test_model::seq;

    fn table(acts: &[&str]) -> ViewTable {
        let seqs: Vec<Sequence> = acts.iter().map(|a| seq(a, 0)).collect();
        ViewTable::new(&seqs)
    }

    #[test]
    fn names_match_ignoring_case_per_slot() {
        let t = table(&[
            "ACT_PRIMARY_VM_IDLE",
            "act_melee_vm_Throw",
            "ACT_MELEE_VM_hitcenter",
            "ACT_MELEE_ALLCLASS_VM_IDLE",
        ]);
        assert_eq!(t.variants(AnimSlot::Primary, VmName::Idle), &[0]);
        assert_eq!(t.variants(AnimSlot::Melee, VmName::HitCenter), &[2]);
        assert_eq!(t.variants(AnimSlot::MeleeAllclass, VmName::Idle), &[3]);
        assert!(
            t.variants(AnimSlot::Melee, VmName::Idle).is_empty(),
            "MELEE is not MELEE_ALLCLASS"
        );
        assert!(t.variants(AnimSlot::Secondary, VmName::Idle).is_empty());
    }

    #[test]
    fn suffixed_variants_are_never_used() {
        let t = table(&["ACT_PRIMARY_VM_RELOAD_2", "ACT_PRIMARY_VM_PRIMARYATTACK_3"]);
        assert!(t.variants(AnimSlot::Primary, VmName::Reload).is_empty());
        assert_eq!(t.first(AnimSlot::Primary, &FIRE, 0), None);
    }

    #[test]
    fn the_first_present_name_wins_and_variants_go_by_pick() {
        let t = table(&[
            "ACT_MELEE_VM_SWINGHARD",
            "ACT_MELEE_VM_HITCENTER",
            "ACT_MELEE_VM_IDLE",
            "ACT_MELEE_VM_HITCENTER",
        ]);
        assert_eq!(t.variants(AnimSlot::Melee, VmName::HitCenter), &[1, 3]);
        assert_eq!(t.first(AnimSlot::Melee, &FIRE, 10), Some(1));
        assert_eq!(t.first(AnimSlot::Melee, &FIRE, 11), Some(3));
        assert_eq!(t.first(AnimSlot::Melee, &DRAW, 7), Some(2), "no DRAW: IDLE");
        assert_eq!(t.first(AnimSlot::Melee, &[VmName::Draw], 0), None);
        assert_eq!(t.first(AnimSlot::Melee, &ALT_FIRE, 10), Some(1));
    }

    #[test]
    fn primary2_plays_the_primary_activities() {
        let t = table(&["ACT_PRIMARY_VM_IDLE"]);
        assert_eq!(t.variants(AnimSlot::Primary2, VmName::Idle), &[0]);
        assert_eq!(t.variants(AnimSlot::Primary, VmName::Idle), &[0]);
        // The game has no PRIMARY2 alt-fire row, so alt-fire falls through to the primary attack.
        let alt = table(&["ACT_PRIMARY_VM_SECONDARYATTACK"]);
        assert!(
            alt.variants(AnimSlot::Primary2, VmName::SecondaryAttack)
                .is_empty()
        );
    }

    #[test]
    fn primary2_reloads_with_the_third_primary_reload_only() {
        let t = table(&["ACT_PRIMARY_VM_RELOAD_3"]);
        for slot in AnimSlot::ALL {
            for name in VmName::ALL {
                let want: &[u16] = if (slot, name) == (AnimSlot::Primary2, VmName::Reload) {
                    &[0]
                } else {
                    &[]
                };
                assert_eq!(t.variants(slot, name), want, "{slot:?} {name:?}");
            }
        }
    }

    #[test]
    fn a_primary2_activity_fills_nothing() {
        let t = table(&["ACT_PRIMARY2_VM_IDLE"]);
        for slot in AnimSlot::ALL {
            for name in VmName::ALL {
                assert!(t.variants(slot, name).is_empty(), "{slot:?} {name:?}");
            }
        }
    }

    #[test]
    fn building_plays_the_plain_viewmodel_activities_only() {
        let t = table(&["ACT_VM_IDLE", "ACT_BUILDING_VM_IDLE", "ACT_VM_DRAW"]);
        for slot in AnimSlot::ALL {
            for name in VmName::ALL {
                let want: &[u16] = match (slot, name) {
                    (AnimSlot::Building, VmName::Idle) => &[0],
                    (AnimSlot::Building, VmName::Draw) => &[2],
                    _ => &[],
                };
                assert_eq!(t.variants(slot, name), want, "{slot:?} {name:?}");
            }
        }
    }

    #[test]
    fn variants_are_capped() {
        let t = table(&["ACT_PRIMARY_VM_IDLE"; 20]);
        assert_eq!(
            t.variants(AnimSlot::Primary, VmName::Idle).len(),
            MAX_VARIANTS
        );
        assert_eq!(t.variants(AnimSlot::Primary, VmName::Idle)[0], 0);
    }
}
