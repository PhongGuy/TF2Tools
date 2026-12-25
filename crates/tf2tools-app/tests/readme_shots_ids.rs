//! `make readme-shots` finds things by element id and nothing else runs it, so every id it
//! names is checked here against the ids the app really builds.

use std::path::PathBuf;
use std::process::Command;

use gpui_kit::ElementId;
use tf2tools_app::ids;
use tf2tools_app::pages::crosshair_maker::starter::Starter;
use tf2tools_app::shell::route::Page;
use tf2tools_core::{GbId, PartKey, ProfileId, Scene, SteamId, StoreKind, TfClass};

fn name(id: ElementId) -> String {
    match id {
        ElementId::Name(name) => name.to_string(),
        other => panic!("not a named id: {other:?}"),
    }
}

/// A keyed id with the last key cut off: what the script looks for when any card or chip will do.
fn any(id: ElementId) -> String {
    let id = name(id);
    let at = id.rfind(':').expect("a keyed id");
    id[..=at].to_owned()
}

/// Every id the script may name, built by the app's own id functions.
fn known() -> Vec<String> {
    let player = SteamId::from_id64(76_561_197_960_287_930).unwrap();
    let mut known: Vec<String> = Page::ALL
        .into_iter()
        .flat_map(|page| [name(ids::nav(page)), name(ids::page(page))])
        .collect();
    known.extend(
        [
            ids::SIDEBAR,
            ids::SIDEBAR_TOGGLE,
            ids::HUD_FONTS_SKIP,
            ids::HUDS_INSTALLED_EMPTY,
            ids::HUDS_INSTALLED_PATH,
            ids::CROSSHAIRS_SEARCH,
            ids::GRAPHICS_STATUS,
            ids::MAPS_GB_SYNC,
            ids::SYNC_BANNER,
            ids::LOGSTF_ADD,
            ids::LOGSTF_CLASS_WEAPONS,
            ids::HUD_MAKER_MENU_BACKGROUND,
            ids::CROSSHAIR_MAKER_STARTERS,
            ids::CROSSHAIR_MAKER_STARTER_USE,
        ]
        .map(str::to_owned),
    );
    known.extend(
        [
            ids::crosshair_builtin("ql_3"),
            ids::sync_ring(StoreKind::Sounds),
            ids::sync_ring(StoreKind::Crosshairs),
            ids::logstf_sync_ring(),
            ids::store_source_chip(Page::Maps, "gamebanana"),
            ids::logstf_class_head("Played"),
            ids::logstf_class(TfClass::Soldier),
            ids::hud_maker_scene(Scene::MainMenu),
            ids::hud_maker_part(&PartKey::new("MainMenuOverride/CharacterSetupButton")),
            ids::crosshair_maker_starter(Starter::CircleWithDot.slug()),
        ]
        .map(name),
    );
    known.extend(
        [
            ids::profile_card(&ProfileId::new("any")),
            ids::addon_gb_card_image("maps", GbId::new(1)),
            ids::logstf_class(TfClass::Soldier),
            ids::logstf_chip(player),
            ids::logstf_chip_rename(player),
            ids::logstf_chip_remove(player),
        ]
        .map(any),
    );
    known
}

/// The ids a dry run names: the ones it acts on, the ones it asks about and the ones it paints over.
fn named(dry_run: &str) -> Vec<String> {
    let mut named = Vec::new();
    for line in dry_run.lines() {
        if let Some(ids) = line.strip_prefix("# blanked ") {
            named.extend(ids.split(' ').map(str::to_owned));
        } else if let Some(question) = line.strip_prefix("# ask ") {
            named.extend(question.split(' ').nth(1).map(str::to_owned));
        } else if let Some((_, rest)) = line.split_once("\"id_suffix\": \"") {
            named.extend(rest.split('"').next().map(str::to_owned));
        }
    }
    named
}

#[test]
fn the_screenshot_script_names_only_ids_the_app_has() {
    let script =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/readme-screenshots.sh");
    let out = Command::new("bash")
        .arg(&script)
        .env("README_SHOTS_DRY_RUN", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let named = named(&String::from_utf8(out.stdout).unwrap());
    assert!(named.len() > 40, "the dry run names too little: {named:?}");
    let known = known();
    let gone: Vec<&String> = named.iter().filter(|id| !known.contains(id)).collect();
    assert!(gone.is_empty(), "the app has no such ids: {gone:?}");
}
