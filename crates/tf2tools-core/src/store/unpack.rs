//! Picking the sound and crosshair files out of a store download, and naming the library
//! entries they become; ported from v5's `sound_store.rs` and `crosshair_store.rs`.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use walkdir::WalkDir;

use super::download::io_at;
use crate::archive::{
    Budget, NestLimits, NestedFile, VPK_MAGIC, extract_archive_within, extract_nested,
};
use crate::error::{ArchiveError, DownloadError};
use crate::wav::to_tf2_wav;

/// How many WAV refusals a NoUsableFiles reason lists before "and N more".
const SHOWN_REFUSALS: usize = 3;

/// One sound download and every archive inside it unpack to at most this much, together.
const SOUND_UNPACK_BYTES: u64 = 512 * 1024 * 1024;
const SOUND_UNPACK_ENTRIES: u64 = 8_192;

/// One file a sound download imports: where it is, its member key through the archives,
/// and the short label that tells it apart from its siblings.
#[derive(Debug)]
pub(super) struct SoundMember {
    pub(super) path: PathBuf,
    #[cfg_attr(not(test), expect(dead_code, reason = "download reads it next"))]
    pub(super) key: String,
    #[cfg_attr(not(test), expect(dead_code, reason = "download reads it next"))]
    pub(super) label: String,
}

/// The files a sound download imports, in member-key order: a bare VPK whole; else the VPKs
/// inside; else every WAV TF2 can play. Archives inside the download are opened too, up to
/// three levels down. Labels are drawn over every VPK, or every WAV playable or not, so a
/// member's label does not depend on its siblings. `work` is an empty scratch directory.
pub(super) fn sound_files(saved: &Path, work: &Path) -> Result<Vec<SoundMember>, DownloadError> {
    if starts_with_vpk_magic(saved)? {
        let key = display_name(saved);
        let label = member_labels(&[key.as_str()]).remove(0);
        return Ok(vec![SoundMember {
            path: saved.to_path_buf(),
            key,
            label,
        }]);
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

    let (vpks, others): (Vec<NestedFile>, Vec<NestedFile>) = tree
        .files
        .into_iter()
        .partition(|f| has_extension(&f.path, "vpk"));
    if !vpks.is_empty() {
        return Ok(labelled(vpks).collect());
    }

    let compressed = others
        .iter()
        .any(|f| has_extension(&f.path, "mp3") || has_extension(&f.path, "ogg"));
    let candidates: Vec<NestedFile> = others
        .into_iter()
        .filter(|f| has_extension(&f.path, "wav"))
        .collect();
    let mut wavs = Vec::new();
    let mut refusals = Vec::new();
    for member in labelled(candidates) {
        let bytes = std::fs::read(&member.path).map_err(io_at(&member.path))?;
        // Import converts 44.1 kHz mono, so acceptance follows the converter.
        match to_tf2_wav(&bytes) {
            Ok(_) => wavs.push(member),
            Err(e) => refusals.push(format!("{}: {e}", display_name(&member.path))),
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

/// Pairs each file with its label among `files`, keeping their order.
fn labelled(files: Vec<NestedFile>) -> impl Iterator<Item = SoundMember> {
    let keys: Vec<&str> = files.iter().map(|f| f.key.as_str()).collect();
    let labels = member_labels(&keys);
    files.into_iter().zip(labels).map(|(f, label)| SoundMember {
        path: f.path,
        key: f.key,
        label,
    })
}

/// A short label for each member key, in input order. Each starts as its file stem; while
/// labels collide or are empty, the members involved climb one level: the stems of more and
/// more enclosing archives or folders, then every stem, then every part as written.
pub(super) fn member_labels(keys: &[&str]) -> Vec<String> {
    let parts: Vec<Vec<&str>> = keys.iter().map(|k| k.split('/').collect()).collect();
    let max_parts = parts.iter().map(Vec::len).max().unwrap_or(0);
    let mut levels = vec![0usize; keys.len()];
    let mut labels: Vec<String> = parts.iter().map(|p| label_at(p, 0)).collect();
    for _ in 0..keys.len() * (max_parts + 2) {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for label in &labels {
            *counts.entry(label.as_str()).or_default() += 1;
        }
        let mut moved = false;
        for i in 0..keys.len() {
            let shared = counts[labels[i].as_str()] > 1;
            if (shared || labels[i].is_empty()) && levels[i] <= parts[i].len() {
                levels[i] += 1;
                moved = true;
            }
        }
        if !moved {
            break;
        }
        labels = parts
            .iter()
            .zip(&levels)
            .map(|(p, &level)| label_at(p, level))
            .collect();
    }
    labels
}

/// The label of a key split into `parts` at `level`, as the Contract numbers the levels.
fn label_at(parts: &[&str], level: usize) -> String {
    let n = parts.len();
    let stem = |p: &&str| {
        Path::new(p)
            .file_stem()
            .map_or_else(|| (*p).to_owned(), |s| s.to_string_lossy().into_owned())
    };
    let stems = |range: &[&str]| range.iter().map(stem).collect::<Vec<_>>().join(" - ");
    match level {
        0 => stem(&parts[n - 1]),
        j if j < n => stems(&parts[n - 1 - j..n - 1]),
        j if j == n => stems(parts),
        _ => parts.join(" - "),
    }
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
    ) -> (tempfile::TempDir, Result<Vec<SoundMember>, DownloadError>) {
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
        assert_eq!(files[0].path.file_name().unwrap(), "hit.wav");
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
                .all(|f| f.path.file_name().unwrap() == "hitsound.wav")
        );
        let distinct: std::collections::BTreeSet<_> = files.iter().map(|f| &f.path).collect();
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

    fn labels(keys: &[&str]) -> Vec<String> {
        member_labels(keys)
    }

    #[test]
    fn unique_wav_stems_are_their_own_labels() {
        assert_eq!(labels(&["pack/a.wav", "pack/b.wav"]), ["a", "b"]);
    }

    #[test]
    fn identical_wav_stems_fall_back_to_their_archive_stem() {
        let keys = [
            "ITS OVER(jerma).7z/hitsound.wav",
            "Bonk.rar/hitsound.wav",
            "quack.zip/sub/hitsound.wav",
        ];
        assert_eq!(labels(&keys), ["ITS OVER(jerma)", "Bonk", "sub"]);
    }

    #[test]
    fn only_colliding_members_change_level() {
        assert_eq!(
            labels(&["x/hit.wav", "y/hit.wav", "y/kill.wav"]),
            ["x", "y", "kill"]
        );
    }

    #[test]
    fn still_ambiguous_archive_stems_join_their_ancestors() {
        assert_eq!(
            labels(&["A/x.rar/hit.wav", "B/x.zip/hit.wav"]),
            ["A - x", "B - x"]
        );
    }

    #[test]
    fn same_stem_archives_fall_back_to_their_written_names() {
        assert_eq!(
            labels(&["x.rar/hit.wav", "x.zip/hit.wav"]),
            ["x.rar - hit.wav", "x.zip - hit.wav"]
        );
    }

    #[test]
    fn a_single_member_is_labelled_by_its_stem() {
        assert_eq!(labels(&["hit.wav"]), ["hit"]);
    }

    #[test]
    fn a_pack_shaped_like_gamebanana_24579_gets_a_label_per_archive() {
        let names: Vec<String> = (0..14)
            .map(|i| {
                let ext = ["rar", "zip", "7z"][i % 3];
                format!("Sound {i} (by someone).{ext}/hitsound.wav")
            })
            .collect();
        let keys: Vec<&str> = names.iter().map(String::as_str).collect();
        let got = labels(&keys);
        let want: Vec<String> = (0..14).map(|i| format!("Sound {i} (by someone)")).collect();
        assert_eq!(got, want);
    }

    #[test]
    fn sound_files_carry_keys_and_labels_from_every_wav_candidate() {
        // outer zip: a.zip/hitsound.wav (stereo), b.zip/hitsound.wav (stereo),
        // c.zip/hitsound.wav (8-bit or 22.05 kHz, refused). Only a and b come back,
        // with keys "a.zip/hitsound.wav", "b.zip/hitsound.wav" and labels "a", "b".
        let good = pcm_wav(2);
        let mut bad = pcm_wav(2);
        bad[24..28].copy_from_slice(&22_050u32.to_le_bytes()); // 22.05 kHz stereo: refused
        let outer = zip_bytes(&[
            ("a.zip", &zip_bytes(&[("hitsound.wav", &good[..])])[..]),
            ("b.zip", &zip_bytes(&[("hitsound.wav", &good[..])])[..]),
            ("c.zip", &zip_bytes(&[("hitsound.wav", &bad[..])])[..]),
        ]);
        let (_tmp, result) = sounds_in("pack.zip", &outer);
        let got: Vec<(String, String)> = result
            .unwrap()
            .into_iter()
            .map(|m| (m.key, m.label))
            .collect();
        assert_eq!(
            got,
            [
                ("a.zip/hitsound.wav".to_owned(), "a".to_owned()),
                ("b.zip/hitsound.wav".to_owned(), "b".to_owned()),
            ]
        );
    }

    #[test]
    fn a_refused_wav_still_shapes_its_siblings_labels() {
        let good = pcm_wav(2);
        let mut bad = pcm_wav(2);
        bad[24..28].copy_from_slice(&22_050u32.to_le_bytes()); // 22.05 kHz stereo: refused
        let outer = zip_bytes(&[
            ("a.zip", &zip_bytes(&[("hitsound.wav", &good[..])])[..]),
            ("b.zip", &zip_bytes(&[("hitsound.wav", &bad[..])])[..]),
        ]);
        let (_tmp, result) = sounds_in("pack.zip", &outer);
        let got: Vec<(String, String)> = result
            .unwrap()
            .into_iter()
            .map(|m| (m.key, m.label))
            .collect();
        assert_eq!(got, [("a.zip/hitsound.wav".to_owned(), "a".to_owned())]);
    }
}
