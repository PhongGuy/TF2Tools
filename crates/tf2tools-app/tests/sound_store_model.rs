use gpui_kit::assets::IconName;
use tf2tools_app::pages::sound_store::model::{
    Category, LibraryMark, banner_count, banner_percent, banner_text, category_label,
};
use tf2tools_app::sync::SyncTick;

#[test]
fn categories_follow_v5_s_pills() {
    let labels: Vec<_> = Category::ALL.iter().map(|c| c.label()).collect();
    assert_eq!(labels, ["All", "Hitsounds", "Killsounds"]);
    let slugs: Vec<_> = Category::ALL.iter().map(|c| c.slug()).collect();
    assert_eq!(slugs, ["all", "hitsound", "killsound"]);
    let filters: Vec<_> = Category::ALL.iter().map(|c| c.filter()).collect();
    assert_eq!(filters, [None, Some("hitsound"), Some("killsound")]);
}

#[test]
fn only_hitsounds_and_killsounds_have_a_category_badge() {
    assert_eq!(
        category_label(Some("hitsound")).as_deref(),
        Some("Hitsound")
    );
    assert_eq!(
        category_label(Some("killsound")).as_deref(),
        Some("Killsound")
    );
    assert_eq!(category_label(Some("sound")), None);
    assert_eq!(category_label(None), None);
}

#[test]
fn the_banner_reads_as_v5_s() {
    assert_eq!(
        banner_text(false),
        "Updating the sound list from GameBanana..."
    );
    assert_eq!(
        banner_text(true),
        "Updating the sound list from GameBanana... Not all items loaded yet."
    );
    let tick = SyncTick {
        fetched: 1215,
        total: 19718,
        part: None,
    };
    assert_eq!(
        banner_count(tick).as_deref(),
        Some("1,215 of 19,718 checked")
    );
    assert_eq!(banner_count(SyncTick::default()), None);
    assert!((banner_percent(tick) - 6.162).abs() < 0.01);
    assert_eq!(
        banner_percent(SyncTick {
            fetched: 15,
            total: 0,
            part: None,
        }),
        0.0
    );
    assert_eq!(
        banner_percent(SyncTick {
            fetched: 20,
            total: 10,
            part: None,
        }),
        100.0
    );
}

// A card's button names how much of the item the library holds, with the icon of that state.
#[test]
fn a_cards_library_mark_names_its_share_with_a_matching_icon() {
    let absent = LibraryMark::Absent;
    assert_eq!(absent.label(), "Download");
    assert_eq!(absent.icon(), IconName::Download);
    let part = LibraryMark::Part { held: 2, total: 13 };
    assert_eq!(part.label(), "2 of 13 in library");
    assert_eq!(part.icon(), IconName::Download);
    let whole = LibraryMark::Whole;
    assert_eq!(whole.label(), "In Library");
    assert_eq!(whole.icon(), IconName::CircleCheck);
}
