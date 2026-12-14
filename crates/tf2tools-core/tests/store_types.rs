//! The store's public types: v5's defaults, sharing across tasks, and the per-store sync
//! status the Settings page shows.

use crate::common;

use std::time::Duration;

use common::{sql, temp_data_dir};
use tf2tools_core::{AddonCard, AddonCatalog, AddonSection, BrowseError, GbId};
use tf2tools_core::{
    CatalogueKind, CatalogueSyncStatus, Database, DemosEndpoints, DownloadError, DownloadPhase,
    DownloadProgress, Endpoints, FilesError, ImageError, LogsEndpoints, PreviewError, QueryError,
    StoreClient, StoreConfig, StoreFile, StoreItem, StoreItemId, StoreKind, StoreSyncStatus,
    SyncError, SyncOutcome, SyncProgress,
};
use tf2tools_core::{CommunityMap, MapDownloadError, MapEntry, MapRemoveError, MapState};

fn assert_send_sync<T: Send + Sync + std::fmt::Debug + 'static>() {}

fn assert_send<T: Send>(_: &T) {}

#[test]
fn store_types_are_send_sync_debug() {
    assert_send_sync::<StoreClient>();
    assert_send_sync::<Endpoints>();
    assert_send_sync::<StoreConfig>();
    assert_send_sync::<StoreKind>();
    assert_send_sync::<StoreSyncStatus>();
    assert_send_sync::<CatalogueKind>();
    assert_send_sync::<CatalogueSyncStatus>();
    assert_send_sync::<SyncError>();
    assert_send_sync::<QueryError>();
    assert_send_sync::<FilesError>();
    assert_send_sync::<DownloadError>();
    assert_send_sync::<PreviewError>();
    assert_send_sync::<ImageError>();
    assert_send_sync::<StoreItem>();
    assert_send_sync::<StoreItemId>();
    assert_send_sync::<StoreFile>();
    assert_send_sync::<SyncProgress>();
    assert_send_sync::<SyncOutcome>();
    assert_send_sync::<DownloadProgress>();
    assert_send_sync::<DownloadPhase>();
    assert_send_sync::<CommunityMap>();
    assert_send_sync::<MapEntry>();
    assert_send_sync::<MapState>();
    assert_send_sync::<MapDownloadError>();
    assert_send_sync::<MapRemoveError>();
    assert_send_sync::<AddonCard>();
    assert_send_sync::<AddonSection>();
    assert_send_sync::<AddonCatalog>();
    assert_send_sync::<BrowseError>();
}

#[test]
fn the_addon_profile_future_is_send() {
    let (_tmp, dir) = temp_data_dir();
    let client = StoreClient::new(
        Database::open(&dir).unwrap(),
        dir.clone(),
        Endpoints::default(),
    );
    let catalog = client.addon_catalog();
    assert_send(&catalog.profile(GbId::new(1)));
}

#[test]
fn item_files_and_preview_futures_are_send() {
    let (_tmp, dir) = temp_data_dir();
    let client = StoreClient::new(
        Database::open(&dir).unwrap(),
        dir.clone(),
        Endpoints::default(),
    );
    sql(&dir)
        .execute(
            "INSERT INTO store_sounds (gb_id, name, fetched_at) VALUES (1, 'a', 'x')",
            [],
        )
        .unwrap();
    let item = client.store_items(StoreKind::Sounds).unwrap().remove(0);
    // Built and dropped unpolled: only the futures' types are under test.
    assert_send(&client.item_files(StoreKind::Sounds, item.id()));
    assert_send(&client.preview_audio(&item));
    assert_send(&client.fetch_image("https://images.gamebanana.com/a.jpg"));
}

#[test]
fn store_kinds_list_all_five_in_order() {
    assert_eq!(
        StoreKind::ALL,
        [
            StoreKind::CuratedHuds,
            StoreKind::GameBananaHuds,
            StoreKind::Sounds,
            StoreKind::Crosshairs,
            StoreKind::Addons,
        ]
    );
}

#[test]
fn config_defaults_are_v5s_and_can_be_raised() {
    const MB: u64 = 1024 * 1024;
    let config = StoreConfig::default();
    assert_eq!(config.page_limit(StoreKind::GameBananaHuds, 800), 500);
    assert_eq!(config.page_limit(StoreKind::Crosshairs, 97), 500);
    assert_eq!(config.page_limit(StoreKind::Sounds, 19718), 1447);
    assert_eq!(config.page_limit(StoreKind::Sounds, 30), 3);
    assert_eq!(config.page_limit(StoreKind::Sounds, 0), 500);
    assert_eq!(config.request_spacing(), Duration::from_millis(200));
    assert_eq!(config.retry_backoff(), Duration::from_secs(2));
    let caps: Vec<u64> = StoreKind::ALL.iter().map(|k| config.size_cap(*k)).collect();
    assert_eq!(caps, [200 * MB, 200 * MB, 100 * MB, 50 * MB, 50 * MB]);
    assert_eq!(
        (config.connect_timeout(), config.read_timeout()),
        (Duration::from_secs(10), Duration::from_secs(30))
    );

    let raised = config
        .with_page_limit(StoreKind::Sounds, 2000)
        .with_request_spacing(Duration::ZERO)
        .with_retry_backoff(Duration::from_millis(5))
        .with_size_cap(StoreKind::Sounds, 10)
        .with_timeouts(Duration::from_secs(1), Duration::from_secs(2));
    assert_eq!(raised.page_limit(StoreKind::Sounds, 19718), 2000);
    assert_eq!(raised.page_limit(StoreKind::Crosshairs, 97), 500);
    assert_eq!(raised.request_spacing(), Duration::ZERO);
    assert_eq!(raised.retry_backoff(), Duration::from_millis(5));
    assert_eq!(raised.size_cap(StoreKind::Sounds), 10);
    assert_eq!(raised.size_cap(StoreKind::Crosshairs), 50 * MB);
    assert_eq!(
        (raised.connect_timeout(), raised.read_timeout()),
        (Duration::from_secs(1), Duration::from_secs(2))
    );
}

#[test]
fn endpoints_default_to_production_and_can_be_redirected() {
    let prod = Endpoints::default();
    assert_eq!(prod.gamebanana(), "https://gamebanana.com/apiv11");
    assert_eq!(prod.github_api(), "https://api.github.com");
    assert_eq!(prod.github(), "https://github.com");
    assert_eq!(
        prod.preview_prefixes(),
        [
            "https://files.gamebanana.com/",
            "https://sounds.gamebanana.com/"
        ]
    );
    assert_eq!(
        prod.image_prefixes(),
        [
            "https://images.gamebanana.com/",
            "https://raw.githubusercontent.com/"
        ]
    );
    let mock = prod
        .with_gamebanana("http://h/apiv11")
        .with_github_api("http://h/gh-api")
        .with_github("http://h/gh")
        .with_preview_prefixes(["http://h/preview/"])
        .with_image_prefixes(["http://h/img/"]);
    assert_eq!(
        (mock.gamebanana(), mock.github_api(), mock.github()),
        ("http://h/apiv11", "http://h/gh-api", "http://h/gh")
    );
    assert_eq!(mock.preview_prefixes(), ["http://h/preview/"]);
    assert_eq!(mock.image_prefixes(), ["http://h/img/"]);
}

#[test]
fn sync_status_on_a_fresh_database_is_empty() {
    let (_tmp, dir) = temp_data_dir();
    let client = StoreClient::new(Database::open(&dir).unwrap(), dir, Endpoints::default());
    let status = client.sync_status().unwrap();
    let kinds: Vec<StoreKind> = status.iter().map(|s| s.kind()).collect();
    assert_eq!(kinds, StoreKind::ALL);
    assert!(
        status
            .iter()
            .all(|s| s.last_synced().is_none() && s.item_count() == 0)
    );
}

#[test]
fn sync_status_reports_every_store_in_order() {
    let (_tmp, dir) = temp_data_dir();
    let db = Database::open(&dir).unwrap();
    sql(&dir)
        .execute_batch(
            "INSERT INTO store_cache_meta (key, value) VALUES
                ('sounds_last_synced', '2026-07-04T17:57:10.373011226+00:00'),
                ('huds_gb_last_synced', '2026-07-04T17:45:57.430Z'),
                ('sounds_sync_page', '12');
             INSERT INTO store_sounds (gb_id, name, fetched_at) VALUES (1, 'a', 'x'), (2, 'b', 'x');
             INSERT INTO store_addons (asset_name, display_name, download_url, release_tag, fetched_at)
                VALUES ('mastercomfig-addon-a.vpk', 'A', 'u', '1', 'x');",
        )
        .unwrap();
    let client = StoreClient::new(db, dir.clone(), Endpoints::default());
    let status = client.sync_status().unwrap();
    let rows: Vec<(StoreKind, Option<&str>, u64)> = status
        .iter()
        .map(|s| (s.kind(), s.last_synced(), s.item_count()))
        .collect();
    assert_eq!(
        rows,
        [
            (StoreKind::CuratedHuds, None, 0),
            (
                StoreKind::GameBananaHuds,
                Some("2026-07-04T17:45:57.430Z"),
                0
            ),
            (
                StoreKind::Sounds,
                Some("2026-07-04T17:57:10.373011226+00:00"),
                2
            ),
            (StoreKind::Crosshairs, None, 0),
            (StoreKind::Addons, None, 1),
        ]
    );
}

#[test]
fn no_endpoint_reaches_the_tf2_wiki() {
    for prefix in Endpoints::default().image_prefixes() {
        assert!(!prefix.contains("wiki.teamfortress.com"), "{prefix}");
    }
}

#[test]
fn demos_endpoints_follow_the_store_base() {
    let prod = Endpoints::default();
    assert_eq!(prod.demos(), &DemosEndpoints::default());
    assert_eq!(prod.demos().api(), "https://api.demos.tf");

    let local = Endpoints::loopback("http://x");
    assert_eq!(local.demos(), &DemosEndpoints::loopback("http://x/demostf"));
    assert_eq!(local.demos().api(), "http://x/demostf");
    assert_eq!(
        local.demos().files(),
        ["http://x/demostf/files", "http://x/demostf/freezer"]
    );

    let moved = local.with_demos(DemosEndpoints::loopback("http://y"));
    assert_eq!(moved.demos().api(), "http://y");
    assert_eq!(moved.gamebanana(), "http://x/apiv11");
}

#[test]
fn logs_endpoints_follow_the_store_base() {
    let prod = Endpoints::default();
    assert_eq!(prod.logs(), &LogsEndpoints::default());
    assert_eq!(prod.logs().logs_tf(), "https://logs.tf");
    assert_eq!(prod.logs().steam_community(), "https://steamcommunity.com");

    let local = Endpoints::loopback("x");
    assert_eq!(local.logs().logs_tf(), "x/logstf");
    assert_eq!(local.logs(), &LogsEndpoints::loopback("x/logstf"));
    assert_eq!(local.logs().steam_community(), "x/logstf/steam");

    let moved = local.with_logs(LogsEndpoints::loopback("http://y"));
    assert_eq!(moved.logs().logs_tf(), "http://y");
    assert_eq!(moved.demos().api(), "x/demostf");
    assert_eq!(moved.gamebanana(), "x/apiv11");
}

#[test]
fn catalogue_status_on_a_fresh_database_is_empty() {
    let (_tmp, dir) = temp_data_dir();
    let client = StoreClient::new(Database::open(&dir).unwrap(), dir, Endpoints::default());
    assert_eq!(
        CatalogueKind::ALL,
        [
            CatalogueKind::GameBananaMaps,
            CatalogueKind::GameBananaAddons
        ]
    );
    let status = client.catalogue_sync_status().unwrap();
    let rows: Vec<(CatalogueKind, Option<&str>, u64)> = status
        .iter()
        .map(|s| (s.kind(), s.last_synced(), s.item_count()))
        .collect();
    assert_eq!(
        rows,
        [
            (CatalogueKind::GameBananaMaps, None, 0),
            (CatalogueKind::GameBananaAddons, None, 0),
        ]
    );
}

// The add-ons catalogue is as old as its oldest section walk. guis' 10:00+01:00 is 09:00 UTC,
// older than effects' 09:30Z though it sorts after it as text, so the times must be parsed.
#[test]
fn catalogue_status_counts_rows_and_takes_the_oldest_section_walk() {
    let (_tmp, dir) = temp_data_dir();
    let db = Database::open(&dir).unwrap();
    sql(&dir)
        .execute_batch(
            "INSERT INTO store_cache_meta (key, value) VALUES
                ('gb_maps_last_synced', '2026-12-01T10:00:00.000000+00:00'),
                ('gb_maps_sync_page', '3'),
                ('gb_addons_skins_last_synced', '2026-12-03T00:00:00.000000+00:00'),
                ('gb_addons_effects_last_synced', '2026-12-02T09:30:00Z'),
                ('gb_addons_guis_last_synced', '2026-12-02T10:00:00.000000+01:00'),
                ('gb_addons_textures_last_synced', '2026-12-04T00:00:00.000000+00:00'),
                ('gb_addons_gamefiles_last_synced', '2026-12-05T00:00:00.000000+00:00');
             INSERT INTO store_gb_maps (gb_id, name, download_rank, fetched_at)
                VALUES (1, 'a', 1, 'x'), (2, 'b', 2, 'x'), (3, 'c', 3, 'x');
             INSERT INTO store_gb_addons (gb_id, section, name, download_rank, fetched_at)
                VALUES (1, 'skins', 'a', 1, 'x'), (2, 'guis', 'b', 1, 'x');",
        )
        .unwrap();
    let client = StoreClient::new(db, dir.clone(), Endpoints::default());
    let status = client.catalogue_sync_status().unwrap();
    let rows: Vec<(CatalogueKind, Option<&str>, u64)> = status
        .iter()
        .map(|s| (s.kind(), s.last_synced(), s.item_count()))
        .collect();
    assert_eq!(
        rows,
        [
            (
                CatalogueKind::GameBananaMaps,
                Some("2026-12-01T10:00:00.000000+00:00"),
                3
            ),
            (
                CatalogueKind::GameBananaAddons,
                Some("2026-12-02T10:00:00.000000+01:00"),
                2
            ),
        ]
    );
}

#[test]
fn an_add_on_section_never_walked_leaves_the_catalogue_unsynced() {
    let (_tmp, dir) = temp_data_dir();
    let db = Database::open(&dir).unwrap();
    sql(&dir)
        .execute_batch(
            "INSERT INTO store_cache_meta (key, value) VALUES
                ('gb_addons_skins_last_synced', '2026-12-03T00:00:00.000000+00:00'),
                ('gb_addons_effects_last_synced', '2026-12-03T00:00:00.000000+00:00'),
                ('gb_addons_guis_last_synced', '2026-12-03T00:00:00.000000+00:00'),
                ('gb_addons_textures_last_synced', '2026-12-03T00:00:00.000000+00:00'),
                ('gb_addons_gamefiles_sync_page', '7');
             INSERT INTO store_gb_addons (gb_id, section, name, download_rank, fetched_at)
                VALUES (1, 'skins', 'a', 1, 'x');",
        )
        .unwrap();
    let client = StoreClient::new(db, dir.clone(), Endpoints::default());
    let addons = &client.catalogue_sync_status().unwrap()[1];
    assert_eq!(addons.kind(), CatalogueKind::GameBananaAddons);
    assert_eq!((addons.last_synced(), addons.item_count()), (None, 1));
}

// A stamp that does not parse is the oldest, so Settings shows it as "Unknown" like a store's.
#[test]
fn an_unreadable_section_stamp_is_the_oldest() {
    let (_tmp, dir) = temp_data_dir();
    let db = Database::open(&dir).unwrap();
    sql(&dir)
        .execute_batch(
            "INSERT INTO store_cache_meta (key, value) VALUES
                ('gb_addons_skins_last_synced', '2026-12-03T00:00:00.000000+00:00'),
                ('gb_addons_effects_last_synced', '2026-12-03T00:00:00.000000+00:00'),
                ('gb_addons_guis_last_synced', '1700000000'),
                ('gb_addons_textures_last_synced', '2026-12-03T00:00:00.000000+00:00'),
                ('gb_addons_gamefiles_last_synced', '2026-12-03T00:00:00.000000+00:00');",
        )
        .unwrap();
    let client = StoreClient::new(db, dir.clone(), Endpoints::default());
    let addons = &client.catalogue_sync_status().unwrap()[1];
    assert_eq!(addons.last_synced(), Some("1700000000"));
}
