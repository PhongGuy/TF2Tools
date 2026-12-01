//! Static prop lighting checked against the installed game; run with `--ignored` and
//! TF2TOOLS_TF2_GAME set to the game folder.

use std::path::PathBuf;

use super::lightmap::rgbexp_to_linear;
use super::lumps::{LUMP_LIGHTING, LUMP_PAKFILE, MAX_LUMP_BYTES, read_lump};
use super::materials::MaterialFs;
use super::placement::read_placement;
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
