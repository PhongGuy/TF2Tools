//! Adding a HUD that is already unpacked: a folder of the player's, copied into the library.

use std::path::Path;

use walkdir::WalkDir;

use super::huds::find_hud_root;
use super::{
    HudEntry, Library, METADATA_DIR, Provenance, io_at, is_plain_name, live_link, walk_failure,
};
use crate::archive::{MAX_ENTRIES, MAX_UNPACKED_BYTES};
use crate::error::ImportError;
use crate::paths::LibraryKind;

impl Library {
    /// Copies the HUD in `folder` into the library as a local HUD, leaving `folder` as it is.
    /// The HUD is the shallowest folder with an `info.vdf`, as in `import_hud`, and takes a
    /// numbered name when its own is used. Fails with `NoHudInFolder` when there is none,
    /// `FolderTooLarge` past an unpack's caps, and `NotCopyable` when the HUD holds a link.
    /// `.tf2tools` is not copied.
    pub fn import_hud_folder(&self, folder: &Path) -> Result<HudEntry, ImportError> {
        // The folder may be one in tf/custom, so no install may swap it out meanwhile.
        let _swap = live_link::hud_swap_lock();
        let _copies = self.copies_write();
        let no_hud = || ImportError::NoHudInFolder {
            path: folder.to_path_buf(),
        };
        // A dropped link to a folder is read through, but the HUD keeps the name the player saw.
        let real = folder.canonicalize().map_err(io_at(folder))?;
        let root = find_hud_root(&real, MAX_ENTRIES)?.ok_or_else(no_hud)?;
        let name = if root == real {
            folder.file_name()
        } else {
            root.file_name()
        };
        let name = name
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| is_plain_name(n))
            .ok_or_else(no_hud)?;

        // A folder holding the library would be copied into itself without end.
        let library = self.dir.library_dir(LibraryKind::Huds);
        if library
            .ancestors()
            .any(|dir| dir.canonicalize().is_ok_and(|dir| dir == root))
        {
            return Err(ImportError::FolderTooLarge { path: root });
        }
        check_copyable(&root, MAX_ENTRIES, MAX_UNPACKED_BYTES)?;

        let (name, rename) = self.place_hud(&name, &Provenance::Local)?;
        self.add_hud_folder(&root, &name, Provenance::Local, rename)
    }
}

/// Fails when a copy of `root` would pass a cap or silently leave something out.
fn check_copyable(root: &Path, max_entries: u64, max_bytes: u64) -> Result<(), ImportError> {
    let too_large = || ImportError::FolderTooLarge {
        path: root.to_path_buf(),
    };
    let (mut entries, mut bytes) = (0u64, 0u64);
    let walk = WalkDir::new(root)
        .min_depth(1)
        .into_iter()
        .filter_entry(|e| e.file_name() != METADATA_DIR);
    for entry in walk {
        let entry = entry.map_err(|e| walk_failure(root, e))?;
        let kind = entry.file_type();
        if kind.is_file() {
            let meta = entry.metadata().map_err(|e| walk_failure(root, e))?;
            bytes = bytes.saturating_add(meta.len());
        } else if !kind.is_dir() {
            return Err(ImportError::NotCopyable {
                path: entry.into_path(),
            });
        }
        entries += 1;
        if entries > max_entries || bytes > max_bytes {
            return Err(too_large());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_search_and_the_copy_check_stop_at_the_entry_cap() {
        let t = tempfile::tempdir().unwrap();
        for file in ["info.vdf", "a.res", "b.res"] {
            std::fs::write(t.path().join(file), "x").unwrap();
        }
        assert!(find_hud_root(t.path(), 3).unwrap().is_some());
        check_copyable(t.path(), 3, 3).unwrap();
        for refused in [
            find_hud_root(t.path(), 2).map(drop),
            check_copyable(t.path(), 2, 3),
            check_copyable(t.path(), 3, 2),
        ] {
            assert!(matches!(refused, Err(ImportError::FolderTooLarge { .. })));
        }
    }
}
