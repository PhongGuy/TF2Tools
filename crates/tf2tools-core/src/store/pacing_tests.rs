//! Which priority each GameBanana caller takes through the shared pacer.

use std::time::Duration;

use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::pacer::Priority;
use super::{Endpoints, StoreClient, StoreConfig, StoreItemId, StoreKind};
use crate::GbId;
use crate::db::Database;
use crate::paths::DataDir;

fn fixture(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/store")
        .join(name);
    std::fs::read(&path).unwrap()
}

fn client(server: &MockServer, tmp: &tempfile::TempDir) -> StoreClient {
    let dir = DataDir::at(tmp.path().join("data"));
    let db = Database::open(&dir).unwrap();
    let endpoints = Endpoints::default().with_gamebanana(format!("{}/apiv11", server.uri()));
    let config = StoreConfig::default()
        .with_request_spacing(Duration::ZERO)
        .with_retry_backoff(Duration::from_millis(1));
    StoreClient::new(db, dir, endpoints).with_config(config)
}

#[tokio::test]
async fn a_file_listing_is_interactive() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/apiv11/Sound/53978"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(fixture("gb-sound-files.json")))
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().unwrap();
    let client = client(&server, &tmp);
    let item = StoreItemId::GameBanana(GbId::new(53978));
    client.item_files(StoreKind::Sounds, &item).await.unwrap();
    let stats = client.pacer.stats();
    assert_eq!((stats.interactive, stats.background), (1, 0));
}

#[tokio::test]
async fn sync_pages_are_background() {
    let server = MockServer::start().await;
    for (page, name) in [("1", "gb-sounds-page1.json"), ("2", "gb-sounds-last.json")] {
        Mock::given(method("GET"))
            .and(path("/apiv11/Sound/Index"))
            .and(query_param("_nPage", page))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(fixture(name)))
            .mount(&server)
            .await;
    }
    let tmp = tempfile::tempdir().unwrap();
    let client = client(&server, &tmp);
    client.sync(StoreKind::Sounds, true, &|_| {}).await.unwrap();
    let stats = client.pacer.stats();
    assert_eq!((stats.interactive, stats.background), (0, 2));
}

#[tokio::test]
async fn a_rate_limit_on_a_gamebanana_call_widens_both_pacer_lanes() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/apiv11/Sound/53978"))
        .respond_with(ResponseTemplate::new(429))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/apiv11/Sound/53978"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(fixture("gb-sound-files.json")))
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().unwrap();
    let spacing = Duration::from_millis(1);
    let client = client(&server, &tmp).with_config(
        StoreConfig::default()
            .with_request_spacing(spacing)
            .with_retry_backoff(Duration::from_millis(1)),
    );
    let item = StoreItemId::GameBanana(GbId::new(53978));
    client.item_files(StoreKind::Sounds, &item).await.unwrap();
    for priority in [Priority::Interactive, Priority::Background] {
        assert_eq!(client.pacer.gap_of(priority), spacing * 2, "{priority:?}");
    }
}

/// An endless Sound index: every page holds 15 new records built from the fixture's first.
struct EndlessSounds(serde_json::Value);

impl wiremock::Respond for EndlessSounds {
    fn respond(&self, req: &wiremock::Request) -> ResponseTemplate {
        let page: u64 = req
            .url
            .query_pairs()
            .find(|(k, _)| k == "_nPage")
            .and_then(|(_, v)| v.parse().ok())
            .unwrap_or(1);
        let mut body = self.0.clone();
        let template = body["_aRecords"][0].clone();
        let records: Vec<_> = (0..15)
            .map(|i| {
                let mut r = template.clone();
                r["_idRow"] = (page * 100 + i).into();
                r
            })
            .collect();
        body["_aRecords"] = records.into();
        ResponseTemplate::new(200)
            .set_body_json(body)
            .set_delay(Duration::from_millis(10))
    }
}

// A sync walks pages back to back; a player's download must not share GameBanana with it, so
// no sync page starts from the moment the download is asked until it has its file.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sync_starts_no_page_while_a_player_download_runs() {
    let server = MockServer::start().await;
    let page: serde_json::Value = serde_json::from_slice(&fixture("gb-sounds-page1.json")).unwrap();
    Mock::given(method("GET"))
        .and(path("/apiv11/Sound/Index"))
        .respond_with(EndlessSounds(page))
        .mount(&server)
        .await;
    let listing = serde_json::json!({"_idRow": 5, "_sName": "item", "_aFiles": [{
        "_idRow": 1, "_sFile": "a.zip", "_nFilesize": 1000,
        "_sDownloadUrl": format!("{}/dl/1", server.uri()), "_sMd5Checksum": ""
    }]});
    Mock::given(method("GET"))
        .and(path("/apiv11/Sound/5"))
        .respond_with(ResponseTemplate::new(200).set_body_json(listing))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/dl/1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_bytes(vec![7u8; 1000])
                .set_delay(Duration::from_millis(400)),
        )
        .mount(&server)
        .await;
    let tmp = tempfile::tempdir().unwrap();
    let client = client(&server, &tmp);
    let item = StoreItemId::GameBanana(GbId::new(5));
    let file = client
        .item_files(StoreKind::Sounds, &item)
        .await
        .unwrap()
        .remove(0);

    let sync = tokio::spawn({
        let client = client.clone();
        async move { client.sync(StoreKind::Sounds, true, &|_| {}).await }
    });
    while client.pacer.stats().background < 3 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let earlier = client.pacer.tickets().len();
    // The fake file is no sound, so the import refuses it; only the fetch matters here.
    let _ = client.download(StoreKind::Sounds, &file, &|_| {}).await;
    // The download's outermost hold ends last, so it is the last ticket recorded.
    let tickets = client.pacer.tickets();
    assert!(tickets.len() > earlier, "the download held no ticket");
    let (held, freed) = tickets[tickets.len() - 1];
    assert!(
        freed - held >= Duration::from_millis(400),
        "the hold spans the fetch"
    );
    let during = client
        .pacer
        .starts()
        .iter()
        .filter(|(at, _)| *at > held && *at < freed)
        .count();
    assert_eq!(during, 0, "sync pages started during the download");

    // The sync goes on once the download is done.
    let before = client.pacer.stats().background;
    while client.pacer.stats().background == before {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    sync.abort();
}
