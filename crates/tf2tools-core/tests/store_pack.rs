//! Store sound packs: opening a file to list its members, previewing one, importing a
//! chosen few, and plain downloads that reuse an open pack.

use crate::common;

use std::time::Duration;

use common::{
    StoreEnv, download_requests, gb_file, sql, store_env, tree, vpk_bytes, wav_bytes, zip_bytes,
};
use tf2tools_core::{
    DownloadError, DownloadPhase, DownloadProgress, GbId, ImportError, LibraryEntry, LibraryKind,
    MemberRefusal, MemberVerdict, PackAudioError, PackListing, PackMember, PackShare, PackSkip,
    StoreCard, StoreFile, StoreItemId, StoreKind, StoreQuery, StoreSort,
};
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

const GB: u64 = 93300;

fn wav() -> Vec<u8> {
    wav_bytes(1, 2, 44100, 16, 8)
}

/// 16-bit 44,100 Hz mono: listed Converted, stored as stereo.
fn mono_44k() -> Vec<u8> {
    wav_bytes(1, 1, 44100, 16, 8)
}

/// An MPEG-encoded mono WAV (format tag 0x55): compressed, so TF2 cannot play it and no
/// import can convert it.
fn mpeg_wav() -> Vec<u8> {
    wav_bytes(0x55, 1, 44100, 16, 8)
}

/// How `verdict_word` shows `mpeg_wav`'s refusal: the format `to_tf2_wav` found.
const UNSUPPORTED_MPEG: &str = "unsupported format 85, 1 channel(s), 44100 Hz, 16-bit";

fn s(text: &str) -> String {
    text.to_owned()
}

/// Records a library sound of item 93300 with `member`, or with none like a sound imported
/// before members were recorded.
fn seed_library_sound(env: &StoreEnv, id: &str, member: Option<&str>) {
    sql(&env.dir)
        .execute(
            "INSERT INTO library_sounds (id, folder_name, name, original_filename, created_at,
                 source, store_gb_id, sound_type, store_member)
             VALUES (?1, ?1, 'Jeremy Kim', 'hit.wav', 'x', 'store', 93300, 'wav', ?2)",
            rusqlite::params![id, member],
        )
        .unwrap();
}

/// An outer zip of: a.zip/hitsound.wav (ready), b.zip/hitsound.wav (converted),
/// c.zip/hitsound.wav (MPEG-encoded, refused), d.wav (malformed), evil.zip (an unsafe path, so
/// skipped) and extra.mp3 (compressed, refused). Two usable members.
fn pack() -> Vec<u8> {
    let a = zip_bytes(&[("hitsound.wav", wav().as_slice())]);
    let b = zip_bytes(&[("hitsound.wav", mono_44k().as_slice())]);
    let c = zip_bytes(&[("hitsound.wav", mpeg_wav().as_slice())]);
    let evil = zip_bytes(&[("../evil.wav", wav().as_slice())]);
    zip_bytes(&[
        ("a.zip", a.as_slice()),
        ("b.zip", b.as_slice()),
        ("c.zip", c.as_slice()),
        ("d.wav", b"RIFF junk".as_slice()),
        ("evil.zip", evil.as_slice()),
        ("extra.mp3", b"ID3".as_slice()),
    ])
}

fn verdict_word(verdict: &MemberVerdict) -> String {
    match verdict {
        MemberVerdict::Ready => s("ready"),
        MemberVerdict::Converted => s("converted"),
        MemberVerdict::Refused(MemberRefusal::Compressed) => s("compressed"),
        MemberVerdict::Refused(MemberRefusal::Unsupported { found }) => {
            format!("unsupported {found}")
        }
        MemberVerdict::Refused(MemberRefusal::Malformed { .. }) => s("malformed"),
        other => format!("{other:?}"),
    }
}

/// Each member as (key, label, verdict word, in library).
fn rows(listing: &PackListing) -> Vec<(String, String, String, bool)> {
    listing
        .members()
        .iter()
        .map(|m| {
            (
                s(m.key()),
                s(m.label()),
                verdict_word(m.verdict()),
                m.in_library(),
            )
        })
        .collect()
}

fn in_library(listing: &PackListing) -> Vec<bool> {
    listing
        .members()
        .iter()
        .map(PackMember::in_library)
        .collect()
}

/// The entries directly under `<data>/tmp`, sorted.
fn tmp_entries(env: &StoreEnv) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(env.dir.tmp_dir())
        .map(|dir| {
            dir.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn assert_send_sync<T: Send + Sync + std::fmt::Debug + 'static>() {}

#[test]
fn pack_types_are_send_sync_debug() {
    assert_send_sync::<PackListing>();
    assert_send_sync::<PackMember>();
    assert_send_sync::<PackSkip>();
    assert_send_sync::<MemberVerdict>();
    assert_send_sync::<MemberRefusal>();
}

#[tokio::test]
async fn a_pack_lists_every_member_with_its_verdict_label_and_size() {
    let env = store_env().await;
    let file = gb_file(&env, StoreKind::Sounds, GB, "pack.zip", pack(), "").await;
    let listing = env.client.open_pack(&file, &|_| {}).await.unwrap();
    assert_eq!(
        rows(&listing),
        [
            (s("a.zip/hitsound.wav"), s("a"), s("ready"), false),
            (s("b.zip/hitsound.wav"), s("b"), s("converted"), false),
            (s("c.zip/hitsound.wav"), s("c"), s(UNSUPPORTED_MPEG), false),
            (s("d.wav"), s("d"), s("malformed"), false),
            (s("extra.mp3"), s("extra"), s("compressed"), false),
        ]
    );
    assert_eq!(listing.members()[0].size(), wav().len() as u64);
    let skipped: Vec<&str> = listing.skipped().iter().map(PackSkip::key).collect();
    assert_eq!(skipped, ["evil.zip"]);
    assert!(
        listing.skipped()[0].reason().contains("../evil.wav"),
        "{}",
        listing.skipped()[0].reason()
    );
    // The pack's scratch dir stays while it is open; the downloaded archive itself does not.
    let entries = tmp_entries(&env);
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert!(entries[0].starts_with("pack-"), "{entries:?}");
    let files = common::tree(&env.dir.tmp_dir());
    assert!(!files.iter().any(|f| f.ends_with("/pack.zip")), "{files:?}");
    assert_eq!(count_sounds(&env), 0);
}

fn count_sounds(env: &StoreEnv) -> i64 {
    common::count(&env.dir, "library_sounds")
}

#[tokio::test]
async fn a_member_already_in_the_library_is_marked() {
    let env = store_env().await;
    seed_library_sound(&env, "s1", Some("b.zip/hitsound.wav"));
    let file = gb_file(&env, StoreKind::Sounds, GB, "pack.zip", pack(), "").await;
    let listing = env.client.open_pack(&file, &|_| {}).await.unwrap();
    assert_eq!(in_library(&listing), [false, true, false, false, false]);
}

#[tokio::test]
async fn a_sound_imported_before_members_were_recorded_marks_every_member() {
    let env = store_env().await;
    seed_library_sound(&env, "old", None);
    let file = gb_file(&env, StoreKind::Sounds, GB, "pack.zip", pack(), "").await;
    let listing = env.client.open_pack(&file, &|_| {}).await.unwrap();
    assert_eq!(in_library(&listing), [true; 5]);
}

#[tokio::test]
async fn a_bare_wav_tf2_cannot_play_is_listed_refused() {
    let env = store_env().await;
    let file = gb_file(&env, StoreKind::Sounds, GB, "mpeg.wav", mpeg_wav(), "").await;
    let listing = env.client.open_pack(&file, &|_| {}).await.unwrap();
    assert_eq!(
        rows(&listing),
        [(s("mpeg.wav"), s("mpeg"), s(UNSUPPORTED_MPEG), false)]
    );
}

#[tokio::test]
async fn a_file_from_another_store_is_not_opened_or_fetched() {
    let env = store_env().await;
    let file = gb_file(&env, StoreKind::GameBananaHuds, 9, "x.zip", pack(), "").await;
    let result = env.client.open_pack(&file, &|_| {}).await;
    assert!(
        matches!(result, Err(DownloadError::WrongKind { .. })),
        "{result:?}"
    );
    assert_eq!(download_requests(&env).await, 0);
}

#[tokio::test]
async fn a_file_with_no_sound_in_it_is_refused_and_leaves_tmp_empty() {
    let env = store_env().await;
    let body = zip_bytes(&[("readme.txt", b"hi".as_slice())]);
    let file = gb_file(&env, StoreKind::Sounds, GB, "pack.zip", body, "").await;
    let result = env.client.open_pack(&file, &|_| {}).await;
    assert!(
        matches!(result, Err(DownloadError::NoUsableFiles { .. })),
        "{result:?}"
    );
    assert!(common::tmp_is_empty(&env.dir));
}

/// Serves `body` as Sound `gb_id`'s only file, expecting `/dl/<gb_id>` to be fetched exactly
/// `fetches` times by the time the test calls `env.server.verify()`.
async fn pack_file(
    env: &StoreEnv,
    gb_id: u64,
    name: &str,
    body: Vec<u8>,
    fetches: u64,
) -> StoreFile {
    Mock::given(method("GET"))
        .and(path(format!("/dl/{gb_id}")))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body.clone()))
        .with_priority(1)
        .expect(fetches)
        .mount(&env.server)
        .await;
    gb_file(env, StoreKind::Sounds, gb_id, name, body, "").await
}

#[tokio::test]
async fn reopening_the_same_file_does_not_fetch_it_again_but_rereads_the_library() {
    let env = store_env().await;
    let file = pack_file(&env, GB, "pack.zip", pack(), 1).await;
    let first = env.client.open_pack(&file, &|_| {}).await.unwrap();
    assert_eq!(in_library(&first), [false; 5]);
    let scratch = tmp_entries(&env);
    seed_library_sound(&env, "s1", Some("a.zip/hitsound.wav"));
    let again = env.client.clone().open_pack(&file, &|_| {}).await.unwrap();
    assert_eq!(in_library(&again), [true, false, false, false, false]);
    assert_eq!(tmp_entries(&env), scratch);
    env.server.verify().await;
}

#[tokio::test]
async fn opening_another_file_replaces_the_pack_and_removes_its_scratch() {
    let env = store_env().await;
    let a = pack_file(&env, GB, "pack.zip", pack(), 1).await;
    let b = pack_file(&env, 93301, "other.zip", pack(), 1).await;
    env.client.open_pack(&a, &|_| {}).await.unwrap();
    let before = tmp_entries(&env);
    env.client.open_pack(&b, &|_| {}).await.unwrap();
    let after = tmp_entries(&env);
    assert_eq!(after.len(), 1, "{after:?}");
    assert_ne!(after, before);
    env.server.verify().await;
}

#[tokio::test]
async fn closing_the_pack_empties_tmp_and_the_next_open_fetches_again() {
    let env = store_env().await;
    let file = pack_file(&env, GB, "pack.zip", pack(), 2).await;
    env.client.open_pack(&file, &|_| {}).await.unwrap();
    env.client.close_pack();
    assert!(common::tmp_is_empty(&env.dir));
    env.client.close_pack();
    env.client.open_pack(&file, &|_| {}).await.unwrap();
    env.server.verify().await;
}

#[tokio::test]
async fn a_member_plays_from_its_original_bytes_even_when_refused() {
    let env = store_env().await;
    let file = gb_file(&env, StoreKind::Sounds, GB, "pack.zip", pack(), "").await;
    env.client.open_pack(&file, &|_| {}).await.unwrap();
    let converted = env
        .client
        .pack_audio(&file, "b.zip/hitsound.wav")
        .await
        .unwrap();
    assert_eq!(converted, mono_44k());
    let refused = env
        .client
        .pack_audio(&file, "c.zip/hitsound.wav")
        .await
        .unwrap();
    assert_eq!(refused, mpeg_wav());
    assert_eq!(
        env.client.pack_audio(&file, "extra.mp3").await.unwrap(),
        b"ID3"
    );
}

#[tokio::test]
async fn a_member_over_16_mib_is_refused_not_cut_short() {
    let env = store_env().await;
    let big = wav_bytes(1, 2, 44100, 16, 16 * 1024 * 1024);
    let file = gb_file(&env, StoreKind::Sounds, GB, "big.wav", big, "").await;
    env.client.open_pack(&file, &|_| {}).await.unwrap();
    let result = env.client.pack_audio(&file, "big.wav").await;
    assert!(
        matches!(result, Err(PackAudioError::TooLarge { limit }) if limit == 16 * 1024 * 1024),
        "{result:?}"
    );
}

#[tokio::test]
async fn a_vpk_member_is_not_audio() {
    let env = store_env().await;
    let vpk = vpk_bytes(&[("sound/ui/hitsound.wav", wav().as_slice())]);
    let body = zip_bytes(&[("pack/hit.vpk", vpk.as_slice())]);
    let file = gb_file(&env, StoreKind::Sounds, GB, "pack.zip", body, "").await;
    env.client.open_pack(&file, &|_| {}).await.unwrap();
    let result = env.client.pack_audio(&file, "pack/hit.vpk").await;
    assert!(
        matches!(result, Err(PackAudioError::NotAudio { .. })),
        "{result:?}"
    );
}

#[tokio::test]
async fn a_key_outside_the_pack_is_unknown() {
    let env = store_env().await;
    let file = gb_file(&env, StoreKind::Sounds, GB, "pack.zip", pack(), "").await;
    env.client.open_pack(&file, &|_| {}).await.unwrap();
    for key in ["nope.wav", "evil.zip", "../../tf2tools.db", "a.zip"] {
        let result = env.client.pack_audio(&file, key).await;
        assert!(
            matches!(&result, Err(PackAudioError::UnknownMember { key: k }) if k == key),
            "{key}: {result:?}"
        );
    }
}

#[tokio::test]
async fn audio_from_a_file_that_is_not_the_open_pack_is_not_open() {
    let env = store_env().await;
    let a = gb_file(&env, StoreKind::Sounds, GB, "pack.zip", pack(), "").await;
    let b = gb_file(&env, StoreKind::Sounds, 93301, "pack.zip", pack(), "").await;
    let none = env.client.pack_audio(&a, "a.zip/hitsound.wav").await;
    assert!(matches!(none, Err(PackAudioError::NotOpen)), "{none:?}");
    env.client.open_pack(&a, &|_| {}).await.unwrap();
    let other = env.client.pack_audio(&b, "a.zip/hitsound.wav").await;
    assert!(matches!(other, Err(PackAudioError::NotOpen)), "{other:?}");
}

/// A Sound item whose only file lives on a loopback port nothing listens on (bound, then
/// released), so fetching it fails with a refused connection.
async fn unreachable_file(env: &StoreEnv, gb_id: u64) -> StoreFile {
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let listing = serde_json::json!({"_idRow": gb_id, "_sName": "x", "_aFiles": [{
        "_idRow": 1, "_sFile": "pack.zip", "_nFilesize": 1,
        "_sDownloadUrl": format!("http://127.0.0.1:{port}/dl/closed")
    }]});
    Mock::given(method("GET"))
        .and(path(format!("/apiv11/Sound/{gb_id}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(listing))
        .mount(&env.server)
        .await;
    let id = StoreItemId::GameBanana(GbId::new(gb_id));
    env.client
        .item_files(StoreKind::Sounds, &id)
        .await
        .unwrap()
        .remove(0)
}

#[tokio::test]
async fn offline_the_open_pack_keeps_working_and_a_new_one_fails_retryably() {
    let env = store_env().await;
    let a = gb_file(&env, StoreKind::Sounds, GB, "pack.zip", pack(), "").await;
    env.client.open_pack(&a, &|_| {}).await.unwrap();
    env.server.reset().await; // every download URL now answers 404
    let again = env.client.open_pack(&a, &|_| {}).await.unwrap();
    assert_eq!(again.members().len(), 5);
    let bytes = env
        .client
        .pack_audio(&a, "a.zip/hitsound.wav")
        .await
        .unwrap();
    assert_eq!(bytes, wav());

    let b = unreachable_file(&env, 93301).await;
    let result = env.client.open_pack(&b, &|_| {}).await;
    assert!(
        matches!(result, Err(DownloadError::Network { .. })),
        "{result:?}"
    );
    // Opening another file let go of the old pack first.
    let gone = env.client.pack_audio(&a, "a.zip/hitsound.wav").await;
    assert!(matches!(gone, Err(PackAudioError::NotOpen)), "{gone:?}");
    assert!(common::tmp_is_empty(&env.dir));
}

#[tokio::test]
async fn a_preview_does_not_wait_behind_a_download() {
    let env = store_env().await;
    let a = gb_file(&env, StoreKind::Sounds, GB, "pack.zip", pack(), "").await;
    env.client.open_pack(&a, &|_| {}).await.unwrap();
    // A download of another item holds the download lock for five seconds.
    let delayed = ResponseTemplate::new(200)
        .set_body_bytes(wav())
        .set_delay(Duration::from_secs(5));
    Mock::given(method("GET"))
        .and(path("/dl/93302"))
        .respond_with(delayed)
        .with_priority(1)
        .mount(&env.server)
        .await;
    let slow = gb_file(&env, StoreKind::Sounds, 93302, "slow.wav", wav(), "").await;
    let client = env.client.clone();
    let blocked =
        tokio::spawn(async move { client.download(StoreKind::Sounds, &slow, &|_| {}).await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    let preview = tokio::time::timeout(
        Duration::from_secs(1),
        env.client.pack_audio(&a, "a.zip/hitsound.wav"),
    )
    .await
    .expect("pack_audio waited for the download lock");
    assert_eq!(preview.unwrap(), wav());
    blocked.abort();
}

fn seed_store_row(env: &StoreEnv) {
    sql(&env.dir)
        .execute_batch(
            "INSERT INTO store_sounds (gb_id, name, author, fetched_at)
             VALUES (93300, 'Jeremy Kim', 'legend', 'x');",
        )
        .unwrap();
}

fn names(entries: &[LibraryEntry]) -> Vec<String> {
    entries
        .iter()
        .map(|e| match e {
            LibraryEntry::Sound(sound) => s(sound.name()),
            other => panic!("not a sound: {other:?}"),
        })
        .collect()
}

fn keys(list: &[&str]) -> Vec<String> {
    list.iter().map(|k| s(k)).collect()
}

/// Fails every library_sounds insert after the first, as a full disk would.
const FAIL_SECOND_SOUND: &str = "CREATE TRIGGER fail_second_sound BEFORE INSERT ON library_sounds
    WHEN (SELECT COUNT(*) FROM library_sounds) >= 1
    BEGIN SELECT RAISE(ABORT, 'disk full'); END;";

#[tokio::test]
async fn a_selection_imports_only_its_members_named_by_the_whole_pack() {
    let env = store_env().await;
    seed_store_row(&env);
    let file = pack_file(&env, GB, "pack.zip", pack(), 1).await;
    env.client.open_pack(&file, &|_| {}).await.unwrap();
    let entries = env
        .client
        .download_members(&file, &keys(&["b.zip/hitsound.wav"]), &|_| {})
        .await
        .unwrap();
    // Two usable members in the pack, so the label leads even for a selection of one.
    assert_eq!(names(&entries), [s("b - Jeremy Kim")]);
    let member: Option<String> = sql(&env.dir)
        .query_row("SELECT store_member FROM library_sounds", [], |r| r.get(0))
        .unwrap();
    assert_eq!(member.as_deref(), Some("b.zip/hitsound.wav"));
    let listing = env.client.open_pack(&file, &|_| {}).await.unwrap();
    assert_eq!(in_library(&listing), [false, true, false, false, false]);
    env.server.verify().await;
}

#[tokio::test]
async fn a_pack_with_one_usable_member_names_it_after_the_store_item() {
    let env = store_env().await;
    seed_store_row(&env);
    let a = zip_bytes(&[("hitsound.wav", wav().as_slice())]);
    // The MPEG WAV stays refused whatever conversions import gains, so a is the only usable one.
    let c = zip_bytes(&[("hitsound.wav", mpeg_wav().as_slice())]);
    let body = zip_bytes(&[("a.zip", a.as_slice()), ("c.zip", c.as_slice())]);
    let file = gb_file(&env, StoreKind::Sounds, GB, "pack.zip", body, "").await;
    let entries = env
        .client
        .download_members(&file, &keys(&["a.zip/hitsound.wav"]), &|_| {})
        .await
        .unwrap();
    assert_eq!(names(&entries), [s("Jeremy Kim")]);
}

#[tokio::test]
async fn download_members_opens_the_pack_itself_and_dedupes_keys() {
    let env = store_env().await;
    seed_store_row(&env);
    let file = pack_file(&env, GB, "pack.zip", pack(), 1).await;
    let entries = env
        .client
        .download_members(
            &file,
            &keys(&["a.zip/hitsound.wav", "a.zip/hitsound.wav"]),
            &|_| {},
        )
        .await
        .unwrap();
    assert_eq!(names(&entries), [s("a - Jeremy Kim")]);
    let listing = env.client.open_pack(&file, &|_| {}).await.unwrap();
    assert_eq!(in_library(&listing), [true, false, false, false, false]);
    env.server.verify().await;
}

#[tokio::test]
async fn an_unknown_or_refused_key_fails_the_selection_before_any_write() {
    let env = store_env().await;
    seed_store_row(&env);
    let file = gb_file(&env, StoreKind::Sounds, GB, "pack.zip", pack(), "").await;
    let unknown = env
        .client
        .download_members(&file, &keys(&["a.zip/hitsound.wav", "nope.wav"]), &|_| {})
        .await;
    assert!(
        matches!(&unknown, Err(DownloadError::UnknownMember { key }) if key == "nope.wav"),
        "{unknown:?}"
    );
    let refused = env
        .client
        .download_members(
            &file,
            &keys(&["a.zip/hitsound.wav", "c.zip/hitsound.wav"]),
            &|_| {},
        )
        .await;
    assert!(
        matches!(&refused, Err(DownloadError::MemberRefused { key }) if key == "c.zip/hitsound.wav"),
        "{refused:?}"
    );
    assert_eq!(count_sounds(&env), 0);
}

#[tokio::test]
async fn an_empty_selection_is_refused_before_anything_is_fetched() {
    let env = store_env().await;
    seed_store_row(&env);
    let file = gb_file(&env, StoreKind::Sounds, GB, "pack.zip", pack(), "").await;
    let result = env.client.download_members(&file, &[], &|_| {}).await;
    assert!(
        matches!(result, Err(DownloadError::NothingSelected)),
        "{result:?}"
    );
    assert_eq!(download_requests(&env).await, 0);
    assert_eq!(count_sounds(&env), 0);
    assert!(common::tmp_is_empty(&env.dir));
}

#[tokio::test]
async fn a_selection_already_in_the_library_is_refused() {
    let env = store_env().await;
    seed_store_row(&env);
    let file = gb_file(&env, StoreKind::Sounds, GB, "pack.zip", pack(), "").await;
    let selection = keys(&["a.zip/hitsound.wav"]);
    env.client
        .download_members(&file, &selection, &|_| {})
        .await
        .unwrap();
    let again = env
        .client
        .download_members(&file, &selection, &|_| {})
        .await;
    assert!(
        matches!(again, Err(DownloadError::AlreadyInLibrary { .. })),
        "{again:?}"
    );
    assert_eq!(count_sounds(&env), 1);
}

#[tokio::test]
async fn a_legacy_row_without_a_member_makes_every_member_present() {
    let env = store_env().await;
    seed_store_row(&env);
    seed_library_sound(&env, "old", None);
    let file = gb_file(&env, StoreKind::Sounds, GB, "pack.zip", pack(), "").await;
    let result = env
        .client
        .download_members(&file, &keys(&["a.zip/hitsound.wav"]), &|_| {})
        .await;
    assert!(
        matches!(result, Err(DownloadError::AlreadyInLibrary { .. })),
        "{result:?}"
    );
    assert_eq!(count_sounds(&env), 1);
}

#[tokio::test]
async fn a_failure_mid_selection_rolls_back_every_member_of_it() {
    let env = store_env().await;
    seed_store_row(&env);
    sql(&env.dir).execute_batch(FAIL_SECOND_SOUND).unwrap();
    let file = gb_file(&env, StoreKind::Sounds, GB, "pack.zip", pack(), "").await;
    let result = env
        .client
        .download_members(
            &file,
            &keys(&["a.zip/hitsound.wav", "b.zip/hitsound.wav"]),
            &|_| {},
        )
        .await;
    assert!(
        matches!(
            &result,
            Err(DownloadError::Import(ImportError::Database { .. }))
        ),
        "{result:?}"
    );
    assert_eq!(count_sounds(&env), 0);
    assert!(tree(&env.dir.library_dir(LibraryKind::Sounds)).is_empty());
    // The pack stays open, so a retry needs no fetch.
    sql(&env.dir)
        .execute_batch("DROP TRIGGER fail_second_sound;")
        .unwrap();
    let entries = env
        .client
        .download_members(
            &file,
            &keys(&["a.zip/hitsound.wav", "b.zip/hitsound.wav"]),
            &|_| {},
        )
        .await
        .unwrap();
    assert_eq!(names(&entries), [s("a - Jeremy Kim"), s("b - Jeremy Kim")]);
    assert_eq!(download_requests(&env).await, 1);
}

#[tokio::test]
async fn download_members_of_another_file_fetches_it_and_replaces_the_pack() {
    let env = store_env().await;
    let a = pack_file(&env, GB, "pack.zip", pack(), 1).await;
    let b = pack_file(&env, 93301, "other.zip", pack(), 1).await;
    env.client.open_pack(&a, &|_| {}).await.unwrap();
    let entries = env
        .client
        .download_members(&b, &keys(&["a.zip/hitsound.wav"]), &|_| {})
        .await
        .unwrap();
    // No store row for 93301, so the member is named by its label.
    assert_eq!(names(&entries), [s("a")]);
    let old = env.client.pack_audio(&a, "a.zip/hitsound.wav").await;
    assert!(matches!(old, Err(PackAudioError::NotOpen)), "{old:?}");
    assert_eq!(
        env.client
            .pack_audio(&b, "a.zip/hitsound.wav")
            .await
            .unwrap(),
        wav()
    );
    assert_eq!(tmp_entries(&env).len(), 1);
    env.server.verify().await;
}

#[tokio::test]
async fn download_members_of_a_file_from_another_store_is_refused_unfetched() {
    let env = store_env().await;
    let file = gb_file(&env, StoreKind::GameBananaHuds, 9, "x.zip", pack(), "").await;
    let result = env
        .client
        .download_members(&file, &keys(&["a.zip/hitsound.wav"]), &|_| {})
        .await;
    assert!(
        matches!(result, Err(DownloadError::WrongKind { .. })),
        "{result:?}"
    );
    assert_eq!(download_requests(&env).await, 0);
}

#[tokio::test]
async fn downloading_the_open_pack_imports_every_usable_member_without_fetching() {
    let env = store_env().await;
    seed_store_row(&env);
    let file = pack_file(&env, GB, "pack.zip", pack(), 1).await;
    env.client.open_pack(&file, &|_| {}).await.unwrap();
    let entries = env
        .client
        .download(StoreKind::Sounds, &file, &|_| {})
        .await
        .unwrap();
    assert_eq!(names(&entries), [s("a - Jeremy Kim"), s("b - Jeremy Kim")]);
    // Still open: a preview after the download needs no fetch either.
    let bytes = env
        .client
        .pack_audio(&file, "a.zip/hitsound.wav")
        .await
        .unwrap();
    assert_eq!(bytes, wav());
    let again = env.client.download(StoreKind::Sounds, &file, &|_| {}).await;
    assert!(
        matches!(again, Err(DownloadError::AlreadyInLibrary { .. })),
        "{again:?}"
    );
    env.server.verify().await;
}

#[tokio::test]
async fn downloading_another_file_leaves_the_open_pack_alone() {
    let env = store_env().await;
    seed_store_row(&env);
    let a = pack_file(&env, GB, "pack.zip", pack(), 1).await;
    env.client.open_pack(&a, &|_| {}).await.unwrap();
    let open = tmp_entries(&env);
    let b = gb_file(&env, StoreKind::Sounds, 93301, "hit.wav", wav(), "").await;
    let entries = env
        .client
        .download(StoreKind::Sounds, &b, &|_| {})
        .await
        .unwrap();
    assert_eq!(names(&entries), [s("hit")]);
    assert_eq!(tmp_entries(&env), open);
    let bytes = env
        .client
        .pack_audio(&a, "a.zip/hitsound.wav")
        .await
        .unwrap();
    assert_eq!(bytes, wav());
    env.server.verify().await;
}

/// A pack with nothing TF2 can play: an MPEG-encoded WAV inside c.zip and a malformed d.wav.
fn refused_pack() -> Vec<u8> {
    let c = zip_bytes(&[("hitsound.wav", mpeg_wav().as_slice())]);
    zip_bytes(&[("c.zip", c.as_slice()), ("d.wav", b"RIFF junk".as_slice())])
}

#[tokio::test]
async fn an_open_pack_with_nothing_playable_refuses_a_download_as_a_fresh_one_does() {
    let env = store_env().await;
    let fresh = gb_file(
        &env,
        StoreKind::Sounds,
        93301,
        "pack.zip",
        refused_pack(),
        "",
    )
    .await;
    let Err(DownloadError::NoUsableFiles { reason: want }) = env
        .client
        .download(StoreKind::Sounds, &fresh, &|_| {})
        .await
    else {
        panic!("a fresh download of an all-refused pack must be NoUsableFiles");
    };
    assert!(want.starts_with("no WAV here is playable in TF2"), "{want}");
    let file = pack_file(&env, GB, "pack.zip", refused_pack(), 1).await;
    env.client.open_pack(&file, &|_| {}).await.unwrap();
    let result = env.client.download(StoreKind::Sounds, &file, &|_| {}).await;
    assert!(
        matches!(&result, Err(DownloadError::NoUsableFiles { reason }) if *reason == want),
        "{result:?}"
    );
    env.server.verify().await;
}

#[tokio::test]
async fn importing_pack_members_reports_the_fetched_size() {
    let env = store_env().await;
    let body = pack();
    let len = body.len() as u64;
    let file = pack_file(&env, GB, "pack.zip", body, 1).await;
    let seen = std::sync::Mutex::new(Vec::new());
    let record = |p: DownloadProgress| seen.lock().unwrap().push(p);
    env.client
        .download_members(&file, &keys(&["a.zip/hitsound.wav"]), &record)
        .await
        .unwrap();
    // A plain download of the now open pack imports the rest from the same fetched file.
    env.client
        .download(StoreKind::Sounds, &file, &record)
        .await
        .unwrap();
    let importing: Vec<(u64, Option<u64>)> = seen
        .into_inner()
        .unwrap()
        .iter()
        .filter(|p| p.phase() == DownloadPhase::Importing)
        .map(|p| (p.downloaded(), p.total()))
        .collect();
    assert_eq!(importing, [(len, Some(len)), (len, Some(len))]);
    env.server.verify().await;
}

#[tokio::test]
async fn closing_another_file_leaves_the_open_pack_alone() {
    let env = store_env().await;
    let a = gb_file(&env, StoreKind::Sounds, GB, "pack.zip", pack(), "").await;
    let b = gb_file(&env, StoreKind::Sounds, 93301, "pack.zip", pack(), "").await;
    env.client.close_pack_of(&a);
    env.client.open_pack(&a, &|_| {}).await.unwrap();
    env.client.close_pack_of(&b);
    assert!(
        env.client
            .pack_audio(&a, "a.zip/hitsound.wav")
            .await
            .is_ok()
    );
    assert_eq!(tmp_entries(&env).len(), 1);
    env.client.close_pack_of(&a);
    assert!(common::tmp_is_empty(&env.dir));
    let gone = env.client.pack_audio(&a, "a.zip/hitsound.wav").await;
    assert!(matches!(gone, Err(PackAudioError::NotOpen)), "{gone:?}");
}

#[tokio::test]
async fn only_audio_members_are_previewable() {
    let env = store_env().await;
    let file = gb_file(&env, StoreKind::Sounds, GB, "pack.zip", pack(), "").await;
    let listing = env.client.open_pack(&file, &|_| {}).await.unwrap();
    assert!(listing.members().iter().all(PackMember::previewable));
    let vpk = vpk_bytes(&[("sound/ui/hitsound.wav", wav().as_slice())]);
    let body = zip_bytes(&[("pack/hit.vpk", vpk.as_slice())]);
    let file = gb_file(&env, StoreKind::Sounds, 93301, "vpk.zip", body, "").await;
    let listing = env.client.open_pack(&file, &|_| {}).await.unwrap();
    let flags: Vec<bool> = listing
        .members()
        .iter()
        .map(PackMember::previewable)
        .collect();
    assert_eq!(flags, [false]);
}

/// The Sounds card of item 93300 as the store grid reads it.
fn card(env: &StoreEnv) -> StoreCard {
    env.client
        .store_cards(
            StoreKind::Sounds,
            &StoreQuery::new(StoreSort::MostLiked, 10),
        )
        .unwrap()
        .into_iter()
        .find(|c| c.id == StoreItemId::GameBanana(GbId::new(GB)))
        .expect("the seeded card")
}

fn share(part: Option<PackShare>) -> Option<(u32, u32)> {
    part.map(|p| (p.held, p.total))
}

#[tokio::test]
async fn a_partly_downloaded_pack_says_how_many_of_its_sounds_are_in() {
    let env = store_env().await;
    seed_store_row(&env);
    let file = pack_file(&env, GB, "pack.zip", pack(), 1).await;
    let gb = GbId::new(GB);
    assert_eq!(share(card(&env).partly_in_library), None);
    assert!(!card(&env).in_library);
    env.client
        .download_members(&file, &keys(&["b.zip/hitsound.wav"]), &|_| {})
        .await
        .unwrap();
    // One of the pack's two usable members is in.
    assert_eq!(share(card(&env).partly_in_library), Some((1, 2)));
    assert_eq!(
        share(env.client.pack_share(StoreKind::Sounds, gb).unwrap()),
        Some((1, 2))
    );
    env.client
        .download_members(&file, &keys(&["a.zip/hitsound.wav"]), &|_| {})
        .await
        .unwrap();
    let whole = card(&env);
    assert!(whole.in_library);
    assert_eq!(share(whole.partly_in_library), None);
    assert_eq!(
        share(env.client.pack_share(StoreKind::Sounds, gb).unwrap()),
        None
    );
}

#[tokio::test]
async fn a_sound_without_a_recorded_pack_size_counts_as_the_whole_item() {
    let env = store_env().await;
    seed_store_row(&env);
    // One from before members were recorded, one from before pack sizes were.
    seed_library_sound(&env, "old", None);
    assert_eq!(share(card(&env).partly_in_library), None);
    sql(&env.dir)
        .execute("DELETE FROM library_sounds", [])
        .unwrap();
    seed_library_sound(&env, "member", Some("a.zip/hitsound.wav"));
    let shown = card(&env);
    assert!(shown.in_library);
    assert_eq!(share(shown.partly_in_library), None);
    assert_eq!(
        share(
            env.client
                .pack_share(StoreKind::Sounds, GbId::new(GB))
                .unwrap()
        ),
        None
    );
}
