//! The availability check of a favorite: GameBanana profiles and ranged probes.

use crate::common;

use common::{StoreEnv, fast_config, sql, store_env};
use tf2tools_core::{
    AddonName, Availability, CheckFavoriteError, Database, Endpoints, GbId, StoreClient,
    StoreItemId, StoreKind,
};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, ResponseTemplate};

fn gb(id: u64) -> StoreItemId {
    StoreItemId::GameBanana(GbId::new(id))
}

fn star_row(env: &StoreEnv, kind: &str, source: &str, key: &str, url: Option<&str>) {
    sql(&env.dir)
        .execute(
            "INSERT INTO store_favorites (kind, source, item_key, name, download_url, added_at)
             VALUES (?1, ?2, ?3, 'item', ?4, 1)",
            (kind, source, key, url),
        )
        .unwrap();
}

async fn profile(env: &StoreEnv, model: &str, id: u64, answer: ResponseTemplate) {
    Mock::given(method("GET"))
        .and(path(format!("/apiv11/{model}/{id}/ProfilePage")))
        .respond_with(answer)
        .mount(&env.server)
        .await;
}

/// A ProfilePage for `id` listing `files` files that are never fetched.
fn page(id: u64, files: usize) -> ResponseTemplate {
    let list: Vec<serde_json::Value> = (0..files)
        .map(|i| {
            serde_json::json!({"_idRow": 100 + i, "_sFile": "a.zip", "_nFilesize": 1,
            "_tsDateAdded": 1, "_sMd5Checksum": "", "_sAvResult": "clean",
            "_sDownloadUrl": "https://gamebanana.com/dl/1"})
        })
        .collect();
    ResponseTemplate::new(200)
        .set_body_json(serde_json::json!({"_idRow": id, "_sName": "x", "_aFiles": list}))
}

/// Curated `hud_id` starred with its archive at `route` on the env's server, store row gone.
fn curated_at(env: &StoreEnv, hud_id: &str, route: &str) -> StoreItemId {
    let url = format!("{}{route}", env.server.uri());
    star_row(env, "curated", "curated", hud_id, Some(&url));
    StoreItemId::Curated(hud_id.to_owned())
}

async fn probe_answer(env: &StoreEnv, route: &str, answer: ResponseTemplate) {
    Mock::given(method("GET"))
        .and(path(route))
        .respond_with(answer)
        .mount(&env.server)
        .await;
}

#[tokio::test]
async fn gamebanana_profiles_decide_by_files_and_gone_flags() {
    let env = store_env().await;
    let rows = [
        ("sounds", 1),
        ("huds_gb", 2),
        ("crosshairs", 3),
        ("huds_gb", 4),
        ("huds_gb", 5),
        ("huds_gb", 6),
    ];
    for (kind, id) in rows {
        star_row(&env, kind, "gb", &id.to_string(), None);
    }
    profile(&env, "Sound", 1, page(1, 1)).await;
    profile(&env, "Mod", 2, page(2, 0)).await;
    let trashed = serde_json::json!({"_idRow": 3, "_sName": "x", "_bIsTrashed": true});
    profile(
        &env,
        "Mod",
        3,
        ResponseTemplate::new(200).set_body_json(trashed),
    )
    .await;
    profile(&env, "Mod", 4, ResponseTemplate::new(404)).await;
    profile(&env, "Mod", 5, ResponseTemplate::new(410)).await;
    profile(&env, "Mod", 6, ResponseTemplate::new(500)).await;
    let c = &env.client;
    assert_eq!(
        c.check_favorite(StoreKind::Sounds, &gb(1)).await.unwrap(),
        Availability::Available
    );
    assert_eq!(
        c.check_favorite(StoreKind::GameBananaHuds, &gb(2))
            .await
            .unwrap(),
        Availability::Unavailable
    );
    assert_eq!(
        c.check_favorite(StoreKind::Crosshairs, &gb(3))
            .await
            .unwrap(),
        Availability::Unavailable
    );
    assert_eq!(
        c.check_favorite(StoreKind::GameBananaHuds, &gb(4))
            .await
            .unwrap(),
        Availability::Unavailable
    );
    assert_eq!(
        c.check_favorite(StoreKind::GameBananaHuds, &gb(5))
            .await
            .unwrap(),
        Availability::Unavailable
    );
    let err = c
        .check_favorite(StoreKind::GameBananaHuds, &gb(6))
        .await
        .unwrap_err();
    assert!(
        matches!(err, CheckFavoriteError::Http { status: 500, .. }),
        "{err:?}"
    );
}

#[tokio::test]
async fn gamebanana_failures_are_could_not_check() {
    let env = store_env().await;
    for id in [7, 8, 9] {
        star_row(&env, "huds_gb", "gb", &id.to_string(), None);
    }
    profile(&env, "Mod", 7, ResponseTemplate::new(429)).await;
    profile(
        &env,
        "Mod",
        8,
        ResponseTemplate::new(200).set_body_string("{\"nope\":1}"),
    )
    .await;
    profile(
        &env,
        "Mod",
        9,
        ResponseTemplate::new(200).set_body_string(""),
    )
    .await;
    let c = &env.client;
    let k = StoreKind::GameBananaHuds;
    let rate = c.check_favorite(k, &gb(7)).await.unwrap_err();
    assert!(
        matches!(rate, CheckFavoriteError::RateLimited { .. }),
        "{rate:?}"
    );
    let bad = c.check_favorite(k, &gb(8)).await.unwrap_err();
    assert!(
        matches!(bad, CheckFavoriteError::Malformed { .. }),
        "{bad:?}"
    );
    let empty = c.check_favorite(k, &gb(9)).await.unwrap_err();
    assert!(
        matches!(empty, CheckFavoriteError::Throttled { .. }),
        "{empty:?}"
    );
    let not = c.check_favorite(k, &gb(10)).await.unwrap_err();
    assert!(
        matches!(not, CheckFavoriteError::NotFavorite { .. }),
        "{not:?}"
    );
}

#[tokio::test]
async fn an_unreachable_gamebanana_is_a_network_failure() {
    let env = store_env().await;
    star_row(&env, "sounds", "gb", "1", None);
    let db = Database::open(&env.dir).unwrap();
    let offline = Endpoints::default().with_gamebanana("http://127.0.0.1:1/apiv11");
    let client = StoreClient::new(db, env.dir.clone(), offline).with_config(fast_config());
    let err = client
        .check_favorite(StoreKind::Sounds, &gb(1))
        .await
        .unwrap_err();
    assert!(matches!(err, CheckFavoriteError::Network { .. }), "{err:?}");
}

#[tokio::test]
async fn a_gamebanana_addon_favorite_reads_the_mod_profile() {
    let env = store_env().await;
    star_row(&env, "addons", "gb", "11", None);
    profile(&env, "Mod", 11, page(11, 2)).await;
    let got = env
        .client
        .check_favorite(StoreKind::Addons, &gb(11))
        .await
        .unwrap();
    assert_eq!(got, Availability::Available);
}

#[tokio::test]
async fn curated_probes_map_their_statuses() {
    let env = store_env().await;
    let ranged = ResponseTemplate::new(206).set_body_string("a");
    Mock::given(method("GET"))
        .and(path("/repo/a/archive/h.zip"))
        .and(header("range", "bytes=0-0"))
        .respond_with(ranged)
        .mount(&env.server)
        .await;
    let a = curated_at(&env, "a", "/repo/a/archive/h.zip");
    let moved = format!("{}/repo/b/gone.zip", env.server.uri());
    probe_answer(
        &env,
        "/repo/b/archive/h.zip",
        ResponseTemplate::new(302).insert_header("location", moved.as_str()),
    )
    .await;
    probe_answer(&env, "/repo/b/gone.zip", ResponseTemplate::new(404)).await;
    let b = curated_at(&env, "b", "/repo/b/archive/h.zip");
    let statuses = [
        (416, Ok(Availability::Available)),
        (410, Ok(Availability::Unavailable)),
        (451, Ok(Availability::Unavailable)),
        (403, Err(403)),
        (503, Err(503)),
    ];
    let c = &env.client;
    assert_eq!(
        c.check_favorite(StoreKind::CuratedHuds, &a).await.unwrap(),
        Availability::Available
    );
    assert_eq!(
        c.check_favorite(StoreKind::CuratedHuds, &b).await.unwrap(),
        Availability::Unavailable
    );
    for (status, want) in statuses {
        let route = format!("/repo/s{status}/archive/h.zip");
        probe_answer(&env, &route, ResponseTemplate::new(status)).await;
        let id = curated_at(&env, &format!("s{status}"), &route);
        match (c.check_favorite(StoreKind::CuratedHuds, &id).await, want) {
            (Ok(got), Ok(w)) => assert_eq!(got, w, "{status}"),
            (Err(CheckFavoriteError::Http { status: s, .. }), Err(w)) => assert_eq!(s, w),
            (got, want) => panic!("{status}: {got:?} against {want:?}"),
        }
    }
}

#[tokio::test]
async fn a_rate_limited_probe_is_asked_once() {
    let env = store_env().await;
    probe_answer(&env, "/repo/r/archive/h.zip", ResponseTemplate::new(429)).await;
    let id = curated_at(&env, "r", "/repo/r/archive/h.zip");
    let err = env
        .client
        .check_favorite(StoreKind::CuratedHuds, &id)
        .await
        .unwrap_err();
    assert!(
        matches!(err, CheckFavoriteError::RateLimited { .. }),
        "{err:?}"
    );
    let asked = env.server.received_requests().await.unwrap();
    assert_eq!(
        asked
            .iter()
            .filter(|r| r.url.path() == "/repo/r/archive/h.zip")
            .count(),
        1
    );
}

#[tokio::test]
async fn a_pruned_mastercomfig_addon_is_probed_from_its_snapshot() {
    let env = store_env().await;
    let flat = "mastercomfig-addon-flat-mouse.vpk";
    probe_answer(&env, "/gh/addons/flat.vpk", ResponseTemplate::new(200)).await;
    let url = format!("{}/gh/addons/flat.vpk", env.server.uri());
    star_row(&env, "addons", "addon", flat, Some(&url));
    let id = StoreItemId::Addon(AddonName::new(flat).unwrap());
    let got = env
        .client
        .check_favorite(StoreKind::Addons, &id)
        .await
        .unwrap();
    assert_eq!(got, Availability::Available);
}

#[tokio::test]
async fn a_non_https_snapshot_url_is_refused_unasked() {
    let env = store_env().await;
    star_row(
        &env,
        "curated",
        "curated",
        "plain",
        Some("http://192.0.2.1/x.zip"),
    );
    let id = StoreItemId::Curated("plain".into());
    let err = env
        .client
        .check_favorite(StoreKind::CuratedHuds, &id)
        .await
        .unwrap_err();
    assert!(
        matches!(&err, CheckFavoriteError::Network { message, .. } if message == "not an https or loopback address"),
        "{err:?}"
    );
}

#[tokio::test]
async fn a_curated_favorite_with_no_address_anywhere_is_unavailable() {
    let env = store_env().await;
    star_row(&env, "curated", "curated", "bare", None);
    let id = StoreItemId::Curated("bare".into());
    let got = env
        .client
        .check_favorite(StoreKind::CuratedHuds, &id)
        .await
        .unwrap();
    assert_eq!(got, Availability::Unavailable);
}
