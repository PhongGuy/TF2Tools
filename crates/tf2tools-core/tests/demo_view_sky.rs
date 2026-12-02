//! The demo map's sky: its 2D sky faces on synthetic installs, and gates on the real one
//! (`--ignored`, TF2TOOLS_TF2_GAME set to the game folder).

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use crate::common::demo_view::{BspOptions, bsp};
use crate::common::map_textures::{BLUE_565, GREEN_565, RED_565, dxt1_vtf};
use crate::common::vpk_bytes;
use tf2tools_core::{
    SKY_BUDGET_BYTES, SKY_FACES, SkyBoxError, TexelFormat, TextureLimits, load_sky_box,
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

// rt and dn are 1024 DXT1 in the VPKs; lf's VTF is overridden by a 4x4 in the pakfile; bk has
// no VMT; ft names a missing VTF; up's VTF is not a VTF.
fn install() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let tf = tmp.path().join("tf");
    std::fs::create_dir_all(tf.join("maps")).unwrap();
    let vmt = |base: &str| format!("Sky {{ $basetexture skybox/{base} }}").into_bytes();
    let (rt, lf, ft, up, dn) = (
        vmt("sky_testrt"),
        vmt("sky_testlf"),
        vmt("missing"),
        vmt("sky_testup"),
        vmt("sky_testdn"),
    );
    std::fs::write(
        tf.join("tf2_misc_dir.vpk"),
        vpk_bytes(&[
            ("materials/skybox/sky_testrt.vmt", &rt),
            ("materials/skybox/sky_testlf.vmt", &lf),
            ("materials/skybox/sky_testft.vmt", &ft),
            ("materials/skybox/sky_testup.vmt", &up),
            ("materials/skybox/sky_testdn.vmt", &dn),
        ]),
    )
    .unwrap();
    let (red, green, blue) = (
        dxt1_vtf(1024, 1024, &[RED_565; 11]),
        dxt1_vtf(1024, 1024, &[GREEN_565; 11]),
        dxt1_vtf(1024, 1024, &[BLUE_565; 11]),
    );
    std::fs::write(
        tf.join("tf2_textures_dir.vpk"),
        vpk_bytes(&[
            ("materials/skybox/sky_testrt.vtf", &red),
            ("materials/skybox/sky_testlf.vtf", &green),
            ("materials/skybox/sky_testup.vtf", b"not a vtf"),
            ("materials/skybox/sky_testdn.vtf", &blue),
        ]),
    )
    .unwrap();
    let small = dxt1_vtf(4, 4, &[BLUE_565; 3]);
    let map = tf.join("maps/m.bsp");
    let pak = zip_of(&[("materials/skybox/sky_testlf.vtf", &small)]);
    std::fs::write(
        &map,
        bsp(&BspOptions {
            pakfile: Some(pak),
            ..BspOptions::default()
        }),
    )
    .unwrap();
    (tmp, tf, map)
}

fn widths(sky: &tf2tools_core::SkyBox) -> Vec<Option<u32>> {
    sky.faces()
        .iter()
        .map(|f| f.as_ref().map(|t| t.width()))
        .collect()
}

#[test]
fn faces_load_in_rt_lf_bk_ft_up_dn_order_and_missing_ones_are_none() {
    assert_eq!(SKY_FACES, ["rt", "lf", "bk", "ft", "up", "dn"]);
    let (_tmp, tf, map) = install();
    let sky = load_sky_box(
        &tf,
        &map,
        "sky_test",
        TextureLimits::new(true),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(
        widths(&sky),
        [Some(1024), Some(4), None, None, None, Some(1024)]
    );
    assert_eq!(sky.faces()[0].as_ref().unwrap().format(), TexelFormat::Bc1);
    assert!(sky.texture_bytes() <= SKY_BUDGET_BYTES);
}

#[test]
fn rgba_faces_step_down_to_fit_the_sky_budget() {
    // Two 1024 RGBA8 chains are about 11 MiB; one halving to 512 fits 8 MiB.
    let (_tmp, tf, map) = install();
    let sky = load_sky_box(
        &tf,
        &map,
        "sky_test",
        TextureLimits::new(false),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(
        widths(&sky),
        [Some(512), Some(4), None, None, None, Some(512)]
    );
    assert_eq!(
        sky.faces()[0].as_ref().unwrap().format(),
        TexelFormat::Rgba8Srgb
    );
    assert!(sky.texture_bytes() <= SKY_BUDGET_BYTES);
}

#[test]
fn a_bad_name_loads_nothing_and_an_unreadable_map_still_reads_the_install() {
    let (_tmp, tf, map) = install();
    let never = AtomicBool::new(false);
    for bad in ["", "../sky_test", "sky/test"] {
        let sky = load_sky_box(&tf, &map, bad, TextureLimits::new(true), &never).unwrap();
        assert!(sky.faces().iter().all(Option::is_none), "{bad:?}");
    }
    let gone = tf.join("maps/gone.bsp");
    let sky = load_sky_box(&tf, &gone, "sky_test", TextureLimits::new(true), &never).unwrap();
    assert_eq!(
        widths(&sky),
        [Some(1024), Some(1024), None, None, None, Some(1024)]
    );
}

#[test]
fn a_cancelled_load_stops() {
    let (_tmp, tf, map) = install();
    let got = load_sky_box(
        &tf,
        &map,
        "sky_test",
        TextureLimits::new(true),
        &AtomicBool::new(true),
    );
    assert!(matches!(got, Err(SkyBoxError::Cancelled)));
}
