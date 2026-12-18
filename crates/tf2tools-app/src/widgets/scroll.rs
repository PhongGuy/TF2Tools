//! The one scroll area every scrolling page and panel shares: content with a vertical scrollbar
//! laid over its right edge, always drawn while the content overflows so the player sees there
//! is more below.

use gpui_kit::component::scroll::{ScrollableMask, Scrollbar, ScrollbarHandle, ScrollbarMode};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Axis, Div, ElementId, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, RenderOnce, ScrollHandle, Stateful,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, canvas, div, px,
};

/// The width of the bar's track, drawn at the right edge of its holder.
pub const BAR_WIDTH: Pixels = px(16.);

/// Wraps `content`, which tracks `handle` and scrolls itself, with a scrollbar over its right
/// edge. The bar's holder carries `bar_id` and spans the area. The caller sizes the returned
/// wrapper as it would have sized `content`, and keeps `handle` in its entity across frames.
pub fn scroll_area<H: ScrollbarHandle + Clone>(
    bar_id: impl Into<ElementId>,
    handle: &H,
    content: impl IntoElement,
) -> Div {
    v_flex()
        .relative()
        .child(content)
        .child(bar(bar_id, handle, div().absolute().inset_0()))
}

/// Like `scroll_area`, with the bar in a `BAR_WIDTH` gutter just right of `content`, for a
/// list whose rows fill its width. The gutter lies outside the wrapper, in the page padding.
pub fn scroll_beside<H: ScrollbarHandle + Clone>(
    bar_id: impl Into<ElementId>,
    handle: &H,
    content: impl IntoElement,
) -> Div {
    let holder = div()
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .right(-BAR_WIDTH);
    v_flex()
        .relative()
        .child(content)
        .child(bar(bar_id, handle, holder))
}

// Fills the placed `holder` with the bar, which draws its track at the holder's right edge.
fn bar<H: ScrollbarHandle + Clone>(
    bar_id: impl Into<ElementId>,
    handle: &H,
    holder: Div,
) -> impl IntoElement {
    holder.id(bar_id.into()).test_support().child(
        Scrollbar::vertical(handle)
            .mode(ScrollbarMode::Always)
            .viewport_from_layout(),
    )
}

/// A full-width box that scrolls `content` sideways, for a table wider than the window. It
/// takes only horizontal wheel input (a trackpad swipe, shift+wheel), so a plain wheel over it
/// scrolls the page around it. While the content overflows, the bar stays drawn as a hint in a
/// strip of its own under the content. The box carries `id` and keeps its offset under that id.
pub fn sideways(id: impl Into<ElementId>, content: impl IntoElement) -> Sideways {
    let id = id.into();
    Sideways {
        offset_key: id.clone(),
        id,
        content: content.into_any_element(),
        pinned: None,
    }
}

/// The element `sideways` builds.
#[derive(IntoElement)]
pub struct Sideways {
    id: ElementId,
    offset_key: ElementId,
    content: AnyElement,
    pinned: Option<ScrollHandle>,
}

impl Sideways {
    /// Keeps the offset under `key` instead of the box's id, so every box given the same key
    /// scrolls as one: a table split into parts keeps its columns lined up. Each box still
    /// shows its own bar strip, and the shared offset is clamped to the smallest part's maximum.
    pub fn shared(mut self, key: impl Into<ElementId>) -> Self {
        self.offset_key = key.into();
        self
    }

    /// Scrolls only the `scrolled_part`s inside the content, which stays unclipped so the
    /// cells before each part keep their place. The parts track `handle`, which the caller
    /// keeps across frames. The strip and the wheel handling work as without it; the bar lies
    /// under the parts only, as wide as what it scrolls.
    pub fn pinned(mut self, handle: &ScrollHandle) -> Self {
        self.pinned = Some(handle.clone());
        self
    }
}

/// The scrolling end of one row in a `pinned` sideways box: as wide as its one child, a
/// `flex_none` line of cells, until the row runs out of room; then it shrinks and clips the
/// line, moved by `handle`'s offset. Rows built alike keep their columns lined up, since they
/// share the offset. The part carries `id`, which must be unique within its row.
pub fn scrolled_part(id: impl Into<ElementId>, handle: &ScrollHandle) -> Stateful<Div> {
    // A flex box, so the line keeps its own width for the handle to measure the overflow by.
    div()
        .id(id.into())
        .flex()
        .min_w_0()
        .overflow_hidden()
        .track_scroll(handle)
}

impl RenderOnce for Sideways {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // The offset lives under the shared key; whether the content overflows is each box's
        // own, since parts of a split table can differ in width.
        let pinned = self.pinned.is_some();
        let handle = self.pinned.unwrap_or_else(|| {
            window
                .use_keyed_state(self.offset_key.clone(), cx, |_, _| ScrollHandle::default())
                .read(cx)
                .clone()
        });
        let state = window.use_keyed_state((self.id.clone(), "overflows"), cx, |_, _| false);
        let overflows = *state.read(cx);
        // Overflow is known only once the area is laid out, so a probe after it records any
        // change and redraws, opening or closing the bar's strip a frame later.
        let probe = {
            let handle = handle.clone();
            canvas(
                move |_, window, cx| {
                    let now = handle.max_offset().x > px(0.);
                    if now != overflows {
                        state.update(cx, |s, _| *s = now);
                        window.refresh();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_0()
        };
        // The bar measures its reach by the room it is given, so in a pinned box it lies under
        // the scrolled parts only. Their edges are known once laid out, so a second probe
        // over the whole box records how far in they sit and redraws on a change.
        let inset = pinned.then(|| {
            let state =
                window.use_keyed_state((self.id.clone(), "inset"), cx, |_, _| (px(0.), px(0.)));
            let was = *state.read(cx);
            let handle = handle.clone();
            let probe = canvas(
                move |bounds, window, cx| {
                    let part = handle.bounds();
                    let now = (part.left() - bounds.left(), bounds.right() - part.right());
                    if now != was {
                        state.update(cx, |s, _| *s = now);
                        window.refresh();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0();
            (was, probe)
        });
        let (bar_inset, inset_probe) = inset.unzip();
        // The kit's `overflow_x_scrollbar` turns a plain wheel into sideways scrolling, which
        // traps the page. A horizontal mask beside a clipped area, as the kit's own markdown
        // tables use, consumes only horizontal-dominant deltas and lets the rest bubble.
        div()
            .id(self.id.clone())
            .test_support()
            .relative()
            .w_full()
            .when(overflows, |el| el.pb(BAR_WIDTH))
            .child(if pinned {
                // The scrolled parts inside the content clip and move themselves.
                div().w_full().child(self.content).into_any_element()
            } else {
                h_flex()
                    .id((self.id.clone(), "area"))
                    .w_full()
                    .overflow_hidden()
                    .track_scroll(&handle)
                    .child(div().flex_none().min_w_full().child(self.content))
                    .into_any_element()
            })
            .child(probe)
            .children(inset_probe)
            .child(ScrollableMask::new(Axis::Horizontal, &handle).id(self.id))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .when_some(bar_inset, |el, (left, right)| el.left(left).right(right))
                    .child(
                        Scrollbar::horizontal(&handle)
                            .mode(ScrollbarMode::Always)
                            .viewport_from_layout(),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AnyWindowHandle, AppContext as _, Bounds, Context, InputEvent as _, MouseButton,
        MouseDownEvent, MouseMoveEvent, MouseUpEvent, Render, ScrollDelta, ScrollEvent,
        TestAppContext, WindowOptions, point,
    };

    const ROWS: [(&str, &str, &str); 2] =
        [("row-a", "pin-a", "cell-a"), ("row-b", "pin-b", "cell-b")];
    const BOX: Pixels = px(600.);
    const PIN: Pixels = px(100.);

    // Two rows in one pinned box `BOX` wide, each a `PIN` cell before a cell `wide` across.
    struct Table {
        handle: ScrollHandle,
        wide: Pixels,
    }

    impl Render for Table {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let rows = ROWS.map(|(row, pin, cell)| {
                let wide = div().id(cell).test_support().w(self.wide).h(px(20.));
                h_flex()
                    .id(row)
                    .w_full()
                    .child(div().id(pin).test_support().flex_none().w(PIN).h(px(20.)))
                    .child(
                        scrolled_part("part", &self.handle).child(h_flex().flex_none().child(wide)),
                    )
            });
            let table = sideways("table", v_flex().w_full().children(rows)).pinned(&self.handle);
            div().w(BOX).child(table)
        }
    }

    fn open(cx: &mut TestAppContext, wide: Pixels) -> (AnyWindowHandle, ScrollHandle) {
        cx.update(crate::init);
        let handle = ScrollHandle::new();
        let table = handle.clone();
        let opening = cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, move |_, cx| {
                cx.new(|_| Table {
                    handle: table,
                    wide,
                })
            })
        });
        let win = cx.foreground_executor().block_test(opening).unwrap().0;
        (win, handle)
    }

    fn settle(cx: &mut TestAppContext, win: AnyWindowHandle) {
        for _ in 0..3 {
            cx.run_until_parked();
            cx.update_window(win, |_, w, cx| {
                w.render_frame(cx);
                w.simulate_next_frame(cx);
            })
            .unwrap();
        }
    }

    // Each row's pinned cell and scrolled cell.
    fn cells(
        cx: &mut TestAppContext,
        win: AnyWindowHandle,
    ) -> Vec<(Bounds<Pixels>, Bounds<Pixels>)> {
        settle(cx, win);
        cx.update_window(win, |_, w, _| {
            let of = |id: &'static str| w.try_find(id).expect(id).bounds();
            ROWS.map(|(_, pin, cell)| (of(pin), of(cell))).to_vec()
        })
        .unwrap()
    }

    fn wheel(cx: &mut TestAppContext, win: AnyWindowHandle, x: Pixels, by: Pixels) {
        let wheel = ScrollEvent {
            position: point(x, px(10.)),
            delta: ScrollDelta::Pixels(point(by, px(0.))),
            ..Default::default()
        };
        cx.update_window(win, |_, w, cx| {
            let _ = w.dispatch_event(wheel.to_platform_input(), cx);
        })
        .unwrap();
    }

    // Presses on the bar just right of the pinned cells, where its thumb starts, drags far
    // past the box's right edge and lets go.
    fn drag_the_bar_to_its_end(cx: &mut TestAppContext, win: AnyWindowHandle) {
        settle(cx, win);
        let table = cx
            .update_window(win, |_, w, _| {
                w.try_find("table").expect("the box").bounds()
            })
            .unwrap();
        let from = point(PIN + px(4.), table.bottom() - BAR_WIDTH / 2.);
        let to = point(from.x + px(3000.), from.y);
        cx.update_window(win, |_, w, cx| {
            let hover = MouseMoveEvent {
                position: from,
                ..Default::default()
            };
            let _ = w.dispatch_event(hover.to_platform_input(), cx);
            let down = MouseDownEvent {
                position: from,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            };
            let _ = w.dispatch_event(down.to_platform_input(), cx);
            let drag = MouseMoveEvent {
                position: to,
                pressed_button: Some(MouseButton::Left),
                ..Default::default()
            };
            let _ = w.dispatch_event(drag.to_platform_input(), cx);
            let up = MouseUpEvent {
                position: to,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            };
            let _ = w.dispatch_event(up.to_platform_input(), cx);
        })
        .unwrap();
        settle(cx, win);
    }

    #[gpui_kit::test]
    fn a_pinned_box_scrolls_the_scrolled_parts_as_one_and_leaves_the_rest(cx: &mut TestAppContext) {
        let (win, _handle) = open(cx, px(5000.));
        let before = cells(cx, win);
        wheel(cx, win, px(200.), px(-300.));
        let after = cells(cx, win);
        for (was, now) in before.iter().zip(&after) {
            assert_eq!(now.0.left(), was.0.left(), "the pinned cell moved");
            assert_eq!(now.1.left(), was.1.left() - px(300.), "the scrolled cell");
            assert_eq!(was.1.left(), was.0.right(), "the cell starts after its pin");
        }
        // A sideways wheel over a pinned cell scrolls the table too: the whole box takes it.
        wheel(cx, win, PIN / 2., px(-100.));
        for (was, now) in before.iter().zip(&cells(cx, win)) {
            assert_eq!(now.0.left(), was.0.left(), "the pinned cell moved");
            assert_eq!(now.1.left(), was.1.left() - px(400.), "the scrolled cell");
        }
    }

    #[gpui_kit::test]
    fn a_pinned_box_s_bar_drags_to_the_last_of_the_scrolled_part(cx: &mut TestAppContext) {
        let (win, handle) = open(cx, px(5000.));
        drag_the_bar_to_its_end(cx, win);
        assert_eq!(handle.max_offset().x, px(5000.) - (BOX - PIN));
        assert_eq!(handle.offset().x, -handle.max_offset().x, "the bar's reach");
    }

    #[gpui_kit::test]
    fn a_pinned_box_shows_its_bar_for_an_overflow_smaller_than_the_pinned_cells(
        cx: &mut TestAppContext,
    ) {
        let (win, handle) = open(cx, BOX - PIN + px(50.));
        drag_the_bar_to_its_end(cx, win);
        assert_eq!(handle.max_offset().x, px(50.));
        assert_eq!(handle.offset().x, px(-50.), "no bar to drag");
    }
}
