//! The Maps page's GameBanana source: the synced grid, its Selects and search, and details.

use crate::support;
use crate::support::maps::{
    fake_maps_sync, maps_shell, maps_shell_found, open_gamebanana, open_maps, seed_map_library,
    seed_maps, shown, wheel_into_view,
};

use gpui_kit::{Bounds, Pixels, TestAppContext, px};
use tf2tools_app::favorites::Favorites;
use tf2tools_app::ids;
use tf2tools_app::pages::maps::MapsSource;
use tf2tools_app::shell::route::Page;
use tf2tools_app::store_grid::SEARCH_DEBOUNCE;
use tf2tools_core::{AddonSection, Favorite, GbId, GbMapSort, StoreItemId, StoreKind};

#[gpui_kit::test]
fn the_gamebanana_source_shows_the_synced_maps_without_the_network(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    let tab = open_gamebanana(cx, &s, &page);
    assert_eq!(shown(cx, &tab), [10, 11, 12]);
    assert!(support::present(
        cx,
        s.win,
        ids::addon_gb_card("maps", GbId::new(10))
    ));
    for id in [
        ids::MAPS_GB_SEARCH,
        ids::MAPS_GB_SORT,
        ids::MAPS_GB_GAMEMODE,
        ids::MAPS_GB_INFO,
    ] {
        assert!(support::present(cx, s.win, id), "{id}");
    }
    assert!(!support::present(cx, s.win, ids::MAPS_SEARCH));
    assert!(
        !support::present(cx, s.win, ids::MAPS_NO_TF2),
        "browsing needs no game"
    );
    assert_eq!(
        server.requests_where(|p| p.starts_with("/apiv11")),
        0,
        "browsing is local"
    );
}

#[gpui_kit::test]
fn an_empty_catalogue_says_the_list_is_not_loaded(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    let page = open_maps(cx, &s);
    let tab = open_gamebanana(cx, &s, &page);
    assert!(shown(cx, &tab).is_empty());
    assert_eq!(
        support::label_of(cx, s.win, ids::MAPS_GB_EMPTY).as_deref(),
        Some("This list hasn't been loaded yet.")
    );
    assert_eq!(
        support::label_of(cx, s.win, ids::STORE_EMPTY_HINT).as_deref(),
        Some("Maps appear here once the list is loaded.")
    );
    assert!(!support::present(cx, s.win, ids::MAPS_GB_LOADING));
}

#[gpui_kit::test]
fn switching_and_leaving_hide_the_tab_and_keep_it(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    let tab = open_gamebanana(cx, &s, &page);
    support::click_id(cx, s.win, ids::store_source_chip(Page::Maps, "serveme"));
    support::settle(cx, s.win);
    assert!(
        cx.update(|cx| tab.read(cx).is_hidden()),
        "serveme.tf hides the tab"
    );
    assert!(!support::present(cx, s.win, ids::MAPS_GB_SEARCH));
    assert!(!support::present(cx, s.win, ids::MAPS_GB_INFO));
    assert!(support::present(cx, s.win, ids::map_row("1cp_cage")));
    support::click_id(cx, s.win, ids::store_source_chip(Page::Maps, "gamebanana"));
    support::settle(cx, s.win);
    let again = cx.update(|cx| page.read(cx).gamebanana()).unwrap();
    assert_eq!(
        again.entity_id(),
        tab.entity_id(),
        "the tab is kept, not rebuilt"
    );
    assert_eq!(shown(cx, &tab), [10, 11, 12], "its cards are kept too");
    support::click_id(cx, s.win, ids::nav(Page::Settings));
    support::settle(cx, s.win);
    assert!(
        cx.update(|cx| tab.read(cx).is_hidden()),
        "a hidden page hides the tab"
    );
    support::click_id(cx, s.win, ids::nav(Page::Maps));
    support::settle(cx, s.win);
    assert_eq!(
        cx.update(|cx| page.read(cx).source()),
        MapsSource::GameBanana
    );
    assert!(!cx.update(|cx| tab.read(cx).is_hidden()));
}

#[gpui_kit::test]
fn a_map_card_without_a_picture_shows_the_map_icon(cx: &mut TestAppContext) {
    use gpui_kit::assets::IconName;
    use tf2tools_app::pages::maps::gb_tab::PLACEHOLDER;
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    let _tab = open_gamebanana(cx, &s, &page);
    let (card, image, icon) = (
        ids::addon_gb_card("maps", GbId::new(10)),
        ids::addon_gb_card_image("maps", GbId::new(10)),
        ids::addon_gb_card_placeholder("maps", GbId::new(10)),
    );
    let card = support::bounds_of(cx, s.win, card).unwrap();
    let image = support::bounds_of(cx, s.win, image).unwrap();
    let icon = support::bounds_of(cx, s.win, icon).expect("the placeholder");
    assert!(image.contains(&icon.center()), "{icon:?} in {image:?}");
    assert_eq!(image.top() - card.top(), px(1.), "{image:?} in {card:?}");
    assert_eq!(PLACEHOLDER, IconName::Map);
}

#[gpui_kit::test]
fn a_map_card_opens_its_details_with_the_gamebanana_link(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_gb_profile(10, serde_json::json!({
        "_idRow": 10, "_sName": "cp_alpha", "_sText": "<p>A control point map</p>", "_nDownloadCount": 10,
        "_aSubmitter": {"_sName": "vex"}, "_sProfileUrl": "https://gamebanana.com/mods/10",
        "_aCredits": [],
        "_aFiles": [{"_idRow": 5, "_sFile": "koth_x_b1.zip", "_nFilesize": 4096, "_tsDateAdded": 100,
            "_sAvResult": "clean", "_sDownloadUrl": "https://gamebanana.com/dl/5"}]
    }));
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    open_gamebanana(cx, &s, &page);
    support::click_id(cx, s.win, ids::addon_gb_card("maps", GbId::new(10)));
    support::wait_real(cx, "the map's profile", |cx| {
        support::present(cx, s.win, ids::ADDON_DETAIL_DOWNLOADS)
    });
    assert_eq!(
        support::label_of(cx, s.win, ids::ADDON_DETAIL_NAME).as_deref(),
        Some("cp_alpha")
    );
    assert!(
        support::label_of(cx, s.win, ids::addon_detail_file(0))
            .unwrap()
            .starts_with("koth_x_b1.zip")
    );
    assert!(support::present(
        cx,
        s.win,
        ids::store_detail_link("gamebanana")
    ));
}

fn bsp(tag: &[u8]) -> Vec<u8> {
    let mut body = b"VBSP".to_vec();
    body.extend_from_slice(tag);
    body
}
fn install_label(cx: &mut TestAppContext, win: gpui_kit::AnyWindowHandle) -> Option<String> {
    support::label_of(cx, win, ids::ADDON_DETAIL_INSTALL)
}

#[gpui_kit::test]
fn a_map_detail_installs_lists_the_maps_and_removes(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_gb_addon(10, "cp_alpha", &[("cp_alpha.bsp", bsp(b"a"), 100)]);
    let s = maps_shell_found(cx, &env, &server);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    open_gamebanana(cx, &s, &page);
    support::click_id(cx, s.win, ids::addon_gb_card("maps", GbId::new(10)));
    support::wait_real(cx, "Install", |cx| {
        support::present(cx, s.win, ids::ADDON_DETAIL_DOWNLOADS)
            && install_label(cx, s.win).as_deref() == Some("Install")
    });
    assert!(!support::present(cx, s.win, ids::ADDON_DETAIL_REMOVE));
    assert!(!support::present(cx, s.win, ids::ADDON_DETAIL_MAPS));
    support::click_id(cx, s.win, ids::ADDON_DETAIL_INSTALL);
    support::wait_real(cx, "installed", |cx| {
        install_label(cx, s.win).as_deref() == Some("In TF2")
    });
    let folder = env.game.join("tf/custom/tf2tools-gb-10-cp_alpha");
    assert!(folder.join("maps/cp_alpha.bsp").is_file());
    assert_eq!(
        support::label_of(cx, s.win, ids::addon_detail_map(0)).as_deref(),
        Some("cp_alpha")
    );
    support::click_id(cx, s.win, ids::ADDON_DETAIL_REMOVE);
    support::wait_real(cx, "the confirm", |cx| {
        support::present(cx, s.win, ids::CONFIRM_DIALOG)
    });
    assert_eq!(
        support::label_of(cx, s.win, ids::CONFIRM_TITLE).as_deref(),
        Some("Remove cp_alpha?")
    );
    support::click_id(cx, s.win, ids::CONFIRM_OK);
    support::wait_real(cx, "removed", |cx| {
        install_label(cx, s.win).as_deref() == Some("Install")
    });
    assert!(!folder.exists());
    assert!(!support::present(cx, s.win, ids::ADDON_DETAIL_MAPS));
}

// Installs map 10 under `name` in a window `width` wide and returns the bounds of the header's name,
// Remove and GameBanana link, and of the whole dialog.
fn installed_header(
    cx: &mut TestAppContext,
    name: &str,
    width: f32,
) -> [gpui_kit::Bounds<gpui_kit::Pixels>; 4] {
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_gb_addon(10, name, &[("cp_alpha.bsp", bsp(b"a"), 100)]);
    let s = maps_shell_found(cx, &env, &server);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    open_gamebanana(cx, &s, &page);
    support::click_id(cx, s.win, ids::addon_gb_card("maps", GbId::new(10)));
    support::wait_real(cx, "Install", |cx| {
        support::present(cx, s.win, ids::ADDON_DETAIL_DOWNLOADS)
            && install_label(cx, s.win).as_deref() == Some("Install")
    });
    support::click_id(cx, s.win, ids::ADDON_DETAIL_INSTALL);
    support::wait_real(cx, "installed", |cx| {
        install_label(cx, s.win).as_deref() == Some("In TF2")
            && support::present(cx, s.win, ids::ADDON_DETAIL_REMOVE)
    });
    // Sized once installed, so the grid and the dialog open at the usual size first.
    cx.simulate_window_resize(
        s.win,
        gpui_kit::size(gpui_kit::px(width), gpui_kit::px(600.)),
    );
    support::settle(cx, s.win);
    [
        ids::ADDON_DETAIL_NAME.into(),
        ids::ADDON_DETAIL_REMOVE.into(),
        ids::store_detail_link("gamebanana"),
        ids::ADDON_DETAIL.into(),
    ]
    .map(|id: gpui_kit::ElementId| support::bounds_of(cx, s.win, id).unwrap())
}

// A name with no spaces never breaks mid-word; the buttons move under it instead.
#[gpui_kit::test]
fn a_long_name_without_spaces_stays_whole_and_the_buttons_go_under_it(cx: &mut TestAppContext) {
    let [name, remove, link, _] = installed_header(cx, "cp_orange_orange_rush_v3.1", 900.);
    assert_eq!(
        name.size.height,
        gpui_kit::px(28.),
        "the name broke mid-word: {name:?}"
    );
    assert!(
        remove.top() >= name.bottom() && link.top() >= name.bottom(),
        "the buttons {remove:?} {link:?} should sit under the name {name:?}"
    );
}

// A short name keeps the buttons beside it on the same row.
#[gpui_kit::test]
fn a_short_name_keeps_the_buttons_beside_it(cx: &mut TestAppContext) {
    let [name, remove, link, _] = installed_header(cx, "cp_alpha", 900.);
    assert!(
        remove.top() < name.bottom() && remove.left() > name.right() && link.top() < name.bottom(),
        "the buttons {remove:?} {link:?} should sit beside the name {name:?}"
    );
}

// A name wider than the whole dialog still stays inside it.
#[gpui_kit::test]
fn a_name_wider_than_the_dialog_stays_inside_it(cx: &mut TestAppContext) {
    let long = "cp_orange_orange_rush_v3.1_".repeat(4);
    let [name, _, _, dialog] = installed_header(cx, &long, 544.);
    assert!(
        name.right() <= dialog.right(),
        "the name {name:?} overflows the dialog {dialog:?}"
    );
}

#[gpui_kit::test]
fn a_missing_folder_offers_install_again_over_update(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell_found(cx, &env, &server);
    seed_maps(&env);
    support::sql(&env).execute_batch(
        "INSERT INTO library_gb_addons (gb_id, section, name, author, file_id, file_date, latest_file_date,
            checked_at, payloads, files, installed, gone) VALUES (12, 'maps', 'koth_beta', 'vex', 1, 100, 200,
            CAST(strftime('%s','now') AS INTEGER), '[\"koth_beta\"]', '[\"custom/tf2tools-gb-12-koth_beta\"]', 1, 0);",
    ).unwrap();
    let page = open_maps(cx, &s);
    open_gamebanana(cx, &s, &page);
    support::click_id(cx, s.win, ids::addon_gb_card("maps", GbId::new(12)));
    support::wait_real(cx, "the control", |cx| {
        install_label(cx, s.win).as_deref() == Some("Install again")
    });
}

/// Map 10's detail with one file listed at `size` bytes; env and server outlive the body.
fn detail_with_size(
    cx: &mut TestAppContext,
    size: u64,
) -> (support::Env, support::StoreServer, support::ShellWindow) {
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_gb_profile(
        10,
        serde_json::json!({"_idRow": 10, "_sName": "cp_alpha", "_aFiles": [
        {"_idRow": 1, "_sFile": "a.zip", "_nFilesize": size, "_tsDateAdded": 100,
         "_sAvResult": "clean", "_sDownloadUrl": format!("{}/dl/x", server.uri())}]}),
    );
    let s = maps_shell_found(cx, &env, &server);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    open_gamebanana(cx, &s, &page);
    support::click_id(cx, s.win, ids::addon_gb_card("maps", GbId::new(10)));
    support::wait_real(cx, "the profile", |cx| {
        support::present(cx, s.win, ids::ADDON_DETAIL_DOWNLOADS)
    });
    (env, server, s)
}

#[gpui_kit::test]
fn a_map_past_the_add_on_cap_can_still_install(cx: &mut TestAppContext) {
    let (_env, _server, s) = detail_with_size(cx, 400 * 1024 * 1024);
    assert!(!support::present(cx, s.win, ids::ADDON_DETAIL_BLOCKED));
    assert_eq!(install_label(cx, s.win).as_deref(), Some("Install"));
}

#[gpui_kit::test]
fn a_map_past_the_map_cap_says_it_is_too_big(cx: &mut TestAppContext) {
    let (_env, _server, s) = detail_with_size(cx, 600 * 1024 * 1024);
    assert_eq!(
        support::label_of(cx, s.win, ids::ADDON_DETAIL_BLOCKED).as_deref(),
        Some("This map is too big for TF2Tools to install.")
    );
}

#[gpui_kit::test]
fn the_gamemode_select_lists_first_level_gamemodes_and_filters(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    let tab = open_gamebanana(cx, &s, &page);
    support::wait_real(cx, "the gamemodes", |cx| {
        cx.update(|cx| tab.read(cx).gamemodes().len() == 3)
    });
    support::click_id(cx, s.win, ids::MAPS_GB_GAMEMODE);
    let option = |key: &str| ids::select_option(ids::MAPS_GB_GAMEMODE, key);
    assert_eq!(
        support::label_of(cx, s.win, option("all")).as_deref(),
        Some("All gamemodes")
    );
    for key in ["5383", "5373", "5385"] {
        assert!(support::present(cx, s.win, option(key)), "{key}");
    }
    assert!(
        !support::present(cx, s.win, option("5388")),
        "a nested category is no gamemode"
    );
    support::click_id(cx, s.win, option("5383"));
    support::wait_real(cx, "Achievement/Idle", |cx| shown(cx, &tab) == [11]);
    assert_eq!(cx.update(|cx| tab.read(cx).gamemode()), Some(5383));
}

#[gpui_kit::test]
fn the_sort_select_orders_newest_first(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    let tab = open_gamebanana(cx, &s, &page);
    support::click_id(cx, s.win, ids::MAPS_GB_SORT);
    support::click_id(cx, s.win, ids::select_option(ids::MAPS_GB_SORT, "Newest"));
    support::wait_real(cx, "newest first", |cx| shown(cx, &tab) == [11, 10, 12]);
    assert_eq!(cx.update(|cx| tab.read(cx).sort()), GbMapSort::Newest);
}

// Most downloaded is sorted by rank, so the card shows the rank; Newest shows likes.
#[gpui_kit::test]
fn a_map_card_shows_its_download_rank_only_under_most_downloaded(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    let tab = open_gamebanana(cx, &s, &page);
    let rank = |id| ids::addon_gb_card_rank("maps", GbId::new(id));
    let likes = |id| ids::addon_gb_card_likes("maps", GbId::new(id));
    assert_eq!(
        support::label_of(cx, s.win, rank(10)).as_deref(),
        Some("#1")
    );
    assert_eq!(
        support::label_of(cx, s.win, rank(12)).as_deref(),
        Some("#3")
    );
    assert!(!support::present(cx, s.win, likes(10)), "one number a card");
    support::click_id(cx, s.win, ids::MAPS_GB_SORT);
    support::click_id(cx, s.win, ids::select_option(ids::MAPS_GB_SORT, "Newest"));
    support::wait_real(cx, "newest first", |cx| shown(cx, &tab) == [11, 10, 12]);
    support::settle(cx, s.win);
    assert_eq!(
        support::label_of(cx, s.win, likes(10)).as_deref(),
        Some("0")
    );
    assert!(!support::present(cx, s.win, rank(10)), "one number a card");
}

#[gpui_kit::test]
fn search_matches_name_or_author_locally_and_says_when_nothing_does(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    let tab = open_gamebanana(cx, &s, &page);
    cx.update(|cx| tab.update(cx, |t, cx| t.search_typed("VEX".to_owned(), cx)));
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    support::wait_real(cx, "the author search", |cx| shown(cx, &tab) == [10, 12]);
    cx.update(|cx| tab.update(cx, |t, cx| t.search_typed("zzz".to_owned(), cx)));
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    support::wait_real(cx, "no results", |cx| shown(cx, &tab).is_empty());
    support::settle(cx, s.win);
    assert!(support::present(cx, s.win, ids::MAPS_GB_EMPTY));
    assert_eq!(
        support::label_of(cx, s.win, ids::STORE_EMPTY_HINT).as_deref(),
        Some("Try another search.")
    );
    assert_eq!(server.requests_where(|p| p.starts_with("/apiv11")), 0);
}

#[gpui_kit::test]
fn at_800_by_600_every_map_card_scrolls_wholly_into_view(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    let rows: Vec<String> = (100..124)
        .map(|id| {
            format!(
                "({id}, 'map_{id}', 'vex', {id}, 5373, 'Control Points', 5373, {id}, \
                 'https://gamebanana.com/mods/{id}', 'x')"
            )
        })
        .collect();
    support::sql(&env)
        .execute_batch(&format!(
            "INSERT INTO store_gb_map_categories (category_id, name, gamemode_id) VALUES \
                 (5373, 'Control Points', 5373);
             INSERT INTO store_gb_maps (gb_id, name, author, date_added, category_id, \
                 category_name, gamemode_id, download_rank, profile_url, fetched_at) VALUES {};",
            rows.join(", ")
        ))
        .unwrap();
    cx.simulate_window_resize(s.win, gpui_kit::size(px(800.), px(600.)));
    let page = open_maps(cx, &s);
    let tab = open_gamebanana(cx, &s, &page);
    let ids_shown = shown(cx, &tab);
    assert_eq!(ids_shown.len(), 24);
    // The page alone scrolls: the grid has no bar, and wheeling the page reaches the last card
    // wholly, with the grid's top (and the search row above it) scrolled away.
    let maps = ids::page(Page::Maps);
    assert!(!support::present(
        cx,
        s.win,
        ids::grid_scrollbar(ids::MAPS_GB_GRID)
    ));
    let last = *ids_shown.last().unwrap();
    wheel_into_view(
        cx,
        &s,
        maps.clone(),
        ids::addon_gb_card("maps", GbId::new(last)),
    );
    let view = support::bounds_of(cx, s.win, maps).expect("the page");
    let grid = support::bounds_of(cx, s.win, ids::MAPS_GB_GRID).expect("the grid");
    assert!(
        grid.top() < view.top(),
        "the grid {grid:?} never scrolled past {view:?}"
    );
    let card = support::bounds_of(cx, s.win, ids::addon_gb_card("maps", GbId::new(last))).unwrap();
    assert!(card.right() <= view.right() - tf2tools_app::widgets::scroll::BAR_WIDTH + px(1.));
}

#[gpui_kit::test]
fn escape_and_the_clear_button_empty_the_search(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    let tab = open_gamebanana(cx, &s, &page);
    let input = cx.update(|cx| tab.read(cx).search_input().clone());
    support::assert_search_clears(cx, s.win, &input, ids::MAPS_GB_SEARCH_CLEAR);
}

// The toolbar's five controls, in reading order, with their bounds.
fn controls(
    cx: &mut TestAppContext,
    s: &support::ShellWindow,
) -> [(&'static str, Bounds<Pixels>); 5] {
    [
        ids::MAPS_GB_SEARCH,
        ids::MAPS_GB_FAVORITES,
        ids::MAPS_GB_GAMEMODE,
        ids::MAPS_GB_SHOW,
        ids::MAPS_GB_SORT,
    ]
    .map(|id| (id, support::bounds_of(cx, s.win, id).expect(id)))
}

// Installs the app's favorites, which the test shell leaves out, and waits for their read.
fn load_favorites(cx: &mut TestAppContext) {
    cx.update(|cx| {
        Favorites::install(cx);
    });
    support::wait_real(cx, "the favorites", |cx| {
        cx.update(|cx| Favorites::global(cx).is_some_and(|f| f.read(cx).is_loaded()))
    });
}

// Stars GameBanana item `id` under `section`, as the detail dialog's star stores it.
fn star(s: &support::ShellWindow, section: AddonSection, id: u64) {
    let favorite = Favorite::gb_addon(
        section,
        GbId::new(id),
        format!("item {id}"),
        "vex",
        None,
        format!("https://gamebanana.com/mods/{id}"),
        false,
    );
    s.services.store.favorite(&favorite).unwrap();
}

// Stars maps `maps`, then loads the app's favorites with them.
fn star_maps(cx: &mut TestAppContext, s: &support::ShellWindow, maps: &[u64]) {
    for id in maps {
        star(s, AddonSection::MAPS, *id);
    }
    load_favorites(cx);
}

#[gpui_kit::test]
fn the_favorites_toggle_sits_right_of_the_search_box(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    let page = open_maps(cx, &s);
    let tab = open_gamebanana(cx, &s, &page);
    let search = support::bounds_of(cx, s.win, ids::MAPS_GB_SEARCH).unwrap();
    let favorites = support::bounds_of(cx, s.win, ids::MAPS_GB_FAVORITES).expect("the toggle");
    assert_eq!(favorites.left() - search.right(), px(8.));
    assert_eq!(favorites.center().y, search.center().y);
    assert_eq!(
        support::label_of(cx, s.win, ids::MAPS_GB_FAVORITES).as_deref(),
        Some("Favorites")
    );
    assert!(!cx.update(|cx| tab.read(cx).favorites_only()));
}

// At 800x600 the header keeps its two rows: search and Favorites, then the filter block, where
// Sort wraps under the gamemode and Show selects. Nothing overlaps or leaves the header.
#[gpui_kit::test]
fn at_800_by_600_the_toolbar_keeps_its_two_rows(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    cx.simulate_window_resize(s.win, gpui_kit::size(px(800.), px(600.)));
    let page = open_maps(cx, &s);
    open_gamebanana(cx, &s, &page);
    let all = controls(cx, &s);
    let [search, favorites, mode, show, sort] = all.map(|(_, b)| b);
    assert_eq!(
        favorites.center().y,
        search.center().y,
        "search and Favorites share the first row: {search:?} {favorites:?}"
    );
    assert!(favorites.left() > search.right());
    assert_eq!(mode.top(), show.top(), "gamemode and Show share a row");
    assert!(mode.top() >= search.bottom(), "{mode:?} under {search:?}");
    assert!(sort.top() >= search.bottom(), "{sort:?} under {search:?}");
    assert!(search.size.width >= px(160.), "{search:?}");
    let header = support::bounds_of(cx, s.win, ids::STORE_HEADER).expect("the header");
    let view = support::bounds_of(cx, s.win, ids::page(Page::Maps)).expect("the page");
    assert!(
        header.left() >= view.left() && header.right() <= view.right(),
        "the header {header:?} leaves the page {view:?}"
    );
    let card = support::bounds_of(cx, s.win, ids::addon_gb_card("maps", GbId::new(10))).unwrap();
    for (i, (id, b)) in all.iter().enumerate() {
        assert!(
            b.left() >= header.left()
                && b.right() <= header.right()
                && b.top() >= header.top()
                && b.bottom() <= header.bottom(),
            "{id} at {b:?} leaves the header {header:?}"
        );
        assert!(
            card.top() >= b.bottom(),
            "the card {card:?} under {id} {b:?}"
        );
        for (other, o) in &all[i + 1..] {
            assert!(!b.intersects(o), "{id} {b:?} overlaps {other} {o:?}");
        }
    }
}

// With room, Favorites follows the search box and Sort ends the filter row at the header's
// right edge, level with the selects.
#[gpui_kit::test]
fn at_1400_sort_ends_the_filter_row(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    cx.simulate_window_resize(s.win, gpui_kit::size(px(1400.), px(900.)));
    let page = open_maps(cx, &s);
    open_gamebanana(cx, &s, &page);
    let [search, favorites, mode, show, sort] = controls(cx, &s).map(|(_, b)| b);
    let header = support::bounds_of(cx, s.win, ids::STORE_HEADER).expect("the header");
    assert_eq!(search.size, gpui_kit::size(px(288.), px(36.)));
    assert_eq!(favorites.center().y, search.center().y);
    assert_eq!(favorites.left() - search.right(), px(8.));
    assert_eq!(mode.top() - search.bottom(), px(24.));
    assert_eq!(mode.left(), search.left());
    assert_eq!(show.top(), mode.top());
    assert!(mode.right() < show.left());
    assert_eq!(sort.top(), mode.top(), "{sort:?} {mode:?}");
    assert_eq!(sort.right(), header.right(), "{sort:?} {header:?}");
}

// The filter explains itself before the sync does: an empty catalogue offers Sync, but with
// Favorites on and nothing starred the tab says so and offers no sync.
#[gpui_kit::test]
fn favorites_on_with_nothing_starred_says_so(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    let (_sync, _runs) = fake_maps_sync(cx);
    load_favorites(cx);
    let page = open_maps(cx, &s);
    let tab = open_gamebanana(cx, &s, &page);
    assert!(support::present(cx, s.win, ids::MAPS_GB_SYNC));
    support::click_id(cx, s.win, ids::MAPS_GB_FAVORITES);
    support::wait_real(cx, "the favorites hint", |cx| {
        support::label_of(cx, s.win, ids::STORE_EMPTY_HINT).as_deref()
            == Some("Click the star on a card to keep it here.")
    });
    assert!(cx.update(|cx| tab.read(cx).favorites_only()));
    assert_eq!(
        support::label_of(cx, s.win, ids::MAPS_GB_EMPTY).as_deref(),
        Some("No favorites yet")
    );
    assert!(!support::present(cx, s.win, ids::MAPS_GB_SYNC));
}

// A starred add-on is an Addons favorite too, but it is no map.
#[gpui_kit::test]
fn with_only_an_addon_starred_the_maps_favorites_view_says_none_yet(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    star(&s, AddonSection::ALL[0], 99);
    load_favorites(cx);
    let page = open_maps(cx, &s);
    open_gamebanana(cx, &s, &page);
    support::click_id(cx, s.win, ids::MAPS_GB_FAVORITES);
    support::wait_real(cx, "the favorites hint", |cx| {
        support::label_of(cx, s.win, ids::STORE_EMPTY_HINT).as_deref()
            == Some("Click the star on a card to keep it here.")
    });
    assert_eq!(
        support::label_of(cx, s.win, ids::MAPS_GB_EMPTY).as_deref(),
        Some("No favorites yet")
    );
}

#[gpui_kit::test]
fn the_favorites_filter_lists_only_starred_maps(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    // An add-on star whose id is no map changes nothing.
    star(&s, AddonSection::ALL[0], 99);
    star_maps(cx, &s, &[10, 12]);
    let page = open_maps(cx, &s);
    let tab = open_gamebanana(cx, &s, &page);
    assert_eq!(shown(cx, &tab), [10, 11, 12]);
    support::click_id(cx, s.win, ids::MAPS_GB_FAVORITES);
    support::wait_real(cx, "the starred maps", |cx| shown(cx, &tab) == [10, 12]);
    assert_eq!(cx.update(|cx| tab.read(cx).shown()), Some(2));
    support::settle(cx, s.win);
    support::click_id(cx, s.win, ids::MAPS_GB_FAVORITES);
    support::wait_real(cx, "every map again", |cx| shown(cx, &tab) == [10, 11, 12]);
    assert!(!cx.update(|cx| tab.read(cx).favorites_only()));
}

#[gpui_kit::test]
fn favorites_and_installed_together_list_starred_library_maps(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell_found(cx, &env, &server);
    seed_maps(&env);
    seed_map_library(&env);
    // 99 is in the library but gone from the catalogue; 12's folder is deleted, 10 is unstarred.
    star_maps(cx, &s, &[11, 99]);
    let page = open_maps(cx, &s);
    let tab = open_gamebanana(cx, &s, &page);
    support::click_id(cx, s.win, ids::MAPS_GB_SHOW);
    support::click_id(
        cx,
        s.win,
        ids::select_option(ids::MAPS_GB_SHOW, "Installed"),
    );
    support::wait_real(cx, "the library", |cx| shown(cx, &tab) == [10, 11, 12, 99]);
    support::settle(cx, s.win);
    support::click_id(cx, s.win, ids::MAPS_GB_FAVORITES);
    support::wait_real(cx, "the starred library maps", |cx| {
        shown(cx, &tab) == [11, 99]
    });
}

// The toolbar scrolls away with the cards, so the filter is set on the tab directly.
#[gpui_kit::test]
fn toggling_favorites_resets_only_the_gamebanana_scroll(cx: &mut TestAppContext) {
    use crate::maps::{long_shell_with_cards, past_top, scroll_to_item, show};
    let (s, page) = long_shell_with_cards(cx, 600);
    scroll_to_item(cx, &s, &page, 300);
    let serveme = past_top(cx, &page);
    assert!(serveme > px(0.));

    // The chips have scrolled out of view with the page, so the source is switched directly.
    show(cx, &s, &page, MapsSource::GameBanana);
    let tab = cx
        .update(|cx| page.read(cx).gamebanana())
        .expect("the tab is built on first show");
    support::wait_real(cx, "the first map page", |cx| {
        cx.update(|cx| tab.read(cx).is_loaded())
    });
    support::settle(cx, s.win);
    let scrolled =
        |cx: &mut TestAppContext| cx.update(|cx| tab.read(cx).grid().scrolled_past_top());
    cx.update(|cx| tab.read(cx).grid().set_scrolled_past_top(px(600.)));
    support::settle(cx, s.win);
    assert!(scrolled(cx) > px(0.));
    // Setting the filter to what it already is starts no new query, so the cards stay put.
    cx.update(|cx| tab.update(cx, |t, cx| t.set_favorites_only(false, cx)));
    support::settle(cx, s.win);
    assert!(scrolled(cx) > px(0.), "an unchanged filter moved the cards");

    cx.update(|cx| tab.update(cx, |t, cx| t.set_favorites_only(true, cx)));
    support::wait_real(cx, "the filtered page", |cx| {
        cx.update(|cx| tab.read(cx).is_loaded())
    });
    support::settle(cx, s.win);
    assert_eq!(scrolled(cx), px(0.), "the new query starts at its top");

    show(cx, &s, &page, MapsSource::Serveme);
    assert_eq!(
        past_top(cx, &page),
        serveme,
        "the Favorites filter moved serveme.tf's rows"
    );
}

#[gpui_kit::test]
fn starred_maps_that_match_nothing_hint_at_the_filters(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    star_maps(cx, &s, &[10]);
    let page = open_maps(cx, &s);
    let tab = open_gamebanana(cx, &s, &page);
    support::wait_real(cx, "the gamemodes", |cx| {
        cx.update(|cx| tab.read(cx).gamemodes().len() == 3)
    });
    support::click_id(cx, s.win, ids::MAPS_GB_GAMEMODE);
    support::click_id(cx, s.win, ids::select_option(ids::MAPS_GB_GAMEMODE, "5383"));
    support::wait_real(cx, "Achievement/Idle", |cx| shown(cx, &tab) == [11]);
    support::settle(cx, s.win);
    support::click_id(cx, s.win, ids::MAPS_GB_FAVORITES);
    support::wait_real(cx, "the filters hint", |cx| {
        support::label_of(cx, s.win, ids::STORE_EMPTY_HINT).as_deref()
            == Some("Try adjusting your search or filter criteria.")
    });
    assert_eq!(
        support::label_of(cx, s.win, ids::MAPS_GB_EMPTY).as_deref(),
        Some("No maps found")
    );
}

fn map_star(id: u64) -> gpui_kit::ElementId {
    ids::store_favorite(StoreKind::Addons, &StoreItemId::GameBanana(GbId::new(id)))
}

fn star_label(cx: &mut TestAppContext, s: &support::ShellWindow, id: u64) -> Option<String> {
    support::label_of(cx, s.win, map_star(id))
}

// The section and mature flag saved for GameBanana favorite `id`, if it is starred.
fn saved_star(env: &support::Env, id: u64) -> Option<(String, bool)> {
    use rusqlite::OptionalExtension as _;
    support::sql(env)
        .query_row(
            "SELECT section, mature FROM store_favorites
             WHERE kind = 'addons' AND source = 'gb' AND item_key = ?1",
            [id.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .unwrap()
}

#[gpui_kit::test]
fn a_map_card_star_saves_without_opening_the_detail(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    load_favorites(cx);
    let page = open_maps(cx, &s);
    open_gamebanana(cx, &s, &page);
    assert_eq!(
        star_label(cx, &s, 10).as_deref(),
        Some("Add to favorites"),
        "a map card has its star"
    );
    support::click_id(cx, s.win, map_star(10));
    support::wait_real(cx, "the filled star", |cx| {
        star_label(cx, &s, 10).as_deref() == Some("Remove from favorites")
    });
    support::wait_real(cx, "the saved star", |_| saved_star(&env, 10).is_some());
    assert_eq!(saved_star(&env, 10), Some(("maps".to_owned(), false)));
    assert!(
        !support::present(cx, s.win, ids::ADDON_DETAIL),
        "the star opens no dialog"
    );
    assert_eq!(star_label(cx, &s, 11).as_deref(), Some("Add to favorites"));
}

#[gpui_kit::test]
fn the_card_star_and_the_detail_star_are_one_favorite(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    load_favorites(cx);
    let page = open_maps(cx, &s);
    open_gamebanana(cx, &s, &page);
    assert!(support::present(cx, s.win, map_star(10)), "the card star");
    support::click_id(cx, s.win, map_star(10));
    support::wait_real(cx, "the saved star", |_| saved_star(&env, 10).is_some());
    support::click_id(cx, s.win, ids::addon_gb_card("maps", GbId::new(10)));
    let detail =
        ids::store_detail_favorite(StoreKind::Addons, &StoreItemId::GameBanana(GbId::new(10)));
    support::wait_real(cx, "the detail star, filled", |cx| {
        support::label_of(cx, s.win, detail.clone()).as_deref() == Some("Remove from favorites")
    });
    support::click_id(cx, s.win, detail.clone());
    support::wait_real(cx, "the card star, emptied", |cx| {
        star_label(cx, &s, 10).as_deref() == Some("Add to favorites")
    });
    support::wait_real(cx, "the removed star", |_| saved_star(&env, 10).is_none());
}

// The star sits over the mature cover, so starring a blurred map neither needs nor makes a reveal.
#[gpui_kit::test]
fn a_mature_map_card_stars_without_a_reveal(cx: &mut TestAppContext) {
    use tf2tools_app::mature::MatureAddons;
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    support::sql(&env)
        .execute("UPDATE store_gb_maps SET mature = 1 WHERE gb_id = 11", [])
        .unwrap();
    load_favorites(cx);
    cx.update(|cx| MatureAddons::global(cx).update(cx, |m, cx| m.set(true, cx)));
    let page = open_maps(cx, &s);
    let tab = open_gamebanana(cx, &s, &page);
    support::wait_real(cx, "the mature map", |cx| shown(cx, &tab) == [10, 11, 12]);
    let reveal = ids::addon_gb_card_reveal("maps", GbId::new(11));
    support::wait_real(cx, "the cover", |cx| {
        support::present(cx, s.win, reveal.clone())
    });
    assert!(support::present(cx, s.win, map_star(11)), "the card star");
    support::click_id(cx, s.win, map_star(11));
    support::wait_real(cx, "the saved star", |_| saved_star(&env, 11).is_some());
    assert_eq!(saved_star(&env, 11), Some(("maps".to_owned(), true)));
    assert!(!cx.update(|cx| tab.read(cx).is_revealed(GbId::new(11))));
    assert!(support::present(cx, s.win, reveal), "the cover stays");
    assert!(!support::present(cx, s.win, ids::ADDON_DETAIL));
}

// A restart reads the stars back from the database, which loading the favorites does here.
#[gpui_kit::test]
fn a_map_star_survives_a_restart(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    seed_maps(&env);
    star_maps(cx, &s, &[12]);
    let page = open_maps(cx, &s);
    open_gamebanana(cx, &s, &page);
    support::wait_real(cx, "the filled star", |cx| {
        star_label(cx, &s, 12).as_deref() == Some("Remove from favorites")
    });
    assert_eq!(star_label(cx, &s, 10).as_deref(), Some("Add to favorites"));
}
