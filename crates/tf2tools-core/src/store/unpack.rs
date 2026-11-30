//! Picking the sound and crosshair files out of a store download, and naming the library
//! entries they become; ported from v5's `sound_store.rs` and `crosshair_store.rs`.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use walkdir::WalkDir;

use super::download::io_at;
use super::pack::{MemberRefusal, MemberVerdict};
use crate::archive::{
    Budget, NestLimits, NestedFile, SkippedArchive, VPK_MAGIC, extract_archive_within,
    extract_nested,
};
use crate::error::{ArchiveError, DownloadError, WavError};
use crate::wav::{check_convertible, inspect_wav};

/// How many WAV refusals a NoUsableFiles reason lists before "and N more".
const SHOWN_REFUSALS: usize = 3;

/// One sound download and every archive inside it unpack to at most this much, together.
const SOUND_UNPACK_BYTES: u64 = 512 * 1024 * 1024;
const SOUND_UNPACK_ENTRIES: u64 = 8_192;

/// One sound member of a download: where it is, its member key through the archives, the
/// short label that tells it apart from its siblings, its length on disk, and what import
/// would make of it.
#[derive(Debug)]
pub(super) struct ListedMember {
    pub(super) path: PathBuf,
    pub(super) key: String,
    pub(super) label: String,
    pub(super) size: u64,
    pub(super) verdict: MemberVerdict,
    /// A VPK, which holds sounds rather than being one.
    pub(super) vpk: bool,
}

/// Every sound member of a download, and the inner archives that did not open.
#[derive(Debug)]
pub(super) struct SoundListing {
    pub(super) members: Vec<ListedMember>,
    pub(super) skipped: Vec<SkippedArchive>,
}

/// Every sound member of a download in member-key order, each with its verdict: a bare VPK
/// whole; else the VPKs inside; else every WAV, MP3 and OGG. Archives inside the download are
/// opened too, up to three levels down. Labels are drawn over every VPK, or every WAV, with
/// MP3/OGG labelled apart, so a WAV's label never depends on which siblings are usable.
/// `work` is an empty scratch directory.
pub(super) fn sound_members(saved: &Path, work: &Path) -> Result<SoundListing, DownloadError> {
    if starts_with_vpk_magic(saved)? {
        let key = display_name(saved);
        let label = member_labels(&[key.as_str()]).remove(0);
        let member = ListedMember {
            path: saved.to_path_buf(),
            key,
            label,
            size: file_size(saved)?,
            verdict: MemberVerdict::Ready,
            vpk: true,
        };
        return Ok(SoundListing {
            members: vec![member],
            skipped: Vec::new(),
        });
    }
    let mut budget = Budget::new(SOUND_UNPACK_BYTES, SOUND_UNPACK_ENTRIES);
    let tree = extract_nested(saved, work, &mut budget, NestLimits::default())?;

    let (vpks, others): (Vec<NestedFile>, Vec<NestedFile>) = tree
        .files
        .into_iter()
        .partition(|f| has_extension(&f.path, "vpk"));
    let mut members: Vec<ListedMember> = if vpks.is_empty() {
        let (wavs, rest): (Vec<NestedFile>, Vec<NestedFile>) = others
            .into_iter()
            .partition(|f| has_extension(&f.path, "wav"));
        let compressed: Vec<NestedFile> = rest
            .into_iter()
            .filter(|f| has_extension(&f.path, "mp3") || has_extension(&f.path, "ogg"))
            .collect();
        let mut members = Vec::new();
        for (file, label) in labelled(wavs) {
            let bytes = std::fs::read(&file.path).map_err(io_at(&file.path))?;
            // Import converts whatever passes the converter's checks, so the verdict follows
            // those checks without paying for the conversion itself.
            let verdict = if inspect_wav(&bytes).is_ok() {
                MemberVerdict::Ready
            } else {
                match check_convertible(&bytes) {
                    Ok(()) => MemberVerdict::Converted,
                    Err(WavError::Unsupported { found }) => {
                        MemberVerdict::Refused(MemberRefusal::Unsupported { found })
                    }
                    Err(WavError::Malformed { message }) => {
                        MemberVerdict::Refused(MemberRefusal::Malformed { message })
                    }
                    Err(WavError::TooLong { max_seconds }) => {
                        MemberVerdict::Refused(MemberRefusal::TooLong { max_seconds })
                    }
                }
            };
            members.push(listed(file, label, verdict)?);
        }
        let refused = MemberVerdict::Refused(MemberRefusal::Compressed);
        for (file, label) in labelled(compressed) {
            members.push(listed(file, label, refused.clone())?);
        }
        members
    } else {
        labelled(vpks)
            .map(|(file, label)| listed(file, label, MemberVerdict::Ready))
            .collect::<Result<_, _>>()?
    };
    members.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(SoundListing {
        members,
        skipped: tree.skipped,
    })
}

/// The files a sound download imports: the usable members of `sound_members`, in its order.
/// With none usable it fails with v5's reason for the refusal.
pub(super) fn sound_files(saved: &Path, work: &Path) -> Result<Vec<ListedMember>, DownloadError> {
    let listing = sound_members(saved, work)?;
    // A broken inner archive costs only its own sounds, so the rest of the pack still imports.
    for skipped in &listing.skipped {
        tracing::warn!(
            archive = %skipped.key,
            reason = %skipped.reason,
            "skipping an inner archive that does not open"
        );
    }
    if !listing.members.iter().any(|m| m.verdict.usable()) {
        return Err(DownloadError::NoUsableFiles {
            reason: no_usable_reason(&listing.members),
        });
    }
    Ok(listing
        .members
        .into_iter()
        .filter(|m| m.verdict.usable())
        .collect())
}

/// The NoUsableFiles reason for a listing with no usable member.
pub(super) fn no_usable_reason(members: &[ListedMember]) -> String {
    // v5's order: compressed audio explains a refusal better than a list of bad WAVs.
    if members
        .iter()
        .filter_map(refusal)
        .any(|r| *r == MemberRefusal::Compressed)
    {
        return "this sound contains MP3/OGG files; TF2 needs 16-bit 44100 Hz stereo PCM WAV"
            .to_owned();
    }
    let refusals: Vec<String> = members
        .iter()
        .filter_map(|m| {
            let error = match refusal(m)? {
                MemberRefusal::Unsupported { found } => WavError::Unsupported { found: *found },
                MemberRefusal::Malformed { message } => WavError::Malformed {
                    message: message.clone(),
                },
                MemberRefusal::TooLong { max_seconds } => WavError::TooLong {
                    max_seconds: *max_seconds,
                },
                MemberRefusal::Compressed => return None,
            };
            Some(format!("{}: {error}", display_name(&m.path)))
        })
        .collect();
    if refusals.is_empty() {
        return "no WAV or VPK files in this download".to_owned();
    }
    let mut reason = format!(
        "no WAV here is playable in TF2: {}",
        refusals[..refusals.len().min(SHOWN_REFUSALS)].join("; ")
    );
    if refusals.len() > SHOWN_REFUSALS {
        reason.push_str(&format!(", and {} more", refusals.len() - SHOWN_REFUSALS));
    }
    reason
}

/// Why import refuses `member`, or None when it is usable.
fn refusal(member: &ListedMember) -> Option<&MemberRefusal> {
    match &member.verdict {
        MemberVerdict::Refused(refusal) => Some(refusal),
        MemberVerdict::Ready | MemberVerdict::Converted => None,
    }
}

fn listed(
    file: NestedFile,
    label: String,
    verdict: MemberVerdict,
) -> Result<ListedMember, DownloadError> {
    Ok(ListedMember {
        size: file_size(&file.path)?,
        vpk: has_extension(&file.path, "vpk"),
        path: file.path,
        key: file.key,
        label,
        verdict,
    })
}

fn file_size(path: &Path) -> Result<u64, DownloadError> {
    Ok(std::fs::metadata(path).map_err(io_at(path))?.len())
}

/// Pairs each file with its label among `files`, keeping their order.
fn labelled(files: Vec<NestedFile>) -> impl Iterator<Item = (NestedFile, String)> {
    let keys: Vec<&str> = files.iter().map(|f| f.key.as_str()).collect();
    let labels = member_labels(&keys);
    files.into_iter().zip(labels)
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
    ) -> (tempfile::TempDir, Result<Vec<ListedMember>, DownloadError>) {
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
        // c.zip/hitsound.wav (three channels, refused). Only a and b come back,
        // with keys "a.zip/hitsound.wav", "b.zip/hitsound.wav" and labels "a", "b".
        let good = pcm_wav(2);
        let bad = pcm_wav(3);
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
        let bad = pcm_wav(3); // three channels: refused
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

    use super::super::pack::{MemberRefusal, MemberVerdict};

    /// Saves `bytes` as `name` in a fresh temp dir and runs `sound_members` on it.
    fn members_in(
        name: &str,
        bytes: &[u8],
    ) -> (tempfile::TempDir, Result<SoundListing, DownloadError>) {
        let tmp = tempfile::tempdir().unwrap();
        let saved = tmp.path().join(name);
        std::fs::write(&saved, bytes).unwrap();
        let result = sound_members(&saved, &tmp.path().join("work"));
        (tmp, result)
    }

    fn keys_and_labels(listing: &SoundListing) -> Vec<(&str, &str)> {
        listing
            .members
            .iter()
            .map(|m| (m.key.as_str(), m.label.as_str()))
            .collect()
    }

    /// An MPEG-encoded WAV (format tag 0x55): compressed, so TF2 cannot play it and no
    /// import can convert it.
    fn mpeg_wav() -> Vec<u8> {
        let mut wav = pcm_wav(2);
        wav[20..22].copy_from_slice(&MPEG_TAG.to_le_bytes());
        wav
    }

    const MPEG_TAG: u16 = 0x55;

    #[test]
    fn sound_members_list_every_wav_and_compressed_file_with_its_verdict() {
        let outer = zip_bytes(&[
            (
                "a.zip",
                &zip_bytes(&[("hitsound.wav", &pcm_wav(2)[..])])[..],
            ),
            (
                "b.zip",
                &zip_bytes(&[("hitsound.wav", &pcm_wav(1)[..])])[..],
            ),
            (
                "c.zip",
                &zip_bytes(&[("hitsound.wav", &mpeg_wav()[..])])[..],
            ),
            ("d.wav", b"RIFF junk"),
            ("extra.mp3", b"ID3"),
            ("notes.txt", b"hi"),
        ]);
        let (_tmp, result) = members_in("pack.zip", &outer);
        let listing = result.unwrap();
        assert_eq!(
            keys_and_labels(&listing),
            [
                ("a.zip/hitsound.wav", "a"),
                ("b.zip/hitsound.wav", "b"),
                ("c.zip/hitsound.wav", "c"),
                ("d.wav", "d"),
                ("extra.mp3", "extra"),
            ]
        );
        let v: Vec<&MemberVerdict> = listing.members.iter().map(|m| &m.verdict).collect();
        assert!(matches!(v[0], MemberVerdict::Ready), "{v:?}");
        assert!(matches!(v[1], MemberVerdict::Converted), "{v:?}");
        assert!(
            matches!(v[2], MemberVerdict::Refused(MemberRefusal::Unsupported { found })
                if found.format_tag() == MPEG_TAG),
            "{v:?}"
        );
        assert!(
            matches!(
                v[3],
                MemberVerdict::Refused(MemberRefusal::Malformed { .. })
            ),
            "{v:?}"
        );
        assert!(
            matches!(v[4], MemberVerdict::Refused(MemberRefusal::Compressed)),
            "{v:?}"
        );
        assert!(listing.skipped.is_empty());
    }

    #[test]
    fn a_wav_import_converts_lists_as_converted_not_refused() {
        // 8-bit 22,050 Hz mono: not what TF2 plays, but import resamples and widens it.
        let mut slow = pcm_wav(1);
        slow[24..28].copy_from_slice(&22_050u32.to_le_bytes());
        slow[28..32].copy_from_slice(&22_050u32.to_le_bytes());
        slow[32..34].copy_from_slice(&1u16.to_le_bytes());
        slow[34..36].copy_from_slice(&8u16.to_le_bytes());
        let outer = zip_bytes(&[("slow.wav", &slow[..])]);
        let (_tmp, result) = members_in("pack.zip", &outer);
        let listing = result.unwrap();
        assert_eq!(listing.members.len(), 1);
        assert!(
            matches!(listing.members[0].verdict, MemberVerdict::Converted),
            "{:?}",
            listing.members[0].verdict
        );
    }

    #[test]
    fn compressed_files_are_labelled_apart_so_wav_labels_do_not_move() {
        let outer = zip_bytes(&[("x/hit.wav", &pcm_wav(2)[..]), ("y/hit.mp3", b"ID3")]);
        let (_tmp, result) = members_in("pack.zip", &outer);
        assert_eq!(
            keys_and_labels(&result.unwrap()),
            [("x/hit.wav", "hit"), ("y/hit.mp3", "hit")]
        );
    }

    #[test]
    fn when_vpks_win_only_the_vpks_are_listed_and_they_are_ready() {
        let vpk = vpk_shared(1, &[3u8; 16]);
        let outer = zip_bytes(&[("pack/hit.vpk", &vpk[..]), ("pack/a.wav", &pcm_wav(2)[..])]);
        let (_tmp, result) = members_in("pack.zip", &outer);
        let listing = result.unwrap();
        assert_eq!(keys_and_labels(&listing), [("pack/hit.vpk", "hit")]);
        assert!(matches!(listing.members[0].verdict, MemberVerdict::Ready));
    }

    #[test]
    fn a_bare_wav_tf2_cannot_play_is_listed_refused_but_gives_no_sound_file() {
        let (_tmp, result) = members_in("mpeg.wav", &mpeg_wav());
        let listing = result.unwrap();
        assert_eq!(keys_and_labels(&listing), [("mpeg.wav", "mpeg")]);
        assert!(matches!(
            listing.members[0].verdict,
            MemberVerdict::Refused(MemberRefusal::Unsupported { .. })
        ));
        let (_tmp2, files) = sounds_in("mpeg.wav", &mpeg_wav());
        assert!(
            matches!(files, Err(DownloadError::NoUsableFiles { .. })),
            "{files:?}"
        );
    }

    #[test]
    fn an_inner_archive_that_does_not_open_is_listed_as_skipped() {
        let good = zip_bytes(&[("ok.wav", &pcm_wav(2)[..])]);
        let evil = zip_bytes(&[
            ("fine.wav", &pcm_wav(2)[..]),
            ("../evil.wav", &pcm_wav(2)[..]),
        ]);
        let outer = zip_bytes(&[("good.zip", &good[..]), ("evil.zip", &evil[..])]);
        let (_tmp, result) = members_in("pack.zip", &outer);
        let listing = result.unwrap();
        assert_eq!(keys_and_labels(&listing), [("good.zip/ok.wav", "ok")]);
        let skipped: Vec<&str> = listing.skipped.iter().map(|s| s.key.as_str()).collect();
        assert_eq!(skipped, ["evil.zip"]);
    }
}
