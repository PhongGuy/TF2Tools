use crate::support;

use tf2tools_app::pages::graphics::model::{
    StatusCard, describe_install, detail, headline, preset_label, preset_line, status_card,
    update_to,
};
use tf2tools_core::{InstallMastercomfigError, MastercomfigStatus, Preset};

fn managed(version: &str) -> MastercomfigStatus {
    MastercomfigStatus::Managed {
        version: version.to_owned(),
        preset: Preset::Medium,
    }
}

#[test]
fn the_card_compares_the_install_with_the_recorded_release() {
    let outside = |v: Option<&str>| MastercomfigStatus::Outside {
        version: v.map(str::to_owned),
    };
    let saves = "Every change saves at once.";
    let take_over = "TF2Tools didn't install this mastercomfig. Take it over to pick a preset and change \
         settings here; your preset and settings carry over and your own cfg files stay.";
    let cases = [
        (
            MastercomfigStatus::NotInstalled,
            Some("9.100.1"),
            "mastercomfig isn't installed",
            "mastercomfig is a free set of graphics settings for TF2 that can make the game run \
             faster or look better. Install it to pick a preset.",
            None,
        ),
        (
            managed("9.100.1"),
            None,
            "mastercomfig 9.100.1 is installed",
            saves,
            None,
        ),
        (
            managed("9.100.1"),
            Some("9.100.1"),
            "mastercomfig 9.100.1 is installed and up to date",
            saves,
            None,
        ),
        (
            managed("9.100.1"),
            Some("9.101.0"),
            "mastercomfig 9.100.1 is installed",
            saves,
            Some("9.101.0"),
        ),
        (
            outside(Some("9.99.0")),
            Some("9.100.1"),
            "mastercomfig 9.99.0 is installed outside TF2Tools",
            take_over,
            None,
        ),
        (
            outside(None),
            None,
            "mastercomfig is installed outside TF2Tools",
            take_over,
            None,
        ),
    ];
    for (status, latest, head, line, update) in cases {
        let card = status_card(&status, latest);
        assert_eq!(headline(&card).as_ref(), head, "{status:?}");
        assert_eq!(detail(&card).as_ref(), line, "{status:?}");
        assert_eq!(update_to(&card), update, "{status:?}");
    }
    assert_eq!(
        status_card(&managed("9.100.1"), Some("9.101.0")),
        StatusCard::Installed {
            version: "9.100.1".to_owned(),
            latest: Some("9.101.0".to_owned())
        }
    );
}

#[test]
fn preset_lines_are_our_own_words() {
    let shown: Vec<(String, String)> = Preset::PICKER
        .iter()
        .map(|p| (preset_label(*p).to_string(), preset_line(*p).to_string()))
        .collect();
    let want = [
        ("Ultra", "Everything on, for fast PCs and screenshots"),
        (
            "High",
            "Sharper textures and more effects, for a capable PC",
        ),
        ("Medium", "A balance of look and frame rate for most PCs"),
        ("Low", "Fewer effects and softer textures, for low-end PCs"),
        ("Custom", "Only the settings you pick; TF2 decides the rest"),
    ]
    .map(|(l, d)| (l.to_owned(), d.to_owned()));
    assert_eq!(shown, want);
}

#[test]
fn install_failures_read_as_player_words() {
    let busy = describe_install(&InstallMastercomfigError::RateLimited {
        url: "https://github.com/x".to_owned(),
    });
    assert_eq!(
        busy.message,
        "GitHub is busy right now. Wait a few minutes, then try again."
    );
    let held = describe_install(&InstallMastercomfigError::Io {
        path: "/games/tf/custom".into(),
        source: std::io::Error::other("in use"),
    });
    assert!(
        held.message.contains("Make sure TF2 is closed"),
        "{}",
        held.message
    );
    for failure in [
        busy,
        held,
        describe_install(&InstallMastercomfigError::NoRelease),
    ] {
        support::assert_plain(&failure.message);
    }
}

#[test]
fn only_a_newer_release_is_offered_as_an_update() {
    let offered = |installed: &str, latest: &str| {
        update_to(&status_card(&managed(installed), Some(latest))).map(str::to_owned)
    };
    // Numeric per part: 9.100.1 is newer than 9.99.3.
    assert_eq!(offered("9.99.3", "9.100.1").as_deref(), Some("9.100.1"));
    assert_eq!(offered("9.100.1", "9.99.3"), None);
    assert_eq!(offered("9.100.1", "9.100.1"), None);
    assert_eq!(offered("unknown", "9.100.1").as_deref(), Some("9.100.1"));
    assert_eq!(offered("9.100.1", "nightly"), None);
    assert_eq!(
        offered("v9.100.1", "9.100.1"),
        None,
        "a leading v is ignored"
    );
}
