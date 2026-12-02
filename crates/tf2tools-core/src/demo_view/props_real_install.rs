//! Static prop lighting checked against the installed game; run with `--ignored` and
//! TF2TOOLS_TF2_GAME set to the game folder.

use std::collections::BTreeSet;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use super::lightmap::rgbexp_to_linear;
use super::lumps::{LUMP_LIGHTING, LUMP_PAKFILE, MAX_LUMP_BYTES, read_lump};
use super::materials::MaterialFs;
use super::model_textures::{GameMaterials, load_model_textures};
use super::placement::read_placement;
use super::props::{MapProps, PropInstance, PropLight, PropModel, load_map_props};
use super::studio::vtx_strip_groups;
use super::vhv::{MAX_VHV_RECORDS, Vhv, pairs_with, vhv_light};

const MAPS: [&str; 2] = ["cp_sunshine", "koth_product_final"];

fn tf() -> PathBuf {
    PathBuf::from(std::env::var("TF2TOOLS_TF2_GAME").expect("TF2TOOLS_TF2_GAME")).join("tf")
}

/// The map's bytes and a search path over its pakfile and the game VPKs.
fn open(map: &str) -> (Vec<u8>, MaterialFs) {
    let path = tf().join(format!("maps/{map}.bsp"));
    let bytes = std::fs::read(&path).unwrap();
    let pak = read_lump(&bytes, LUMP_PAKFILE, 512 << 20).unwrap();
    let fs = MaterialFs::open(&tf(), &path, pak);
    (bytes, fs)
}

fn luminance(c: [f32; 3]) -> f64 {
    f64::from(0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2])
}

#[test]
#[ignore = "needs a TF2 game folder in TF2TOOLS_TF2_GAME"]
fn vhv_records_pair_with_vtx_strip_groups() {
    for map in MAPS {
        let (bytes, mut fs) = open(map);
        let placement = read_placement(&bytes).unwrap();
        let (mut files, mut paired, mut largest, mut over_cap) = (0usize, 0usize, 0usize, 0usize);
        let mut misses: Vec<String> = Vec::new();
        for prop in &placement.statics {
            let Some(raw) = fs.read(&format!("sp_{}.vhv", prop.index)) else {
                continue;
            };
            let Some(mdl) = fs.read(&prop.model) else {
                continue;
            };
            let Some(vtx) = fs.read(&prop.model.replace(".mdl", ".dx90.vtx")) else {
                continue;
            };
            let checksum = u32::from_le_bytes(mdl[8..12].try_into().unwrap());
            files += 1;
            // The record count straight from the header, so files past the cap are seen too.
            let declared = raw
                .get(20..24)
                .map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
            largest = largest.max(declared);
            if declared > MAX_VHV_RECORDS {
                over_cap += 1;
            }
            let Ok(vhv) = Vhv::parse(&raw, checksum) else {
                misses.push(format!("{} unparsed", prop.model));
                continue;
            };
            let groups = vtx_strip_groups(&vtx).unwrap();
            if pairs_with(&vhv, &groups) {
                paired += 1;
            } else if misses.len() < 10 {
                let records: Vec<(u32, usize)> = vhv
                    .records
                    .iter()
                    .map(|r| (r.lod, r.colours.len()))
                    .collect();
                let counts: Vec<(u32, u32, u32)> =
                    groups.iter().map(|g| (g.model, g.lod, g.verts)).collect();
                misses.push(format!(
                    "{}: records {records:?} groups {counts:?}",
                    prop.model
                ));
            }
        }
        assert!(files > 0, "{map}: no prop had a .vhv, model and VTX");
        let share = paired as f64 / files as f64;
        println!(
            "{map}: {paired}/{files} paired ({:.1}%), largest record count {largest}, {over_cap} past the cap",
            share * 100.
        );
        for m in &misses {
            println!("  {m}");
        }
        // A floor only; the 99% decision for Plan 2's gate is read from the output.
        assert!(share >= 0.80, "{map}: {share}");
    }
}

// A whole-map ratio, not a per-prop one: vrad bakes each prop's own shadow into the floor
// under it, so the luxel beneath a prop is no reference. The band still splits the right
// decode (about 0.55) from one missing or doubling Source's overbright (about 0.12 or 2.5).
#[test]
#[ignore = "needs a TF2 game folder in TF2TOOLS_TF2_GAME"]
fn decoded_prop_light_is_as_bright_as_the_lightmap() {
    for map in MAPS {
        let (bytes, mut fs) = open(map);
        let placement = read_placement(&bytes).unwrap();
        // The LDR files and the LDR lighting lump, so both sides are the same compile.
        let lighting = read_lump(&bytes, LUMP_LIGHTING, MAX_LUMP_BYTES).unwrap();
        let world: Vec<f64> = lighting
            .as_chunks::<4>()
            .0
            .iter()
            .map(|s| luminance(rgbexp_to_linear(*s)))
            .collect();
        let world_mean = world.iter().sum::<f64>() / world.len() as f64;
        let (mut raw_sum, mut gamma_sum, mut chosen_sum, mut n) = (0f64, 0f64, 0f64, 0usize);
        for prop in placement
            .statics
            .iter()
            .filter(|p| !p.in_sky && p.vertex_lit)
        {
            let Some(raw) = fs.read(&format!("sp_{}.vhv", prop.index)) else {
                continue;
            };
            let Some(mdl) = fs.read(&prop.model) else {
                continue;
            };
            let checksum = u32::from_le_bytes(mdl[8..12].try_into().unwrap());
            let Ok(vhv) = Vhv::parse(&raw, checksum) else {
                continue;
            };
            for c in vhv
                .records
                .iter()
                .filter(|r| r.lod == 0)
                .flat_map(|r| &r.colours)
            {
                let [b, g, r, _] = c.to_le_bytes();
                let lin = [r, g, b].map(|x| f32::from(x) / 255.);
                raw_sum += luminance(lin);
                gamma_sum += luminance(lin.map(|x| x.powf(2.2)));
                chosen_sum += luminance(vhv_light(*c));
                n += 1;
            }
        }
        assert!(n > 0 && world_mean > 0., "{map}: nothing to compare");
        let ratio = |sum: f64| sum / n as f64 / world_mean;
        println!(
            "{map}: world mean {world_mean:.4}, prop/world ratio: bytes/255 {:.3}, gamma 2.2 {:.3}, vhv_light {:.3} over {n} vertices",
            ratio(raw_sum),
            ratio(gamma_sum),
            ratio(chosen_sum)
        );
        assert!((0.35..=1.0).contains(&ratio(chosen_sum)), "{map}");
    }
}

/// Floor for the share of placed instances that get .vhv vertex lighting.
const LIT_SHARE: Option<f64> = Some(0.95);
const MAX_MISSING_SHARE: f64 = 0.02;
const MAX_LOAD_MS: f64 = 2000.;
const MEASURED: [&str; 5] = [
    "cp_sunshine",
    "koth_product_final",
    "cp_process_final",
    "pl_upward",
    "koth_ashville_final2",
];

fn map_path(map: &str) -> PathBuf {
    tf().join(format!("maps/{map}.bsp"))
}

fn load_props(map: &str, hdr: bool) -> MapProps {
    load_map_props(&tf(), &map_path(map), hdr, &AtomicBool::new(false)).unwrap()
}

fn path_of<'a>(props: &'a MapProps, instance: &PropInstance) -> &'a str {
    props.models()[instance.model() as usize].path()
}

fn mib(bytes: u64) -> f64 {
    bytes as f64 / f64::from(1 << 20)
}

/// The `.mdl` entries of the map's pakfile, lower case with '/' separators.
fn pakfile_models(bytes: &[u8]) -> BTreeSet<String> {
    let pak = read_lump(bytes, LUMP_PAKFILE, 512 << 20).unwrap();
    let zip = zip::ZipArchive::new(Cursor::new(pak)).unwrap();
    (0..zip.len())
        .filter_map(|i| {
            Some(
                zip.name_for_index(i)?
                    .ok()?
                    .replace('\\', "/")
                    .to_ascii_lowercase(),
            )
        })
        .filter(|name| name.ends_with(".mdl"))
        .collect()
}

#[test]
#[ignore = "needs a TF2 game folder in TF2TOOLS_TF2_GAME"]
fn few_placements_miss_their_model() {
    for map in MAPS {
        let bytes = std::fs::read(map_path(map)).unwrap();
        let placed = read_placement(&bytes).unwrap().statics.len();
        let props = load_props(map, false);
        let missing = props.missing_models();
        println!(
            "{map}: {} models, {} instances, {missing} of {placed} placements missing",
            props.models().len(),
            props.instances().len()
        );
        assert_eq!(props.instances().len() + missing, placed, "{map}");
        assert!(
            missing as f64 <= MAX_MISSING_SHARE * placed as f64,
            "{map}: {missing} of {placed}"
        );
    }
}

#[test]
#[ignore = "needs a TF2 game folder in TF2TOOLS_TF2_GAME"]
fn the_lighthouses_stand_in_the_map_and_their_tops_in_the_sky() {
    let props = load_props("cp_sunshine", false);
    let in_sky = |file: &str| -> Vec<bool> {
        props
            .instances()
            .iter()
            .filter(|i| path_of(&props, i).ends_with(file))
            .map(PropInstance::in_sky)
            .collect()
    };
    // Only the red lighthouse is a static prop; its base stands in the map, its tops in the sky.
    assert_eq!(in_sky("/lighthouse_red_bottom.mdl"), [false]);
    assert_eq!(in_sky("/lighthouse_red_skybox.mdl"), [true]);
    assert_eq!(in_sky("/lighthouse_top_skybox.mdl"), [true]);
}

// Every model the map ships in its pakfile and places as a static prop must load; the set is
// counted from the map itself, so a recompiled map cannot slip past a fixed number.
#[test]
#[ignore = "needs a TF2 game folder in TF2TOOLS_TF2_GAME"]
fn koth_product_finals_pakfile_models_load() {
    let bytes = std::fs::read(map_path("koth_product_final")).unwrap();
    let in_pak = pakfile_models(&bytes);
    let placed: BTreeSet<String> = read_placement(&bytes)
        .unwrap()
        .statics
        .into_iter()
        .map(|p| p.model)
        .filter(|m| in_pak.contains(m))
        .collect();
    let props = load_props("koth_product_final", false);
    let loaded: BTreeSet<&str> = props.models().iter().map(PropModel::path).collect();
    let missing: Vec<&String> = placed
        .iter()
        .filter(|m| !loaded.contains(m.as_str()))
        .collect();
    println!(
        "koth_product_final: {} models in the pakfile, {} of them placed, {} loaded, missing {missing:?}",
        in_pak.len(),
        placed.len(),
        placed.len() - missing.len()
    );
    assert!(!placed.is_empty(), "the pakfile places no model");
    assert!(missing.is_empty(), "{missing:?}");
}

#[test]
#[ignore = "needs a TF2 game folder in TF2TOOLS_TF2_GAME"]
fn props_with_a_lighting_file_are_lit_by_it() {
    for map in MAPS {
        let (bytes, mut fs) = open(map);
        let placement = read_placement(&bytes).unwrap();
        for hdr in [false, true] {
            let prefix = if hdr { "sp_hdr_" } else { "sp_" };
            let with_file = placement
                .statics
                .iter()
                .filter(|p| p.vertex_lit && fs.read(&format!("{prefix}{}.vhv", p.index)).is_some())
                .count();
            if with_file == 0 {
                println!("{map} hdr {hdr}: no lighting files");
                continue;
            }
            let props = load_props(map, hdr);
            let lit = props
                .instances()
                .iter()
                .filter(|i| matches!(i.light(), PropLight::Vertex { .. }))
                .count();
            let share = lit as f64 / with_file as f64;
            let mean = props
                .lights()
                .iter()
                .map(|&c| luminance(vhv_light(c)))
                .sum::<f64>()
                / props.lights().len().max(1) as f64;
            println!(
                "{map} hdr {hdr}: {lit} of {with_file} lit ({:.1}%), rejected {}, over budget {}, mean decoded light {mean:.4}",
                share * 100.,
                props.vhv_rejected(),
                props.light_over_budget()
            );
            assert_eq!(props.light_over_budget(), 0, "{map} hdr {hdr}");
            let floor = LIT_SHARE.expect("set LIT_SHARE from Plan 1's research entry");
            assert!(share >= floor, "{map} hdr {hdr}: {share}");
        }
    }
}

#[test]
#[ignore = "needs TF2TOOLS_TF2_GAME and a release build"]
fn props_load_within_budget_and_time() {
    if cfg!(debug_assertions) {
        panic!("time a release build");
    }
    assert!(
        map_path("cp_sunshine").exists(),
        "the time gate needs cp_sunshine"
    );
    for map in MEASURED {
        let path = map_path(map);
        if !path.exists() {
            println!("{map}: not installed");
            continue;
        }
        // A warm-up load first, so the gate times the code and not a cold disk cache.
        load_map_props(&tf(), &path, true, &AtomicBool::new(false)).unwrap();
        let start = Instant::now();
        let props = load_map_props(&tf(), &path, true, &AtomicBool::new(false)).unwrap();
        let load_ms = start.elapsed().as_secs_f64() * 1e3;
        let mesh: u64 = props.models().iter().map(PropModel::gpu_bytes).sum();
        let light = 4 * props.lights().len() as u64;
        let mut src = GameMaterials::open_map(&tf(), &path).unwrap();
        let batch = props.texture_batch();
        let mut textures = Vec::new();
        for compressed in [true, false] {
            let start = Instant::now();
            let loaded = load_model_textures(
                &mut src,
                &batch,
                MapProps::texture_limits(compressed),
                &AtomicBool::new(false),
            )
            .unwrap();
            textures.push(format!(
                "{} {:.1} MiB, {} misses, {:.0} ms",
                if compressed { "BC" } else { "RGBA8" },
                mib(loaded.texture_bytes()),
                loaded.misses(),
                start.elapsed().as_secs_f64() * 1e3
            ));
            assert!(loaded.texture_bytes() <= 48 << 20, "{map}");
        }
        println!(
            "{map}: {} models, {} instances, {} missing, mesh {:.1} MiB, light {:.1} MiB, rejected {}, over budget {}, load {load_ms:.0} ms; textures {}",
            props.models().len(),
            props.instances().len(),
            props.missing_models(),
            mib(mesh),
            mib(light),
            props.vhv_rejected(),
            props.light_over_budget(),
            textures.join("; ")
        );
        assert!(mesh <= 48 << 20 && light <= 16 << 20, "{map}");
        if map == "cp_sunshine" {
            assert!(
                load_ms <= MAX_LOAD_MS,
                "cp_sunshine props took {load_ms:.0} ms"
            );
        }
    }
}
