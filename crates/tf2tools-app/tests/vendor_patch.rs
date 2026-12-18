//! The build must use the vendored gpui_platform_linux and gpui_platform_windows; a gpui-kit bump
//! that moves gpui past 0.3.0 fails here until both are re-synced.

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

/// Every package name in the lock file at `lock` that starts with `prefix`.
fn lock_names_with_prefix(lock: &str, prefix: &str) -> Vec<String> {
    let lock = std::fs::read_to_string(repo().join(lock)).unwrap();
    let mut names: Vec<String> = lock
        .lines()
        .filter_map(|l| l.trim().strip_prefix("name = \""))
        .filter_map(|l| l.strip_suffix('"'))
        .filter(|name| name.starts_with(prefix))
        .map(str::to_owned)
        .collect();
    names.sort();
    names.dedup();
    names
}

#[test]
fn the_build_uses_the_vendored_platform_crates_0_3_0() {
    for name in ["gpui_platform_linux", "gpui_platform_windows"] {
        let blocks = lock_blocks(name);
        assert_eq!(blocks.len(), 1, "{name}: {blocks:?}");
        let block = &blocks[0];
        assert!(block.contains("version = \"0.3.0\""), "{block}");
        // A path package has no source line; a registry package names crates.io.
        assert!(
            !block.contains("source ="),
            "resolved from a registry: {block}"
        );
    }
}

#[test]
fn official_gpui_is_the_vendored_base() {
    for name in ["gpui", "gpui_renderer_wgpu"] {
        let blocks = lock_blocks(name);
        assert_eq!(blocks.len(), 1, "{name}: {blocks:?}");
        assert!(
            blocks[0].contains("version = \"0.3.0\""),
            "{name}: {}",
            blocks[0]
        );
    }
}

// The kit trio still names the fork's macro crate; nothing else of the fork may come back.
#[test]
fn the_only_fork_crate_left_is_the_kit_macro_crate() {
    assert_eq!(
        lock_names_with_prefix("Cargo.lock", "gpui-pre"),
        ["gpui-pre-macros"]
    );
    assert!(!repo().join("vendor/gpui-pre-linux").exists());
    assert!(!repo().join("vendor/gpui-pre-windows").exists());
}

#[test]
fn the_vendored_copy_carries_the_opaque_start() {
    let vendor = repo().join("vendor/gpui_platform_linux");
    let manifest = std::fs::read_to_string(vendor.join("Cargo.toml")).unwrap();
    assert!(manifest.contains("version = \"0.3.0\""));
    let window = std::fs::read_to_string(vendor.join("src/linux/wayland/window.rs")).unwrap();
    assert!(
        window.contains("transparent: starts_transparent(surface_state.decoration().is_some()),")
    );
    assert!(vendor.join("README.md").is_file());
    assert!(vendor.join("LICENSE-APACHE").is_file());
}

// Upstream takes the scheduler's locks in one order, so no vendored copy;
// scheduler_lock_order.rs still races the registry crate.
#[test]
fn the_scheduler_comes_from_the_registry_with_the_lock_order_fix() {
    assert!(!repo().join("vendor/gpui_scheduler").exists());
    let blocks = lock_blocks("gpui_scheduler");
    assert_eq!(blocks.len(), 1, "{blocks:?}");
    assert!(blocks[0].contains("version = \"0.3.0\""), "{}", blocks[0]);
    assert!(blocks[0].contains("source = \"registry+"), "{}", blocks[0]);
}

// Both platform crates take the app's open-dialog file types; see each vendor README.
#[test]
fn the_vendored_platforms_carry_the_open_dialog_filters() {
    for (crate_dir, platform) in [
        ("gpui_platform_linux", "src/linux/platform.rs"),
        ("gpui_platform_windows", "src/platform.rs"),
    ] {
        let vendor = repo().join("vendor").join(crate_dir);
        let manifest = std::fs::read_to_string(vendor.join("Cargo.toml")).unwrap();
        assert!(manifest.contains("version = \"0.3.0\""), "{crate_dir}");
        let source = std::fs::read_to_string(vendor.join(platform)).unwrap();
        assert!(
            source.contains("let filters = take_next_open_filters();"),
            "{crate_dir}"
        );
        assert!(vendor.join("README.md").is_file(), "{crate_dir}");
        assert!(vendor.join("LICENSE-APACHE").is_file(), "{crate_dir}");
    }
}

// The pilot harness is its own workspace, so it needs the same patches or pilot builds break.
#[test]
fn the_pilot_harness_uses_the_vendored_platform_crates_too() {
    let lock = "tools/tf2tools-pilot/Cargo.lock";
    for name in ["gpui_platform_linux", "gpui_platform_windows"] {
        let blocks = lock_blocks_in(lock, name);
        assert_eq!(blocks.len(), 1, "{name}: {blocks:?}");
        assert!(
            !blocks[0].contains("source ="),
            "pilot resolves {name} from a registry: {}",
            blocks[0]
        );
    }
    assert_eq!(
        lock_names_with_prefix(lock, "gpui-pre"),
        ["gpui-pre-macros"]
    );
    let scheduler = lock_blocks_in(lock, "gpui_scheduler");
    assert_eq!(scheduler.len(), 1, "{scheduler:?}");
    assert!(
        scheduler[0].contains("source = \"registry+"),
        "{}",
        scheduler[0]
    );
}
