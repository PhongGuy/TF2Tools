use tf2tools_app::widgets::sync_banner::banner_text;
use tf2tools_core::StoreKind;

#[test]
fn each_gamebanana_store_names_itself_as_v5_does() {
    assert_eq!(
        banner_text(StoreKind::Sounds, false),
        "Updating the sound list from GameBanana..."
    );
    assert_eq!(
        banner_text(StoreKind::Crosshairs, false),
        "Updating the crosshair list from GameBanana..."
    );
    assert_eq!(
        banner_text(StoreKind::GameBananaHuds, true),
        "Updating the HUD list from GameBanana... Not all items loaded yet."
    );
}
