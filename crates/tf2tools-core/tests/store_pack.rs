//! Store sound packs: opening a file to list its members, previewing one, importing a
//! chosen few, and plain downloads that reuse an open pack.

use crate::common;

use common::{StoreEnv, download_requests, gb_file, sql, store_env, wav_bytes, zip_bytes};
use tf2tools_core::{
    DownloadError, MemberRefusal, MemberVerdict, PackListing, PackMember, PackSkip, StoreFile,
    StoreKind,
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
    let file = gb_file(&env, StoreKind::Crosshairs, 9, "x.zip", pack(), "").await;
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
