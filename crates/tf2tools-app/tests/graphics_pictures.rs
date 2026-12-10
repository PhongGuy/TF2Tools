//! The bundled setting pictures: which values have one, and what a row shows of them.

use crate::support;

use std::path::PathBuf;

use tf2tools_app::pages::graphics::pictures::{
    ChoicesOwner, Compare, PictureIndex, RowPictures, ValuePicture, compared_pair, no_picture_note,
    row_pictures, wipe_label,
};
use tf2tools_app::pages::graphics::view::row;
use tf2tools_app::remote_images::local_image_url;
use tf2tools_core::{Choices, ModuleChoice, Preset, REASON_KEYS};

const MANIFEST: &str = r#"{
  "version": 3, "mastercomfig": "9.100.1", "size": [960, 540], "map": "itemtest", "base": {},
  "settings": [
    {"module": "lod", "crop": {"x": 0, "y": 0, "w": 480, "h": 270},
     "values": [{"value": "low"}, {"value": "medium"}, {"value": "high", "same_as": "medium"}, {"value": "ultra"}]},
    {"module": "decals", "values": [{"value": "off"}, {"value": "low"}]},
    {"module": "vsync", "no_picture": "performance-only", "values": [{"value": "off"}, {"value": "on"}]}
  ]
}"#;

/// A pictures folder for MANIFEST; lod/ultra and decals/low have no file, so they are placeholders.
fn folder() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("manifest.json"), MANIFEST).unwrap();
    for file in [
        "lod/low.webp",
        "lod/low.zoom.webp",
        "lod/medium.webp",
        "lod/medium.zoom.webp",
        "decals/off.webp",
        "placeholder.webp",
    ] {
        let path = tmp.path().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"x").unwrap();
    }
    tmp
}

fn value(v: &str) -> ModuleChoice {
    ModuleChoice::Value(v.to_owned())
}

fn bundled() -> PathBuf {
    support::repo_asset_root().setting_pictures_dir()
}

fn pictures_of(
    preset: Preset,
    saved: &[(&str, ModuleChoice)],
    module: &str,
    zoom: bool,
) -> Option<RowPictures> {
    let catalog = support::full_module_catalog();
    let mut choices = Choices::new(preset);
    for (name, choice) in saved {
        choices.set(&catalog, name, choice.clone());
    }
    let row = row(&catalog, &choices, catalog.module(module).unwrap());
    row_pictures(
        &PictureIndex::open(&bundled()),
        &row,
        zoom,
        ChoicesOwner::Player,
    )
}

#[test]
fn only_real_pictures_count_and_a_shared_look_borrows_the_other_file() {
    let tmp = folder();
    let dir = tmp.path();
    let index = PictureIndex::open(dir);
    let low = index.get("lod", "low").unwrap();
    assert_eq!(low.full, dir.join("lod/low.webp"));
    assert_eq!(low.zoom, Some(dir.join("lod/low.zoom.webp")));
    let high = index.get("lod", "high").unwrap();
    assert_eq!(high.full, dir.join("lod/medium.webp"));
    assert_eq!(high.zoom, Some(dir.join("lod/medium.zoom.webp")));
    assert_eq!(
        index.get("lod", "ultra"),
        None,
        "a placeholder is no picture"
    );
    assert_eq!(
        index.get("decals", "off").unwrap().zoom,
        None,
        "no crop, no zoom"
    );
    assert_eq!(index.get("decals", "low"), None);
    assert_eq!(index.get("vsync", "on"), None);
    assert_eq!(index.get("shadows", "low"), None, "outside the manifest");
    assert!(index.has_pictures("lod") && index.has_pictures("decals"));
    assert!(!index.has_pictures("vsync") && !index.has_pictures("shadows"));
    let path = dir.join("lod/low.webp");
    assert_eq!(index.url(&path), local_image_url(&path, "3"));
}

#[test]
fn a_folder_that_cannot_be_read_has_no_pictures() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(!PictureIndex::open(&tmp.path().join("missing")).has_pictures("lod"));
    std::fs::write(tmp.path().join("manifest.json"), "{").unwrap();
    let broken = PictureIndex::open(tmp.path());
    assert!(!broken.has_pictures("lod"));
    assert_eq!(broken.get("lod", "low"), None);
}

#[test]
fn the_preset_s_own_value_shows_one_picture_and_the_strip_tags_it() {
    let dir = bundled();
    let lod = pictures_of(Preset::Medium, &[], "lod", false).unwrap();
    assert_eq!(lod.thumb, Some(dir.join("lod/medium.zoom.webp")));
    assert_eq!(
        lod.compare,
        Compare::Same {
            picture: dir.join("lod/medium.webp"),
            pill: "Medium (same as Medium)".into()
        }
    );
    let strip: Vec<(&str, &str, bool, bool)> = lod
        .strip
        .iter()
        .map(|p| (p.value.as_str(), p.label.as_ref(), p.preset, p.chosen))
        .collect();
    assert_eq!(
        strip,
        [
            ("low", "Low", false, false),
            ("medium", "Medium", true, true),
            ("high", "High", false, false),
            ("ultra", "Ultra", false, false)
        ]
    );
    assert_eq!(lod.strip[0].picture, dir.join("lod/low.webp"));
    assert!(lod.has_zoom);
}

#[test]
fn the_player_model_row_wipes_between_its_two_bundled_pictures_with_zoom() {
    // A HUD setting, outside mastercomfig's graphics category, with real pictures of both values.
    let dir = bundled();
    let row = pictures_of(
        Preset::Medium,
        &[("hud_player_model", value("off"))],
        "hud_player_model",
        false,
    )
    .unwrap();
    assert_eq!(row.thumb, Some(dir.join("hud_player_model/off.zoom.webp")));
    assert_eq!(
        row.compare,
        Compare::Wipe {
            preset: dir.join("hud_player_model/on.webp"),
            yours: dir.join("hud_player_model/off.webp"),
            preset_pill: "Preset: On".into(),
            yours_pill: "Yours: Off".into(),
        }
    );
    let strip: Vec<(&str, bool, bool)> = row
        .strip
        .iter()
        .map(|p| (p.value.as_str(), p.preset, p.chosen))
        .collect();
    assert_eq!(strip, [("off", false, true), ("on", true, false)]);
    assert_eq!(row.strip[1].picture, dir.join("hud_player_model/on.webp"));
    assert!(row.has_zoom);
}

#[test]
fn a_changed_value_wipes_between_the_preset_s_picture_and_yours() {
    let dir = bundled();
    let lod = pictures_of(Preset::Medium, &[("lod", value("high"))], "lod", false).unwrap();
    assert_eq!(lod.thumb, Some(dir.join("lod/high.zoom.webp")));
    let wipe = |preset: &str, yours: &str| Compare::Wipe {
        preset: dir.join(preset),
        yours: dir.join(yours),
        preset_pill: "Preset: Medium".into(),
        yours_pill: "Yours: High".into(),
    };
    assert_eq!(lod.compare, wipe("lod/medium.webp", "lod/high.webp"));
    let chosen: Vec<&str> = lod
        .strip
        .iter()
        .filter(|p| p.chosen)
        .map(|p| p.value.as_str())
        .collect();
    assert_eq!(chosen, ["high"]);
    let zoomed = pictures_of(Preset::Medium, &[("lod", value("high"))], "lod", true).unwrap();
    assert_eq!(
        zoomed.compare,
        wipe("lod/medium.zoom.webp", "lod/high.zoom.webp")
    );
    assert_eq!(
        zoomed.thumb, lod.thumb,
        "the thumbnail is the crop either way"
    );
    assert_eq!(zoomed.strip, lod.strip, "the strip stays whole");
    let decals = pictures_of(Preset::Medium, &[], "decals", true).unwrap();
    assert!(!decals.has_zoom);
    assert_eq!(
        decals.compare,
        Compare::Same {
            picture: dir.join("decals/low.webp"),
            pill: "Low (same as Medium)".into()
        },
        "a module without crops stays whole under zoom"
    );
}

#[test]
fn a_side_without_a_picture_leaves_the_other_alone() {
    let dir = bundled();
    // Custom leaves lod to TF2, so only the player's pick has a picture.
    let custom = pictures_of(Preset::Custom, &[("lod", value("high"))], "lod", false).unwrap();
    assert_eq!(
        custom.compare,
        Compare::Single {
            picture: dir.join("lod/high.webp"),
            pill: "Yours: High".into(),
            yours: true
        }
    );
    assert!(custom.strip.iter().all(|p| !p.preset));
    // A saved "Let TF2 decide" leaves only the preset's side.
    let unset = pictures_of(
        Preset::Medium,
        &[("lod", ModuleChoice::NotSet)],
        "lod",
        false,
    )
    .unwrap();
    assert_eq!(
        unset.thumb,
        Some(dir.join("lod/medium.zoom.webp")),
        "a row left to TF2 shows the preset's picture"
    );
    assert_eq!(
        unset.compare,
        Compare::Single {
            picture: dir.join("lod/medium.webp"),
            pill: "Preset: Medium".into(),
            yours: false
        }
    );
}

#[test]
fn under_custom_nothing_carries_the_preset_tag_and_unpictured_modules_have_none() {
    let lod = pictures_of(Preset::Custom, &[], "lod", false).unwrap();
    assert_eq!(
        (lod.thumb, lod.compare, lod.strip.len()),
        (Some(bundled().join("lod/high.zoom.webp")), Compare::None, 4),
        "Custom's thumbnail falls back on the value the other shots used"
    );
    assert!(lod.strip.iter().all(|p| !p.preset && !p.chosen));
    for module in ["vsync", "motion_blur", "fpscap", "hud_achievement"] {
        assert_eq!(
            pictures_of(Preset::Medium, &[], module, false),
            None,
            "{module}"
        );
    }
}

#[test]
fn zoom_crops_both_sides_only_when_both_have_a_crop() {
    let cropped = |name: &str| ValuePicture {
        full: PathBuf::from(format!("{name}.webp")),
        zoom: Some(PathBuf::from(format!("{name}.zoom.webp"))),
    };
    let whole = ValuePicture {
        full: PathBuf::from("c.webp"),
        zoom: None,
    };
    let paths = |names: [&str; 2]| (Some(PathBuf::from(names[0])), Some(PathBuf::from(names[1])));
    let (a, b) = (cropped("a"), cropped("b"));
    assert_eq!(
        compared_pair(Some(&a), Some(&b), true),
        paths(["a.zoom.webp", "b.zoom.webp"])
    );
    assert_eq!(
        compared_pair(Some(&a), Some(&whole), true),
        paths(["a.webp", "c.webp"]),
        "one side without a crop keeps both whole"
    );
    assert_eq!(
        compared_pair(Some(&whole), Some(&b), true),
        paths(["c.webp", "b.webp"])
    );
    assert_eq!(
        compared_pair(Some(&a), Some(&b), false),
        paths(["a.webp", "b.webp"])
    );
    assert_eq!(
        compared_pair(Some(&a), None, true),
        (Some(PathBuf::from("a.zoom.webp")), None),
        "a picture standing alone still zooms"
    );
}

#[test]
fn a_wipe_against_a_value_without_a_crop_stays_whole_under_zoom() {
    // lod has a crop, but only medium has the crop file; low has its full picture alone.
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("manifest.json"), MANIFEST).unwrap();
    for file in ["lod/low.webp", "lod/medium.webp", "lod/medium.zoom.webp"] {
        let path = tmp.path().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"x").unwrap();
    }
    let catalog = support::full_module_catalog();
    let mut choices = Choices::new(Preset::Medium);
    choices.set(&catalog, "lod", value("low"));
    let row = row(&catalog, &choices, catalog.module("lod").unwrap());
    let index = PictureIndex::open(tmp.path());
    let zoomed = row_pictures(&index, &row, true, ChoicesOwner::Player).unwrap();
    assert_eq!(
        zoomed.compare.pictures(),
        [
            tmp.path().join("lod/medium.webp"),
            tmp.path().join("lod/low.webp")
        ]
    );
}

#[test]
fn the_zoom_toggle_shows_only_when_every_compared_side_has_a_crop() {
    let tmp = folder();
    // Ultra gets a whole picture without a crop, so a pair with it cannot zoom.
    std::fs::write(tmp.path().join("lod/ultra.webp"), b"x").unwrap();
    let index = PictureIndex::open(tmp.path());
    let catalog = support::full_module_catalog();
    let has_zoom = |preset: Preset, saved: Option<&str>| {
        let mut choices = Choices::new(preset);
        if let Some(v) = saved {
            choices.set(&catalog, "lod", value(v));
        }
        let row = row(&catalog, &choices, catalog.module("lod").unwrap());
        row_pictures(&index, &row, false, ChoicesOwner::Player)
            .unwrap()
            .has_zoom
    };
    assert!(has_zoom(Preset::Medium, Some("low")), "both sides cropped");
    assert!(
        !has_zoom(Preset::Medium, Some("ultra")),
        "yours has no crop"
    );
    assert!(has_zoom(Preset::Custom, Some("low")), "a lone crop zooms");
    assert!(
        !has_zoom(Preset::Custom, Some("ultra")),
        "a lone whole picture"
    );
    assert!(!has_zoom(Preset::Custom, None), "nothing to compare");
}

#[test]
fn the_index_keeps_why_a_setting_has_no_picture() {
    let tmp = folder();
    let index = PictureIndex::open(tmp.path());
    assert_eq!(index.no_picture("vsync"), Some("performance-only"));
    assert_eq!(index.no_picture("lod"), None, "it has pictures");
    assert_eq!(index.no_picture("shadows"), None, "outside the manifest");
    let bundled = PictureIndex::open(&bundled());
    assert_eq!(bundled.no_picture("motion_blur"), Some("same-in-still"));
    assert_eq!(bundled.no_picture("tracers"), Some("same-in-still"));
}

#[test]
fn every_no_picture_reason_has_a_note() {
    let _lock = tf2tools_app::i18n::test_lock();
    for reason in REASON_KEYS {
        let note = no_picture_note(reason).unwrap_or_else(|| panic!("{reason}"));
        assert!(!note.contains("graphics."), "{reason}: {note}");
    }
    assert_eq!(
        no_picture_note("same-in-still").as_deref(),
        Some(
            "No picture: it looks the same in a still picture. The difference only shows while you move."
        )
    );
    assert_eq!(no_picture_note("made-up"), None);
}

// The wipe slider's label names the other side the way the pill does: the player's own on
// the Graphics page, the profile's in the Profiles editor.
#[test]
fn the_wipe_label_names_whose_side_it_slides_to() {
    let _lock = tf2tools_app::i18n::test_lock();
    assert_eq!(
        wipe_label(ChoicesOwner::Player).as_ref(),
        "Slide between the preset's picture and yours"
    );
    assert_eq!(
        wipe_label(ChoicesOwner::Profile).as_ref(),
        "Slide between the preset's picture and this profile's"
    );
}

#[test]
fn every_pictured_row_shows_its_own_crop_under_every_preset() {
    // Whole shots of one spot look alike as thumbnails, so a crop leads wherever there is one,
    // and Custom, which leaves most settings to TF2, still shows a picture on every row.
    let catalog = support::full_module_catalog();
    let index = PictureIndex::open(&bundled());
    for preset in [Preset::Low, Preset::Medium, Preset::Custom] {
        let mut thumbs = Vec::new();
        for module in catalog.categories().iter().flat_map(|c| c.modules()) {
            if !index.has_pictures(module.name()) {
                continue;
            }
            let row = row(&catalog, &Choices::new(preset), module);
            let pictures = row_pictures(&index, &row, false, ChoicesOwner::Player).unwrap();
            let thumb = pictures
                .thumb
                .unwrap_or_else(|| panic!("{} has no thumbnail under {preset:?}", module.name()));
            let has_crop = std::fs::read_dir(bundled().join(module.name()))
                .unwrap()
                .any(|f| f.unwrap().file_name().to_string_lossy().contains(".zoom."));
            assert_eq!(
                thumb.to_string_lossy().contains(".zoom."),
                has_crop,
                "{}'s thumbnail {thumb:?} under {preset:?}",
                module.name()
            );
            thumbs.push(thumb);
        }
        let mut unique = thumbs.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), thumbs.len(), "{preset:?}: {thumbs:?}");
    }
}

#[test]
fn the_stand_in_is_the_base_value_else_the_first_picture() {
    let tmp = folder();
    let index = PictureIndex::open(tmp.path());
    assert_eq!(
        index.stand_in("lod").map(|p| p.full.clone()),
        Some(tmp.path().join("lod/low.webp")),
        "no base value: the first pictured one"
    );
    assert_eq!(index.stand_in("vsync"), None);
    let bundled = PictureIndex::open(&bundled());
    assert_eq!(
        bundled.stand_in("lod").map(|p| p.full.clone()),
        Some(self::bundled().join("lod/high.webp"))
    );
}
