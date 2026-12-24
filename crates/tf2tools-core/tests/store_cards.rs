//! Paged store reads: sorts, keyset cursors, search, category, counts and single items.

use crate::common;

use common::{sql, temp_data_dir};
use tempfile::TempDir;
use tf2tools_core::{
    Database, Endpoints, GbId, QueryError, StoreCard, StoreClient, StoreItemId, StoreKind,
    StoreQuery, StoreSort,
};

const SEED: &str = r#"
    INSERT INTO store_sounds (gb_id, name, author, category, thumbnail_url, like_count,
        view_count, tags_json, date_added, fetched_at) VALUES
        (1, 'Alpha Ding', 'ann', 'hitsound', 'https://images.gamebanana.com/img/av/1.png', 50, 10, '["Resolution: 1920x1080"]', 1000, 'x'),
        (2, 'Beta Boom', 'bob', 'killsound', NULL, 50, 30, '[]', 3000, 'x'),
        (3, 'Gamma', 'Cara_x', 'sound', NULL, 70, 20, 'not json', 2000, 'x'),
        (4, 'Delta 100%', 'dan', 'hitsound', NULL, 10, 40, '[]', 4000, 'x'),
        (5, 'Epsilon', 'eve', 'sound', NULL, 0, 0, '[]', 5000, 'x');
    INSERT INTO library_sounds (id, folder_name, name, original_filename, source, store_gb_id,
        sound_type, created_at) VALUES ('s2', 'beta', 'Beta', 'b.wav', 'store', 2, 'wav', 'x');
    INSERT INTO store_crosshairs (gb_id, name, author, thumbnail_url, like_count, view_count,
        date_added, fetched_at) VALUES
        (10, 'Dot', 'vex', 'https://images.gamebanana.com/img/ss/mods/100-90_a.jpg', 5, 1, 10, 'x'),
        (11, 'Cross', 'vex', NULL, 9, 2, 20, 'x');
    INSERT INTO library_crosshairs (id, folder_name, name, source_type, source, store_gb_id,
        created_at) VALUES ('c10', 'dot', 'Dot', 'vtf', 'store', 10, 'x');
    INSERT INTO store_huds_gb (gb_id, name, author, like_count, view_count, date_added, fetched_at)
        VALUES (20, 'DarHUD', 'DarSitam', 445, 9, 1, 'x');
    INSERT INTO store_huds (hud_id, name, author, repo, hash, data_json, fetched_at) VALUES
        ('rayshud', 'rayshud', 'raysfire', 'https://github.com/raysfire/rayshud', 'a22e', '{}', 'x');
"#;

fn env() -> (TempDir, StoreClient) {
    env_with("")
}

/// A fresh store holding SEED, then `extra` run on the same database.
fn env_with(extra: &str) -> (TempDir, StoreClient) {
    let (tmp, dir) = temp_data_dir();
    let client = StoreClient::new(
        Database::open(&dir).unwrap(),
        dir.clone(),
        Endpoints::default(),
    );
    let conn = sql(&dir);
    conn.execute_batch(SEED).unwrap();
    conn.execute_batch(extra).unwrap();
    (tmp, client)
}

fn ids(cards: &[StoreCard]) -> Vec<u64> {
    cards
        .iter()
        .map(|c| match &c.id {
            StoreItemId::GameBanana(id) => id.get(),
            other => panic!("{other:?}"),
        })
        .collect()
}

fn sounds(client: &StoreClient, q: &StoreQuery) -> Vec<u64> {
    ids(&client.store_cards(StoreKind::Sounds, q).unwrap())
}

#[test]
fn each_sort_orders_by_its_key_then_newest_id() {
    let (_tmp, client) = env();
    assert_eq!(
        sounds(&client, &StoreQuery::new(StoreSort::MostLiked, 60)),
        [3, 2, 1, 4, 5]
    );
    assert_eq!(
        sounds(&client, &StoreQuery::new(StoreSort::MostViewed, 60)),
        [4, 2, 3, 1, 5]
    );
    assert_eq!(
        sounds(&client, &StoreQuery::new(StoreSort::Newest, 60)),
        [5, 4, 2, 3, 1]
    );
}

#[test]
fn keyset_pages_continue_after_the_last_card_through_ties() {
    let (_tmp, client) = env();
    for (sort, expected) in [
        (
            StoreSort::MostLiked,
            vec![vec![3, 2], vec![1, 4], vec![5], vec![]],
        ),
        (
            StoreSort::Newest,
            vec![vec![5, 4], vec![2, 3], vec![1], vec![]],
        ),
    ] {
        let mut q = StoreQuery::new(sort, 2);
        for page in expected {
            let cards = client.store_cards(StoreKind::Sounds, &q).unwrap();
            assert_eq!(ids(&cards), page, "{sort:?}");
            if let Some(last) = cards.last() {
                q = q.clone().with_after(last.cursor.clone());
            }
        }
    }
}

#[test]
fn search_matches_name_or_author_literally_and_ignores_case() {
    let (_tmp, client) = env();
    let q = |text: &str| StoreQuery::new(StoreSort::MostLiked, 60).with_search(text);
    assert_eq!(sounds(&client, &q("ding")), [1]);
    assert_eq!(sounds(&client, &q("BOB")), [2]);
    assert_eq!(sounds(&client, &q("_")), [3]);
    assert_eq!(sounds(&client, &q("100%")), [4]);
    assert_eq!(sounds(&client, &q("  ")), [3, 2, 1, 4, 5]);
}

#[test]
fn category_filters_sounds_and_keeps_the_sort() {
    let (_tmp, client) = env();
    let liked = StoreQuery::new(StoreSort::MostLiked, 60).with_category("hitsound");
    assert_eq!(sounds(&client, &liked), [1, 4]);
    let viewed = StoreQuery::new(StoreSort::MostViewed, 60).with_category("hitsound");
    assert_eq!(sounds(&client, &viewed), [4, 1]);
}

#[test]
fn count_matches_the_filters_and_ignores_the_cursor() {
    let (_tmp, client) = env();
    let all = StoreQuery::new(StoreSort::MostLiked, 2);
    assert_eq!(client.store_count(StoreKind::Sounds, &all).unwrap(), 5);
    let first = client.store_cards(StoreKind::Sounds, &all).unwrap();
    let after = all.clone().with_after(first[1].cursor.clone());
    assert_eq!(client.store_count(StoreKind::Sounds, &after).unwrap(), 5);
    let hits = all.clone().with_category("hitsound");
    assert_eq!(client.store_count(StoreKind::Sounds, &hits).unwrap(), 2);
    assert_eq!(
        client
            .store_count(StoreKind::Sounds, &all.with_search("_"))
            .unwrap(),
        1
    );
}

#[test]
fn cards_carry_their_columns_and_library_state() {
    let (_tmp, client) = env();
    let cards = client
        .store_cards(
            StoreKind::Sounds,
            &StoreQuery::new(StoreSort::MostLiked, 60),
        )
        .unwrap();
    let alpha = cards.iter().find(|c| c.name == "Alpha Ding").unwrap();
    assert_eq!(alpha.author, "ann");
    assert_eq!(
        alpha.thumbnail_url.as_deref(),
        Some("https://images.gamebanana.com/img/av/1.png")
    );
    assert_eq!(alpha.tags, ["Resolution: 1920x1080"]);
    assert_eq!(
        (alpha.like_count, alpha.view_count, alpha.date_added),
        (50, 10, 1000)
    );
    assert!(!alpha.in_library);
    assert!(
        cards
            .iter()
            .find(|c| c.name == "Beta Boom")
            .unwrap()
            .in_library
    );
    assert!(
        cards
            .iter()
            .find(|c| c.name == "Gamma")
            .unwrap()
            .tags
            .is_empty()
    );

    let q = StoreQuery::new(StoreSort::MostLiked, 60);
    let crosshairs = client.store_cards(StoreKind::Crosshairs, &q).unwrap();
    assert_eq!(ids(&crosshairs), [11, 10]);
    assert!(crosshairs[1].in_library && !crosshairs[0].in_library);
    assert_eq!(
        ids(&client.store_cards(StoreKind::GameBananaHuds, &q).unwrap()),
        [20]
    );
}

#[test]
fn curated_huds_and_addons_are_not_paged() {
    let (_tmp, client) = env();
    let q = StoreQuery::new(StoreSort::MostLiked, 60);
    let cards = client.store_cards(StoreKind::CuratedHuds, &q);
    assert!(
        matches!(
            cards,
            Err(QueryError::NotPaged {
                kind: StoreKind::CuratedHuds
            })
        ),
        "{cards:?}"
    );
    let count = client.store_count(StoreKind::Addons, &q);
    assert!(
        matches!(
            count,
            Err(QueryError::NotPaged {
                kind: StoreKind::Addons
            })
        ),
        "{count:?}"
    );
}

#[test]
fn store_item_reads_one_row_of_the_right_store() {
    let (_tmp, client) = env();
    let gb = |id| StoreItemId::GameBanana(GbId::new(id));
    let gamma = client
        .store_item(StoreKind::Sounds, &gb(3))
        .unwrap()
        .unwrap();
    assert_eq!((gamma.name(), gamma.category()), ("Gamma", Some("sound")));
    assert_eq!(client.store_item(StoreKind::Sounds, &gb(99)).unwrap(), None);
    let cross = client
        .store_item(StoreKind::Crosshairs, &gb(11))
        .unwrap()
        .unwrap();
    assert_eq!(cross.name(), "Cross");
    let curated = StoreItemId::Curated("rayshud".to_owned());
    let rayshud = client
        .store_item(StoreKind::CuratedHuds, &curated)
        .unwrap()
        .unwrap();
    assert_eq!(rayshud.repo(), Some("https://github.com/raysfire/rayshud"));
    assert_eq!(
        client.store_item(StoreKind::Sounds, &curated).unwrap(),
        None
    );
}

#[test]
fn sound_cards_carry_their_category_and_whether_they_preview() {
    let (_tmp, dir) = temp_data_dir();
    let client = StoreClient::new(
        Database::open(&dir).unwrap(),
        dir.clone(),
        Endpoints::default(),
    );
    sql(&dir).execute_batch(SEED).unwrap();
    sql(&dir)
        .execute_batch(
            "UPDATE store_sounds SET preview_url = 'https://sounds.gamebanana.com/a.mp3' WHERE gb_id = 1;
             UPDATE store_sounds SET category = '' WHERE gb_id = 5;",
        )
        .unwrap();
    let q = StoreQuery::new(StoreSort::MostLiked, 60);
    let cards = client.store_cards(StoreKind::Sounds, &q).unwrap();
    let card = |name: &str| cards.iter().find(|c| c.name == name).unwrap().clone();
    assert_eq!(card("Alpha Ding").category.as_deref(), Some("hitsound"));
    assert!(card("Alpha Ding").has_preview);
    assert_eq!(card("Beta Boom").category.as_deref(), Some("killsound"));
    assert!(!card("Beta Boom").has_preview);
    assert_eq!(card("Gamma").category.as_deref(), Some("sound"));
    assert_eq!(card("Epsilon").category, None);
    let crosshairs = client.store_cards(StoreKind::Crosshairs, &q).unwrap();
    assert!(
        crosshairs
            .iter()
            .all(|c| c.category.is_none() && !c.has_preview)
    );
}

#[test]
fn an_empty_preview_url_is_no_preview() {
    let (_tmp, dir) = temp_data_dir();
    let client = StoreClient::new(
        Database::open(&dir).unwrap(),
        dir.clone(),
        Endpoints::default(),
    );
    sql(&dir).execute_batch(SEED).unwrap();
    sql(&dir)
        .execute_batch(
            "UPDATE store_sounds SET preview_url = '' WHERE gb_id = 2;
             UPDATE store_sounds SET preview_url = 'https://sounds.gamebanana.com/a.mp3' WHERE gb_id = 1;",
        )
        .unwrap();
    let q = StoreQuery::new(StoreSort::MostLiked, 60);
    let cards = client.store_cards(StoreKind::Sounds, &q).unwrap();
    let card = |name: &str| cards.iter().find(|c| c.name == name).unwrap().clone();
    assert!(card("Alpha Ding").has_preview);
    assert!(!card("Beta Boom").has_preview, "an empty URL plays nothing");
}

// Row 3 keeps its malformed 'not json' list from SEED, so every tag query below also proves
// one bad row cannot fail a page.
const TAGS: &str = r#"
    UPDATE store_sounds SET tags_json = '["Fun","Pack"]' WHERE gb_id = 1;
    UPDATE store_sounds SET tags_json = '["Funny"]' WHERE gb_id = 2;
    UPDATE store_sounds SET tags_json = '["Pack","100%_\\"]' WHERE gb_id = 4;
    UPDATE store_sounds SET tags_json = '["pack"]' WHERE gb_id = 5;
    UPDATE store_crosshairs SET tags_json = '["Dot"]' WHERE gb_id = 10;
    UPDATE store_huds_gb SET tags_json = '["Minimal"]' WHERE gb_id = 20;
"#;

fn tagged() -> (TempDir, StoreClient) {
    env_with(TAGS)
}

fn by_tag(tag: &str) -> StoreQuery {
    StoreQuery::new(StoreSort::MostLiked, 60).with_tag(tag)
}

#[test]
fn tag_matches_one_whole_tag_exactly_and_case_sensitively() {
    let (_tmp, client) = tagged();
    assert_eq!(sounds(&client, &by_tag("Pack")), [1, 4]);
    assert_eq!(sounds(&client, &by_tag("pack")), [5]);
    assert_eq!(sounds(&client, &by_tag("Fun")), [1]);
    assert_eq!(sounds(&client, &by_tag("Funny")), [2]);
    assert!(sounds(&client, &by_tag("Fu")).is_empty());
    assert!(sounds(&client, &by_tag("not json")).is_empty());
}

#[test]
fn tag_wildcards_match_literally_and_a_blank_tag_is_no_filter() {
    let (_tmp, client) = tagged();
    assert_eq!(sounds(&client, &by_tag("100%_\\")), [4]);
    assert!(sounds(&client, &by_tag("%")).is_empty());
    assert!(sounds(&client, &by_tag("_")).is_empty());
    assert_eq!(sounds(&client, &by_tag("  ")), [3, 2, 1, 4, 5]);
}

#[test]
fn tag_combines_with_search_and_category() {
    let (_tmp, client) = tagged();
    assert_eq!(
        sounds(&client, &by_tag("Pack").with_category("hitsound")),
        [1, 4]
    );
    assert!(sounds(&client, &by_tag("Pack").with_category("killsound")).is_empty());
    assert_eq!(sounds(&client, &by_tag("Pack").with_search("delta")), [4]);
}

#[test]
fn tag_count_equals_the_cards_paged_to_the_end() {
    let (_tmp, client) = tagged();
    let mut q = StoreQuery::new(StoreSort::MostLiked, 1).with_tag("Pack");
    let mut paged = Vec::new();
    for _ in 0..10 {
        let page = client.store_cards(StoreKind::Sounds, &q).unwrap();
        let Some(last) = page.last() else { break };
        q = q.clone().with_after(last.cursor.clone());
        paged.extend(ids(&page));
    }
    assert_eq!(paged, [1, 4]);
    assert_eq!(client.store_count(StoreKind::Sounds, &q).unwrap(), 2);
    assert_eq!(
        client
            .store_count(StoreKind::Sounds, &by_tag("Fu"))
            .unwrap(),
        0
    );
}

#[test]
fn tag_filters_the_crosshair_and_hud_stores() {
    let (_tmp, client) = tagged();
    let cards = |kind, tag| ids(&client.store_cards(kind, &by_tag(tag)).unwrap());
    assert_eq!(cards(StoreKind::Crosshairs, "Dot"), [10]);
    assert!(cards(StoreKind::Crosshairs, "Minimal").is_empty());
    assert_eq!(cards(StoreKind::GameBananaHuds, "Minimal"), [20]);
}

// A cache synced before the clean-up still holds GameBanana's raw tags; reading it shows the
// clean ones and filters on them without a resync.
const RAW_TAGS: &str = r#"
    UPDATE store_sounds SET tags_json = '["Purity: Fun","Bitrate: 1024 kbit/s","medigun"]'
        WHERE gb_id = 1;
    UPDATE store_sounds SET tags_json = '["ad, pd, rd","Development State: Final"]' WHERE gb_id = 2;
    UPDATE store_sounds SET tags_json = '["Player Destruction"]' WHERE gb_id = 4;
    UPDATE store_huds_gb SET tags_json = '["Software Used: VTFEdit","koth","Texture: Default"]'
        WHERE gb_id = 20;
"#;

#[test]
fn stored_technical_tags_are_hidden_and_gamemode_codes_named() {
    let (_tmp, client) = env_with(RAW_TAGS);
    let q = StoreQuery::new(StoreSort::MostLiked, 60);
    let cards = client.store_cards(StoreKind::Sounds, &q).unwrap();
    let tags = |name: &str| cards.iter().find(|c| c.name == name).unwrap().tags.clone();
    assert_eq!(tags("Alpha Ding"), ["medigun"]);
    assert_eq!(
        tags("Beta Boom"),
        ["Attack/Defend", "Player Destruction", "Robot Destruction"]
    );
    let gb = |id| StoreItemId::GameBanana(GbId::new(id));
    let hud = client
        .store_item(StoreKind::GameBananaHuds, &gb(20))
        .unwrap()
        .unwrap();
    assert_eq!(hud.tags(), ["King of the Hill"]);
    let sound = client
        .store_item(StoreKind::Sounds, &gb(1))
        .unwrap()
        .unwrap();
    assert_eq!(sound.tags(), ["medigun"]);

    assert_eq!(sounds(&client, &by_tag("Player Destruction")), [2, 4]);
    assert_eq!(
        client
            .store_count(StoreKind::Sounds, &by_tag("Robot Destruction"))
            .unwrap(),
        1
    );
    assert!(sounds(&client, &by_tag("Purity: Fun")).is_empty());
    assert!(sounds(&client, &by_tag("ad, pd, rd")).is_empty());
    let huds = client
        .store_cards(StoreKind::GameBananaHuds, &by_tag("King of the Hill"))
        .unwrap();
    assert_eq!(ids(&huds), [20]);
}

// 20,000 sounds: every row carries one of 8 common tags, a third are Funny and one in 200 is
// Chiptune, so the rare and common tag cases mirror the rare and common search cases.
const BULK: &str = r#"
    WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 20000)
    INSERT INTO store_sounds (gb_id, name, author, category, like_count, view_count,
        tags_json, date_added, fetched_at)
    SELECT 1000 + i, 'Sound ' || i, 'author ' || (i % 500),
        CASE i % 3 WHEN 0 THEN 'hitsound' WHEN 1 THEN 'killsound' ELSE 'sound' END,
        i % 97, i % 89,
        '["' || CASE i % 8 WHEN 0 THEN 'Hitsound' WHEN 1 THEN 'Killsound' WHEN 2 THEN 'Meme'
            WHEN 3 THEN 'Retro' WHEN 4 THEN 'Voice' WHEN 5 THEN 'Music' WHEN 6 THEN 'Pack'
            ELSE 'Classic' END || '"'
            || CASE WHEN i % 3 = 0 THEN ',"Funny"' ELSE '' END
            || CASE WHEN i % 200 = 0 THEN ',"Chiptune"' ELSE '' END || ']',
        i, 'x'
    FROM n;
    ANALYZE;
"#;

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

#[test]
#[ignore = "timing; run with --release -- --ignored --nocapture"]
fn tag_pages_cost_no_more_than_search_pages_on_20000_sounds() {
    let (_tmp, client) = env_with(BULK);
    let base = || StoreQuery::new(StoreSort::MostLiked, 60);
    let cases = [
        ("search_rare", base().with_search("zq")),
        ("search_common", base().with_search("Sound 1")),
        ("tag_rare", base().with_tag("Chiptune")),
        ("tag_common", base().with_tag("Funny")),
    ];
    let mut medians = std::collections::HashMap::new();
    for (name, q) in &cases {
        let page = median_ms(|| {
            client.store_cards(StoreKind::Sounds, q).unwrap();
        });
        let count = median_ms(|| {
            client.store_count(StoreKind::Sounds, q).unwrap();
        });
        let rows = client.store_count(StoreKind::Sounds, q).unwrap();
        println!("case={name} page_median_ms={page:.3} count_median_ms={count:.3} rows={rows}");
        medians.insert(*name, (page, count));
    }
    for (tag, search) in [("tag_rare", "search_rare"), ("tag_common", "search_common")] {
        let (tag_page, tag_count) = medians[tag];
        let (search_page, search_count) = medians[search];
        assert!(
            tag_page <= 2.0 * search_page + 20.0,
            "{tag} page {tag_page} ms vs {search} {search_page} ms"
        );
        assert!(
            tag_count <= 2.0 * search_count + 20.0,
            "{tag} count {tag_count} ms vs {search} {search_count} ms"
        );
    }
}

// Lists stored by earlier versions kept a 100 px card picture beside the gallery, whose first
// picture is the wider copy of the same screenshot; the row itself stays as it was synced.
#[test]
fn a_stored_100px_card_picture_gives_way_to_the_gallerys_first() {
    const IMG: &str = "https://images.gamebanana.com/img/ss/mods";
    let row = |table: &str, id: u32, thumb: &str, images: &str| {
        format!(
            "INSERT INTO {table} (gb_id, name, author, thumbnail_url, images_json, fetched_at)
             VALUES ({id}, 'n', 'a', '{IMG}/{thumb}', '{images}', 'x');"
        )
    };
    let wide = format!(r#"["{IMG}/530-90_w.jpg","{IMG}/later.jpg"]"#);
    let (_tmp, client) = env_with(
        &[
            row("store_crosshairs", 50, "100-90_w.jpg", &wide),
            row("store_huds_gb", 60, "100-90_w.jpg", &wide),
            row("store_huds_gb", 61, "100-90_none.jpg", "[]"),
            row("store_huds_gb", 62, "100-90_bad.jpg", "not json"),
            row("store_huds_gb", 63, "220-90_new.jpg", &wide),
        ]
        .concat(),
    );
    for (kind, id, file) in [
        (StoreKind::Crosshairs, 50, "530-90_w.jpg"),
        (StoreKind::GameBananaHuds, 60, "530-90_w.jpg"),
        (StoreKind::GameBananaHuds, 61, "100-90_none.jpg"),
        (StoreKind::GameBananaHuds, 62, "100-90_bad.jpg"),
        (StoreKind::GameBananaHuds, 63, "220-90_new.jpg"),
    ] {
        let want = format!("{IMG}/{file}");
        let id = StoreItemId::GameBanana(GbId::new(id));
        let cards = client
            .store_cards(kind, &StoreQuery::new(StoreSort::Newest, 60))
            .unwrap();
        let card = cards.iter().find(|c| c.id == id).unwrap();
        assert_eq!(card.thumbnail_url.as_deref(), Some(want.as_str()), "{id:?}");
        let items = client.store_items(kind).unwrap();
        let item = items.iter().find(|i| i.id() == &id).unwrap();
        assert_eq!(item.thumbnail_url(), Some(want.as_str()), "{id:?}");
    }
}
