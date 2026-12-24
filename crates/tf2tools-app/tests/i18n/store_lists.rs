//! The store lists' progress texts in the longest languages, at the smallest window: the header
//! rings' tooltips, the banners and the buttons that start an update.

use std::time::Duration;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, ElementId, TestAppContext, px, size};
use tf2tools_app::ids;
use tf2tools_app::shell::route::Page;
use tf2tools_app::sync::SyncRow;
use tf2tools_core::{AddonSection, CatalogueKind, StoreKind, SyncPart};

use crate::LocaleGuard;
use crate::library::text_width;
use crate::support;
use crate::support::addons::fake_addons_sync;
use crate::support::maps::{
    fake_maps_sync, maps_shell, open_gamebanana, open_maps, wheel_into_view,
};

const WIDTH: gpui_kit::Pixels = px(800.);
const HEIGHT: gpui_kit::Pixels = px(600.);

fn ring_id(row: SyncRow) -> ElementId {
    ids::keyed(ids::SYNC_RING, row.slug())
}

// Every ring running at once, each with a count as long as a real store's.
fn ring_tips_fit(cx: &mut TestAppContext, lang: &str) {
    let _guard = LocaleGuard::switch(lang);
    let (env, server) = (support::env(), support::StoreServer::start());
    let (hub, runs) = support::fake_hub(cx);
    let (maps, map_runs) = fake_maps_sync(cx);
    let (addons, addon_runs) = fake_addons_sync(cx);
    let s = maps_shell(cx, &env, &server);
    cx.simulate_window_resize(s.win, size(WIDTH, HEIGHT));
    let mut held = Vec::new();
    for kind in StoreKind::ALL {
        assert!(
            cx.update(|cx| hub.update(cx, |h, cx| h.start(kind, false, cx))),
            "{lang}: {kind:?} starts"
        );
        let run = runs.try_recv().unwrap();
        run.report(12_345, 20_170);
        held.push(run);
    }
    assert!(
        cx.update(|cx| maps.update(cx, |m, cx| m.start(false, cx))),
        "{lang}: the map list starts"
    );
    assert!(
        cx.update(|cx| addons.update(cx, |a, cx| a.start(false, cx))),
        "{lang}: the add-on list starts"
    );
    cx.run_until_parked();
    let (map_run, addon_run) = (map_runs.try_recv().unwrap(), addon_runs.try_recv().unwrap());
    map_run.report(12_345, 20_170);
    addon_run.report(12_345, 20_170);
    support::next_repaint(cx);
    support::settle(cx, s.win);
    let rows = StoreKind::ALL
        .into_iter()
        .map(SyncRow::Store)
        .chain([
            SyncRow::Catalogue(CatalogueKind::GameBananaAddons),
            SyncRow::Catalogue(CatalogueKind::GameBananaMaps),
        ])
        .collect::<Vec<_>>();
    for row in rows {
        tip_fits(cx, s.win, row, lang);
    }
}

fn tip_fits(cx: &mut TestAppContext, win: AnyWindowHandle, row: SyncRow, lang: &str) {
    let id = ring_id(row);
    let label = support::label_of(cx, win, id.clone());
    cx.update_window(win, |_, w, cx| w.hover(id, cx)).unwrap();
    support::settle(cx, win);
    cx.executor().advance_clock(Duration::from_millis(800));
    support::settle(cx, win);
    let tip = support::bounds_of(cx, win, ids::SYNC_RING_TIP);
    let tip = tip.unwrap_or_else(|| panic!("{lang}: no tooltip on {row:?}"));
    assert_eq!(
        support::label_of(cx, win, ids::SYNC_RING_TIP),
        label,
        "{lang}: {row:?}'s tooltip reads as its label"
    );
    assert!(
        tip.left() >= px(0.) && tip.right() <= WIDTH && tip.bottom() <= HEIGHT,
        "{lang}: {row:?}'s tooltip {tip:?} runs off the window"
    );
}

// The banner's words and its count share the page without overlapping, the count beside the
// words or under them.
fn banner_fits(cx: &mut TestAppContext, win: AnyWindowHandle, page: Page, lang: &str) {
    let view = support::bounds_of(cx, win, ids::page(page)).expect("the page");
    let text = support::bounds_of(cx, win, ids::SYNC_BANNER).expect("the banner");
    let count = support::bounds_of(cx, win, ids::SYNC_BANNER_COUNT).expect("the count");
    assert!(
        text.right() <= count.left() || text.bottom() <= count.top(),
        "{lang}: {text:?} over {count:?}"
    );
    assert!(
        text.right() <= view.right() && count.right() <= view.right(),
        "{lang}: {text:?} and {count:?} in {view:?}"
    );
    // Wrapped to three lines at the most, so the cards still show under it.
    assert!(
        text.size.height <= px(60.),
        "{lang}: {page:?}'s banner is {text:?}"
    );
}

// A button's label at text-sm plus the kit's padding, and an icon where it draws one.
fn button_fits(cx: &mut TestAppContext, win: AnyWindowHandle, id: &'static str, page: Page) {
    let label = support::label_of(cx, win, id).expect("the button's label");
    let view = support::bounds_of(cx, win, ids::page(page)).expect("the page");
    let button = support::bounds_of(cx, win, id).expect("the button");
    let text = text_width(cx, win, &label, 0.875, gpui_kit::FontWeight::NORMAL);
    assert!(
        text <= button.size.width && button.left() >= view.left() && button.right() <= view.right(),
        "{label:?} is {text:?} in {button:?} on {view:?}"
    );
}

fn maps_tab_fits(cx: &mut TestAppContext, lang: &str) {
    let _guard = LocaleGuard::switch(lang);
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = maps_shell(cx, &env, &server);
    let (_sync, runs) = fake_maps_sync(cx);
    cx.simulate_window_resize(s.win, size(WIDTH, HEIGHT));
    let page = open_maps(cx, &s);
    open_gamebanana(cx, &s, &page);
    wheel_into_view(cx, &s, ids::page(Page::Maps), ids::MAPS_GB_SYNC);
    button_fits(cx, s.win, ids::MAPS_GB_SYNC, Page::Maps);
    support::click_id(cx, s.win, ids::MAPS_GB_SYNC);
    cx.run_until_parked();
    let run = runs.try_recv().expect("the button starts a run");
    run.report(12_345, 20_170);
    support::next_repaint(cx);
    support::settle(cx, s.win);
    banner_fits(cx, s.win, Page::Maps, lang);
}

fn addon_store_fits(cx: &mut TestAppContext, lang: &str) {
    let _guard = LocaleGuard::switch(lang);
    let (env, server) = (support::env(), support::StoreServer::start());
    let (_hub, runs) = support::fake_hub(cx);
    let (addons, addon_runs) = fake_addons_sync(cx);
    let s = maps_shell(cx, &env, &server);
    cx.simulate_window_resize(s.win, size(WIDTH, HEIGHT));
    support::click_id(cx, s.win, ids::nav(Page::AddonStore));
    support::settle(cx, s.win);
    let chip = |key| ids::store_source_chip(Page::AddonStore, key);
    support::click_id(cx, s.win, chip("mastercomfig"));
    support::wait_real(cx, "the mastercomfig tab", |cx| {
        support::present(cx, s.win, ids::STORE_REFRESH)
    });
    // An empty store may already be loading its list; otherwise Refresh starts it.
    let _run = runs.try_recv().unwrap_or_else(|_| {
        support::click_id(cx, s.win, ids::STORE_REFRESH);
        runs.recv_timeout(Duration::from_secs(5)).unwrap()
    });
    support::next_repaint(cx);
    support::settle(cx, s.win);
    button_fits(cx, s.win, ids::STORE_REFRESH, Page::AddonStore);

    support::click_id(cx, s.win, chip("gamebanana"));
    support::settle(cx, s.win);
    assert!(
        cx.update(|cx| addons.update(cx, |a, cx| a.start(false, cx))),
        "{lang}: the add-on list starts"
    );
    cx.run_until_parked();
    let run = addon_runs.try_recv().unwrap();
    let textures = AddonSection::by_key("textures").unwrap();
    run.report_part(12_345, 20_170, SyncPart::new(textures, 1, 5));
    support::next_repaint(cx);
    support::settle(cx, s.win);
    banner_fits(cx, s.win, Page::AddonStore, lang);
}

#[gpui_kit::test]
fn ring_tooltips_fit_in_german(cx: &mut TestAppContext) {
    ring_tips_fit(cx, "de");
}

#[gpui_kit::test]
fn ring_tooltips_fit_in_french(cx: &mut TestAppContext) {
    ring_tips_fit(cx, "fr");
}

#[gpui_kit::test]
fn ring_tooltips_fit_in_russian(cx: &mut TestAppContext) {
    ring_tips_fit(cx, "ru");
}

#[gpui_kit::test]
fn the_maps_tab_fits_in_german(cx: &mut TestAppContext) {
    maps_tab_fits(cx, "de");
}

#[gpui_kit::test]
fn the_maps_tab_fits_in_french(cx: &mut TestAppContext) {
    maps_tab_fits(cx, "fr");
}

#[gpui_kit::test]
fn the_maps_tab_fits_in_russian(cx: &mut TestAppContext) {
    maps_tab_fits(cx, "ru");
}

#[gpui_kit::test]
fn the_addon_store_fits_in_german(cx: &mut TestAppContext) {
    addon_store_fits(cx, "de");
}

#[gpui_kit::test]
fn the_addon_store_fits_in_french(cx: &mut TestAppContext) {
    addon_store_fits(cx, "fr");
}

#[gpui_kit::test]
fn the_addon_store_fits_in_russian(cx: &mut TestAppContext) {
    addon_store_fits(cx, "ru");
}
