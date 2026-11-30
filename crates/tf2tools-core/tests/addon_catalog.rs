//! Browsing GameBanana add-ons live: sections, steps, search, categories and profiles.

use std::sync::Mutex;

use serde_json::{Value, json};
use tf2tools_core::{
    AddonCard, AddonCursor, AddonQuery, AddonSection, AddonSort, AddonStep, BrowseError, GbId,
};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::common::{StoreEnv, store_env, store_fixture};

fn section(key: &str) -> AddonSection {
    AddonSection::by_key(key).unwrap()
}

/// A record shaped like the trimmed Index fixtures, under root `root` and subcategory `sub`.
fn record(id: u64, root: u32, sub: Option<u32>, mature: bool) -> Value {
    let mut r = json!({
        "_idRow": id, "_sModelName": "Mod", "_sName": format!("Mod {id}"),
        "_sProfileUrl": format!("https://gamebanana.com/mods/{id}"), "_tsDateAdded": 1_700_000_000_u64 + id,
        "_nLikeCount": 3, "_bIsObsolete": false, "_bHasContentRatings": false,
        "_sInitialVisibility": if mature { "warn" } else { "show" }, "_aSubmitter": {"_sName": "author"},
        "_aRootCategory": {"_sName": "Root", "_sProfileUrl": format!("https://gamebanana.com/mods/cats/{root}")},
    });
    if let Some(sub) = sub {
        r["_aSubCategory"] = json!({"_sName": "Sub", "_sProfileUrl": format!("https://gamebanana.com/mods/cats/{sub}")});
    }
    r
}

fn listing(records: Vec<Value>, complete: bool) -> Vec<u8> {
    json!({"_aMetadata": {"_nRecordCount": 999, "_bIsComplete": complete}, "_aRecords": records})
        .to_string()
        .into_bytes()
}

/// `n` records with ids from `first`, all in subcategory `sub` of `root`.
fn many(first: u64, n: u64, root: u32, sub: u32) -> Vec<Value> {
    (first..first + n)
        .map(|id| record(id, root, Some(sub), false))
        .collect()
}

async fn mount_index(server: &MockServer, category: u32, sort: &str, page: u32, body: Vec<u8>) {
    Mock::given(method("GET"))
        .and(path("/apiv11/Mod/Index"))
        .and(query_param(
            "_aFilters[Generic_Category]",
            category.to_string(),
        ))
        .and(query_param("_sSort", sort))
        .and(query_param("_nPage", page.to_string()))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body))
        .mount(server)
        .await;
}

async fn requests_to(server: &MockServer, route: &str) -> usize {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == route)
        .count()
}

async fn run(
    env: &StoreEnv,
    query: &AddonQuery,
    from: AddonCursor,
) -> (Result<AddonStep, BrowseError>, Vec<Vec<AddonCard>>) {
    let chunks = Mutex::new(Vec::new());
    let sink = |cards: Vec<AddonCard>| chunks.lock().unwrap().push(cards);
    let result = env.client.addon_catalog().step(query, from, &sink).await;
    (result, chunks.into_inner().unwrap())
}

fn flat_ids(chunks: &[Vec<AddonCard>]) -> Vec<u64> {
    chunks.iter().flatten().map(|c| c.id.get()).collect()
}

/// The ids of a fixture page's records whose subcategory is not `excluded`, in order.
fn kept_in(name: &str, excluded: u32) -> Vec<u64> {
    let raw: Value = serde_json::from_slice(&store_fixture(name)).unwrap();
    let suffix = format!("/{excluded}");
    raw["_aRecords"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| {
            !r["_aSubCategory"]["_sProfileUrl"]
                .as_str()
                .is_some_and(|u| u.ends_with(&suffix))
        })
        .map(|r| r["_idRow"].as_u64().unwrap())
        .collect()
}

const MD: &str = "Generic_MostDownloaded";

#[test]
fn the_sections_table_matches_the_spec() {
    let rows: Vec<_> = AddonSection::ALL
        .iter()
        .map(|s| (s.key(), s.title(), s.root_category(), s.exclude().to_vec()))
        .collect();
    assert_eq!(
        rows,
        [
            ("skins", "Skins", 7951, vec![]),
            ("effects", "Effects", 1090, vec![1105]),
            ("guis", "GUIs", 1644, vec![1649]),
            ("textures", "Textures", 587, vec![]),
            ("gamefiles", "Game files", 2774, vec![]),
        ]
    );
    assert_eq!(
        AddonSection::by_key("guis").map(AddonSection::root_category),
        Some(1644)
    );
    assert_eq!(AddonSection::by_key("maps"), Some(AddonSection::MAPS));
    assert_eq!(AddonSection::by_key("sprays"), None);
    assert_eq!(
        AddonSection::ALL[0].weapon_parents(),
        [7962, 7960, 7956, 7968, 7954, 7958, 7964, 7966, 7952]
    );
    assert!(
        AddonSection::ALL[1..]
            .iter()
            .all(|s| s.weapon_parents().is_empty())
    );
}

#[tokio::test]
async fn the_guis_worst_case_streams_every_page_and_drops_every_hud() {
    let env = store_env().await;
    for page in 1..=5 {
        let name = format!("gb-addons-guis-p{}.json", page.min(4));
        mount_index(&env.server, 1644, MD, page, store_fixture(&name)).await;
    }
    let (mut expected, mut pages, mut streamed) = (Vec::new(), 0, 0);
    for page in 1..=4 {
        let kept = kept_in(&format!("gb-addons-guis-p{page}.json"), 1649);
        streamed += usize::from(!kept.is_empty());
        expected.extend(kept);
        pages = page;
        if expected.len() >= 50 {
            break;
        }
    }
    let query = AddonQuery::new(section("guis"), AddonSort::MostDownloaded).with_mature(true);
    let (step, chunks) = run(&env, &query, AddonCursor::START).await;
    let step = step.unwrap();
    assert_eq!(flat_ids(&chunks), expected);
    assert_eq!(
        chunks.len(),
        streamed,
        "one chunk per page that kept a card"
    );
    assert_eq!((step.pages(), step.cards()), (pages, expected.len()));
    assert_eq!(step.next().map(AddonCursor::page), Some(pages + 1));
    assert_eq!(
        requests_to(&env.server, "/apiv11/Mod/Index").await,
        pages as usize
    );
}

#[tokio::test]
async fn a_step_stops_after_the_page_that_reaches_fifty_cards() {
    let env = store_env().await;
    mount_index(
        &env.server,
        587,
        MD,
        1,
        listing(many(1, 30, 587, 600), false),
    )
    .await;
    mount_index(
        &env.server,
        587,
        MD,
        2,
        listing(many(31, 30, 587, 600), false),
    )
    .await;
    mount_index(
        &env.server,
        587,
        MD,
        3,
        listing(many(61, 30, 587, 600), false),
    )
    .await;
    let (step, chunks) = run(
        &env,
        &AddonQuery::new(section("textures"), AddonSort::MostDownloaded),
        AddonCursor::START,
    )
    .await;
    let step = step.unwrap();
    assert_eq!((step.pages(), step.cards(), chunks.len()), (2, 60, 2));
    assert_eq!(step.next().map(AddonCursor::page), Some(3));
}

#[tokio::test]
async fn a_step_never_makes_more_than_four_index_calls() {
    let env = store_env().await;
    for page in 1..=8 {
        mount_index(
            &env.server,
            1644,
            MD,
            page,
            listing(many(u64::from(page) * 100, 50, 1644, 1649), false),
        )
        .await;
    }
    let query = AddonQuery::new(section("guis"), AddonSort::MostDownloaded);
    let (step, chunks) = run(&env, &query, AddonCursor::START).await;
    let step = step.unwrap();
    assert!(chunks.is_empty(), "no empty chunks are sent");
    assert_eq!((step.pages(), step.cards()), (4, 0));
    assert_eq!(step.next().map(AddonCursor::page), Some(5));
    assert_eq!(requests_to(&env.server, "/apiv11/Mod/Index").await, 4);
    let (again, _) = run(&env, &query, step.next().unwrap()).await;
    let again = again.unwrap();
    assert_eq!(
        (again.pages(), again.next().map(AddonCursor::page)),
        (4, Some(9)),
        "pages 5 to 8"
    );
    assert_eq!(requests_to(&env.server, "/apiv11/Mod/Index").await, 8);
}

#[tokio::test]
async fn the_listing_end_stops_the_step_and_mature_and_excluded_records_are_dropped() {
    let env = store_env().await;
    let records = vec![
        record(1, 1090, Some(1094), false),
        record(2, 1090, Some(1105), false),
        record(3, 1090, None, false),
        record(4, 1090, Some(1094), true),
    ];
    mount_index(
        &env.server,
        1090,
        "Generic_Newest",
        1,
        listing(records, true),
    )
    .await;
    let query = AddonQuery::new(section("effects"), AddonSort::Newest);
    let (step, chunks) = run(&env, &query, AddonCursor::START).await;
    assert_eq!(
        flat_ids(&chunks),
        [1, 3],
        "a crosshair and a mature item are dropped; no subcategory is kept"
    );
    assert_eq!(step.unwrap().next(), None);
    let (_, shown) = run(&env, &query.clone().with_mature(true), AddonCursor::START).await;
    assert_eq!(flat_ids(&shown), [1, 3, 4]);
    assert!(shown[0].iter().find(|c| c.id.get() == 4).unwrap().mature);
}

#[tokio::test]
async fn a_second_step_within_ten_minutes_reads_the_cache() {
    let env = store_env().await;
    mount_index(
        &env.server,
        7951,
        MD,
        1,
        listing(many(1, 3, 7951, 7962), true),
    )
    .await;
    mount_index(
        &env.server,
        7962,
        MD,
        1,
        listing(many(1, 2, 7951, 7962), true),
    )
    .await;
    let query = AddonQuery::new(section("skins"), AddonSort::MostDownloaded);
    let (first, _) = run(&env, &query, AddonCursor::START).await;
    let (second, chunks) = run(&env, &query, AddonCursor::START).await;
    assert_eq!(first.unwrap(), second.unwrap());
    assert_eq!(flat_ids(&chunks), [1, 2, 3]);
    assert_eq!(requests_to(&env.server, "/apiv11/Mod/Index").await, 1);
    let (scout, _) = run(&env, &query.with_category(Some(7962)), AddonCursor::START).await;
    assert_eq!(scout.unwrap().cards(), 2);
    assert_eq!(
        requests_to(&env.server, "/apiv11/Mod/Index").await,
        2,
        "another filter is another key"
    );
}

#[tokio::test]
async fn an_empty_category_ends_after_one_call() {
    let env = store_env().await;
    mount_index(&env.server, 2774, MD, 1, listing(vec![], true)).await;
    let (step, chunks) = run(
        &env,
        &AddonQuery::new(section("gamefiles"), AddonSort::MostDownloaded),
        AddonCursor::START,
    )
    .await;
    assert_eq!(step.unwrap().next(), None);
    assert!(chunks.is_empty());
    assert_eq!(requests_to(&env.server, "/apiv11/Mod/Index").await, 1);
}

#[tokio::test]
async fn a_page_with_no_records_that_is_not_complete_is_throttled() {
    let env = store_env().await;
    mount_index(&env.server, 2774, MD, 1, listing(vec![], false)).await;
    let (step, _) = run(
        &env,
        &AddonQuery::new(section("gamefiles"), AddonSort::MostDownloaded),
        AddonCursor::START,
    )
    .await;
    assert!(
        matches!(step, Err(BrowseError::Throttled { .. })),
        "{step:?}"
    );
    assert_eq!(requests_to(&env.server, "/apiv11/Mod/Index").await, 3);
}

#[tokio::test]
async fn a_server_failure_fails_the_step_with_its_status() {
    let env = store_env().await;
    Mock::given(method("GET"))
        .and(path("/apiv11/Mod/Index"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&env.server)
        .await;
    let (step, _) = run(
        &env,
        &AddonQuery::new(section("skins"), AddonSort::Newest),
        AddonCursor::START,
    )
    .await;
    assert!(
        matches!(step, Err(BrowseError::Http { status: 503, .. })),
        "{step:?}"
    );
}

#[tokio::test]
async fn a_malformed_page_fails_at_once() {
    let env = store_env().await;
    mount_index(&env.server, 587, MD, 1, b"<html>busy</html>".to_vec()).await;
    let (step, chunks) = run(
        &env,
        &AddonQuery::new(section("textures"), AddonSort::MostDownloaded),
        AddonCursor::START,
    )
    .await;
    assert!(
        matches!(step, Err(BrowseError::Malformed { .. })),
        "{step:?}"
    );
    assert!(chunks.is_empty());
    assert_eq!(
        requests_to(&env.server, "/apiv11/Mod/Index").await,
        1,
        "not retried"
    );
}

async fn mount_search(server: &MockServer, page: u32, body: Vec<u8>) {
    Mock::given(method("GET"))
        .and(path("/apiv11/Util/Search/Results"))
        .and(query_param("_sModelName", "Mod"))
        .and(query_param("_idGameRow", "297"))
        .and(query_param("_nPage", page.to_string()))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body))
        .mount(server)
        .await;
}

#[tokio::test]
async fn a_search_keeps_only_the_tab_s_root_and_ignores_the_category() {
    let env = store_env().await;
    let records = vec![
        record(1, 7951, Some(7962), false),
        record(2, 1090, Some(1094), false),
        record(3, 7951, None, false),
    ];
    mount_search(&env.server, 1, listing(records, true)).await;
    let query = AddonQuery::new(section("skins"), AddonSort::Newest)
        .with_category(Some(7962))
        .with_search(" pink ");
    let (step, chunks) = run(&env, &query, AddonCursor::START).await;
    assert_eq!(flat_ids(&chunks), [1, 3]);
    assert_eq!(step.unwrap().next(), None);
    assert_eq!(requests_to(&env.server, "/apiv11/Mod/Index").await, 0);
    let asked = env.server.received_requests().await.unwrap();
    assert!(
        asked[0]
            .url
            .query_pairs()
            .any(|(k, v)| k == "_sSearchString" && v == "pink")
    );
}

#[tokio::test]
async fn a_search_step_reads_at_most_six_pages() {
    let env = store_env().await;
    for page in 1..=8 {
        mount_search(
            &env.server,
            page,
            listing(many(u64::from(page) * 100, 15, 1090, 1094), false),
        )
        .await;
    }
    let query = AddonQuery::new(section("skins"), AddonSort::Newest).with_search("red");
    let (step, chunks) = run(&env, &query, AddonCursor::START).await;
    let step = step.unwrap();
    assert!(chunks.is_empty());
    assert_eq!(
        (step.pages(), step.next().map(AddonCursor::page)),
        (6, Some(7))
    );
    assert_eq!(
        requests_to(&env.server, "/apiv11/Util/Search/Results").await,
        6
    );
}

#[tokio::test]
async fn categories_are_fetched_once_a_session_without_the_game_and_without_excluded_ids() {
    let env = store_env().await;
    Mock::given(method("GET"))
        .and(path("/apiv11/Mod/Categories"))
        .and(query_param("_idCategoryRow", "1644"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_bytes(store_fixture("gb-addons-categories-1644.json")),
        )
        .mount(&env.server)
        .await;
    let catalog = env.client.addon_catalog();
    let first = catalog.categories(section("guis"), 1644).await.unwrap();
    let again = catalog.categories(section("guis"), 1644).await.unwrap();
    assert_eq!(first, again);
    assert!(!first.is_empty() && first.iter().all(|c| c.id() != 1649));
    let asked = env.server.received_requests().await.unwrap();
    assert_eq!(asked.len(), 1);
    assert!(!asked[0].url.query_pairs().any(|(k, _)| k == "_idGameRow"));
    assert!(
        asked[0]
            .url
            .query_pairs()
            .any(|(k, v)| k == "_sSort" && v == "a_to_z")
    );
}

async fn mount_profile(server: &MockServer, id: u64, body: Value) {
    Mock::given(method("GET"))
        .and(path(format!("/apiv11/Mod/{id}/ProfilePage")))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

#[tokio::test]
async fn trashed_withheld_and_private_items_are_gone() {
    let env = store_env().await;
    for (id, flag) in [(5, "_bIsTrashed"), (6, "_bIsWithheld"), (7, "_bIsPrivate")] {
        mount_profile(
            &env.server,
            id,
            json!({"_idRow": id, "_sName": "x", flag: true}),
        )
        .await;
        let result = env.client.addon_catalog().profile(GbId::new(id)).await;
        assert!(
            matches!(result, Err(BrowseError::Gone { gb_id }) if gb_id.get() == id),
            "{flag}: {result:?}"
        );
    }
}

#[tokio::test]
async fn a_profile_reads_its_credits_ratings_and_newest_file_first() {
    let env = store_env().await;
    mount_profile(&env.server, 8, json!({
        "_idRow": 8, "_sName": "Pack", "_sText": "<p>Hello</p>", "_nDownloadCount": 1234,
        "_aSubmitter": {"_sName": "vex"}, "_aContentRatings": {"sa": "Skimpy Attire"},
        "_aCredits": [{"_sGroupName": "Key Authors", "_aAuthors": [{"_sName": "vex", "_sRole": "Modeller"}]}],
        "_aFiles": [
            {"_idRow": 1, "_sFile": "old.zip", "_nFilesize": 10, "_tsDateAdded": 100, "_sAvResult": "clean", "_sDownloadUrl": "https://gamebanana.com/dl/1"},
            {"_idRow": 2, "_sFile": "new.zip", "_nFilesize": 20, "_tsDateAdded": 200, "_sAvResult": "clean", "_sDownloadUrl": "https://gamebanana.com/dl/2", "_sMd5Checksum": "ab"}
        ]
    })).await;
    let profile = env
        .client
        .addon_catalog()
        .profile(GbId::new(8))
        .await
        .unwrap();
    assert_eq!(
        (profile.name(), profile.author(), profile.description()),
        ("Pack", "vex", "Hello")
    );
    assert_eq!(profile.download_count(), 1234);
    assert!(profile.mature());
    assert_eq!(profile.ratings(), ["Skimpy Attire"]);
    assert_eq!(profile.credits()[0].name(), "Key Authors");
    assert_eq!(
        (
            profile.credits()[0].credits()[0].name(),
            profile.credits()[0].credits()[0].role()
        ),
        ("vex", "Modeller")
    );
    let files: Vec<_> = profile.files().iter().map(|f| (f.id(), f.md5())).collect();
    assert_eq!(files, [(2, Some("ab")), (1, None)]);
}

#[tokio::test]
async fn a_missing_profile_fails_with_its_status() {
    let env = store_env().await;
    let result = env.client.addon_catalog().profile(GbId::new(9)).await;
    assert!(
        matches!(result, Err(BrowseError::Http { status: 404, .. })),
        "{result:?}"
    );
}

#[test]
fn maps_is_a_section_outside_the_addon_store_tabs() {
    let maps = AddonSection::MAPS;
    assert_eq!(
        (maps.key(), maps.title(), maps.root_category()),
        ("maps", "Maps", 5371)
    );
    assert!(maps.exclude().is_empty());
    assert!(maps.weapon_parents().is_empty());
    assert!(!AddonSection::ALL.contains(&maps));
}

#[tokio::test]
async fn a_maps_step_lists_its_category_and_a_maps_search_keeps_only_maps() {
    let env = store_env().await;
    mount_index(
        &env.server,
        5371,
        MD,
        1,
        listing(vec![record(1, 5371, Some(5385), false)], true),
    )
    .await;
    let query = AddonQuery::new(AddonSection::MAPS, AddonSort::MostDownloaded);
    let (step, chunks) = run(&env, &query, AddonCursor::START).await;
    assert_eq!(flat_ids(&chunks), [1]);
    assert_eq!(step.unwrap().next(), None);

    let records = vec![
        record(2, 5371, None, false),
        record(3, 7951, Some(7962), false),
        record(4, 5371, Some(5386), false),
    ];
    mount_search(&env.server, 1, listing(records, true)).await;
    let query = AddonQuery::new(AddonSection::MAPS, AddonSort::Newest).with_search("koth");
    let (_, chunks) = run(&env, &query, AddonCursor::START).await;
    assert_eq!(flat_ids(&chunks), [2, 4]);
}

fn tagged(id: u64, root: u32, tags: &[&str]) -> Value {
    let mut r = record(id, root, None, false);
    r["_aTags"] = json!(tags);
    r
}

#[tokio::test]
async fn a_tag_keeps_exact_matches_and_reuses_the_cached_pages() {
    let env = store_env().await;
    let records = vec![
        tagged(1, 1644, &["hud"]),
        tagged(2, 1644, &["HUD", "hud dark"]),
        tagged(3, 1644, &["cartoon", "hud"]),
        record(4, 1644, None, false),
    ];
    mount_index(&env.server, 1644, MD, 1, listing(records, true)).await;
    let query = AddonQuery::new(section("guis"), AddonSort::MostDownloaded);
    let (all, chunks) = run(&env, &query, AddonCursor::START).await;
    all.unwrap();
    assert_eq!(flat_ids(&chunks), [1, 2, 3, 4]);
    let by_tag = query.clone().with_tag(" hud ");
    assert_eq!(by_tag.tag(), Some("hud"));
    let (step, chunks) = run(&env, &by_tag, AddonCursor::START).await;
    assert_eq!(step.unwrap().next(), None);
    assert_eq!(flat_ids(&chunks), [1, 3]);
    assert_eq!(chunks.iter().flatten().next().unwrap().tags, ["hud"]);
    assert_eq!(
        requests_to(&env.server, "/apiv11/Mod/Index").await,
        1,
        "a tag is not a new page key"
    );
}

#[tokio::test]
async fn a_tag_with_a_search_still_keeps_only_the_tab_s_root() {
    let env = store_env().await;
    let records = vec![
        tagged(1, 7951, &["pink"]),
        tagged(2, 1090, &["pink"]),
        tagged(3, 7951, &["red"]),
    ];
    mount_search(&env.server, 1, listing(records, true)).await;
    let query = AddonQuery::new(section("skins"), AddonSort::Newest)
        .with_search("pink")
        .with_tag("pink");
    let (_, chunks) = run(&env, &query, AddonCursor::START).await;
    assert_eq!(flat_ids(&chunks), [1]);
}

#[test]
fn a_blank_tag_is_no_tag() {
    let query = AddonQuery::new(section("guis"), AddonSort::Newest)
        .with_tag("hud")
        .with_tag("  ");
    assert_eq!(query.tag(), None);
}
