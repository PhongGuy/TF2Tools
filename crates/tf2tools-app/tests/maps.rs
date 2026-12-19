//! The Maps page: serveme.tf's list from a local fake, search and sort, and the download,
//! in-game and remove rules in the real shell.

use crate::support;
use crate::support::maps::{open_all, open_gamebanana, seed_many_maps};

use gpui_kit::{AppContext as _, Entity, TestAppContext, px};
use tf2tools_app::ids;
use tf2tools_app::pages::maps::model::MapSort;
use tf2tools_app::pages::maps::{MapListSource, MapsPage, MapsSource};
use tf2tools_app::services::Tf2State;
use tf2tools_app::shell::route::Page;
use tf2tools_app::store_grid::SEARCH_DEBOUNCE;
use tf2tools_core::{LogLevel, MapState, Tf2Install};

const LIST: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../tf2tools-core/tests/fixtures/store/serveme-maps.html"
));

fn found(env: &support::Env) -> Tf2State {
    std::fs::create_dir_all(env.game.join("tf/maps")).unwrap();
    Tf2State::Found(Tf2Install::from_path(&env.game).unwrap())
}

fn map_file(env: &support::Env, name: &str) -> std::path::PathBuf {
    env.game.join("tf/maps").join(format!("{name}.bsp"))
}

fn bsp() -> Vec<u8> {
    let mut body = b"VBSP".to_vec();
    body.resize(2048, 1);
    body
}

/// A list page of `n` never-played maps named `bulk_0000` up, in the fixture's row markup.
fn long_list(n: usize) -> String {
    (0..n)
        .map(|i| {
            format!(
                "<tr><td><span class=\"map-name-compact\" title=\"bulk_{i:04}\">bulk_{i:04}</span></td>\
                 <td colspan=\"3\">0</td>\
                 <td><a title=\"2048 bytes\" href=\"https://fastdl.serveme.tf/maps/bulk_{i:04}.bsp\">2 KB</a></td></tr>"
            )
        })
        .collect()
}

/// A shell whose store talks to `server`, which serves the fixture list, with the list
/// source installed as the app does at startup.
fn shell(
    cx: &mut TestAppContext,
    env: &support::Env,
    server: &support::StoreServer,
    state: Tf2State,
) -> support::ShellWindow {
    shell_listing(cx, env, server, state, LIST)
}

/// Like `shell`, with `list` as the list page the server serves.
fn shell_listing(
    cx: &mut TestAppContext,
    env: &support::Env,
    server: &support::StoreServer,
    state: Tf2State,
    list: &str,
) -> support::ShellWindow {
    cx.executor().allow_parking();
    server.mount_bytes("/serveme/maps", list.as_bytes().to_vec());
    let uri = server.uri();
    let endpoints = server
        .endpoints()
        .with_serveme(format!("{uri}/serveme"))
        .with_map_downloads(format!("{uri}/fastdl/maps"));
    let s = support::shell_window_tweaked(cx, env, state, |services| {
        *services = services.clone().with_endpoints(endpoints);
    });
    let store = s.services.store.clone();
    cx.update(|cx| MapListSource::install(cx, store));
    s
}

/// Opens Maps through the sidebar and waits for the fetched list to show.
fn open_maps(cx: &mut TestAppContext, s: &support::ShellWindow) -> Entity<MapsPage> {
    support::click_id(cx, s.win, ids::nav(Page::Maps));
    let page = cx
        .update(|cx| s.shell.read(cx).maps_page())
        .expect("a Maps page");
    support::wait_real(cx, "the map list", |cx| {
        cx.update(|cx| {
            let p = page.read(cx);
            p.is_loaded() && !p.is_syncing() && !p.shown_names().is_empty()
        })
    });
    // Maps opens on All; every test here is about the serveme.tf source.
    support::click_id(cx, s.win, ids::store_source_chip(Page::Maps, "serveme"));
    support::settle(cx, s.win);
    page
}

fn names(cx: &mut TestAppContext, page: &Entity<MapsPage>) -> Vec<String> {
    cx.update(|cx| page.read(cx).shown_names())
}

fn state(cx: &mut TestAppContext, page: &Entity<MapsPage>, name: &str) -> Option<MapState> {
    cx.update(|cx| page.read(cx).state_of(name))
}

#[gpui_kit::test]
fn maps_sits_under_the_makers_and_lists_serveme_maps(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let s = shell(cx, &env, &server, Tf2State::Missing { saved: None });
    let page = open_maps(cx, &s);
    let order: Vec<Page> = Page::ALL.to_vec();
    let maps_at = order.iter().position(|p| *p == Page::Maps).unwrap();
    assert_eq!(order[maps_at - 1], Page::HudMaker);
    assert_eq!(
        support::label_of(cx, s.win, ids::HEADER_TITLE).as_deref(),
        Some("Maps")
    );
    assert_eq!(
        names(cx, &page),
        [
            "123_okwtfisthis",
            "1Bathrooms",
            "1cp_afkd",
            "1cp_cage",
            "ze_gris_skial_5"
        ]
    );
    assert_eq!(
        support::label_of(cx, s.win, ids::MAPS_COUNT).as_deref(),
        Some("5 maps")
    );
    assert!(support::present(cx, s.win, ids::map_row("1cp_cage")));
    assert!(support::present(cx, s.win, ids::MAPS_NO_TF2));
    assert!(support::disabled_of(
        cx,
        s.win,
        ids::map_download("1cp_cage")
    ));
}

#[gpui_kit::test]
fn search_and_sort_reorder_the_list(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let s = shell(cx, &env, &server, Tf2State::Missing { saved: None });
    let page = open_maps(cx, &s);

    cx.update(|cx| page.update(cx, |p, cx| p.set_sort(MapSort::MostPlayed, cx)));
    assert_eq!(
        names(cx, &page),
        [
            "123_okwtfisthis",
            "1cp_cage",
            "ze_gris_skial_5",
            "1Bathrooms",
            "1cp_afkd"
        ]
    );

    let input = cx.update(|cx| page.read(cx).search_input().clone());
    cx.update_window(s.win, |_, window, cx| {
        input.update(cx, |st, cx| st.set_value("1CP", window, cx))
    })
    .unwrap();
    support::settle(cx, s.win);
    assert_eq!(names(cx, &page), ["1cp_cage", "1cp_afkd"]);
    assert_eq!(
        support::label_of(cx, s.win, ids::MAPS_COUNT).as_deref(),
        Some("2 of 5 maps")
    );
}

#[gpui_kit::test]
fn download_then_remove_a_map(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_bytes("/fastdl/maps/1cp_cage.bsp", bsp());
    let s = shell(cx, &env, &server, found(&env));
    let page = open_maps(cx, &s);

    support::click_id(cx, s.win, ids::map_download("1cp_cage"));
    support::wait_real(cx, "the download", |cx| {
        cx.update(|cx| page.read(cx).state_of("1cp_cage")) == Some(MapState::Downloaded)
    });
    support::settle(cx, s.win);
    assert_eq!(std::fs::read(map_file(&env, "1cp_cage")).unwrap(), bsp());
    assert_eq!(
        support::label_of(cx, s.win, ids::map_state("1cp_cage")).as_deref(),
        Some("In TF2")
    );

    support::click_id(cx, s.win, ids::map_remove("1cp_cage"));
    support::click_id(cx, s.win, ids::CONFIRM_OK);
    support::wait_real(cx, "the removal", |cx| {
        cx.update(|cx| page.read(cx).state_of("1cp_cage")) == Some(MapState::Available)
    });
    assert!(!map_file(&env, "1cp_cage").exists());
    let downloaded = support::log_row(cx, "maps", "download");
    let removed = support::log_row(cx, "maps", "remove");
    assert_eq!(
        (downloaded.level(), downloaded.message()),
        (LogLevel::Info, "Map downloaded: 1cp_cage")
    );
    assert_eq!(
        (removed.level(), removed.message()),
        (LogLevel::Info, "Map removed: 1cp_cage")
    );
}

#[gpui_kit::test]
fn a_failed_download_is_kept_in_the_activity_log(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let s = shell(cx, &env, &server, found(&env));
    let _page = open_maps(cx, &s);
    support::click_id(cx, s.win, ids::map_download("1cp_cage"));
    let row = support::log_row(cx, "maps", "download");
    assert_eq!(
        (row.level(), row.message()),
        (LogLevel::Error, "Download failed: 1cp_cage")
    );
    assert!(row.details().is_some_and(|d| !d.is_empty()));
}

#[gpui_kit::test]
fn a_map_the_game_already_has_shows_already_in_tf2_without_actions(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let game = found(&env);
    std::fs::write(map_file(&env, "1cp_afkd"), b"VBSP mine").unwrap();
    let s = shell(cx, &env, &server, game);
    let page = open_maps(cx, &s);
    assert_eq!(state(cx, &page, "1cp_afkd"), Some(MapState::InGame));
    assert_eq!(
        support::label_of(cx, s.win, ids::map_state("1cp_afkd")).as_deref(),
        Some("Already in TF2")
    );
    // The longer wording still sits on one line inside the row's action column.
    let label = support::bounds_of(cx, s.win, ids::map_state("1cp_afkd")).unwrap();
    let row = support::bounds_of(cx, s.win, ids::map_row("1cp_afkd")).unwrap();
    assert!(label.size.height < gpui_kit::px(24.), "{label:?}");
    assert!(label.size.width < gpui_kit::px(140.), "{label:?}");
    assert!(label.right() <= row.right(), "{label:?} {row:?}");
    {
        use gpui_kit::AppContext as _;
        use gpui_kit::test::TestWindowExt as _;
        cx.update_window(s.win, |_, w, cx| w.hover(ids::map_state("1cp_afkd"), cx))
            .unwrap();
    }
    support::settle(cx, s.win);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(800));
    support::settle(cx, s.win);
    assert_eq!(
        support::label_of(cx, s.win, ids::MAPS_STATE_TIP).as_deref(),
        Some("TF2 already has this map. TF2Tools did not add it and will not remove it.")
    );
    assert!(!support::present(cx, s.win, ids::map_download("1cp_afkd")));
    assert!(!support::present(cx, s.win, ids::map_remove("1cp_afkd")));
    assert_eq!(
        std::fs::read(map_file(&env, "1cp_afkd")).unwrap(),
        b"VBSP mine"
    );
}

#[gpui_kit::test]
fn without_a_list_source_the_page_never_fetches(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, Tf2State::Missing { saved: None });
    support::click_id(cx, s.win, ids::nav(Page::Maps));
    let page = cx.update(|cx| s.shell.read(cx).maps_page()).unwrap();
    support::wait_real(cx, "the cached list", |cx| {
        cx.update(|cx| page.read(cx).is_loaded())
    });
    support::click_id(cx, s.win, ids::store_source_chip(Page::Maps, "serveme"));
    support::settle(cx, s.win);
    assert!(!cx.update(|cx| page.read(cx).is_syncing()));
    assert!(support::present(cx, s.win, ids::MAPS_EMPTY));
}

#[gpui_kit::test]
fn the_sort_rows_carry_ids_and_pick_the_sort(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let s = shell(cx, &env, &server, found(&env));
    let page = open_maps(cx, &s);
    support::click_id(cx, s.win, ids::MAPS_SORT);
    support::click_id(cx, s.win, ids::select_option(ids::MAPS_SORT, "Most played"));
    assert_eq!(cx.update(|cx| page.read(cx).sort()), MapSort::MostPlayed);
}

#[gpui_kit::test]
fn escape_and_the_clear_button_empty_the_search(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let s = shell(cx, &env, &server, Tf2State::Missing { saved: None });
    let page = open_maps(cx, &s);
    let input = cx.update(|cx| page.read(cx).search_input().clone());
    support::assert_search_clears(cx, s.win, &input, ids::MAPS_SEARCH_CLEAR);
}

#[gpui_kit::test]
fn at_1280x800_the_serveme_tab_scrolls_as_one_with_one_bar(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let missing = Tf2State::Missing { saved: None };
    let s = shell_listing(cx, &env, &server, missing, &long_list(200));
    cx.simulate_window_resize(s.win, gpui_kit::size(px(1280.), px(800.)));
    open_maps(cx, &s);
    support::scroll::assert_one_bar(
        cx,
        s.win,
        ids::page(Page::Maps),
        ids::page_scrollbar(Page::Maps),
        ids::MAPS_LIST,
        ids::map_row("bulk_0000"),
    );
    assert!(!support::present(cx, s.win, "maps-list-scrollbar"));
}

// A shell at 1280x800 on the serveme.tf source with `n` listed maps.
fn long_shell(cx: &mut TestAppContext, n: usize) -> (support::ShellWindow, Entity<MapsPage>) {
    let env = support::env();
    let server = support::StoreServer::start();
    let missing = Tf2State::Missing { saved: None };
    let s = shell_listing(cx, &env, &server, missing, &long_list(n));
    cx.simulate_window_resize(s.win, gpui_kit::size(px(1280.), px(800.)));
    let page = open_maps(cx, &s);
    (s, page)
}

// Scrolls the page so the serveme.tf rows start at item `ix`.
pub fn scroll_to_item(
    cx: &mut TestAppContext,
    s: &support::ShellWindow,
    page: &Entity<MapsPage>,
    ix: usize,
) {
    cx.update(|cx| {
        let grid = page.read(cx).serveme_grid();
        // Row 0 is the column titles, so item `ix` is row `ix + 1`.
        grid.set_scrolled_past_top(grid.row_top(ix + 1).expect("a laid-out row"));
    });
    support::settle(cx, s.win);
}

pub fn past_top(cx: &mut TestAppContext, page: &Entity<MapsPage>) -> gpui_kit::Pixels {
    cx.update(|cx| page.read(cx).serveme_grid().scrolled_past_top())
}

#[gpui_kit::test]
fn only_the_serveme_rows_on_screen_are_built(cx: &mut TestAppContext) {
    let (s, page) = long_shell(cx, 3000);
    let drawn = |cx: &mut TestAppContext| {
        cx.update(|cx| page.read(cx).serveme_grid().drawn_rows())
            .expect("drawn rows")
    };
    // An 800 px window holds at most 800 / 44 rows; the grid adds one of overscan each side.
    let (low, high) = drawn(cx);
    assert!(high - low <= 800 / 44 + 4, "{low}..={high}");
    assert!(support::present(cx, s.win, ids::map_row("bulk_0000")));
    assert!(!support::present(cx, s.win, ids::map_row("bulk_1500")));

    scroll_to_item(cx, &s, &page, 1500);
    let (low, high) = drawn(cx);
    assert!(high - low <= 800 / 44 + 4, "{low}..={high}");
    assert!(support::present(cx, s.win, ids::map_row("bulk_1500")));
    assert!(!support::present(cx, s.win, ids::map_row("bulk_0000")));
}

#[gpui_kit::test]
fn a_search_or_sort_returns_the_serveme_rows_to_their_top(cx: &mut TestAppContext) {
    let (s, page) = long_shell(cx, 600);
    scroll_to_item(cx, &s, &page, 300);
    assert!(past_top(cx, &page) > px(0.));
    let input = cx.update(|cx| page.read(cx).search_input().clone());
    cx.update_window(s.win, |_, window, cx| {
        input.update(cx, |st, cx| st.set_value("bulk_05", window, cx))
    })
    .unwrap();
    support::settle(cx, s.win);
    assert_eq!(names(cx, &page).len(), 100);
    assert_eq!(past_top(cx, &page), px(0.));

    scroll_to_item(cx, &s, &page, 50);
    assert!(past_top(cx, &page) > px(0.));
    cx.update(|cx| page.update(cx, |p, cx| p.set_sort(MapSort::MostPlayed, cx)));
    support::settle(cx, s.win);
    assert_eq!(past_top(cx, &page), px(0.));
}

#[gpui_kit::test]
fn the_serveme_rows_keep_their_place_across_a_source_round_trip(cx: &mut TestAppContext) {
    let (s, page) = long_shell(cx, 600);
    scroll_to_item(cx, &s, &page, 300);
    let before = past_top(cx, &page);
    assert!(before > px(0.));

    // The chips have scrolled out of view with the page, so the source is switched directly.
    let show = |cx: &mut TestAppContext, source: MapsSource| {
        cx.update_window(s.win, |_, window, cx| {
            page.update(cx, |p, cx| p.select_source(source, window, cx))
        })
        .unwrap();
        support::settle(cx, s.win);
    };
    show(cx, MapsSource::All);
    let all = cx.update(|cx| {
        let page = page.read(cx);
        page.all().expect("All").grid().scrolled_past_top()
    });
    assert_eq!(all, px(0.), "All opens at its own place, the top");

    show(cx, MapsSource::Serveme);
    assert_eq!(past_top(cx, &page), before);
    assert!(support::present(cx, s.win, ids::map_row("bulk_0300")));
}

// `long_shell` with enough synced GameBanana maps that their cards scroll past the grid's top.
pub fn long_shell_with_cards(
    cx: &mut TestAppContext,
    n: usize,
) -> (support::ShellWindow, Entity<MapsPage>) {
    let env = support::env();
    let server = support::StoreServer::start();
    let missing = Tf2State::Missing { saved: None };
    let s = shell_listing(cx, &env, &server, missing, &long_list(n));
    seed_many_maps(&env, 127);
    cx.simulate_window_resize(s.win, gpui_kit::size(px(1280.), px(800.)));
    let page = open_maps(cx, &s);
    (s, page)
}

// Switches the source directly, since the chips scroll out of view with the page.
pub fn show(
    cx: &mut TestAppContext,
    s: &support::ShellWindow,
    page: &Entity<MapsPage>,
    source: MapsSource,
) {
    cx.update_window(s.win, |_, window, cx| {
        page.update(cx, |p, cx| p.select_source(source, window, cx))
    })
    .unwrap();
    support::settle(cx, s.win);
}

#[gpui_kit::test]
fn a_gamebanana_search_landing_while_serveme_shows_leaves_the_page_in_place(
    cx: &mut TestAppContext,
) {
    let (s, page) = long_shell_with_cards(cx, 600);
    let tab = open_gamebanana(cx, &s, &page);
    cx.update(|cx| tab.read(cx).grid().set_scrolled_past_top(px(600.)));
    support::settle(cx, s.win);
    assert!(cx.update(|cx| tab.read(cx).grid().scrolled_past_top()) > px(0.));

    show(cx, &s, &page, MapsSource::Serveme);
    scroll_to_item(cx, &s, &page, 300);
    let before = past_top(cx, &page);
    assert!(before > px(0.));

    // The debounced search lands with its tab hidden behind serveme.tf.
    cx.update(|cx| tab.update(cx, |t, cx| t.search_typed("zz".into(), cx)));
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    support::wait_real(cx, "the hidden search", |cx| {
        cx.update(|cx| tab.read(cx).search() == "zz")
    });
    support::settle(cx, s.win);
    assert_eq!(
        past_top(cx, &page),
        before,
        "a hidden GameBanana search moved serveme.tf's rows"
    );
    assert!(support::present(cx, s.win, ids::map_row("bulk_0300")));

    show(cx, &s, &page, MapsSource::GameBanana);
    assert_eq!(
        cx.update(|cx| tab.read(cx).grid().scrolled_past_top()),
        px(0.),
        "the new query starts at its top"
    );
}

#[gpui_kit::test]
fn a_gamebanana_change_inside_all_while_serveme_shows_leaves_the_page_in_place(
    cx: &mut TestAppContext,
) {
    let (s, page) = long_shell_with_cards(cx, 600);
    let tab = open_all(cx, &s, &page);
    // The last row sits in All's GameBanana section, under the serveme.tf rows.
    cx.update(|cx| {
        let grid = page.read(cx).all().expect("All").grid();
        let last = grid.rows().len() - 1;
        grid.set_scrolled_past_top(grid.row_top(last).expect("a laid-out row"));
    });
    support::settle(cx, s.win);

    show(cx, &s, &page, MapsSource::Serveme);
    scroll_to_item(cx, &s, &page, 300);
    let before = past_top(cx, &page);
    assert!(before > px(0.));

    cx.update(|cx| tab.update(cx, |t, cx| t.search_typed("zz".into(), cx)));
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    support::wait_real(cx, "All's hidden search", |cx| {
        cx.update(|cx| tab.read(cx).search() == "zz")
    });
    support::settle(cx, s.win);
    assert_eq!(
        past_top(cx, &page),
        before,
        "a change inside hidden All moved serveme.tf's rows"
    );
    assert!(support::present(cx, s.win, ids::map_row("bulk_0300")));
}

#[gpui_kit::test]
fn a_serveme_sort_while_gamebanana_shows_leaves_the_page_in_place(cx: &mut TestAppContext) {
    let (s, page) = long_shell_with_cards(cx, 600);
    scroll_to_item(cx, &s, &page, 300);
    assert!(past_top(cx, &page) > px(0.));

    show(cx, &s, &page, MapsSource::GameBanana);
    let tab = cx
        .update(|cx| page.read(cx).gamebanana())
        .expect("the tab is built on first show");
    support::wait_real(cx, "the first map page", |cx| {
        cx.update(|cx| tab.read(cx).is_loaded())
    });
    support::settle(cx, s.win);
    cx.update(|cx| tab.read(cx).grid().set_scrolled_past_top(px(600.)));
    support::settle(cx, s.win);
    let before = cx.update(|cx| tab.read(cx).grid().scrolled_past_top());
    assert!(before > px(0.));

    cx.update(|cx| page.update(cx, |p, cx| p.set_sort(MapSort::MostPlayed, cx)));
    support::settle(cx, s.win);
    assert_eq!(
        cx.update(|cx| tab.read(cx).grid().scrolled_past_top()),
        before,
        "a hidden serveme.tf sort moved GameBanana's cards"
    );

    show(cx, &s, &page, MapsSource::Serveme);
    assert_eq!(
        past_top(cx, &page),
        px(0.),
        "the new sort starts at its top"
    );
}

// With room, serveme.tf's search, count, Sort and Refresh share one row, Refresh at its right
// edge; there are no filters, so no second row.
#[gpui_kit::test]
fn the_serveme_toolbar_is_one_row(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let s = shell(cx, &env, &server, Tf2State::Missing { saved: None });
    open_maps(cx, &s);
    let at =
        |cx: &mut TestAppContext, id: &'static str| support::bounds_of(cx, s.win, id).expect(id);
    let header = at(cx, ids::STORE_HEADER);
    let search = at(cx, ids::MAPS_SEARCH);
    let (count, sort, refresh) = (
        at(cx, ids::MAPS_COUNT),
        at(cx, ids::MAPS_SORT),
        at(cx, ids::MAPS_REFRESH),
    );
    for b in [count, sort, refresh] {
        assert!(
            (support::mid_y(b) - support::mid_y(search)).abs() <= px(1.),
            "{b:?} off the search row {search:?}"
        );
    }
    assert_eq!(search.left(), header.left());
    assert!(search.right() < count.left() && count.right() < sort.left());
    assert!(sort.right() < refresh.left());
    assert_eq!(refresh.right(), header.right(), "{refresh:?} {header:?}");
    assert!(!support::present(cx, s.win, ids::STORE_HEADER_FILTERS));
}

// At 800x600 this pins containment only: every control stays inside the header and the search
// box keeps its 160 px minimum. It does not pin how many rows the toolbar takes.
#[gpui_kit::test]
fn at_800_by_600_the_serveme_toolbar_stays_inside_the_page(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let s = shell(cx, &env, &server, Tf2State::Missing { saved: None });
    cx.simulate_window_resize(s.win, gpui_kit::size(px(800.), px(600.)));
    open_maps(cx, &s);
    let header = support::bounds_of(cx, s.win, ids::STORE_HEADER).unwrap();
    for id in [
        ids::MAPS_SEARCH,
        ids::MAPS_COUNT,
        ids::MAPS_SORT,
        ids::MAPS_REFRESH,
    ] {
        let b = support::bounds_of(cx, s.win, id).expect(id);
        assert!(
            b.left() >= header.left() && b.right() <= header.right(),
            "{id} {b:?} leaves {header:?}"
        );
    }
    let search = support::bounds_of(cx, s.win, ids::MAPS_SEARCH).unwrap();
    assert!(search.size.width >= px(160.), "{search:?}");
}
