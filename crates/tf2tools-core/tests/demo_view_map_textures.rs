//! The demo map's textures on synthetic installs, and gates on the real one (`--ignored`,
//! TF2TOOLS_TF2_GAME set to the game folder).

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use crate::common::demo_view::{BspOptions, bsp};
use crate::common::map_textures::{BLUE_565, GREEN_565, RED_565, dxt1_vtf, valve_lzma};
use crate::common::vpk_bytes;
use tf2tools_core::{
    MapTexturesError, Surface, TexelFormat, TextureLimits, load_map_file, load_map_mesh,
    load_map_textures, load_map_textures_capped,
};

fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut out);
    let opts =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, data) in entries {
        zip.start_file(*name, opts).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
    out.into_inner()
}

// A tf folder with dev/grey in the VPKs and dev/blue only in the map's pakfile.
fn install(opts: BspOptions) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let tf = tmp.path().join("tf");
    std::fs::create_dir_all(tf.join("maps")).unwrap();
    let grey_vtf = dxt1_vtf(8, 8, &[RED_565, GREEN_565, RED_565, GREEN_565]);
    std::fs::write(
        tf.join("tf2_misc_dir.vpk"),
        vpk_bytes(&[(
            "materials/dev/grey.vmt",
            b"LightmappedGeneric { $basetexture dev/grey }",
        )]),
    )
    .unwrap();
    std::fs::write(
        tf.join("tf2_textures_dir.vpk"),
        vpk_bytes(&[("materials/dev/grey.vtf", &grey_vtf)]),
    )
    .unwrap();
    let blue_vtf = dxt1_vtf(4, 4, &[BLUE_565, BLUE_565, BLUE_565]);
    let pak = zip_of(&[
        (
            "materials/dev/blue.vmt",
            b"LightmappedGeneric { $basetexture dev/blue $translucent 1 }",
        ),
        ("materials/dev/blue.vtf", &blue_vtf),
    ]);
    let map = tf.join("maps/m.bsp");
    std::fs::write(
        &map,
        bsp(&BspOptions {
            pakfile: Some(pak),
            ..opts
        }),
    )
    .unwrap();
    (tmp, tf, map)
}

fn two_materials() -> BspOptions {
    BspOptions {
        brush_blue: true,
        ..BspOptions::default()
    }
}

#[test]
fn materials_come_from_the_vpks_and_the_pakfile() {
    let (_tmp, tf, map) = install(two_materials());
    let mesh = load_map_file(&map).unwrap();
    let got = load_map_textures(
        &tf,
        &map,
        &mesh,
        TextureLimits::new(true),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(got.misses(), 0);
    assert_eq!(got.looks().len(), 2);
    let grey = &got.textures()[got.looks()[0].texture().unwrap() as usize];
    assert_eq!((grey.width(), grey.format()), (8, TexelFormat::Bc1));
    assert_eq!(got.looks()[1].surface(), Surface::Translucent);
    assert!(got.looks()[1].texture().is_some());
    assert!(got.lightmap().is_none(), "the default map has no lit face");
}

#[test]
fn the_rgba_path_decodes_capped_mips() {
    let (_tmp, tf, map) = install(two_materials());
    let mesh = load_map_file(&map).unwrap();
    let got = load_map_textures(
        &tf,
        &map,
        &mesh,
        TextureLimits::new(false),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(
        got.textures()
            .iter()
            .all(|t| t.format() == TexelFormat::Rgba8Srgb)
    );
}

#[test]
fn a_missing_material_is_a_miss_not_an_error() {
    let (_tmp, tf, map) = install(BspOptions {
        grey_name: "DEV/NOWHERE",
        brush_blue: true,
        ..BspOptions::default()
    });
    let mesh = load_map_file(&map).unwrap();
    let got = load_map_textures(
        &tf,
        &map,
        &mesh,
        TextureLimits::new(true),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(got.misses(), 1);
    assert_eq!(got.looks()[0].texture(), None);
    assert_eq!(got.looks()[0].surface(), Surface::Opaque);
}

#[test]
fn a_lit_map_gets_its_lightmap() {
    // 5x5 samples of exponent 0 at half red.
    let lighting: Vec<u8> = (0..25).flat_map(|_| [128u8, 0, 0, 0]).collect();
    let (_tmp, tf, map) = install(BspOptions {
        lit: true,
        lighting: Some(lighting),
        ..two_materials()
    });
    let mesh = load_map_file(&map).unwrap();
    let got = load_map_textures(
        &tf,
        &map,
        &mesh,
        TextureLimits::new(true),
        &AtomicBool::new(false),
    )
    .unwrap();
    let lightmap = got.lightmap().expect("a lightmap");
    assert_eq!(lightmap.side(), mesh.lightmap_layout().unwrap().side());
    assert_eq!(
        lightmap.texels().len(),
        (lightmap.side() * lightmap.side()) as usize
    );
}

#[test]
fn a_set_cancel_flag_stops_the_load() {
    let (_tmp, tf, map) = install(two_materials());
    let mesh = load_map_file(&map).unwrap();
    let got = load_map_textures(
        &tf,
        &map,
        &mesh,
        TextureLimits::new(true),
        &AtomicBool::new(true),
    );
    assert!(matches!(got, Err(MapTexturesError::Cancelled)));
}

#[test]
fn an_unreadable_map_is_an_error() {
    let (_tmp, tf, map) = install(two_materials());
    let mesh = load_map_mesh(&bsp(&two_materials())).unwrap();
    let got = load_map_textures(
        &tf,
        &map.with_extension("gone"),
        &mesh,
        TextureLimits::new(true),
        &AtomicBool::new(false),
    );
    assert!(matches!(got, Err(MapTexturesError::MapUnreadable(_))));
}

#[test]
fn textures_past_the_retain_cap_are_read_again() {
    // A zero cap keeps no source bytes from the first pass, so every texture is re-read.
    let (_tmp, tf, map) = install(two_materials());
    let mesh = load_map_file(&map).unwrap();
    let limits = TextureLimits::new(true);
    let cancel = AtomicBool::new(false);
    let kept = load_map_textures(&tf, &map, &mesh, limits, &cancel).unwrap();
    let reread = load_map_textures_capped(&tf, &map, &mesh, limits, &cancel, 0).unwrap();
    assert_eq!(reread.misses(), 0, "a re-read texture is not a miss");
    assert_eq!(reread.textures().len(), 2, "both textures load");
    assert_eq!(reread, kept, "a re-read matches a retained read");
}

// The inverse of RGB9E5, for checking texels.
fn unpack(word: u32) -> [f32; 3] {
    let scale = 2f32.powi((word >> 27) as i32 - 24);
    [word & 511, (word >> 9) & 511, (word >> 18) & 511].map(|m| m as f32 * scale)
}

// The first luxel of the lit floor's tile.
fn first_luxel(mesh: &tf2tools_core::MapMesh, texels: &[u32]) -> [f32; 3] {
    let layout = mesh.lightmap_layout().unwrap();
    let tile = layout.tiles()[0];
    unpack(texels[(tile.y() * layout.side() + tile.x()) as usize])
}

fn half_red() -> Vec<u8> {
    (0..25).flat_map(|_| [128u8, 0, 0, 0]).collect()
}

#[test]
fn a_compressed_lighting_lump_fills_the_lightmap() {
    let (_tmp, tf, map) = install(BspOptions {
        lit: true,
        lighting: Some(valve_lzma(&half_red())),
        ..two_materials()
    });
    let mesh = load_map_file(&map).unwrap();
    let got = load_map_textures(
        &tf,
        &map,
        &mesh,
        TextureLimits::new(true),
        &AtomicBool::new(false),
    )
    .unwrap();
    let red = first_luxel(&mesh, got.lightmap().unwrap().texels())[0];
    assert!((red - 128. / 255.).abs() < 0.01, "{red}");
}

#[test]
fn with_no_ldr_lighting_the_hdr_lump_and_its_offsets_are_used() {
    let (_tmp, tf, map) = install(BspOptions {
        lit: true,
        lighting: None,
        hdr_lighting: Some(half_red()),
        ..two_materials()
    });
    let mesh = load_map_file(&map).unwrap();
    let got = load_map_textures(
        &tf,
        &map,
        &mesh,
        TextureLimits::new(true),
        &AtomicBool::new(false),
    )
    .unwrap();
    let red = first_luxel(&mesh, got.lightmap().expect("the HDR lightmap").texels())[0];
    assert!((red - 128. / 255.).abs() < 0.01, "{red}");
}

#[test]
fn an_hdr_only_compile_lights_the_floor_from_the_hdr_lump() {
    // The LDR floor record is unlit; only the HDR faces lump gives its tile and offset.
    let (_tmp, tf, map) = install(BspOptions {
        hdr_only: true,
        hdr_lighting: Some(valve_lzma(&half_red())),
        ..two_materials()
    });
    let mesh = load_map_file(&map).unwrap();
    let got = load_map_textures(
        &tf,
        &map,
        &mesh,
        TextureLimits::new(true),
        &AtomicBool::new(false),
    )
    .unwrap();
    let red = first_luxel(&mesh, got.lightmap().expect("the HDR lightmap").texels())[0];
    assert!((red - 128. / 255.).abs() < 0.01, "{red}");
}

fn real_tf() -> PathBuf {
    PathBuf::from(std::env::var("TF2TOOLS_TF2_GAME").expect("TF2TOOLS_TF2_GAME is not set"))
        .join("tf")
}

// Loads `map` on the real install and checks the spec's gates: every material resolves,
// textures within budget, lightmap present, inside `seconds`.
fn gate(map: &Path, compressed: bool, seconds: f64) {
    let tf = real_tf();
    let mesh = load_map_file(map).expect("mesh");
    let start = Instant::now();
    let got = load_map_textures(
        &tf,
        map,
        &mesh,
        TextureLimits::new(compressed),
        &AtomicBool::new(false),
    )
    .expect("textures");
    let took = start.elapsed().as_secs_f64();
    println!(
        "{}: {} textures, {} bytes, {} misses, lightmap {:?}, {took:.3} s",
        map.display(),
        got.textures().len(),
        got.texture_bytes(),
        got.misses(),
        got.lightmap().map(|l| l.side())
    );
    assert_eq!(got.misses(), 0, "{}: materials missed", map.display());
    assert!(
        got.texture_bytes() <= 64 * 1024 * 1024,
        "{}: textures over the 64 MiB budget",
        map.display()
    );
    assert!(got.lightmap().is_some(), "{}: no lightmap", map.display());
    assert!(took <= seconds, "{took:.3} s over {seconds} s");
}

const VALVE: [&str; 4] = [
    "koth_product_final",
    "cp_process_final",
    "pl_upward",
    "koth_ashville_final2",
];

#[test]
#[ignore = "needs TF2TOOLS_TF2_GAME and a release build"]
fn valve_maps_load_within_a_second_with_bc() {
    for name in VALVE {
        gate(&real_tf().join(format!("maps/{name}.bsp")), true, 1.0);
    }
}

#[test]
#[ignore = "needs TF2TOOLS_TF2_GAME and a release build"]
fn valve_maps_load_within_a_second_and_a_half_without_bc() {
    for name in VALVE {
        gate(&real_tf().join(format!("maps/{name}.bsp")), false, 1.5);
    }
}

#[test]
#[ignore = "needs TF2TOOLS_TF2_GAME, a release build and jump_academy2_rc9a in tf/download"]
fn a_large_community_map_loads_within_two_and_a_half_seconds() {
    let map = real_tf().join("download/maps/jump_academy2_rc9a.bsp");
    assert!(map.is_file(), "{} is not installed", map.display());
    gate(&map, true, 2.5);
}
