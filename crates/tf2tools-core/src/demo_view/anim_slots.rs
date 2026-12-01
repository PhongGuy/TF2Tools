//! Which animation slot TF2 plays each item as, per class, from the game's items_game.txt.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::demo_view::studio::AnimSlot;
use crate::error::AnimSlotsError;
use crate::fonts::keyvalues::{self, KvPair, block, block_named, text};
use crate::fonts::{Platform, read_regular_capped};
use crate::game_icons::ITEMS_GAME_MAX_BYTES;
use crate::weapon_icons::{PREFAB_DEPTH, prefab_map};
use crate::weapons::TfClass;

pub(crate) type Prefabs<'a> = HashMap<String, &'a [KvPair]>;

/// Which slot TF2 animates each item as, per class, read from items_game.txt.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct AnimSlots {
    slots: HashMap<u32, [Option<AnimSlot>; 9]>,
    used: HashMap<u32, u16>,
}

impl AnimSlots {
    /// Per item and class: `anim_slot`, else that class's `used_by_classes` value ("1" means
    /// `item_slot`), else `item_slot`, each through prefabs. Items with no slot for any class
    /// are left out.
    pub fn from_items_game(text: &str) -> AnimSlots {
        let file = keyvalues::parse(text, Platform::current().unwrap_or(Platform::Windows));
        let Some(root) = block_named(&file.pairs, "items_game") else {
            return AnimSlots::default();
        };
        AnimSlots::from_root(root, &prefab_map(root))
    }

    /// The slots from an already parsed `items_game` block and its prefab lookup.
    pub(crate) fn from_root(root: &[KvPair], prefabs: &Prefabs<'_>) -> AnimSlots {
        let mut slots: HashMap<u32, [Option<AnimSlot>; 9]> = HashMap::new();
        let mut used: HashMap<u32, u16> = HashMap::new();
        for pair in root.iter().filter(|p| p.key.eq_ignore_ascii_case("items")) {
            for item in block(pair).unwrap_or_default() {
                let (Ok(defindex), Some(body)) = (item.key.parse::<u32>(), block(item)) else {
                    continue;
                };
                // The first block for a defindex wins, for slots and classes alike.
                if let std::collections::hash_map::Entry::Vacant(entry) = used.entry(defindex) {
                    let mask = TfClass::ALL
                        .iter()
                        .enumerate()
                        .filter(|(_, class)| class_entry(body, prefabs, **class, 0).is_some())
                        .fold(0u16, |mask, (i, _)| mask | 1 << i);
                    if mask != 0 {
                        entry.insert(mask);
                    }
                }
                if slots.contains_key(&defindex) {
                    continue;
                }
                let row = TfClass::ALL.map(|class| class_slot(body, prefabs, class));
                if row.iter().any(Option::is_some) {
                    slots.insert(defindex, row);
                }
            }
        }
        AnimSlots { slots, used }
    }

    /// Reads `<tf_dir>/scripts/items/items_game.txt`, at most 64 MiB.
    pub fn read(tf_dir: &Path) -> Result<AnimSlots, AnimSlotsError> {
        let text = read_items_game(tf_dir)
            .map_err(|(path, source)| AnimSlotsError::ItemsGame { path, source })?;
        Ok(AnimSlots::from_items_game(&text))
    }

    /// The slot `class` animates the item `defindex` as, if it has one.
    pub fn slot(&self, defindex: u32, class: TfClass) -> Option<AnimSlot> {
        let index = TfClass::ALL.iter().position(|c| *c == class)?;
        self.slots.get(&defindex)?[index]
    }

    /// Whether items_game lists `class` in the item's used_by_classes (own or prefab).
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "only the real-install checks ask yet")
    )]
    pub(crate) fn used_by(&self, defindex: u32, class: TfClass) -> bool {
        let Some(index) = TfClass::ALL.iter().position(|c| *c == class) else {
            return false;
        };
        self.used
            .get(&defindex)
            .is_some_and(|mask| mask & 1 << index != 0)
    }

    /// How many items have a slot for at least one class.
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    /// Whether no item has a slot.
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }
}

/// The text of `<tf_dir>/scripts/items/items_game.txt`, at most 64 MiB, invalid UTF-8 replaced;
/// on failure the path and the I/O error.
pub(crate) fn read_items_game(tf_dir: &Path) -> Result<String, (PathBuf, std::io::Error)> {
    let path = tf_dir.join("scripts/items/items_game.txt");
    let read = read_regular_capped(&path, ITEMS_GAME_MAX_BYTES).and_then(|read| {
        read.ok_or_else(|| {
            std::io::Error::other(format!(
                "not a file or over {} MiB",
                ITEMS_GAME_MAX_BYTES / (1024 * 1024)
            ))
        })
    });
    match read {
        Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Err(source) => Err((path, source)),
    }
}

/// One item's slot for one class: its own `anim_slot` first, then the class entry, then `item_slot`.
fn class_slot(item: &[KvPair], prefabs: &Prefabs<'_>, class: TfClass) -> Option<AnimSlot> {
    let item_slot = || slot_through(item, prefabs, "item_slot", 0);
    slot_through(item, prefabs, "anim_slot", 0).or_else(|| {
        match class_entry(item, prefabs, class, 0) {
            Some("1") => item_slot(),
            Some(value) => AnimSlot::parse(value).or_else(item_slot),
            None => item_slot(),
        }
    })
}

/// The first value of `key` that parses as a slot, looking in the pairs and then each prefab.
fn slot_through(
    pairs: &[KvPair],
    prefabs: &Prefabs<'_>,
    key: &str,
    depth: usize,
) -> Option<AnimSlot> {
    let own = pairs.iter().find_map(|pair| match &pair.value {
        keyvalues::KvValue::Text(t) if pair.key.eq_ignore_ascii_case(key) => AnimSlot::parse(t),
        keyvalues::KvValue::Text(_) | keyvalues::KvValue::Block(_) => None,
    });
    own.or_else(|| {
        parents(pairs, prefabs, depth)?
            .find_map(|prefab| slot_through(prefab, prefabs, key, depth + 1))
    })
}

/// The value `used_by_classes` gives `class`, in the pairs and then depth-first through prefabs.
fn class_entry<'a>(
    pairs: &'a [KvPair],
    prefabs: &Prefabs<'a>,
    class: TfClass,
    depth: usize,
) -> Option<&'a str> {
    let own = block_named(pairs, "used_by_classes").and_then(|classes| text(classes, class.name()));
    own.or_else(|| {
        parents(pairs, prefabs, depth)?
            .find_map(|prefab| class_entry(prefab, prefabs, class, depth + 1))
    })
}

/// The prefab blocks a block inherits from, none past the depth cap.
fn parents<'a, 'p>(
    pairs: &[KvPair],
    prefabs: &'p Prefabs<'a>,
    depth: usize,
) -> Option<impl Iterator<Item = &'a [KvPair]> + 'p> {
    if depth >= PREFAB_DEPTH {
        return None;
    }
    let names = text(pairs, "prefab")?.to_ascii_lowercase();
    Some(
        names
            .split_whitespace()
            .filter_map(|name| prefabs.get(name).copied())
            .collect::<Vec<_>>()
            .into_iter(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAME: &str = r#""items_game"
{
    "prefabs"
    {
        "weapon_launcher" { "item_slot" "primary" "anim_slot" "secondary" "used_by_classes" { "demoman" "1" } }
        "weapon_shotgun" { "item_slot" "primary" "used_by_classes" { "engineer" "primary" "soldier" "secondary" } }
        "loop_a" { "prefab" "loop_b" }
        "loop_b" { "prefab" "loop_a" }
    }
    "items"
    {
        "19" { "name" "Launcher" "prefab" "weapon_launcher" }
        "199" { "name" "Shotgun" "prefab" "weapon_shotgun" }
        "30" { "name" "Watch" "item_slot" "pda2" "anim_slot" "FORCE_NOT_USED" "used_by_classes" { "spy" "1" } }
        "42" { "name" "Sandvich" "item_slot" "secondary" "anim_slot" "ITEM1" }
        "200" { "name" "Hat" "item_slot" "head" }
        "300" { "name" "Loop" "prefab" "loop_a" }
        "301" { "name" "Ball" "item_slot" "secondary" "anim_slot" "passtime_ball" }
        "x" { "item_slot" "melee" }
    }
}"#;

    #[test]
    fn slots_come_from_anim_slot_then_used_by_classes_then_item_slot() {
        let s = AnimSlots::from_items_game(GAME);
        assert_eq!(
            s.slot(19, TfClass::Demoman),
            Some(AnimSlot::Secondary),
            "anim_slot through a prefab"
        );
        assert_eq!(s.slot(199, TfClass::Engineer), Some(AnimSlot::Primary));
        assert_eq!(
            s.slot(199, TfClass::Soldier),
            Some(AnimSlot::Secondary),
            "the class's own slot"
        );
        assert_eq!(
            s.slot(199, TfClass::Scout),
            Some(AnimSlot::Primary),
            "no class entry: item_slot"
        );
        assert_eq!(
            s.slot(30, TfClass::Spy),
            Some(AnimSlot::Pda),
            "FORCE_NOT_USED is skipped, pda2 folds"
        );
        assert_eq!(
            s.slot(42, TfClass::Heavy),
            Some(AnimSlot::Item1),
            "case-blind"
        );
        assert_eq!(
            s.slot(301, TfClass::Scout),
            Some(AnimSlot::Secondary),
            "an unknown anim_slot is skipped"
        );
        assert_eq!(s.slot(200, TfClass::Scout), None, "cosmetics have no slot");
        assert_eq!(s.slot(300, TfClass::Scout), None, "a prefab cycle ends");
        assert_eq!(s.slot(7777, TfClass::Scout), None);
        assert_eq!(s.len(), 5);
    }

    #[test]
    fn used_by_follows_used_by_classes_through_prefabs() {
        let s = AnimSlots::from_items_game(
            r#""items_game"
{
    "prefabs" { "weapon_mangler" { "item_slot" "primary" "used_by_classes" { "soldier" "1" } } }
    "items"
    {
        "441" { "name" "Mangler" "prefab" "weapon_mangler" "anim_slot" "primary2" }
        "500" { "name" "Anyone" "item_slot" "melee" }
    }
}"#,
        );
        assert!(s.used_by(441, TfClass::Soldier));
        assert!(!s.used_by(441, TfClass::Scout));
        for class in TfClass::ALL {
            assert!(!s.used_by(500, class), "{class:?}");
        }
    }

    #[test]
    fn text_that_is_no_items_game_gives_no_slots() {
        assert!(AnimSlots::from_items_game("not keyvalues {").is_empty());
        assert!(
            AnimSlots::from_items_game(r#""other" { "items" { "1" { "item_slot" "melee" } } }"#)
                .is_empty()
        );
    }

    #[test]
    fn a_missing_file_is_an_items_game_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            AnimSlots::read(dir.path()),
            Err(AnimSlotsError::ItemsGame { .. })
        ));
    }

    #[test]
    #[ignore = "needs a TF2 game folder in TF2TOOLS_TF2_GAME"]
    fn the_installed_items_game_gives_the_measured_overrides() {
        let game = std::path::PathBuf::from(
            std::env::var("TF2TOOLS_TF2_GAME").expect("TF2TOOLS_TF2_GAME"),
        );
        let s = AnimSlots::read(&game.join("tf")).expect("items_game");
        for (defindex, class, slot) in [
            (19, TfClass::Demoman, AnimSlot::Secondary),
            (20, TfClass::Demoman, AnimSlot::Primary),
            (140, TfClass::Engineer, AnimSlot::Item1),
            (142, TfClass::Engineer, AnimSlot::Item2),
            (42, TfClass::Heavy, AnimSlot::Item1),
            (199, TfClass::Engineer, AnimSlot::Primary),
            (199, TfClass::Soldier, AnimSlot::Secondary),
            (25, TfClass::Engineer, AnimSlot::Pda),
            (28, TfClass::Engineer, AnimSlot::Building),
        ] {
            assert_eq!(s.slot(defindex, class), Some(slot), "{defindex} {class:?}");
        }
        assert!(s.len() > 100, "{}", s.len());
    }
}
