use crate::support;
use crate::support::addons::{
    mark_synced, open_section, seed_gb_addon_categories, seed_gb_addons, shown, sql, window,
};

use gpui_kit::AppContext as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::{Entity, TestAppContext};
use tf2tools_app::favorites::Favorites;
use tf2tools_app::ids;
use tf2tools_app::mature::MatureAddons;
use tf2tools_app::pages::addon_store::AddonStoreSource;
use tf2tools_app::pages::addon_store::catalogue_tab::CatalogueTab;
use tf2tools_app::pages::addon_store::gamebanana_tab::search_placeholder;
use tf2tools_app::shell::route::Page;
use tf2tools_app::store_grid::SEARCH_DEBOUNCE;
use tf2tools_core::{AddonSection, GbId, StoreItemId, StoreKind};

// Synced `section` add-ons `ids`, ranked in that order.
fn synced(env: &support::Env, section: &str, ids: &[i64]) {
    let rows: Vec<_> = ids
        .iter()
        .zip(1..)
        .map(|(id, rank)| (*id, section, None, rank))
        .collect();
    seed_gb_addons(env, &rows);
    mark_synced(env, &[section]);
}

// Gives synced add-on `id` the GameBanana tags `tags`.
fn set_tags(env: &support::Env, id: i64, tags: &[&str]) {
    let json = serde_json::to_string(tags).unwrap().replace('\'', "''");
    sql(
        env,
        &format!("UPDATE store_gb_addons SET tags_json = '{json}' WHERE gb_id = {id}"),
    );
}

fn set_tag(cx: &mut TestAppContext, tab: &Entity<CatalogueTab>, tag: Option<&str>) {
    cx.update(|cx| tab.update(cx, |t, cx| t.set_tag(tag.map(str::to_owned), cx)));
}

#[gpui_kit::test]
fn the_store_opens_on_mastercomfig_with_three_chips(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |_| {});
    assert_eq!(
        cx.update(|cx| w.page.read(cx).source()),
        AddonStoreSource::Mastercomfig
    );
    for key in ["all", "mastercomfig", "gamebanana"] {
        assert!(
            support::present(cx, w.win, ids::store_source_chip(Page::AddonStore, key)),
            "{key}"
        );
    }
    assert!(support::present(cx, w.win, ids::ADDON_STORE_INFO));
}

#[gpui_kit::test]
fn a_listing_that_ends_with_nothing_says_no_results(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |env| {
        seed_gb_addon_categories(env, &[(1649, "HUDs", 1644, "guis")]);
        seed_gb_addons(env, &[(1, "guis", Some(1649), 1)]);
        mark_synced(env, &["guis"]);
    });
    let tab = open_section(cx, &w, "guis");
    support::wait_real(cx, "the end", |cx| cx.update(|cx| tab.read(cx).is_end()));
    support::settle(cx, w.win);
    assert!(shown(cx, &tab).is_empty());
    assert!(support::present(cx, w.win, ids::ADDON_EMPTY));
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_EMPTY_HINT).as_deref(),
        Some("Try another category.")
    );
}

// Search mode disables the category, so its empty hint speaks only of the search.
#[gpui_kit::test]
fn a_search_with_nothing_found_says_try_another_search(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |env| synced(env, "guis", &[1]));
    let tab = open_section(cx, &w, "guis");
    cx.update(|cx| tab.update(cx, |t, cx| t.search_typed("zzz".into(), cx)));
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    support::wait_real(cx, "the empty search", |cx| {
        cx.update(|cx| {
            let t = tab.read(cx);
            t.search() == "zzz" && t.is_loaded() && t.is_end() && t.cards().is_empty()
        })
    });
    support::settle(cx, w.win);
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_EMPTY_HINT).as_deref(),
        Some("Try another search.")
    );
}

#[gpui_kit::test]
fn mature_items_hide_until_shown_then_blur_until_clicked(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |env| {
        synced(env, "textures", &[1, 2]);
        sql(env, "UPDATE store_gb_addons SET mature = 1 WHERE gb_id = 2");
    });
    let tab = open_section(cx, &w, "textures");
    let ids_now = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            tab.read(cx)
                .cards()
                .iter()
                .map(|c| c.card.id.get())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(ids_now(cx), [1]);
    cx.update(|cx| {
        let m = MatureAddons::global(cx);
        m.update(cx, |m, cx| m.set(true, cx))
    });
    support::wait_real(cx, "the mature card", |cx| ids_now(cx) == [1, 2]);
    assert!(support::present(
        cx,
        w.win,
        ids::addon_gb_card_reveal("textures", GbId::new(2))
    ));
    assert!(!support::present(
        cx,
        w.win,
        ids::addon_gb_card_reveal("textures", GbId::new(1))
    ));
    support::click_id(
        cx,
        w.win,
        ids::addon_gb_card_reveal("textures", GbId::new(2)),
    );
    assert!(cx.update(|cx| tab.read(cx).is_revealed(GbId::new(2))));
    assert!(!support::present(
        cx,
        w.win,
        ids::addon_gb_card_reveal("textures", GbId::new(2))
    ));
    assert!(
        !support::present(cx, w.win, ids::ADDON_DETAIL),
        "revealing does not open the detail"
    );
    assert!(
        server.gb_index_requests().is_empty(),
        "the toggle reread the synced rows"
    );
    support::wait_real(cx, "the save", |_| {
        w.services.db.settings().unwrap().show_mature_addons()
    });
    let set_mature = |cx: &mut TestAppContext, show: bool| {
        cx.update(|cx| {
            let m = MatureAddons::global(cx);
            m.update(cx, |m, cx| m.set(show, cx))
        })
    };
    set_mature(cx, false);
    support::wait_real(cx, "the mature card gone", |cx| ids_now(cx) == [1]);
    set_mature(cx, true);
    support::wait_real(cx, "the mature card back", |cx| ids_now(cx) == [1, 2]);
    assert!(
        !cx.update(|cx| tab.read(cx).is_revealed(GbId::new(2))),
        "a flip of the setting blurs revealed cards again"
    );
    assert!(support::present(
        cx,
        w.win,
        ids::addon_gb_card_reveal("textures", GbId::new(2))
    ));
}

#[gpui_kit::test]
fn a_card_opens_its_detail_with_downloads_credits_files_and_ratings(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_gb_profile(8, serde_json::json!({
        "_idRow": 8, "_sName": "Addon 8", "_sText": "<p>Hello</p>", "_nDownloadCount": 1234, "_bIsObsolete": true,
        "_aSubmitter": {"_sName": "vex"}, "_sProfileUrl": "https://gamebanana.com/mods/8",
        "_aContentRatings": {"sa": "Skimpy Attire"},
        "_aCredits": [{"_sGroupName": "Key Authors", "_aAuthors": [{"_sName": "vex", "_sRole": "Modeller"}]}],
        "_aFiles": [{"_idRow": 2, "_sFile": "new.zip", "_nFilesize": 2048, "_tsDateAdded": 200, "_sAvResult": "clean", "_sDownloadUrl": "https://gamebanana.com/dl/2"}]
    }));
    let w = window(cx, &env, &server, |env| synced(env, "textures", &[8]));
    open_section(cx, &w, "textures");
    support::click_id(cx, w.win, ids::addon_gb_card("textures", GbId::new(8)));
    support::wait_real(cx, "the profile", |cx| {
        support::present(cx, w.win, ids::ADDON_DETAIL_DOWNLOADS)
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_DETAIL_NAME).as_deref(),
        Some("Addon 8")
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_DETAIL_DOWNLOADS).as_deref(),
        Some("1,234 downloads")
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_DETAIL_RATINGS).as_deref(),
        Some("Mature content: Skimpy Attire")
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_DETAIL_DESCRIPTION).as_deref(),
        Some("Hello")
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::addon_detail_credit(0, 0)).as_deref(),
        Some("vex (Modeller)")
    );
    assert!(
        support::label_of(cx, w.win, ids::addon_detail_file(0))
            .unwrap()
            .starts_with("new.zip")
    );
    assert!(support::present(cx, w.win, ids::ADDON_DETAIL_OUTDATED));
    assert!(support::present(
        cx,
        w.win,
        ids::store_detail_link("gamebanana")
    ));
}

#[gpui_kit::test]
fn a_missing_item_says_it_is_gone(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_status("/apiv11/Mod/6/ProfilePage", 404);
    let w = window(cx, &env, &server, |env| synced(env, "textures", &[6]));
    open_section(cx, &w, "textures");
    support::click_id(cx, w.win, ids::addon_gb_card("textures", GbId::new(6)));
    support::wait_real(cx, "the failure", |cx| {
        support::present(cx, w.win, ids::ADDON_DETAIL_ERROR)
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_DETAIL_ERROR).as_deref(),
        Some("This item is no longer on GameBanana.")
    );
    assert!(!support::present(cx, w.win, ids::ADDON_DETAIL_RETRY));
}

#[gpui_kit::test]
fn a_trashed_item_says_it_is_gone_and_keeps_its_link(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_gb_profile(
        5,
        serde_json::json!({"_idRow": 5, "_sName": "x", "_bIsTrashed": true}),
    );
    let w = window(cx, &env, &server, |env| synced(env, "textures", &[5]));
    open_section(cx, &w, "textures");
    support::click_id(cx, w.win, ids::addon_gb_card("textures", GbId::new(5)));
    support::wait_real(cx, "the failure", |cx| {
        support::present(cx, w.win, ids::ADDON_DETAIL_ERROR)
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_DETAIL_ERROR).as_deref(),
        Some("This item is no longer on GameBanana.")
    );
    assert!(!support::present(cx, w.win, ids::ADDON_DETAIL_RETRY));
    assert!(support::present(
        cx,
        w.win,
        ids::store_detail_link("gamebanana")
    ));
}

#[gpui_kit::test]
fn the_sort_select_is_labelled_and_shows_its_longest_label_whole(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |env| synced(env, "textures", &[1]));
    open_section(cx, &w, "textures");
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_SORT_LABEL).as_deref(),
        Some("Sort:")
    );
    let sort = support::bounds_of(cx, w.win, ids::ADDON_SORT).unwrap();
    let longest = label_width(cx, w.win, "Most downloaded");
    assert!(
        longest + SELECT_CHROME <= sort.size.width,
        "{longest:?} of label in a {:?} select",
        sort.size.width
    );
}

// The kit's medium Select trigger around its title: two 1 px borders, 10 px padding a side,
// a 4 px gap and the 16 px caret.
const SELECT_CHROME: gpui_kit::Pixels = gpui_kit::px(42.);

// `text` shaped at the Select's text-sm in the theme font, as the window lays it out.
fn label_width(
    cx: &mut TestAppContext,
    win: gpui_kit::AnyWindowHandle,
    text: &str,
) -> gpui_kit::Pixels {
    use gpui_kit::AppContext as _;
    use gpui_kit::component::ActiveTheme as _;
    cx.update_window(win, |_, w, cx| {
        let run = gpui_kit::TextRun {
            len: text.len(),
            font: gpui_kit::font(cx.theme().font_family.clone()),
            ..Default::default()
        };
        let size = gpui_kit::rems(0.875).to_pixels(w.rem_size());
        w.text_system()
            .shape_line(text.to_owned().into(), size, &[run], None)
            .width
    })
    .unwrap()
}

#[gpui_kit::test]
fn a_class_left_before_its_weapons_arrive_never_shows_them(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let slow = std::time::Duration::from_millis(400);
    let w = window(cx, &env, &server, |env| {
        seed_gb_addon_categories(
            env,
            &[
                (7962, "The Scout", 7951, "skins"),
                (7960, "The Soldier", 7951, "skins"),
                (7972, "Scattergun", 7962, "skins"),
                (7980, "Rocket Launcher", 7960, "skins"),
            ],
        );
        seed_gb_addons(
            env,
            &[
                (1, "skins", Some(7962), 1),
                (2, "skins", Some(7960), 2),
                (3, "skins", Some(7972), 3),
                (4, "skins", Some(7980), 4),
            ],
        );
        mark_synced(env, &["skins"]);
    });
    let tab = open_section(cx, &w, "skins");
    support::wait_real(cx, "the classes", |cx| {
        cx.update(|cx| tab.read(cx).categories().len() == 2)
    });
    let weapons = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            tab.read(cx)
                .weapons()
                .iter()
                .map(|c| c.id())
                .collect::<Vec<_>>()
        })
    };
    support::click_id(cx, w.win, ids::ADDON_CATEGORY);
    support::click_id(cx, w.win, ids::select_option(ids::ADDON_CATEGORY, "7962"));
    support::click_id(cx, w.win, ids::ADDON_CATEGORY);
    support::click_id(cx, w.win, ids::select_option(ids::ADDON_CATEGORY, "7960"));
    support::wait_real(cx, "the soldier's weapons", |cx| weapons(cx) == [7980]);
    let started = std::time::Instant::now();
    support::wait_real(cx, "any late scout read", |_| started.elapsed() > slow * 2);
    assert_eq!(weapons(cx), [7980], "the scout's weapons never show");
    assert_eq!(cx.update(|cx| tab.read(cx).category()), Some(7960));
}

#[gpui_kit::test]
fn the_detail_retries_a_failed_profile(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_status("/apiv11/Mod/8/ProfilePage", 503);
    let w = window(cx, &env, &server, |env| synced(env, "textures", &[8]));
    open_section(cx, &w, "textures");
    support::click_id(cx, w.win, ids::addon_gb_card("textures", GbId::new(8)));
    support::wait_real(cx, "the failure", |cx| {
        support::present(cx, w.win, ids::ADDON_DETAIL_ERROR)
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_DETAIL_ERROR).as_deref(),
        Some("GameBanana is having problems right now. Try again later.")
    );
    server.reset();
    server.mount_gb_profile(
        8,
        serde_json::json!({"_idRow": 8, "_sName": "Addon 8", "_nDownloadCount": 3}),
    );
    support::click_id(cx, w.win, ids::ADDON_DETAIL_RETRY);
    support::wait_real(cx, "the profile", |cx| {
        support::present(cx, w.win, ids::ADDON_DETAIL_DOWNLOADS)
    });
    assert!(!support::present(cx, w.win, ids::ADDON_DETAIL_ERROR));
}

#[gpui_kit::test]
fn an_off_site_profile_link_opens_the_items_gamebanana_page(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_gb_profile(8, serde_json::json!({"_idRow": 8, "_sName": "Addon 8"}));
    let w = window(cx, &env, &server, |env| {
        synced(env, "textures", &[8]);
        sql(
            env,
            "UPDATE store_gb_addons SET profile_url = 'https://gamebanana.com.evil.example/mods/8'",
        );
    });
    open_section(cx, &w, "textures");
    support::click_id(cx, w.win, ids::addon_gb_card("textures", GbId::new(8)));
    support::wait_real(cx, "the profile", |cx| {
        support::present(cx, w.win, ids::ADDON_DETAIL_DOWNLOADS)
    });
    support::click_id(cx, w.win, ids::store_detail_link("gamebanana"));
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://gamebanana.com/mods/8")
    );
}

#[test]
fn the_search_placeholder_names_the_tab_as_its_title_does() {
    let placeholder = |key| search_placeholder(AddonSection::by_key(key).unwrap());
    assert_eq!(placeholder("guis"), "Search GUIs...");
    assert_eq!(placeholder("skins"), "Search Skins...");
    assert_eq!(placeholder("gamefiles"), "Search Game files...");
}

// At the shell's content width in an 800 px window (the app's minimum), every chip shows whole
// inside the page's padding instead of running past the grid.
#[gpui_kit::test]
fn every_chip_fits_a_narrow_page(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |_| {});
    let width = gpui_kit::px(544.);
    cx.simulate_window_resize(w.win, gpui_kit::size(width, gpui_kit::px(600.)));
    let padding = tf2tools_app::shell::CONTENT_PADDING;
    for key in ["all", "mastercomfig", "gamebanana"] {
        let chip = ids::store_source_chip(Page::AddonStore, key);
        let tab = support::bounds_of(cx, w.win, chip).unwrap();
        assert!(
            tab.left() >= padding && tab.right() <= width - padding,
            "tab {key} spans {:?}..{:?}",
            tab.left(),
            tab.right()
        );
    }
}

// A long add-on name wraps beside "Open on GameBanana" instead of running under it.
#[gpui_kit::test]
fn a_long_addon_name_wraps_clear_of_the_header_button(cx: &mut TestAppContext) {
    let name = "Paysus' Engineer First Person Animation Overhaul Deluxe Edition";
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_gb_profile(
        8,
        serde_json::json!({
            "_idRow": 8, "_sName": name, "_sText": "", "_nDownloadCount": 1,
            "_aSubmitter": {"_sName": "vex"}, "_sProfileUrl": "https://gamebanana.com/mods/8"
        }),
    );
    let w = window(cx, &env, &server, |env| synced(env, "textures", &[8]));
    cx.simulate_window_resize(
        w.win,
        gpui_kit::size(gpui_kit::px(544.), gpui_kit::px(600.)),
    );
    open_section(cx, &w, "textures");
    support::click_id(cx, w.win, ids::addon_gb_card("textures", GbId::new(8)));
    support::wait_real(cx, "the profile", |cx| {
        support::label_of(cx, w.win, ids::ADDON_DETAIL_NAME).as_deref() == Some(name)
    });
    let title = support::bounds_of(cx, w.win, ids::ADDON_DETAIL_NAME).unwrap();
    let link = support::bounds_of(cx, w.win, ids::store_detail_link("gamebanana")).unwrap();
    assert!(
        title.right() <= link.left(),
        "title {title:?} runs under {link:?}"
    );
    assert!(
        title.size.height > link.size.height,
        "the title should wrap: {title:?}"
    );
}

fn pin_tf2_idle(cx: &mut TestAppContext) {
    cx.update(|cx| tf2tools_app::pages::profiles::probe::Tf2Probe::install(cx, || false));
}

// The control is disabled until the profile is read, so a click waits for both.
fn detail_ready(cx: &mut TestAppContext, w: &support::AddonStoreWindow, label: &str) {
    support::wait_real(cx, "the read profile", |cx| {
        support::present(cx, w.win, ids::ADDON_DETAIL_DOWNLOADS)
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_DETAIL_INSTALL).as_deref(),
        Some(label),
        "the control once the profile is read"
    );
}

fn addon_vpk() -> Vec<u8> {
    support::vpk_bytes(&[("materials/a.vmt", b"v")])
}

#[gpui_kit::test]
fn install_from_the_detail_then_the_card_says_installed(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_gb_addon(8, "Addon 8", &[("a.vpk", addon_vpk(), 100)]);
    let w = window(cx, &env, &server, |env| synced(env, "textures", &[8]));
    pin_tf2_idle(cx);
    open_section(cx, &w, "textures");
    assert!(!support::present(
        cx,
        w.win,
        ids::addon_gb_card_badge("textures", GbId::new(8))
    ));
    support::click_id(cx, w.win, ids::addon_gb_card("textures", GbId::new(8)));
    detail_ready(cx, &w, "Install");
    support::click_id(cx, w.win, ids::ADDON_DETAIL_INSTALL);
    support::wait_real(cx, "installed", |cx| {
        support::label_of(cx, w.win, ids::ADDON_DETAIL_INSTALL).as_deref() == Some("In TF2")
    });
    assert!(
        env.game
            .join("tf/custom/tf2tools-gb-8-addon-8.vpk")
            .is_file()
    );
    assert_eq!(
        support::label_of(
            cx,
            w.win,
            ids::addon_gb_card_badge("textures", GbId::new(8))
        )
        .as_deref(),
        Some("In TF2")
    );
}

#[gpui_kit::test]
fn the_detail_says_it_waits_for_gamebanana_until_the_first_byte(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let slow = std::time::Duration::from_millis(1500);
    server.mount_gb_addon_after(8, "Addon 8", &[("a.vpk", addon_vpk(), 100)], slow);
    let w = window(cx, &env, &server, |env| synced(env, "textures", &[8]));
    pin_tf2_idle(cx);
    open_section(cx, &w, "textures");
    support::click_id(cx, w.win, ids::addon_gb_card("textures", GbId::new(8)));
    detail_ready(cx, &w, "Install");
    support::click_id(cx, w.win, ids::ADDON_DETAIL_INSTALL);
    support::wait_real(cx, "the progress", |cx| {
        support::present(cx, w.win, ids::ADDON_DETAIL_PROGRESS)
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_DETAIL_PROGRESS).as_deref(),
        Some("Waiting for GameBanana..."),
        "no byte has arrived yet"
    );
    support::wait_real(cx, "installed", |cx| {
        support::label_of(cx, w.win, ids::ADDON_DETAIL_INSTALL).as_deref() == Some("In TF2")
    });
}

#[gpui_kit::test]
fn a_file_that_failed_the_scan_shows_why_instead_of_install(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_gb_profile(9, serde_json::json!({"_idRow": 9, "_sName": "Addon 9", "_aFiles": [
        {"_idRow": 1, "_sFile": "a.zip", "_nFilesize": 10, "_tsDateAdded": 100, "_sAvResult": "infected",
         "_sDownloadUrl": "https://gamebanana.com/dl/1"}]}));
    let w = window(cx, &env, &server, |env| synced(env, "textures", &[9]));
    open_section(cx, &w, "textures");
    support::click_id(cx, w.win, ids::addon_gb_card("textures", GbId::new(9)));
    support::wait_real(cx, "the reason", |cx| {
        support::present(cx, w.win, ids::ADDON_DETAIL_BLOCKED)
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_DETAIL_BLOCKED).as_deref(),
        Some("GameBanana's virus scan didn't pass this file, so it wasn't installed.")
    );
    assert!(!support::present(cx, w.win, ids::ADDON_DETAIL_INSTALL));
    assert!(support::present(
        cx,
        w.win,
        ids::store_detail_link("gamebanana")
    ));
}

#[gpui_kit::test]
fn a_newer_file_shows_update_on_the_card_and_in_the_detail(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_gb_addon(10, "Addon 10", &[("a.vpk", addon_vpk(), 100)]);
    let w = window(cx, &env, &server, |env| synced(env, "textures", &[10]));
    pin_tf2_idle(cx);
    open_section(cx, &w, "textures");
    support::click_id(cx, w.win, ids::addon_gb_card("textures", GbId::new(10)));
    detail_ready(cx, &w, "Install");
    support::click_id(cx, w.win, ids::ADDON_DETAIL_INSTALL);
    support::wait_real(cx, "installed", |cx| {
        support::label_of(cx, w.win, ids::ADDON_DETAIL_INSTALL).as_deref() == Some("In TF2")
    });
    // A newer file recorded by the daily check.
    w.services
        .library
        .record_gb_addon_check(
            GbId::new(10),
            tf2tools_core::GbAddonCheck::Latest { file_date: 300 },
            1,
        )
        .unwrap();
    let installs = cx.update(tf2tools_app::gb_addon_installs::GbAddonInstalls::global);
    cx.update(|cx| installs.update(cx, |i, cx| i.reload(cx)));
    support::wait_real(cx, "the update badge", |cx| {
        support::label_of(
            cx,
            w.win,
            ids::addon_gb_card_badge("textures", GbId::new(10)),
        )
        .as_deref()
            == Some("Update")
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_DETAIL_INSTALL).as_deref(),
        Some("Update")
    );
}

#[gpui_kit::test]
fn an_unreadable_profile_still_offers_the_installed_addon(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_gb_addon(11, "Addon 11", &[("a.vpk", addon_vpk(), 100)]);
    let w = window(cx, &env, &server, |env| synced(env, "textures", &[11]));
    pin_tf2_idle(cx);
    let installs = cx.update(tf2tools_app::gb_addon_installs::GbAddonInstalls::global);
    let profile = crate::gb_addon_installs::profile(cx, 11);
    let (win, section) = (w.win, AddonSection::by_key("textures").unwrap());
    assert!(cx.update(|cx| installs.update(cx, |i, cx| i.install(section, profile, win, cx))));
    support::wait_real(cx, "the install", |cx| {
        cx.update(|cx| {
            installs
                .read(cx)
                .entry(GbId::new(11))
                .is_some_and(|e| e.is_installed())
        })
    });
    // GameBanana is down now; the library still knows the add-on.
    server.reset();
    server.mount_status("/apiv11/Mod/11/ProfilePage", 503);
    open_section(cx, &w, "textures");
    support::click_id(cx, w.win, ids::addon_gb_card("textures", GbId::new(11)));
    support::wait_real(cx, "the profile failure", |cx| {
        support::present(cx, w.win, ids::ADDON_DETAIL_ERROR)
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_DETAIL_INSTALL).as_deref(),
        Some("In TF2")
    );

    let vpk = env.game.join("tf/custom/tf2tools-gb-11-addon-11.vpk");
    std::fs::remove_file(&vpk).unwrap();
    cx.update(|cx| installs.update(cx, |i, cx| i.reload(cx)));
    support::wait_real(cx, "install again", |cx| {
        support::label_of(cx, w.win, ids::ADDON_DETAIL_INSTALL).as_deref() == Some("Install again")
    });
    support::click_id(cx, w.win, ids::ADDON_DETAIL_INSTALL);
    support::wait_real(cx, "installed again", |cx| {
        support::label_of(cx, w.win, ids::ADDON_DETAIL_INSTALL).as_deref() == Some("In TF2")
    });
    assert!(vpk.is_file());
}

#[gpui_kit::test]
fn a_gamebanana_addon_star_and_the_favorites_view(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |env| synced(env, "textures", &[5]));
    let tab = open_section(cx, &w, "textures");
    support::wait_real(cx, "the favorites", |cx| {
        cx.update(|cx| Favorites::global(cx).is_some_and(|f| f.read(cx).is_loaded()))
    });
    let star = ids::store_favorite(StoreKind::Addons, &StoreItemId::GameBanana(GbId::new(5)));
    assert_eq!(
        support::label_of(cx, w.win, star.clone()).as_deref(),
        Some("Add to favorites")
    );
    support::click_id(cx, w.win, star.clone());
    assert!(
        !support::present(cx, w.win, ids::ADDON_DETAIL_ERROR),
        "the star opens no dialog"
    );
    support::wait_real(cx, "the star", |cx| {
        support::label_of(cx, w.win, star.clone()).as_deref() == Some("Remove from favorites")
    });
    let asked = server.gb_index_requests().len();
    support::click_id(cx, w.win, ids::addon_favorites_filter("textures"));
    assert!(cx.update(|cx| tab.read(cx).favorites_only()));
    support::wait_real(cx, "the starred card", |cx| {
        shown(cx, &tab) == [5]
            && support::present(cx, w.win, ids::addon_gb_card("textures", GbId::new(5)))
    });
    assert_eq!(
        server.gb_index_requests().len(),
        asked,
        "the Favorites view reads no listing"
    );
    support::click_id(cx, w.win, ids::addon_favorites_filter("textures"));
    assert!(!cx.update(|cx| tab.read(cx).favorites_only()));
}

#[gpui_kit::test]
fn no_starred_gamebanana_addon_says_no_favorites_yet(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |env| synced(env, "textures", &[5]));
    open_section(cx, &w, "textures");
    support::click_id(cx, w.win, ids::addon_favorites_filter("textures"));
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_EMPTY).as_deref(),
        Some("No favorites yet")
    );
}

// A starred map is an Addons favorite too, but it is no add-on of this store.
#[gpui_kit::test]
fn with_only_a_map_starred_the_gamebanana_favorites_view_says_none_yet(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |env| {
        synced(env, "textures", &[5]);
        crate::store_favorites::star_map_row(env, 10);
    });
    open_section(cx, &w, "textures");
    support::wait_real(cx, "the favorites", |cx| {
        cx.update(|cx| Favorites::global(cx).is_some_and(|f| f.read(cx).is_loaded()))
    });
    support::click_id(cx, w.win, ids::addon_favorites_filter("textures"));
    support::wait_real(cx, "the empty favorites view", |cx| {
        support::present(cx, w.win, ids::ADDON_EMPTY)
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_EMPTY).as_deref(),
        Some("No favorites yet")
    );
}

#[gpui_kit::test]
fn the_addon_detail_star_stars_the_item(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |env| synced(env, "textures", &[5]));
    open_section(cx, &w, "textures");
    support::wait_real(cx, "the favorites", |cx| {
        cx.update(|cx| Favorites::global(cx).is_some_and(|f| f.read(cx).is_loaded()))
    });
    support::click_id(cx, w.win, ids::addon_gb_card("textures", GbId::new(5)));
    let id = StoreItemId::GameBanana(GbId::new(5));
    let star = ids::store_detail_favorite(StoreKind::Addons, &id);
    support::wait_real(cx, "the detail star", |cx| {
        support::present(cx, w.win, star.clone())
    });
    assert_eq!(
        support::label_of(cx, w.win, star.clone()).as_deref(),
        Some("Add to favorites")
    );
    support::click_id(cx, w.win, star.clone());
    support::wait_real(cx, "the star flips", |cx| {
        support::label_of(cx, w.win, star.clone()).as_deref() == Some("Remove from favorites")
    });
    assert!(cx.update(|cx| {
        Favorites::global(cx)
            .unwrap()
            .read(cx)
            .contains(StoreKind::Addons, &id)
    }));
    assert!(
        support::present(cx, w.win, ids::ADDON_DETAIL),
        "the dialog stays open"
    );
}

// Search, Favorites and the tag chip share one row and the Selects the next, so at the page
// width of a 1280 px window a long tag never moves the category or the grid. At the app's
// 800 px minimum the chip may wrap under search but stays above the Selects, all inside the page.
#[gpui_kit::test]
fn a_tag_never_moves_the_toolbar_s_selects(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let long = "A very long tag name that runs past the chip's width cap";
    let w = window(cx, &env, &server, |env| {
        synced(env, "guis", &[1]);
        set_tags(env, 1, &[long]);
    });
    let tab = open_section(cx, &w, "guis");
    let padding = tf2tools_app::shell::CONTENT_PADDING;
    let chip_id = ids::store_tag_filter(StoreKind::Addons);
    for page in [1024., 544.] {
        let width = gpui_kit::px(page);
        cx.simulate_window_resize(w.win, gpui_kit::size(width, gpui_kit::px(800.)));
        set_tag(cx, &tab, None);
        support::settle(cx, w.win);
        let untagged = support::bounds_of(cx, w.win, ids::ADDON_CATEGORY).unwrap();
        set_tag(cx, &tab, Some(long));
        support::wait_real(cx, "the chip", |cx| {
            support::present(cx, w.win, chip_id.clone())
        });
        let category = support::bounds_of(cx, w.win, ids::ADDON_CATEGORY).unwrap();
        let search = support::bounds_of(cx, w.win, ids::ADDON_SEARCH).unwrap();
        let sort = support::bounds_of(cx, w.win, ids::ADDON_SORT).unwrap();
        let chip = support::bounds_of(cx, w.win, chip_id.clone()).unwrap();
        assert!(chip.size.width <= gpui_kit::px(240.), "{chip:?} at {page}");
        assert!(
            chip.bottom() <= sort.top(),
            "chip {chip:?} under sort {sort:?} at {page}"
        );
        assert!(
            sort.top() >= search.bottom(),
            "sort {sort:?} beside search at {page}"
        );
        if page == 1024. {
            assert_eq!(category.top(), untagged.top(), "the tag moved the category");
            assert!(
                (chip.center().y - search.center().y).abs() <= gpui_kit::px(1.),
                "chip {chip:?} off search's row {search:?}"
            );
            assert_eq!(sort.top(), category.top(), "the Selects split");
        }
        let controls: [gpui_kit::ElementId; 5] = [
            ids::ADDON_SEARCH.into(),
            ids::addon_favorites_filter("guis"),
            ids::ADDON_SORT.into(),
            ids::ADDON_CATEGORY.into(),
            chip_id.clone(),
        ];
        for id in controls {
            let b = support::bounds_of(cx, w.win, id.clone()).unwrap();
            assert!(
                b.left() >= padding && b.right() <= width - padding,
                "{id:?} spans {b:?} at {page}"
            );
        }
    }
}

#[gpui_kit::test]
fn a_tag_nothing_has_says_so_and_offers_clear_tag(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |env| {
        synced(env, "guis", &[1]);
        set_tags(env, 1, &["hud"]);
    });
    let tab = open_section(cx, &w, "guis");
    set_tag(cx, &tab, Some("cartoon"));
    support::wait_real(cx, "the empty state", |cx| {
        support::label_of(cx, w.win, ids::ADDON_EMPTY).as_deref()
            == Some("No add-ons with this tag")
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_EMPTY_CLEAR).as_deref(),
        Some("Clear tag")
    );
    support::click_id(cx, w.win, ids::STORE_EMPTY_CLEAR);
    support::wait_real(cx, "the card again", |cx| {
        cx.update(|cx| tab.read(cx).cards().len()) == 1
    });
    assert_eq!(cx.update(|cx| tab.read(cx).tag().map(str::to_owned)), None);
}

#[test]
fn free_tags_come_before_attribute_tags() {
    use tf2tools_app::pages::addon_store::card::display_tags;
    let tags: Vec<String> = ["Resolution: 1920x1080", "hud", "Aspect Ratio: 16:9", "eve"]
        .map(str::to_owned)
        .into();
    assert_eq!(
        display_tags(&tags),
        ["hud", "eve", "Resolution: 1920x1080", "Aspect Ratio: 16:9"]
    );
}

#[test]
fn only_a_tag_row_grows_the_card() {
    use gpui_kit::px;
    use tf2tools_app::pages::addon_store::card::card_height;
    let w = px(272.);
    assert_eq!(card_height(w, false), w * (9. / 16.) + px(178.));
    assert!(card_height(w, true) > card_height(w, false));
}

#[gpui_kit::test]
fn a_card_shows_three_tags_and_a_click_filters_without_opening_it(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |env| {
        synced(env, "guis", &[1, 2]);
        set_tags(
            env,
            1,
            &[
                "Resolution: 1920x1080",
                "Aspect Ratio: 16:9",
                "hud",
                "eve",
                "dark",
            ],
        );
        set_tags(env, 2, &["cartoon"]);
    });
    let tab = open_section(cx, &w, "guis");
    let tag = |ix| {
        ids::store_card_tag(
            StoreKind::Addons,
            &StoreItemId::GameBanana(GbId::new(1)),
            ix,
        )
    };
    let shown: Vec<Option<String>> = (0..3)
        .map(|ix| support::label_of(cx, w.win, tag(ix)))
        .collect();
    assert_eq!(
        shown,
        [Some("hud".into()), Some("eve".into()), Some("dark".into())]
    );
    assert!(!support::present(cx, w.win, tag(3)), "three tags at most");
    let card = support::bounds_of(cx, w.win, ids::addon_gb_card("guis", GbId::new(1))).unwrap();
    let chip = support::bounds_of(cx, w.win, tag(0)).unwrap();
    assert!(chip.bottom() <= card.bottom(), "{chip:?} inside {card:?}");
    let rank =
        support::bounds_of(cx, w.win, ids::addon_gb_card_rank("guis", GbId::new(1))).unwrap();
    assert!(chip.bottom() <= rank.top(), "the tags sit above the number");
    support::click_id(cx, w.win, tag(1));
    support::settle(cx, w.win);
    let open = cx
        .update_window(w.win, |_, window, cx| window.has_active_dialog(cx))
        .unwrap();
    assert!(!open, "a tag click does not open the detail");
    assert_eq!(
        cx.update(|cx| tab.read(cx).tag().map(str::to_owned)),
        Some("eve".into())
    );
    support::wait_real(cx, "the tagged card", |cx| {
        cx.update(|cx| tab.read(cx).cards().len()) == 1
    });
    assert_eq!(support::addons::shown(cx, &tab), [1]);
}

// Most downloaded is sorted by rank, so the card shows the rank; another sort shows likes.
#[gpui_kit::test]
fn an_add_on_card_shows_its_download_rank_only_under_most_downloaded(cx: &mut TestAppContext) {
    use tf2tools_core::GbAddonSort;
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |env| synced(env, "guis", &[3, 7]));
    let tab = open_section(cx, &w, "guis");
    let rank = |id| ids::addon_gb_card_rank("guis", GbId::new(id));
    let likes = |id| ids::addon_gb_card_likes("guis", GbId::new(id));
    assert_eq!(support::label_of(cx, w.win, rank(3)).as_deref(), Some("#1"));
    assert_eq!(support::label_of(cx, w.win, rank(7)).as_deref(), Some("#2"));
    assert!(!support::present(cx, w.win, likes(7)), "one number a card");
    cx.update(|cx| tab.update(cx, |t, cx| t.set_sort(GbAddonSort::MostLiked, cx)));
    support::wait_real(cx, "most liked first", |cx| shown(cx, &tab) == [7, 3]);
    support::settle(cx, w.win);
    assert_eq!(support::label_of(cx, w.win, likes(7)).as_deref(), Some("7"));
    assert_eq!(support::label_of(cx, w.win, likes(3)).as_deref(), Some("3"));
    assert!(!support::present(cx, w.win, rank(7)), "one number a card");
}

// Each section ranks its own add-ons, so a grid of every section says which section a rank is in.
#[gpui_kit::test]
fn a_rank_names_its_section_where_sections_are_mixed(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |env| {
        seed_gb_addons(env, &[(1, "guis", None, 1), (2, "skins", None, 1)]);
        mark_synced(env, &["guis", "skins"]);
    });
    support::click_id(
        cx,
        w.win,
        ids::store_source_chip(Page::AddonStore, "gamebanana"),
    );
    let tab = cx
        .update(|cx| w.page.read(cx).gamebanana())
        .expect("the tab is built on first show");
    support::wait_real(cx, "every section", |cx| shown(cx, &tab) == [2, 1]);
    support::settle(cx, w.win);
    assert_eq!(cx.update(|cx| tab.read(cx).section()), None);
    assert_eq!(
        support::label_of(cx, w.win, ids::addon_gb_card_rank("skins", GbId::new(2))).as_deref(),
        Some("#1 in Skins")
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::addon_gb_card_rank("guis", GbId::new(1))).as_deref(),
        Some("#1 in GUIs")
    );
    open_section(cx, &w, "guis");
    assert_eq!(
        support::label_of(cx, w.win, ids::addon_gb_card_rank("guis", GbId::new(1))).as_deref(),
        Some("#1")
    );
}

#[gpui_kit::test]
fn an_add_on_card_without_a_picture_shows_the_puzzle_icon(cx: &mut TestAppContext) {
    use gpui_kit::assets::IconName;
    use tf2tools_app::pages::addon_store::catalogue_tab::PLACEHOLDER;
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |env| synced(env, "guis", &[1]));
    open_section(cx, &w, "guis");
    let id = GbId::new(1);
    let card = support::bounds_of(cx, w.win, ids::addon_gb_card("guis", id)).unwrap();
    let image = support::bounds_of(cx, w.win, ids::addon_gb_card_image("guis", id)).unwrap();
    let icon = support::bounds_of(cx, w.win, ids::addon_gb_card_placeholder("guis", id))
        .expect("the placeholder");
    assert!(image.contains(&icon.center()), "{icon:?} in {image:?}");
    assert_eq!(
        image.top() - card.top(),
        gpui_kit::px(1.),
        "{image:?} in {card:?}"
    );
    assert_eq!(PLACEHOLDER, IconName::Puzzle);
}

#[gpui_kit::test]
fn an_untagged_card_keeps_its_number_level_with_a_tagged_neighbour(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |env| {
        synced(env, "guis", &[1, 2]);
        set_tags(env, 1, &["hud"]);
    });
    open_section(cx, &w, "guis");
    let rank = |cx: &mut TestAppContext, id| {
        support::bounds_of(cx, w.win, ids::addon_gb_card_rank("guis", GbId::new(id))).unwrap()
    };
    let (tagged, untagged) = (rank(cx, 1), rank(cx, 2));
    assert_eq!(
        tagged.top(),
        untagged.top(),
        "{tagged:?} level with {untagged:?}"
    );
}

#[gpui_kit::test]
fn the_detail_lists_the_card_s_tags_and_a_click_closes_it_and_filters(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_gb_profile(
        8,
        serde_json::json!({
            "_idRow": 8, "_sName": "Addon 8", "_aSubmitter": {"_sName": "vex"},
            "_sProfileUrl": "https://gamebanana.com/mods/8", "_aTags": [{"_sValue": "ignored"}],
            "_aFiles": [{"_idRow": 2, "_sFile": "new.zip", "_nFilesize": 2048, "_tsDateAdded": 200, "_sAvResult": "clean", "_sDownloadUrl": "https://gamebanana.com/dl/2"}]
        }),
    );
    let w = window(cx, &env, &server, |env| {
        synced(env, "textures", &[8]);
        set_tags(env, 8, &["Resolution: 1920x1080", "cartoon"]);
    });
    let tab = open_section(cx, &w, "textures");
    support::click_id(cx, w.win, ids::addon_gb_card("textures", GbId::new(8)));
    support::wait_real(cx, "the detail's tags", |cx| {
        support::present(cx, w.win, ids::store_detail_tag("tags", 1))
            && support::present(cx, w.win, ids::addon_detail_file(0))
    });
    // The tags sit above the files, so a player finds them without scrolling.
    let tag = support::bounds_of(cx, w.win, ids::store_detail_tag("tags", 0)).unwrap();
    let file = support::bounds_of(cx, w.win, ids::addon_detail_file(0)).unwrap();
    assert!(tag.top() < file.top(), "{tag:?} should be above {file:?}");
    assert_eq!(
        support::label_of(cx, w.win, ids::store_detail_tag("tags", 0)).as_deref(),
        Some("cartoon")
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::store_detail_tag("tags", 1)).as_deref(),
        Some("Resolution: 1920x1080")
    );
    assert!(!support::present(
        cx,
        w.win,
        ids::store_detail_tag("tags", 2)
    ));
    support::click_id(cx, w.win, ids::store_detail_tag("tags", 1));
    support::settle(cx, w.win);
    let open = cx
        .update_window(w.win, |_, window, cx| window.has_active_dialog(cx))
        .unwrap();
    assert!(!open, "the tag closed the detail");
    assert_eq!(
        cx.update(|cx| tab.read(cx).tag().map(str::to_owned)),
        Some("Resolution: 1920x1080".into())
    );
}

#[gpui_kit::test]
fn a_card_without_tags_shows_its_profile_s_tags(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_gb_profile(
        8,
        serde_json::json!({
            "_idRow": 8, "_sName": "Addon 8", "_aSubmitter": {"_sName": "vex"},
            "_sProfileUrl": "https://gamebanana.com/mods/8",
            "_aTags": [{"_sTitle": "Resolution", "_sValue": "1920x1080"}]
        }),
    );
    let w = window(cx, &env, &server, |env| synced(env, "textures", &[8]));
    open_section(cx, &w, "textures");
    support::click_id(cx, w.win, ids::addon_gb_card("textures", GbId::new(8)));
    support::wait_real(cx, "the profile's tags", |cx| {
        support::present(cx, w.win, ids::store_detail_tag("tags", 0))
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::store_detail_tag("tags", 0)).as_deref(),
        Some("Resolution: 1920x1080")
    );
}

// The category Select carries a "Category:" label before it, as the sort Select does.
#[gpui_kit::test]
fn the_category_select_is_labelled_like_the_sort(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |env| synced(env, "textures", &[1]));
    open_section(cx, &w, "textures");
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_CATEGORY_LABEL).as_deref(),
        Some("Category:")
    );
    let label = support::bounds_of(cx, w.win, ids::ADDON_CATEGORY_LABEL).unwrap();
    let select = support::bounds_of(cx, w.win, ids::ADDON_CATEGORY).unwrap();
    assert!(
        label.right() <= select.left(),
        "{label:?} not before {select:?}"
    );
    let off = support::mid_y(label) - support::mid_y(select);
    assert!(
        off.abs() <= gpui_kit::px(1.),
        "{label:?} not level with {select:?}"
    );
}

// A tag too long for its card is left out there and shows in the detail, whole in a tooltip.
#[gpui_kit::test]
fn a_long_tag_shows_whole_in_its_tooltip(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt as _;
    let (env, server) = (support::env(), support::StoreServer::start());
    let long = "an extraordinarily long tag that cannot fit on any card";
    let w = window(cx, &env, &server, |env| {
        synced(env, "guis", &[1]);
        set_tags(env, 1, &[long]);
    });
    open_section(cx, &w, "guis");
    let id = GbId::new(1);
    let on_card = ids::store_card_tag(StoreKind::Addons, &StoreItemId::GameBanana(id), 0);
    assert!(!support::present(cx, w.win, on_card));
    support::click_id(cx, w.win, ids::addon_gb_card("guis", id));
    let tag = ids::store_detail_tag("tags", 0);
    support::wait_real(cx, "the detail tag", |cx| {
        support::present(cx, w.win, tag.clone())
    });
    cx.update_window(w.win, |_, window, cx| window.hover(tag, cx))
        .unwrap();
    support::settle(cx, w.win);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(800));
    support::settle(cx, w.win);
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_TAG_TIP).as_deref(),
        Some(long)
    );
}

#[gpui_kit::test]
fn escape_and_the_clear_button_empty_the_search_and_rerun_it(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = window(cx, &env, &server, |env| {
        synced(env, "skins", &[9, 1]);
        sql(
            env,
            "UPDATE store_gb_addons SET name = 'Pink' WHERE gb_id = 1",
        );
    });
    let tab = open_section(cx, &w, "skins");
    let input = cx.update(|cx| tab.read(cx).search_input().clone());
    support::assert_search_clears(cx, w.win, &input, ids::ADDON_SEARCH_CLEAR);
    // `set_value` fills the box without an edit event, so the query runs through `search_typed`.
    cx.update_window(w.win, |_, window, cx| {
        input.update(cx, |st, cx| st.set_value("pink", window, cx))
    })
    .unwrap();
    cx.update(|cx| tab.update(cx, |t, cx| t.search_typed("pink".into(), cx)));
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    let first = |cx: &mut TestAppContext| {
        cx.update(|cx| tab.read(cx).cards().first().map(|c| c.card.id.get()))
    };
    support::wait_real(cx, "the search", |cx| first(cx) == Some(1));
    support::click_id(cx, w.win, ids::ADDON_SEARCH_CLEAR);
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    support::wait_real(cx, "the listing again", |cx| first(cx) == Some(9));
}
