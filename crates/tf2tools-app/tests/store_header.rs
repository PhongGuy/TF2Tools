use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyWindowHandle, Bounds, Context, Pixels, TestAppContext, Window, WindowOptions, div, px, size,
};
use tf2tools_app::ids;
use tf2tools_app::widgets::store_header::StoreHeader;

use crate::support;
use crate::support::Opened as _;

/// Which slots the host fills, and with how many boxes of what width.
#[derive(Clone, Copy, Default)]
struct Slots {
    top: bool,
    search: bool,
    favorites: bool,
    chips: usize,
    count: bool,
    filters: usize,
    filter_width: f32,
    sort: bool,
    action: bool,
    below: bool,
}

struct Host {
    slots: Slots,
}

fn boxed(id: String, width: f32) -> impl IntoElement {
    div()
        .id(gpui_kit::ElementId::Name(id.into()))
        .test_support()
        .flex_none()
        .w(px(width))
        .h(px(36.))
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let s = self.slots;
        let mut header = StoreHeader::new();
        if s.top {
            header = header
                .intro(boxed("intro".into(), 200.))
                .banner(Some(boxed("banner".into(), 300.).into_any_element()));
        }
        if s.search {
            // A search box fills its slot, which the header caps at 288 px.
            let search = div().id("search").test_support().w_full().h(px(36.));
            header = header.search(search);
        }
        if s.favorites {
            header = header.favorites(boxed("favorites".into(), 110.));
        }
        for ix in 0..s.chips {
            header = header.chip(boxed(format!("chip-{ix}"), 120.));
        }
        if s.count {
            header = header.count(boxed("count".into(), 90.));
        }
        for ix in 0..s.filters {
            header = header.filter(boxed(format!("filter-{ix}"), s.filter_width));
        }
        if s.sort {
            header = header.sort(boxed("sort".into(), 190.));
        }
        if s.action {
            header = header.action(boxed("action".into(), 80.));
        }
        if s.below {
            header = header.below(boxed("below".into(), 400.));
        }
        div().size_full().child(header)
    }
}

fn open(cx: &mut TestAppContext, width: f32, slots: Slots) -> AnyWindowHandle {
    support::init(cx);
    let (win, _) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, move |_, cx| {
                cx.new(|_| Host { slots })
            })
        })
        .opened(cx)
        .unwrap();
    cx.simulate_window_resize(win, size(px(width), px(600.)));
    support::settle(cx, win);
    win
}

fn bounds(cx: &mut TestAppContext, win: AnyWindowHandle, id: &str) -> Bounds<Pixels> {
    support::bounds_of(cx, win, gpui_kit::ElementId::Name(id.to_owned().into()))
        .unwrap_or_else(|| panic!("{id} is not drawn"))
}

fn right(b: Bounds<Pixels>) -> Pixels {
    b.origin.x + b.size.width
}

#[gpui_kit::test]
fn slots_render_in_the_fixed_order(cx: &mut TestAppContext) {
    let slots = Slots {
        top: true,
        search: true,
        favorites: true,
        chips: 1,
        count: true,
        filters: 1,
        filter_width: 150.,
        sort: true,
        action: true,
        below: true,
    };
    let win = open(cx, 1200., slots);
    let row_a = bounds(cx, win, ids::STORE_HEADER_ROW);
    let row_b = bounds(cx, win, ids::STORE_HEADER_FILTERS);
    let tops = ["intro", "banner"].map(|id| bounds(cx, win, id).origin.y);
    let below = bounds(cx, win, "below").origin.y;
    assert!(tops[0] < tops[1], "{tops:?}");
    assert!(tops[1] < row_a.origin.y);
    assert!(row_a.origin.y < row_b.origin.y);
    assert!(row_b.origin.y < below);

    let [search, favorites, chip, count] =
        ["search", "favorites", "chip-0", "count"].map(|id| bounds(cx, win, id));
    assert_eq!(search.size.width, px(288.));
    assert!(search.origin.x < favorites.origin.x);
    assert!(right(search) <= favorites.origin.x);
    assert!(favorites.origin.x < chip.origin.x);
    assert!(chip.origin.x < count.origin.x);
    assert_eq!(right(count), right(row_a));
    for b in [search, favorites, chip, count] {
        assert!(b.origin.y >= row_a.origin.y && b.origin.y < row_b.origin.y);
    }

    let [filter, sort, action] = ["filter-0", "sort", "action"].map(|id| bounds(cx, win, id));
    assert_eq!(filter.origin.x, row_b.origin.x);
    assert!(filter.origin.x < sort.origin.x);
    assert!(sort.origin.x < action.origin.x);
    assert_eq!(right(action), right(row_b));
}

#[gpui_kit::test]
fn an_empty_filter_row_is_left_out(cx: &mut TestAppContext) {
    let only_search = Slots {
        search: true,
        ..Slots::default()
    };
    let win = open(cx, 1200., only_search);
    assert!(support::present(cx, win, ids::STORE_HEADER));
    assert!(support::present(cx, win, ids::STORE_HEADER_ROW));
    assert!(!support::present(cx, win, ids::STORE_HEADER_FILTERS));

    let only_action = Slots {
        action: true,
        ..Slots::default()
    };
    let win = open(cx, 1200., only_action);
    assert!(support::present(cx, win, ids::STORE_HEADER_FILTERS));
    assert!(!support::present(cx, win, ids::STORE_HEADER_ROW));
}

#[gpui_kit::test]
fn rows_wrap_in_a_narrow_window(cx: &mut TestAppContext) {
    let slots = Slots {
        search: true,
        favorites: true,
        chips: 3,
        filters: 4,
        filter_width: 150.,
        sort: true,
        ..Slots::default()
    };
    let win = open(cx, 450., slots);
    let edge = right(bounds(cx, win, ids::STORE_HEADER));
    assert_eq!(edge, px(450.));
    let search = bounds(cx, win, "search");
    assert!(search.size.width >= px(160.), "{search:?}");
    for id in ["search", "favorites", "chip-0", "chip-1", "chip-2"] {
        assert!(right(bounds(cx, win, id)) <= edge, "{id} overflows");
    }
    assert!(bounds(cx, win, "chip-2").origin.y > search.origin.y);

    for id in ["filter-0", "filter-1", "filter-2", "filter-3", "sort"] {
        assert!(right(bounds(cx, win, id)) <= edge, "{id} overflows");
    }
    let first = bounds(cx, win, "filter-0");
    assert!(bounds(cx, win, "filter-3").origin.y > first.origin.y);
    assert_eq!(right(bounds(cx, win, "sort")), edge);
}

// A search box with no Favorites or chips shares its row: Sort and the action end that row at
// the right, and only the filters take the row below.
#[gpui_kit::test]
fn sort_joins_a_lone_search_box(cx: &mut TestAppContext) {
    let slots = Slots {
        search: true,
        count: true,
        filters: 2,
        filter_width: 150.,
        sort: true,
        action: true,
        ..Slots::default()
    };
    let win = open(cx, 1200., slots);
    let row = bounds(cx, win, ids::STORE_HEADER_ROW);
    let [search, count, sort, action] =
        ["search", "count", "sort", "action"].map(|id| bounds(cx, win, id));
    assert_eq!(search.size.width, px(288.));
    for b in [count, sort, action] {
        assert_eq!(b.origin.y, search.origin.y, "{b:?} off the search row");
    }
    assert!(right(search) < count.origin.x);
    assert!(right(count) < sort.origin.x);
    assert!(right(sort) < action.origin.x);
    assert_eq!(right(action), right(row));
    let filters = bounds(cx, win, ids::STORE_HEADER_FILTERS);
    let [first, second] = ["filter-0", "filter-1"].map(|id| bounds(cx, win, id));
    assert!(first.origin.y > search.origin.y);
    assert_eq!(first.origin.x, filters.origin.x);
    assert_eq!(second.origin.y, first.origin.y);

    // Without filters there is nothing left for a second row.
    let no_filters = Slots {
        filters: 0,
        ..slots
    };
    let win = open(cx, 1200., no_filters);
    assert!(!support::present(cx, win, ids::STORE_HEADER_FILTERS));
    assert_eq!(
        bounds(cx, win, "sort").origin.y,
        bounds(cx, win, "search").origin.y
    );
}

// Favorites or a chip after the search box keeps Sort on the filter row, as on most stores.
#[gpui_kit::test]
fn sort_stays_with_the_filters_beside_favorites_or_a_chip(cx: &mut TestAppContext) {
    for (favorites, chips) in [(true, 0), (false, 1)] {
        let slots = Slots {
            search: true,
            favorites,
            chips,
            filters: 1,
            filter_width: 150.,
            sort: true,
            ..Slots::default()
        };
        let win = open(cx, 1200., slots);
        let (search, sort) = (bounds(cx, win, "search"), bounds(cx, win, "sort"));
        let filter = bounds(cx, win, "filter-0");
        assert!(sort.origin.y > search.origin.y, "{sort:?} {search:?}");
        assert_eq!(sort.origin.y, filter.origin.y);
    }
}

// In a narrow window the lone search box shrinks toward 160 px before Sort wraps, so a 450 px
// header holds search and Sort on one row and two filters on the next.
#[gpui_kit::test]
fn a_lone_search_box_shrinks_before_sort_wraps(cx: &mut TestAppContext) {
    let slots = Slots {
        search: true,
        filters: 2,
        filter_width: 150.,
        sort: true,
        ..Slots::default()
    };
    let win = open(cx, 450., slots);
    let edge = right(bounds(cx, win, ids::STORE_HEADER));
    let (search, sort) = (bounds(cx, win, "search"), bounds(cx, win, "sort"));
    assert_eq!(sort.origin.y, search.origin.y, "{sort:?} {search:?}");
    assert_eq!(right(sort), edge);
    assert!(
        search.size.width >= px(160.) && search.size.width < px(288.),
        "{search:?}"
    );
    assert!(right(search) <= sort.origin.x);
    let [first, second] = ["filter-0", "filter-1"].map(|id| bounds(cx, win, id));
    assert!(first.origin.y > search.origin.y);
    assert_eq!(second.origin.y, first.origin.y);
    assert!(right(second) <= edge);
    // Narrower still, Sort wraps under the search box and nothing leaves the header.
    let win = open(cx, 300., slots);
    let (search, sort) = (bounds(cx, win, "search"), bounds(cx, win, "sort"));
    assert!(sort.origin.y > search.origin.y);
    assert!(right(sort) <= px(300.) && right(search) <= px(300.));
}

// Every store tab draws its top through the one header, whichever source chip is chosen.
#[gpui_kit::test]
fn every_store_tab_draws_the_shared_header(cx: &mut TestAppContext) {
    use tf2tools_app::shell::route::Page;
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = support::maps::maps_shell(cx, &env, &server);
    let tabs: [(Page, &[&str]); 5] = [
        (Page::HudStore, &["all", "curated", "gamebanana"]),
        (Page::SoundStore, &[]),
        (Page::CrosshairStore, &[]),
        (Page::AddonStore, &["all", "mastercomfig", "gamebanana"]),
        (Page::Maps, &["all", "serveme", "gamebanana"]),
    ];
    for (page, sources) in tabs {
        support::click_nav(cx, s.win, page);
        assert!(
            support::present(cx, s.win, ids::STORE_HEADER),
            "{} as it opens",
            page.slug()
        );
        for key in sources {
            support::click_id(cx, s.win, ids::store_source_chip(page, key));
            assert!(
                support::present(cx, s.win, ids::STORE_HEADER),
                "{} on {key}",
                page.slug()
            );
        }
    }
}
