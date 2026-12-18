//! Store favorites: their keys, their snapshot, and what a sync, a prune or a library delete leaves.

use crate::common;

use common::{StoreEnv, hours_ago, sql, store_env, store_fixture};
use tf2tools_core::{
    AddonName, AddonSection, Favorite, GbId, StoreItemId, StoreKind, StoreQuery, StoreSort,
    SyncProgress,
};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, ResponseTemplate};

fn gb(id: u64) -> StoreItemId {
    StoreItemId::GameBanana(GbId::new(id))
}

const FLAT: &str = "mastercomfig-addon-flat-mouse.vpk";

/// Store sound `id`, synced two hours ago so a complete sync prunes it unless it is listed again.
fn seed_sound(env: &StoreEnv, id: i64, name: &str) {
    sql(&env.dir)
        .execute(
            "INSERT INTO store_sounds (gb_id, name, author, profile_url, fetched_at)
             VALUES (?1, ?2, 'vex', 'https://gamebanana.com/sounds/' || ?1, ?3)",
            (id, name, hours_ago(2)),
        )
        .unwrap();
}

fn seed_crosshair(env: &StoreEnv, id: i64) {
    sql(&env.dir)
        .execute(
            "INSERT INTO store_crosshairs (gb_id, name, fetched_at) VALUES (?1, 'Dot', 'x')",
            [id],
        )
        .unwrap();
}

fn seed_addon(env: &StoreEnv) {
    sql(&env.dir)
        .execute(
            "INSERT INTO store_addons (asset_name, display_name, download_url, file_size, release_tag, fetched_at)
             VALUES (?1, 'Flat Mouse', 'https://github.com/x/flat.vpk', 2355, '9.100.1', 'x')",
            [FLAT],
        )
        .unwrap();
}

/// Stars `kind`'s card `id` as a grid would.
fn star(env: &StoreEnv, kind: StoreKind, id: u64) {
    let cards = env
        .client
        .store_cards(kind, &StoreQuery::new(StoreSort::Newest, 100))
        .unwrap();
    let card = cards.iter().find(|c| c.id == gb(id)).expect("the card");
    env.client
        .favorite(&Favorite::from_card(kind, card))
        .unwrap();
}

fn starred(env: &StoreEnv, kind: StoreKind) -> Vec<StoreItemId> {
    env.client
        .favorites(kind)
        .unwrap()
        .iter()
        .map(|f| f.id().clone())
        .collect()
}

/// The recorded first sounds page, claiming exactly its three rows so the sync confirms its end.
async fn mount_complete_sounds(env: &StoreEnv) {
    let mut page: serde_json::Value =
        serde_json::from_slice(&store_fixture("gb-sounds-page1.json")).unwrap();
    page["_aMetadata"]["_nRecordCount"] = 3.into();
    page["_aMetadata"]["_bIsComplete"] = false.into();
    Mock::given(method("GET"))
        .and(path("/apiv11/Sound/Index"))
        .and(query_param("_nPage", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page))
        .mount(&env.server)
        .await;
}

#[tokio::test]
async fn a_favorite_survives_a_sync_that_rewrites_and_prunes_store_rows() {
    let env = store_env().await;
    seed_sound(&env, 1, "stale");
    seed_sound(&env, 53978, "old name");
    star(&env, StoreKind::Sounds, 1);
    star(&env, StoreKind::Sounds, 53978);
    mount_complete_sounds(&env).await;
    env.client
        .sync(StoreKind::Sounds, true, &|_: SyncProgress| {})
        .await
        .unwrap();
    let row: i64 = sql(&env.dir)
        .query_row(
            "SELECT COUNT(*) FROM store_sounds WHERE gb_id = 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(row, 0, "the sync pruned the unlisted row");
    let mut ids = starred(&env, StoreKind::Sounds);
    ids.sort_by_key(|id| format!("{id:?}"));
    assert_eq!(ids, [gb(1), gb(53978)]);
    let names: Vec<String> = env
        .client
        .favorites(StoreKind::Sounds)
        .unwrap()
        .iter()
        .map(|f| f.name().to_owned())
        .collect();
    assert!(names.contains(&"stale".to_owned()), "{names:?}");
}

#[tokio::test]
async fn a_favorite_survives_deleting_the_downloaded_copy() {
    let env = store_env().await;
    seed_sound(&env, 7, "Ding");
    let conn = sql(&env.dir);
    conn.execute(
        "INSERT INTO library_sounds (id, folder_name, name, original_filename, source, store_gb_id, created_at)
         VALUES ('s7', 'ding', 'Ding', 'ding.wav', 'gamebanana', 7, 'x')",
        [],
    )
    .unwrap();
    star(&env, StoreKind::Sounds, 7);
    conn.execute("DELETE FROM library_sounds WHERE id = 's7'", [])
        .unwrap();
    assert_eq!(starred(&env, StoreKind::Sounds), [gb(7)]);
}

#[tokio::test]
async fn unfavorite_removes_one_row_and_says_whether_it_was_there() {
    let env = store_env().await;
    seed_sound(&env, 7, "Ding");
    seed_sound(&env, 8, "Boom");
    star(&env, StoreKind::Sounds, 7);
    star(&env, StoreKind::Sounds, 8);
    assert!(env.client.unfavorite(StoreKind::Sounds, &gb(7)).unwrap());
    assert!(!env.client.unfavorite(StoreKind::Sounds, &gb(7)).unwrap());
    assert_eq!(starred(&env, StoreKind::Sounds), [gb(8)]);
}

#[tokio::test]
async fn starring_twice_keeps_one_row_and_its_first_time() {
    let env = store_env().await;
    seed_sound(&env, 7, "Ding");
    star(&env, StoreKind::Sounds, 7);
    let first = env.client.favorites(StoreKind::Sounds).unwrap()[0].added_at();
    assert!(first > 0);
    star(&env, StoreKind::Sounds, 7);
    let all = env.client.favorites(StoreKind::Sounds).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].added_at(), first);
    assert_eq!(
        all[0].profile_url(),
        "https://gamebanana.com/sounds/7",
        "filled from the row"
    );
    assert_eq!(all[0].author(), "vex");
}

#[tokio::test]
async fn the_same_id_in_two_stores_is_two_favorites() {
    let env = store_env().await;
    seed_sound(&env, 7, "Ding");
    seed_crosshair(&env, 7);
    star(&env, StoreKind::Sounds, 7);
    star(&env, StoreKind::Crosshairs, 7);
    assert!(
        env.client
            .unfavorite(StoreKind::Crosshairs, &gb(7))
            .unwrap()
    );
    assert_eq!(starred(&env, StoreKind::Sounds), [gb(7)]);
    assert!(starred(&env, StoreKind::Crosshairs).is_empty());
}

#[tokio::test]
async fn a_mastercomfig_name_and_a_gamebanana_addon_id_never_collide() {
    let env = store_env().await;
    seed_addon(&env);
    let item = env.client.store_items(StoreKind::Addons).unwrap().remove(0);
    env.client
        .favorite(&Favorite::from_item(StoreKind::Addons, &item))
        .unwrap();
    let textures = AddonSection::by_key("textures").unwrap();
    let gb_addon = Favorite::gb_addon(
        textures,
        GbId::new(7),
        "Skin",
        "vex",
        None,
        "https://gamebanana.com/mods/7",
        true,
    );
    env.client.favorite(&gb_addon).unwrap();
    let all = env.client.favorites(StoreKind::Addons).unwrap();
    assert_eq!(all.len(), 2);
    let named = StoreItemId::Addon(AddonName::new(FLAT).unwrap());
    let flat = all
        .iter()
        .find(|f| *f.id() == named)
        .expect("mastercomfig row");
    assert_eq!(flat.addon_card(), None);
    let skin = all
        .iter()
        .find(|f| *f.id() == gb(7))
        .expect("GameBanana row");
    assert_eq!((skin.section(), skin.mature()), (Some(textures), true));
    let card = skin.addon_card().expect("a GB add-on card");
    assert_eq!(
        (card.id, card.name.as_str(), card.mature),
        (GbId::new(7), "Skin", true)
    );
    assert!(env.client.unfavorite(StoreKind::Addons, &gb(7)).unwrap());
    assert_eq!(starred(&env, StoreKind::Addons), [named]);
}

#[tokio::test]
async fn a_map_favorite_round_trips_its_maps_section_and_mature() {
    let env = store_env().await;
    let map = Favorite::gb_addon(
        AddonSection::MAPS,
        GbId::new(42),
        "cp_alpha",
        "vex",
        Some("https://images.gamebanana.com/a.jpg".into()),
        "https://gamebanana.com/mods/42",
        true,
    );
    env.client.favorite(&map).unwrap();
    let stored: (String, String, String, String, bool) = sql(&env.dir)
        .query_row(
            "SELECT kind, source, item_key, section, mature FROM store_favorites",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .unwrap();
    assert_eq!(
        stored,
        (
            "addons".into(),
            "gb".into(),
            "42".into(),
            "maps".into(),
            true
        )
    );
    let all = env.client.favorites(StoreKind::Addons).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(*all[0].id(), gb(42));
    assert_eq!(
        (all[0].section(), all[0].mature()),
        (Some(AddonSection::MAPS), true)
    );
    assert_eq!(
        (all[0].name(), all[0].author(), all[0].thumbnail_url()),
        (
            "cp_alpha",
            "vex",
            Some("https://images.gamebanana.com/a.jpg")
        )
    );
    assert_eq!(all[0].profile_url(), "https://gamebanana.com/mods/42");
}

#[tokio::test]
async fn favorite_copies_the_download_fields_from_the_store_row() {
    let env = store_env().await;
    seed_addon(&env);
    sql(&env.dir)
        .execute(
            "INSERT INTO store_huds (hud_id, name, author, repo, hash, data_json, fetched_at)
             VALUES ('rayshud', 'rayshud', 'raysfire', 'https://github.com/a/b', 'h1', '{}', 'x')",
            [],
        )
        .unwrap();
    for kind in [StoreKind::Addons, StoreKind::CuratedHuds] {
        let item = env.client.store_items(kind).unwrap().remove(0);
        env.client
            .favorite(&Favorite::from_item(kind, &item))
            .unwrap();
    }
    let row = |key: &str| -> (Option<String>, Option<i64>, Option<String>) {
        sql(&env.dir)
            .query_row(
                "SELECT download_url, file_size, release_tag FROM store_favorites WHERE item_key = ?1",
                [key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap()
    };
    assert_eq!(
        row(FLAT),
        (
            Some("https://github.com/x/flat.vpk".into()),
            Some(2355),
            Some("9.100.1".into())
        )
    );
    assert_eq!(
        row("rayshud"),
        (
            Some("https://github.com/a/b/archive/h1.zip".into()),
            None,
            None
        )
    );
    let curated = env.client.favorites(StoreKind::CuratedHuds).unwrap();
    assert_eq!(curated[0].profile_url(), "https://github.com/a/b");
}

#[tokio::test]
async fn the_table_refuses_an_unknown_source() {
    let env = store_env().await;
    let err = sql(&env.dir).execute(
        "INSERT INTO store_favorites (kind, source, item_key, name, added_at)
         VALUES ('sounds', 'web', '1', 'x', 1)",
        [],
    );
    assert!(err.is_err());
}
