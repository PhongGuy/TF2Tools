//! Crosshair Store files opened as packs: listing with thumbnails, picking members, and plain
//! downloads that skip what the library already holds.

use crate::common;

use common::{StoreEnv, gb_file, sql, store_env, zip_bytes};
use tf2tools_core::{
    DownloadError, LibraryEntry, MemberRefusal, MemberVerdict, PackAudioError, PackListing,
    PackMember, RgbaImage, StoreFile, StoreKind, rgba_to_vtf,
};
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

const GB: u64 = 456577;
const C: StoreKind = StoreKind::Crosshairs;

fn vtf() -> Vec<u8> {
    rgba_to_vtf(&RgbaImage::from_pixels(16, 16, vec![255; 16 * 16 * 4]).unwrap()).unwrap()
}

fn seed_row(env: &StoreEnv) {
    sql(&env.dir)
        .execute_batch(
            "INSERT INTO store_crosshairs (gb_id, name, author, fetched_at) VALUES (456577, 'Kunai', 'vex', 'x');",
        )
        .unwrap();
}

/// x/a.vtf, x/b.vtf and x/c.vtf beside a weapon script: three usable members. The top-level
/// readme keeps the extraction root at the archive's top, so keys start with `x/`.
fn pack() -> Vec<u8> {
    let v = vtf();
    zip_bytes(&[
        ("readme.txt", b"x".as_slice()),
        ("x/a.vtf", v.as_slice()),
        ("x/b.vtf", v.as_slice()),
        ("x/c.vtf", v.as_slice()),
        ("x/scripts/tf_weapon_smg.txt", b"x".as_slice()),
    ])
}

/// Serves `body` as crosshair GB's only file, expecting exactly `fetches` downloads by
/// `env.server.verify()`.
async fn pack_file(env: &StoreEnv, body: Vec<u8>, fetches: u64) -> StoreFile {
    Mock::given(method("GET"))
        .and(path(format!("/dl/{GB}")))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body.clone()))
        .with_priority(1)
        .expect(fetches)
        .mount(&env.server)
        .await;
    gb_file(env, C, GB, "pack.zip", body, "").await
}

fn keys(list: &[&str]) -> Vec<String> {
    list.iter().map(|k| (*k).to_owned()).collect()
}

fn names(entries: &[LibraryEntry]) -> Vec<String> {
    entries
        .iter()
        .map(|e| match e {
            LibraryEntry::Crosshair(c) => c.name().to_owned(),
            other => panic!("not a crosshair: {other:?}"),
        })
        .collect()
}

fn held(listing: &PackListing) -> Vec<bool> {
    listing
        .members()
        .iter()
        .map(PackMember::in_library)
        .collect()
}

fn count(env: &StoreEnv) -> i64 {
    sql(&env.dir)
        .query_row("SELECT COUNT(*) FROM library_crosshairs", [], |r| r.get(0))
        .unwrap()
}

#[tokio::test]
async fn a_crosshair_pack_lists_its_vtfs_with_thumbnails_and_no_preview() {
    let env = store_env().await;
    let file = pack_file(&env, pack(), 1).await;
    let listing = env.client.open_pack(&file, &|_| {}).await.unwrap();
    let rows: Vec<(&str, &str, bool, bool)> = listing
        .members()
        .iter()
        .map(|m| (m.key(), m.label(), m.thumbnail().is_some(), m.previewable()))
        .collect();
    assert_eq!(
        rows,
        [
            ("x/a.vtf", "a", true, false),
            ("x/b.vtf", "b", true, false),
            ("x/c.vtf", "c", true, false)
        ]
    );
    assert!(
        listing
            .members()
            .iter()
            .all(|m| *m.verdict() == MemberVerdict::Ready)
    );
    let audio = env.client.pack_audio(&file, "x/a.vtf").await;
    assert!(
        matches!(audio, Err(PackAudioError::NotAudio { .. })),
        "{audio:?}"
    );
    env.server.verify().await;
}

#[tokio::test]
async fn a_pick_imports_only_its_members_named_by_the_whole_pack() {
    let env = store_env().await;
    seed_row(&env);
    let file = pack_file(&env, pack(), 1).await;
    env.client.open_pack(&file, &|_| {}).await.unwrap();
    let entries = env
        .client
        .download_members(&file, &keys(&["x/b.vtf"]), &|_| {})
        .await
        .unwrap();
    assert_eq!(names(&entries), ["Kunai - b"]);
    let row: (Option<String>, Option<i64>) = sql(&env.dir)
        .query_row(
            "SELECT store_member, store_pack_size FROM library_crosshairs",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(row, (Some("x/b.vtf".to_owned()), Some(3)));
    let listing = env.client.open_pack(&file, &|_| {}).await.unwrap();
    assert_eq!(held(&listing), [false, true, false]);
    env.server.verify().await;
}

#[tokio::test]
async fn a_crosshair_from_before_members_were_recorded_marks_every_member() {
    let env = store_env().await;
    seed_row(&env);
    sql(&env.dir)
        .execute(
            "INSERT INTO library_crosshairs (id, folder_name, name, source_type, created_at, source, store_gb_id)
             VALUES ('old', 'old', 'Kunai', 'vtf', 'x', 'store', 456577)",
            [],
        )
        .unwrap();
    let file = pack_file(&env, pack(), 1).await;
    let listing = env.client.open_pack(&file, &|_| {}).await.unwrap();
    assert_eq!(held(&listing), [true, true, true]);
    let picked = env
        .client
        .download_members(&file, &keys(&["x/a.vtf"]), &|_| {})
        .await;
    assert!(
        matches!(picked, Err(DownloadError::AlreadyInLibrary { .. })),
        "{picked:?}"
    );
}

#[tokio::test]
async fn a_failed_member_rolls_back_the_pick() {
    let env = store_env().await;
    seed_row(&env);
    sql(&env.dir)
        .execute_batch(
            "CREATE TRIGGER fail_second_crosshair BEFORE INSERT ON library_crosshairs
             WHEN (SELECT COUNT(*) FROM library_crosshairs) >= 1
             BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
        )
        .unwrap();
    let file = gb_file(&env, C, GB, "pack.zip", pack(), "").await;
    let result = env
        .client
        .download_members(&file, &keys(&["x/a.vtf", "x/c.vtf"]), &|_| {})
        .await;
    assert!(
        matches!(result, Err(DownloadError::Import(_))),
        "{result:?}"
    );
    assert_eq!(count(&env), 0);
}

#[tokio::test]
async fn a_pack_of_only_refused_pngs_does_not_open() {
    let env = store_env().await;
    let body = zip_bytes(&[("a.png", b"junk".as_slice()), ("b.png", b"junk".as_slice())]);
    let file = pack_file(&env, body, 1).await;
    let opened = env.client.open_pack(&file, &|_| {}).await;
    assert!(
        matches!(&opened, Err(DownloadError::NoUsableFiles { reason }) if reason.starts_with("no PNG here converts")),
        "{opened:?}"
    );
    assert!(common::tmp_is_empty(&env.dir));
    env.server.verify().await;
}

#[tokio::test]
async fn a_refused_png_cannot_be_picked() {
    let env = store_env().await;
    let good = {
        let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([0, 255, 0, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    };
    let body = zip_bytes(&[("bad.png", b"junk".as_slice()), ("ok.png", good.as_slice())]);
    let file = pack_file(&env, body, 1).await;
    let listing = env.client.open_pack(&file, &|_| {}).await.unwrap();
    assert!(matches!(
        listing.members()[0].verdict(),
        MemberVerdict::Refused(MemberRefusal::BadImage { .. })
    ));
    assert_eq!(*listing.members()[1].verdict(), MemberVerdict::Converted);
    let picked = env
        .client
        .download_members(&file, &keys(&["bad.png"]), &|_| {})
        .await;
    assert!(
        matches!(picked, Err(DownloadError::MemberRefused { .. })),
        "{picked:?}"
    );
    env.server.verify().await;
}

#[tokio::test]
async fn a_plain_download_after_a_pick_imports_only_the_rest_from_the_open_pack() {
    let env = store_env().await;
    seed_row(&env);
    let file = pack_file(&env, pack(), 1).await;
    env.client
        .download_members(&file, &keys(&["x/a.vtf"]), &|_| {})
        .await
        .unwrap();
    let rest = env.client.download(C, &file, &|_| {}).await.unwrap();
    assert_eq!(names(&rest), ["Kunai - b", "Kunai - c"]);
    assert_eq!(count(&env), 3);
    let again = env.client.download(C, &file, &|_| {}).await;
    assert!(
        matches!(again, Err(DownloadError::AlreadyInLibrary { .. })),
        "{again:?}"
    );
    assert_eq!(count(&env), 3);
    env.server.verify().await;
}

/// A 512 px crosshair VTF: clear, with a 40 px cross two pixels thick in the middle.
fn large_vtf() -> Vec<u8> {
    let mut pixels = vec![0u8; 512 * 512 * 4];
    for t in 236..=275usize {
        for k in 255..=256usize {
            for (x, y) in [(t, k), (k, t)] {
                let i = (y * 512 + x) * 4;
                pixels[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
    }
    rgba_to_vtf(&RgbaImage::from_pixels(512, 512, pixels).unwrap()).unwrap()
}

#[tokio::test]
async fn a_large_clear_crosshair_thumbnail_is_cropped_not_shrunk() {
    let env = store_env().await;
    let (small, big) = (vtf(), large_vtf());
    let body = zip_bytes(&[
        ("readme.txt", b"x".as_slice()),
        ("x/a.vtf", small.as_slice()),
        ("x/big.vtf", big.as_slice()),
    ]);
    let file = pack_file(&env, body, 1).await;
    let listing = env.client.open_pack(&file, &|_| {}).await.unwrap();
    let member = listing
        .members()
        .iter()
        .find(|m| m.key() == "x/big.vtf")
        .unwrap();
    let thumb = member.thumbnail().unwrap();
    assert_eq!((thumb.width(), thumb.height()), (64, 64));
    // Shrunk eight times, the two pixel lines would blur to partial alpha; cropped, all
    // 4 * 40 - 4 = 156 cross pixels stay solid.
    let solid = thumb.pixels().chunks(4).filter(|p| p[3] == 255).count();
    assert_eq!(solid, 156);
}
