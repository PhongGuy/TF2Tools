//! Adding a HUD from an unpacked folder: found like in an archive, copied, never changed.

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};

use common::packed::library_names;
use common::{LibraryEnv, library_env, tree, write_file};
use tf2tools_core::{ImportError, LibraryKind, Provenance};

const FILES: [&str; 2] = ["info.vdf", "resource/ui/hudlayout.res"];

/// A HUD's files written straight into `root`.
fn hud_at(root: &Path) -> PathBuf {
    write_file(&root.join("info.vdf"), b"x");
    write_file(&root.join("resource/ui/hudlayout.res"), b"layout");
    root.to_path_buf()
}

fn downloads(env: &LibraryEnv) -> PathBuf {
    env.tmp.path().join("downloads")
}

/// Every file under `root` with its bytes and time, to show that nothing touched it.
fn snapshot(root: &Path) -> Vec<(String, Vec<u8>, std::time::SystemTime)> {
    let read = |rel: String| {
        let path = root.join(&rel);
        let time = fs::metadata(&path).unwrap().modified().unwrap();
        (rel, fs::read(&path).unwrap(), time)
    };
    tree(root).into_iter().map(read).collect()
}

/// The library has no HUD: no row, and nothing left in its HUD or scratch folders.
fn assert_nothing_added(env: &LibraryEnv) {
    let huds = env.lib.list_huds().unwrap();
    assert!(huds.is_empty(), "{huds:?}");
    for dir in [env.dir.library_dir(LibraryKind::Huds), env.dir.tmp_dir()] {
        let left = fs::read_dir(&dir).map_or(0, Iterator::count);
        assert_eq!(left, 0, "{}", dir.display());
    }
}

#[test]
fn a_hud_folder_is_copied_under_its_own_name() {
    let env = library_env();
    let folder = hud_at(&downloads(&env).join("rayshud-1.2"));
    let before = snapshot(&folder);
    let hud = env.lib.import_hud_folder(&folder).unwrap();
    assert_eq!(hud.folder_name(), "rayshud-1.2");
    assert_eq!(hud.name(), "rayshud-1.2");
    assert_eq!(*hud.provenance(), Provenance::Local);
    assert_eq!(library_names(&env, &hud), FILES);
    assert_eq!(snapshot(&folder), before);
}

#[test]
fn a_hud_one_level_down_takes_the_inner_folders_name() {
    let env = library_env();
    let outer = downloads(&env).join("rayshud-download");
    hud_at(&outer.join("rayshud"));
    write_file(&outer.join("readme.txt"), b"read me");
    let hud = env.lib.import_hud_folder(&outer).unwrap();
    assert_eq!(hud.folder_name(), "rayshud");
    assert_eq!(library_names(&env, &hud), FILES);
}

#[test]
fn a_folder_without_a_hud_is_refused() {
    let env = library_env();
    let folder = downloads(&env).join("holiday");
    write_file(&folder.join("photo.txt"), b"x");
    let err = env.lib.import_hud_folder(&folder).unwrap_err();
    assert!(
        matches!(&err, ImportError::NoHudInFolder { path } if *path == folder),
        "{err:?}"
    );
    assert_nothing_added(&env);
}

#[test]
fn adding_the_same_folder_twice_keeps_both() {
    let env = library_env();
    let folder = hud_at(&downloads(&env).join("rayshud"));
    env.lib.import_hud_folder(&folder).unwrap();
    let second = env.lib.import_hud_folder(&folder).unwrap();
    assert_eq!(second.folder_name(), "rayshud-2");
    assert_eq!(second.name(), "rayshud (2)");
}

#[test]
fn a_folder_inside_tf_custom_is_added_and_stays_there() {
    let env = library_env();
    let folder = hud_at(&env.tf2.custom_dir().join("rayshud"));
    let before = snapshot(&folder);
    env.lib.import_hud_folder(&folder).unwrap();
    assert_eq!(snapshot(&folder), before);
    // The library can put it back now, so installing another HUD no longer has to ask.
    assert!(env.lib.external_huds(&env.tf2).unwrap().is_empty());
}

// A sparse file: over the cap by its length, with almost nothing on the disk.
#[test]
fn a_folder_past_the_size_cap_is_refused_before_anything_is_copied() {
    let env = library_env();
    let folder = hud_at(&downloads(&env).join("rayshud"));
    let big = fs::File::create(folder.join("big.vpk")).unwrap();
    big.set_len(2 * 1024 * 1024 * 1024 + 1).unwrap();
    let err = env.lib.import_hud_folder(&folder).unwrap_err();
    assert!(matches!(err, ImportError::FolderTooLarge { .. }), "{err:?}");
    assert_nothing_added(&env);
}

// Copying a folder into itself would never end.
#[test]
fn a_folder_that_holds_the_library_is_refused() {
    let env = library_env();
    hud_at(env.tmp.path());
    let err = env.lib.import_hud_folder(env.tmp.path()).unwrap_err();
    assert!(matches!(err, ImportError::FolderTooLarge { .. }), "{err:?}");
    assert_nothing_added(&env);
}

#[cfg(unix)]
#[test]
fn a_hud_holding_a_link_is_refused_by_the_links_path() {
    let env = library_env();
    let folder = hud_at(&downloads(&env).join("rayshud"));
    let secret = write_file(&env.tmp.path().join("secret.txt"), b"no");
    let link = folder.join("link.res");
    std::os::unix::fs::symlink(&secret, &link).unwrap();
    let err = env.lib.import_hud_folder(&folder).unwrap_err();
    assert!(
        matches!(&err, ImportError::NotCopyable { path } if path.ends_with("link.res")),
        "{err:?}"
    );
    assert_nothing_added(&env);
}

#[cfg(unix)]
#[test]
fn a_dropped_link_to_a_hud_folder_adds_the_hud_under_the_links_name() {
    let env = library_env();
    let folder = hud_at(&downloads(&env).join("v3"));
    let link = env.tmp.path().join("rayshud");
    std::os::unix::fs::symlink(&folder, &link).unwrap();
    let hud = env.lib.import_hud_folder(&link).unwrap();
    assert_eq!(hud.folder_name(), "rayshud");
    assert_eq!(library_names(&env, &hud), FILES);
}

// A file that cannot be read stands in for one deleted while the copy runs.
#[cfg(unix)]
#[test]
fn a_file_lost_during_the_copy_leaves_nothing_behind() {
    use std::os::unix::fs::PermissionsExt as _;
    let env = library_env();
    let folder = hud_at(&downloads(&env).join("rayshud"));
    let lost = folder.join("resource/ui/hudlayout.res");
    fs::set_permissions(&lost, fs::Permissions::from_mode(0o000)).unwrap();
    let err = env.lib.import_hud_folder(&folder).unwrap_err();
    assert!(matches!(err, ImportError::Io { .. }), "{err:?}");
    assert_nothing_added(&env);
}

#[test]
fn a_folder_that_is_gone_fails_and_adds_nothing() {
    let env = library_env();
    let err = env.lib.import_hud_folder(&downloads(&env).join("gone"));
    assert!(matches!(err, Err(ImportError::Io { .. })), "{err:?}");
    assert_nothing_added(&env);
}
