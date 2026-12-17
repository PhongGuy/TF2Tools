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
async fn every_sort_returns_each_card_s_download_rank() {
    let env = store_env().await;
    seed(&env);
    for sort in [MD, GbAddonSort::Newest, GbAddonSort::MostLiked] {
        let q = GbAddonQuery::new(sort, 60).with_section(section("skins"));
        let mut ranks: Vec<(u64, Option<u32>)> = env
            .client
            .gb_addon_cards(&q)
            .unwrap()
            .iter()
            .map(|c| (c.card.id.get(), c.card.download_rank))
            .collect();
        ranks.sort_unstable();
        assert_eq!(ranks, [(1, Some(1)), (2, Some(2))], "{sort:?}");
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

#[tokio::test]
async fn stored_categories_list_children_a_to_z_without_hidden_ones() {
    let env = store_env().await;
    seed(&env);
    let names = |parent: u32| -> Vec<(u32, String, u64)> {
        env.client
            .gb_addon_categories(parent)
            .unwrap()
            .into_iter()
            .map(|c| (c.id(), c.name().to_owned(), c.items()))
            .collect()
    };
    assert_eq!(names(7951), [(7962, "Scout".to_owned(), 3)]);
    assert_eq!(names(7962), [(8001, "Scattergun".to_owned(), 2)]);
    assert_eq!(names(1644), [(1650, "Menus".to_owned(), 1)]);
    assert_eq!(names(1090), Vec::<(u32, String, u64)>::new());
}

#[tokio::test]
async fn synced_sections_are_those_with_a_finished_walk() {
    let env = store_env().await;
    assert!(env.client.gb_addon_sections_synced().unwrap().is_empty());
    common::set_meta(
        &env.dir,
        "gb_addons_skins_last_synced",
        "2026-12-01T00:00:00.000000+00:00",
    );
    common::set_meta(
        &env.dir,
        "gb_addons_textures_last_synced",
        "2026-12-01T00:00:00.000000+00:00",
    );
    common::set_meta(&env.dir, "gb_addons_guis_sync_page", "4");
    let keys: Vec<&str> = env
        .client
        .gb_addon_sections_synced()
        .unwrap()
        .into_iter()
        .map(AddonSection::key)
        .collect();
    assert_eq!(keys, ["skins", "textures"]);
}

/// 25,190 rows in the probe's section sizes, 9 classes of 20 weapons under Skins.
const BULK: &str = "
    WITH RECURSIVE c(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM c WHERE i < 9)
    INSERT INTO store_gb_addon_categories (category_id, name, parent_id, section)
        SELECT 7000 + i, 'Class ' || i, 7951, 'skins' FROM c;
    WITH RECURSIVE w(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM w WHERE i < 179)
    INSERT INTO store_gb_addon_categories (category_id, name, parent_id, section)
        SELECT 8000 + i, 'Weapon ' || i, 7001 + i / 20, 'skins' FROM w;
    WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 25190)
    INSERT INTO store_gb_addons (gb_id, section, name, author, like_count, date_added,
        category_id, download_rank, mature, tags_json, fetched_at)
    SELECT i,
        CASE WHEN i <= 20160 THEN 'skins' WHEN i <= 22894 THEN 'guis' WHEN i <= 24262 THEN 'effects'
             WHEN i <= 24894 THEN 'gamefiles' ELSE 'textures' END,
        'Addon ' || i, 'author ' || (i % 700), (i * 7919) % 5000, 1500000000 + i * 37,
        CASE WHEN i <= 20160 THEN 8000 + i % 180 WHEN i % 10 = 0 THEN 1649 ELSE NULL END,
        CASE WHEN i <= 20160 THEN i WHEN i <= 22894 THEN i - 20160 WHEN i <= 24262 THEN i - 22894
             WHEN i <= 24894 THEN i - 24262 ELSE i - 24894 END,
        i % 40 = 0, '[\"Pack\"]', 'x'
    FROM n;
    ANALYZE;
";

/// The median of 25 timed runs of `f`, in milliseconds, after one warm-up run.
fn median_ms(mut f: impl FnMut()) -> f64 {
    f();
    let mut runs: Vec<f64> = (0..25)
        .map(|_| {
            let start = std::time::Instant::now();
            f();
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    runs.sort_by(f64::total_cmp);
    runs[runs.len() / 2]
}

#[tokio::test]
#[ignore = "timing; run with --release -- --ignored --nocapture"]
async fn add_on_pages_read_under_50_ms_at_25k_rows() {
    let env = store_env().await;
    let size = |dir: &tf2tools_core::DataDir| -> i64 {
        sql(dir)
            .query_row(
                "SELECT page_count * page_size FROM pragma_page_count(), pragma_page_size()",
                [],
                |r| r.get(0),
            )
            .unwrap()
    };
    let before = size(&env.dir);
    sql(&env.dir).execute_batch(BULK).unwrap();
    println!("db_growth_bytes={}", size(&env.dir) - before);
    let skins = || GbAddonQuery::new(MD, 60).with_section(section("skins"));
    let deep = env
        .client
        .gb_addon_cards(&GbAddonQuery::new(MD, 12000))
        .unwrap();
    let deep_cursor = deep.last().unwrap().cursor.clone();
    let cases = [
        ("all_rank", GbAddonQuery::new(MD, 60)),
        (
            "all_rank_deep",
            GbAddonQuery::new(MD, 60).with_after(deep_cursor),
        ),
        ("all_newest", GbAddonQuery::new(GbAddonSort::Newest, 60)),
        ("all_liked", GbAddonQuery::new(GbAddonSort::MostLiked, 60)),
        (
            "guis_rank",
            GbAddonQuery::new(MD, 60).with_section(section("guis")),
        ),
        ("skins_class", skins().with_category(Some(7003))),
        ("skins_weapon", skins().with_category(Some(8100))),
        ("search_rare", GbAddonQuery::new(MD, 60).with_search("zq")),
        (
            "search_common",
            GbAddonQuery::new(MD, 60).with_search("Addon 1"),
        ),
        ("tag", GbAddonQuery::new(MD, 60).with_tag("Pack")),
    ];
    for (name, q) in &cases {
        let page = median_ms(|| {
            env.client.gb_addon_cards(q).unwrap();
        });
        let count_ms = median_ms(|| {
            env.client.gb_addon_count(q).unwrap();
        });
        let rows = env.client.gb_addon_count(q).unwrap();
        println!("case={name} page_median_ms={page:.3} count_median_ms={count_ms:.3} rows={rows}");
        assert!(page < 50.0, "{name}: page {page} ms");
    }
}
