//! Favorites-only pages, missing favorites and the snapshot download fallback.

use crate::common;

use common::{StoreEnv, set_meta, sql, store_env};
use tf2tools_core::{
    AddonName, AddonSection, Favorite, FilesError, GbId, StoreItemId, StoreKind, StoreQuery,
    StoreSort,
};

fn gb(id: u64) -> StoreItemId {
    StoreItemId::GameBanana(GbId::new(id))
}

/// Sounds 1-6 (likes = id); 2, 3, 4 and 6 starred.
async fn starred_sounds() -> StoreEnv {
    let env = store_env().await;
    let rows: [(i64, &str, &str, &str); 6] = [
        (1, "Ding", "hitsound", r#"["Pack"]"#),
        (2, "Boom", "killsound", r#"["Pack"]"#),
        (3, "Ding Dong", "hitsound", "[]"),
        (4, "Ding Pack", "hitsound", r#"["Pack"]"#),
        (5, "Hum", "sound", "[]"),
        (6, "Ding Six", "killsound", r#"["Pack"]"#),
    ];
    let conn = sql(&env.dir);
    for (id, name, category, tags) in rows {
        conn.execute(
            "INSERT INTO store_sounds (gb_id, name, category, tags_json, like_count, fetched_at)
             VALUES (?1, ?2, ?3, ?4, ?1, 'x')",
            (id, name, category, tags),
        )
        .unwrap();
    }
    let cards = env
        .client
        .store_cards(
            StoreKind::Sounds,
            &StoreQuery::new(StoreSort::MostLiked, 100),
        )
        .unwrap();
    for card in cards
        .iter()
        .filter(|c| [gb(2), gb(3), gb(4), gb(6)].contains(&c.id))
    {
        env.client
            .favorite(&Favorite::from_card(StoreKind::Sounds, card))
            .unwrap();
    }
    env
}

fn ids(env: &StoreEnv, q: &StoreQuery) -> Vec<StoreItemId> {
    let page = env.client.store_cards(StoreKind::Sounds, q).unwrap();
    page.into_iter().map(|c| c.id).collect()
}

fn fav() -> StoreQuery {
    StoreQuery::new(StoreSort::MostLiked, 100).with_favorites_only(true)
}

#[tokio::test]
async fn a_favorites_page_and_its_count_hold_only_starred_rows() {
    let env = starred_sounds().await;
    let first = env
        .client
        .store_cards(
            StoreKind::Sounds,
            &StoreQuery::new(StoreSort::MostLiked, 2).with_favorites_only(true),
        )
        .unwrap();
    assert_eq!(
        first.iter().map(|c| c.id.clone()).collect::<Vec<_>>(),
        [gb(6), gb(4)]
    );
    let next = StoreQuery::new(StoreSort::MostLiked, 2)
        .with_favorites_only(true)
        .with_after(first[1].cursor.clone());
    assert_eq!(ids(&env, &next), [gb(3), gb(2)]);
    assert_eq!(
        env.client.store_count(StoreKind::Sounds, &fav()).unwrap(),
        4
    );
    assert_eq!(
        ids(&env, &StoreQuery::new(StoreSort::MostLiked, 100)).len(),
        6
    );
}

#[tokio::test]
async fn favorites_and_with_search_category_and_tag() {
    let env = starred_sounds().await;
    let cases: [(StoreQuery, Vec<StoreItemId>); 4] = [
        (fav().with_search("ding"), vec![gb(6), gb(4), gb(3)]),
        (fav().with_category("hitsound"), vec![gb(4), gb(3)]),
        (fav().with_tag("Pack"), vec![gb(6), gb(4), gb(2)]),
        (
            fav()
                .with_search("ding")
                .with_category("hitsound")
                .with_tag("Pack"),
            vec![gb(4)],
        ),
    ];
    for (q, want) in cases {
        assert_eq!(ids(&env, &q), want, "{q:?}");
        let count = env.client.store_count(StoreKind::Sounds, &q).unwrap();
        assert_eq!(count, want.len() as u64, "{q:?}");
    }
}

#[tokio::test]
async fn another_stores_favorite_does_not_leak_into_the_page() {
    let env = starred_sounds().await;
    sql(&env.dir)
        .execute(
            "INSERT INTO store_favorites (kind, source, item_key, name, added_at)
             VALUES ('crosshairs', 'gb', '5', 'Dot', 1)",
            [],
        )
        .unwrap();
    assert!(!ids(&env, &fav()).contains(&gb(5)));
}

#[tokio::test]
async fn missing_favorites_wait_for_the_first_sync_and_follow_search() {
    let env = starred_sounds().await;
    sql(&env.dir)
        .execute("DELETE FROM store_sounds WHERE gb_id = 3", [])
        .unwrap();
    assert!(
        env.client
            .missing_favorites(StoreKind::Sounds, None)
            .unwrap()
            .is_empty()
    );
    set_meta(
        &env.dir,
        "sounds_last_synced",
        "2026-11-29T00:00:00.000000+00:00",
    );
    let missing = env
        .client
        .missing_favorites(StoreKind::Sounds, None)
        .unwrap();
    assert_eq!(
        missing.iter().map(|f| f.id().clone()).collect::<Vec<_>>(),
        [gb(3)]
    );
    assert_eq!(missing[0].name(), "Ding Dong");
    assert_eq!(
        env.client
            .missing_favorites(StoreKind::Sounds, Some("dong"))
            .unwrap()
            .len(),
        1
    );
    assert!(
        env.client
            .missing_favorites(StoreKind::Sounds, Some("zz"))
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn addon_and_curated_missing_favorites_use_their_own_keys() {
    let env = store_env().await;
    let flat = "mastercomfig-addon-flat-mouse.vpk";
    let conn = sql(&env.dir);
    conn.execute(
        "INSERT INTO store_addons (asset_name, display_name, download_url, file_size, release_tag, fetched_at)
         VALUES (?1, 'Flat Mouse', 'https://github.com/x/flat.vpk', 2355, '9.100.1', 'x')",
        [flat],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO store_huds (hud_id, name, author, repo, hash, data_json, fetched_at)
         VALUES ('gonehud', 'GoneHUD', 'a', 'https://github.com/a/gone', 'h1', '{}', 'x')",
        [],
    )
    .unwrap();
    for kind in [StoreKind::Addons, StoreKind::CuratedHuds] {
        let item = env.client.store_items(kind).unwrap().remove(0);
        env.client
            .favorite(&Favorite::from_item(kind, &item))
            .unwrap();
    }
    let textures = AddonSection::by_key("textures").unwrap();
    let skin = Favorite::gb_addon(textures, GbId::new(7), "Skin", "vex", None, "", false);
    env.client.favorite(&skin).unwrap();
    conn.execute_batch("DELETE FROM store_addons; DELETE FROM store_huds;")
        .unwrap();
    set_meta(&env.dir, "addons_last_synced", "x");
    set_meta(&env.dir, "curated_last_synced", "x");
    let addons = env
        .client
        .missing_favorites(StoreKind::Addons, None)
        .unwrap();
    let named = StoreItemId::Addon(AddonName::new(flat).unwrap());
    assert_eq!(
        addons.iter().map(|f| f.id().clone()).collect::<Vec<_>>(),
        std::slice::from_ref(&named)
    );
    let curated = env
        .client
        .missing_favorites(StoreKind::CuratedHuds, None)
        .unwrap();
    assert_eq!(curated[0].id(), &StoreItemId::Curated("gonehud".into()));

    let files = env
        .client
        .item_files(StoreKind::Addons, &named)
        .await
        .unwrap();
    assert_eq!(
        (files[0].file_name(), files[0].url(), files[0].size()),
        (flat, "https://github.com/x/flat.vpk", Some(2355))
    );
    let gone = StoreItemId::Curated("gonehud".into());
    let files = env
        .client
        .item_files(StoreKind::CuratedHuds, &gone)
        .await
        .unwrap();
    assert_eq!(
        (files[0].file_name(), files[0].url()),
        ("gonehud.zip", "https://github.com/a/gone/archive/h1.zip")
    );
    let never = StoreItemId::Curated("never".into());
    let err = env
        .client
        .item_files(StoreKind::CuratedHuds, &never)
        .await
        .unwrap_err();
    assert!(matches!(err, FilesError::NotInStore { .. }), "{err:?}");
}
