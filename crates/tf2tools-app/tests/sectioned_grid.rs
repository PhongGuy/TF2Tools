use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyWindowHandle, Context, ElementId, Entity, SharedString, TestAppContext, Window,
    WindowOptions, div, px, size,
};
use tf2tools_app::ids;
use tf2tools_app::shell::route::Page;
use tf2tools_app::widgets::sectioned_grid::{
    SectionLayout, SectionRow, SectionSpec, SectionedGrid, section_rows,
};

use crate::support;
use crate::support::Opened as _;

const STORE: Page = Page::Maps;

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
                cx.new(|_| Host {
                    grid: SectionedGrid::new(STORE, "test-sections", sections),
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
