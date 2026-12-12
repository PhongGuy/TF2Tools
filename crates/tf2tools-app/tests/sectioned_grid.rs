use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyWindowHandle, Context, ElementId, Entity, ListOffset, ListState, SharedString,
    TestAppContext, Window, WindowOptions, div, px, size,
};
use tf2tools_app::ids;
use tf2tools_app::shell::route::Page;
use tf2tools_app::widgets::sectioned_grid::{
    Scroll, SectionLayout, SectionRow, SectionSpec, SectionedGrid, section_rows,
};

use crate::support;
use crate::support::Opened as _;

const STORE: Page = Page::Maps;

type Visible = Vec<(usize, Range<usize>)>;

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

fn table(key: &'static str, len: usize) -> SectionSpec {
    SectionSpec::new(
        key,
        key.to_uppercase(),
        SectionLayout::Table {
            row_height: px(40.),
        },
        len,
    )
    .total(Some(len as u64))
}

pub struct Host {
    pub grid: SectionedGrid,
    pub near_end: Rc<Cell<usize>>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let keys: Vec<SharedString> = self.grid.sections().iter().map(|s| s.key.clone()).collect();
        let empty_keys = keys.clone();
        div().size_full().child(self.grid.render(
            move |section, ix, _, _, _| {
                div()
                    .id(ElementId::Name(format!("{}-{ix}", keys[section]).into()))
                    .test_support()
                    .size_full()
                    .into_any_element()
            },
            move |section, _, _| {
                div()
                    .id(ElementId::Name(
                        format!("{}-empty", empty_keys[section]).into(),
                    ))
                    .test_support()
                    .h(px(20.))
                    .into_any_element()
            },
        ))
    }
}

pub fn open(
    cx: &mut TestAppContext,
    width: f32,
    sections: Vec<SectionSpec>,
) -> (AnyWindowHandle, Entity<Host>) {
    support::init(cx);
    let (win, host) = cx
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, move |_, cx| {
                cx.new(|_| {
                    let near_end = Rc::new(Cell::new(0));
                    let mut grid = SectionedGrid::new(STORE, "test-sections", sections);
                    let counter = Rc::clone(&near_end);
                    grid.on_near_end(move |_| counter.set(counter.get() + 1));
                    Host { grid, near_end }
                })
            })
        })
        .opened(cx)
        .unwrap();
    cx.simulate_window_resize(win, size(px(width), px(900.)));
    support::settle(cx, win);
    (win, host)
}

pub fn list(cx: &mut TestAppContext, host: &Entity<Host>) -> ListState {
    cx.update(|cx| host.read(cx).grid.list_state().clone())
}

pub fn rows(cx: &mut TestAppContext, host: &Entity<Host>) -> usize {
    cx.update(|cx| host.read(cx).grid.rows().len())
}

fn extend(cx: &mut TestAppContext, host: &Entity<Host>, len: usize, more: bool) {
    cx.update(|cx| {
        host.update(cx, |h, cx| {
            h.grid.extend_last(len, more, Some(len as u64));
            cx.notify();
        })
    });
}

#[test]
fn rows_lay_each_section_under_its_header() {
    let sections = [
        cards("a", 6, false),
        cards("b", 5, true),
        table("t", 2),
        cards("e", 0, false),
    ];
    assert_eq!(
        section_rows(&sections, 4),
        vec![
            SectionRow::Header { section: 0 },
            SectionRow::Cards {
                section: 0,
                range: 0..4
            },
            SectionRow::Cards {
                section: 0,
                range: 4..6
            },
            SectionRow::Header { section: 1 },
            SectionRow::Cards {
                section: 1,
                range: 0..4
            },
            SectionRow::Cards {
                section: 1,
                range: 4..5
            },
            SectionRow::Header { section: 2 },
            SectionRow::Table {
                section: 2,
                index: 0
            },
            SectionRow::Table {
                section: 2,
                index: 1
            },
            SectionRow::Header { section: 3 },
            SectionRow::Empty { section: 3 },
        ]
    );
}

#[gpui_kit::test]
fn headers_carry_the_section_title_and_count(cx: &mut TestAppContext) {
    let (win, host) = open(cx, 1200., vec![cards("a", 6, false), cards("b", 61, true)]);
    assert_eq!(cx.update(|cx| host.read(cx).grid.columns()), 4);
    assert_eq!(
        support::label_of(cx, win, ids::store_section(STORE, "a")).as_deref(),
        Some("A")
    );
    assert_eq!(
        support::label_of(cx, win, ids::store_section_count(STORE, "a")).as_deref(),
        Some("6")
    );
    assert_eq!(
        support::label_of(cx, win, ids::store_section_count(STORE, "b")).as_deref(),
        Some("61")
    );
    let a = support::bounds_of(cx, win, ids::store_section(STORE, "a")).unwrap();
    let last_a = support::bounds_of(cx, win, "a-5").unwrap();
    let b = support::bounds_of(cx, win, ids::store_section(STORE, "b")).unwrap();
    assert!(a.origin.y < last_a.origin.y && last_a.origin.y < b.origin.y);
    assert_eq!(
        support::bounds_of(cx, win, "a-0").unwrap().size.height,
        px(100.)
    );
}

#[gpui_kit::test]
fn an_empty_section_draws_its_header_and_the_empty_row(cx: &mut TestAppContext) {
    let (win, _host) = open(cx, 1200., vec![cards("e", 0, false), cards("b", 3, false)]);
    assert!(support::present(cx, win, ids::store_section(STORE, "e")));
    assert!(support::present(cx, win, "e-empty"));
    assert!(support::present(cx, win, "b-2"));
}

// Rows here: A's header and 2 card rows (0..3), B's header (3), B's 31 card rows (4..35);
// B's last row holds card 120 alone at 4 columns, and row 14 (cards 40..44) is mid-list.
fn assert_append_keeps_place(
    cx: &mut TestAppContext,
    scroll: impl FnOnce(&ListState, usize),
    watch: &'static str,
    same_anchor: bool,
) {
    let (win, host) = open(cx, 1200., vec![cards("a", 6, false), cards("b", 121, true)]);
    let state = list(cx, &host);
    scroll(&state, rows(cx, &host));
    support::settle(cx, win);
    let top = state.logical_scroll_top();
    let offset = state.scroll_px_offset_for_scrollbar();
    let watched = support::bounds_of(cx, win, watch).expect("the watched card is drawn");
    let before = rows(cx, &host);
    extend(cx, &host, 181, true);
    support::settle(cx, win);
    assert!(rows(cx, &host) > before, "the append adds rows");
    if same_anchor {
        assert_eq!(state.logical_scroll_top(), top, "the scroll anchor stays");
    }
    assert_eq!(
        state.scroll_px_offset_for_scrollbar(),
        offset,
        "the scroll offset stays"
    );
    assert_eq!(
        support::bounds_of(cx, win, watch),
        Some(watched),
        "the watched card stays put"
    );
}

#[gpui_kit::test]
fn an_append_keeps_a_mid_list_scroll(cx: &mut TestAppContext) {
    assert_append_keeps_place(
        cx,
        |state, _| {
            state.scroll_to(ListOffset {
                item_ix: 14,
                offset_in_item: px(30.),
            })
        },
        "b-41",
        true,
    );
}

#[gpui_kit::test]
fn an_append_keeps_a_scroll_resting_on_the_partial_last_row(cx: &mut TestAppContext) {
    assert_append_keeps_place(
        cx,
        |state, rows| {
            state.scroll_to(ListOffset {
                item_ix: rows - 1,
                offset_in_item: px(0.),
            })
        },
        "b-120",
        false,
    );
}

#[gpui_kit::test]
fn an_append_keeps_a_scroll_to_the_very_end(cx: &mut TestAppContext) {
    assert_append_keeps_place(cx, |state, _| state.scroll_to_end(), "b-120", false);
}

// A page can land before the list has drawn since the scroll: the anchor `scroll_to_end` parks
// at the item count is still unresolved when the splice runs.
#[gpui_kit::test]
fn an_append_in_the_same_frame_as_a_scroll_to_the_end_keeps_the_place(cx: &mut TestAppContext) {
    let (win, host) = open(cx, 1200., vec![cards("a", 6, false), cards("b", 121, true)]);
    let state = list(cx, &host);
    state.scroll_to_end();
    support::settle(cx, win);
    let watched = support::bounds_of(cx, win, "b-120").expect("the last card is drawn");
    cx.update(|cx| {
        host.update(cx, |h, cx| {
            h.grid.list_state().scroll_to_end();
            h.grid.extend_last(181, true, Some(181));
            cx.notify();
        })
    });
    support::settle(cx, win);
    assert_eq!(support::bounds_of(cx, win, "b-120"), Some(watched));
}

#[gpui_kit::test]
fn the_partial_last_row_fills_after_an_append(cx: &mut TestAppContext) {
    let (win, host) = open(cx, 1200., vec![cards("a", 6, false), cards("b", 121, true)]);
    let state = list(cx, &host);
    state.scroll_to(ListOffset {
        item_ix: rows(cx, &host) - 1,
        offset_in_item: px(0.),
    });
    support::settle(cx, win);
    extend(cx, &host, 181, true);
    let lone = support::bounds_of(cx, win, "b-120").unwrap();
    let beside = support::bounds_of(cx, win, "b-121").expect("card 121 joins card 120's row");
    assert_eq!(beside.origin.y, lone.origin.y);
}

#[gpui_kit::test]
fn near_end_fires_once_per_row_count_while_the_last_section_has_more(cx: &mut TestAppContext) {
    let (win, host) = open(cx, 1200., vec![cards("a", 6, false), cards("b", 121, true)]);
    let fired = cx.update(|cx| Rc::clone(&host.read(cx).near_end));
    assert_eq!(fired.get(), 0, "the top of the list is not near its end");
    let state = list(cx, &host);
    state.scroll_to(ListOffset {
        item_ix: rows(cx, &host) - 1,
        offset_in_item: px(0.),
    });
    support::settle(cx, win);
    assert_eq!(fired.get(), 1);
    support::settle(cx, win);
    assert_eq!(
        fired.get(),
        1,
        "a redraw at the same row count does not fire again"
    );
    extend(cx, &host, 181, true);
    state.scroll_to(ListOffset {
        item_ix: rows(cx, &host) - 1,
        offset_in_item: px(0.),
    });
    support::settle(cx, win);
    assert_eq!(fired.get(), 2, "a new row count near the end fires again");
    extend(cx, &host, 241, false);
    state.scroll_to(ListOffset {
        item_ix: rows(cx, &host) - 1,
        offset_in_item: px(0.),
    });
    support::settle(cx, win);
    assert_eq!(
        fired.get(),
        2,
        "a last section with nothing more never asks"
    );
}

#[gpui_kit::test]
fn table_rows_take_the_full_width_at_their_own_height(cx: &mut TestAppContext) {
    let (win, _host) = open(cx, 1200., vec![table("t", 5), cards("g", 8, false)]);
    let row = support::bounds_of(cx, win, "t-0").unwrap();
    let next = support::bounds_of(cx, win, "t-1").unwrap();
    assert_eq!(row.size.height, px(40.));
    assert_eq!(next.origin.y, row.origin.y + px(40.));
    let card = support::bounds_of(cx, win, "g-0").unwrap();
    assert!(row.size.width > card.size.width * 3.);
    assert_eq!(
        support::label_of(cx, win, ids::store_section(STORE, "t")).as_deref(),
        Some("T")
    );
    let cards_header = support::bounds_of(cx, win, ids::store_section(STORE, "g")).unwrap();
    assert!(cards_header.origin.y > support::bounds_of(cx, win, "t-4").unwrap().origin.y);
}

#[gpui_kit::test]
fn a_column_change_rebuilds_the_rows_and_keeps_the_first_visible_card(cx: &mut TestAppContext) {
    let (win, host) = open(cx, 1200., vec![cards("a", 6, false), cards("b", 121, true)]);
    list(cx, &host).scroll_to(ListOffset {
        item_ix: 14,
        offset_in_item: px(0.),
    });
    support::settle(cx, win);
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
fn new_sections_scroll_to_the_top_or_keep_the_place(cx: &mut TestAppContext) {
    let (win, host) = open(cx, 1200., vec![cards("a", 6, false), cards("b", 121, true)]);
    let state = list(cx, &host);
    state.scroll_to(ListOffset {
        item_ix: 14,
        offset_in_item: px(0.),
    });
    support::settle(cx, win);
    let set = |cx: &mut TestAppContext, sections: Vec<SectionSpec>, scroll: Scroll| {
        cx.update(|cx| {
            host.update(cx, |h, cx| {
                h.grid.set_sections(sections, scroll);
                cx.notify();
            })
        })
    };
    set(
        cx,
        vec![cards("a", 6, false), cards("b", 130, true)],
        Scroll::Keep,
    );
    support::settle(cx, win);
    assert_eq!(
        cx.update(|cx| host.read(cx).grid.first_visible()),
        Some((1, 40))
    );
    // The kept item no longer exists; the place clamps into what is left, without a panic.
    set(
        cx,
        vec![cards("a", 2, false), cards("b", 3, false)],
        Scroll::Keep,
    );
    support::settle(cx, win);
    assert!(support::present(cx, win, "b-2"));
    set(
        cx,
        vec![cards("a", 6, false), cards("b", 121, true)],
        Scroll::Top,
    );
    support::settle(cx, win);
    assert_eq!(state.logical_scroll_top(), ListOffset::default());
    assert!(support::present(cx, win, ids::store_section(STORE, "a")));
}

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
    list(cx, &host).scroll_to(ListOffset {
        item_ix: 34,
        offset_in_item: px(0.),
    });
    support::settle(cx, win);
    let at_end = seen.borrow().clone();
    assert_eq!(at_end.len(), 1, "{at_end:?}");
    assert_eq!((at_end[0].0, at_end[0].1.end), (1, 121));
}

#[gpui_kit::test]
fn a_caption_draws_between_its_title_and_first_row(cx: &mut TestAppContext) {
    let captioned = table("serveme", 3).caption(|_| {
        div()
            .id("serveme-caption")
            .test_support()
            .h(px(24.))
            .into_any_element()
    });
    let (win, _host) = open(cx, 1280., vec![captioned, cards("gamebanana", 4, false)]);
    let title = support::bounds_of(cx, win, ids::store_section(STORE, "serveme")).unwrap();
    let caption = support::bounds_of(cx, win, "serveme-caption").unwrap();
    let first = support::bounds_of(cx, win, "serveme-0").unwrap();
    assert!(title.bottom() <= caption.top(), "{title:?} {caption:?}");
    assert!(caption.bottom() <= first.top(), "{caption:?} {first:?}");
    assert!(!support::present(cx, win, "gamebanana-caption"));
}
