//! Model textures on synthetic installs, and gates on the real one (`--ignored`,
//! TF2TOOLS_TF2_GAME set to the game folder).

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use crate::common::map_textures::{BLUE_565, RED_565, dxt1_vtf};
use crate::common::{vpk_bytes, write_file};
use tf2tools_core::{
    GameMaterials, ModelTexturesError, StudioMaterials, Surface, TexelFormat, TextureLimits,
    load_model_textures,
};

fn go() -> AtomicBool {
    AtomicBool::new(false)
}

fn names(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

const ITEMS: &str = "materials/models/weapons/c_items";

// The real layout: VMTs in tf/tf2_misc_dir.vpk, red.vtf in tf/tf2_textures_dir.vpk, blue.vtf in
// hl2/hl2_textures_dir.vpk beside tf/. `models/shared/c_medigun` shadows the c_items one in a
// later cd dir, so the first dir must win.
fn install() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let tf = tmp.path().join("tf");
    let vmts = [
        (
            format!("{ITEMS}/c_medigun.vmt"),
            "VertexLitGeneric { $basetexture models/weapons/c_items/red }",
        ),
        (
            format!("{ITEMS}/c_medigun_blue.vmt"),
            "VertexLitGeneric { $basetexture models/weapons/c_items/blue $nocull 1 }",
        ),
        (
            format!("{ITEMS}/no_vtf.vmt"),
            "VertexLitGeneric { $basetexture models/none }",
        ),
        (
            format!("{ITEMS}/eyeball_l.vmt"),
            "EyeRefract { $iris models/x }",
        ),
        (
            "materials/models/shared/c_medigun.vmt".to_owned(),
            "VertexLitGeneric { $basetexture models/weapons/c_items/blue }",
        ),
        (
            "materials/models/shared/c_medigun_parts.vmt".to_owned(),
            "VertexLitGeneric { $basetexture models/weapons/c_items/red $alphatest 1 }",
        ),
    ];
    let entries: Vec<(&str, &[u8])> = vmts
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_bytes()))
        .collect();
    write_file(&tf.join("tf2_misc_dir.vpk"), &vpk_bytes(&entries));
    let red = dxt1_vtf(16, 16, &[RED_565; 5]);
    let blue = dxt1_vtf(8, 8, &[BLUE_565; 4]);
    let red_path = format!("{ITEMS}/red.vtf");
    let blue_path = format!("{ITEMS}/blue.vtf");
    write_file(
        &tf.join("tf2_textures_dir.vpk"),
        &vpk_bytes(&[(red_path.as_str(), &red)]),
    );
    write_file(
        &tmp.path().join("hl2/hl2_textures_dir.vpk"),
        &vpk_bytes(&[(blue_path.as_str(), &blue)]),
    );
    (tmp, tf)
}

/// Slot 0 the body (red in family 0, blue in 1), slot 1 a part both skins share.
fn medigun() -> StudioMaterials {
    StudioMaterials::new(
        names(&["c_medigun", "c_medigun_blue", "c_medigun_parts"]),
        names(&["models\\weapons\\c_items\\", "models/shared/"]),
        vec![vec![0, 2], vec![1, 2]],
        vec![true, true],
    )
}

#[test]
fn red_and_blue_skins_share_one_texture_per_vtf_path() {
    let (_tmp, tf) = install();
    let mut src = GameMaterials::open(&tf).unwrap();
    let m = medigun();
    let got = load_model_textures(
        &mut src,
        &[(&m, 0), (&m, 1)],
        TextureLimits::new(true),
        &go(),
    )
    .unwrap();
    assert_eq!(got.misses(), 0);
    assert_eq!(
        got.textures().len(),
        2,
        "red.vtf is read once for three looks"
    );
    let (red, blu) = (&got.looks()[0], &got.looks()[1]);
    assert_eq!((red.len(), blu.len()), (2, 2));
    assert_eq!(red[0].texture(), red[1].texture(), "the first cd dir wins");
    assert_eq!(blu[1].texture(), red[1].texture());
    assert_ne!(red[0].texture(), blu[0].texture());
    let tex = &got.textures()[blu[0].texture().unwrap() as usize];
    assert_eq!((tex.width(), tex.format()), (8, TexelFormat::Bc1));
    assert_eq!(
        (red[0].surface(), red[1].surface()),
        (Surface::Opaque, Surface::AlphaTest)
    );
    assert!(blu[0].two_sided() && !red[0].two_sided());
    assert_eq!(
        got.texture_bytes(),
        got.textures().iter().map(|t| t.bytes()).sum::<u64>()
    );
    let (textures, looks) = got.clone().into_parts();
    assert_eq!(
        (textures.as_slice(), looks.as_slice()),
        (got.textures(), got.looks())
    );
}

#[test]
fn a_skin_past_the_last_family_takes_the_last() {
    let (_tmp, tf) = install();
    let mut src = GameMaterials::open(&tf).unwrap();
    let m = medigun();
    let got = load_model_textures(
        &mut src,
        &[(&m, 1), (&m, 7)],
        TextureLimits::new(true),
        &go(),
    )
    .unwrap();
    assert_eq!(got.looks()[0], got.looks()[1]);
}

#[test]
fn misses_count_drawn_slots_and_unused_slots_read_nothing() {
    let (_tmp, tf) = install();
    let mut src = GameMaterials::open(&tf).unwrap();
    let m = StudioMaterials::new(
        names(&[
            "nowhere",
            "../../effects/invulnfx_red",
            "c_medigun",
            "no_vtf",
            "eyeball_l",
        ]),
        names(&["models/weapons/c_items/"]),
        vec![vec![0, 1, 2, 3, 4, 9]],
        vec![true, true, false, true, true, true],
    );
    let got = load_model_textures(&mut src, &[(&m, 0)], TextureLimits::new(true), &go()).unwrap();
    // nowhere, the climbing name, no_vtf's texture and slot 5's missing entry; not the eyeball.
    assert_eq!(got.misses(), 4);
    assert!(
        got.textures().is_empty(),
        "the one present texture sits in an unused slot"
    );
    assert_eq!(got.looks()[0].len(), 6);
    assert!(got.looks()[0].iter().all(|l| l.texture().is_none()));
}

#[test]
fn loose_files_under_tf_are_never_read() {
    let (_tmp, tf) = install();
    let vmt = b"VertexLitGeneric { $basetexture models/weapons/c_items/red }";
    write_file(
        &tf.join("custom/mod/materials/models/weapons/c_items/loose.vmt"),
        vmt,
    );
    write_file(&tf.join("materials/models/weapons/c_items/loose.vmt"), vmt);
    let mut src = GameMaterials::open(&tf).unwrap();
    let m = StudioMaterials::new(
        names(&["loose"]),
        names(&["models/weapons/c_items/"]),
        Vec::new(),
        vec![true],
    );
    let got = load_model_textures(&mut src, &[(&m, 0)], TextureLimits::new(true), &go()).unwrap();
    assert_eq!(got.misses(), 1);
}

#[test]
fn the_side_cap_and_the_budget_step_textures_down() {
    let (_tmp, tf) = install();
    let mut src = GameMaterials::open(&tf).unwrap();
    let m = medigun();
    let batch = [(&m, 0)];
    let capped = load_model_textures(
        &mut src,
        &batch,
        TextureLimits::new(true).with_max_side(8),
        &go(),
    )
    .unwrap();
    assert!(capped.textures().iter().all(|t| t.width() <= 8));
    let rgba = load_model_textures(&mut src, &batch, TextureLimits::new(false), &go()).unwrap();
    assert!(
        rgba.textures()
            .iter()
            .all(|t| t.format() == TexelFormat::Rgba8Srgb)
    );
    let starved = load_model_textures(
        &mut src,
        &batch,
        TextureLimits::new(false).with_max_side(16).with_budget(1),
        &go(),
    )
    .unwrap();
    assert!(starved.textures().is_empty());
    assert_eq!(
        starved.misses(),
        0,
        "a texture the budget drops is not a miss"
    );
}

#[test]
fn a_set_cancel_flag_stops_the_load() {
    let (_tmp, tf) = install();
    let mut src = GameMaterials::open(&tf).unwrap();
    let m = medigun();
    let got = load_model_textures(
        &mut src,
        &[(&m, 0)],
        TextureLimits::new(true),
        &AtomicBool::new(true),
    );
    assert!(matches!(got, Err(ModelTexturesError::Cancelled)));
}

#[test]
fn a_folder_without_game_paks_is_no_install() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(matches!(
        GameMaterials::open(&tmp.path().join("tf")),
        Err(ModelTexturesError::NoInstall)
    ));
}
