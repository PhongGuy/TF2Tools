//! Which item each weapon entity is, so a player's active-weapon handle names its defindex.

/// The networked handle value for no entity: all 21 bits set.
pub(crate) const NULL_HANDLE: i64 = (1 << 21) - 1;
/// A handle's entity index takes its low 11 bits (`MAX_EDICT_BITS`) and the serial the next 10.
const INDEX_BITS: u32 = 11;
const SERIAL_MASK: i64 = (1 << 10) - 1;
const MAX_ENTITIES: u32 = 1 << INDEX_BITS;

/// Whether a server class's flattened props carry `m_iItemDefinitionIndex` (weapons and wearables).
pub(crate) fn is_item_class<'a>(prop_names: impl IntoIterator<Item = &'a str>) -> bool {
    prop_names
        .into_iter()
        .any(|name| name == "m_iItemDefinitionIndex")
}

/// Each live entity's serial and, once sent, its item definition index, in a slot per entity
/// index since every player row resolves a handle each tick.
#[derive(Debug, Default, Clone)]
pub(crate) struct WeaponEntities {
    live: Vec<Option<(u32, Option<u32>)>>,
}

impl WeaponEntities {
    /// A new life of `entity` with `serial`; it forgets any defindex the slot held before.
    pub(crate) fn enter(&mut self, entity: u32, serial: u32) {
        if entity < MAX_ENTITIES {
            if self.live.is_empty() {
                self.live.resize(MAX_ENTITIES as usize, None);
            }
            self.live[entity as usize] = Some((serial, None));
        }
    }

    /// Names a known entity's item; unknown entities and values outside u32 are ignored.
    pub(crate) fn set_defindex(&mut self, entity: u32, defindex: i64) {
        if let (Some(Some(slot)), Ok(defindex)) =
            (self.live.get_mut(entity as usize), u32::try_from(defindex))
        {
            slot.1 = Some(defindex);
        }
    }

    /// Whether `entity` is known and still waits for its defindex.
    pub(crate) fn wants_props(&self, entity: u32) -> bool {
        self.get(entity).is_some_and(|(_, d)| d.is_none())
    }

    /// Forgets `entity`.
    pub(crate) fn remove(&mut self, entity: u32) {
        if let Some(slot) = self.live.get_mut(entity as usize) {
            *slot = None;
        }
    }

    fn get(&self, entity: u32) -> Option<(u32, Option<u32>)> {
        self.live.get(entity as usize).copied().flatten()
    }

    /// The defindex a handle names: index in the low 11 bits, serial in the next 10. None for
    /// the null handle, a stale serial, or an entity without a defindex yet.
    pub(crate) fn resolve(&self, handle: i64) -> Option<u32> {
        if !(0..NULL_HANDLE).contains(&handle) {
            return None;
        }
        let entity = u32::try_from(handle & i64::from(MAX_ENTITIES - 1)).ok()?;
        let serial = u32::try_from((handle >> INDEX_BITS) & SERIAL_MASK).ok()?;
        match self.get(entity) {
            Some((s, defindex)) if s == serial => defindex,
            _ => None,
        }
    }
}

/// The handle of `entity` in its life `serial`.
#[cfg(test)]
pub(crate) fn handle(entity: u32, serial: u32) -> i64 {
    i64::from(entity) | i64::from(serial) << INDEX_BITS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_handle_needs_its_serial_and_a_defindex() {
        let mut w = WeaponEntities::default();
        w.enter(50, 7);
        assert_eq!(w.resolve(handle(50, 7)), None, "no defindex yet");
        assert!(w.wants_props(50));
        w.set_defindex(50, 205);
        assert!(!w.wants_props(50));
        assert_eq!(w.resolve(handle(50, 7)), Some(205));
        assert_eq!(w.resolve(handle(50, 8)), None, "a stale serial");
        assert_eq!(w.resolve(NULL_HANDLE), None);
        assert_eq!(w.resolve(-1), None);
        w.enter(50, 9);
        assert_eq!(
            w.resolve(handle(50, 9)),
            None,
            "a new life in the slot starts over"
        );
        w.set_defindex(50, 18);
        w.remove(50);
        assert_eq!(w.resolve(handle(50, 9)), None);
    }

    #[test]
    fn only_classes_sending_a_defindex_are_items() {
        assert!(is_item_class(["m_iTeamNum", "m_iItemDefinitionIndex"]));
        assert!(!is_item_class(["m_fFlags", "m_vecOrigin"]));
        assert!(!is_item_class([]));
    }

    #[test]
    fn hostile_indices_and_values_are_refused() {
        let mut w = WeaponEntities::default();
        w.enter(5000, 1);
        assert!(!w.wants_props(5000));
        w.set_defindex(99, 18);
        assert_eq!(w.resolve(handle(99, 0)), None, "never entered");
        w.enter(10, 0);
        w.set_defindex(10, -4);
        w.set_defindex(10, i64::from(u32::MAX) + 1);
        assert_eq!(w.resolve(handle(10, 0)), None);
    }
}
