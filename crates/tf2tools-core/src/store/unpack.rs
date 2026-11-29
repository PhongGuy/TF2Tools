//! Picking the sound and crosshair files out of a store download, and naming the library
//! entries they become; ported from v5's `sound_store.rs` and `crosshair_store.rs`.

use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use walkdir::WalkDir;

use super::download::io_at;
use crate::archive::{Budget, NestLimits, VPK_MAGIC, extract_archive_within, extract_nested};
use crate::error::{ArchiveError, DownloadError};
use crate::wav::to_tf2_wav;

/// How many WAV refusals a NoUsableFiles reason lists before "and N more".
const SHOWN_REFUSALS: usize = 3;

/// One sound download and every archive inside it unpack to at most this much, together.
const SOUND_UNPACK_BYTES: u64 = 512 * 1024 * 1024;
const SOUND_UNPACK_ENTRIES: u64 = 8_192;

/// The files a sound download imports, in member-key order: a bare VPK whole; else the VPKs
/// inside; else every WAV TF2 can play. Archives inside the download are opened too, up to
/// three levels down. `work` is an empty scratch directory to extract into.
pub(super) fn sound_files(saved: &Path, work: &Path) -> Result<Vec<PathBuf>, DownloadError> {
    if starts_with_vpk_magic(saved)? {
        return Ok(vec![saved.to_path_buf()]);
    }
    let mut budget = Budget::new(SOUND_UNPACK_BYTES, SOUND_UNPACK_ENTRIES);
    let tree = extract_nested(saved, work, &mut budget, NestLimits::default())?;
    // A broken inner archive costs only its own sounds, so the rest of the pack still imports.
    for skipped in &tree.skipped {
        tracing::warn!(
            archive = %skipped.key,
            reason = %skipped.reason,
            "skipping an inner archive that does not open"
        );
    }
    let files: Vec<PathBuf> = tree.files.into_iter().map(|f| f.path).collect();

    let vpks: Vec<PathBuf> = files
        .iter()
        .filter(|f| has_extension(f, "vpk"))
        .cloned()
        .collect();
    if !vpks.is_empty() {
        return Ok(vpks);
    }

    let mut wavs = Vec::new();
    let mut refusals = Vec::new();
    let mut compressed = false;
    for file in files {
        if has_extension(&file, "mp3") || has_extension(&file, "ogg") {
            compressed = true;
        } else if has_extension(&file, "wav") {
            let bytes = std::fs::read(&file).map_err(io_at(&file))?;
            // Import converts 44.1 kHz mono, so acceptance follows the converter.
            match to_tf2_wav(&bytes) {
                Ok(_) => wavs.push(file),
                Err(e) => refusals.push(format!("{}: {e}", display_name(&file))),
            }
        }
    }
    if !wavs.is_empty() {
        return Ok(wavs);
    }

    // v5's order: compressed audio explains a refusal better than a list of bad WAVs.
    let reason = if compressed {
        "this sound contains MP3/OGG files; TF2 needs 16-bit 44100 Hz stereo PCM WAV".to_owned()
    } else if !refusals.is_empty() {
        let mut reason = format!(
            "no WAV here is playable in TF2: {}",
            refusals[..refusals.len().min(SHOWN_REFUSALS)].join("; ")
        );
        if refusals.len() > SHOWN_REFUSALS {
            reason.push_str(&format!(", and {} more", refusals.len() - SHOWN_REFUSALS));
        }
        reason
    } else {
        "no WAV or VPK files in this download".to_owned()
    };
    Err(DownloadError::NoUsableFiles { reason })
}

/// The files a crosshair download imports, in path order: the VTFs outside any `scripts`
/// directory (VPKs inside opened first), else the PNGs. `work` is an empty scratch directory.
pub(super) fn crosshair_files(saved: &Path, work: &Path) -> Result<Vec<PathBuf>, DownloadError> {
    // The outer archive and every VPK inside it draw on one unpack budget.
    let mut budget = Budget::default();
    let root = extract_archive_within(saved, work, &mut budget)?;
    if root.is_dir() {
        open_inner_vpks(&root, &mut budget)?;
    }
    let files = files_under(&root)?;

    // Weapon scripts ship beside crosshairs; only the root-relative path is tested, so a
    // data dir that happens to sit under a `scripts` folder is not mistaken for one.
    let usable: Vec<&PathBuf> = files
        .iter()
        .filter(|f| {
            !f.strip_prefix(&root)
                .unwrap_or(f)
                .components()
                .any(|c| c == Component::Normal("scripts".as_ref()))
        })
        .collect();
    for ext in ["vtf", "png"] {
        let picked: Vec<PathBuf> = usable
            .iter()
            .filter(|f| has_extension(f, ext))
            .map(|f| (*f).clone())
            .collect();
        if !picked.is_empty() {
            return Ok(picked);
        }
    }
    Err(DownloadError::NoUsableFiles {
        reason: "no VTF or PNG crosshair files in this download".to_owned(),
    })
}

/// v5's names: one file takes the store item's name, several are "<store name> - <stem>",
/// and without a store row each is named after its file stem.
pub(super) fn entry_name(file: &Path, store_name: Option<&str>, several: bool) -> String {
    let stem = file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    match (store_name, several) {
        (Some(name), false) => name.to_owned(),
        (Some(name), true) => format!("{name} - {stem}"),
        (None, _) => stem,
    }
}

/// Extracts every VPK under `root` into a sibling `<stem>-vpk/` directory, charging `budget`.
/// A VPK past the budget fails the download; one that does not open is skipped with a
/// warning, as v5 skipped it. Either way its partial output is removed.
fn open_inner_vpks(root: &Path, budget: &mut Budget) -> Result<(), DownloadError> {
    for vpk in files_under(root)?
        .into_iter()
        .filter(|f| has_extension(f, "vpk"))
    {
        let stem = vpk.file_stem().unwrap_or_default().to_string_lossy();
        let dest = vpk.with_file_name(format!("{stem}-vpk"));
        match extract_archive_within(&vpk, &dest, budget) {
            Ok(_) => {}
            Err(e @ (ArchiveError::TooLarge { .. } | ArchiveError::TooManyEntries { .. })) => {
                let _ = std::fs::remove_dir_all(&dest);
                return Err(DownloadError::Archive(e));
            }
            Err(e) => {
                tracing::warn!(vpk = %vpk.display(), error = %e, "skipping a VPK that does not open");
                let _ = std::fs::remove_dir_all(&dest);
            }
        }
    }
    Ok(())
}

/// Every file at or under `root`, sorted by path so imports run in path order.
fn files_under(root: &Path) -> Result<Vec<PathBuf>, DownloadError> {
    let mut files = Vec::new();
    for entry in WalkDir::new(root).sort_by_file_name() {
        let entry = entry.map_err(|e| DownloadError::Io {
            path: e.path().unwrap_or(root).to_path_buf(),
            source: std::io::Error::other(e.to_string()),
        })?;
        if entry.file_type().is_file() {
            files.push(entry.into_path());
        }
    }
    Ok(files)
}

fn starts_with_vpk_magic(path: &Path) -> Result<bool, DownloadError> {
    let mut header = Vec::with_capacity(VPK_MAGIC.len());
    File::open(path)
        .and_then(|f| f.take(VPK_MAGIC.len() as u64).read_to_end(&mut header))
        .map_err(io_at(path))?;
    Ok(header == VPK_MAGIC)
}

fn has_extension(path: &Path, ext: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_archives::vpk_shared;

    #[test]
    fn inner_vpks_share_one_budget_and_a_refused_one_leaves_no_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::write(root.join("a.vpk"), vpk_shared(1, &[3u8; 40 * 1024])).unwrap();
        std::fs::write(root.join("b.vpk"), vpk_shared(1, &[4u8; 40 * 1024])).unwrap();
        let mut budget = Budget::new(64 * 1024, 100);
        let err = open_inner_vpks(root, &mut budget).unwrap_err();
        assert!(
            matches!(err, DownloadError::Archive(ArchiveError::TooLarge { .. })),
            "{err:?}"
        );
        assert!(root.join("a-vpk").join("d").join("f0.txt").exists());
        assert!(!root.join("b-vpk").exists());
    }

    use crate::test_archives::{rar_bytes, write_7z, zip_bytes};

    /// A 16-bit 44.1 kHz PCM WAV with `channels` channels and 441 silent frames.
    fn pcm_wav(channels: u16) -> Vec<u8> {
        let data = vec![0u8; 441 * 2 * usize::from(channels)];
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&channels.to_le_bytes());
        wav.extend_from_slice(&44_100u32.to_le_bytes());
        wav.extend_from_slice(&(44_100 * 2 * u32::from(channels)).to_le_bytes());
        wav.extend_from_slice(&(2 * channels).to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
        wav.extend(data);
        wav
    }

    /// Saves `bytes` as `name` in a fresh temp dir and runs `sound_files` on it.
    fn sounds_in(
        name: &str,
        bytes: &[u8],
    ) -> (tempfile::TempDir, Result<Vec<PathBuf>, DownloadError>) {
        let tmp = tempfile::tempdir().unwrap();
        let saved = tmp.path().join(name);
        std::fs::write(&saved, bytes).unwrap();
        let result = sound_files(&saved, &tmp.path().join("work"));
        (tmp, result)
    }

    #[test]
    fn a_wav_zipped_inside_a_zip_is_a_sound_file() {
        let inner = zip_bytes(&[("hit.wav", &pcm_wav(2)[..])]);
        let (_tmp, result) = sounds_in("download.zip", &zip_bytes(&[("inner.zip", &inner[..])]));
        let files = result.unwrap();
        assert_eq!(files.len(), 1, "{files:?}");
        assert_eq!(files[0].file_name().unwrap(), "hit.wav");
    }

    #[test]
    fn a_pack_of_inner_archives_with_one_wav_name_yields_one_file_each() {
        let tmp = tempfile::tempdir().unwrap();
        let rar = rar_bytes(
            rars::ArchiveVersion::Rar50,
            &[("hitsound.wav", &pcm_wav(2)[..])],
        );
        let zip = zip_bytes(&[("hitsound.wav", &pcm_wav(1)[..])]);
        let inner_7z = tmp.path().join("c.7z");
        write_7z(&inner_7z, &[("hitsound.wav", &pcm_wav(2)[..])]);
        let seven = std::fs::read(&inner_7z).unwrap();
        let outer = tmp.path().join("pack.7z");
        write_7z(
            &outer,
            &[
                ("a.rar", &rar[..]),
                ("b.zip", &zip[..]),
                ("c.7z", &seven[..]),
            ],
        );
        let (_tmp2, result) = sounds_in("pack.7z", &std::fs::read(&outer).unwrap());
        let files = result.unwrap();
        assert_eq!(files.len(), 3, "{files:?}");
        assert!(
            files
                .iter()
                .all(|f| f.file_name().unwrap() == "hitsound.wav")
        );
        let distinct: std::collections::BTreeSet<_> = files.iter().collect();
        assert_eq!(distinct.len(), 3);
    }

    #[test]
    fn a_sound_unpack_allows_8192_entries() {
        let names: Vec<String> = (0..8_193).map(|i| format!("e{i}.txt")).collect();
        let entries: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b""[..])).collect();
        let (_tmp, result) = sounds_in("many.zip", &zip_bytes(&entries));
        let err = result.unwrap_err();
        assert!(
            matches!(
                err,
                DownloadError::Archive(ArchiveError::TooManyEntries { limit: 8_192, .. })
            ),
            "{err:?}"
        );
    }
}
