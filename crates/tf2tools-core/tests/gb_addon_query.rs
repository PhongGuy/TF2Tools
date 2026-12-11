//! Paged reads of the synced GameBanana add-on catalogue.

use crate::common;

use common::{StoreEnv, sql, store_env};
use tf2tools_core::{AddonSection, GbAddonCard, GbAddonQuery, GbAddonSort, GbId};

const MD: GbAddonSort = GbAddonSort::MostDownloaded;

fn section(key: &str) -> Option<AddonSection> {
    Some(AddonSection::by_key(key).unwrap())
}

fn seed(env: &StoreEnv) {
    sql(&env.dir)
        .execute_batch(
            r#"
        INSERT INTO store_gb_addon_categories (category_id, name, parent_id, section) VALUES
            (7962, 'Scout', 7951, 'skins'), (8001, 'Scattergun', 7962, 'skins'),
            (1649, 'HUDs', 1644, 'guis'), (9001, 'HUD bits', 1649, 'guis'),
            (1650, 'Menus', 1644, 'guis'), (1105, 'Crosshairs', 1090, 'effects');
        INSERT INTO store_gb_addons (gb_id, section, name, author, like_count, date_added,
            category_id, category_name, download_rank, obsolete, mature, profile_url, tags_json,
            fetched_at) VALUES
            (1, 'skins', 'Scout Pack', 'vex', 5, 100, 7962, 'Scout', 1, 0, 0, '', '[]', 'x'),
            (2, 'skins', 'Scattergun Neon', 'mira', 9, 300, 8001, 'Scattergun', 2, 0, 0, '', '[]', 'x'),
            (3, 'skins', 'Mature Skin', 'odd', 1, 50, 8001, 'Scattergun', 3, 0, 1, '', '[]', 'x'),
            (4, 'guis', 'Menu Pack', 'vex', 7, 200, 1650, 'Menus', 1, 0, 0, '', '[]', 'x'),
            (5, 'guis', 'Some HUD', 'zed', 50, 400, 1649, 'HUDs', 2, 0, 0, '', '[]', 'x'),
            (6, 'guis', 'HUD bit', 'zed', 40, 410, 9001, 'HUD bits', 3, 0, 0, '', '[]', 'x'),
            (7, 'effects', 'Crosshair X', 'q', 30, 420, 1105, 'Crosshairs', 1, 0, 0, '', '[]', 'x'),
            (8, 'effects', 'Muzzle 100%', 'q_t', 1, 250, NULL, NULL, 2, 1, 0,
                'https://gamebanana.com/mods/8x', '["Pack"]', 'x'),
            (9, 'textures', 'Wall', 'zed', 1, 150, NULL, NULL, 1, 0, 0, '', '[]', 'x');
        INSERT INTO store_favorites (kind, source, item_key, name, added_at) VALUES
            ('addons', 'gb', '4', 'Menu Pack', 0), ('addons', 'gb', '5', 'Some HUD', 0),
            ('huds_gb', 'gb', '1', 'other store', 0);
    "#,
        )
        .unwrap();
}

fn ids(cards: &[GbAddonCard]) -> Vec<u64> {
    cards.iter().map(|c| c.card.id.get()).collect()
}

fn read(env: &StoreEnv, q: &GbAddonQuery) -> Vec<u64> {
    ids(&env.client.gb_addon_cards(q).unwrap())
}

fn count(env: &StoreEnv, q: &GbAddonQuery) -> u64 {
    env.client.gb_addon_count(q).unwrap()
}

/// Every page of `q`, each continuing after the last card of the one before.
fn pages(env: &StoreEnv, mut q: GbAddonQuery) -> Vec<Vec<u64>> {
    let mut out = Vec::new();
    loop {
        let cards = env.client.gb_addon_cards(&q).unwrap();
        out.push(ids(&cards));
        let Some(last) = cards.last() else { return out };
        q = q.clone().with_after(last.cursor.clone());
        assert!(out.len() < 10, "paging never ended: {out:?}");
    }
}

#[tokio::test]
async fn all_sections_merge_by_rank_and_never_show_huds_or_crosshairs() {
    let env = store_env().await;
    seed(&env);
    assert_eq!(read(&env, &GbAddonQuery::new(MD, 60)), [9, 4, 1, 8, 2]);
    assert_eq!(
        read(&env, &GbAddonQuery::new(MD, 60).with_mature(true)),
        [9, 4, 1, 8, 2, 3]
    );
    assert_eq!(
        read(&env, &GbAddonQuery::new(GbAddonSort::Newest, 60)),
        [2, 8, 4, 9, 1]
    );
    assert_eq!(
        read(&env, &GbAddonQuery::new(GbAddonSort::MostLiked, 60)),
        [2, 4, 1, 9, 8]
    );
    assert_eq!(count(&env, &GbAddonQuery::new(MD, 60)), 5);
    assert_eq!(count(&env, &GbAddonQuery::new(MD, 60).with_mature(true)), 6);
}

#[tokio::test]
async fn a_section_and_a_category_through_its_parent_narrow_the_page() {
    let env = store_env().await;
    seed(&env);
    let skins = GbAddonQuery::new(MD, 60).with_section(section("skins"));
    assert_eq!(read(&env, &skins), [1, 2]);
    assert_eq!(
        read(&env, &skins.clone().with_category(Some(7962))),
        [1, 2],
        "Scout and its weapons"
    );
    assert_eq!(read(&env, &skins.clone().with_category(Some(8001))), [2]);
    assert_eq!(
        count(&env, &skins.with_category(Some(8001)).with_mature(true)),
        2
    );
    let guis = GbAddonQuery::new(MD, 60).with_section(section("guis"));
    assert_eq!(read(&env, &guis), [4]);
    assert_eq!(
        read(&env, &guis.clone().with_category(Some(1649))),
        Vec::<u64>::new()
    );
    assert_eq!(count(&env, &guis), 1);
}

#[tokio::test]
async fn search_tag_and_favorites_filter_across_sections() {
    let env = store_env().await;
    seed(&env);
    let q = || GbAddonQuery::new(MD, 60);
    assert_eq!(read(&env, &q().with_search("NEON")), [2]);
    assert_eq!(
        read(&env, &q().with_search("100%")),
        [8],
        "wildcards match literally"
    );
    assert_eq!(
        read(&env, &q().with_search("vex")),
        [4, 1],
        "author matches too"
    );
    assert_eq!(
        read(&env, &q().with_search("HUD")),
        Vec::<u64>::new(),
        "hidden rows stay hidden"
    );
    assert_eq!(
        read(&env, &q().with_search("   ")),
        [9, 4, 1, 8, 2],
        "blank is no filter"
    );
    assert_eq!(read(&env, &q().with_tag("Pack")), [8]);
    assert_eq!(read(&env, &q().with_favorites_only(true)), [4]);
    assert_eq!(count(&env, &q().with_search("vex")), 2);
}

#[tokio::test]
async fn every_sort_pages_by_its_cursor_without_gaps_or_repeats() {
    let env = store_env().await;
    seed(&env);
    assert_eq!(
        pages(&env, GbAddonQuery::new(MD, 2)),
        [vec![9, 4], vec![1, 8], vec![2], vec![]]
    );
    assert_eq!(
        pages(&env, GbAddonQuery::new(GbAddonSort::Newest, 2)),
        [vec![2, 8], vec![4, 9], vec![1], vec![]]
    );
    assert_eq!(
        pages(&env, GbAddonQuery::new(GbAddonSort::MostLiked, 2)),
        [vec![2, 4], vec![1, 9], vec![8], vec![]]
    );
}

#[tokio::test]
async fn a_card_carries_its_section_flags_tags_and_profile() {
    let env = store_env().await;
    seed(&env);
    let cards = env
        .client
        .gb_addon_cards(&GbAddonQuery::new(MD, 60))
        .unwrap();
    let muzzle = cards.iter().find(|c| c.card.id == GbId::new(8)).unwrap();
    assert_eq!(muzzle.section, AddonSection::by_key("effects").unwrap());
    assert!(muzzle.card.obsolete && !muzzle.card.mature);
    assert_eq!(muzzle.card.tags, ["Pack"]);
    assert_eq!(muzzle.card.profile_url, "https://gamebanana.com/mods/8x");
    assert_eq!(muzzle.card.category_id, None);
    let scout = cards.iter().find(|c| c.card.id == GbId::new(1)).unwrap();
    assert_eq!(scout.card.profile_url, "https://gamebanana.com/mods/1");
    assert_eq!(
        (scout.card.category_id, scout.card.category_name.as_deref()),
        (Some(7962), Some("Scout"))
    );
    assert_eq!(
        (
            scout.card.author.as_str(),
            scout.card.like_count,
            scout.card.date_added
        ),
        ("vex", 5, 100)
    );
}
