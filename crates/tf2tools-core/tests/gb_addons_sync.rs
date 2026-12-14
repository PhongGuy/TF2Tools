//! The add-on catalogue sync: five scoped section walks, then the newest-first top-up.

use crate::common;

use common::{StoreEnv, count, fast_config, hours_ago, meta, set_meta, sql, store_env};
use serde_json::{Value, json};
use tf2tools_core::{StoreClient, SyncError, SyncOutcome};
use wiremock::matchers::{method, path, query_param, query_param_is_missing};
use wiremock::{Mock, ResponseTemplate};

/// Section keys and roots in sync order.
const SECTIONS: [(&str, u32); 5] = [
    ("textures", 587),
    ("gamefiles", 2774),
    ("effects", 1090),
    ("guis", 1644),
    ("skins", 7951),
];

fn record(id: u64, root: u32, sub: Option<u32>) -> Value {
    let mut r = json!({"_idRow": id, "_sName": format!("addon_{id}"), "_tsDateAdded": 1000 + id,
        "_aRootCategory": {"_sName": "Root", "_sProfileUrl": format!("https://gamebanana.com/mods/cats/{root}")}});
    if let Some(sub) = sub {
        r["_aSubCategory"] = json!({"_sName": "Sub", "_sProfileUrl": format!("https://gamebanana.com/mods/cats/{sub}")});
    }
    r
}

fn page(records: Vec<Value>, total: u32, complete: bool) -> Vec<u8> {
    json!({"_aMetadata": {"_nRecordCount": total, "_bIsComplete": complete, "_nPerpage": 50},
        "_aRecords": records})
    .to_string()
    .into_bytes()
}

async fn mount_section_page(env: &StoreEnv, root: u32, n: u32, body: Vec<u8>) {
    Mock::given(method("GET"))
        .and(path("/apiv11/Mod/Index"))
        .and(query_param("_aFilters[Generic_Category]", root.to_string()))
        .and(query_param("_sSort", "Generic_MostDownloaded"))
        .and(query_param("_nPage", n.to_string()))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body))
        .mount(&env.server)
        .await;
}

async fn mount_newest_page(env: &StoreEnv, n: u32, body: Vec<u8>) {
    Mock::given(method("GET"))
        .and(path("/apiv11/Mod/Index"))
        .and(query_param_is_missing("_aFilters[Generic_Category]"))
        .and(query_param("_sSort", "Generic_Newest"))
        .and(query_param("_nPage", n.to_string()))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body))
        .mount(&env.server)
        .await;
}

async fn mount_categories(env: &StoreEnv, parent: u32, rows: &[(u32, &str, u32)]) {
    let rows: Vec<Value> = rows.iter().map(|(id, name, children)|
        json!({"_idRow": id, "_sName": name, "_nItemCount": 1, "_nCategoryCount": children})).collect();
    Mock::given(method("GET"))
        .and(path("/apiv11/Mod/Categories"))
        .and(query_param("_idCategoryRow", parent.to_string()))
        .respond_with(ResponseTemplate::new(200).set_body_json(rows))
        .mount(&env.server)
        .await;
}

/// Marks every section but `stale` as just synced.
fn fresh_except(env: &StoreEnv, stale: &[&str]) {
    for (key, _) in SECTIONS {
        if !stale.contains(&key) {
            set_meta(
                &env.dir,
                &format!("gb_addons_{key}_last_synced"),
                &hours_ago(0),
            );
        }
    }
}

fn seed(env: &StoreEnv, id: i64, section: &str, fetched_at: &str) {
    sql(&env.dir)
        .execute(
            "INSERT INTO store_gb_addons (gb_id, section, name, download_rank, fetched_at)
             VALUES (?1, ?2, 'seeded', 9999, ?3)",
            rusqlite::params![id, section, fetched_at],
        )
        .unwrap();
}

fn client(env: &StoreEnv) -> StoreClient {
    env.client.clone().with_config(fast_config())
}

async fn sync(client: &StoreClient, force: bool) -> Result<SyncOutcome, SyncError> {
    client.sync_gb_addons(force, &|_| {}).await
}

/// Each request as "path?k=v&...", query decoded, in order.
async fn asked(env: &StoreEnv) -> Vec<String> {
    env.server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| {
            let query: Vec<String> = r
                .url
                .query_pairs()
                .map(|(k, v)| format!("{k}={v}"))
                .collect();
            format!("{}?{}", r.url.path(), query.join("&"))
        })
        .collect()
}

/// (gb_id, section, rank) in id order.
fn rows(env: &StoreEnv) -> Vec<(i64, String, i64)> {
    let conn = sql(&env.dir);
    let mut s = conn
        .prepare("SELECT gb_id, section, download_rank FROM store_gb_addons ORDER BY gb_id")
        .unwrap();
    s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[tokio::test]
async fn a_fresh_section_walk_reads_its_tree_ranks_its_rows_and_leaves_other_sections() {
    let env = store_env().await;
    fresh_except(&env, &["skins"]);
    seed(&env, 1, "skins", &hours_ago(2));
    seed(&env, 2, "effects", &hours_ago(2));
    mount_categories(&env, 7951, &[(7962, "Scout", 1), (7999, "Misc", 0)]).await;
    mount_categories(&env, 7962, &[(8001, "Scattergun", 0)]).await;
    mount_section_page(
        &env,
        7951,
        1,
        page(
            vec![
                record(10, 7951, Some(7962)),
                record(11, 7951, Some(8001)),
                record(12, 7951, None),
            ],
            3,
            true,
        ),
    )
    .await;
    mount_newest_page(&env, 1, page(vec![], 0, true)).await;
    let outcome = sync(&client(&env), false).await.unwrap();
    assert!(!outcome.is_fresh());
    assert_eq!(outcome.fetched(), 3);
    assert_eq!(
        rows(&env),
        [
            (2, "effects".to_owned(), 9999),
            (10, "skins".to_owned(), 1),
            (11, "skins".to_owned(), 2),
            (12, "skins".to_owned(), 3)
        ],
        "the count confirms Skins, so its unseen row goes and the Effects row stays"
    );
    let asked = asked(&env).await;
    assert!(
        asked[0].starts_with("/apiv11/Mod/Categories?_idCategoryRow=7951&"),
        "{asked:?}"
    );
    assert!(
        asked[1].starts_with("/apiv11/Mod/Categories?_idCategoryRow=7962&"),
        "{asked:?}"
    );
    for part in [
        "_nPage=1",
        "_nPerpage=50",
        "_aFilters[Generic_Category]=7951",
        "_aFilters[Generic_Game]=297",
        "_sSort=Generic_MostDownloaded",
    ] {
        assert!(
            asked[2].starts_with("/apiv11/Mod/Index?") && asked[2].contains(part),
            "{part}: {asked:?}"
        );
    }
    let tree: Vec<(i64, i64, String)> = {
        let conn = sql(&env.dir);
        let mut s = conn
            .prepare("SELECT category_id, parent_id, section FROM store_gb_addon_categories ORDER BY category_id")
            .unwrap();
        s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    assert_eq!(
        tree,
        [
            (7962, 7951, "skins".to_owned()),
            (7999, 7951, "skins".to_owned()),
            (8001, 7962, "skins".to_owned())
        ]
    );
    assert!(meta(&env.dir, "gb_addons_skins_last_synced").is_some());
    assert_eq!(meta(&env.dir, "gb_addons_skins_sync_page"), None);
}

#[tokio::test]
async fn stale_sections_walk_smallest_first_and_skins_last() {
    let env = store_env().await;
    for (n, (_, root)) in (1..).zip(SECTIONS) {
        mount_categories(&env, root, &[]).await;
        mount_section_page(&env, root, 1, page(vec![record(n, root, None)], 1, true)).await;
    }
    mount_newest_page(&env, 1, page(vec![], 0, true)).await;
    let outcome = sync(&client(&env), false).await.unwrap();
    assert_eq!((outcome.fetched(), outcome.rows()), (5, 5));
    let order: Vec<String> = asked(&env)
        .await
        .into_iter()
        .filter(|a| a.contains("Generic_MostDownloaded"))
        .filter_map(|a| {
            a.split("_aFilters[Generic_Category]=")
                .nth(1)
                .map(|s| s.split('&').next().unwrap_or("").to_owned())
        })
        .collect();
    assert_eq!(order, ["587", "2774", "1090", "1644", "7951"]);
    for (key, _) in SECTIONS {
        assert!(
            meta(&env.dir, &format!("gb_addons_{key}_last_synced")).is_some(),
            "{key}"
        );
    }
    let again = sync(&client(&env), false).await.unwrap();
    assert!(again.is_fresh(), "fresh sections are not walked again");
}

#[test]
fn the_add_on_page_limit_is_its_own_and_ten_percent_over_the_count() {
    let c = tf2tools_core::StoreConfig::default();
    assert_eq!(
        (c.gb_addons_page_limit(20160), c.gb_addons_page_limit(0)),
        (445, 500)
    );
    assert_eq!(
        c.with_gb_addons_page_limit(3).gb_addons_page_limit(20160),
        3
    );
}

fn ids(env: &StoreEnv) -> Vec<i64> {
    rows(env).into_iter().map(|(id, _, _)| id).collect()
}

#[tokio::test]
async fn a_failed_page_keeps_the_checkpoint_and_the_next_run_resumes_there() {
    let env = store_env().await;
    fresh_except(&env, &["skins"]);
    mount_categories(&env, 7951, &[]).await;
    let full: Vec<Value> = (100..150).map(|i| record(i, 7951, None)).collect();
    mount_section_page(&env, 7951, 1, page(full, 60, false)).await;
    Mock::given(method("GET"))
        .and(path("/apiv11/Mod/Index"))
        .and(query_param("_nPage", "2"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&env.server)
        .await;
    let failed = sync(&client(&env), false).await;
    assert!(
        matches!(failed, Err(SyncError::Http { status: 404, .. })),
        "{failed:?}"
    );
    assert_eq!(
        meta(&env.dir, "gb_addons_skins_sync_page").as_deref(),
        Some("2")
    );
    assert!(
        !asked(&env)
            .await
            .iter()
            .any(|a| a.contains("Generic_Newest")),
        "no top-up while a checkpoint waits"
    );
    env.server.reset().await;
    let rest: Vec<Value> = (150..160).map(|i| record(i, 7951, None)).collect();
    mount_section_page(&env, 7951, 2, page(rest, 60, true)).await;
    mount_newest_page(&env, 1, page(vec![], 0, true)).await;
    sync(&client(&env), false).await.unwrap();
    let asked = asked(&env).await;
    assert!(
        !asked.iter().any(|a| a.contains("/Mod/Categories")),
        "a resumed walk reuses the tree: {asked:?}"
    );
    assert!(
        !asked
            .iter()
            .any(|a| a.contains("_nPage=1&") && a.contains("MostDownloaded")),
        "{asked:?}"
    );
    assert_eq!(count(&env.dir, "store_gb_addons"), 60);
    let rank: i64 = sql(&env.dir)
        .query_row(
            "SELECT download_rank FROM store_gb_addons WHERE gb_id = 150",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(rank, 51);
    assert_eq!(meta(&env.dir, "gb_addons_skins_sync_page"), None);
}

#[tokio::test]
async fn a_sections_count_ignores_other_sections_rows() {
    let env = store_env().await;
    fresh_except(&env, &["skins"]);
    seed(&env, 1, "skins", &hours_ago(3));
    // Newer than any walk's start: counted by an unscoped tally, it would make 4 of 4 and prune.
    seed(&env, 2, "effects", "9999-12-31T00:00:00.000000+00:00");
    mount_categories(&env, 7951, &[]).await;
    mount_section_page(
        &env,
        7951,
        1,
        page(
            vec![
                record(10, 7951, None),
                record(11, 7951, None),
                record(12, 7951, None),
            ],
            4,
            true,
        ),
    )
    .await;
    mount_newest_page(&env, 1, page(vec![], 0, true)).await;
    sync(&client(&env), false).await.unwrap();
    assert_eq!(
        ids(&env),
        [1, 2, 10, 11, 12],
        "3 of 4 Skins rows is no confirmed end"
    );
}

#[tokio::test]
async fn a_repeated_listing_end_prunes_only_its_own_section() {
    let env = store_env().await;
    fresh_except(&env, &["skins"]);
    seed(&env, 1, "skins", &hours_ago(5));
    seed(&env, 2, "effects", &hours_ago(5));
    let listing: Vec<Value> = (100..139).map(|i| record(i, 7951, None)).collect();
    for walk in 1..=2 {
        env.server.reset().await;
        mount_categories(&env, 7951, &[]).await;
        // 39 of 40: a real last page above the 95% floor, so two such walks prune.
        mount_section_page(&env, 7951, 1, page(listing.clone(), 40, true)).await;
        mount_newest_page(&env, 1, page(vec![], 0, true)).await;
        sync(&client(&env), false).await.unwrap();
        if walk == 1 {
            assert!(meta(&env.dir, "gb_addons_skins_listing_end_start").is_some());
            assert!(ids(&env).contains(&1), "one listing end prunes nothing");
            set_meta(&env.dir, "gb_addons_skins_last_synced", &hours_ago(400));
        }
    }
    let ids = ids(&env);
    assert!(
        !ids.contains(&1),
        "the second agreeing walk drops the unseen Skins row: {ids:?}"
    );
    assert!(
        ids.contains(&2),
        "the Effects row is outside the Skins walk: {ids:?}"
    );
}

#[tokio::test]
async fn a_failed_section_stops_the_later_sections_and_the_top_up() {
    let env = store_env().await;
    fresh_except(&env, &["textures", "skins"]);
    mount_categories(&env, 587, &[]).await;
    Mock::given(method("GET"))
        .and(path("/apiv11/Mod/Index"))
        .and(query_param("_aFilters[Generic_Category]", "587"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&env.server)
        .await;
    let failed = sync(&client(&env), false).await;
    assert!(
        matches!(failed, Err(SyncError::Http { status: 404, .. })),
        "{failed:?}"
    );
    let asked = asked(&env).await;
    assert!(
        !asked.iter().any(|a| a.contains("=7951")),
        "Skins waits: {asked:?}"
    );
    assert!(
        !asked.iter().any(|a| a.contains("Generic_Newest")),
        "{asked:?}"
    );
}

fn fresh_all(env: &StoreEnv) {
    fresh_except(env, &[]);
}

fn newest_pages_asked(asked: &[String]) -> Vec<String> {
    asked
        .iter()
        .filter(|a| a.contains("Generic_Newest"))
        .filter_map(|a| {
            a.split("_nPage=")
                .nth(1)
                .map(|s| s.split('&').next().unwrap_or("").to_owned())
        })
        .collect()
}

#[tokio::test]
async fn the_top_up_appends_new_ids_to_their_section_until_a_page_is_all_known() {
    let env = store_env().await;
    fresh_all(&env);
    for (id, section, rank) in [(1, "skins", 1), (2, "skins", 2), (3, "guis", 1)] {
        sql(&env.dir)
            .execute(
                "INSERT INTO store_gb_addons (gb_id, section, name, download_rank, fetched_at)
                 VALUES (?1, ?2, 'old', ?3, 'x')",
                rusqlite::params![id, section, rank],
            )
            .unwrap();
    }
    mount_newest_page(
        &env,
        1,
        page(
            vec![
                record(20, 7951, None),
                record(1, 7951, None),
                record(21, 5371, None),
                record(22, 1644, None),
            ],
            9000,
            false,
        ),
    )
    .await;
    mount_newest_page(
        &env,
        2,
        page(
            vec![record(23, 587, None), record(2, 7951, None)],
            9000,
            false,
        ),
    )
    .await;
    mount_newest_page(
        &env,
        3,
        page(
            vec![record(1, 7951, None), record(3, 1644, None)],
            9000,
            false,
        ),
    )
    .await;
    let outcome = sync(&client(&env), false).await.unwrap();
    assert!(
        !outcome.is_fresh(),
        "the top-up wrote rows, so the run is not fresh"
    );
    assert_eq!(outcome.fetched(), 3, "only 20, 22 and 23 are new");
    assert_eq!(
        rows(&env),
        [
            (1, "skins".to_owned(), 1),
            (2, "skins".to_owned(), 2),
            (3, "guis".to_owned(), 1),
            (20, "skins".to_owned(), 3),
            (22, "guis".to_owned(), 2),
            (23, "textures".to_owned(), 1)
        ],
        "the map (21) is not kept; known ranks stay"
    );
    let name: String = sql(&env.dir)
        .query_row(
            "SELECT name FROM store_gb_addons WHERE gb_id = 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(name, "addon_1", "a known id gets its details updated");
    let asked = asked(&env).await;
    assert_eq!(newest_pages_asked(&asked), ["1", "2", "3"]);
    let first = asked.iter().find(|a| a.contains("Generic_Newest")).unwrap();
    for part in ["_nPerpage=50", "_aFilters[Generic_Game]=297"] {
        assert!(first.contains(part), "{part}: {first}");
    }
    assert!(!first.contains("Generic_Category"), "{first}");
}

#[tokio::test]
async fn the_top_up_stops_after_five_pages() {
    let env = store_env().await;
    fresh_all(&env);
    for n in 1..=6 {
        mount_newest_page(
            &env,
            n,
            page(vec![record(u64::from(n) + 100, 7951, None)], 9000, false),
        )
        .await;
    }
    sync(&client(&env), false).await.unwrap();
    assert_eq!(
        newest_pages_asked(&asked(&env).await),
        ["1", "2", "3", "4", "5"]
    );
    assert_eq!(count(&env.dir, "store_gb_addons"), 5);
}

#[tokio::test]
async fn a_page_of_only_other_roots_does_not_stop_the_top_up() {
    let env = store_env().await;
    fresh_all(&env);
    seed(&env, 1, "skins", "x");
    mount_newest_page(&env, 1, page(vec![record(21, 5371, None)], 9000, false)).await;
    mount_newest_page(&env, 2, page(vec![record(1, 7951, None)], 9000, false)).await;
    sync(&client(&env), false).await.unwrap();
    assert_eq!(newest_pages_asked(&asked(&env).await), ["1", "2"]);
}

#[tokio::test]
async fn the_top_up_ends_on_the_listings_last_page() {
    let env = store_env().await;
    fresh_all(&env);
    mount_newest_page(&env, 1, page(vec![record(30, 2774, None)], 1, true)).await;
    sync(&client(&env), false).await.unwrap();
    assert_eq!(newest_pages_asked(&asked(&env).await), ["1"]);
    assert_eq!(ids(&env), [30]);
}

#[tokio::test]
async fn a_failed_top_up_keeps_the_walks_outcome() {
    let env = store_env().await;
    fresh_all(&env);
    seed(&env, 1, "skins", "x");
    Mock::given(method("GET"))
        .and(path("/apiv11/Mod/Index"))
        .and(query_param("_sSort", "Generic_Newest"))
        .and(query_param("_nPage", "1"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&env.server)
        .await;
    let before = rows(&env);
    let outcome = sync(&client(&env), false).await;
    let outcome = outcome.expect("a failed top-up does not fail the sync");
    assert!(
        outcome.is_fresh(),
        "no walk ran and the top-up wrote nothing"
    );
    assert_eq!(rows(&env), before);
    assert_eq!(newest_pages_asked(&asked(&env).await), ["1"]);
}

#[tokio::test]
async fn a_top_up_of_only_known_ids_stays_fresh() {
    let env = store_env().await;
    fresh_all(&env);
    seed(&env, 1, "skins", "x");
    mount_newest_page(&env, 1, page(vec![record(1, 7951, None)], 9000, false)).await;
    let outcome = sync(&client(&env), false).await.unwrap();
    assert!(outcome.is_fresh(), "a known id is updated but is not news");
    assert_eq!(outcome.fetched(), 0);
    assert_eq!(newest_pages_asked(&asked(&env).await), ["1"]);
}

#[tokio::test]
async fn each_section_walk_reports_its_section_and_step() {
    let env = store_env().await;
    for (n, (_, root)) in (1..).zip(SECTIONS) {
        mount_categories(&env, root, &[]).await;
        mount_section_page(&env, root, 1, page(vec![record(n, root, None)], 1, true)).await;
    }
    mount_newest_page(&env, 1, page(vec![], 0, true)).await;
    let seen = std::sync::Mutex::new(Vec::new());
    client(&env)
        .sync_gb_addons(false, &|p| {
            if let Some(part) = p.part() {
                seen.lock()
                    .unwrap()
                    .push((part.section().key(), part.step(), part.steps()));
            }
        })
        .await
        .unwrap();
    let mut seen = seen.into_inner().unwrap();
    seen.dedup();
    assert_eq!(
        seen,
        [
            ("textures", 1, 5),
            ("gamefiles", 2, 5),
            ("effects", 3, 5),
            ("guis", 4, 5),
            ("skins", 5, 5)
        ]
    );
}
