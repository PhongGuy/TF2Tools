//! The weapon cache's byte LRU and failed-path set, and the real weapons a koth match shows.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use tf2tools_app::viewer::held::{ByteLru, FailedPaths, WEAPON_CACHE_BYTES};
use tf2tools_app::viewer::math;
use tf2tools_app::viewer::rig::{Rig, core_models};
use tf2tools_core::{ItemTables, Tf2Install, TfClass, read_demo_tracks};

#[test]
fn eviction_frees_the_least_recently_touched_bytes_first() {
    let mut lru = ByteLru::new(100);
    assert!(lru.insert("a".into(), 1, 40, 1).is_empty());
    assert!(lru.insert("b".into(), 2, 40, 2).is_empty());
    assert_eq!(lru.get("a", 3), Some(&1));
    assert_eq!(lru.insert("c".into(), 3, 40, 4), ["b"]);
    assert_eq!((lru.bytes(), lru.len()), (80, 2));
    assert!(lru.peek("b").is_none());
}

#[test]
fn an_entry_touched_this_frame_is_never_evicted() {
    let mut lru = ByteLru::new(100);
    lru.insert("a".into(), 1, 60, 5);
    assert!(lru.insert("b".into(), 2, 60, 5).is_empty());
    assert_eq!(lru.bytes(), 120);
    assert_eq!(lru.get("b", 6), Some(&2));
    assert_eq!(lru.insert("c".into(), 3, 10, 6), ["a"]);
    assert_eq!(lru.bytes(), 70);
}

#[test]
fn reinserting_a_key_replaces_its_bytes_and_peek_does_not_touch() {
    let mut lru = ByteLru::new(100);
    lru.insert("a".into(), 1, 40, 1);
    lru.insert("a".into(), 9, 10, 2);
    assert_eq!((lru.bytes(), lru.peek("a")), (10, Some(&9)));
    lru.insert("b".into(), 2, 50, 3);
    assert_eq!(lru.peek("a"), Some(&9));
    assert_eq!(
        lru.insert("c".into(), 3, 50, 4),
        ["a"],
        "peek must not have touched a"
    );
}

#[test]
fn removing_a_key_frees_its_bytes() {
    let mut lru = ByteLru::new(100);
    lru.insert("a".into(), 1, 40, 1);
    lru.insert("b".into(), 2, 30, 1);
    assert_eq!(lru.remove("a"), Some(1));
    assert_eq!((lru.bytes(), lru.len()), (30, 1));
    assert_eq!(lru.remove("a"), None);
}

#[test]
fn the_failed_set_stops_at_its_cap() {
    let mut failed = FailedPaths::new(2);
    assert!(failed.insert("x") && failed.insert("y"));
    assert!(failed.is_full());
    assert!(!failed.insert("z"));
    assert!(failed.contains("x") && !failed.contains("z"));
    assert!(failed.insert("x"), "a path already held stays held");
}

#[test]
fn a_folder_without_tf2_opens_no_model_source() {
    assert!(core_models()(Path::new("/nonexistent/tf")).is_err());
}

fn real_tf() -> PathBuf {
    let game = std::env::var("TF2TOOLS_TF2_GAME").expect("TF2TOOLS_TF2_GAME names the TF2 folder");
    Tf2Install::from_path(Path::new(&game))
        .expect("a TF2 install")
        .tf_dir()
}

#[test]
#[ignore = "needs a TF2 install and the koth demo; run with --release"]
fn the_koth_weapons_load_fast_merge_onto_their_classes_and_fit_the_cache() {
    let tf = real_tf();
    let dem = std::env::var("TF2TOOLS_DEMO").expect("TF2TOOLS_DEMO names the koth demo");
    let tracks = read_demo_tracks(Path::new(&dem), &AtomicBool::new(false)).expect("tracks");
    let (slots, table) = ItemTables::read(&tf).expect("items_game").into_parts();
    let mut source = core_models()(&tf).expect("a model source");
    let mut wanted: HashMap<String, HashSet<TfClass>> = HashMap::new();
    for tick in (tracks.first_tick()..=tracks.last_tick()).step_by(33) {
        for draw in math::player_draws(&tracks, f64::from(tick), None, &slots).iter() {
            let Some(a) = draw.anim else { continue };
            if let Some(path) = a.weapon().and_then(|d| table.model(d, a.class())) {
                wanted.entry(path.to_owned()).or_default().insert(a.class());
            }
        }
    }
    let mut rigs: HashMap<TfClass, Arc<dyn Rig>> = HashMap::new();
    for class in wanted.values().flatten() {
        if !rigs.contains_key(class) {
            let rig = source
                .rig(*class)
                .unwrap_or_else(|e| panic!("{class:?}: {e}"));
            assert!(
                rig.skeleton().is_some(),
                "{class:?}: a core rig without a skeleton merges nothing"
            );
            rigs.insert(*class, rig);
        }
    }
    let (mut total, mut slowest, mut failed) = (0usize, Duration::ZERO, Vec::new());
    for (path, classes) in &wanted {
        let started = Instant::now();
        match source.weapon(path) {
            Ok(held) => {
                slowest = slowest.max(started.elapsed());
                total += held.heap_bytes() + held.gpu_bytes();
                for class in classes {
                    assert!(
                        held.merge_onto(rigs[class].skeleton()).is_some(),
                        "{path} on {class:?}"
                    );
                }
            }
            Err(e) => failed.push(format!("{path}: {e}")),
        }
    }
    println!(
        "{} weapon models, {:.2} MiB, slowest load {slowest:?}",
        wanted.len(),
        total as f64 / f64::from(1 << 20)
    );
    assert!(!wanted.is_empty() && failed.is_empty(), "{failed:#?}");
    assert!(slowest <= Duration::from_millis(20), "slowest {slowest:?}");
    // Every weapon this match shows fits the cache at once, so playing it never evicts.
    assert!(total <= WEAPON_CACHE_BYTES, "{total} B");
}
