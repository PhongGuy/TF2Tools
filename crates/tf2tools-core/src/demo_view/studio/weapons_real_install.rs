//! Arms and weapon models against the installed game; run in release with `--ignored --nocapture`,
//! TF2TOOLS_TF2_GAME set to the game folder and, for the demo gate, TF2TOOLS_DEMO to a .dem.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use super::values::{mul34, pose_matrix};
use super::{ArmsRig, BoneMatrix, BoneMerge, ClassRig, Skeleton, StudioPak, WeaponModel};
use crate::demo_view::{WeaponModels, read_demo_tracks};
use crate::weapons::TfClass;

const MAX_P95_MS: f64 = 20.;

fn tf() -> PathBuf {
    PathBuf::from(std::env::var("TF2TOOLS_TF2_GAME").expect("TF2TOOLS_TF2_GAME")).join("tf")
}
fn release_only() {
    if cfg!(debug_assertions) {
        panic!("time a release build");
    }
}
/// Sorts `ms`, prints its median, p95 and max (warning when the max is over the gate), returns the p95.
fn p95(label: &str, ms: &mut [f64]) -> f64 {
    ms.sort_by(f64::total_cmp);
    let (median, p95, max) = (
        ms[ms.len() / 2],
        ms[(ms.len() * 95).div_ceil(100) - 1],
        ms[ms.len() - 1],
    );
    println!("{label}: load ms median {median:.2} p95 {p95:.2} max {max:.2}");
    if max > MAX_P95_MS {
        println!("warning: {label}: the slowest load took {max:.2} ms");
    }
    p95
}

#[test]
#[ignore = "needs TF2TOOLS_TF2_GAME and a release build"]
fn all_nine_arms_load_with_viewmodel_activities() {
    release_only();
    let pak = StudioPak::open(&tf()).expect("pak");
    let (mut heap, mut gpu, mut times) = (0, 0, Vec::new());
    for class in TfClass::ALL {
        let start = Instant::now();
        let arms = ArmsRig::load(&pak, class).unwrap_or_else(|e| panic!("{class:?}: {e}"));
        times.push(start.elapsed().as_secs_f64() * 1e3);
        println!(
            "{class:?} arms: {} bones, {} vertices, {} sequences, {} heap bytes, {} gpu bytes",
            arms.skeleton().bones().len(),
            arms.mesh().vertex_count(),
            arms.sequences().len(),
            arms.heap_bytes(),
            arms.gpu_bytes()
        );
        for prefix in ["ACT_PRIMARY_VM_", "ACT_SECONDARY_VM_", "ACT_MELEE_VM_"] {
            let has = arms
                .sequences()
                .iter()
                .any(|s| s.activity().to_ascii_uppercase().starts_with(prefix));
            assert!(has, "{class:?} has no {prefix}*");
        }
        assert!(arms.skeleton().find("weapon_bone").is_some(), "{class:?}");
        heap += arms.heap_bytes();
        gpu += arms.gpu_bytes();
    }
    println!("all nine arms: {heap} heap bytes, {gpu} gpu bytes");
    let p95 = p95("arms", &mut times);
    assert!(p95 <= MAX_P95_MS, "arms p95 {p95:.2} ms");
}

#[test]
#[ignore = "needs TF2TOOLS_TF2_GAME and a release build"]
fn every_resolved_weapon_model_loads() {
    release_only();
    let tf = tf();
    let pak = StudioPak::open(&tf).expect("pak");
    let table = WeaponModels::read(&tf).expect("items_game");
    let paths: BTreeSet<&str> = table.iter().map(|(_, _, path)| path).collect();
    let (mut failures, mut times, mut sizes) = (Vec::new(), Vec::new(), Vec::new());
    for path in &paths {
        let start = Instant::now();
        match WeaponModel::load(&pak, path) {
            Ok(m) => {
                times.push(start.elapsed().as_secs_f64() * 1e3);
                sizes.push((m.heap_bytes(), m.gpu_bytes()));
            }
            Err(e) => failures.push(format!("{path}: {e}")),
        }
    }
    for failure in &failures {
        println!("failed: {failure}");
    }
    assert!(
        paths.len() >= 200 && !sizes.is_empty(),
        "only {} paths",
        paths.len()
    );
    sizes.sort_unstable();
    let (heap_sum, gpu_sum): (usize, usize) = (
        sizes.iter().map(|s| s.0).sum(),
        sizes.iter().map(|s| s.1).sum(),
    );
    println!(
        "{} items, {} paths, {} loaded; heap bytes median {} max {} sum {heap_sum}; gpu bytes sum {gpu_sum}",
        table.len(),
        paths.len(),
        sizes.len(),
        sizes[sizes.len() / 2].0,
        sizes[sizes.len() - 1].0
    );
    let p95 = p95("weapons", &mut times);
    assert!(failures.is_empty(), "{} models failed", failures.len());
    assert!(p95 <= MAX_P95_MS, "weapons p95 {p95:.2} ms");
}

const ID: BoneMatrix = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.]];
/// A weapon vertex further than this from the hand at bind floats free.
const FAR: f32 = 100.;

fn point(m: &BoneMatrix, p: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3])
}
/// Bone `index`'s model-space position at bind.
fn bind_at(skel: &Skeleton, index: usize) -> [f32; 3] {
    let mut world: Vec<BoneMatrix> = Vec::new();
    for bone in skel.bones() {
        let local = pose_matrix(bone.bind().pos(), bone.bind().quat());
        let placed = bone.parent().map_or(local, |p| mul34(&world[p], &local));
        world.push(placed);
    }
    [world[index][0][3], world[index][1][3], world[index][2][3]]
}
/// Vertices weighted only to unmatched bones that land over FAR from the body's hand at bind.
/// Valid only with a full-length palette: `body`'s bind palette (identity per bone) and a child
/// palette of `bone_count` entries, so every merged and unmatched bone is computed as designed.
fn stranded(body: &Skeleton, weapon: &WeaponModel) -> usize {
    let hand = bind_at(
        body,
        body.find("weapon_bone")
            .expect("the body has a weapon_bone"),
    );
    let merge = BoneMerge::new(body, weapon);
    let mut out = vec![ID; merge.bone_count()];
    merge.apply(&vec![ID; body.bones().len()], &mut out);
    let mesh = weapon.mesh();
    (0..mesh.vertex_count())
        .filter(|&v| {
            let used: Vec<(usize, f32)> = (0..3)
                .filter(|&k| mesh.bone_weights()[v][k] > 0.)
                .map(|k| {
                    (
                        usize::from(mesh.bone_indices()[v][k]),
                        mesh.bone_weights()[v][k],
                    )
                })
                .collect();
            let at = used.iter().fold([0.; 3], |acc, &(b, w)| {
                let q = point(&out[b], mesh.positions()[v]);
                std::array::from_fn(|i| acc[i] + w * q[i])
            });
            let far = (0..3)
                .map(|i| (at[i] - hand[i]).powi(2))
                .sum::<f32>()
                .sqrt()
                > FAR;
            far && used.iter().all(|&(b, _)| merge.follows(b).is_none())
        })
        .count()
}

#[test]
#[ignore = "needs TF2TOOLS_TF2_GAME"]
fn few_weapon_vertices_float_free_of_the_hand() {
    let tf = tf();
    let pak = StudioPak::open(&tf).expect("pak");
    let table = WeaponModels::read(&tf).expect("items_game");
    let rigs: BTreeMap<&str, ClassRig> = TfClass::ALL
        .iter()
        .map(|&c| (c.name(), ClassRig::load_from(&pak, c).expect("rig")))
        .collect();
    let pairs: BTreeSet<(&str, &str)> = table
        .iter()
        .map(|(_, class, path)| (class.name(), path))
        .collect();
    let mut loaded: BTreeMap<&str, WeaponModel> = BTreeMap::new();
    let (mut total, mut floating) = (0usize, 0usize);
    for (class, path) in pairs {
        let weapon = loaded
            .entry(path)
            .or_insert_with(|| WeaponModel::load(&pak, path).expect(path));
        let n = stranded(rigs[class].skeleton(), weapon);
        if n > 0 {
            println!(
                "{path} on {class}: {n} of {} vertices stranded",
                weapon.mesh().vertex_count()
            );
        }
        total += weapon.mesh().vertex_count();
        floating += n;
    }
    println!("stranded: {floating} of {total} vertices");
    assert!(
        floating * 100 < total,
        "{floating} of {total} vertices stranded"
    );
}

#[test]
#[ignore = "needs TF2TOOLS_TF2_GAME, TF2TOOLS_DEMO (D1) and a release build"]
fn the_demos_arms_and_weapons_fit_the_mesh_gate() {
    let tf = tf();
    let pak = StudioPak::open(&tf).expect("pak");
    let table = WeaponModels::read(&tf).expect("items_game");
    let dem = PathBuf::from(std::env::var("TF2TOOLS_DEMO").expect("TF2TOOLS_DEMO"));
    let tracks = read_demo_tracks(&dem, &AtomicBool::new(false)).expect("tracks");
    let pairs: BTreeSet<(u32, &str)> = tracks
        .players
        .iter()
        .flat_map(|p| &p.runs)
        .flat_map(|run| {
            run.weapons
                .iter()
                .map(move |w| (w.defindex, run.class.name()))
        })
        .collect();
    let model = |d: u32, c: &str| {
        table.model(
            d,
            TfClass::ALL
                .into_iter()
                .find(|k| k.name() == c)
                .expect("class"),
        )
    };
    let paths: BTreeSet<&str> = pairs.iter().filter_map(|&(d, c)| model(d, c)).collect();
    let unresolved = pairs
        .iter()
        .filter(|&&(d, c)| model(d, c).is_none())
        .count();
    let mut weapons = 0;
    for path in &paths {
        let m = WeaponModel::load(&pak, path).expect(path);
        println!(
            "{path}: {} heap bytes, {} gpu bytes",
            m.heap_bytes(),
            m.gpu_bytes()
        );
        weapons += m.heap_bytes() + m.gpu_bytes();
    }
    let arms: usize = TfClass::ALL
        .iter()
        .map(|&c| ArmsRig::load(&pak, c).expect("arms"))
        .map(|a| a.heap_bytes() + a.gpu_bytes())
        .sum();
    println!(
        "{} (defindex, class) pairs, {unresolved} without a model, {} paths; weapons {weapons} bytes, arms {arms} bytes, total {}",
        pairs.len(),
        paths.len(),
        weapons + arms
    );
    assert!(
        weapons + arms <= 48 << 20,
        "{} bytes over the 48 MiB gate",
        weapons + arms
    );
}
