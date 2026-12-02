//! The demo map's sky: its 2D sky faces on synthetic installs, and gates on the real one
//! (`--ignored`, TF2TOOLS_TF2_GAME set to the game folder).

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use crate::common::demo_view::{BspOptions, bsp};
use crate::common::map_textures::{BLUE_565, GREEN_565, RED_565, dxt1_vtf};
use crate::common::vpk_bytes;
use tf2tools_core::{
    MapMesh, SKY_BUDGET_BYTES, SKY_FACES, SkyBoxError, TexelFormat, TextureLimits, load_map_file,
    load_map_props, load_sky_box,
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

fn game_tf() -> PathBuf {
    PathBuf::from(std::env::var("TF2TOOLS_TF2_GAME").expect("TF2TOOLS_TF2_GAME")).join("tf")
}

fn near(a: [f32; 3], b: [f32; 3]) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() < 0.5)
}

// Sky triangles, all triangles, and the sky vertices' (min, max).
fn sky_stats(mesh: &MapMesh) -> (usize, usize, [f32; 3], [f32; 3]) {
    let (mut min, mut max, mut verts) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3], 0usize);
    for r in mesh.sky_ranges() {
        let first = r.first_vertex() as usize;
        for p in &mesh.positions()[first..first + r.vertex_count() as usize] {
            for i in 0..3 {
                min[i] = min[i].min(p[i]);
                max[i] = max[i].max(p[i]);
            }
            verts += 1;
        }
    }
    (verts / 3, mesh.triangle_count(), min, max)
}

fn inside_xy(p: [f32; 3], min: [f32; 3], max: [f32; 3]) -> bool {
    (0..2).all(|i| min[i] <= p[i] && p[i] <= max[i])
}

#[test]
#[ignore = "needs a TF2 game folder in TF2TOOLS_TF2_GAME"]
fn the_installed_maps_split_off_their_3d_skybox() {
    // (map, sky camera, sky name, sky brush bounds as fewest triangles and largest share of all);
    // no bounds means a skybox built only from props and tools brushes.
    let maps = [
        (
            "cp_sunshine",
            [-1376., 6840., 138.],
            "sky_tf2_04",
            Some((300, 0.25)),
        ),
        (
            "koth_product_final",
            [-8192., 0., 238.3],
            "sky_trainyard_01",
            None,
        ),
    ];
    for (map, origin, name, brushes) in maps {
        let path = game_tf().join(format!("maps/{map}.bsp"));
        let mesh = load_map_file(&path).unwrap();
        let camera = mesh.sky_camera().expect(map);
        assert!(
            near(camera.origin(), origin) && camera.scale() == 16.,
            "{map}: {camera:?}"
        );
        assert_eq!(mesh.sky_name(), Some(name), "{map}");
        let (sky, all, min, max) = sky_stats(&mesh);
        let props = load_map_props(&game_tf(), &path, false, &AtomicBool::new(false)).unwrap();
        let sky_props = props.instances().iter().filter(|p| p.in_sky()).count();
        println!(
            "{map}: {sky} of {all} triangles in the sky, sky bounds {min:?}..{max:?}, \
             {sky_props} of {} props in the sky",
            props.instances().len()
        );
        assert!(sky_props > 0, "{map}: no prop stands in the skybox");
        // A skybox built only from props and tools brushes draws no brush face of its own.
        let Some((floor, share)) = brushes else {
            assert_eq!(sky, 0, "{map}");
            continue;
        };
        assert!(
            sky >= floor && (sky as f64) < share * all as f64,
            "{map}: {sky} of {all}"
        );
        assert!(
            inside_xy(origin, min, max),
            "{map}: the camera stands outside its skybox"
        );
    }
}

#[test]
#[ignore = "needs a TF2 game folder in TF2TOOLS_TF2_GAME"]
fn the_lighthouse_top_stands_in_the_skybox_and_its_bottom_in_the_world() {
    let path = game_tf().join("maps/cp_sunshine.bsp");
    let (_, _, min, max) = sky_stats(&load_map_file(&path).unwrap());
    let props = load_map_props(&game_tf(), &path, false, &AtomicBool::new(false)).unwrap();
    let (mut tops, mut bottoms) = (0, 0);
    for p in props.instances() {
        let model = props.models()[p.model() as usize].path();
        if model.contains("lighthouse_top_skybox") {
            assert!(
                p.in_sky() && inside_xy(p.origin(), min, max),
                "{model} at {:?}",
                p.origin()
            );
            tops += 1;
        }
        if model.contains("lighthouse_blu_bottom") || model.contains("lighthouse_red_bottom") {
            assert!(!p.in_sky(), "{model}");
            bottoms += 1;
        }
    }
    assert_eq!((tops, bottoms), (1, 1));
}

#[test]
#[ignore = "needs a TF2 game folder in TF2TOOLS_TF2_GAME"]
fn the_installed_skies_load_all_six_faces_in_budget() {
    for (map, name) in [
        ("cp_sunshine", "sky_tf2_04"),
        ("koth_product_final", "sky_trainyard_01"),
    ] {
        let path = game_tf().join(format!("maps/{map}.bsp"));
        for bc in [true, false] {
            let sky = load_sky_box(
                &game_tf(),
                &path,
                name,
                TextureLimits::new(bc),
                &AtomicBool::new(false),
            )
            .unwrap();
            let sizes: Vec<String> = sky
                .faces()
                .iter()
                .map(|f| match f {
                    Some(t) => format!("{}x{} {:?}", t.width(), t.height(), t.format()),
                    None => "missing".into(),
                })
                .collect();
            println!(
                "{map} {name} bc={bc}: {sizes:?}, {} bytes",
                sky.texture_bytes()
            );
            assert!(sky.faces().iter().all(Option::is_some), "{map}");
            assert!(sky.texture_bytes() <= SKY_BUDGET_BYTES, "{map}");
        }
    }
}
