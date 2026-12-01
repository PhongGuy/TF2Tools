//! Which model each weapon shows in third person, per class, from the game's items_game.txt.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::demo_view::anim_slots::{AnimSlots, Prefabs, read_items_game};
use crate::error::WeaponModelsError;
use crate::fonts::Platform;
use crate::fonts::keyvalues::{self, KvPair, block, block_named, text};
use crate::hud_maker::Team;
use crate::weapon_icons::{PREFAB_DEPTH, inherited, prefab_map};
use crate::weapons::TfClass;

/// Lowercased, `\` to `/`; must start `models/`, end `.mdl`, hold no `..` or `:`. None otherwise.
pub(crate) fn clean_model_path(raw: &str) -> Option<String> {
    let path = raw.replace('\\', "/").to_ascii_lowercase();
    // The include rule: no drive or stream colon, and no empty, `.` or `..` segment.
    let safe = !path.contains(':')
        && path
            .split('/')
            .all(|segment| !matches!(segment, "" | "." | ".."));
    (safe && path.starts_with("models/") && path.ends_with(".mdl")).then_some(path)
}

/// Each tf_weapon_* or saxxy item's third-person model, per class.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct WeaponModels {
    models: HashMap<u32, [Option<String>; 9]>,
    /// Style 0's (RED, BLU) skins, kept only for weapons that name at least one.
    skins: HashMap<u32, (Option<u8>, Option<u8>)>,
}

impl WeaponModels {
    /// Per weapon and class: the class's `model_player_per_class` entry, else `model_player`,
    /// each through prefabs and kept only when it is a clean `models/*.mdl` path. Weapons with
    /// no usable model for any class are left out.
    pub fn from_items_game(text: &str) -> WeaponModels {
        ItemTables::from_items_game(text).models
    }

    /// The models from an already parsed `items_game` block and its prefab lookup.
    pub(crate) fn from_root(root: &[KvPair], prefabs: &Prefabs<'_>) -> WeaponModels {
        // The first definition of a defindex wins even when it is no weapon, as in the game.
        let mut seen = HashSet::new();
        let mut models = HashMap::new();
        let mut skins = HashMap::new();
        for pair in root.iter().filter(|p| p.key.eq_ignore_ascii_case("items")) {
            for item in block(pair).unwrap_or_default() {
                let (Ok(defindex), Some(body)) = (item.key.parse::<u32>(), block(item)) else {
                    continue;
                };
                if !seen.insert(defindex) || !is_weapon(body, prefabs) {
                    continue;
                }
                let row = TfClass::ALL.map(|class| class_model(body, prefabs, class));
                if row.iter().any(Option::is_some) {
                    models.insert(defindex, row);
                    let style = (
                        style_skin(body, prefabs, "skin_red", 0),
                        style_skin(body, prefabs, "skin_blu", 0),
                    );
                    if style != (None, None) {
                        skins.insert(defindex, style);
                    }
                }
            }
        }
        WeaponModels { models, skins }
    }

    /// Reads `<tf_dir>/scripts/items/items_game.txt`, at most 64 MiB.
    pub fn read(tf_dir: &Path) -> Result<WeaponModels, WeaponModelsError> {
        Ok(ItemTables::read(tf_dir)?.models)
    }

    /// The model path `class` shows for the item `defindex`, if it has one.
    pub fn model(&self, defindex: u32, class: TfClass) -> Option<&str> {
        let index = TfClass::ALL.iter().position(|c| *c == class)?;
        self.models.get(&defindex)?[index].as_deref()
    }

    /// Style "0"'s `skin_red`/`skin_blu` through prefabs, else 0 for RED and 1 for BLU. A value
    /// that is not a u8 counts as absent. The same for every class; the model clamps it.
    pub fn skin(&self, defindex: u32, _class: TfClass, team: Team) -> u8 {
        let (red, blu) = self.skins.get(&defindex).copied().unwrap_or_default();
        match team {
            Team::Red => red.unwrap_or(0),
            Team::Blue => blu.unwrap_or(1),
        }
    }

    /// Every (defindex, class, path) with a model, in no set order.
    pub fn iter(&self) -> impl Iterator<Item = (u32, TfClass, &str)> + '_ {
        self.models.iter().flat_map(|(&defindex, row)| {
            TfClass::ALL
                .iter()
                .zip(row)
                .filter_map(move |(&class, path)| Some((defindex, class, path.as_deref()?)))
        })
    }

    /// How many items have a model for at least one class.
    pub fn len(&self) -> usize {
        self.models.len()
    }

    /// Whether no item has a model.
    pub fn is_empty(&self) -> bool {
        self.models.is_empty()
    }
}

/// Whether the item's `item_class`, through prefabs, is `saxxy` or a `tf_weapon_*`.
fn is_weapon(item: &[KvPair], prefabs: &Prefabs<'_>) -> bool {
    inherited(item, prefabs, "item_class").is_some_and(|class| {
        class.eq_ignore_ascii_case("saxxy")
            || class
                .get(..10)
                .is_some_and(|start| start.eq_ignore_ascii_case("tf_weapon_"))
    })
}

/// One weapon's model for one class: its per-class entry first, then `model_player`.
fn class_model(item: &[KvPair], prefabs: &Prefabs<'_>, class: TfClass) -> Option<String> {
    per_class_entry(item, prefabs, class, 0)
        .and_then(clean_model_path)
        .or_else(|| inherited(item, prefabs, "model_player").and_then(clean_model_path))
}

/// The value `model_player_per_class` gives `class`, in the pairs and then depth-first through
/// prefabs, none past the depth cap.
fn per_class_entry<'a>(
    pairs: &'a [KvPair],
    prefabs: &Prefabs<'a>,
    class: TfClass,
    depth: usize,
) -> Option<&'a str> {
    let own = block_named(pairs, "model_player_per_class")
        .and_then(|classes| text(classes, class.name()));
    if own.is_some() || depth >= PREFAB_DEPTH {
        return own;
    }
    text(pairs, "prefab")?
        .split_whitespace()
        .filter_map(|name| prefabs.get(&name.to_ascii_lowercase()).copied())
        .find_map(|prefab| per_class_entry(prefab, prefabs, class, depth + 1))
}

/// One team's skin from `visuals/styles/"0"`, in the pairs and then depth-first through
/// prefabs, none past the depth cap. A value that is not a u8 is passed over.
fn style_skin(pairs: &[KvPair], prefabs: &Prefabs<'_>, key: &str, depth: usize) -> Option<u8> {
    let own = block_named(pairs, "visuals")
        .and_then(|visuals| block_named(visuals, "styles"))
        .and_then(|styles| block_named(styles, "0"))
        .and_then(|style| text(style, key))
        .and_then(|value| value.trim().parse::<u8>().ok());
    if own.is_some() || depth >= PREFAB_DEPTH {
        return own;
    }
    text(pairs, "prefab")?
        .split_whitespace()
        .filter_map(|name| prefabs.get(&name.to_ascii_lowercase()).copied())
        .find_map(|prefab| style_skin(prefab, prefabs, key, depth + 1))
}

/// Both item tables from one parse of items_game.txt.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct ItemTables {
    slots: AnimSlots,
    models: WeaponModels,
}

impl ItemTables {
    /// The animation slots and weapon models of items_game.txt text; text with no
    /// `items_game` block gives two empty tables.
    pub fn from_items_game(text: &str) -> ItemTables {
        let file = keyvalues::parse(text, Platform::current().unwrap_or(Platform::Windows));
        let Some(root) = block_named(&file.pairs, "items_game") else {
            return ItemTables::default();
        };
        let prefabs = prefab_map(root);
        ItemTables {
            slots: AnimSlots::from_root(root, &prefabs),
            models: WeaponModels::from_root(root, &prefabs),
        }
    }

    /// Reads `<tf_dir>/scripts/items/items_game.txt` once for both tables, at most 64 MiB.
    /// `NoInstall` when `tf_dir` is not a directory, `Unreadable` for any failure on the file.
    pub fn read(tf_dir: &Path) -> Result<ItemTables, WeaponModelsError> {
        if !tf_dir.is_dir() {
            return Err(WeaponModelsError::NoInstall);
        }
        let text = read_items_game(tf_dir).map_err(|(path, source)| {
            WeaponModelsError::Unreadable(format!("{}: {source}", path.display()))
        })?;
        Ok(ItemTables::from_items_game(&text))
    }

    /// The animation slot table.
    pub fn slots(&self) -> &AnimSlots {
        &self.slots
    }

    /// The weapon model table.
    pub fn models(&self) -> &WeaponModels {
        &self.models
    }

    /// Both tables, by value.
    pub fn into_parts(self) -> (AnimSlots, WeaponModels) {
        (self.slots, self.models)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAME: &str = r#""items_game"
{
    "prefabs"
    {
        "weapon_bat" { "item_class" "tf_weapon_bat" "model_player" "models/weapons/c_models/c_bat.mdl" "item_slot" "melee" }
        "valve" { "prefab" "weapon_bat" }
        "katana_models" { "model_player_per_class" { "soldier" "models/katana_soldier.mdl" "demoman" "models/katana_demo.mdl" } }
    }
    "items"
    {
        "0" { "name" "Bat" "prefab" "valve" }
        "357" { "item_class" "tf_weapon_katana" "model_player" "models/katana.mdl" "prefab" "katana_models" "item_slot" "melee" }
        "358" { "item_class" "tf_weapon_katana" "model_player_per_class" { "soldier" "models/only_soldier.mdl" } }
        "5" { "name" "Fists" "item_class" "tf_weapon_fists" "item_slot" "melee" }
        "264" { "name" "Frying Pan" "item_class" "saxxy" "model_player" "models/weapons/c_models/c_frying_pan.mdl" }
        "200" { "name" "Hat" "item_class" "tf_wearable" "model_player" "models/player/items/hat.mdl" }
        "900" { "item_class" "tf_weapon_bat" "model_player" "../models/x.mdl" }
        "901" { "item_class" "tf_weapon_bat" "model_player" "models/../x.mdl" }
        "902" { "item_class" "tf_weapon_bat" "model_player" "/models/x.mdl" }
        "903" { "item_class" "tf_weapon_bat" "model_player" "models/x.vtf" }
        "904" { "item_class" "TF_WEAPON_BAT" "model_player" "models/c:x.mdl" }
        "0" { "name" "Duplicate" "item_class" "tf_weapon_bat" "model_player" "models/other.mdl" }
    }
}"#;

    #[test]
    fn weapon_models_come_per_class_then_from_model_player_through_prefabs() {
        let m = WeaponModels::from_items_game(GAME);
        assert_eq!(
            m.model(0, TfClass::Scout),
            Some("models/weapons/c_models/c_bat.mdl"),
            "two prefabs deep"
        );
        assert_eq!(
            m.model(357, TfClass::Soldier),
            Some("models/katana_soldier.mdl")
        );
        assert_eq!(
            m.model(357, TfClass::Demoman),
            Some("models/katana_demo.mdl"),
            "keyed demoman, not demo"
        );
        assert_eq!(
            m.model(357, TfClass::Scout),
            Some("models/katana.mdl"),
            "no class entry: model_player"
        );
        assert_eq!(
            m.model(358, TfClass::Soldier),
            Some("models/only_soldier.mdl")
        );
        assert_eq!(m.model(358, TfClass::Scout), None, "per-class only");
        assert_eq!(m.model(5, TfClass::Heavy), None, "fists have no model");
        assert_eq!(
            m.model(264, TfClass::Spy),
            Some("models/weapons/c_models/c_frying_pan.mdl"),
            "saxxy"
        );
        assert_eq!(
            m.model(200, TfClass::Scout),
            None,
            "cosmetics are not weapons"
        );
        for bad in 900..=904 {
            assert_eq!(m.model(bad, TfClass::Scout), None, "{bad}");
        }
        assert_eq!(m.model(7777, TfClass::Scout), None);
        assert_eq!((m.len(), m.iter().count()), (4, 9 + 9 + 1 + 9));
    }

    #[test]
    fn model_paths_are_cleaned_or_dropped() {
        assert_eq!(
            clean_model_path("Models\\Weapons\\C_Bat.MDL").as_deref(),
            Some("models/weapons/c_bat.mdl")
        );
        assert_eq!(
            clean_model_path("models/x.mdl").as_deref(),
            Some("models/x.mdl")
        );
        for bad in [
            "",
            "models/../x.mdl",
            "../models/x.mdl",
            "/models/x.mdl",
            "models/x.vtf",
            "models/c:x.mdl",
            "materials/x.mdl",
        ] {
            assert_eq!(clean_model_path(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn one_parse_gives_both_tables() {
        let tables = ItemTables::from_items_game(GAME);
        assert_eq!(tables.models(), &WeaponModels::from_items_game(GAME));
        assert_eq!(tables.slots(), &AnimSlots::from_items_game(GAME));
        assert!(tables.slots().slot(0, TfClass::Scout).is_some());
        assert!(
            ItemTables::from_items_game("not keyvalues {")
                .models()
                .is_empty()
        );
    }

    #[test]
    fn reading_needs_a_game_folder_and_its_items_game() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            WeaponModels::read(&dir.path().join("none")),
            Err(WeaponModelsError::NoInstall)
        ));
        assert!(matches!(
            WeaponModels::read(dir.path()),
            Err(WeaponModelsError::Unreadable(_))
        ));
        let items = dir.path().join("scripts/items");
        std::fs::create_dir_all(&items).unwrap();
        std::fs::write(items.join("items_game.txt"), GAME).unwrap();
        assert_eq!(WeaponModels::read(dir.path()).unwrap().len(), 4);
        let tables = ItemTables::read(dir.path()).unwrap();
        assert!(tables.models().len() == 4 && !tables.slots().is_empty());
    }

    // The app's loader thread owns all of these, so each must cross threads.
    #[test]
    fn the_loaded_models_and_tables_move_to_a_loader_thread() {
        fn send_sync<T: Send + Sync>() {}
        send_sync::<crate::WeaponModel>();
        send_sync::<crate::ArmsRig>();
        send_sync::<crate::BoneMerge>();
        send_sync::<WeaponModels>();
        send_sync::<ItemTables>();
    }

    const STYLED: &str = r#""items_game" {
    "prefabs" {
        "medigun_look" { "visuals" { "styles" { "0" { "skin_red" "0" "skin_blu" "1" } } } }
        "blue_only" { "visuals" { "styles" { "0" { "skin_blu" "4" } } } }
    }
    "items" {
        "29" { "item_class" "tf_weapon_medigun" "prefab" "medigun_look"
               "model_player" "models/weapons/c_models/c_medigun/c_medigun.mdl" }
        "211" { "item_class" "tf_weapon_medigun" "prefab" "medigun_look"
                "model_player" "models/weapons/c_models/c_medigun/c_medigun.mdl"
                "visuals" { "styles" { "0" { "skin_red" "2" "skin_blu" "3" }
                                       "1" { "skin_red" "6" "skin_blu" "7" } } } }
        "13" { "item_class" "tf_weapon_scattergun" "model_player" "models/weapons/c_models/c_scattergun.mdl" }
        "500" { "item_class" "tf_weapon_bat" "model_player" "models/weapons/c_models/c_bat.mdl"
                "visuals" { "styles" { "0" { "skin_red" "x" "skin_blu" "300" } } } }
        "501" { "item_class" "tf_weapon_bat" "prefab" "blue_only" "model_player" "models/weapons/c_models/c_bat.mdl" }
    }
}"#;

    #[test]
    fn weapon_skins_come_from_style_zero_through_prefabs() {
        let table = WeaponModels::from_items_game(STYLED);
        let both = |d| {
            (
                table.skin(d, TfClass::Medic, Team::Red),
                table.skin(d, TfClass::Medic, Team::Blue),
            )
        };
        assert_eq!(both(29), (0, 1), "through a prefab");
        assert_eq!(
            both(211),
            (2, 3),
            "the item's own style 0 wins over its prefab and style 1"
        );
        assert_eq!(both(13), (0, 1), "no style");
        assert_eq!(both(500), (0, 1), "values that are not a skin");
        assert_eq!(both(501), (0, 4), "one team named");
        assert_eq!(both(99_999), (0, 1), "an unknown item");
        assert_eq!(
            table.skin(211, TfClass::Scout, Team::Blue),
            3,
            "styles are not per class"
        );
        assert_eq!(
            ItemTables::from_items_game(STYLED).models(),
            &table,
            "one parse fills the same skins"
        );
    }
}
