use crate::support;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::WindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext};
use tf2tools_app::ids;
use tf2tools_app::pages::sound_store::model::Category;
use tf2tools_app::services::Tf2State;
use tf2tools_app::shell::route::Page;
use tf2tools_app::store_grid::SEARCH_DEBOUNCE;
use tf2tools_app::sync::SyncSummary;
use tf2tools_core::{GbId, StoreItemId, StoreKind, StoreSort};

const S: StoreKind = StoreKind::Sounds;

fn gb(id: u64) -> StoreItemId {
    StoreItemId::GameBanana(GbId::new(id))
}

fn seed(env: &support::Env) {
    support::seed_sounds(
        env,
        &[
            (1, "Ding", "hitsound", None),
            (2, "Boom", "killsound", None),
            (3, "Blip", "hitsound", None),
        ],
    );
}

#[gpui_kit::test]
fn the_page_lists_sound_cards_under_the_category_buttons(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, seed);
    for id in 1..=3 {
        assert!(
            support::present(cx, w.win, ids::store_card(S, &gb(id))),
            "card {id}"
        );
    }
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_COUNT).as_deref(),
        Some("3 of 3 sounds")
    );
    for slug in ["all", "hitsound", "killsound"] {
        assert!(
            support::present(cx, w.win, ids::store_category(slug)),
            "category {slug}"
        );
    }
    assert!(
        !support::present(cx, w.win, ids::SYNC_BANNER),
        "no banner without a sync"
    );
    assert_eq!(cx.update(|cx| w.page.read(cx).category()), Category::All);
}

// Search left and count right; 24 px below, the joined category group left and Sort at the
// right edge, every control 36 px tall.
#[gpui_kit::test]
fn the_search_row_sits_above_the_categories_and_sort(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, seed);
    let search = support::bounds_of(cx, w.win, ids::STORE_SEARCH).unwrap();
    let count = support::bounds_of(cx, w.win, ids::STORE_COUNT).unwrap();
    let all = support::bounds_of(cx, w.win, ids::store_category("all")).unwrap();
    let hit = support::bounds_of(cx, w.win, ids::store_category("hitsound")).unwrap();
    let kill = support::bounds_of(cx, w.win, ids::store_category("killsound")).unwrap();
    let label = support::bounds_of(cx, w.win, ids::STORE_SORT_LABEL).unwrap();
    let sort = support::bounds_of(cx, w.win, ids::STORE_SORT).unwrap();
    let favorites = support::bounds_of(cx, w.win, ids::store_favorites_filter(S)).unwrap();
    let one = gpui_kit::px(1.);
    assert_eq!(search.size.width, gpui_kit::px(288.));
    assert!(search.right() < count.left(), "{search:?} {count:?}");
    assert!((support::mid_y(search) - support::mid_y(count)).abs() <= one);
    assert_eq!(favorites.left() - search.right(), gpui_kit::px(8.));
    assert!((support::mid_y(search) - support::mid_y(favorites)).abs() <= one);
    // gap-6 between the rows; every control on the second row is 36 px tall.
    assert!(
        (sort.top() - search.bottom() - gpui_kit::px(24.)).abs() <= one,
        "{search:?} {sort:?}"
    );
    for b in [all, hit, kill, label] {
        assert!(
            (support::mid_y(b) - support::mid_y(sort)).abs() <= one,
            "{b:?} {sort:?}"
        );
    }
    for b in [all, hit, kill, sort] {
        assert_eq!(b.size.height, gpui_kit::px(36.), "{b:?}");
    }
    assert!(
        (hit.left() - all.right()).abs() <= one,
        "joined: {all:?} {hit:?}"
    );
    assert!(
        (kill.left() - hit.right()).abs() <= one,
        "joined: {hit:?} {kill:?}"
    );
    assert!(kill.right() < label.left(), "{kill:?} {label:?}");
    assert!(
        (sort.left() - label.right() - gpui_kit::px(8.)).abs() <= one,
        "{label:?} {sort:?}"
    );
    assert_eq!(sort.size.width, gpui_kit::px(144.));
    assert!(
        (sort.right() - count.right()).abs() <= one,
        "{sort:?} {count:?}"
    );
}

#[gpui_kit::test]
fn a_category_button_filters_the_grid(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, seed);
    support::click_id(cx, w.win, ids::store_category("killsound"));
    assert_eq!(
        cx.update(|cx| w.page.read(cx).category()),
        Category::Killsounds
    );
    support::wait_real(cx, "the filter", |cx| {
        cx.update(|cx| w.page.read(cx).grid().read(cx).shown() == Some(1))
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_COUNT).as_deref(),
        Some("1 of 3 sounds")
    );
    assert!(!support::present(cx, w.win, ids::store_card(S, &gb(1))));
    support::click_id(cx, w.win, ids::store_category("all"));
    support::wait_real(cx, "all again", |cx| {
        cx.update(|cx| w.page.read(cx).grid().read(cx).shown() == Some(3))
    });
}

#[gpui_kit::test]
fn the_banner_shows_while_sounds_sync(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (hub, runs) = support::fake_hub(cx);
    let w = support::sound_store_window(cx, &env, &server, seed);
    cx.update(|cx| hub.update(cx, |h, cx| h.start(S, false, cx)));
    let run = runs.recv_timeout(Duration::from_secs(5)).unwrap();
    run.report(120, 1000);
    support::next_repaint(cx);
    assert_eq!(
        support::label_of(cx, w.win, ids::SYNC_BANNER).as_deref(),
        Some("Syncing sounds from GameBanana... Not all items loaded yet.")
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::SYNC_BANNER_COUNT).as_deref(),
        Some("120 of 1000 checked")
    );
    // The source line leads, then the banner, then the search row.
    support::assert_banner_over_search(cx, w.win, ids::STORE_SEARCH);
    let source = support::bounds_of(cx, w.win, ids::SOUND_STORE_SOURCE).unwrap();
    let banner = support::bounds_of(cx, w.win, ids::SYNC_BANNER).unwrap();
    assert!(banner.top() > source.bottom(), "{banner:?} {source:?}");
    run.finish(Ok(SyncSummary::default()));
    support::wait_hub(cx, "the banner to go", |cx| {
        !support::present(cx, w.win, ids::SYNC_BANNER)
    });
}

// Before the first page the sync knows no total, and "0 of 0 checked" says nothing.
#[gpui_kit::test]
fn the_banner_shows_no_count_until_the_total_is_known(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (hub, runs) = support::fake_hub(cx);
    let w = support::sound_store_window(cx, &env, &server, seed);
    cx.update(|cx| hub.update(cx, |h, cx| h.start(S, false, cx)));
    let run = runs.recv_timeout(Duration::from_secs(5)).unwrap();
    support::next_repaint(cx);
    assert!(support::present(cx, w.win, ids::SYNC_BANNER));
    assert!(!support::present(cx, w.win, ids::SYNC_BANNER_COUNT));
    run.report(50, 1000);
    support::next_repaint(cx);
    assert_eq!(
        support::label_of(cx, w.win, ids::SYNC_BANNER_COUNT).as_deref(),
        Some("50 of 1000 checked")
    );
    run.finish(Ok(SyncSummary::default()));
}

#[gpui_kit::test]
fn the_sound_store_is_a_real_page_that_shows_the_player(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, Tf2State::Missing { saved: None });
    assert!(!Page::SoundStore.is_placeholder());
    assert!(Page::SoundStore.shows_player());
    support::click_id(cx, s.win, ids::nav(Page::SoundStore));
    assert!(
        cx.update(|cx| s.shell.read(cx).sound_store_page())
            .is_some()
    );
    assert!(support::present(cx, s.win, ids::page(Page::SoundStore)));
    support::click_id(cx, s.win, ids::nav(Page::Huds));
    assert!(
        cx.update(|cx| s.shell.read(cx).sound_store_page())
            .is_none()
    );
}

#[gpui_kit::test]
fn the_card_download_button_spans_the_card_as_v5(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, seed);
    support::assert_full_width_download(
        cx,
        w.win,
        ids::store_card(S, &gb(1)),
        ids::store_download(S, &gb(1)),
    );
}

// v5's card and detail show likes and views compacted; seed_sounds gives id 1250 1250 likes
// (1.3K) and 1,250,000 views (1.3M), so the two labels cannot be mistaken for each other.
#[gpui_kit::test]
fn the_sound_card_and_detail_show_likes_and_views(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, |env| {
        support::seed_sounds(env, &[(1250, "Ding", "hitsound", None)]);
    });
    let id = gb(1250);
    assert_eq!(
        support::label_of(cx, w.win, ids::store_likes(S, &id)).as_deref(),
        Some("1.3K")
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::store_views(S, &id)).as_deref(),
        Some("1.3M")
    );
    support::click_id(cx, w.win, ids::store_card_image(S, &id));
    support::wait_real(cx, "the detail counts", |cx| {
        support::present(cx, w.win, ids::STORE_DETAIL_LIKES)
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_DETAIL_LIKES).as_deref(),
        Some("1.3K")
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_DETAIL_VIEWS).as_deref(),
        Some("1.3M")
    );
}

// v5's sound detail reads "Added <date>" like the HUD Store's; seed_sounds dates id 1 at
// 1699999999, 22:13 UTC on Nov 14, 2023.
#[gpui_kit::test]
fn the_sound_detail_says_when_the_sound_was_added(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, |env| {
        support::seed_sounds(env, &[(1, "Ding", "hitsound", None)]);
    });
    support::click_id(cx, w.win, ids::store_card_image(S, &gb(1)));
    support::wait_real(cx, "the detail", |cx| {
        support::present(cx, w.win, ids::STORE_DETAIL_LIKES)
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_DETAIL_ADDED).as_deref(),
        Some("Added Nov 14, 2023")
    );
}

#[gpui_kit::test]
fn the_sound_card_badges_are_v5_s_21_px(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, seed);
    let card = support::bounds_of(cx, w.win, ids::store_card(S, &gb(1))).unwrap();
    let category = support::bounds_of(cx, w.win, ids::store_card_category(S, &gb(1))).unwrap();
    let tag = support::bounds_of(cx, w.win, ids::store_card_tag(S, &gb(1), 0)).unwrap();
    let button = support::bounds_of(cx, w.win, ids::store_download(S, &gb(1))).unwrap();
    assert_eq!(category.size.height, gpui_kit::px(21.));
    assert_eq!(tag.size.height, gpui_kit::px(21.));
    assert!(
        tag.bottom() + gpui_kit::px(8.) <= button.top(),
        "{tag:?} crowds {button:?}"
    );
    assert_eq!(
        card.bottom() - button.bottom(),
        gpui_kit::px(25.),
        "{button:?} in {card:?}"
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::store_card_tag(S, &gb(1), 0)).as_deref(),
        Some("Mood: Fun")
    );
}

// The sound card's 56 px header starts at its top edge, inside the 1 px border; the body under
// it is padded 24 px on every side.
#[gpui_kit::test]
fn the_sound_card_header_starts_at_its_top_edge(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, seed);
    let id = gb(1);
    let card = support::bounds_of(cx, w.win, ids::store_card(S, &id)).unwrap();
    let header = support::bounds_of(cx, w.win, ids::store_card_image(S, &id)).expect("the header");
    let name = support::bounds_of(cx, w.win, ids::store_card_name(S, &id)).expect("the name");
    let button = support::bounds_of(cx, w.win, ids::store_download(S, &id)).unwrap();
    assert_eq!(
        header.top() - card.top(),
        gpui_kit::px(1.),
        "{header:?} in {card:?}"
    );
    assert_eq!(header.size.height, gpui_kit::px(56.));
    assert_eq!(header.size.width, card.size.width - gpui_kit::px(2.));
    assert_eq!(
        name.top() - header.bottom(),
        gpui_kit::px(24.),
        "{name:?} under {header:?}"
    );
    assert_eq!(
        name.left() - card.left(),
        gpui_kit::px(25.),
        "{name:?} in {card:?}"
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::store_card_name(S, &id)).as_deref(),
        Some("Ding")
    );
    assert_eq!(
        card.bottom() - button.bottom(),
        gpui_kit::px(25.),
        "{button:?} in {card:?}"
    );
    assert_eq!(card.size.height, gpui_kit::px(350.), "{card:?}");
}

#[gpui_kit::test]
// v5's SoundStoreCard body: the header block and 14 px under it, gap-6 to the badges, which sit
// gap-1.5 apart, then mt-2 to the 16 px stats and pb-2 plus gap-6 to the button.
fn the_sound_card_spaces_its_sections_like_v5(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, seed);
    let id = gb(1);
    let name = support::bounds_of(cx, w.win, ids::store_card_name(S, &id)).unwrap();
    let category = support::bounds_of(cx, w.win, ids::store_card_category(S, &id)).unwrap();
    let tag = support::bounds_of(cx, w.win, ids::store_card_tag(S, &id, 0)).unwrap();
    let rows = support::bounds_of(cx, w.win, ids::store_card_tags(S, &id)).unwrap();
    let likes = support::bounds_of(cx, w.win, ids::store_likes(S, &id)).unwrap();
    let button = support::bounds_of(cx, w.win, ids::store_download(S, &id)).unwrap();
    assert_eq!(name.size.height, gpui_kit::px(24.), "{name:?}");
    assert_eq!(
        category.top() - name.top(),
        gpui_kit::px(82.),
        "{category:?} under {name:?}"
    );
    assert_eq!(
        tag.left() - category.right(),
        gpui_kit::px(6.),
        "{tag:?} beside {category:?}"
    );
    assert_eq!(
        likes.top() - category.bottom(),
        gpui_kit::px(8.),
        "{likes:?}"
    );
    assert_eq!(likes.size.height, gpui_kit::px(16.), "{likes:?}");
    assert!(rows.size.height <= gpui_kit::px(48.), "{rows:?}");
    assert!(
        likes.bottom() + gpui_kit::px(32.) <= button.top(),
        "{likes:?} crowds {button:?}"
    );
}

// v5's items-start: the play button's top meets the name's, not centred on name and author.
#[gpui_kit::test]
fn the_play_button_sits_at_the_top_of_the_name_row_like_v5(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let url = server.mount_preview(1, vec![1, 2, 3]);
    let w = support::sound_store_window(cx, &env, &server, |env| {
        support::seed_sounds(env, &[(1, "Ding", "hitsound", Some(url.as_str()))]);
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::store_card_name(S, &gb(1))).as_deref(),
        Some("Ding")
    );
    let name = support::bounds_of(cx, w.win, ids::store_card_name(S, &gb(1))).unwrap();
    let play = support::bounds_of(cx, w.win, ids::store_play(S, &gb(1))).unwrap();
    assert_eq!(play.size.height, gpui_kit::px(36.));
    assert_eq!(play.top(), name.top(), "{play:?} {name:?}");
}

fn category_pressed(
    cx: &mut TestAppContext,
    win: gpui_kit::AnyWindowHandle,
    slug: &str,
) -> Option<bool> {
    // The kit's button group reports a button's state as pressed (checked), not as selected.
    support::checked_of(cx, win, ids::store_category(slug))
}

// Each category is a button: Tab reaches it, and Enter or Space picks it.
#[gpui_kit::test]
fn the_category_buttons_take_tab_focus_and_enter_or_space(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, seed);
    support::tab_to(cx, w.win, ids::store_category("killsound"), 64);
    support::press(cx, w.win, "enter");
    assert_eq!(
        cx.update(|cx| w.page.read(cx).category()),
        Category::Killsounds
    );
    support::tab_to(cx, w.win, ids::store_category("all"), 64);
    support::press(cx, w.win, "space");
    assert_eq!(cx.update(|cx| w.page.read(cx).category()), Category::All);
}

// The categories are 36 px buttons in one group; the chosen one reads as pressed.
#[gpui_kit::test]
fn the_category_buttons_are_36_px_and_keep_their_selection(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, seed);
    for slug in ["all", "hitsound", "killsound"] {
        let button = support::bounds_of(cx, w.win, ids::store_category(slug)).expect(slug);
        assert_eq!(button.size.height, gpui_kit::px(36.), "{slug}");
    }
    assert_eq!(
        support::label_of(cx, w.win, ids::store_category("killsound")).as_deref(),
        Some("Killsounds")
    );
    assert_eq!(category_pressed(cx, w.win, "all"), Some(true));
    assert_eq!(category_pressed(cx, w.win, "killsound"), Some(false));
    support::click_id(cx, w.win, ids::store_category("killsound"));
    assert_eq!(category_pressed(cx, w.win, "killsound"), Some(true));
    assert_eq!(category_pressed(cx, w.win, "all"), Some(false));
    assert_eq!(
        cx.update(|cx| w.page.read(cx).category()),
        Category::Killsounds
    );
}

#[gpui_kit::test]
// v5's Sound Store starts its grid 24 px under the category and Sort row.
fn the_sound_grid_starts_24_px_under_the_filter_row_like_v5(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, seed);
    let sort = support::bounds_of(cx, w.win, ids::STORE_SORT).unwrap();
    let card = support::bounds_of(cx, w.win, ids::store_card(S, &gb(1))).unwrap();
    assert_eq!(
        card.top() - sort.bottom(),
        gpui_kit::px(24.),
        "{card:?} under {sort:?}"
    );
}

#[gpui_kit::test]
// The category and three long tags overflow v5's 2-row cap: the row box stops at two rows, the
// stats sit 8 px under it and nothing past the cap starts inside it.
fn the_sound_card_caps_its_badges_at_two_rows(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, |env| {
        seed(env);
        support::set_gb_tags(env, "store_sounds", 1, &support::LONG_TAGS);
    });
    let id = gb(1);
    let card = support::bounds_of(cx, w.win, ids::store_card(S, &id)).unwrap();
    let rows = support::bounds_of(cx, w.win, ids::store_card_tags(S, &id)).unwrap();
    let likes = support::bounds_of(cx, w.win, ids::store_likes(S, &id)).unwrap();
    let button = support::bounds_of(cx, w.win, ids::store_download(S, &id)).unwrap();
    assert_eq!(rows.size.height, gpui_kit::px(48.), "{rows:?}");
    for ix in 0..3 {
        let tag = support::bounds_of(cx, w.win, ids::store_card_tag(S, &id, ix)).unwrap();
        assert!(
            tag.bottom() <= rows.bottom() || tag.top() >= rows.bottom(),
            "{tag:?} half shown in {rows:?}"
        );
    }
    let last = support::bounds_of(cx, w.win, ids::store_card_tag(S, &id, 2)).unwrap();
    assert!(last.top() >= rows.bottom(), "{last:?} shows in {rows:?}");
    assert_eq!(
        likes.top() - rows.bottom(),
        gpui_kit::px(8.),
        "{likes:?} under {rows:?}"
    );
    assert_eq!(
        button.left() - card.left(),
        gpui_kit::px(25.),
        "{button:?} in {card:?}"
    );
    assert_eq!(card.size.height, gpui_kit::px(350.), "{card:?}");
}

#[gpui_kit::test]
fn the_banner_suffix_appears_when_rows_land_without_a_hub_tick(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (hub, runs) = support::fake_hub(cx);
    let w = support::sound_store_window(cx, &env, &server, |_| {});
    cx.update(|cx| hub.update(cx, |h, cx| h.start(S, false, cx)));
    let run = runs.recv_timeout(Duration::from_secs(5)).unwrap();
    run.report(1, 1000);
    support::next_repaint(cx);
    assert_eq!(
        support::label_of(cx, w.win, ids::SYNC_BANNER).as_deref(),
        Some("Syncing sounds from GameBanana...")
    );
    // Rows land through the grid's own re-query; the hub reports nothing new.
    seed(&env);
    let grid = cx.update(|cx| w.page.read(cx).grid().clone());
    cx.update(|cx| grid.update(cx, |g, cx| g.set_sort(StoreSort::Newest, cx)));
    support::wait_real(cx, "the rows", |cx| {
        cx.update(|cx| grid.read(cx).total() == Some(3))
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::SYNC_BANNER).as_deref(),
        Some("Syncing sounds from GameBanana... Not all items loaded yet.")
    );
    run.finish(Ok(SyncSummary::default()));
    support::wait_hub(cx, "the banner to go", |cx| {
        !support::present(cx, w.win, ids::SYNC_BANNER)
    });
}

#[gpui_kit::test]
fn the_page_redraws_when_its_grid_changes(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, seed);
    let grid = cx.update(|cx| w.page.read(cx).grid().clone());
    let redraws = Rc::new(Cell::new(0));
    let seen = Rc::clone(&redraws);
    let _sub = cx.update(|cx| cx.observe(&w.page, move |_, _| seen.set(seen.get() + 1)));
    cx.update(|cx| grid.update(cx, |_, cx| cx.notify()));
    cx.run_until_parked();
    assert!(
        redraws.get() > 0,
        "the banner reads the grid's rows, so a grid change must redraw the page"
    );
}

#[gpui_kit::test]
fn a_search_with_no_match_says_v5_s_hint_until_it_is_cleared(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, seed);
    let grid = cx.update(|cx| w.page.read(cx).grid().clone());
    cx.update(|cx| grid.update(cx, |g, cx| g.search_typed("zzzq".into(), cx)));
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    support::wait_real(cx, "the search", |cx| {
        cx.update(|cx| grid.read(cx).shown() == Some(0) && !grid.read(cx).is_loading())
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_COUNT).as_deref(),
        Some("0 of 3 sounds")
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_EMPTY).as_deref(),
        Some("No sounds match your filters")
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_EMPTY_HINT).as_deref(),
        Some("Try adjusting your search or filter criteria.")
    );
    assert!(support::present(cx, w.win, ids::STORE_EMPTY_ICON));

    cx.update(|cx| grid.update(cx, |g, cx| g.search_typed(String::new(), cx)));
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    support::wait_real(cx, "the cleared search", |cx| {
        cx.update(|cx| grid.read(cx).shown() == Some(3) && !grid.read(cx).is_loading())
    });
    assert!(support::present(cx, w.win, ids::store_card(S, &gb(1))));
    assert!(!support::present(cx, w.win, ids::STORE_EMPTY));
}

#[gpui_kit::test]
fn a_category_with_no_match_says_so(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, |env| {
        support::seed_sounds(env, &[(1, "Ding", "hitsound", None)])
    });
    support::click_id(cx, w.win, ids::store_category("killsound"));
    support::wait_real(cx, "the filter", |cx| {
        cx.update(|cx| {
            let grid = w.page.read(cx).grid().read(cx);
            grid.shown() == Some(0) && !grid.is_loading()
        })
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_EMPTY).as_deref(),
        Some("No sounds match your filters")
    );
}

// At the shell's content width in an 800 px window, the category group and Sort wrap instead of
// running past the header's right edge.
#[gpui_kit::test]
fn the_filter_row_wraps_inside_a_narrow_page(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, seed);
    cx.simulate_window_resize(
        w.win,
        gpui_kit::size(gpui_kit::px(544.), gpui_kit::px(600.)),
    );
    let header = support::bounds_of(cx, w.win, ids::STORE_HEADER).unwrap();
    let controls: [gpui_kit::ElementId; 8] = [
        ids::STORE_SEARCH.into(),
        ids::store_favorites_filter(S),
        ids::STORE_COUNT.into(),
        ids::store_category("all"),
        ids::store_category("hitsound"),
        ids::store_category("killsound"),
        ids::STORE_SORT_LABEL.into(),
        ids::STORE_SORT.into(),
    ];
    for id in controls {
        let b = support::bounds_of(cx, w.win, id.clone()).unwrap();
        assert!(
            b.left() >= header.left() && b.right() <= header.right(),
            "{id:?} {b:?} leaves {header:?}"
        );
    }
    let sort = support::bounds_of(cx, w.win, ids::STORE_SORT).unwrap();
    assert_eq!(sort.right(), header.right(), "{sort:?} {header:?}");
}

// At the shell's content width in an 800 px window, the banner's count stays inside the banner,
// beside its text, instead of running past the page's right padding.
#[gpui_kit::test]
fn the_banner_count_fits_a_narrow_page(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (hub, runs) = support::fake_hub(cx);
    let w = support::sound_store_window(cx, &env, &server, seed);
    let width = gpui_kit::px(544.);
    cx.simulate_window_resize(w.win, gpui_kit::size(width, gpui_kit::px(600.)));
    cx.update(|cx| hub.update(cx, |h, cx| h.start(S, false, cx)));
    let run = runs.recv_timeout(Duration::from_secs(5)).unwrap();
    run.report(3450, 3450);
    support::next_repaint(cx);
    let text = support::bounds_of(cx, w.win, ids::SYNC_BANNER).unwrap();
    let count = support::bounds_of(cx, w.win, ids::SYNC_BANNER_COUNT).unwrap();
    let edge = width - tf2tools_app::shell::CONTENT_PADDING;
    assert!(count.right() <= edge, "{count:?} past {edge:?}");
    assert!(text.right() <= count.left(), "{text:?} {count:?}");
    run.finish(Ok(SyncSummary::default()));
}

#[gpui_kit::test]
fn the_page_names_gamebanana_as_its_source(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, seed);
    assert_eq!(
        support::label_of(cx, w.win, ids::SOUND_STORE_SOURCE).as_deref(),
        Some("Hitsounds and killsounds from GameBanana.")
    );
}

#[gpui_kit::test]
fn a_sound_card_tag_filters_the_store_without_opening_the_detail(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, |env| {
        seed(env);
        support::set_gb_tags(env, "store_sounds", 2, &["Mood: Fun", "Loud"]);
    });
    support::click_id(cx, w.win, ids::store_card_tag(S, &gb(2), 1));
    let page = w.page.clone();
    support::wait_real(cx, "the tag filter", |cx| {
        cx.update(|cx| {
            let grid = page.read(cx).grid().read(cx);
            grid.tag() == Some("Loud") && grid.shown() == Some(1) && !grid.is_loading()
        })
    });
    assert!(!support::present(cx, w.win, ids::STORE_DETAIL));
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_COUNT).as_deref(),
        Some("1 of 3 sounds")
    );
}

#[gpui_kit::test]
fn a_sound_detail_tag_closes_the_detail_and_filters(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, |env| {
        seed(env);
        support::set_gb_tags(env, "store_sounds", 2, &["Mood: Fun", "Loud"]);
    });
    support::click_id(cx, w.win, ids::store_card_image(S, &gb(2)));
    support::wait_real(cx, "the detail's tags", |cx| {
        support::present(cx, w.win, ids::store_detail_tag("tags", 1))
    });
    support::click_id(cx, w.win, ids::store_detail_tag("tags", 1));
    let page = w.page.clone();
    support::wait_real(cx, "the tag filter", |cx| {
        cx.update(|cx| {
            let grid = page.read(cx).grid().read(cx);
            grid.tag() == Some("Loud") && grid.shown() == Some(1) && !grid.is_loading()
        })
    });
    let open = cx
        .update_window(w.win, |_, window, cx| window.has_active_dialog(cx))
        .unwrap();
    assert!(!open, "the detail stayed open");
}

#[gpui_kit::test]
fn the_sound_store_shows_the_tag_chip_after_search(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, seed);
    let grid = cx.update(|cx| w.page.read(cx).grid().clone());
    cx.update(|cx| grid.update(cx, |g, cx| g.set_tag(Some("Mood: Fun".into()), cx)));
    support::wait_real(cx, "the tag filter", |cx| {
        cx.update(|cx| grid.read(cx).shown() == Some(3) && !grid.read(cx).is_loading())
    });
    let chip = ids::store_tag_filter(S);
    assert!(support::present(cx, w.win, chip.clone()));
    let search = support::bounds_of(cx, w.win, ids::STORE_SEARCH).unwrap();
    let bounds = support::bounds_of(cx, w.win, chip).unwrap();
    assert!(
        bounds.left() >= search.right(),
        "{bounds:?} left of {search:?}"
    );
}

// A category that matches nothing offers the same "Clear filters" as the other stores' no-match
// cards; it puts the category back on All and the sounds back in the grid.
#[gpui_kit::test]
fn a_category_with_no_match_offers_clear_filters(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, |env| {
        support::seed_sounds(env, &[(1, "Ding", "hitsound", None)])
    });
    support::click_id(cx, w.win, ids::store_category("killsound"));
    support::wait_real(cx, "the filter", |cx| {
        cx.update(|cx| {
            let grid = w.page.read(cx).grid().read(cx);
            grid.shown() == Some(0) && !grid.is_loading()
        })
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::STORE_EMPTY_CLEAR).as_deref(),
        Some("Clear filters")
    );
    support::click_id(cx, w.win, ids::STORE_EMPTY_CLEAR);
    support::wait_real(cx, "the cleared filter", |cx| {
        cx.update(|cx| {
            let grid = w.page.read(cx).grid().read(cx);
            grid.shown() == Some(1) && !grid.is_loading()
        })
    });
    assert_eq!(cx.update(|cx| w.page.read(cx).category()), Category::All);
    assert_eq!(
        support::checked_of(cx, w.win, ids::store_category("all")),
        Some(true)
    );
    assert!(support::present(cx, w.win, ids::store_card(S, &gb(1))));
}

// The sound detail links to the item's GameBanana page, as the Crosshair Store's detail does.
#[gpui_kit::test]
fn the_sound_detail_links_to_its_gamebanana_page(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, |env| {
        seed(env);
        support::sql(env)
            .execute(
                "UPDATE store_sounds SET profile_url = 'https://gamebanana.com/sounds/2' WHERE gb_id = 2",
                (),
            )
            .unwrap();
    });
    support::click_id(cx, w.win, ids::store_card_image(S, &gb(2)));
    support::wait_real(cx, "the stats row", |cx| {
        support::present(cx, w.win, ids::STORE_DETAIL_LIKES)
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::store_detail_link("gamebanana")).as_deref(),
        Some("Open on GameBanana")
    );
}

#[gpui_kit::test]
fn escape_and_the_clear_button_empty_the_search(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, seed);
    let input = cx.update(|cx| w.page.read(cx).grid().read(cx).search_input().clone());
    support::assert_search_clears(cx, w.win, &input, ids::STORE_SEARCH_CLEAR);
}
