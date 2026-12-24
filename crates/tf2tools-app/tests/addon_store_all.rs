//! The Add-on Store's All view: mastercomfig then every GameBanana section, one search.

use crate::support;
use crate::support::addons::{fake_addons_sync, mark_synced, seed_gb_addons};

use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, Styled as _, TestAppContext, TextOverflow, div,
};
use tf2tools_app::i18n::Phrase;
use tf2tools_app::ids;
use tf2tools_app::pages::addon_store::all_view::AllView;
use tf2tools_app::pages::addon_store::mastercomfig_tab::MastercomfigTab;
use tf2tools_app::shell::route::Page;
use tf2tools_app::store_grid::SEARCH_DEBOUNCE;
use tf2tools_app::sync_messages::SyncFailure;
use tf2tools_app::widgets::clamp_lines;
use tf2tools_app::widgets::sectioned_grid::SectionRow;
use tf2tools_core::{AddonSection, SyncPart};

const STORE: Page = Page::AddonStore;
const FLAT: &str = "mastercomfig-addon-flat-mouse.vpk";
const LOW: &str = "mastercomfig-addon-low-memory.vpk";

fn open(
    cx: &mut TestAppContext,
    env: &support::Env,
    server: &support::StoreServer,
    seed: impl FnOnce(&support::Env),
) -> (AnyWindowHandle, Entity<AllView>) {
    let uri = server.uri();
    let (win, page) = support::addons::addons_window(
        cx,
        env,
        server,
        move |env| {
            support::seed_addons(env, &uri, &[(FLAT, "Alpha", "v1"), (LOW, "Bravo", "v1")]);
            seed(env);
        },
        |w, cx| {
            support::TestPage::around(
                w,
                cx,
                |w, cx| {
                    let mc = cx.new(|cx| MastercomfigTab::new(w, cx));
                    AllView::new(mc, w, cx)
                },
                AllView::set_page,
            )
        },
    );
    let view = cx.update(|cx| page.read(cx).child.clone());
    support::wait_real(cx, "both sections", |cx| {
        cx.update(|cx| {
            let v = view.read(cx);
            v.mastercomfig().read(cx).is_loaded() && v.gamebanana().read(cx).is_loaded()
        })
    });
    support::settle(cx, win);
    (win, view)
}

/// Scrolls the page so row `row` of All's grid sits at the viewport top, then settles.
fn to_row(cx: &mut TestAppContext, win: AnyWindowHandle, view: &Entity<AllView>, row: usize) {
    cx.update(|cx| {
        let grid = view.read(cx).grid();
        grid.set_scrolled_past_top(grid.row_top(row).unwrap());
    });
    support::settle(cx, win);
}

fn count(cx: &mut TestAppContext, win: AnyWindowHandle, key: &str) -> Option<String> {
    support::label_of(cx, win, ids::store_section_count(STORE, key))
}

fn search(cx: &mut TestAppContext, view: &Entity<AllView>, text: &str) {
    cx.update(|cx| view.update(cx, |v, cx| v.set_search(text.into(), cx)));
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    cx.run_until_parked();
}

#[gpui_kit::test]
fn all_shows_mastercomfig_then_gamebanana_with_counts(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, view) = open(cx, &env, &server, |env| {
        seed_gb_addons(
            env,
            &[
                (1, "skins", None, 1),
                (2, "effects", None, 1),
                (3, "guis", None, 2),
            ],
        );
        mark_synced(env, &["skins", "effects", "guis", "textures", "gamefiles"]);
    });
    assert_eq!(
        support::label_of(cx, win, ids::store_section(STORE, "mastercomfig")).as_deref(),
        Some("mastercomfig")
    );
    assert_eq!(
        support::label_of(cx, win, ids::store_section(STORE, "gamebanana")).as_deref(),
        Some("GameBanana")
    );
    assert_eq!(count(cx, win, "mastercomfig").as_deref(), Some("2"));
    assert_eq!(count(cx, win, "gamebanana").as_deref(), Some("3"));
    let rows = cx.update(|cx| view.read(cx).grid().rows().to_vec());
    assert_eq!(rows.first(), Some(&SectionRow::Header { section: 0 }));
    assert!(rows.contains(&SectionRow::Header { section: 1 }));
}

#[gpui_kit::test]
fn the_gamebanana_header_stays_the_name_while_sections_are_missing(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, _view) = open(cx, &env, &server, |env| {
        seed_gb_addons(env, &[(1, "textures", None, 1)]);
        mark_synced(env, &["textures", "gamefiles", "effects"]);
    });
    assert_eq!(
        support::label_of(cx, win, ids::store_section(STORE, "gamebanana")).as_deref(),
        Some("GameBanana")
    );
}

#[gpui_kit::test]
fn one_search_narrows_both_sections(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, view) = open(cx, &env, &server, |env| {
        seed_gb_addons(env, &[(1, "skins", None, 1), (2, "skins", None, 2)]);
        support::addons::sql(
            env,
            "UPDATE store_gb_addons SET name = 'Bravo Skin' WHERE gb_id = 2",
        );
        mark_synced(env, &["skins"]);
    });
    search(cx, &view, "bravo");
    support::wait_real(cx, "both narrowed", |cx| {
        count(cx, win, "mastercomfig").as_deref() == Some("1")
            && count(cx, win, "gamebanana").as_deref() == Some("1")
    });
    search(cx, &view, "zzz");
    support::wait_real(cx, "both empty", |cx| {
        support::present(cx, win, ids::store_section_empty(STORE, "mastercomfig"))
            && support::present(cx, win, ids::store_section_empty(STORE, "gamebanana"))
    });
}

#[gpui_kit::test]
fn a_catalogue_never_loaded_offers_to_load_it_beside_the_mastercomfig_add_ons(
    cx: &mut TestAppContext,
) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (sync, runs) = fake_addons_sync(cx);
    let (win, _view) = open(cx, &env, &server, |_| {});
    assert_eq!(count(cx, win, "mastercomfig").as_deref(), Some("2"));
    assert_eq!(
        support::label_of(cx, win, ids::store_section_empty(STORE, "gamebanana")).as_deref(),
        Some("This list hasn't been loaded yet.")
    );
    assert_eq!(
        support::label_of(cx, win, ids::store_section_retry(STORE, "gamebanana")).as_deref(),
        Some("Load now")
    );
    support::click_id(cx, win, ids::store_section_retry(STORE, "gamebanana"));
    cx.run_until_parked();
    assert!(
        !runs
            .try_recv()
            .expect("Load now starts the add-ons sync")
            .force
    );
    assert!(cx.update(|cx| sync.read(cx).is_running()));
}

#[gpui_kit::test]
fn the_sync_banner_names_the_section_its_count_belongs_to(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (_sync, runs) = fake_addons_sync(cx);
    let (win, _view) = open(cx, &env, &server, |_| {});
    support::click_id(cx, win, ids::store_section_retry(STORE, "gamebanana"));
    cx.run_until_parked();
    let run = runs.try_recv().expect("Retry starts the add-ons sync");
    let textures = AddonSection::by_key("textures").unwrap();
    run.report_part(250, 296, SyncPart::new(textures, 1, 5));
    support::next_repaint(cx);
    support::settle(cx, win);
    assert_eq!(
        support::label_of(cx, win, ids::SYNC_BANNER).as_deref(),
        Some("Updating the add-on list from GameBanana: Textures, section 1 of 5...")
    );
    assert_eq!(
        support::label_of(cx, win, ids::SYNC_BANNER_COUNT).as_deref(),
        Some("250 of 296 checked")
    );
    support::assert_banner_over_search(cx, win, ids::STORE_SEARCH);
}

#[gpui_kit::test]
fn scrolling_to_the_end_pages_gamebanana(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let rows: Vec<(i64, &str, Option<u32>, i64)> =
        (1..=130).map(|id| (id, "textures", None, id)).collect();
    let (win, view) = open(cx, &env, &server, move |env| {
        seed_gb_addons(env, &rows);
        mark_synced(env, &["textures"]);
    });
    let len =
        |cx: &mut TestAppContext| cx.update(|cx| view.read(cx).gamebanana().read(cx).cards().len());
    assert_eq!(len(cx), 60);
    for page in [120, 130] {
        let rows = cx.update(|cx| view.read(cx).grid().rows().len());
        to_row(cx, win, &view, rows - 1);
        support::wait_real(cx, "the next page", |cx| len(cx) == page);
    }
    assert!(cx.update(|cx| view.read(cx).gamebanana().read(cx).is_end()));
}

#[gpui_kit::test]
fn retry_shows_the_sync_running_then_why_it_failed(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (sync, runs) = fake_addons_sync(cx);
    let (win, _view) = open(cx, &env, &server, |_| {});
    let empty = ids::store_section_empty(STORE, "gamebanana");
    let retry = ids::store_section_retry(STORE, "gamebanana");

    support::click_id(cx, win, retry.clone());
    cx.run_until_parked();
    let run = runs.try_recv().expect("Retry starts the add-ons sync");
    assert_eq!(
        support::label_of(cx, win, empty.clone()).as_deref(),
        Some("Updating the add-on list...")
    );
    assert!(
        !support::present(cx, win, retry.clone()),
        "no Retry while it runs"
    );

    run.finish(Err(SyncFailure::new(
        Phrase::new(|| "GameBanana did not answer".into()),
        "connection refused",
    )));
    support::wait_hub(cx, "the failure in the section", |cx| {
        support::label_of(cx, win, empty.clone()).as_deref() == Some("GameBanana did not answer")
    });

    support::click_id(cx, win, retry);
    cx.run_until_parked();
    runs.try_recv()
        .expect("Retry after a failure starts another run");
    assert!(cx.update(|cx| sync.read(cx).is_running()));
}

// A clamp alone leaves the last line unwrapped and cut mid-word at the card edge; the shared
// clamp ends it with an ellipsis instead, as the mastercomfig descriptions in All need.
#[test]
fn clamped_text_ends_with_an_ellipsis() {
    let mut clamped = clamp_lines(div(), 2);
    let text = clamped.text_style().clone();
    assert_eq!(text.line_clamp, Some(2));
    assert!(
        matches!(text.text_overflow, Some(TextOverflow::Truncate(ref affix)) if affix.as_ref() == "…"),
        "{:?}",
        text.text_overflow
    );
}

fn section_keys(cx: &mut TestAppContext, view: &Entity<AllView>) -> Vec<String> {
    cx.update(|cx| {
        let sections = view.read(cx).grid().sections();
        sections.iter().map(|s| s.key.to_string()).collect()
    })
}

fn gb_ids(cx: &mut TestAppContext, view: &Entity<AllView>) -> Vec<u64> {
    cx.update(|cx| {
        let tab = view.read(cx).gamebanana().read(cx);
        tab.cards().iter().map(|c| c.card.id.get()).collect()
    })
}

// All's Favorites toggle sits right of the search, lists only the starred add-ons of each
// source, and works with the search: a source the two leave empty loses its section.
#[gpui_kit::test]
fn favorites_narrows_each_section_and_hides_an_empty_one(cx: &mut TestAppContext) {
    use tf2tools_app::favorites::Favorites;
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, view) = open(cx, &env, &server, |env| {
        seed_gb_addons(env, &[(1, "skins", None, 1), (2, "skins", None, 2)]);
        mark_synced(env, &["skins", "effects", "guis", "textures", "gamefiles"]);
        crate::store_favorites::star_row(env, "addons", "addon", LOW, "Bravo");
        support::addons::sql(
            env,
            "INSERT INTO store_favorites (kind, source, item_key, name, section, added_at)
             VALUES ('addons', 'gb', '2', 'Addon 2', 'skins', 1)",
        );
    });
    support::wait_real(cx, "the favorites", |cx| {
        cx.update(|cx| Favorites::global(cx).is_some_and(|f| f.read(cx).is_loaded()))
    });
    let toggle = ids::store_all_favorites(STORE);
    let search_box = support::bounds_of(cx, win, ids::STORE_SEARCH).unwrap();
    let button = support::bounds_of(cx, win, toggle.clone()).expect("the Favorites toggle");
    assert_eq!(button.left() - search_box.right(), gpui_kit::px(8.));
    assert_eq!(button.center().y, search_box.center().y);

    support::click_id(cx, win, toggle.clone());
    assert!(cx.update(|cx| view.read(cx).favorites_only()));
    support::wait_real(cx, "both sections narrowed", |cx| {
        count(cx, win, "mastercomfig").as_deref() == Some("1")
            && count(cx, win, "gamebanana").as_deref() == Some("1")
    });
    assert_eq!(gb_ids(cx, &view), [2]);
    let addon = |asset: &str| {
        tf2tools_core::StoreItemId::Addon(tf2tools_core::AddonName::new(asset).unwrap())
    };
    let kind = tf2tools_core::StoreKind::Addons;
    assert!(support::present(
        cx,
        win,
        ids::store_card(kind, &addon(LOW))
    ));
    assert!(!support::present(
        cx,
        win,
        ids::store_card(kind, &addon(FLAT))
    ));
    assert_eq!(section_keys(cx, &view), ["mastercomfig", "gamebanana"]);

    // "addon" matches the GameBanana names only, so mastercomfig loses its section.
    search(cx, &view, "addon");
    support::wait_real(cx, "the mastercomfig section gone", |cx| {
        !support::present(cx, win, ids::store_section(STORE, "mastercomfig"))
            && count(cx, win, "gamebanana").as_deref() == Some("1")
    });
    assert_eq!(section_keys(cx, &view), ["gamebanana"]);
    assert_eq!(gb_ids(cx, &view), [2]);
    assert!(support::present(
        cx,
        win,
        ids::addon_gb_card("skins", tf2tools_core::GbId::new(2))
    ));

    // Off again with the search cleared, every add-on is back.
    search(cx, &view, "");
    support::click_id(cx, win, toggle);
    support::wait_real(cx, "every add-on back", |cx| {
        count(cx, win, "mastercomfig").as_deref() == Some("2")
            && count(cx, win, "gamebanana").as_deref() == Some("2")
    });
    assert_eq!(section_keys(cx, &view), ["mastercomfig", "gamebanana"]);
}

// With nothing starred both sections go, and the page says how to star an add-on.
#[gpui_kit::test]
fn favorites_with_nothing_starred_says_so(cx: &mut TestAppContext) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, view) = open(cx, &env, &server, |env| {
        seed_gb_addons(env, &[(1, "skins", None, 1)]);
        mark_synced(env, &["skins", "effects", "guis", "textures", "gamefiles"]);
    });
    support::click_id(cx, win, ids::store_all_favorites(STORE));
    support::wait_real(cx, "the favorites hint", |cx| {
        support::label_of(cx, win, ids::STORE_EMPTY_HINT).as_deref()
            == Some("Click the star on a card to keep it here.")
    });
    assert_eq!(
        support::label_of(cx, win, ids::STORE_EMPTY).as_deref(),
        Some("No favorites yet")
    );
    assert!(section_keys(cx, &view).is_empty());
    assert!(support::present(cx, win, ids::STORE_SEARCH));
}
