//! The model cache's byte ledger: least recent out, never what this frame draws.

use tf2tools_app::viewer::model_cache::{CacheLedger, Full, MODEL_TEXTURE_POOL, texture_side};

#[test]
fn the_texture_pool_is_24_mib_and_sides_follow_the_view_and_format() {
    assert_eq!(MODEL_TEXTURE_POOL, 24 << 20);
    assert_eq!(texture_side(true, true), 1024);
    assert_eq!(texture_side(true, false), 512);
    assert_eq!(texture_side(false, true), 512);
    assert_eq!(texture_side(false, false), 256);
}

#[test]
fn eviction_frees_the_least_recent_model_with_its_textures() {
    let mut ledger = CacheLedger::new(100, 100);
    assert!(ledger.insert_mesh("a", 30).is_empty());
    assert!(ledger.insert_mesh("b", 30).is_empty());
    assert_eq!(ledger.add_textures("a", 512, 20), Ok(vec![]));
    assert_eq!((ledger.total(), ledger.texture_total()), (80, 20));
    ledger.begin_frame();
    ledger.touch("b");
    assert_eq!(ledger.insert_mesh("c", 30), ["a"]);
    assert_eq!((ledger.total(), ledger.texture_total()), (60, 0));
    assert!(!ledger.has_textures("a", 512));
}

#[test]
fn textures_count_toward_the_cap() {
    let mut ledger = CacheLedger::new(100, 100);
    ledger.insert_mesh("a", 50);
    ledger.insert_mesh("b", 10);
    ledger.begin_frame();
    ledger.touch("b");
    assert_eq!(ledger.add_textures("b", 512, 45), Ok(vec!["a".to_owned()]));
    assert_eq!((ledger.total(), ledger.texture_total()), (55, 45));
    assert!(ledger.has_textures("b", 512) && !ledger.has_textures("b", 1024));
}

#[test]
fn texture_bytes_never_pass_the_pool() {
    let mut ledger = CacheLedger::new(1000, 50);
    ledger.insert_mesh("a", 10);
    ledger.insert_mesh("b", 10);
    assert_eq!(ledger.add_textures("a", 512, 40), Ok(vec![]));
    ledger.begin_frame();
    ledger.touch("a");
    ledger.touch("b");
    assert_eq!(
        ledger.add_textures("b", 512, 20),
        Err(Full),
        "the pool held 60 of 50"
    );
    assert_eq!(ledger.texture_total(), 40);
    assert!(ledger.refused("b", 512));
    ledger.begin_frame();
    ledger.touch("b");
    assert_eq!(ledger.add_textures("b", 512, 20), Ok(vec!["a".to_owned()]));
    assert_eq!(ledger.texture_total(), 20);
    assert_eq!(
        ledger.add_textures("b", 1024, 60),
        Err(Full),
        "a set bigger than the pool"
    );
    assert_eq!(ledger.texture_total(), 20);
}

#[test]
fn a_model_drawn_this_frame_is_never_evicted_and_a_full_cache_draws_flat() {
    let mut ledger = CacheLedger::new(100, 100);
    ledger.insert_mesh("a", 60);
    ledger.begin_frame();
    ledger.touch("a");
    assert!(
        ledger.insert_mesh("b", 60).is_empty(),
        "a drawn model was evicted"
    );
    ledger.touch("b");
    assert_eq!(ledger.total(), 120);
    assert_eq!(ledger.add_textures("b", 512, 10), Err(Full));
    assert_eq!(ledger.total(), 120);
    assert!(ledger.refused("b", 512) && !ledger.has_textures("b", 512));
    assert_eq!(ledger.add_textures("missing", 512, 1), Err(Full));
}

#[test]
fn a_new_frame_releases_last_frames_models() {
    let mut ledger = CacheLedger::new(100, 100);
    ledger.insert_mesh("a", 60);
    ledger.begin_frame();
    ledger.touch("a");
    ledger.begin_frame();
    ledger.insert_mesh("b", 60);
    assert_eq!(ledger.total(), 60);
    assert!(!ledger.has_textures("a", 512));
}

#[test]
fn a_refused_set_is_forgotten_only_when_its_model_leaves() {
    let mut ledger = CacheLedger::new(100, 100);
    ledger.insert_mesh("a", 60);
    ledger.refuse("a", 512);
    ledger.refuse("missing", 512);
    assert!(ledger.refused("a", 512) && !ledger.refused("a", 256));
    assert!(
        !ledger.refused("missing", 512),
        "an absent model kept a refusal"
    );
    assert_eq!(ledger.total(), 60);
    ledger.begin_frame();
    assert_eq!(ledger.insert_mesh("b", 60), vec!["a".to_owned()]);
    ledger.insert_mesh("a", 30);
    assert!(
        !ledger.refused("a", 512),
        "a reloaded model kept its refusal"
    );
}
