//! The sectioned grid in page mode: one block in its page's scroll, only on-screen rows built.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, Context, ElementId, Entity, Pixels, ScrollDelta, ScrollHandle, SharedString,
    TestAppContext, Window, WindowOptions, div, point, px, size,
};
use tf2tools_app::ids;
use tf2tools_app::shell::route::Page;
use tf2tools_app::widgets::sectioned_grid::{
    Scroll, SectionLayout, SectionRow, SectionSpec, SectionedGrid, section_rows,
};

use crate::support;
use crate::support::Opened as _;

const STORE: Page = Page::Maps;
const HEADER: f32 = 200.;

fn cards(key: &'static str, len: usize, more: bool) -> SectionSpec {
    SectionSpec::new(
        key,
        key.to_uppercase(),
        SectionLayout::cards(|_| px(100.)),
        len,
    )
    .total(Some(len as u64))
    .more(more)
}

/// A 200 px header over a page-mode sectioned grid, in one scroll div as a store page has.
struct PageHost {
    grid: SectionedGrid,
    page: ScrollHandle,
    near_end: Rc<Cell<usize>>,
    built: Rc<RefCell<BTreeSet<String>>>,
}

impl Render for PageHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let keys: Vec<SharedString> = self.grid.sections().iter().map(|s| s.key.clone()).collect();
        let built = Rc::clone(&self.built);
        div()
            .id("test-page")
            .test_support()
            .size_full()
            .track_scroll(&self.page)
            .overflow_y_scroll()
            .child(
                div()
                    .id("test-header")
                    .test_support()
                    .flex_none()
                    .h(px(HEADER)),
            )
            .child(self.grid.render(
                move |section, ix, _, _, _| {
                    let id = format!("{}-{ix}", keys[section]);
                    built.borrow_mut().insert(id.clone());
                    div()
                        .id(ElementId::Name(id.into()))
                        .test_support()
                        .size_full()
                        .into_any_element()
                },
                |_, _, _| div().h(px(20.)).into_any_element(),
            ))
    }
}

fn open(
    cx: &mut TestAppContext,
    width: f32,
    sections: Vec<SectionSpec>,
) -> (AnyWindowHandle, Entity<PageHost>) {
    support::init(cx);
    let (win, host) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, move |_, cx| {
                cx.new(|_| {
                    let page = ScrollHandle::new();
                    let near_end = Rc::new(Cell::new(0));
                    let counter = Rc::clone(&near_end);
                    let mut grid =
                        SectionedGrid::new(STORE, "test-sections", sections).in_page(page.clone());
                    grid.on_near_end(move |_| counter.set(counter.get() + 1));
                    PageHost {
                        grid,
                        page,
                        near_end,
                        built: Rc::default(),
                    }
                })
            })
        })
        .opened(cx)
        .unwrap();
    cx.simulate_window_resize(win, size(px(width), px(900.)));
    support::settle(cx, win);
    (win, host)
}

fn offset(cx: &mut TestAppContext, host: &Entity<PageHost>) -> Pixels {
    cx.update(|cx| host.read(cx).page.offset().y)
}

// The row holding `item` of `section`.
fn row_of(cx: &mut TestAppContext, host: &Entity<PageHost>, section: usize, item: usize) -> usize {
    cx.update(|cx| {
        host.read(cx).grid.rows().iter().position(|row| {
            matches!(row, SectionRow::Cards { section: s, range } if *s == section && range.contains(&item))
        })
    })
    .expect("a row holds the item")
}

// Scrolls the page so `row`'s top sits `into` px above the viewport top.
fn scroll_to_row(
    cx: &mut TestAppContext,
    win: AnyWindowHandle,
    host: &Entity<PageHost>,
    row: usize,
    into: f32,
) {
    cx.update(|cx| {
        let grid = &host.read(cx).grid;
        let top = grid.row_top(row).expect("a laid-out row");
        grid.set_scrolled_past_top(top + px(into));
    });
    support::settle(cx, win);
}

fn extend(cx: &mut TestAppContext, host: &Entity<PageHost>, len: usize, more: bool) {
    cx.update(|cx| {
        host.update(cx, |h, cx| {
            h.grid.extend_last(len, more, Some(len as u64));
            cx.notify();
        })
    });
}

fn set(
    cx: &mut TestAppContext,
    host: &Entity<PageHost>,
    sections: Vec<SectionSpec>,
    scroll: Scroll,
) {
    cx.update(|cx| {
        host.update(cx, |h, cx| {
            h.grid.set_sections(sections, scroll);
            cx.notify();
        })
    });
}

#[gpui_kit::test]
fn only_the_rows_on_screen_are_built(cx: &mut TestAppContext) {
    let (win, host) = open(
        cx,
        1200.,
        vec![cards("a", 200, false), cards("b", 200, false)],
    );
    let built = cx.update(|cx| Rc::clone(&host.read(cx).built));
    assert!(built.borrow().contains("a-0"));
    assert!(!built.borrow().contains("a-199") && !built.borrow().contains("b-0"));
    let row = row_of(cx, &host, 1, 40);
    built.borrow_mut().clear();
    scroll_to_row(cx, win, &host, row, 0.);
    assert!(support::present(cx, win, "b-40"));
    assert!(!support::present(cx, win, "a-0"));
    let (low, high) = cx.update(|cx| host.read(cx).grid.drawn_rows()).unwrap();
    // 900 px holds under eight 116 px rows; one overscan row each side.
    assert!(high - low <= 10, "built rows {low}..={high}");
    assert!(!built.borrow().contains("b-199"));
}

#[gpui_kit::test]
fn a_wheel_over_the_cards_scrolls_the_page_and_the_grid_has_no_bar(cx: &mut TestAppContext) {
    let (win, host) = open(cx, 1200., vec![cards("a", 200, false)]);
    let down = ScrollDelta::Pixels(point(px(0.), px(-300.)));
    cx.update_window(win, |_, w, cx| w.scroll("a-0", down, cx))
        .unwrap();
    support::settle(cx, win);
    assert_eq!(offset(cx, &host), px(-300.));
    assert!(!support::present(
        cx,
        win,
        ids::grid_scrollbar("test-sections")
    ));
}

#[gpui_kit::test]
fn the_page_reaches_the_last_card_and_near_end_fires_once_per_count(cx: &mut TestAppContext) {
    let (win, host) = open(cx, 1200., vec![cards("a", 6, false), cards("b", 121, true)]);
    let fired = cx.update(|cx| Rc::clone(&host.read(cx).near_end));
    assert_eq!(fired.get(), 0);
    let to_end = |cx: &mut TestAppContext| {
        cx.update(|cx| host.read(cx).page.scroll_to_bottom());
        support::settle(cx, win);
        support::settle(cx, win);
    };
    to_end(cx);
    assert!(support::present(cx, win, "b-120"));
    assert_eq!(fired.get(), 1);
    support::settle(cx, win);
    assert_eq!(
        fired.get(),
        1,
        "a redraw at the same count does not fire again"
    );
    extend(cx, &host, 181, true);
    to_end(cx);
    assert_eq!(fired.get(), 2);
    extend(cx, &host, 241, false);
    to_end(cx);
    assert_eq!(
        fired.get(),
        2,
        "a last section with nothing more never asks"
    );
}

#[gpui_kit::test]
fn an_append_keeps_a_mid_list_place_and_fills_the_partial_last_row(cx: &mut TestAppContext) {
    let (win, host) = open(cx, 1200., vec![cards("a", 6, false), cards("b", 121, true)]);
    let row = row_of(cx, &host, 1, 40);
    scroll_to_row(cx, win, &host, row, 30.);
    let (before, watched) = (
        offset(cx, &host),
        support::bounds_of(cx, win, "b-41").unwrap(),
    );
    extend(cx, &host, 181, true);
    support::settle(cx, win);
    assert_eq!(offset(cx, &host), before);
    assert_eq!(support::bounds_of(cx, win, "b-41"), Some(watched));
    // At the very end, card 180 sits alone on its row; the next page fills in beside it.
    cx.update(|cx| host.read(cx).page.scroll_to_bottom());
    support::settle(cx, win);
    support::settle(cx, win);
    let lone = support::bounds_of(cx, win, "b-180").unwrap();
    extend(cx, &host, 241, true);
    support::settle(cx, win);
    assert_eq!(support::bounds_of(cx, win, "b-180"), Some(lone));
    let beside = support::bounds_of(cx, win, "b-181").expect("card 181 joins card 180's row");
    assert_eq!(beside.origin.y, lone.origin.y);
}

/// Each drawn section's item range, as the visible hook reports it.
type Visible = Vec<(usize, Range<usize>)>;

#[gpui_kit::test]
fn the_visible_hook_reports_each_drawn_sections_items(cx: &mut TestAppContext) {
    let (win, host) = open(cx, 1200., vec![cards("a", 6, false), cards("b", 121, true)]);
    let seen: Rc<RefCell<Visible>> = Rc::default();
    let sink = Rc::clone(&seen);
    cx.update(|cx| {
        host.update(cx, |h, cx| {
            h.grid
                .on_visible(move |ranges, _| *sink.borrow_mut() = ranges);
            cx.notify();
        })
    });
    support::settle(cx, win);
    let at_top = seen.borrow().clone();
    assert_eq!(at_top[0], (0, 0..6));
    assert_eq!((at_top[1].0, at_top[1].1.start), (1, 0));
    assert!(at_top[1].1.end > 0 && at_top[1].1.end < 121, "{at_top:?}");
    cx.update(|cx| host.read(cx).page.scroll_to_bottom());
    support::settle(cx, win);
    support::settle(cx, win);
    let at_end = seen.borrow().clone();
    assert_eq!(at_end.len(), 1, "{at_end:?}");
    assert_eq!((at_end[0].0, at_end[0].1.end), (1, 121));
}

#[gpui_kit::test]
fn keep_with_the_header_in_view_leaves_the_page(cx: &mut TestAppContext) {
    let (win, host) = open(cx, 1200., vec![cards("a", 6, false), cards("b", 121, true)]);
    for at in [px(0.), px(-50.)] {
        cx.update(|cx| host.read(cx).page.set_offset(point(px(0.), at)));
        support::settle(cx, win);
        set(
            cx,
            &host,
            vec![cards("a", 14, false), cards("b", 130, true)],
            Scroll::Keep,
        );
        support::settle(cx, win);
        assert_eq!(offset(cx, &host), at);
    }
}

#[gpui_kit::test]
fn keep_holds_the_anchor_card_when_an_earlier_section_shrinks(cx: &mut TestAppContext) {
    let (win, host) = open(
        cx,
        1200.,
        vec![cards("a", 40, false), cards("b", 121, true)],
    );
    let row = row_of(cx, &host, 1, 40);
    scroll_to_row(cx, win, &host, row, 10.);
    let watched = support::bounds_of(cx, win, "b-40").unwrap();
    set(
        cx,
        &host,
        vec![cards("a", 2, false), cards("b", 121, true)],
        Scroll::Keep,
    );
    support::settle(cx, win);
    let now = support::bounds_of(cx, win, "b-40").expect("the anchor is drawn");
    assert!(
        (now.top() - watched.top()).abs() <= px(1.),
        "{now:?} vs {watched:?}"
    );
    assert_eq!(
        cx.update(|cx| host.read(cx).grid.first_visible()),
        Some((1, 40))
    );
}

#[gpui_kit::test]
fn a_column_change_keeps_the_first_visible_card(cx: &mut TestAppContext) {
    let (win, host) = open(cx, 1200., vec![cards("a", 6, false), cards("b", 121, true)]);
    let row = row_of(cx, &host, 1, 40);
    scroll_to_row(cx, win, &host, row, 0.);
    assert_eq!(
        cx.update(|cx| host.read(cx).grid.first_visible()),
        Some((1, 40))
    );
    cx.simulate_window_resize(win, size(px(500.), px(900.)));
    support::settle(cx, win);
    assert_eq!(cx.update(|cx| host.read(cx).grid.columns()), 2);
    assert_eq!(
        cx.update(|cx| host.read(cx).grid.rows()),
        section_rows(&[cards("a", 6, false), cards("b", 121, true)], 2)
    );
    assert_eq!(
        cx.update(|cx| host.read(cx).grid.first_visible()),
        Some((1, 40))
    );
    assert!(support::present(cx, win, "b-40"));
}

#[gpui_kit::test]
fn top_lands_on_the_grid_top_and_a_shrink_at_the_bottom_still_draws(cx: &mut TestAppContext) {
    let (win, host) = open(cx, 1200., vec![cards("a", 6, false), cards("b", 121, true)]);
    cx.update(|cx| host.read(cx).page.scroll_to_bottom());
    support::settle(cx, win);
    set(
        cx,
        &host,
        vec![cards("a", 6, false), cards("b", 10, false)],
        Scroll::Keep,
    );
    support::settle(cx, win);
    support::settle(cx, win);
    assert!(
        support::present(cx, win, "b-9"),
        "the shrunk list's last card is drawn"
    );
    // Grown back and scrolled deep, Top lands the page on the grid's top.
    set(
        cx,
        &host,
        vec![cards("a", 6, false), cards("b", 121, true)],
        Scroll::Keep,
    );
    support::settle(cx, win);
    cx.update(|cx| host.read(cx).page.scroll_to_bottom());
    support::settle(cx, win);
    assert!(
        cx.update(|cx| host.read(cx).grid.scrolled_past_top()) > px(1000.),
        "deep"
    );
    set(
        cx,
        &host,
        vec![cards("a", 6, false), cards("b", 121, true)],
        Scroll::Top,
    );
    support::settle(cx, win);
    assert_eq!(
        cx.update(|cx| host.read(cx).grid.scrolled_past_top()),
        px(0.)
    );
    assert_eq!(offset(cx, &host), px(-HEADER));
    assert!(support::present(cx, win, ids::store_section(STORE, "a")));
    // Top with the header in view leaves the page where it is.
    cx.update(|cx| host.read(cx).page.set_offset(point(px(0.), px(-50.))));
    support::settle(cx, win);
    set(
        cx,
        &host,
        vec![cards("a", 6, false), cards("b", 121, true)],
        Scroll::Top,
    );
    support::settle(cx, win);
    assert_eq!(offset(cx, &host), px(-50.));
}
