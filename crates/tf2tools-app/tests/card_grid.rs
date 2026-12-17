use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, Context, ElementId, Entity, ScrollDelta, ScrollHandle, TestAppContext, Window,
    WindowOptions, div, point, px, size,
};
use tf2tools_app::ids;
use tf2tools_app::shell::{CONTENT_PADDING, SIDEBAR_WIDTH};
use tf2tools_app::widgets::card_grid::{
    CardGrid, GRID_GAP, SHELL_CHROME_WIDTH, columns_for, columns_for_store,
};

use crate::support;
use crate::support::Opened as _;

struct Host {
    grid: CardGrid,
    page: ScrollHandle,
    built: Rc<RefCell<BTreeSet<usize>>>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let built = Rc::clone(&self.built);
        div()
            .id("host-page")
            .size_full()
            .track_scroll(&self.page)
            .overflow_y_scroll()
            .child(self.grid.render(200, px(120.), move |ix, _, _| {
                built.borrow_mut().insert(ix);
                div()
                    .id(ElementId::Name(format!("card-{ix}").into()))
                    .test_support()
                    .size_full()
                    .into_any_element()
            }))
    }
}

fn open(cx: &mut TestAppContext, width: f32) -> (AnyWindowHandle, Entity<Host>) {
    support::init(cx);
    let (win, host) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                let page = ScrollHandle::new();
                cx.new(|_| Host {
                    grid: CardGrid::new("test-grid").in_page(page.clone()),
                    page,
                    built: Rc::default(),
                })
            })
        })
        .opened(cx)
        .unwrap();
    cx.simulate_window_resize(win, size(px(width), px(900.)));
    support::settle(cx, win);
    (win, host)
}

#[test]
fn columns_follow_v5_breakpoints_less_the_shell_chrome() {
    // v5's 640 / 1024 px viewport breakpoints, less a 256 px sidebar and 2 x 48 px padding.
    assert_eq!(SHELL_CHROME_WIDTH, SIDEBAR_WIDTH + CONTENT_PADDING * 2.);
    assert_eq!(columns_for(px(200.)), 1);
    assert_eq!(columns_for(px(287.)), 1);
    assert_eq!(columns_for(px(288.)), 2);
    assert_eq!(columns_for(px(671.)), 2);
    assert_eq!(columns_for(px(672.)), 3);
    // v5's 1200 px window leaves the grid 848 px, where v5 shows three columns.
    assert_eq!(columns_for(px(848.)), 3);
    assert_eq!(columns_for(px(2000.)), 3);
}

#[gpui_kit::test]
fn a_wide_grid_has_three_columns_and_builds_only_visible_rows(cx: &mut TestAppContext) {
    let (win, host) = open(cx, 1200.);
    assert_eq!(cx.update(|cx| host.read(cx).grid.columns()), 3);
    assert!(support::present(cx, win, "card-0"));
    assert!(support::present(cx, win, "card-2"));
    assert!(!support::present(cx, win, "card-199"));
    // 900 px shows about seven 136 px rows; nothing near the end is ever built.
    let built = cx.update(|cx| host.read(cx).built.borrow().clone());
    assert!(built.iter().max().copied().unwrap_or(0) < 40, "{built:?}");
}

#[gpui_kit::test]
fn cards_in_a_row_share_the_width_and_gap(cx: &mut TestAppContext) {
    let (win, _host) = open(cx, 1200.);
    let a = support::bounds_of(cx, win, "card-0").unwrap();
    let b = support::bounds_of(cx, win, "card-1").unwrap();
    let below = support::bounds_of(cx, win, "card-3").unwrap();
    assert_eq!(a.size.height, px(120.));
    assert_eq!(a.size.width, b.size.width);
    assert_eq!(b.origin.x - (a.origin.x + a.size.width), GRID_GAP);
    assert_eq!(below.origin.y - (a.origin.y + a.size.height), GRID_GAP);
    assert_eq!(below.origin.x, a.origin.x);
}

#[gpui_kit::test]
fn scrolling_to_the_end_builds_the_last_row_without_stretching_it(cx: &mut TestAppContext) {
    let (win, host) = open_page(cx, 200);
    let first = support::bounds_of(cx, win, "card-0").unwrap();
    // 200 cards in 3 columns are 67 rows; the last holds cards 198 and 199.
    cx.update(|cx| host.read(cx).page.scroll_to_bottom());
    support::settle(cx, win);
    assert!(support::present(cx, win, "card-199"));
    assert!(support::present(cx, win, "card-198"));
    assert!(!support::present(cx, win, "card-0"));
    let last = support::bounds_of(cx, win, "card-198").unwrap();
    assert_eq!(last.size.width, first.size.width);
}

#[gpui_kit::test]
fn the_column_count_follows_the_window_width(cx: &mut TestAppContext) {
    let (win, host) = open(cx, 1200.);
    cx.simulate_window_resize(win, size(px(500.), px(900.)));
    support::settle(cx, win);
    assert_eq!(cx.update(|cx| host.read(cx).grid.columns()), 2);
    cx.simulate_window_resize(win, size(px(250.), px(900.)));
    support::settle(cx, win);
    assert_eq!(cx.update(|cx| host.read(cx).grid.columns()), 1);
}

#[gpui_kit::test]
fn the_frame_that_crosses_a_breakpoint_keeps_cards_in_their_rows(cx: &mut TestAppContext) {
    let (win, host) = open_page(cx, 200);
    cx.update(|cx| host.read(cx).page.scroll_to_bottom());
    support::settle(cx, win);
    assert!(support::present(cx, win, "card-199"));
    // The resize draws one frame whose row count was taken at three columns; its rows must
    // still hold three cards each, or the last row shows cards from the middle of the list.
    cx.update(|cx| host.read(cx).built.borrow_mut().clear());
    cx.simulate_window_resize(win, size(px(500.), px(900.)));
    let built = cx.update(|cx| host.read(cx).built.borrow().clone());
    assert!(built.contains(&199), "{built:?}");
}

#[test]
fn store_columns_follow_v5_store_breakpoints_less_the_shell_chrome() {
    assert_eq!(columns_for_store(px(287.), 4), 1);
    assert_eq!(columns_for_store(px(288.), 4), 2);
    assert_eq!(columns_for_store(px(671.), 4), 2);
    assert_eq!(columns_for_store(px(672.), 4), 3);
    assert_eq!(columns_for_store(px(927.), 4), 3);
    assert_eq!(columns_for_store(px(928.), 4), 4);
    assert_eq!(columns_for_store(px(2000.), 3), 3);
}

struct Hooked {
    grid: CardGrid,
    page: ScrollHandle,
    count: usize,
}

impl Render for Hooked {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("host-page")
            .size_full()
            .track_scroll(&self.page)
            .overflow_y_scroll()
            .child(self.grid.render_sized(
                self.count,
                |width| width * (9. / 16.) + px(64.),
                |ix, _, _| {
                    div()
                        .id(ElementId::Name(format!("card-{ix}").into()))
                        .test_support()
                        .size_full()
                        .into_any_element()
                },
            ))
    }
}

fn open_hooked(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Hooked>) {
    support::init(cx);
    let (win, host) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                let page = ScrollHandle::new();
                cx.new(|_| Hooked {
                    grid: CardGrid::store("hooked-grid", 4).in_page(page.clone()),
                    page,
                    count: 200,
                })
            })
        })
        .opened(cx)
        .unwrap();
    cx.simulate_window_resize(win, size(px(1200.), px(900.)));
    support::settle(cx, win);
    (win, host)
}

#[gpui_kit::test]
fn a_sized_store_grid_has_four_columns_and_sixteen_by_nine_cards(cx: &mut TestAppContext) {
    let (win, host) = open_hooked(cx);
    assert_eq!(cx.update(|cx| host.read(cx).grid.columns()), 4);
    let card = support::bounds_of(cx, win, "card-0").unwrap();
    // 1200 px over 4 columns and 3 gaps: 288 px cells, 162 px of image plus 64.
    assert_eq!(card.size.width, px(288.));
    assert_eq!(card.size.height, px(226.));
    assert_eq!(
        cx.update(|cx| host.read(cx).grid.row_height()),
        Some(px(242.))
    );
}

#[gpui_kit::test]
fn the_visible_hook_reports_card_indices_and_never_the_measure_pass(cx: &mut TestAppContext) {
    let (win, host) = open_hooked_page(cx);
    let first = cx
        .update(|cx| host.read(cx).seen.borrow().last().cloned())
        .unwrap();
    assert_eq!(first.start, 0);
    assert!(first.end >= 12 && first.end.is_multiple_of(4), "{first:?}");
    // Row 21 at the viewport top, so row 20 is the overscan row and the first one built.
    cx.update(|cx| host.read(cx).grid.set_scrolled_past_top(px(ROW * 21.)));
    support::settle(cx, win);
    let seen = cx.update(|cx| host.read(cx).seen.borrow().clone());
    let last = seen.last().unwrap();
    assert_eq!(last.start, 80, "{seen:?}");
    // The hook must only ever see whole rows, never a partial or one-card range.
    assert!(
        seen.iter()
            .all(|r| r.start.is_multiple_of(4) && r.len() > 1),
        "{seen:?}"
    );
}

#[gpui_kit::test]
fn near_end_fires_once_per_count_within_two_rows_of_the_end(cx: &mut TestAppContext) {
    let (win, host) = open_hooked_page(cx);
    assert_eq!(cx.update(|cx| host.read(cx).near.get()), 0);
    // 200 cards in 4 columns are 50 rows.
    cx.update(|cx| host.read(cx).page.scroll_to_bottom());
    support::settle(cx, win);
    support::settle(cx, win);
    assert_eq!(cx.update(|cx| host.read(cx).near.get()), 1);
    cx.update(|cx| {
        host.update(cx, |h, cx| {
            h.count = 400;
            cx.notify();
        })
    });
    support::settle(cx, win);
    assert_eq!(cx.update(|cx| host.read(cx).near.get()), 1);
    cx.update(|cx| host.read(cx).page.scroll_to_bottom());
    support::settle(cx, win);
    assert_eq!(cx.update(|cx| host.read(cx).near.get()), 2);
}

#[gpui_kit::test]
fn a_rearmed_grid_fires_near_end_again_after_a_reset_to_the_same_count(cx: &mut TestAppContext) {
    let (win, host) = open_hooked_page(cx);
    cx.update(|cx| {
        host.update(cx, |h, cx| {
            h.count = 60;
            cx.notify();
        })
    });
    support::settle(cx, win);
    assert_eq!(cx.update(|cx| host.read(cx).near.get()), 0);
    // 60 cards in 4 columns are 15 rows.
    let to_end = |cx: &mut TestAppContext| {
        cx.update(|cx| host.read(cx).page.scroll_to_bottom());
        support::settle(cx, win);
        support::settle(cx, win);
    };
    to_end(cx);
    assert_eq!(cx.update(|cx| host.read(cx).near.get()), 1);
    // A store query reset: empty, rearmed, back at the top, then 60 again.
    cx.update(|cx| {
        host.update(cx, |h, cx| {
            h.count = 0;
            h.grid.rearm();
            h.grid.set_scrolled_past_top(px(0.));
            cx.notify();
        })
    });
    support::settle(cx, win);
    cx.update(|cx| {
        host.update(cx, |h, cx| {
            h.count = 60;
            cx.notify();
        })
    });
    support::settle(cx, win);
    assert_eq!(cx.update(|cx| host.read(cx).near.get()), 1);
    to_end(cx);
    assert_eq!(cx.update(|cx| host.read(cx).near.get()), 2);
}

#[gpui_kit::test]
fn a_rearmed_grid_reports_the_same_visible_range_again(cx: &mut TestAppContext) {
    let (win, host) = open_hooked_page(cx);
    let before = cx.update(|cx| host.read(cx).seen.borrow().clone());
    // A reset whose first page lands before a frame draws: same range, same count.
    cx.update(|cx| {
        host.update(cx, |h, cx| {
            h.grid.rearm();
            cx.notify();
        })
    });
    support::settle(cx, win);
    let after = cx.update(|cx| host.read(cx).seen.borrow().clone());
    assert_eq!(after.len(), before.len() + 1, "{after:?}");
    assert_eq!(after.last(), before.last());
}

#[test]
fn the_row_height_is_unknown_before_the_first_paint() {
    assert_eq!(CardGrid::new("unpainted").row_height(), None);
    assert_eq!(CardGrid::store("unpainted-store", 4).row_height(), None);
}

#[gpui_kit::test]
fn a_visible_hook_set_after_the_first_frame_hears_the_current_range(cx: &mut TestAppContext) {
    let (win, host) = open_hooked_page(cx);
    let current = cx
        .update(|cx| host.read(cx).seen.borrow().last().cloned())
        .unwrap();
    let late: Rc<RefCell<Vec<Range<usize>>>> = Rc::default();
    let log = Rc::clone(&late);
    cx.update(|cx| {
        host.update(cx, |h, cx| {
            h.grid
                .on_visible(move |range, _| log.borrow_mut().push(range));
            cx.notify();
        })
    });
    support::settle(cx, win);
    assert_eq!(*late.borrow(), vec![current]);
}

#[gpui_kit::test]
fn a_near_end_hook_set_after_it_fired_hears_the_current_count(cx: &mut TestAppContext) {
    let (win, host) = open_hooked_page(cx);
    // 200 cards in 4 columns are 50 rows.
    cx.update(|cx| host.read(cx).page.scroll_to_bottom());
    support::settle(cx, win);
    support::settle(cx, win);
    assert_eq!(cx.update(|cx| host.read(cx).near.get()), 1);
    let late: Rc<Cell<usize>> = Rc::default();
    let hits = Rc::clone(&late);
    cx.update(|cx| {
        host.update(cx, |h, cx| {
            h.grid.on_near_end(move |_| hits.set(hits.get() + 1));
            cx.notify();
        })
    });
    support::settle(cx, win);
    assert_eq!(late.get(), 1);
}

#[test]
fn a_minimum_card_width_sets_the_columns() {
    use tf2tools_app::widgets::card_grid::columns_for_min;
    let min = px(250.);
    assert_eq!(columns_for_min(px(100.), min), 1);
    assert_eq!(columns_for_min(px(496.), min), 1);
    assert_eq!(columns_for_min(px(516.), min), 2);
    assert_eq!(columns_for_min(px(976.), min), 3);
    assert_eq!(columns_for_min(px(1100.), min), 4);
}

/// A page of `header` px over a page-mode grid of `count` 120 px cards, in one scroll div.
struct PageHost {
    grid: CardGrid,
    page: ScrollHandle,
    count: usize,
    header: f32,
    built: Rc<RefCell<BTreeSet<usize>>>,
}

impl Render for PageHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let built = Rc::clone(&self.built);
        div()
            .id("test-page")
            .test_support()
            .size_full()
            .track_scroll(&self.page)
            .overflow_y_scroll()
            .child(div().id("test-header").test_support().h(px(self.header)))
            .child(self.grid.render(self.count, px(120.), move |ix, _, _| {
                built.borrow_mut().insert(ix);
                div()
                    .id(ElementId::Name(format!("card-{ix}").into()))
                    .test_support()
                    .size_full()
                    .into_any_element()
            }))
    }
}

fn open_page(cx: &mut TestAppContext, count: usize) -> (AnyWindowHandle, Entity<PageHost>) {
    support::init(cx);
    let (win, host) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, move |_, cx| {
                let page = ScrollHandle::new();
                cx.new(|_| PageHost {
                    grid: CardGrid::new("page-grid").in_page(page.clone()),
                    page,
                    count,
                    header: 200.,
                    built: Rc::default(),
                })
            })
        })
        .opened(cx)
        .unwrap();
    cx.simulate_window_resize(win, size(px(1200.), px(900.)));
    support::settle(cx, win);
    (win, host)
}

// 1200 px wide is three columns; a row is 120 + 16 = 136 px.
const ROW: f32 = 136.;

fn rebuild(
    cx: &mut TestAppContext,
    win: AnyWindowHandle,
    host: &Entity<PageHost>,
) -> BTreeSet<usize> {
    cx.update(|cx| host.read(cx).built.borrow_mut().clear());
    cx.update(|cx| host.update(cx, |_, cx| cx.notify()));
    support::settle(cx, win);
    cx.update(|cx| host.read(cx).built.borrow().clone())
}

#[gpui_kit::test]
fn a_page_grid_builds_only_the_rows_the_page_shows(cx: &mut TestAppContext) {
    let (win, host) = open_page(cx, 2000);
    let built = rebuild(cx, win, &host);
    // 900 px less a 200 px header shows about 5.2 rows; with overscan at most 8 rows.
    assert!(built.contains(&0), "{built:?}");
    assert!(built.len() <= 8 * 3, "{} cards built", built.len());
    // The block is as tall as every row, so the page itself scrolls to the end.
    let grid = support::bounds_of(cx, win, "page-grid").unwrap();
    assert_eq!(grid.size.height, px(ROW * 667.));
    assert!(!support::present(cx, win, ids::grid_scrollbar("page-grid")));
}

#[gpui_kit::test]
fn scrolling_the_page_by_n_rows_moves_the_first_built_row_by_n(cx: &mut TestAppContext) {
    let (win, host) = open_page(cx, 2000);
    let page = cx.update(|cx| host.read(cx).page.clone());
    // Past the header and 100 rows into the grid.
    page.set_offset(point(px(0.), px(-(200. + ROW * 100.))));
    let built = rebuild(cx, win, &host);
    let first_row = built.iter().min().unwrap() / 3;
    assert!((99..=100).contains(&first_row), "first row {first_row}");
    assert!(built.len() <= 9 * 3, "{} cards built", built.len());
    let card = support::bounds_of(cx, win, ElementId::Name("card-300".into())).unwrap();
    let view = support::bounds_of(cx, win, "test-page").unwrap();
    assert!(
        (card.top() - view.top()).abs() <= px(1.),
        "{card:?} vs {view:?}"
    );
}

#[gpui_kit::test]
fn scrolling_the_page_to_its_end_builds_the_last_row(cx: &mut TestAppContext) {
    let (win, host) = open_page(cx, 2000);
    // scroll_to_bottom only takes effect at the next prepaint, so settle before rebuilding.
    cx.update(|cx| host.read(cx).page.scroll_to_bottom());
    support::settle(cx, win);
    let built = rebuild(cx, win, &host);
    assert!(built.contains(&1999), "{built:?}");
    assert!(!built.contains(&0));
}

#[gpui_kit::test]
fn a_wheel_over_the_cards_scrolls_the_page(cx: &mut TestAppContext) {
    let (win, host) = open_page(cx, 2000);
    for _ in 0..30 {
        cx.update_window(win, |_, w, cx| {
            w.scroll("card-4", ScrollDelta::Lines(point(0., -1.)), cx)
        })
        .unwrap();
        cx.run_until_parked();
        if !support::present(cx, win, "card-4") {
            break;
        }
    }
    let offset = cx.update(|cx| host.read(cx).page.offset().y);
    assert!(offset < px(0.), "the page never scrolled: {offset:?}");
    support::settle(cx, win);
    let built = cx.update(|cx| host.read(cx).built.borrow().clone());
    let max = *built.iter().max().unwrap();
    assert!(
        max > 20,
        "rows below the first screen were never built: {max}"
    );
}

#[gpui_kit::test]
fn scrolled_past_top_reads_and_moves_the_page_from_the_grid_top(cx: &mut TestAppContext) {
    let (win, host) = open_page(cx, 2000);
    let read = |cx: &mut TestAppContext| cx.update(|cx| host.read(cx).grid.scrolled_past_top());
    assert_eq!(read(cx), px(0.));
    // Inside the header the grid's top is still below the viewport top.
    cx.update(|cx| host.read(cx).page.set_offset(point(px(0.), px(-150.))));
    support::settle(cx, win);
    assert_eq!(read(cx), px(0.));
    cx.update(|cx| host.read(cx).grid.set_scrolled_past_top(px(ROW * 10.)));
    support::settle(cx, win);
    assert_eq!(
        cx.update(|cx| host.read(cx).page.offset().y),
        px(-(200. + ROW * 10.))
    );
    assert_eq!(read(cx), px(ROW * 10.));
    // A reset lands a deep scroll on the first row, header just above the viewport.
    cx.update(|cx| host.read(cx).grid.reset_scroll());
    support::settle(cx, win);
    assert_eq!(cx.update(|cx| host.read(cx).page.offset().y), px(-200.));
    // A reset with the header in view leaves the page where it is.
    cx.update(|cx| host.read(cx).page.set_offset(point(px(0.), px(-50.))));
    cx.update(|cx| host.read(cx).grid.reset_scroll());
    support::settle(cx, win);
    assert_eq!(cx.update(|cx| host.read(cx).page.offset().y), px(-50.));
    assert_eq!(
        cx.update(|cx| host.read(cx).grid.scroll().offset().y),
        px(-50.)
    );
}

#[gpui_kit::test]
fn keeping_the_anchor_leaves_a_page_that_shows_its_header(cx: &mut TestAppContext) {
    let (win, host) = open_page(cx, 2000);
    let offset = |cx: &mut TestAppContext| cx.update(|cx| host.read(cx).page.offset().y);
    // The 200 px header partly in view: no anchor can move the page.
    cx.update(|cx| host.read(cx).page.set_offset(point(px(0.), px(-50.))));
    support::settle(cx, win);
    for y in [px(0.), px(ROW * 2.)] {
        cx.update(|cx| host.read(cx).grid.keep_anchor(y));
        support::settle(cx, win);
        assert_eq!(offset(cx), px(-50.), "anchor {y:?}");
    }
    // Scrolled into the grid, it places the grid's top as set_scrolled_past_top does.
    cx.update(|cx| host.read(cx).grid.set_scrolled_past_top(px(ROW * 3.)));
    support::settle(cx, win);
    cx.update(|cx| host.read(cx).grid.keep_anchor(px(ROW * 5.)));
    support::settle(cx, win);
    assert_eq!(offset(cx), px(-(200. + ROW * 5.)));
}

#[gpui_kit::test]
fn a_page_less_grids_scroll_helpers_do_nothing(cx: &mut TestAppContext) {
    support::init(cx);
    let grid = CardGrid::new("page-less");
    assert_eq!(grid.scrolled_past_top(), px(0.));
    grid.set_scrolled_past_top(px(500.));
    grid.reset_scroll();
    assert_eq!(grid.scrolled_past_top(), px(0.));
}

/// A grid of `count` 120 px cards with no page handle, straight in the window.
struct Bare {
    grid: CardGrid,
    count: usize,
    built: Rc<RefCell<BTreeSet<usize>>>,
}

impl Render for Bare {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let built = Rc::clone(&self.built);
        div()
            .size_full()
            .child(self.grid.render(self.count, px(120.), move |ix, _, _| {
                built.borrow_mut().insert(ix);
                div().size_full().into_any_element()
            }))
    }
}

#[gpui_kit::test]
fn a_page_less_grid_builds_every_row_from_the_first_without_a_bar(cx: &mut TestAppContext) {
    support::init(cx);
    let (win, host) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| Bare {
                    grid: CardGrid::new("bare-grid"),
                    count: 60,
                    built: Rc::default(),
                })
            })
        })
        .opened(cx)
        .unwrap();
    cx.simulate_window_resize(win, size(px(1200.), px(900.)));
    support::settle(cx, win);
    // 60 cards are 20 rows of 136 px, far past 900 px, and every one is built.
    let built = cx.update(|cx| host.read(cx).built.borrow().clone());
    assert_eq!(built, (0..60).collect::<BTreeSet<_>>());
    assert!(!support::present(cx, win, ids::grid_scrollbar("bare-grid")));
    assert_eq!(
        cx.update(|cx| host.read(cx).grid.scroll().offset()),
        point(px(0.), px(0.))
    );
}

#[gpui_kit::test]
fn a_taller_header_keeps_the_viewport_rows_built(cx: &mut TestAppContext) {
    let (win, host) = open_page(cx, 2000);
    cx.update(|cx| host.read(cx).grid.set_scrolled_past_top(px(ROW * 50.)));
    support::settle(cx, win);
    cx.update(|cx| {
        host.update(cx, |h, cx| {
            h.header = 600.;
            cx.notify();
        })
    });
    support::settle(cx, win);
    // Whatever card row now sits at the viewport top is built and drawn.
    let view = support::bounds_of(cx, win, "test-page").unwrap();
    let built = cx.update(|cx| host.read(cx).built.borrow().clone());
    let covered = built.iter().any(|ix| {
        support::bounds_of(cx, win, ElementId::Name(format!("card-{ix}").into()))
            .is_some_and(|b| b.top() <= view.top() + px(1.) && b.bottom() > view.top())
    });
    let header = support::bounds_of(cx, win, "test-header");
    assert!(
        covered || header.is_some_and(|h| h.bottom() > view.top()),
        "{built:?}"
    );
}

#[gpui_kit::test]
fn a_taller_window_builds_the_rows_it_uncovers(cx: &mut TestAppContext) {
    let (win, host) = open_page(cx, 2000);
    cx.update(|cx| host.read(cx).grid.set_scrolled_past_top(px(ROW * 20.)));
    support::settle(cx, win);
    cx.simulate_window_resize(win, size(px(1200.), px(1800.)));
    support::settle(cx, win);
    // 1800 px from row 20 reaches past row 32; that row's first card is built and drawn.
    assert!(support::present(cx, win, ElementId::Name("card-96".into())));
}

#[gpui_kit::test]
fn a_shrunk_list_scrolled_deep_still_builds_its_last_rows(cx: &mut TestAppContext) {
    let (win, host) = open_page(cx, 2000);
    cx.update(|cx| host.read(cx).page.scroll_to_bottom());
    support::settle(cx, win);
    support::settle(cx, win);
    cx.update(|cx| {
        host.update(cx, |h, cx| {
            h.count = 30;
            cx.notify();
        })
    });
    let built = rebuild(cx, win, &host);
    assert!(built.contains(&29), "{built:?}");
}

struct HookedPage {
    grid: CardGrid,
    page: ScrollHandle,
    count: usize,
    seen: Rc<RefCell<Vec<Range<usize>>>>,
    near: Rc<Cell<usize>>,
}

impl Render for HookedPage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("hooked-page")
            .size_full()
            .track_scroll(&self.page)
            .overflow_y_scroll()
            .child(div().h(px(100.)))
            .child(self.grid.render(self.count, px(120.), |ix, _, _| {
                div()
                    .id(ElementId::Name(format!("card-{ix}").into()))
                    .test_support()
                    .size_full()
                    .into_any_element()
            }))
    }
}

fn open_hooked_page(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<HookedPage>) {
    support::init(cx);
    let (win, host) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| {
                    let page = ScrollHandle::new();
                    let seen: Rc<RefCell<Vec<Range<usize>>>> = Rc::default();
                    let near: Rc<Cell<usize>> = Rc::default();
                    let mut grid = CardGrid::store("hooked-page-grid", 4).in_page(page.clone());
                    let log = Rc::clone(&seen);
                    grid.on_visible(move |range, _| log.borrow_mut().push(range));
                    let hits = Rc::clone(&near);
                    grid.on_near_end(move |_| hits.set(hits.get() + 1));
                    HookedPage {
                        grid,
                        page,
                        count: 200,
                        seen,
                        near,
                    }
                })
            })
        })
        .opened(cx)
        .unwrap();
    cx.simulate_window_resize(win, size(px(1200.), px(900.)));
    support::settle(cx, win);
    (win, host)
}

#[gpui_kit::test]
fn page_hooks_report_whole_rows_and_near_end_at_the_page_bottom(cx: &mut TestAppContext) {
    let (win, host) = open_hooked_page(cx);
    let first = cx
        .update(|cx| host.read(cx).seen.borrow().last().cloned())
        .unwrap();
    assert_eq!(first.start, 0);
    assert!(first.end >= 16 && first.end.is_multiple_of(4), "{first:?}");
    assert_eq!(cx.update(|cx| host.read(cx).near.get()), 0);
    // 200 cards in 4 columns are 50 rows; the page bottom puts the last row in view.
    cx.update(|cx| host.read(cx).page.scroll_to_bottom());
    support::settle(cx, win);
    support::settle(cx, win);
    assert_eq!(cx.update(|cx| host.read(cx).near.get()), 1);
    let seen = cx.update(|cx| host.read(cx).seen.borrow().clone());
    assert_eq!(seen.last().unwrap().end, 200, "{seen:?}");
    assert!(seen.iter().all(|r| r.start.is_multiple_of(4)), "{seen:?}");
    // A longer list fires again only once its own end is reached.
    cx.update(|cx| {
        host.update(cx, |h, cx| {
            h.count = 400;
            cx.notify();
        })
    });
    support::settle(cx, win);
    assert_eq!(cx.update(|cx| host.read(cx).near.get()), 1);
    cx.update(|cx| host.read(cx).page.scroll_to_bottom());
    support::settle(cx, win);
    support::settle(cx, win);
    assert_eq!(cx.update(|cx| host.read(cx).near.get()), 2);
}

// Per-notch cost with 5000 cards: prints the numbers for the PR; asserts only the build bound.
#[gpui_kit::test]
fn measure_a_wheel_notch_over_5000_cards(cx: &mut TestAppContext) {
    let (win, host) = open_page(cx, 5000);
    let mut times = Vec::new();
    for _ in 0..40 {
        let start = std::time::Instant::now();
        // The kit's scroll draws before and after the event; only the last frame is counted.
        cx.update_window(win, |_, w, cx| {
            w.scroll("test-page", ScrollDelta::Lines(point(0., -3.)), cx);
            host.read(cx).built.borrow_mut().clear();
            w.render_frame(cx);
        })
        .unwrap();
        times.push(start.elapsed());
        let built = cx.update(|cx| host.read(cx).built.borrow().len());
        // Up to 8 partly visible 136 px rows in 900 px, plus one overscan row each side.
        assert!(
            built > 0 && built <= 10 * 3,
            "{built} cards built for one notch"
        );
    }
    times.sort();
    eprintln!(
        "MEASURE page-mode notch over 5000 cards: median {:?}, max {:?}",
        times[times.len() / 2],
        times[times.len() - 1]
    );
}
