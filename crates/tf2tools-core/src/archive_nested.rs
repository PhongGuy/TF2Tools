//! Nested extraction: archives found inside a downloaded archive are opened in turn, each
//! into a fresh sibling directory, so a pack of zipped sounds reads as one tree of files.

use std::fs;
use std::path::{Path, PathBuf};

use super::{Budget, extract_archive_within, is_nestable, sniff};
use crate::error::ArchiveError;

/// How far down one unpack follows archives inside archives.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NestLimits {
    /// Inner archive levels opened; the downloaded archive itself is level 0.
    pub(crate) max_depth: u32,
    /// Inner archives one unpack may find.
    pub(crate) max_archives: u32,
}

impl Default for NestLimits {
    fn default() -> Self {
        Self {
            max_depth: 3,
            max_archives: 256,
        }
    }
}

/// Every plain file one unpack produced, and the inner archives it could not open.
#[derive(Debug, Default)]
pub(crate) struct NestedTree {
    /// Sorted by key.
    pub(crate) files: Vec<NestedFile>,
    pub(crate) skipped: Vec<SkippedArchive>,
}

/// One extracted file: where it is on disk, and its `/`-joined path through the archives.
#[derive(Debug)]
pub(crate) struct NestedFile {
    pub(crate) path: PathBuf,
    pub(crate) key: String,
}

/// An inner archive that was deleted unopened, and why.
#[derive(Debug)]
pub(crate) struct SkippedArchive {
    pub(crate) key: String,
    pub(crate) reason: String,
}

/// Unpacks `archive` into `dest`, then opens every zip, 7z or RAR found inside it (by magic
/// bytes) up to `limits.max_depth` levels down, all drawing on `budget`; finding more than
/// `limits.max_archives` inner archives fails with `TooManyArchives`. An inner archive
/// that is corrupt, encrypted or holds an unsafe path is skipped and reported; any other
/// error fails the whole unpack and can leave `dest` partly written.
pub(crate) fn extract_nested(
    archive: &Path,
    dest: &Path,
    budget: &mut Budget,
    limits: NestLimits,
) -> Result<NestedTree, ArchiveError> {
    if extract_archive_within(archive, dest, budget)? == archive {
        let key = archive
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let files = vec![NestedFile {
            path: archive.to_path_buf(),
            key,
        }];
        return Ok(NestedTree {
            files,
            skipped: Vec::new(),
        });
    }

    // Each queued directory is listed in full before any of its inner archives is opened,
    // so the `n<k>` directories they land in are walked once, from the queue.
    let mut tree = NestedTree::default();
    let mut queue = vec![(dest.to_path_buf(), String::new(), 0u32)];
    let mut counter = 0u32;
    let mut found = 0u32;
    while let Some((dir, prefix, level)) = queue.pop() {
        for path in files_under(&dir)? {
            let relative = path.strip_prefix(&dir).unwrap_or(&path);
            let key = format!("{prefix}{}", slash_joined(relative));
            if !is_nestable(&sniff(&path)?) {
                tree.files.push(NestedFile { path, key });
                continue;
            }
            // Skipped and too-deep archives count too, so a flood of junk archives still stops.
            found += 1;
            if found > limits.max_archives {
                return Err(ArchiveError::TooManyArchives {
                    path: archive.to_path_buf(),
                    limit: u64::from(limits.max_archives),
                });
            }
            let inner_level = level + 1;
            let opened = if inner_level > limits.max_depth {
                Err(format!(
                    "nested deeper than {} archive levels",
                    limits.max_depth
                ))
            } else {
                open_inner(&path, budget, &mut counter)?
            };
            remove_file(&path)?;
            match opened {
                Ok(inner_dir) => queue.push((inner_dir, format!("{key}/"), inner_level)),
                Err(reason) => tree.skipped.push(SkippedArchive { key, reason }),
            }
        }
    }
    tree.files.sort_by(|a, b| a.key.cmp(&b.key));
    tree.skipped.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(tree)
}

/// Extracts an inner archive into a fresh `n<k>` beside it. A corrupt, encrypted or unsafe
/// one is an `Err(reason)` with its partial directory removed; anything else is fatal.
fn open_inner(
    inner: &Path,
    budget: &mut Budget,
    counter: &mut u32,
) -> Result<Result<PathBuf, String>, ArchiveError> {
    let parent = inner.parent().unwrap_or(Path::new(""));
    let target = loop {
        let candidate = parent.join(format!("n{counter}"));
        *counter += 1;
        if fs::symlink_metadata(&candidate).is_err() {
            break candidate;
        }
    };
    // A skip's reason leaves out the scratch path: the skip's key already names the archive,
    // and the path is local and of any length.
    let reason = match extract_archive_within(inner, &target, budget) {
        Ok(_) => return Ok(Ok(target)),
        Err(ArchiveError::Malformed { message, .. }) => {
            format!("not a readable archive: {message}")
        }
        Err(ArchiveError::Encrypted { .. }) => "password-protected".to_owned(),
        Err(ArchiveError::UnsafePath { entry, .. }) => {
            format!("contains an entry outside the destination: {entry}")
        }
        Err(error) => return Err(error),
    };
    if target.exists() {
        fs::remove_dir_all(&target).map_err(|source| ArchiveError::Io {
            path: target.clone(),
            source,
        })?;
    }
    Ok(Err(reason))
}

/// Every regular file under `dir`, in walk order.
fn files_under(dir: &Path) -> Result<Vec<PathBuf>, ArchiveError> {
    let mut files = Vec::new();
    for entry in walkdir::WalkDir::new(dir).sort_by_file_name() {
        let entry = entry.map_err(|e| ArchiveError::Io {
            path: dir.to_path_buf(),
            source: e.into(),
        })?;
        if entry.file_type().is_file() {
            files.push(entry.into_path());
        }
    }
    Ok(files)
}

fn slash_joined(relative: &Path) -> String {
    relative
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn remove_file(path: &Path) -> Result<(), ArchiveError> {
    fs::remove_file(path).map_err(|source| ArchiveError::Io {
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(test)]
#[path = "archive_nested_tests.rs"]
mod tests;
