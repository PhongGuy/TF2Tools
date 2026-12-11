//! The build must use the vendored gpui-pre-linux and gpui-pre-windows; a gpui-kit bump that
//! moves gpui-pre past 0.3.16 fails here until both are re-synced.

use std::path::PathBuf;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The `[[package]]` blocks of Cargo.lock whose name is exactly `name`.
fn lock_blocks(name: &str) -> Vec<String> {
    lock_blocks_in("Cargo.lock", name)
}

/// The `[[package]]` blocks named `name` in the lock file at `lock`, relative to the repo.
fn lock_blocks_in(lock: &str, name: &str) -> Vec<String> {
    let lock = std::fs::read_to_string(repo().join(lock)).unwrap();
    let line = format!("name = \"{name}\"");
    lock.split("[[package]]")
        .filter(|block| block.lines().any(|l| l.trim() == line))
        .map(str::to_owned)
        .collect()
}

#[test]
fn the_build_uses_the_vendored_gpui_pre_crates_0_3_16() {
    for name in ["gpui-pre-linux", "gpui-pre-windows"] {
        let blocks = lock_blocks(name);
        assert_eq!(blocks.len(), 1, "{name}: {blocks:?}");
        let block = &blocks[0];
        assert!(block.contains("version = \"0.3.16\""), "{block}");
        // A path package has no source line; a registry package names crates.io.
        assert!(
            !block.contains("source ="),
            "resolved from a registry: {block}"
        );
    }
}

// The pilot harness is its own workspace, so it needs the same patches or pilot builds break.
#[test]
fn the_pilot_harness_uses_the_vendored_gpui_pre_crates_too() {
    for name in ["gpui-pre-linux", "gpui-pre-windows"] {
        let blocks = lock_blocks_in("tools/tf2tools-pilot/Cargo.lock", name);
        assert_eq!(blocks.len(), 1, "{name}: {blocks:?}");
        assert!(
            !blocks[0].contains("source ="),
            "pilot resolves {name} from a registry: {}",
            blocks[0]
        );
    }
}

#[test]
fn gpui_pre_is_still_the_vendored_base() {
    for name in ["gpui-pre", "gpui-pre-wgpu"] {
        let blocks = lock_blocks(name);
        assert_eq!(blocks.len(), 1, "{name}: {blocks:?}");
        assert!(
            blocks[0].contains("version = \"0.3.16\""),
            "{name}: {}",
            blocks[0]
        );
    }
}

#[test]
fn the_vendored_copy_carries_the_opaque_start() {
    let vendor = repo().join("vendor/gpui-pre-linux");
    let manifest = std::fs::read_to_string(vendor.join("Cargo.toml")).unwrap();
    assert!(manifest.contains("version = \"0.3.16\""));
    let window = std::fs::read_to_string(vendor.join("src/linux/wayland/window.rs")).unwrap();
    assert!(
        window.contains("transparent: starts_transparent(surface_state.decoration().is_some()),")
    );
    assert!(vendor.join("README.md").is_file());
    assert!(vendor.join("LICENSE-APACHE").is_file());
}

// Upstream 0.3.16 takes the scheduler's locks in one order, so the vendored copy went;
// scheduler_lock_order.rs still races the registry crate.
#[test]
fn the_scheduler_comes_from_the_registry_with_the_lock_order_fix() {
    assert!(!repo().join("vendor/gpui-pre-scheduler").exists());
    for lock in ["Cargo.lock", "tools/tf2tools-pilot/Cargo.lock"] {
        let blocks = lock_blocks_in(lock, "gpui-pre-scheduler");
        assert_eq!(blocks.len(), 1, "{lock}: {blocks:?}");
        assert!(
            blocks[0].contains("version = \"0.3.16\""),
            "{lock}: {}",
            blocks[0]
        );
        assert!(
            blocks[0].contains("source = \"registry+"),
            "{lock}: {}",
            blocks[0]
        );
    }
}

// Both platform crates take the app's open-dialog file types; see each vendor README.
#[test]
fn the_vendored_platforms_carry_the_open_dialog_filters() {
    for (crate_dir, platform) in [
        ("gpui-pre-linux", "src/linux/platform.rs"),
        ("gpui-pre-windows", "src/platform.rs"),
    ] {
        let vendor = repo().join("vendor").join(crate_dir);
        let manifest = std::fs::read_to_string(vendor.join("Cargo.toml")).unwrap();
        assert!(manifest.contains("version = \"0.3.16\""), "{crate_dir}");
        let source = std::fs::read_to_string(vendor.join(platform)).unwrap();
        assert!(
            source.contains("let filters = take_next_open_filters();"),
            "{crate_dir}"
        );
        assert!(vendor.join("README.md").is_file(), "{crate_dir}");
        assert!(vendor.join("LICENSE-APACHE").is_file(), "{crate_dir}");
    }
}
