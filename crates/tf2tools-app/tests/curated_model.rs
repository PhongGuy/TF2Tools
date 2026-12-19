use std::collections::BTreeSet;

use tf2tools_app::pages::hud_store::curated::{
    CURATED_SORTS, CuratedFilter, CuratedHud, CuratedSort, Facet, Os, count_label, facets,
    social_url, sort_label, sort_shown,
};

const RAYSHUD: &str = r#"{"name":"rayshud","author":"raysfire","contributors":["CriticalFlaw"],
  "social":{"steam_group":"rayshud","discord":"/hTdtK9vBhE"},"releaseDate":"2015-04-01",
  "flags":["menus","scoreboards","crosshairs","minmode"],
  "traits":{"os":["windows","mac","linux"],"gamemode":["tournament","comp"],"res":["4/3","16/9"]},
  "tags":["minimal"],"verified":true,"resources":["banner","menu"]}"#;

fn hud(id: &str, author: &str, json: &str) -> CuratedHud {
    CuratedHud::parse(id, id, author, Some("https://github.com/x/y"), vec![], json)
}

fn sample() -> Vec<CuratedHud> {
    vec![
        hud(
            "budhud",
            "Whisker",
            r#"{"flags":["menus"],"tags":["colorful"],"traits":{"os":["windows"],"gamemode":["casual"],"res":["16/9"]}}"#,
        ),
        hud(
            "prehud",
            "Pre",
            r#"{"prerelease":true,"flags":["menus","minmode"],"traits":{"os":["linux","windows"]}}"#,
        ),
        hud("rayshud", "raysfire", RAYSHUD),
    ]
}

fn shown(filter: &CuratedFilter, huds: &[CuratedHud]) -> Vec<String> {
    filter
        .apply(huds)
        .into_iter()
        .map(|i| huds[i].hud_id.clone())
        .collect()
}

#[test]
fn parses_hud_db_data() {
    let h = hud("rayshud", "raysfire", RAYSHUD);
    assert!(h.verified && !h.prerelease);
    assert_eq!(h.flags, ["menus", "scoreboards", "crosshairs", "minmode"]);
    assert_eq!(h.os, ["windows", "mac", "linux"]);
    assert_eq!(h.gamemodes, ["tournament", "comp"]);
    assert_eq!(h.resolutions, ["4/3", "16/9"]);
    assert_eq!(h.tags, ["minimal"]);
    assert_eq!(h.contributors, ["CriticalFlaw"]);
    assert_eq!(h.release_date.as_deref(), Some("2015-04-01"));
    assert_eq!(
        h.socials,
        [
            ("discord".to_string(), "/hTdtK9vBhE".to_string()),
            ("steam_group".to_string(), "rayshud".to_string())
        ]
    );
    assert_eq!(h.values(Facet::Resolution), ["4/3", "16/9"]);
    let broken = hud("x", "y", "not json");
    assert_eq!(
        (
            broken.hud_id.as_str(),
            broken.flags.len(),
            broken.prerelease
        ),
        ("x", 0, false)
    );
}

#[test]
fn defaults_hide_prereleases_and_preset_the_os() {
    let huds = sample();
    let f = CuratedFilter::new(Os::Linux);
    assert_eq!(f.os, BTreeSet::from([Os::Linux]));
    assert!(f.hide_prerelease);
    assert_eq!(shown(&f, &huds), ["rayshud"]);
    let f = CuratedFilter::new(Os::Windows);
    assert_eq!(shown(&f, &huds), ["budhud", "rayshud"]);
    assert_eq!(Os::ALL.map(Os::key), ["windows", "mac", "linux"]);
    assert!(Os::ALL.contains(&Os::current()));
}

#[test]
fn search_matches_name_or_author_ignoring_case() {
    let huds = sample();
    let mut f = CuratedFilter::new(Os::Windows);
    f.search = "BUD".into();
    assert_eq!(shown(&f, &huds), ["budhud"]);
    f.search = "Raysf".into();
    assert_eq!(shown(&f, &huds), ["rayshud"]);
}

#[test]
fn flags_need_all_and_other_facets_need_any() {
    let huds = sample();
    let mut f = CuratedFilter::new(Os::Windows);
    f.hide_prerelease = false;
    f.toggle(Facet::Flag, "menus");
    assert_eq!(shown(&f, &huds), ["budhud", "prehud", "rayshud"]);
    f.toggle(Facet::Flag, "minmode");
    assert_eq!(shown(&f, &huds), ["prehud", "rayshud"]);
    f.toggle(Facet::Flag, "menus");
    f.toggle(Facet::Flag, "minmode");
    assert!(
        f.selected(Facet::Flag).is_empty(),
        "a second toggle removes"
    );
    f.toggle(Facet::Gamemode, "casual");
    f.toggle(Facet::Gamemode, "comp");
    assert_eq!(shown(&f, &huds), ["budhud", "rayshud"]);
    f.toggle(Facet::Tag, "minimal");
    assert_eq!(shown(&f, &huds), ["rayshud"]);
    f.toggle(Facet::Resolution, "4/3");
    assert_eq!(shown(&f, &huds), ["rayshud"]);
}

#[test]
fn os_is_any_of_and_clear_restores_v5_defaults() {
    let huds = sample();
    let mut f = CuratedFilter::new(Os::Mac);
    assert_eq!(shown(&f, &huds), ["rayshud"]);
    f.toggle_os(Os::Windows);
    assert_eq!(shown(&f, &huds), ["budhud", "rayshud"]);
    f.search = "zzz".into();
    f.hide_prerelease = false;
    f.toggle(Facet::Tag, "minimal");
    f.clear();
    assert_eq!(f.search, "");
    assert!(f.os.is_empty(), "clear empties the OS filter");
    assert!(f.hide_prerelease);
    assert!(f.selected(Facet::Tag).is_empty());
    assert_eq!(shown(&f, &huds), ["budhud", "rayshud"]);
}

#[test]
fn facets_are_sorted_and_unique_and_the_count_reads_as_v5() {
    let huds = sample();
    assert_eq!(
        facets(&huds, Facet::Flag),
        ["crosshairs", "menus", "minmode", "scoreboards"]
    );
    assert_eq!(facets(&huds, Facet::Resolution), ["16/9", "4/3"]);
    assert_eq!(count_label(2, 304), "2 of 304 HUDs");
}

#[test]
fn a_filter_is_active_like_v5_s_has_active_filters() {
    let mut first_load = CuratedFilter::new(Os::Linux);
    assert!(first_load.is_active(), "the OS preset is a filter");
    first_load.clear();
    assert!(!first_load.is_active(), "cleared");
    let edits: [fn(&mut CuratedFilter); 7] = [
        |f| f.search = "bud".into(),
        |f| f.toggle_os(Os::Mac),
        |f| f.hide_prerelease = false,
        |f| f.toggle(Facet::Flag, "menus"),
        |f| f.toggle(Facet::Tag, "minimal"),
        |f| f.toggle(Facet::Gamemode, "casual"),
        |f| f.toggle(Facet::Resolution, "16/9"),
    ];
    for (ix, edit) in edits.into_iter().enumerate() {
        let mut f = CuratedFilter::new(Os::Linux);
        f.clear();
        edit(&mut f);
        assert!(f.is_active(), "edit {ix}");
    }
}

#[test]
fn a_hud_listing_no_os_passes_the_os_filter() {
    let huds = vec![
        hud("kn-hud", "KN", r#"{"flags":["menus"]}"#),
        hud("winhud", "W", r#"{"traits":{"os":["windows"]}}"#),
    ];
    let f = CuratedFilter::new(Os::Linux);
    assert_eq!(shown(&f, &huds), ["kn-hud"]);
    let f = CuratedFilter::new(Os::Windows);
    assert_eq!(shown(&f, &huds), ["kn-hud", "winhud"]);
}

// hud-db stores handles, not links: each key v5 knows becomes its site's page.
#[test]
fn each_known_social_handle_becomes_its_page() {
    let cases = [
        ("discord", "/hTdtK9vBhE", "https://discord.gg/hTdtK9vBhE"),
        ("discord", "hTdtK9vBhE", "https://discord.gg/hTdtK9vBhE"),
        (
            "steam_group",
            "rayshud",
            "https://steamcommunity.com/groups/rayshud",
        ),
        (
            "steam_profile",
            "76561197970669109",
            "https://steamcommunity.com/profiles/76561197970669109",
        ),
        ("twitter", "raysfire", "https://twitter.com/raysfire"),
        ("youtube", "c/raysfire", "https://youtube.com/c/raysfire"),
        ("twitch", "raysfire", "https://twitch.tv/raysfire"),
        ("github", "raysfire", "https://github.com/raysfire"),
    ];
    for (key, value, url) in cases {
        assert_eq!(
            social_url(key, value).as_deref(),
            Some(url),
            "{key}: {value}"
        );
    }
}

// A value that is already an https web page opens as it is, whatever its key.
#[test]
fn a_social_that_is_already_a_link_passes_through() {
    for (key, value) in [
        ("support", "https://ko-fi.com/raysfire"),
        ("album", "https://imgur.com/a/abc"),
        ("discord", "https://discord.gg/abc"),
    ] {
        assert_eq!(social_url(key, value).as_deref(), Some(value), "{key}");
    }
}

// Anything the app cannot turn into a web page is hidden rather than opened raw.
#[test]
fn a_social_that_is_not_a_page_is_hidden() {
    for (key, value) in [
        ("support", "ko-fi.com/raysfire"),
        ("album", "abc"),
        ("website", "example.invalid"),
        ("discord", ""),
        ("twitch", "  "),
        ("website", "javascript:alert(1)"),
        ("website", "file:///etc/passwd"),
        ("website", "http://example.invalid/x"),
        ("website", "https://user@evil"),
        ("website", r"https://x@\\host\x.exe"),
        ("website", "search-ms:query=x"),
    ] {
        assert_eq!(social_url(key, value), None, "{key}: {value:?}");
    }
}

#[test]
fn facet_values_that_differ_only_in_case_are_one_chip_and_one_filter() {
    let huds = vec![
        hud("a", "A", r#"{"tags":["Customization","comp"]}"#),
        hud("b", "B", r#"{"tags":["customization","Comp"]}"#),
        hud("c", "C", r#"{"tags":["customization"]}"#),
    ];
    // The commoner spelling names the chip; a tie goes to the lowercase one.
    assert_eq!(facets(&huds, Facet::Tag), ["comp", "customization"]);
    let mut filter = CuratedFilter::new(Os::current());
    filter.os.clear();
    filter.toggle(Facet::Tag, "comp");
    assert_eq!(shown(&filter, &huds), ["a", "b"]);
    // A card's own spelling reads as the same selection, and toggles it off.
    assert!(filter.is_selected(Facet::Tag, "Comp"));
    filter.toggle(Facet::Tag, "Comp");
    assert!(!filter.is_selected(Facet::Tag, "comp"));
    assert_eq!(shown(&filter, &huds), ["a", "b", "c"]);
}

// alphaHUD (2020), BravoHUD (2024), charlie (no date), Delta (a date that is no date), echo
// (2022) and a second "echo" under the id "echo2" (2022), in the store's binary name order.
fn dated() -> Vec<CuratedHud> {
    let hud =
        |id: &str, name: &str, json: &str| CuratedHud::parse(id, name, "a", None, vec![], json);
    vec![
        hud("bravo", "BravoHUD", r#"{"releaseDate":"2024-05-05"}"#),
        hud("delta", "Delta", r#"{"releaseDate":"soon"}"#),
        hud("alpha", "alphaHUD", r#"{"releaseDate":"2020-01-01"}"#),
        hud("charlie", "charlie", "{}"),
        hud("echo2", "echo", r#"{"releaseDate":"2022-02-02"}"#),
        hud("echo", "echo", r#"{"releaseDate":"2022-02-02"}"#),
    ]
}

fn sorted(huds: &[CuratedHud], sort: CuratedSort) -> Vec<String> {
    let mut shown: Vec<usize> = (0..huds.len()).collect();
    sort_shown(huds, &mut shown, sort);
    shown.into_iter().map(|i| huds[i].hud_id.clone()).collect()
}

#[test]
fn name_sort_ignores_case_and_breaks_ties_by_id() {
    assert_eq!(
        sorted(&dated(), CuratedSort::Name),
        ["alpha", "bravo", "charlie", "delta", "echo", "echo2"]
    );
}

#[test]
fn newest_puts_missing_and_malformed_dates_last() {
    assert_eq!(
        sorted(&dated(), CuratedSort::Newest),
        ["bravo", "echo", "echo2", "alpha", "charlie", "delta"]
    );
}

#[test]
fn sorting_keeps_only_the_shown_huds() {
    let huds = dated();
    let mut shown = vec![3, 0];
    sort_shown(&huds, &mut shown, CuratedSort::Newest);
    assert_eq!(shown, [0, 3]);
}

#[test]
fn the_sort_menu_lists_each_sort_once() {
    let keys: Vec<_> = CURATED_SORTS.iter().map(|(key, _)| *key).collect();
    assert_eq!(keys, ["Name", "Newest"]);
    assert_eq!(
        CURATED_SORTS[0].1,
        CuratedSort::Name,
        "the default is first"
    );
    assert_eq!(CURATED_SORTS[1].1, CuratedSort::Newest);
    assert_eq!(sort_label(CuratedSort::Name), "Name");
    assert_eq!(sort_label(CuratedSort::Newest), "Newest");
}
