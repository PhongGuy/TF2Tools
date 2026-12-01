//! Arms and weapon models against the installed game; run in release with `--ignored --nocapture`,
//! TF2TOOLS_TF2_GAME set to the game folder and, for the demo gate, TF2TOOLS_DEMO to a .dem.
#![allow(unused_imports)]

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
