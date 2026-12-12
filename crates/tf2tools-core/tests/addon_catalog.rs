//! GameBanana add-on sections and live profile reads.

use serde_json::{Value, json};
use tf2tools_core::{AddonSection, BrowseError, GbId};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::common::store_env;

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
