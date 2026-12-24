//! Sound and crosshair downloads: which files inside a download become library entries,
//! and how they are named.

use crate::common;

use std::io::Cursor;
use std::path::Path;

use common::{
    StoreEnv, count, gb_file, sql, store_env, tmp_is_empty, tree, vpk_bytes, wav_bytes, write_file,
    zip_bytes,
};
use tf2tools_core::{
    CrosshairFormat, DownloadError, GbId, ImportError, LibraryEntry, LibraryError, LibraryKind,
    Provenance, SoundFormat, StoreKind, inspect_wav,
};

fn wav() -> Vec<u8> {
    wav_bytes(1, 2, 44100, 16, 8)
}

/// A three-channel WAV, which TF2 cannot play and the converter refuses.
fn unplayable() -> Vec<u8> {
    wav_bytes(1, 3, 44100, 16, 12)
}

/// A 16-bit 44,100 Hz mono WAV holding the samples 1, -2, 3.
fn mono_44k() -> Vec<u8> {
    let mut bytes = wav_bytes(1, 1, 44100, 16, 6);
    let start = bytes.len() - 6;
    for (i, sample) in [1i16, -2, 3].iter().enumerate() {
        bytes[start + 2 * i..start + 2 * i + 2].copy_from_slice(&sample.to_le_bytes());
    }
    bytes
}

fn vtf() -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/crosshairs/vtf/Brackets_TobYZ.vtf"),
    )
    .unwrap()
}

fn png() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(32, 32, image::Rgba([255, 0, 0, 255]));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn seed_store_rows(env: &StoreEnv) {
    sql(&env.dir)
        .execute_batch(
            "INSERT INTO store_sounds (gb_id, name, author, fetched_at) VALUES (93300, 'Jeremy Kim', 'legend', 'x');
             INSERT INTO store_crosshairs (gb_id, name, author, fetched_at) VALUES (456577, 'Kunai', 'Vexcenot', 'x');",
        )
        .unwrap();
}

async fn fetch(
    env: &StoreEnv,
    kind: StoreKind,
    gb_id: u64,
    file_name: &str,
    body: Vec<u8>,
) -> Result<Vec<LibraryEntry>, DownloadError> {
    let file = gb_file(env, kind, gb_id, file_name, body, "").await;
    env.client.download(kind, &file, &|_| {}).await
}

fn sounds(entries: &[LibraryEntry]) -> Vec<(String, SoundFormat, String)> {
    entries
        .iter()
        .map(|e| match e {
            LibraryEntry::Sound(s) => (
                s.name().to_owned(),
                s.format(),
                s.original_filename().to_owned(),
            ),
            other => panic!("not a sound: {other:?}"),
        })
        .collect()
}

fn crosshairs(entries: &[LibraryEntry]) -> Vec<(String, CrosshairFormat)> {
    entries
        .iter()
        .map(|e| match e {
            LibraryEntry::Crosshair(c) => (c.name().to_owned(), c.format()),
            other => panic!("not a crosshair: {other:?}"),
        })
        .collect()
}

fn s(text: &str) -> String {
    text.to_owned()
}

#[tokio::test]
async fn a_bare_wav_becomes_one_sound_named_after_the_store_item() {
    let env = store_env().await;
    seed_store_rows(&env);
    let entries = fetch(&env, StoreKind::Sounds, 93300, "hit.wav", wav())
        .await
        .unwrap();
    assert_eq!(
        sounds(&entries),
        [(s("Jeremy Kim"), SoundFormat::Wav, s("hit.wav"))]
    );
    let LibraryEntry::Sound(sound) = &entries[0] else {
        unreachable!()
    };
    assert!(
        matches!(sound.provenance(), Provenance::GameBanana { gb_id, .. } if *gb_id == GbId::new(93300))
    );
    assert!(tmp_is_empty(&env.dir));
}

#[tokio::test]
async fn every_playable_wav_in_an_archive_becomes_a_sound() {
    let env = store_env().await;
    seed_store_rows(&env);
    let (good, bad) = (wav(), unplayable());
    let archive = zip_bytes(&[
        ("pack/b.wav", good.as_slice()),
        ("pack/a.wav", good.as_slice()),
        ("pack/three.wav", bad.as_slice()),
        ("pack/readme.txt", b"hi".as_slice()),
    ]);
    let entries = fetch(&env, StoreKind::Sounds, 93300, "pack.zip", archive)
        .await
        .unwrap();
    assert_eq!(
        sounds(&entries),
        [
            (s("a - Jeremy Kim"), SoundFormat::Wav, s("a.wav")),
            (s("b - Jeremy Kim"), SoundFormat::Wav, s("b.wav")),
        ]
    );
}

#[tokio::test]
async fn a_pack_sound_knows_its_own_name_and_its_packs() {
    let env = store_env().await;
    seed_store_rows(&env);
    let archive = zip_bytes(&[("b.wav", &wav()[..]), ("a.wav", &wav()[..])]);
    let entries = fetch(&env, StoreKind::Sounds, 93300, "pack.zip", archive)
        .await
        .unwrap();
    // Older versions put the pack first; the list still goes by the sounds' own names.
    sql(&env.dir)
        .execute(
            "UPDATE library_sounds SET name = 'Jeremy Kim - b' WHERE store_member = 'b.wav'",
            [],
        )
        .unwrap();
    env.lib
        .import_sound(
            &write_file(&env.tmp.path().join("in/ab.wav"), &wav()),
            "ab - Jeremy Kim",
            Provenance::Local,
        )
        .unwrap();
    let listed = env.lib.list_sounds().unwrap();
    let names: Vec<_> = listed.iter().map(|s| (s.title(), s.pack_name())).collect();
    assert_eq!(
        names,
        [
            ("a", Some("Jeremy Kim")),
            ("ab - Jeremy Kim", None),
            ("b", Some("Jeremy Kim")),
        ]
    );
    let LibraryEntry::Sound(first) = &entries[0] else {
        panic!("not a sound: {:?}", entries[0])
    };
    assert_eq!(first, &listed[0], "an import reads as the list does");
}

#[tokio::test]
async fn vpks_in_a_sound_archive_win_over_wavs() {
    let env = store_env().await;
    seed_store_rows(&env);
    let good = wav();
    let vpk = vpk_bytes(&[("sound/ui/hitsound.wav", good.as_slice())]);
    let archive = zip_bytes(&[
        ("pack/hit.vpk", vpk.as_slice()),
        ("pack/a.wav", good.as_slice()),
    ]);
    let entries = fetch(&env, StoreKind::Sounds, 93300, "pack.zip", archive)
        .await
        .unwrap();
    assert_eq!(
        sounds(&entries),
        [(s("Jeremy Kim"), SoundFormat::Vpk, s("hit.vpk"))]
    );
}

#[tokio::test]
async fn a_bare_vpk_sound_is_imported_whole() {
    let env = store_env().await;
    seed_store_rows(&env);
    let good = wav();
    let vpk = vpk_bytes(&[("sound/ui/hitsound.wav", good.as_slice())]);
    let entries = fetch(&env, StoreKind::Sounds, 93300, "hit.vpk", vpk)
        .await
        .unwrap();
    assert_eq!(
        sounds(&entries),
        [(s("Jeremy Kim"), SoundFormat::Vpk, s("hit.vpk"))]
    );
}

#[tokio::test]
async fn a_sound_without_a_store_row_is_named_after_its_file() {
    let env = store_env().await;
    let entries = fetch(&env, StoreKind::Sounds, 5, "boop.wav", wav())
        .await
        .unwrap();
    assert_eq!(
        sounds(&entries),
        [(s("boop"), SoundFormat::Wav, s("boop.wav"))]
    );
}

#[tokio::test]
async fn mp3_only_downloads_are_refused() {
    let env = store_env().await;
    let archive = zip_bytes(&[
        ("pack/a.mp3", b"ID3".as_slice()),
        ("pack/b.txt", b"x".as_slice()),
    ]);
    let result = fetch(&env, StoreKind::Sounds, 6, "pack.zip", archive).await;
    assert!(
        matches!(&result, Err(DownloadError::NoUsableFiles { reason }) if reason.contains("MP3/OGG")),
        "{result:?}"
    );
    assert_eq!(count(&env.dir, "library_sounds"), 0);
    assert!(tmp_is_empty(&env.dir));
}

#[tokio::test]
async fn a_44_1_khz_mono_wav_in_an_archive_is_stored_as_stereo() {
    let env = store_env().await;
    seed_store_rows(&env);
    let mono = mono_44k();
    let archive = zip_bytes(&[("pack/boop.wav", mono.as_slice())]);
    let entries = fetch(&env, StoreKind::Sounds, 93300, "pack.zip", archive)
        .await
        .unwrap();
    assert_eq!(
        sounds(&entries),
        [(s("Jeremy Kim"), SoundFormat::Wav, s("boop.wav"))]
    );
    let LibraryEntry::Sound(sound) = &entries[0] else {
        unreachable!()
    };
    let stored = env.lib.sound_bytes(sound.id()).unwrap();
    assert_eq!(inspect_wav(&stored).unwrap().channels(), 2);
    let doubled: Vec<u8> = [1i16, 1, -2, -2, 3, 3]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    assert_eq!(stored[44..], doubled[..]);
    assert!(tmp_is_empty(&env.dir));
}

#[tokio::test]
async fn an_8_bit_22_khz_mono_wav_in_an_archive_is_stored_as_stereo() {
    let env = store_env().await;
    seed_store_rows(&env);
    let mut quack = wav_bytes(1, 1, 22050, 8, 2);
    let start = quack.len() - 2;
    quack[start..].copy_from_slice(&[0x80, 0xFF]);
    let archive = zip_bytes(&[("pack/quack.wav", quack.as_slice())]);
    let entries = fetch(&env, StoreKind::Sounds, 93300, "pack.zip", archive)
        .await
        .unwrap();
    assert_eq!(
        sounds(&entries),
        [(s("Jeremy Kim"), SoundFormat::Wav, s("quack.wav"))]
    );
    let LibraryEntry::Sound(sound) = &entries[0] else {
        unreachable!()
    };
    let stored = env.lib.sound_bytes(sound.id()).unwrap();
    assert_eq!(inspect_wav(&stored).unwrap().channels(), 2);
    let resampled: Vec<u8> = [0i16, 0, 16256, 16256, 32512, 32512, 32512, 32512]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    assert_eq!(stored[44..], resampled[..]);
    assert!(tmp_is_empty(&env.dir));
}

#[tokio::test]
async fn unplayable_wavs_are_named_in_the_refusal() {
    let env = store_env().await;
    let bad = unplayable();
    let archive = zip_bytes(&[
        ("pack/three.wav", bad.as_slice()),
        ("pack/b.txt", b"x".as_slice()),
    ]);
    let result = fetch(&env, StoreKind::Sounds, 7, "pack.zip", archive).await;
    assert!(
        matches!(&result, Err(DownloadError::NoUsableFiles { reason }) if reason.contains("three.wav")),
        "{result:?}"
    );
}

#[tokio::test]
async fn vtfs_in_an_archive_become_crosshairs_and_scripts_are_skipped() {
    let env = store_env().await;
    seed_store_rows(&env);
    let (vtf, png) = (vtf(), png());
    let archive = zip_bytes(&[
        (
            "pack/materials/vgui/replay/thumbnails/b.vtf",
            vtf.as_slice(),
        ),
        (
            "pack/materials/vgui/replay/thumbnails/a.vtf",
            vtf.as_slice(),
        ),
        ("pack/scripts/c.vtf", vtf.as_slice()),
        ("pack/scripts/tf_weapon_smg.txt", b"x".as_slice()),
        ("pack/preview.png", png.as_slice()),
    ]);
    let entries = fetch(&env, StoreKind::Crosshairs, 456577, "pack.zip", archive)
        .await
        .unwrap();
    assert_eq!(
        crosshairs(&entries),
        [
            (s("Kunai - a"), CrosshairFormat::Vtf),
            (s("Kunai - b"), CrosshairFormat::Vtf)
        ]
    );
    assert!(tmp_is_empty(&env.dir));
}

#[tokio::test]
async fn pngs_are_used_when_there_is_no_vtf() {
    let env = store_env().await;
    seed_store_rows(&env);
    let png = png();
    let archive = zip_bytes(&[
        ("x/dot.png", png.as_slice()),
        ("x/readme.txt", b"x".as_slice()),
    ]);
    let entries = fetch(&env, StoreKind::Crosshairs, 456577, "x.zip", archive)
        .await
        .unwrap();
    assert_eq!(crosshairs(&entries), [(s("Kunai"), CrosshairFormat::Png)]);
}

#[tokio::test]
async fn a_vpk_inside_a_crosshair_archive_is_opened() {
    let env = store_env().await;
    seed_store_rows(&env);
    let vtf = vtf();
    let vpk = vpk_bytes(&[("materials/vgui/replay/thumbnails/dot.vtf", vtf.as_slice())]);
    let archive = zip_bytes(&[
        ("x/pack.vpk", vpk.as_slice()),
        ("x/readme.txt", b"x".as_slice()),
    ]);
    let entries = fetch(&env, StoreKind::Crosshairs, 456577, "x.zip", archive)
        .await
        .unwrap();
    assert_eq!(crosshairs(&entries), [(s("Kunai"), CrosshairFormat::Vtf)]);
}

#[tokio::test]
async fn a_bare_vtf_is_one_crosshair() {
    let env = store_env().await;
    seed_store_rows(&env);
    let entries = fetch(&env, StoreKind::Crosshairs, 456577, "dot.vtf", vtf())
        .await
        .unwrap();
    assert_eq!(crosshairs(&entries), [(s("Kunai"), CrosshairFormat::Vtf)]);
}

#[tokio::test]
async fn a_downloaded_crosshair_is_kept_packed() {
    let env = store_env().await;
    seed_store_rows(&env);
    let entries = fetch(&env, StoreKind::Crosshairs, 456577, "dot.vtf", vtf())
        .await
        .unwrap();
    let LibraryEntry::Crosshair(crosshair) = &entries[0] else {
        unreachable!()
    };
    let folder = env
        .dir
        .library_dir(LibraryKind::Crosshairs)
        .join(crosshair.folder_name());
    assert_eq!(tree(&folder), ["copy.zip"]);
    // The zip carries the downloaded VTF byte for byte under the folder's own stem.
    let packed = common::packed::crosshair_zip_files(&env.dir, crosshair.folder_name());
    let vtf_name = format!("{}.vtf", crosshair.folder_name());
    let stored = packed.iter().find(|(name, _)| *name == vtf_name);
    assert_eq!(
        stored.map(|(_, bytes)| bytes.as_slice()),
        Some(vtf().as_slice())
    );
}

#[tokio::test]
async fn a_crosshair_download_with_nothing_usable_is_refused() {
    let env = store_env().await;
    let archive = zip_bytes(&[
        ("x/readme.txt", b"x".as_slice()),
        ("x/notes.md", b"y".as_slice()),
    ]);
    let result = fetch(&env, StoreKind::Crosshairs, 8, "x.zip", archive).await;
    assert!(
        matches!(&result, Err(DownloadError::NoUsableFiles { reason }) if reason.contains("VTF or PNG")),
        "{result:?}"
    );
    assert_eq!(count(&env.dir, "library_crosshairs"), 0);
    assert!(tmp_is_empty(&env.dir));
}

/// Fails every library_sounds insert after the first, as a full disk would.
const FAIL_SECOND_SOUND: &str = "CREATE TRIGGER fail_second_sound BEFORE INSERT ON library_sounds
    WHEN (SELECT COUNT(*) FROM library_sounds) >= 1
    BEGIN SELECT RAISE(ABORT, 'disk full'); END;";

async fn two_wav_file(env: &StoreEnv) -> tf2tools_core::StoreFile {
    let good = wav();
    let archive = zip_bytes(&[
        ("pack/a.wav", good.as_slice()),
        ("pack/b.wav", good.as_slice()),
    ]);
    gb_file(env, StoreKind::Sounds, 93300, "pack.zip", archive, "").await
}

#[tokio::test]
async fn a_failed_entry_rolls_back_the_download_and_a_retry_succeeds() {
    let env = store_env().await;
    seed_store_rows(&env);
    sql(&env.dir).execute_batch(FAIL_SECOND_SOUND).unwrap();
    let file = two_wav_file(&env).await;
    let result = env.client.download(StoreKind::Sounds, &file, &|_| {}).await;
    assert!(
        matches!(
            &result,
            Err(DownloadError::Import(ImportError::Database { .. }))
        ),
        "{result:?}"
    );
    assert_eq!(count(&env.dir, "library_sounds"), 0);
    assert!(tree(&env.dir.library_dir(LibraryKind::Sounds)).is_empty());
    assert!(tmp_is_empty(&env.dir));

    sql(&env.dir)
        .execute_batch("DROP TRIGGER fail_second_sound;")
        .unwrap();
    let entries = env
        .client
        .download(StoreKind::Sounds, &file, &|_| {})
        .await
        .unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(count(&env.dir, "library_sounds"), 2);
}

#[tokio::test]
async fn a_rollback_that_fails_reports_what_stayed() {
    let env = store_env().await;
    seed_store_rows(&env);
    sql(&env.dir).execute_batch(FAIL_SECOND_SOUND).unwrap();
    sql(&env.dir)
        .execute_batch(
            "CREATE TRIGGER keep_sounds BEFORE DELETE ON library_sounds
             BEGIN SELECT RAISE(ABORT, 'locked'); END;",
        )
        .unwrap();
    let file = two_wav_file(&env).await;
    match env.client.download(StoreKind::Sounds, &file, &|_| {}).await {
        Err(DownloadError::RollbackFailed {
            imported,
            cause,
            source,
        }) => {
            assert_eq!(
                sounds(&imported),
                [(s("a - Jeremy Kim"), SoundFormat::Wav, s("a.wav"))]
            );
            assert!(
                matches!(*cause, DownloadError::Import(ImportError::Database { .. })),
                "{cause:?}"
            );
            assert!(
                matches!(source, LibraryError::Database { .. }),
                "{source:?}"
            );
        }
        other => panic!("expected RollbackFailed, got {other:?}"),
    }
    assert_eq!(count(&env.dir, "library_sounds"), 1);
}

#[tokio::test]
async fn a_failed_crosshair_entry_rolls_back_the_others() {
    let env = store_env().await;
    seed_store_rows(&env);
    sql(&env.dir)
        .execute_batch(
            "CREATE TRIGGER fail_second_crosshair BEFORE INSERT ON library_crosshairs
             WHEN (SELECT COUNT(*) FROM library_crosshairs) >= 1
             BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
        )
        .unwrap();
    let vtf = vtf();
    let archive = zip_bytes(&[("x/a.vtf", vtf.as_slice()), ("x/b.vtf", vtf.as_slice())]);
    let result = fetch(&env, StoreKind::Crosshairs, 456577, "x.zip", archive).await;
    assert!(
        matches!(&result, Err(DownloadError::Import(_))),
        "{result:?}"
    );
    assert_eq!(count(&env.dir, "library_crosshairs"), 0);
    assert!(tree(&env.dir.library_dir(LibraryKind::Crosshairs)).is_empty());
}

/// An outer 7z of 14 inner archives (rar, zip, 7z in turn), each holding one `hitsound.wav`:
/// 11 playable, 3 TF2 cannot play, like GameBanana sound 24579.
fn pack_like_24579() -> Vec<u8> {
    pack_of_14(|i| if i < 11 { wav() } else { unplayable() })
}

/// The same 14-archive shape as `pack_like_24579`, with `body(i)` as member `i`'s WAV.
fn pack_of_14(body: fn(usize) -> Vec<u8>) -> Vec<u8> {
    let tmp = tempfile::tempdir().unwrap();
    let mut inner: Vec<(String, Vec<u8>)> = Vec::new();
    for i in 0..14 {
        let body = body(i);
        let entries = [("hitsound.wav", body.as_slice())];
        let (ext, bytes) = match i % 3 {
            0 => (
                "rar",
                common::rar_bytes(rars::ArchiveVersion::Rar50, &entries, None),
            ),
            1 => ("zip", zip_bytes(&entries)),
            _ => {
                let path = tmp.path().join(format!("{i}.7z"));
                common::write_7z(&path, &entries);
                ("7z", std::fs::read(&path).unwrap())
            }
        };
        inner.push((format!("Sound {i:02} (by someone).{ext}"), bytes));
    }
    let outer = tmp.path().join("pack.7z");
    let entries: Vec<(&str, &[u8])> = inner
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    common::write_7z(&outer, &entries);
    std::fs::read(&outer).unwrap()
}

#[tokio::test]
async fn every_sound_in_a_pack_of_mixed_formats_is_imported() {
    let env = store_env().await;
    seed_store_rows(&env);
    // Pack 24579's real mix: 11 playable, then 8-bit 44.1 kHz, 16-bit 22.05 kHz and
    // 8-bit 22.05 kHz, all of which TF2 needs converted.
    let pack = pack_of_14(|i| match i {
        11 => wav_bytes(1, 2, 44100, 8, 8),
        12 => wav_bytes(1, 1, 22050, 16, 8),
        13 => wav_bytes(1, 1, 22050, 8, 8),
        _ => wav(),
    });
    let entries = fetch(&env, StoreKind::Sounds, 93300, "pack.7z", pack)
        .await
        .unwrap();
    assert_eq!(entries.len(), 14);
    for entry in &entries {
        let LibraryEntry::Sound(sound) = entry else {
            panic!("not a sound: {entry:?}")
        };
        let stored = env.lib.sound_bytes(sound.id()).unwrap();
        assert!(inspect_wav(&stored).is_ok(), "{}", sound.name());
    }
    assert!(tmp_is_empty(&env.dir));
}

#[tokio::test]
async fn a_pack_of_same_named_wavs_imports_one_uniquely_named_sound_per_archive() {
    let env = store_env().await;
    seed_store_rows(&env);
    let entries = fetch(&env, StoreKind::Sounds, 93300, "pack.7z", pack_like_24579())
        .await
        .unwrap();
    let names: Vec<String> = sounds(&entries).into_iter().map(|(n, _, _)| n).collect();
    let want: Vec<String> = (0..11)
        .map(|i| format!("Sound {i:02} (by someone) - Jeremy Kim"))
        .collect();
    assert_eq!(names, want);
    let members: Vec<Option<String>> = sql(&env.dir)
        .prepare("SELECT store_member FROM library_sounds ORDER BY store_member")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(members.len(), 11);
    assert!(
        members
            .iter()
            .all(|m| m.as_deref().is_some_and(|k| k.ends_with("/hitsound.wav")))
    );
}

#[tokio::test]
async fn downloading_the_same_pack_again_is_refused_and_adds_nothing() {
    let env = store_env().await;
    seed_store_rows(&env);
    let file = gb_file(
        &env,
        StoreKind::Sounds,
        93300,
        "pack.7z",
        pack_like_24579(),
        "",
    )
    .await;
    env.client
        .download(StoreKind::Sounds, &file, &|_| {})
        .await
        .unwrap();
    let again = env.client.download(StoreKind::Sounds, &file, &|_| {}).await;
    assert!(
        matches!(again, Err(DownloadError::AlreadyInLibrary { .. })),
        "{again:?}"
    );
    assert_eq!(count(&env.dir, "library_sounds"), 11);
    assert!(tmp_is_empty(&env.dir));
}

#[tokio::test]
async fn a_pack_download_imports_only_the_members_not_in_the_library() {
    let env = store_env().await;
    seed_store_rows(&env);
    let file = gb_file(
        &env,
        StoreKind::Sounds,
        93300,
        "pack.7z",
        pack_like_24579(),
        "",
    )
    .await;
    let first = env
        .client
        .download(StoreKind::Sounds, &file, &|_| {})
        .await
        .unwrap();
    let LibraryEntry::Sound(gone) = &first[3] else {
        unreachable!()
    };
    env.lib.delete_sound(gone.id(), None).unwrap();
    let second = env
        .client
        .download(StoreKind::Sounds, &file, &|_| {})
        .await
        .unwrap();
    assert_eq!(
        sounds(&second)
            .into_iter()
            .map(|(n, _, _)| n)
            .collect::<Vec<_>>(),
        [s("Sound 03 (by someone) - Jeremy Kim")]
    );
    assert_eq!(count(&env.dir, "library_sounds"), 11);
}

#[tokio::test]
async fn a_sound_imported_before_members_were_recorded_refuses_the_whole_item_unfetched() {
    let env = store_env().await;
    seed_store_rows(&env);
    sql(&env.dir)
        .execute_batch(
            "INSERT INTO library_sounds (id, folder_name, name, original_filename, created_at,
                 source, store_gb_id, sound_type)
             VALUES ('old', 'old-folder', 'Jeremy Kim', 'hit.wav', 'x', 'store', 93300, 'wav');",
        )
        .unwrap();
    let file = gb_file(
        &env,
        StoreKind::Sounds,
        93300,
        "pack.7z",
        pack_like_24579(),
        "",
    )
    .await;
    let result = env.client.download(StoreKind::Sounds, &file, &|_| {}).await;
    assert!(
        matches!(result, Err(DownloadError::AlreadyInLibrary { .. })),
        "{result:?}"
    );
    assert_eq!(common::download_requests(&env).await, 0);
    assert_eq!(count(&env.dir, "library_sounds"), 1);
}

#[tokio::test]
async fn a_single_file_download_records_its_member_and_keeps_the_store_name() {
    let env = store_env().await;
    seed_store_rows(&env);
    let file = gb_file(&env, StoreKind::Sounds, 93300, "hit.wav", wav(), "").await;
    let entries = env
        .client
        .download(StoreKind::Sounds, &file, &|_| {})
        .await
        .unwrap();
    assert_eq!(
        sounds(&entries),
        [(s("Jeremy Kim"), SoundFormat::Wav, s("hit.wav"))]
    );
    let member: Option<String> = sql(&env.dir)
        .query_row("SELECT store_member FROM library_sounds", [], |r| r.get(0))
        .unwrap();
    assert_eq!(member.as_deref(), Some("hit.wav"));
    let again = env.client.download(StoreKind::Sounds, &file, &|_| {}).await;
    assert!(
        matches!(again, Err(DownloadError::AlreadyInLibrary { .. })),
        "{again:?}"
    );
}

#[tokio::test]
async fn a_png_that_does_not_convert_is_left_out_not_fatal() {
    let env = store_env().await;
    seed_store_rows(&env);
    let png = png();
    let archive = zip_bytes(&[
        ("x/dot.png", png.as_slice()),
        ("x/bad.png", b"junk".as_slice()),
    ]);
    let entries = fetch(&env, StoreKind::Crosshairs, 456577, "x.zip", archive)
        .await
        .unwrap();
    assert_eq!(crosshairs(&entries), [(s("Kunai"), CrosshairFormat::Png)]);
}
