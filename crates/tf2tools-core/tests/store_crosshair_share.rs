//! Crosshair Store cards and shares count the pack members the library holds.

use crate::common;

use common::{StoreEnv, gb_file, sql, store_env, zip_bytes};
use tf2tools_core::{
    DownloadError, GbId, PackShare, StoreCard, StoreItemId, StoreKind, StoreQuery, StoreSort,
};

const GB: u64 = 456577;

fn seed(env: &StoreEnv) {
    sql(&env.dir)
        .execute_batch(
            "INSERT INTO store_crosshairs (gb_id, name, author, fetched_at) VALUES (456577, 'Kunai', 'vex', 'x');",
        )
        .unwrap();
}

fn seed_crosshair(env: &StoreEnv, id: &str, member: Option<&str>, size: Option<i64>) {
    sql(&env.dir)
        .execute(
            "INSERT INTO library_crosshairs (id, folder_name, name, source_type, created_at, source,
                 store_gb_id, store_member, store_pack_size)
             VALUES (?1, ?1, ?1, 'vtf', 'x', 'store', 456577, ?2, ?3)",
            rusqlite::params![id, member, size],
        )
        .unwrap();
}

fn card(env: &StoreEnv) -> StoreCard {
    env.client
        .store_cards(
            StoreKind::Crosshairs,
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
async fn a_partly_held_crosshair_pack_shows_its_share() {
    let env = store_env().await;
    seed(&env);
    seed_crosshair(&env, "a", Some("x/a.vtf"), Some(3));
    let shown = card(&env);
    assert!(shown.in_library);
    assert_eq!(share(shown.partly_in_library), Some((1, 3)));
    assert_eq!(
        share(
            env.client
                .pack_share(StoreKind::Crosshairs, GbId::new(GB))
                .unwrap()
        ),
        Some((1, 3))
    );
    assert_eq!(
        env.client
            .pack_share(StoreKind::GameBananaHuds, GbId::new(GB))
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn a_crosshair_with_no_recorded_member_stands_for_the_whole_item() {
    let env = store_env().await;
    seed(&env);
    seed_crosshair(&env, "a", Some("x/a.vtf"), Some(3));
    seed_crosshair(&env, "old", None, None);
    assert_eq!(share(card(&env).partly_in_library), None);
    assert_eq!(
        env.client
            .pack_share(StoreKind::Crosshairs, GbId::new(GB))
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn a_recorded_member_lets_a_download_through_but_an_unrecorded_row_refuses_it() {
    let env = store_env().await;
    seed(&env);
    seed_crosshair(&env, "old", None, None);
    let body = zip_bytes(&[("x/readme.txt", b"x".as_slice())]);
    let file = gb_file(&env, StoreKind::Crosshairs, GB, "x.zip", body, "").await;
    let refused = env
        .client
        .download(StoreKind::Crosshairs, &file, &|_| {})
        .await;
    assert!(
        matches!(refused, Err(DownloadError::AlreadyInLibrary { .. })),
        "{refused:?}"
    );
    sql(&env.dir)
        .execute("DELETE FROM library_crosshairs", [])
        .unwrap();
    seed_crosshair(&env, "a", Some("x/a.vtf"), Some(3));
    // Past the duplicate check, so the empty archive is what fails it.
    let passed = env
        .client
        .download(StoreKind::Crosshairs, &file, &|_| {})
        .await;
    assert!(
        matches!(passed, Err(DownloadError::NoUsableFiles { .. })),
        "{passed:?}"
    );
}
