//! Nested extraction: inner archives by magic, member keys, skips and limits.

use std::path::Path;

use super::*;
use crate::archive::Budget;
use crate::error::ArchiveError;
use crate::test_archives::{bytes_under, rar_bytes, write_7z, zip_bytes};

/// Writes `bytes` as `name` in a fresh temp dir and unpacks it into `<tmp>/out` with the
/// default budget and limits; the temp dir is returned so it outlives the result.
fn nested(name: &str, bytes: &[u8]) -> (tempfile::TempDir, Result<NestedTree, ArchiveError>) {
    let tmp = tempfile::tempdir().unwrap();
    let archive = tmp.path().join(name);
    std::fs::write(&archive, bytes).unwrap();
    let dest = tmp.path().join("out");
    let result = extract_nested(
        &archive,
        &dest,
        &mut Budget::default(),
        NestLimits::default(),
    );
    (tmp, result)
}

fn keys(tree: &NestedTree) -> Vec<&str> {
    tree.files.iter().map(|f| f.key.as_str()).collect()
}

fn skipped_keys(tree: &NestedTree) -> Vec<&str> {
    tree.skipped.iter().map(|s| s.key.as_str()).collect()
}

fn seven_z(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("a.7z");
    write_7z(&path, entries);
    std::fs::read(path).unwrap()
}

/// Every file name under `dir`, at any depth.
fn names_under(dir: &Path) -> Vec<String> {
    walkdir::WalkDir::new(dir)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn a_wav_zipped_inside_a_zip_comes_out_under_the_inner_archive_name() {
    let inner = zip_bytes(&[("hit.wav", b"RIFF")]);
    let (_tmp, result) = nested("outer.zip", &zip_bytes(&[("inner.zip", &inner[..])]));
    let tree = result.unwrap();
    assert_eq!(keys(&tree), ["inner.zip/hit.wav"]);
    assert_eq!(std::fs::read(&tree.files[0].path).unwrap(), b"RIFF");
    assert!(tree.skipped.is_empty());
}

#[test]
fn rar_zip_and_7z_inner_archives_open_and_identical_names_do_not_clash() {
    let rar4 = rar_bytes(rars::ArchiveVersion::Rar29, &[("hitsound.wav", b"rar4")]);
    let rar5 = rar_bytes(rars::ArchiveVersion::Rar50, &[("hitsound.wav", b"rar5")]);
    let zip = zip_bytes(&[("hitsound.wav", b"zip")]);
    let seven = seven_z(&[("hitsound.wav", b"7z")]);
    let outer = seven_z(&[
        ("a.rar", &rar4[..]),
        ("b.rar", &rar5[..]),
        ("c.zip", &zip[..]),
        ("d.7z", &seven[..]),
    ]);
    let (tmp, result) = nested("pack.7z", &outer);
    let tree = result.unwrap();
    assert_eq!(
        keys(&tree),
        [
            "a.rar/hitsound.wav",
            "b.rar/hitsound.wav",
            "c.zip/hitsound.wav",
            "d.7z/hitsound.wav"
        ]
    );
    let bodies: Vec<Vec<u8>> = tree
        .files
        .iter()
        .map(|f| std::fs::read(&f.path).unwrap())
        .collect();
    assert_eq!(
        bodies,
        [
            b"rar4".to_vec(),
            b"rar5".to_vec(),
            b"zip".to_vec(),
            b"7z".to_vec()
        ]
    );
    // The inner archive files themselves are gone once opened.
    let names = names_under(&tmp.path().join("out"));
    assert!(
        !names
            .iter()
            .any(|n| n.ends_with(".rar") || n.ends_with(".zip") || n.ends_with(".7z")),
        "{names:?}"
    );
}

#[test]
fn inner_archives_are_found_by_their_bytes_not_their_names() {
    let disguised = zip_bytes(&[("hit.wav", b"hit")]);
    let outer = zip_bytes(&[("sound.rar", &disguised[..]), ("notes.zip", b"just text")]);
    let (_tmp, result) = nested("outer.zip", &outer);
    assert_eq!(keys(&result.unwrap()), ["notes.zip", "sound.rar/hit.wav"]);
}

#[test]
fn a_skip_reason_never_names_the_scratch_path() {
    let evil = zip_bytes(&[("../evil.wav", b"evil")]);
    let outer = zip_bytes(&[("evil.zip", &evil[..])]);
    let (tmp, result) = nested("outer.zip", &outer);
    let reason = result.unwrap().skipped.remove(0).reason;
    let scratch = tmp.path().to_string_lossy().into_owned();
    assert!(!reason.contains(&scratch), "{reason}");
    assert_eq!(
        reason,
        "contains an entry outside the destination: ../evil.wav"
    );
}

#[test]
fn an_inner_archive_with_an_unsafe_entry_is_skipped_whole_and_reported() {
    let good = zip_bytes(&[("ok.wav", b"ok")]);
    let evil = zip_bytes(&[("fine.wav", b"fine"), ("../evil.wav", b"evil")]);
    let outer = zip_bytes(&[("good.zip", &good[..]), ("evil.zip", &evil[..])]);
    let (tmp, result) = nested("outer.zip", &outer);
    let tree = result.unwrap();
    assert_eq!(keys(&tree), ["good.zip/ok.wav"]);
    assert_eq!(skipped_keys(&tree), ["evil.zip"]);
    assert!(
        tree.skipped[0].reason.contains("../evil.wav"),
        "{}",
        tree.skipped[0].reason
    );
    let names = names_under(tmp.path());
    for gone in ["fine.wav", "evil.wav", "evil.zip"] {
        assert!(!names.iter().any(|n| n == gone), "{gone} in {names:?}");
    }
}

#[test]
fn a_corrupt_inner_archive_is_skipped_and_the_rest_extracts() {
    let outer = seven_z(&[
        ("broken.rar", b"Rar!\x1a\x07\x00not really a rar"),
        ("fine.wav", b"fine"),
    ]);
    let (tmp, result) = nested("outer.7z", &outer);
    let tree = result.unwrap();
    assert_eq!(keys(&tree), ["fine.wav"]);
    assert_eq!(skipped_keys(&tree), ["broken.rar"]);
    assert!(
        !names_under(&tmp.path().join("out"))
            .iter()
            .any(|n| n == "broken.rar")
    );
}

#[test]
fn a_download_that_is_not_an_archive_is_its_own_single_file() {
    let (tmp, result) = nested("hit.wav", b"RIFF not an archive");
    let tree = result.unwrap();
    assert_eq!(keys(&tree), ["hit.wav"]);
    assert_eq!(tree.files[0].path, tmp.path().join("hit.wav"));
}

/// `l1.zip` holding `l2.zip` and so on to `l<levels>.zip`, wrapped in one more zip. Each
/// `l<n>.zip` but the last also holds `s<n>.wav`; the last holds only `deep.wav`.
fn zip_chain(levels: u32) -> Vec<u8> {
    let mut inner = zip_bytes(&[("deep.wav", b"deep")]);
    for level in (1..levels).rev() {
        let next = format!("l{}.zip", level + 1);
        let wav = format!("s{level}.wav");
        inner = zip_bytes(&[(wav.as_str(), b"s"), (next.as_str(), &inner[..])]);
    }
    zip_bytes(&[("l1.zip", &inner[..])])
}

#[test]
fn three_levels_of_nesting_reach_the_innermost_file() {
    let (_tmp, result) = nested("outer.zip", &zip_chain(3));
    let tree = result.unwrap();
    assert!(
        keys(&tree).contains(&"l1.zip/l2.zip/l3.zip/deep.wav"),
        "{:?}",
        keys(&tree)
    );
    assert!(tree.skipped.is_empty());
}

#[test]
fn a_fourth_level_archive_is_skipped_and_nothing_inside_it_is_written() {
    let (tmp, result) = nested("outer.zip", &zip_chain(4));
    let tree = result.unwrap();
    assert_eq!(
        keys(&tree),
        [
            "l1.zip/l2.zip/l3.zip/s3.wav",
            "l1.zip/l2.zip/s2.wav",
            "l1.zip/s1.wav"
        ]
    );
    assert_eq!(skipped_keys(&tree), ["l1.zip/l2.zip/l3.zip/l4.zip"]);
    let names = names_under(tmp.path());
    assert!(
        !names.iter().any(|n| n == "deep.wav" || n == "l4.zip"),
        "{names:?}"
    );
}

#[test]
fn a_real_n0_directory_in_the_download_is_not_merged_with_an_inner_archive() {
    let inner = zip_bytes(&[("hit.wav", b"hit")]);
    let outer = zip_bytes(&[("n0/x.wav", b"real"), ("inner.zip", &inner[..])]);
    let (_tmp, result) = nested("outer.zip", &outer);
    let tree = result.unwrap();
    assert_eq!(keys(&tree), ["inner.zip/hit.wav", "n0/x.wav"]);
    assert_eq!(std::fs::read(&tree.files[0].path).unwrap(), b"hit");
    assert_eq!(std::fs::read(&tree.files[1].path).unwrap(), b"real");
}

/// A zip holding `count` inner zips, each with one WAV.
fn zips_of_wavs(count: usize) -> Vec<u8> {
    let inner = zip_bytes(&[("hit.wav", b"hit")]);
    let names: Vec<String> = (0..count).map(|i| format!("{i:03}.zip")).collect();
    let entries: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &inner[..])).collect();
    zip_bytes(&entries)
}

#[test]
fn two_hundred_fifty_six_inner_archives_open() {
    let (_tmp, result) = nested("outer.zip", &zips_of_wavs(256));
    assert_eq!(result.unwrap().files.len(), 256);
}

#[test]
fn the_257th_inner_archive_fails_the_whole_unpack() {
    let (tmp, result) = nested("outer.zip", &zips_of_wavs(257));
    let err = result.unwrap_err();
    let outer = tmp.path().join("outer.zip");
    assert!(
        matches!(&err, ArchiveError::TooManyArchives { path, limit: 256 } if *path == outer),
        "{err:?}"
    );
}

#[test]
fn inner_archives_share_one_budget_so_a_bomb_spread_over_levels_stops() {
    let zeros = vec![0u8; 60 * 1024];
    let a = zip_bytes(&[("a.wav", &zeros[..])]);
    let b = zip_bytes(&[("b.wav", &zeros[..])]);
    let tmp = tempfile::tempdir().unwrap();
    let archive = tmp.path().join("outer.zip");
    std::fs::write(&archive, zip_bytes(&[("a.zip", &a[..]), ("b.zip", &b[..])])).unwrap();
    let dest = tmp.path().join("out");
    let mut budget = Budget::new(100 * 1024, 1_000);
    let err = extract_nested(&archive, &dest, &mut budget, NestLimits::default()).unwrap_err();
    assert!(matches!(err, ArchiveError::TooLarge { .. }), "{err:?}");
    assert!(bytes_under(&dest) <= 100 * 1024);
}
