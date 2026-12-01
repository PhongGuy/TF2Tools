//! Model textures on synthetic installs, and gates on the real one (`--ignored`,
//! TF2TOOLS_TF2_GAME set to the game folder).

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use crate::common::map_textures::{BLUE_565, RED_565, dxt1_vtf};
use crate::common::{vpk_bytes, write_file};
use tf2tools_core::{
    ArmsRig, ClassRig, GameMaterials, ModelTextures, ModelTexturesError, StudioMaterials,
    StudioPak, Surface, TexelFormat, TextureLimits, TfClass, WeaponModel, WeaponModels,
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

fn real_tf() -> PathBuf {
    PathBuf::from(std::env::var("TF2TOOLS_TF2_GAME").expect("TF2TOOLS_TF2_GAME is not set"))
        .join("tf")
}

fn red_and_blu<'a>(sets: &[&'a StudioMaterials]) -> Vec<(&'a StudioMaterials, u8)> {
    sets.iter().flat_map(|m| [(*m, 0u8), (*m, 1u8)]).collect()
}

// Drawn slots that ended with no texture, eyes included (a material without a base texture).
fn print_untextured(label: &str, batch: &[(&StudioMaterials, u8)], got: &ModelTextures) {
    for (i, (m, skin)) in batch.iter().enumerate() {
        for slot in (0..m.slot_count()).filter(|&s| m.used(s)) {
            if got.looks()[i][slot].texture().is_none() {
                println!(
                    "  {label} {} skin {skin} slot {slot}: {:?}",
                    i / 2,
                    m.material(*skin, slot)
                );
            }
        }
    }
}

// Drawn slots whose name climbs out of its cd dir (a `..` segment `clean` refuses), such as the
// Medic and Spy `..\..\effects\invulnfx_*` uber overlays the spec leaves out: listed, and
// counted so a gate can leave them out of its zero-miss check.
fn out_of_scope(label: &str, batch: &[(&StudioMaterials, u8)]) -> usize {
    let mut count = 0;
    for (i, (m, skin)) in batch.iter().enumerate() {
        for slot in (0..m.slot_count()).filter(|&s| m.used(s)) {
            if let Some(name) = m.material(*skin, slot)
                && name
                    .replace('\\', "/")
                    .split('/')
                    .any(|segment| segment == "..")
            {
                println!(
                    "  {label} {} skin {skin} slot {slot}: {name} (out of scope)",
                    i / 2
                );
                count += 1;
            }
        }
    }
    count
}

fn player_rigs(pak: &StudioPak) -> Vec<ClassRig> {
    TfClass::ALL
        .iter()
        .map(|c| ClassRig::load_from(pak, *c).unwrap_or_else(|e| panic!("{c:?}: {e}")))
        .collect()
}

fn arms_rigs(pak: &StudioPak) -> Vec<ArmsRig> {
    TfClass::ALL
        .iter()
        .map(|c| ArmsRig::load(pak, *c).unwrap_or_else(|e| panic!("{c:?}: {e}")))
        .collect()
}

#[test]
#[ignore = "needs TF2TOOLS_TF2_GAME and a release build"]
fn every_drawn_player_material_resolves_red_and_blu_in_time() {
    let tf = real_tf();
    let pak = StudioPak::open(&tf).unwrap();
    let rigs = player_rigs(&pak);
    let sets: Vec<&StudioMaterials> = rigs.iter().map(ClassRig::materials).collect();
    let batch = red_and_blu(&sets);
    for (compressed, seconds) in [(true, 1.0), (false, 1.5)] {
        let mut src = GameMaterials::open(&tf).unwrap();
        let start = Instant::now();
        let limits = TextureLimits::new(compressed).with_budget(40 << 20);
        let got = load_model_textures(&mut src, &batch, limits, &go()).unwrap();
        let took = start.elapsed().as_secs_f64();
        println!(
            "players bc={compressed}: {} textures, {} bytes, {} misses, {took:.3} s",
            got.textures().len(),
            got.texture_bytes(),
            got.misses()
        );
        print_untextured("class", &batch, &got);
        let skipped = out_of_scope("class", &batch);
        assert_eq!(
            got.misses(),
            skipped,
            "misses beyond the {skipped} out-of-scope slots"
        );
        assert!(got.texture_bytes() <= 40 << 20);
        assert!(took <= seconds, "{took:.3} s over {seconds} s");
    }
}

#[test]
#[ignore = "needs TF2TOOLS_TF2_GAME and a release build"]
fn every_drawn_arms_material_resolves_red_and_blu() {
    let tf = real_tf();
    let pak = StudioPak::open(&tf).unwrap();
    let arms = arms_rigs(&pak);
    let sets: Vec<&StudioMaterials> = arms.iter().map(ArmsRig::materials).collect();
    let batch = red_and_blu(&sets);
    let mut src = GameMaterials::open(&tf).unwrap();
    let limits = TextureLimits::new(true).with_budget(24 << 20);
    let got = load_model_textures(&mut src, &batch, limits, &go()).unwrap();
    println!(
        "arms: {} textures, {} bytes, {} misses",
        got.textures().len(),
        got.texture_bytes(),
        got.misses()
    );
    print_untextured("arms", &batch, &got);
    let skipped = out_of_scope("arms", &batch);
    assert_eq!(
        got.misses(),
        skipped,
        "misses beyond the {skipped} out-of-scope slots"
    );
}

/// Every model path items_game names for any weapon and class.
fn weapon_paths(tf: &std::path::Path) -> BTreeSet<String> {
    WeaponModels::read(tf)
        .unwrap()
        .iter()
        .map(|(_, _, path)| path.to_owned())
        .collect()
}

#[test]
#[ignore = "needs TF2TOOLS_TF2_GAME and a release build"]
fn weapon_materials_resolve_and_misses_are_listed() {
    let tf = real_tf();
    let pak = StudioPak::open(&tf).unwrap();
    let mut src = GameMaterials::open(&tf).unwrap();
    let paths = weapon_paths(&tf);
    assert!(!paths.is_empty());
    let (mut loaded, mut lines) = (0, Vec::new());
    for path in &paths {
        let Ok(model) =
            WeaponModel::load(&pak, path).map_err(|e| lines.push(format!("{path}: {e}")))
        else {
            continue;
        };
        loaded += 1;
        let (m, limits) = (
            model.materials(),
            TextureLimits::new(true)
                .with_max_side(512)
                .with_budget(24 << 20),
        );
        let got = load_model_textures(&mut src, &[(m, 0), (m, 1)], limits, &go()).unwrap();
        if got.misses() > 0 {
            lines.push(format!("{path}: {} misses", got.misses()));
        }
    }
    println!(
        "{loaded} of {} weapon models loaded; {} lines:\n  {}",
        paths.len(),
        lines.len(),
        lines.join("\n  ")
    );
    assert!(
        loaded * 10 >= paths.len() * 9,
        "under 90% of weapon models loaded"
    );
}

const CAPS: [(bool, u32); 6] = [
    (true, 1024),
    (true, 512),
    (true, 256),
    (false, 1024),
    (false, 512),
    (false, 256),
];

// No step-down: the budget is far above any set, so the bytes are the cap's own.
fn at_cap(compressed: bool, cap: u32) -> TextureLimits {
    TextureLimits::new(compressed)
        .with_max_side(cap)
        .with_budget(1 << 40)
}

fn mib(bytes: u64) -> f64 {
    bytes as f64 / f64::from(1 << 20)
}

#[test]
#[ignore = "measurement; needs TF2TOOLS_TF2_GAME and a release build"]
fn model_texture_bytes_per_cap() {
    let tf = real_tf();
    let pak = StudioPak::open(&tf).unwrap();
    let rigs = player_rigs(&pak);
    let arms = arms_rigs(&pak);
    let weapons: Vec<WeaponModel> = weapon_paths(&tf)
        .iter()
        .filter_map(|p| WeaponModel::load(&pak, p).ok())
        .collect();
    let mut src = GameMaterials::open(&tf).unwrap();
    println!("set | bc | cap | MiB | textures");
    for (compressed, cap) in CAPS {
        let limits = at_cap(compressed, cap);
        let player_sets: Vec<&StudioMaterials> = rigs.iter().map(ClassRig::materials).collect();
        let arm_sets: Vec<&StudioMaterials> = arms.iter().map(ArmsRig::materials).collect();
        for (label, sets) in [
            ("9 classes x 2 skins", player_sets),
            ("9 arms x 2 skins", arm_sets),
        ] {
            let got = load_model_textures(&mut src, &red_and_blu(&sets), limits, &go()).unwrap();
            println!(
                "{label} | {compressed} | {cap} | {:.2} | {}",
                mib(got.texture_bytes()),
                got.textures().len()
            );
        }
        let mut each: Vec<u64> = weapons
            .iter()
            .map(|w| {
                let m = w.materials();
                load_model_textures(&mut src, &[(m, 0), (m, 1)], limits, &go())
                    .unwrap()
                    .texture_bytes()
            })
            .collect();
        each.sort_unstable();
        let pick = |q: usize| each[(each.len() - 1) * q / 100];
        println!(
            "{} weapons (each, 2 skins) | {compressed} | {cap} | p50 {:.2} p95 {:.2} max {:.2} sum {:.2} |",
            each.len(),
            mib(pick(50)),
            mib(pick(95)),
            mib(pick(100)),
            mib(each.iter().sum())
        );
    }
}
