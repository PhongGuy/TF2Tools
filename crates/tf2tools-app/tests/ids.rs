use gpui_kit::ElementId;
use tf2tools_app::ids;
use tf2tools_app::shell::route::Page;
use tf2tools_core::{AddonName, GbId, ProfileId, StoreItemId, StoreKind};

fn name(id: ElementId) -> String {
    match id {
        ElementId::Name(n) => n.to_string(),
        other => panic!("expected a named id, got {other:?}"),
    }
}

#[test]
fn page_ids_use_kebab_slugs() {
    let slugs: Vec<_> = Page::ALL.iter().map(|p| p.slug()).collect();
    assert_eq!(
        slugs,
        [
            "huds",
            "sounds",
            "crosshairs",
            "addons",
            "graphics",
            "profiles",
            "hud-store",
            "sound-store",
            "crosshair-store",
            "addon-store",
            "crosshair-maker",
            "hud-maker",
            "maps",
            "logs-tf",
            "demos-tf",
            "settings",
            "logs"
        ]
    );
    assert_eq!(name(ids::nav(Page::HudStore)), "nav-hud-store");
    assert_eq!(name(ids::page(Page::Logs)), "page-logs");
}

#[test]
fn keyed_ids_carry_the_stable_key() {
    assert_eq!(name(ids::hud_card("budhud")), "hud-card:budhud");
    assert_eq!(name(ids::hud_uninstall("budhud")), "hud-uninstall:budhud");
    assert_eq!(
        name(ids::hud_update_mark("budhud")),
        "hud-update-mark:budhud"
    );
    assert_eq!(name(ids::hud_visit("budhud")), "hud-visit:budhud");
    assert_eq!(
        name(ids::hud_installed_name("budhud")),
        "hud-installed-name:budhud"
    );
    assert_eq!(
        name(ids::sound_card("ding-1a2b3c4d")),
        "sound-card:ding-1a2b3c4d"
    );
    assert_eq!(
        name(ids::crosshair_builtin("cross1")),
        "crosshair-option:builtin:cross1"
    );
    assert_eq!(
        name(ids::crosshair_library("dot-9f")),
        "crosshair-option:library:dot-9f"
    );
    assert_eq!(name(ids::class_tab("scout")), "class-tab:scout");
    assert_eq!(
        name(ids::weapon_row("tf_weapon_scattergun")),
        "weapon-row:tf_weapon_scattergun"
    );
    assert_eq!(name(ids::payload_check(3)), "payload-check:3");
}

#[test]
fn labels_and_titles_match_v5() {
    let names: Vec<_> = Page::ALL.iter().map(|p| (p.label(), p.title())).collect();
    let table: Vec<(&str, &str)> = names
        .iter()
        .map(|(l, t)| (l.as_ref(), t.as_ref()))
        .collect();
    assert_eq!(
        table,
        [
            ("HUDs", "HUDs"),
            ("Sounds", "Sounds"),
            ("Crosshairs", "Crosshairs"),
            ("Add-ons", "Add-ons"),
            ("Graphics", "Graphics"),
            ("Profiles", "Profiles"),
            ("HUD Store", "HUD Store"),
            ("Sound Store", "Sound Store"),
            ("Crosshair Store", "Crosshair Store"),
            ("Add-on Store", "Add-on Store"),
            ("Crosshair Maker", "Crosshair Maker"),
            ("HUD Maker", "HUD Maker"),
            ("Maps", "Maps"),
            ("logs.tf", "logs.tf"),
            ("Demos.tf", "Demos.tf"),
            ("Settings", "Settings"),
            ("Logs", "Activity Log"),
        ]
    );
}

#[test]
fn sound_store_ids_are_keyed_by_store_and_item() {
    let id = StoreItemId::GameBanana(GbId::new(42));
    assert_eq!(
        name(ids::store_play(StoreKind::Sounds, &id)),
        "store-play:sounds:42"
    );
    assert_eq!(
        name(ids::store_category("killsound")),
        "store-category:killsound"
    );
    assert_eq!(ids::SYNC_BANNER, "sync-banner");
    assert_eq!(ids::SYNC_BANNER_COUNT, "sync-banner-count");
    assert_eq!(ids::STORE_PREVIEW, "store-preview");
}

#[test]
fn addon_store_ids_are_stable() {
    assert_eq!(ids::STORE_REFRESH, "store-refresh");
    assert_eq!(ids::ADDON_STORE_TAG, "addon-store-tag");
    assert_eq!(ids::ADDON_STORE_INFO, "addon-store-info");
    assert_eq!(ids::ADDON_STORE_NO_TF2, "addon-store-no-tf2");
    assert_eq!(ids::ADDON_STORE_SOURCES, "addon-store-sources");
    assert_eq!(ids::ADDON_SECTION, "addon-section");
    let flat = StoreItemId::Addon(AddonName::new("mastercomfig-addon-flat-mouse.vpk").unwrap());
    assert_eq!(
        name(ids::store_state(StoreKind::Addons, &flat)),
        "store-state:addons:mastercomfig-addon-flat-mouse.vpk"
    );
}

#[test]
fn log_ids_are_keyed_by_row_id() {
    assert_eq!(name(ids::log_row(42)), "log-row:42");
    assert_eq!(name(ids::log_level(42)), "log-level:42");
    assert_eq!(name(ids::log_details_toggle(7)), "log-details-toggle:7");
    assert_eq!(name(ids::log_details(7)), "log-details:7");
    assert_eq!(ids::LOGS_CLEAR, "logs-clear");
    assert_eq!(ids::LOGS_MORE, "logs-more");
}

#[test]
fn addon_ids_are_keyed_by_asset() {
    let asset = "mastercomfig-addon-no-footsteps.vpk";
    let a = AddonName::new(asset).unwrap();
    for (id, kind) in [
        (ids::addon_card(&a), "addon-card"),
        (ids::addon_check(&a), "addon-check"),
        (ids::addon_tag(&a), "addon-tag"),
        (ids::addon_install(&a), "addon-install"),
        (ids::addon_uninstall(&a), "addon-uninstall"),
        (ids::addon_update(&a), "addon-update"),
        (ids::addon_delete(&a), "addon-delete"),
        (ids::addon_busy(&a), "addon-busy"),
    ] {
        assert_eq!(name(id), format!("{kind}:{asset}"));
    }
    assert_eq!(
        [
            ids::ADDONS_NO_TF2,
            ids::ADDONS_COUNT,
            ids::ADDONS_BROWSE,
            ids::ADDONS_EMPTY,
            ids::ADDONS_EMPTY_BROWSE,
            ids::ADDONS_INSTALLED,
            ids::ADDONS_INSTALLED_EMPTY,
            ids::ADDONS_LIBRARY,
        ],
        [
            "addons-no-tf2",
            "addons-count",
            "addons-browse",
            "addons-empty",
            "addons-empty-browse",
            "addons-installed",
            "addons-installed-empty",
            "addons-library",
        ]
    );
}

#[test]
fn profile_ids_are_keyed_by_profile_id() {
    let id = ProfileId::new("1700000000000-ab12");
    assert_eq!(
        name(ids::profile_card(&id)),
        "profile-card:1700000000000-ab12"
    );
    assert_eq!(
        name(ids::profile_apply_redownload("hud")),
        "profile-apply-redownload:hud"
    );
    assert_eq!(
        name(ids::profile_apply_local("crosshair:tf_weapon_scattergun")),
        "profile-apply-local:crosshair:tf_weapon_scattergun"
    );
    assert_eq!(
        [
            ids::PROFILES_NO_TF2,
            ids::PROFILES_EMPTY,
            ids::PROFILE_APPLY_DIALOG,
            ids::PROFILE_APPLY_TITLE,
            ids::PROFILE_APPLY_INTRO,
            ids::PROFILE_APPLY_ROWS,
            ids::PROFILE_APPLY_ROWS_SCROLLBAR,
            ids::PROFILE_APPLY_NOTHING,
            ids::PROFILE_APPLY_LEFT,
            ids::PROFILE_APPLY_CANCEL,
            ids::PROFILE_APPLY_OK,
        ],
        [
            "profiles-no-tf2",
            "profiles-empty",
            "profile-apply-dialog",
            "profile-apply-title",
            "profile-apply-intro",
            "profile-apply-rows",
            "profile-apply-rows-scrollbar",
            "profile-apply-nothing",
            "profile-apply-left",
            "profile-apply-cancel",
            "profile-apply-ok",
        ]
    );
    assert_eq!(name(ids::profile_apply_row("hud")), "profile-apply-row:hud");
    for (el, want) in [
        (ids::profile_card_picture(&id), "profile-card-picture:"),
        (ids::profile_card_image(&id), "profile-card-image:"),
        (
            ids::profile_card_placeholder(&id),
            "profile-card-placeholder:",
        ),
        (ids::profile_card_active(&id), "profile-card-active:"),
        (ids::profile_card_name(&id), "profile-card-name:"),
        (ids::profile_card_apply(&id), "profile-card-apply:"),
        (ids::profile_card_edit(&id), "profile-card-edit:"),
    ] {
        assert_eq!(name(el), format!("{want}1700000000000-ab12"));
    }
    assert_eq!(
        name(ids::profile_card_line(&id, "hud")),
        "profile-card-line:1700000000000-ab12:hud"
    );
    assert_eq!(
        [
            ids::PROFILES_LEAD,
            ids::PROFILES_LIBRARY,
            ids::PROFILES_GRID
        ],
        ["profiles-lead", "profiles-library", "profiles-grid"]
    );
}

#[test]
fn hud_font_ids_are_stable() {
    assert_eq!(ids::HUD_FONTS_DIALOG, "hud-fonts-dialog");
    assert_eq!(name(ids::hud_fonts_font(2)), "hud-fonts-font:2");
    assert_eq!(name(ids::hud_fonts_issue(0)), "hud-fonts-issue:0");
}

#[test]
fn hud_fonts_list_id_is_stable() {
    assert_eq!(ids::HUD_FONTS_LIST, "hud-fonts-list");
}

#[test]
fn the_curated_os_filter_ids_are_stable() {
    assert_eq!(ids::STORE_FILTER_OS_LABEL, "store-filter-os-label");
    assert_eq!(ids::STORE_FILTER_OS_GROUP, "store-filter-os-group");
    assert_eq!(
        name(ids::store_filter_os(
            tf2tools_app::pages::hud_store::curated::Os::Mac.key()
        )),
        "store-filter-os:mac"
    );
}

#[test]
fn the_curated_facet_filter_ids_are_stable() {
    use tf2tools_app::pages::hud_store::curated::Facet;
    for (facet, key) in [
        (Facet::Flag, "flag"),
        (Facet::Tag, "tag"),
        (Facet::Gamemode, "gamemode"),
        (Facet::Resolution, "resolution"),
    ] {
        assert_eq!(
            name(ids::store_filter(facet.key(), "menus")),
            format!("store-filter:{key}:menus")
        );
    }
}

#[test]
fn the_kit_wrapper_ids_are_stable() {
    assert_eq!(ids::STORE_DETAIL_BAR, "store-detail-bar");
    assert_eq!(ids::STORE_PROGRESS_BAR, "store-progress-bar");
    assert_eq!(ids::GAMEBANANA_CARD, "gamebanana-card");
}

#[test]
fn the_sort_label_id_is_stable() {
    assert_eq!(ids::STORE_SORT_LABEL, "store-sort-label");
    assert_eq!(ids::ADDON_SORT_LABEL, "addon-sort-label");
}

#[test]
fn the_addon_section_select_id_is_stable() {
    assert_eq!(ids::ADDON_SECTION, "addon-section");
    assert_eq!(ids::ADDON_SECTION_LABEL, "addon-section-label");
}

#[test]
fn the_addon_sync_button_id_is_stable() {
    assert_eq!(ids::ADDON_SYNC, "addon-sync");
    assert_eq!(ids::ADDON_GRID_AREA, "addon-grid-area");
}

#[test]
fn store_card_badge_ids_are_keyed_by_store_item_and_position() {
    assert_eq!(
        name(ids::store_card_tag(
            StoreKind::CuratedHuds,
            &StoreItemId::Curated("rayshud".into()),
            2
        )),
        "store-card-tag:curated-huds:rayshud:2"
    );
    assert_eq!(
        name(ids::store_card_category(
            StoreKind::Sounds,
            &StoreItemId::GameBanana(GbId::new(7))
        )),
        "store-card-category:sounds:7"
    );
}

#[test]
fn the_store_card_image_id_is_keyed_by_store_and_item() {
    assert_eq!(
        name(ids::store_card_image(
            StoreKind::CuratedHuds,
            &StoreItemId::Curated("rayshud".into())
        )),
        "store-card-image:curated-huds:rayshud"
    );
}

#[test]
fn the_card_name_and_repo_ids_are_keyed_by_store_and_item() {
    let rays = StoreItemId::Curated("rayshud".into());
    assert_eq!(
        name(ids::store_card_name(StoreKind::CuratedHuds, &rays)),
        "store-card-name:curated-huds:rayshud"
    );
    assert_eq!(
        name(ids::store_card_repo(StoreKind::CuratedHuds, &rays)),
        "store-card-repo:curated-huds:rayshud"
    );
}

#[test]
fn store_detail_badge_ids_are_keyed_by_row_and_position() {
    assert_eq!(
        name(ids::store_detail_tag("flags", 1)),
        "store-detail-tag:flags:1"
    );
    assert_eq!(
        name(ids::store_detail_tag("tags", 0)),
        "store-detail-tag:tags:0"
    );
    assert_eq!(ids::STORE_DETAIL_CATEGORY, "store-detail-category");
}

#[test]
fn store_card_authors_are_keyed_by_store_item() {
    assert_eq!(
        name(ids::store_card_author(
            StoreKind::GameBananaHuds,
            &StoreItemId::GameBanana(GbId::new(8))
        )),
        "store-card-author:gamebanana-huds:8"
    );
}

#[test]
fn store_card_tag_rows_are_keyed_by_store_item() {
    assert_eq!(
        name(ids::store_card_tags(
            StoreKind::GameBananaHuds,
            &StoreItemId::GameBanana(GbId::new(8))
        )),
        "store-card-tags:gamebanana-huds:8"
    );
}

#[test]
fn the_grid_and_list_ids_are_stable() {
    assert_eq!(ids::HUDS_GRID, "huds-grid");
    assert_eq!(ids::HUDS_LIBRARY, "huds-library");
    assert_eq!(ids::SOUNDS_GRID, "sounds-grid");
    assert_eq!(ids::PROFILES_GRID, "profiles-grid");
    assert_eq!(ids::ADDON_STORE_INFO_TEXT, "addon-store-info-text");
    assert_eq!(ids::SOUND_STORE_CARD_TARGET, "sound-card");
}

// ids.rs is the one place element ids are spelt, so pilot QA and tests read them from there.
fn literal_ids_in(dir: &std::path::Path, hits: &mut Vec<String>) {
    const LITERALS: [&str; 8] = [
        "\"sound-card\"",
        "\"huds-grid\"",
        "\"sounds-grid\"",
        "\"profiles-grid\"",
        "\"profile-apply-rows-scrollbar\"",
        "\"profile-editor-scrollbar\"",
        "\"addon-store-info-text\"",
        "\"payload-check\"",
    ];
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            literal_ids_in(&path, hits);
            continue;
        }
        if path.extension().is_none_or(|e| e != "rs") || path.ends_with("src/ids.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for (n, line) in text.lines().enumerate() {
            for lit in LITERALS.iter().filter(|lit| line.contains(*lit)) {
                hits.push(format!("{}:{}: {lit}", path.display(), n + 1));
            }
        }
    }
}

#[test]
fn no_source_outside_ids_rs_spells_these_ids() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut hits = Vec::new();
    for dir in ["src", "examples"] {
        literal_ids_in(&root.join(dir), &mut hits);
    }
    assert!(hits.is_empty(), "literal ids outside ids.rs: {hits:#?}");
}

#[test]
fn crosshair_maker_ids_are_kebab_case() {
    let table = [
        (ids::CROSSHAIR_MAKER_GRID, "crosshair-maker-grid"),
        (ids::CROSSHAIR_MAKER_PANEL, "crosshair-maker-panel"),
        (ids::CROSSHAIR_MAKER_PENCIL, "crosshair-maker-pencil"),
        (ids::CROSSHAIR_MAKER_ERASER, "crosshair-maker-eraser"),
        (ids::CROSSHAIR_MAKER_FILL, "crosshair-maker-fill"),
        (ids::CROSSHAIR_MAKER_LINE, "crosshair-maker-line"),
        (ids::CROSSHAIR_MAKER_RECTANGLE, "crosshair-maker-rectangle"),
        (ids::CROSSHAIR_MAKER_CIRCLE, "crosshair-maker-circle"),
        (ids::CROSSHAIR_MAKER_FILLED, "crosshair-maker-filled"),
        (ids::CROSSHAIR_MAKER_MIRROR_X, "crosshair-maker-mirror-x"),
        (ids::CROSSHAIR_MAKER_MIRROR_Y, "crosshair-maker-mirror-y"),
        (ids::CROSSHAIR_MAKER_UNDO, "crosshair-maker-undo"),
        (ids::CROSSHAIR_MAKER_REDO, "crosshair-maker-redo"),
        (ids::CROSSHAIR_MAKER_CLEAR, "crosshair-maker-clear"),
        (ids::CROSSHAIR_MAKER_NEW, "crosshair-maker-new"),
        (ids::CROSSHAIR_MAKER_SIZE, "crosshair-maker-size"),
        (ids::CROSSHAIR_MAKER_COLOR, "crosshair-maker-color"),
        (
            ids::CROSSHAIR_MAKER_COLOR_HINT,
            "crosshair-maker-color-hint",
        ),
        (
            ids::CROSSHAIR_MAKER_PREVIEW_COLOR,
            "crosshair-maker-preview-color",
        ),
        (ids::CROSSHAIR_MAKER_PREVIEW, "crosshair-maker-preview"),
        (
            ids::CROSSHAIR_MAKER_BACKGROUND,
            "crosshair-maker-background",
        ),
        (ids::CROSSHAIR_MAKER_NAME, "crosshair-maker-name"),
        (
            ids::CROSSHAIR_MAKER_NAME_ERROR,
            "crosshair-maker-name-error",
        ),
        (ids::CROSSHAIR_MAKER_SAVE, "crosshair-maker-save"),
        (
            ids::CROSSHAIR_MAKER_SAVE_AS_NEW,
            "crosshair-maker-save-as-new",
        ),
        (ids::CROSSHAIRS_EDIT, "crosshairs-edit"),
        (ids::CROSSHAIRS_COPY_TO_MAKER, "crosshairs-copy-to-maker"),
        (ids::CROSSHAIRS_EXPORT_PNG, "crosshairs-export-png"),
        (ids::CROSSHAIR_MAKER_VIEW, "crosshair-maker-view"),
        (ids::CROSSHAIR_MAKER_ZOOM, "crosshair-maker-zoom"),
        (ids::CROSSHAIR_MAKER_ZOOM_IN, "crosshair-maker-zoom-in"),
        (ids::CROSSHAIR_MAKER_ZOOM_OUT, "crosshair-maker-zoom-out"),
        (ids::CROSSHAIR_MAKER_OPACITY, "crosshair-maker-opacity"),
        (
            ids::CROSSHAIR_MAKER_OPACITY_LABEL,
            "crosshair-maker-opacity-label",
        ),
        (ids::CROSSHAIR_MAKER_STARTERS, "crosshair-maker-starters"),
        (
            ids::CROSSHAIR_MAKER_IMPORT_PNG,
            "crosshair-maker-import-png",
        ),
        (
            ids::CROSSHAIR_MAKER_STARTER_DIALOG,
            "crosshair-maker-starter-dialog",
        ),
        (
            ids::CROSSHAIR_MAKER_STARTER_PREVIEW,
            "crosshair-maker-starter-preview",
        ),
        (
            ids::CROSSHAIR_MAKER_STARTER_CANCEL,
            "crosshair-maker-starter-cancel",
        ),
        (
            ids::CROSSHAIR_MAKER_STARTER_USE,
            "crosshair-maker-starter-use",
        ),
    ];
    for (id, want) in table {
        assert_eq!(id, want);
    }
    assert_eq!(
        name(ids::crosshair_maker_swatch(2)),
        "crosshair-maker-swatch:2"
    );
    assert_eq!(
        name(ids::crosshair_maker_divider(1)),
        "crosshair-maker-divider:1"
    );
    assert_eq!(
        name(ids::crosshair_maker_starter("cross-gap")),
        "crosshair-maker-starter:cross-gap"
    );
    assert_eq!(
        name(ids::crosshair_maker_starter_slider("gap")),
        "crosshair-maker-starter-slider:gap"
    );
    assert_eq!(
        name(ids::crosshair_maker_starter_value("gap")),
        "crosshair-maker-starter-value:gap"
    );
}

#[test]
fn weapon_icon_ids_are_keyed_by_script() {
    assert_eq!(
        name(ids::weapon_icon("tf_weapon_bat")),
        "weapon-icon:tf_weapon_bat"
    );
    assert_eq!(
        name(ids::weapon_slot_icon("tf_weapon_bat")),
        "weapon-slot-icon:tf_weapon_bat"
    );
}

#[test]
fn hud_maker_ids_are_kebab_case_and_keyed_by_part() {
    use tf2tools_core::PartKey;
    assert_eq!(ids::HUD_MAKER_NO_GAME, "hud-maker-no-game");
    assert_eq!(
        ids::HUD_MAKER_PANEL_DOCK_RIGHT,
        "hud-maker-panel-dock-right"
    );
    assert_eq!(ids::HUD_MAKER_PANEL_COLLAPSE, "hud-maker-panel-collapse");
    assert_eq!(ids::HUD_MAKER_PANEL_FLOAT, "hud-maker-panel-float");
    assert_eq!(ids::HUD_MAKER_PARTS_PANEL, "hud-maker-parts-panel");
    assert_eq!(ids::HUD_MAKER_HOVER, "hud-maker-hover");
    assert_eq!(ids::HUD_MAKER_HOVER_NAME, "hud-maker-hover-name");
    assert_eq!(ids::HUD_MAKER_TOOLBAR, "hud-maker-toolbar");
    assert_eq!(
        ids::HUD_MAKER_TOOLBAR_COLLAPSE,
        "hud-maker-toolbar-collapse"
    );
    assert_eq!(ids::HUD_MAKER_TOOLBAR_EXPAND, "hud-maker-toolbar-expand");
    assert_eq!(
        ids::HUD_MAKER_PARTS_PANEL_TITLE,
        "hud-maker-parts-panel-title"
    );
    assert_eq!(
        ids::HUD_MAKER_PARTS_PANEL_DOCK_LEFT,
        "hud-maker-parts-panel-dock-left"
    );
    assert_eq!(
        ids::HUD_MAKER_PARTS_PANEL_FLOAT,
        "hud-maker-parts-panel-float"
    );
    assert_eq!(
        ids::HUD_MAKER_PARTS_PANEL_DOCK_RIGHT,
        "hud-maker-parts-panel-dock-right"
    );
    assert_eq!(
        ids::HUD_MAKER_PARTS_PANEL_COLLAPSE,
        "hud-maker-parts-panel-collapse"
    );
    assert_eq!(name(ids::nav(Page::HudMaker)), "nav-hud-maker");
    let key = PartKey::new("HudPlayerStatus/Label#2");
    assert_eq!(
        name(ids::hud_maker_part(&key)),
        "hud-maker-part:HudPlayerStatus/Label#2"
    );
    assert_eq!(
        name(ids::hud_maker_row(&key)),
        "hud-maker-row:HudPlayerStatus/Label#2"
    );
    assert_eq!(ids::HUD_MAKER_SCREEN_MENU, "hud-maker-screen-menu");
    assert_eq!(
        name(ids::hud_maker_screen(tf2tools_core::Screen::new(
            1920, 1080
        ))),
        "hud-maker-screen:1920x1080"
    );
    assert_eq!(name(ids::hud_maker_reset("xpos")), "hud-maker-reset:xpos");
    assert_eq!(
        name(ids::hud_maker_colour_name("TanLight")),
        "hud-maker-colour-name:TanLight"
    );
    assert_eq!(
        name(ids::hud_maker_handle(
            tf2tools_app::pages::hud_maker::editor::Handle::TopRight
        )),
        "hud-maker-handle:top-right"
    );
    assert_eq!(ids::HUD_MAKER_NAME, "hud-maker-name");
    assert_eq!(ids::HUD_MAKER_ROW_TIP, "hud-maker-row-tip");
    assert_eq!(ids::HUD_MAKER_SAVE, "hud-maker-save");
    assert_eq!(ids::HUD_MAKER_INSTALL, "hud-maker-install");
    assert_eq!(ids::HUD_MAKER_SIZE_HIDDEN, "hud-maker-size-hidden");
    assert_eq!(ids::HUD_MAKER_SCENES, "hud-maker-scenes");
    assert_eq!(ids::HUD_MAKER_SCENE_TABS, "hud-maker-scene-tabs");
    assert_eq!(ids::HUD_MAKER_SCENE_NOTE, "hud-maker-scene-note");
    assert_eq!(
        name(ids::hud_maker_scene(tf2tools_core::Scene::Scoreboard)),
        "hud-maker-scene:scoreboard"
    );
    assert_eq!(
        name(ids::hud_maker_scene(tf2tools_core::Scene::Hud)),
        "hud-maker-scene:hud"
    );
    let list = tf2tools_core::PartKey::new("scores/BluePlayerList");
    assert_eq!(
        name(ids::hud_maker_list_row(&list, 2)),
        "hud-maker-list-row:scores/BluePlayerList/2"
    );
    assert_eq!(
        name(ids::hud_maker_list_ping(&list, 2)),
        "hud-maker-list-ping:scores/BluePlayerList/2"
    );
    assert_eq!(
        name(ids::hud_maker_list_header(&list)),
        "hud-maker-list-header:scores/BluePlayerList"
    );
    assert_eq!(
        name(ids::hud_maker_number("linegap")),
        "hud-maker-number:linegap"
    );
    assert_eq!(name(ids::hud_edit("my-hud-1a2b")), "hud-edit:my-hud-1a2b");
}

#[test]
fn situation_switch_ids_name_each_switch() {
    use tf2tools_core::SituationSwitch::*;
    let slugs = [
        (Meter, "meter"),
        (Aiming, "aiming"),
        (Effect, "effect"),
        (Powerup, "powerup"),
        (Typing, "typing"),
        (Portrait, "portrait"),
        (JustHit, "just-hit"),
        (Koth, "koth"),
    ];
    for (switch, slug) in slugs {
        assert_eq!(
            name(ids::hud_maker_situation_switch(switch)),
            format!("hud-maker-situation-switch:{slug}")
        );
    }
    // The minimal HUD is a model flag, not a situation switch, but sits among them.
    assert_eq!(
        ids::HUD_MAKER_MINMODE,
        "hud-maker-situation-switch:minimal-hud"
    );
    assert_eq!(ids::HUD_MAKER_MINMODE_CHIP, "hud-maker-minmode-chip");
}

#[test]
fn profile_editor_ids_are_stable() {
    use tf2tools_app::ids::IdScope;
    let consts = [
        (ids::PROFILES_NEW, "profiles-new"),
        (ids::PROFILE_EDITOR, "profile-editor"),
        (ids::PROFILE_EDITOR_LOADING, "profile-editor-loading"),
        (ids::PROFILE_EDITOR_HEADER, "profile-editor-header"),
        (ids::PROFILE_EDITOR_CRUMB, "profile-editor-crumb"),
        (ids::PROFILE_EDITOR_CRUMB_NAME, "profile-editor-crumb-name"),
        (ids::PROFILE_EDITOR_CANCEL, "profile-editor-cancel"),
        (ids::PROFILE_EDITOR_SAVE, "profile-editor-save"),
        (ids::PROFILE_EDITOR_NAME, "profile-editor-name"),
        (ids::PROFILE_EDITOR_NAME_ERROR, "profile-editor-name-error"),
        (ids::PROFILE_EDITOR_HUD_HINT, "profile-editor-hud-hint"),
        (ids::PROFILE_EDITOR_NOTE, "profile-editor-note"),
        (ids::PROFILE_EDITOR_BODY, "profile-editor-body"),
        (ids::PROFILE_EDITOR_SCROLLBAR, "profile-editor-scrollbar"),
        (ids::PROFILE_EDITOR_DELETE, "profile-editor-delete"),
        (ids::PROFILE_RAIL, "profile-rail"),
        (ids::PROFILE_HUD_EMPTY, "profile-hud-empty"),
        (ids::PROFILE_HUDS_LINK, "profile-huds-link"),
        (ids::PROFILE_SOUND_HIT, "profile-sound-hit"),
        (ids::PROFILE_SOUND_KILL, "profile-sound-kill"),
        (ids::PROFILE_SOUND_HIT_PLAY, "profile-sound-hit-play"),
        (ids::PROFILE_SOUND_KILL_PLAY, "profile-sound-kill-play"),
        (
            ids::PROFILE_SOUND_HIT_PLAY_SPINNER,
            "profile-sound-hit-play-spinner",
        ),
        (
            ids::PROFILE_SOUND_KILL_PLAY_SPINNER,
            "profile-sound-kill-play-spinner",
        ),
        (ids::PROFILE_XH_EVERYWHERE, "profile-xh-everywhere"),
        (ids::PROFILE_XH_SELECTION, "profile-xh-selection"),
        (ids::PROFILE_GFX_SETTINGS, "profile-gfx-settings"),
        (ids::PROFILE_GFX_NO_CATALOG, "profile-gfx-no-catalog"),
        (ids::PROFILE_ADDONS_ONLY, "profile-addons-only"),
        (ids::PROFILE_ADDONS_ONLY_NAME, "profile-addons-only-name"),
        (
            ids::PROFILE_ADDONS_NEED_GRAPHICS,
            "profile-addons-need-graphics",
        ),
        (ids::PROFILE_ADDONS_EMPTY, "profile-addons-empty"),
        (ids::PROFILE_ADDONS_STORE, "profile-addons-store"),
    ];
    for (id, want) in consts {
        assert_eq!(id, want);
    }
    for (el, want) in [
        (ids::profile_rail("hud"), "profile-rail:hud"),
        (
            ids::profile_rail_badge("addons"),
            "profile-rail-badge:addons",
        ),
        (ids::profile_slot("sounds"), "profile-slot:sounds"),
        (
            ids::profile_slot_help("graphics"),
            "profile-slot-help:graphics",
        ),
        (ids::profile_slot_modes("hud"), "profile-slot-modes:hud"),
        (
            ids::profile_slot_mode("crosshairs", "leave"),
            "profile-slot-mode:crosshairs:leave",
        ),
        (ids::profile_slot_text("hud"), "profile-slot-text:hud"),
        (
            ids::profile_slot_use_current("graphics"),
            "profile-slot-use-current:graphics",
        ),
        (ids::profile_pick_hud("rayshud"), "profile-pick-hud:rayshud"),
        (ids::profile_hud_shot("rayshud"), "profile-hud-shot:rayshud"),
        (
            ids::profile_hud_image("rayshud"),
            "profile-hud-image:rayshud",
        ),
        (
            ids::profile_addon("mastercomfig-addon-flat-mouse.vpk"),
            "profile-addon:mastercomfig-addon-flat-mouse.vpk",
        ),
        (ids::profile_addon_name("a.vpk"), "profile-addon-name:a.vpk"),
        (
            ids::weapon_clear("tf_weapon_bat"),
            "weapon-clear:tf_weapon_bat",
        ),
        (
            IdScope::PROFILE_CROSSHAIRS.id(ids::CROSSHAIRS_BOARD_EVERYTHING),
            "profile-xh-board-everything",
        ),
        (
            IdScope::PROFILE_GRAPHICS.id(ids::graphics_change("fpscap")),
            "profile-gfx-change:fpscap",
        ),
    ] {
        assert_eq!(name(el), want);
    }
}

#[test]
fn addon_store_chip_and_card_ids_are_keyed_by_source_and_item() {
    assert_eq!(
        name(ids::store_source_chip(Page::AddonStore, "mastercomfig")),
        "store-source-chip:addon-store:mastercomfig"
    );
    assert_eq!(
        name(ids::addon_gb_card("effects", GbId::new(12592))),
        "addon-gb-card:effects:12592"
    );
    assert_eq!(
        name(ids::addon_gb_card_reveal("skins", GbId::new(7))),
        "addon-gb-card-reveal:skins:7"
    );
    assert_eq!(
        name(ids::addon_gb_card_placeholder("maps", GbId::new(7))),
        "addon-gb-card-placeholder:maps:7"
    );
    assert_eq!(ids::STORE_DETAIL_RESOLUTIONS, "store-detail-resolutions");
    assert_eq!(
        name(ids::addon_gb_card_rank("guis", GbId::new(3))),
        "addon-gb-card-rank:guis:3"
    );
    assert_eq!(
        name(ids::addon_gb_card_outdated("guis", GbId::new(3))),
        "addon-gb-card-outdated:guis:3"
    );
    assert_eq!(
        name(ids::addon_detail_credit(0, 2)),
        "addon-detail-credit:0:2"
    );
    assert_eq!(name(ids::addon_detail_file(1)), "addon-detail-file:1");
    assert_eq!(ids::SETTINGS_MATURE_ADDONS, "settings-mature-addons");
    assert_eq!(
        name(ids::addon_gb_card_badge("skins", GbId::new(5))),
        "addon-gb-card-badge:skins:5"
    );
    assert_eq!(
        name(ids::addon_gb_card_author("skins", GbId::new(5))),
        "addon-gb-card-author:skins:5"
    );
}

#[test]
fn addons_page_gamebanana_ids_are_keyed_by_section_and_item() {
    let id = GbId::new(5);
    assert_eq!(ids::ADDONS_GB, "addons-gb");
    assert_eq!(name(ids::addons_gb_group("skins")), "addons-gb-group:skins");
    assert_eq!(name(ids::addons_gb_card(id)), "addons-gb-card:5");
    assert_eq!(name(ids::addons_gb_delete(id)), "addons-gb-delete:5");
    assert_eq!(name(ids::addons_gb_update(id)), "addons-gb-update:5");
    assert_eq!(name(ids::addons_gb_install(id)), "addons-gb-install:5");
    assert_eq!(name(ids::addons_gb_uninstall(id)), "addons-gb-uninstall:5");
    assert_eq!(name(ids::addons_gb_open(id)), "addons-gb-open:5");
    assert_eq!(name(ids::addons_gb_tag(id)), "addons-gb-tag:5");
    assert_eq!(name(ids::addons_gb_busy(id)), "addons-gb-busy:5");
}

#[test]
fn language_rows_are_keyed_by_code() {
    assert_eq!(name(ids::settings_language("ru")), "settings-language:ru");
    assert_eq!(ids::SETTINGS_LANGUAGE, "settings-language");
}

#[test]
fn log_keep_rows_are_keyed_by_choice() {
    assert_eq!(name(ids::settings_log_keep("7d")), "settings-log-keep:7d");
    assert_eq!(ids::SETTINGS_LOG_KEEP, "settings-log-keep");
    assert_eq!(ids::SETTINGS_LOG_SPACE, "settings-log-space");
}

#[test]
fn the_storage_card_ids_carry_the_kind_slug() {
    assert_eq!(ids::SETTINGS_STORAGE, "settings-storage");
    assert_eq!(ids::SETTINGS_STORAGE_TOTAL, "settings-storage-total");
    let rows: Vec<String> = tf2tools_core::StorageKind::ALL
        .iter()
        .map(|k| name(ids::settings_storage(*k)))
        .collect();
    assert_eq!(
        rows,
        [
            "settings-storage:huds",
            "settings-storage:sounds",
            "settings-storage:crosshairs",
            "settings-storage:addons",
            "settings-storage:logs-tf",
            "settings-storage:store-data",
            "settings-storage:image-cache",
            "settings-storage:temp",
        ]
    );
}

#[test]
fn profile_card_ids_are_keyed_by_profile_id_and_slot() {
    let id = ProfileId::new("1700000000000-ab12");
    assert_eq!(ids::PROFILES_LEAD, "profiles-lead");
    assert_eq!(
        name(ids::profile_card_picture(&id)),
        "profile-card-picture:1700000000000-ab12"
    );
    assert_eq!(
        name(ids::profile_card_image(&id)),
        "profile-card-image:1700000000000-ab12"
    );
    assert_eq!(
        name(ids::profile_card_active(&id)),
        "profile-card-active:1700000000000-ab12"
    );
    assert_eq!(
        name(ids::profile_card_name(&id)),
        "profile-card-name:1700000000000-ab12"
    );
    assert_eq!(
        name(ids::profile_card_line(&id, "graphics")),
        "profile-card-line:1700000000000-ab12:graphics"
    );
    assert_eq!(
        name(ids::profile_card_apply(&id)),
        "profile-card-apply:1700000000000-ab12"
    );
    assert_eq!(
        name(ids::profile_card_edit(&id)),
        "profile-card-edit:1700000000000-ab12"
    );
}

#[test]
fn logstf_demo_ids_are_keyed_by_log_id() {
    assert_eq!(name(ids::logstf_demo_download(3)), "logstf-demo-download:3");
    assert_eq!(name(ids::logstf_demo_link(3)), "logstf-demo-link:3");
}

#[test]
fn pack_dialog_ids_are_keyed_by_row_index() {
    assert_eq!(name(ids::store_pack_check(3)), "store-pack-check:3");
    assert_eq!(name(ids::store_pack_status(3)), "store-pack-status:3");
    assert_eq!(name(ids::store_pack_skip(0)), "store-pack-skip:0");
}

#[test]
fn the_profile_menu_new_item_is_keyed_by_role() {
    for role in ["hud", "hitsound", "killsound", "crosshair"] {
        assert_eq!(
            name(ids::profile_menu_new(role)),
            format!("profile-menu-new:{role}")
        );
    }
}

#[test]
fn store_section_ids_carry_the_store_and_source() {
    assert_eq!(
        name(ids::store_section(Page::HudStore, "curated")),
        "store-section:hud-store:curated"
    );
    assert_eq!(
        name(ids::store_section_count(Page::HudStore, "gamebanana")),
        "store-section-count:hud-store:gamebanana"
    );
}

#[test]
fn store_section_empty_ids_carry_the_store_and_source() {
    assert_eq!(
        name(ids::store_section_empty(Page::HudStore, "curated")),
        "store-section-empty:hud-store:curated"
    );
}

#[test]
fn store_section_retry_ids_carry_the_store_and_source() {
    assert_eq!(
        name(ids::store_section_retry(Page::HudStore, "gamebanana")),
        "store-section-retry:hud-store:gamebanana"
    );
}

#[test]
fn store_section_busy_ids_carry_the_store_and_source() {
    assert_eq!(
        name(ids::store_section_busy(Page::HudStore, "gamebanana")),
        "store-section-busy:hud-store:gamebanana"
    );
}

#[test]
fn store_source_chip_ids_carry_the_store_and_key() {
    assert_eq!(
        name(ids::store_source_chip(Page::HudStore, "all")),
        "store-source-chip:hud-store:all"
    );
}
