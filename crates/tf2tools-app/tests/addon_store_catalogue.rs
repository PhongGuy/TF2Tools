//! The Add-on Store's GameBanana tab over the synced local catalogue.

use crate::support;
use crate::support::addons::{
    mark_synced, seed_gb_addon_categories, seed_gb_addons, settled, shown, sql, tab_window,
};

use gpui_kit::AppContext as _;
use gpui_kit::TestAppContext;
use std::rc::Rc;
use tf2tools_app::favorites::Favorites;
use tf2tools_app::ids;
use tf2tools_app::pages::addon_store::catalogue_tab::CatalogueTab;
use tf2tools_app::shell::route::Page;
use tf2tools_app::store_grid::SEARCH_DEBOUNCE;
use tf2tools_core::AddonSection;
use tf2tools_core::{GbAddonSort, GbId, StoreItemId, StoreKind};

#[gpui_kit::test]
fn a_section_reads_its_synced_rows_by_rank_without_crosshairs_and_without_the_network(
    cx: &mut TestAppContext,
) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, tab) = tab_window(cx, &env, &server, Some("effects"), |env| {
        seed_gb_addon_categories(env, &[(1105, "Crosshairs", 1090, "effects")]);
        seed_gb_addons(
            env,
            &[
                (1, "effects", None, 2),
                (2, "effects", None, 1),
                (3, "effects", Some(1105), 3),
                (4, "skins", None, 1),
            ],
        );
        mark_synced(env, &["effects"]);
    });
    assert_eq!(shown(cx, &tab), [2, 1]);
    assert!(support::present(
        cx,
        win,
        ids::addon_gb_card("effects", GbId::new(2))
    ));
    assert_eq!(
        support::label_of(cx, win, ids::addon_gb_card_name("effects", GbId::new(1))).as_deref(),
        Some("Addon 1")
    );
    assert!(
        server.gb_index_requests().is_empty(),
        "the tab reads only the database"
    );
}

#[gpui_kit::test]
fn load_more_reads_the_next_page_until_the_end(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let rows: Vec<(i64, &str, Option<u32>, i64)> =
        (1..=130).map(|id| (id, "textures", None, id)).collect();
    let (_win, tab) = tab_window(cx, &env, &server, Some("textures"), |env| {
        seed_gb_addons(env, &rows);
        mark_synced(env, &["textures"]);
    });
    assert_eq!(shown(cx, &tab).len(), 60);
    assert!(!cx.update(|cx| tab.read(cx).is_end()));
    cx.update(|cx| tab.update(cx, |t, cx| t.load_more(cx)));
    support::wait_real(cx, "page two", |cx| shown(cx, &tab).len() == 120);
    cx.update(|cx| tab.update(cx, |t, cx| t.load_more(cx)));
    support::wait_real(cx, "the last page", |cx| shown(cx, &tab).len() == 130);
    assert_eq!(shown(cx, &tab)[..3], [1, 2, 3]);
    support::wait_real(cx, "the end", |cx| cx.update(|cx| tab.read(cx).is_end()));
}

#[gpui_kit::test]
fn the_sort_select_offers_most_liked_and_newest(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, tab) = tab_window(cx, &env, &server, Some("gamefiles"), |env| {
        seed_gb_addons(
            env,
            &[
                (1, "gamefiles", None, 1),
                (2, "gamefiles", None, 2),
                (3, "gamefiles", None, 3),
            ],
        );
        sql(
            env,
            "UPDATE store_gb_addons SET like_count = 99 WHERE gb_id = 2",
        );
        mark_synced(env, &["gamefiles"]);
    });
    assert_eq!(shown(cx, &tab), [1, 2, 3]);
    support::click_id(cx, win, ids::ADDON_SORT);
    support::click_id(cx, win, ids::select_option(ids::ADDON_SORT, "Most liked"));
    support::wait_real(cx, "most liked", |cx| shown(cx, &tab) == [2, 3, 1]);
    assert_eq!(cx.update(|cx| tab.read(cx).sort()), GbAddonSort::MostLiked);
    support::click_id(cx, win, ids::ADDON_SORT);
    support::click_id(cx, win, ids::select_option(ids::ADDON_SORT, "Newest"));
    support::wait_real(cx, "newest", |cx| shown(cx, &tab) == [3, 2, 1]);
}

// The shared header: search with Favorites after it, then the Selects 24 px below with Sort
// pushed to the header's right edge.
#[gpui_kit::test]
fn the_header_puts_the_filters_left_and_sort_at_the_right_edge(cx: &mut TestAppContext) {
    use gpui_kit::px;
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, _tab) = tab_window(cx, &env, &server, Some("gamefiles"), |env| {
        seed_gb_addons(env, &[(1, "gamefiles", None, 1)]);
        mark_synced(env, &["gamefiles"]);
    });
    cx.simulate_window_resize(win, gpui_kit::size(px(1400.), px(900.)));
    let at = |cx: &mut TestAppContext, id: &'static str| support::bounds_of(cx, win, id).expect(id);
    let header = at(cx, ids::STORE_HEADER);
    let search = at(cx, ids::ADDON_SEARCH);
    let favorites = support::bounds_of(cx, win, ids::addon_favorites_filter("gamefiles")).unwrap();
    assert_eq!(search.size, gpui_kit::size(px(288.), px(36.)));
    assert_eq!(search.left(), header.left());
    assert_eq!(favorites.left() - search.right(), px(8.));
    assert_eq!(favorites.center().y, search.center().y);
    let (section, category, sort) = (
        at(cx, ids::ADDON_SECTION),
        at(cx, ids::ADDON_CATEGORY),
        at(cx, ids::ADDON_SORT),
    );
    assert_eq!(section.top() - search.bottom(), px(24.), "{section:?}");
    assert_eq!(category.top(), section.top());
    assert_eq!(sort.top(), section.top());
    assert!(
        section.right() < category.left(),
        "{section:?} {category:?}"
    );
    assert!(category.right() < sort.left(), "{category:?} {sort:?}");
    assert_eq!(sort.right(), header.right(), "{sort:?} {header:?}");
}

#[gpui_kit::test]
fn the_category_select_lists_synced_children_without_huds_and_narrows(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, tab) = tab_window(cx, &env, &server, Some("guis"), |env| {
        seed_gb_addon_categories(
            env,
            &[
                (1648, "Icons", 1644, "guis"),
                (1649, "HUDs", 1644, "guis"),
                (1650, "Menus", 1644, "guis"),
            ],
        );
        seed_gb_addons(
            env,
            &[
                (1, "guis", Some(1648), 1),
                (2, "guis", Some(1650), 2),
                (3, "guis", Some(1649), 3),
            ],
        );
        mark_synced(env, &["guis"]);
    });
    assert_eq!(shown(cx, &tab), [1, 2]);
    support::wait_real(cx, "the subcategories", |cx| {
        cx.update(|cx| tab.read(cx).categories().len() == 2)
    });
    support::click_id(cx, win, ids::ADDON_CATEGORY);
    assert!(!support::present(
        cx,
        win,
        ids::select_option(ids::ADDON_CATEGORY, "1649")
    ));
    support::click_id(cx, win, ids::select_option(ids::ADDON_CATEGORY, "1648"));
    support::wait_real(cx, "the icons", |cx| shown(cx, &tab) == [1]);
    assert_eq!(cx.update(|cx| tab.read(cx).category()), Some(1648));
    assert!(
        !support::present(cx, win, ids::ADDON_WEAPON),
        "only Skins classes get weapons"
    );
}

#[gpui_kit::test]
fn a_class_adds_the_weapon_select_and_a_weapon_narrows(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, tab) = tab_window(cx, &env, &server, Some("skins"), |env| {
        seed_gb_addon_categories(
            env,
            &[
                (7962, "The Scout", 7951, "skins"),
                (7972, "Scattergun", 7962, "skins"),
                (27900, "Packs", 7951, "skins"),
            ],
        );
        seed_gb_addons(
            env,
            &[
                (1, "skins", Some(7962), 1),
                (2, "skins", Some(7972), 2),
                (3, "skins", Some(27900), 3),
            ],
        );
        mark_synced(env, &["skins"]);
    });
    support::wait_real(cx, "the classes", |cx| {
        cx.update(|cx| tab.read(cx).categories().len() == 2)
    });
    support::click_id(cx, win, ids::ADDON_CATEGORY);
    support::click_id(cx, win, ids::select_option(ids::ADDON_CATEGORY, "7962"));
    support::wait_real(cx, "the class and its weapons", |cx| {
        shown(cx, &tab) == [1, 2] && support::present(cx, win, ids::ADDON_WEAPON)
    });
    support::click_id(cx, win, ids::ADDON_WEAPON);
    support::click_id(cx, win, ids::select_option(ids::ADDON_WEAPON, "7972"));
    support::wait_real(cx, "the scattergun", |cx| shown(cx, &tab) == [2]);
    support::click_id(cx, win, ids::ADDON_CATEGORY);
    support::click_id(cx, win, ids::select_option(ids::ADDON_CATEGORY, "27900"));
    support::wait_real(cx, "the packs", |cx| {
        shown(cx, &tab) == [3] && cx.update(|cx| tab.read(cx).weapon().is_none())
    });
    assert!(
        !support::present(cx, win, ids::ADDON_WEAPON),
        "Packs is not a class"
    );
}

#[gpui_kit::test]
fn search_tag_and_category_filter_together(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, tab) = tab_window(cx, &env, &server, Some("guis"), |env| {
        seed_gb_addon_categories(env, &[(1648, "Icons", 1644, "guis")]);
        seed_gb_addons(
            env,
            &[
                (1, "guis", Some(1648), 1),
                (2, "guis", Some(1648), 2),
                (12, "guis", None, 3),
            ],
        );
        sql(
            env,
            "UPDATE store_gb_addons SET tags_json = '[\"Pack\"]' WHERE gb_id IN (2, 12)",
        );
        mark_synced(env, &["guis"]);
    });
    let typed = |cx: &mut TestAppContext, text: &str| {
        cx.update(|cx| tab.update(cx, |t, cx| t.search_typed(text.into(), cx)));
        cx.executor().advance_clock(SEARCH_DEBOUNCE);
    };
    typed(cx, "addon 1");
    support::wait_real(cx, "the search", |cx| shown(cx, &tab) == [1, 12]);
    support::wait_real(cx, "the subcategories", |cx| {
        cx.update(|cx| tab.read(cx).categories().len() == 1)
    });
    support::click_id(cx, win, ids::ADDON_CATEGORY);
    support::click_id(cx, win, ids::select_option(ids::ADDON_CATEGORY, "1648"));
    support::wait_real(cx, "search and category", |cx| shown(cx, &tab) == [1]);
    support::click_id(cx, win, ids::ADDON_CATEGORY);
    support::click_id(cx, win, ids::select_option(ids::ADDON_CATEGORY, "all"));
    support::wait_real(cx, "the search again", |cx| shown(cx, &tab) == [1, 12]);
    cx.update(|cx| tab.update(cx, |t, cx| t.set_tag(Some("Pack".into()), cx)));
    support::wait_real(cx, "search and tag", |cx| shown(cx, &tab) == [12]);
    typed(cx, "");
    support::wait_real(cx, "the tag alone", |cx| shown(cx, &tab) == [2, 12]);
    support::settle(cx, win);
    support::click_id(cx, win, ids::store_tag_filter(StoreKind::Addons));
    support::wait_real(cx, "everything", |cx| shown(cx, &tab) == [1, 2, 12]);
}

#[gpui_kit::test]
fn the_favorites_view_reads_the_starred_rows(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, tab) = tab_window(cx, &env, &server, Some("textures"), |env| {
        seed_gb_addons(env, &[(5, "textures", None, 1), (6, "textures", None, 2)]);
        mark_synced(env, &["textures"]);
    });
    support::wait_real(cx, "the favorites", |cx| {
        cx.update(|cx| Favorites::global(cx).is_some_and(|f| f.read(cx).is_loaded()))
    });
    let star = ids::store_favorite(StoreKind::Addons, &StoreItemId::GameBanana(GbId::new(6)));
    support::click_id(cx, win, star.clone());
    support::wait_real(cx, "the stored star", |_| {
        rusqlite::Connection::open(env.data.db_path())
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM store_favorites WHERE source = 'gb' AND item_key = '6'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
            == 1
    });
    support::click_id(cx, win, ids::addon_favorites_filter("textures"));
    support::wait_real(cx, "the favorites view", |cx| shown(cx, &tab) == [6]);
    support::click_id(cx, win, star.clone());
    support::settle(cx, win);
    assert_eq!(
        shown(cx, &tab),
        [6],
        "an unstarred card stays until the query changes"
    );
}

#[gpui_kit::test]
fn a_failed_read_shows_retry_and_retry_reads_again(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, tab) = tab_window(cx, &env, &server, Some("textures"), |env| {
        seed_gb_addons(env, &[(1, "textures", None, 1)]);
        mark_synced(env, &["textures"]);
        sql(
            env,
            "ALTER TABLE store_gb_addons RENAME TO store_gb_addons_away",
        );
    });
    assert!(cx.update(|cx| tab.read(cx).error().is_some()));
    assert!(support::present(cx, win, ids::STORE_RETRY));
    sql(
        &env,
        "ALTER TABLE store_gb_addons_away RENAME TO store_gb_addons",
    );
    support::click_id(cx, win, ids::STORE_RETRY);
    support::wait_real(cx, "the retried read", |cx| shown(cx, &tab) == [1]);
    assert!(cx.update(|cx| tab.read(cx).error().is_none()));
}

#[gpui_kit::test]
fn a_row_the_reader_drops_does_not_end_the_feed_early(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let mut rows: Vec<(i64, &str, Option<u32>, i64)> =
        (1..=65).map(|id| (id, "textures", None, id)).collect();
    // A section key the reader does not know is dropped after the SQL limit, so page one
    // comes back one card short of a full page.
    rows.push((1000, "bogus", None, 30));
    let (win, tab) = tab_window(cx, &env, &server, None, |env| {
        seed_gb_addons(env, &rows);
        mark_synced(env, &["textures"]);
    });
    // Paging on past the short page needs no scroll, so the tab reaches the end alone.
    support::wait_real(cx, "the end", |cx| cx.update(|cx| tab.read(cx).is_end()));
    cx.update(|cx| tab.update(cx, |t, cx| t.load_more(cx)));
    support::settle(cx, win);
    let ids = shown(cx, &tab);
    assert_eq!(ids.len(), 65);
    assert_eq!(ids.last(), Some(&65));
}

#[gpui_kit::test]
fn every_section_merges_by_rank_and_the_section_select_narrows(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, tab) = tab_window(cx, &env, &server, None, |env| {
        seed_gb_addons(
            env,
            &[
                (1, "skins", None, 1),
                (2, "effects", None, 1),
                (3, "skins", None, 2),
                (4, "guis", None, 3),
            ],
        );
        mark_synced(env, &["skins", "effects", "guis"]);
    });
    let merged = shown(cx, &tab);
    assert_eq!(merged.len(), 4);
    assert_eq!(merged[2..], [3, 4], "rank 1 of each section comes first");
    assert_eq!(cx.update(|cx| tab.read(cx).total()), Some(4));
    assert_eq!(cx.update(|cx| tab.read(cx).synced_sections().len()), 3);
    assert!(support::present(
        cx,
        win,
        ids::addon_gb_card("effects", GbId::new(2))
    ));
    assert!(support::present(
        cx,
        win,
        ids::addon_gb_card("skins", GbId::new(1))
    ));
    assert!(
        !support::present(cx, win, ids::ADDON_CATEGORY),
        "no category without a section"
    );
    support::click_id(cx, win, ids::ADDON_SECTION);
    support::click_id(cx, win, ids::select_option(ids::ADDON_SECTION, "skins"));
    support::wait_real(cx, "skins only", |cx| shown(cx, &tab) == [1, 3]);
    assert_eq!(cx.update(|cx| tab.read(cx).total()), Some(2));
    assert!(support::present(cx, win, ids::ADDON_CATEGORY));
    support::click_id(cx, win, ids::ADDON_SECTION);
    support::click_id(cx, win, ids::select_option(ids::ADDON_SECTION, "all"));
    support::wait_real(cx, "every section", |cx| shown(cx, &tab).len() == 4);
}

#[gpui_kit::test]
fn a_section_change_clears_the_category(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, tab) = tab_window(cx, &env, &server, None, |env| {
        seed_gb_addon_categories(env, &[(1648, "Icons", 1644, "guis")]);
        seed_gb_addons(env, &[(1, "guis", Some(1648), 1), (2, "effects", None, 1)]);
        mark_synced(env, &["guis", "effects"]);
    });
    support::click_id(cx, win, ids::ADDON_SECTION);
    support::click_id(cx, win, ids::select_option(ids::ADDON_SECTION, "guis"));
    support::wait_real(cx, "the guis categories", |cx| {
        cx.update(|cx| tab.read(cx).categories().len() == 1)
    });
    support::click_id(cx, win, ids::ADDON_CATEGORY);
    support::click_id(cx, win, ids::select_option(ids::ADDON_CATEGORY, "1648"));
    support::wait_real(cx, "icons", |cx| shown(cx, &tab) == [1]);
    support::click_id(cx, win, ids::ADDON_SECTION);
    support::click_id(cx, win, ids::select_option(ids::ADDON_SECTION, "effects"));
    support::wait_real(cx, "effects", |cx| shown(cx, &tab) == [2]);
    assert_eq!(cx.update(|cx| tab.read(cx).category()), None);
    assert_eq!(
        cx.update(|cx| tab.read(cx).section()),
        AddonSection::by_key("effects")
    );
}

#[gpui_kit::test]
fn the_all_build_routes_tag_chips_to_its_handler(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let seen = Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let sink = Rc::clone(&seen);
    let (win, host) = support::addons::addons_window(
        cx,
        &env,
        &server,
        |env| {
            seed_gb_addons(env, &[(1, "skins", None, 1)]);
            sql(env, "UPDATE store_gb_addons SET tags_json = '[\"Pack\"]'");
            mark_synced(env, &["skins"]);
        },
        move |window, cx| {
            let on_tag: tf2tools_app::store_detail::OnTag =
                Rc::new(move |tag, _, _| sink.borrow_mut().push(tag.to_owned()));
            let tab = cx.new(|cx| CatalogueTab::for_all(on_tag, window, cx));
            support::addons::CellHost::new(tab, 0, cx)
        },
    );
    let tab = cx.update(|cx| host.read(cx).tab().clone());
    settled(cx, &tab);
    support::settle(cx, win);
    assert_eq!(cx.update(|cx| tab.read(cx).section()), None);
    assert_eq!(
        cx.update(|cx| tab.read(cx).sort()),
        GbAddonSort::MostDownloaded
    );
    assert_eq!(shown(cx, &tab), [1]);
    let item = StoreItemId::GameBanana(GbId::new(1));
    support::click_id(cx, win, ids::store_card_tag(StoreKind::Addons, &item, 0));
    assert_eq!(*seen.borrow(), ["Pack"]);
    assert_eq!(cx.update(|cx| tab.read(cx).tag().map(str::to_owned)), None);
}

#[gpui_kit::test]
fn a_long_gamebanana_section_scrolls_the_add_on_store_as_one_with_one_bar(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let rows: Vec<(i64, &str, Option<u32>, i64)> =
        (1..=60).map(|id| (id, "textures", None, id)).collect();
    let w = support::addons::window(cx, &env, &server, |env| {
        seed_gb_addons(env, &rows);
        mark_synced(env, &["textures"]);
    });
    let tab = support::addons::open_section(cx, &w, "textures");
    let first = shown(cx, &tab)[0];
    let card = ids::addon_gb_card("textures", GbId::new(first));
    support::scroll::assert_one_bar(
        cx,
        w.win,
        ids::page(Page::AddonStore),
        ids::page_scrollbar(Page::AddonStore),
        ids::ADDON_GRID,
        card,
    );
}
