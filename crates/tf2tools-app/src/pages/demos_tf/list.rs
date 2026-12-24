//! The Demos.tf page's one scrolling list: the toolbar and column titles as its first item,
//! one row per demo, then a footer that says whether more is loading, nothing was found or
//! the page failed.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::select::Select;
use gpui_kit::component::slider::{Slider, SliderState};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Div, ElementId, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, WeakEntity, Window, canvas, div, list, px,
};
use tf2tools_core::DemosRange;

use super::text::{demo_title, download_text, format_label, loading_text, range_label};
use super::{DemoRow, DemosTfPage};
use crate::i18n::tr;
use crate::ids;
use crate::pages::common::{empty_state_with_action, filter_badge};
use crate::pages::demo_save::{saved_demo, show_saved_demo};
use crate::pages::logs_tf::list::{
    DATE, GAP, LENGTH, MAP, MAX_WIDTH, centred, date_cell, map_cell,
};
use crate::pages::logs_tf::text::{demo_button_label, duration_text};
use crate::store_grid::feed::FeedItem as _;
use crate::widgets::labelled;
use crate::widgets::scroll::scroll_beside;
use crate::widgets::store_error::error_line;
use crate::widgets::tip::tip;

// Column widths beyond the ones shared with logs.tf's rows; ACTIONS fits the row's Download
// and Show file icons, and a running save's percent widens only its own row.
const FORMAT: Pixels = px(88.);
const ACTIONS: Pixels = px(72.);
const TITLE_MIN: Pixels = px(120.);
// The row's horizontal padding, both sides.
const PADDING: Pixels = px(24.);
// The stop labels sit one cell apart, each centred on its thumb stop. The slider's track is
// inset half a cell on both sides, so the end labels fit inside the picker too.
const STOP_CELL: f32 = 68.;
const RANGE_WIDTH: f32 = STOP_CELL * DemosRange::STOPS.len() as f32;
const LABEL_HEIGHT: f32 = 24.;
// Fits the longest format label whole beside the kit's caret and padding.
const FORMAT_SELECT: Pixels = px(176.);
// Fits a long map name such as koth_product_final.
const MAP_INPUT: Pixels = px(176.);

/// How the rows fit the list's width: a narrow list moves format and map under the title,
/// then the date too; title, length and the actions always keep their columns.
#[derive(Clone, Copy)]
pub(super) struct Fit {
    side_columns: bool,
    date_column: bool,
}

impl Fit {
    /// Every column, for a list not laid out yet.
    pub(super) const ALL: Self = Self {
        side_columns: true,
        date_column: true,
    };
}

fn fit(width: Pixels) -> Fit {
    let width = width.min(MAX_WIDTH);
    let dated = DATE + TITLE_MIN + LENGTH + ACTIONS + GAP * 3. + PADDING;
    Fit {
        side_columns: width >= dated + FORMAT + MAP + GAP * 2.,
        date_column: width >= dated,
    }
}

/// The whole list over `page`'s list state: item 0 is the toolbar and column titles, item
/// `n` the demo at `rows[n - 1]`, and the last item the footer. The caller sizes it.
pub(super) fn page_list(page: &DemosTfPage, cx: &mut Context<DemosTfPage>) -> Div {
    let this = cx.entity().downgrade();
    // As on logs.tf, a probe over the list's own box sets the fit from this frame's width just
    // before the rows are built: a resize draws one frame, so last frame's width would stick.
    let fit = Rc::clone(&page.fit);
    let probe = canvas(
        {
            let fit = Rc::clone(&fit);
            move |bounds, _, _| fit.set(self::fit(bounds.size.width))
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full();
    let rows = div().relative().size_full().child(probe).child(
        list(page.list.clone(), move |ix, window, cx| {
            let Some(page) = this.upgrade() else {
                return div().into_any_element();
            };
            let fit = fit.get();
            let item = if ix == 0 {
                // The player chips take listeners, so the top builds inside the page.
                page.update(cx, |page, cx| top(page, fit, window, cx))
            } else {
                let page = page.read(cx);
                match page.feed.items().get(ix - 1) {
                    Some(row) => {
                        let id = row.feed_id();
                        let saving = page.save_progress(id);
                        let saved = saved_demo(id, cx).is_some();
                        demo_row(row, saving, saved, fit, this.clone(), cx)
                    }
                    None => {
                        // Building the footer means it is near the view, so ask for the next
                        // page after this layout; a notify during layout would be dropped.
                        let wants = page.wants_page();
                        let footer = footer(page, this.clone(), cx);
                        if wants {
                            let this = this.clone();
                            cx.defer(move |cx| {
                                let _ = this.update(cx, |page, cx| page.next_page(cx));
                            });
                        }
                        footer
                    }
                }
            };
            centred(item)
        })
        .size_full(),
    );
    scroll_beside(ids::DEMOS_TF_LIST_SCROLLBAR, &page.list, rows)
}

// What the page is, then the format Select, map Input and range picker, the tracked players'
// chips and the column titles in the rows' widths. A narrow list wraps the toolbar instead of
// squeezing it.
fn top(
    page: &DemosTfPage,
    fit: Fit,
    window: &mut Window,
    cx: &mut Context<DemosTfPage>,
) -> AnyElement {
    let format = div()
        .id(ids::DEMOS_TF_FORMAT)
        .test_support()
        .w(FORMAT_SELECT)
        .child(Select::new(&page.format_select).h_9());
    let map = div()
        .id(ids::DEMOS_TF_MAP)
        .test_support()
        .w(MAP_INPUT)
        .child(Input::new(&page.map_input).h_9());
    let tools = h_flex()
        .w_full()
        .flex_wrap()
        .items_start()
        .gap_4()
        .child(format)
        .child(map)
        .child(range_picker(&page.range_slider, cx.entity().downgrade()));
    let info = labelled(
        div()
            .w_full()
            .text_sm()
            .text_color(cx.theme().muted_foreground),
        ids::DEMOS_TF_INFO,
        tr!("demos_tf.info"),
    );
    v_flex()
        .w_full()
        .gap_2()
        .child(info)
        .child(tools)
        .child(chips(page, window, cx))
        .child(column_header(fit, cx))
        .into_any_element()
}

// "Players:", then All and one chip per tracked player, the one the list keeps to selected.
// With nobody tracked a line saying where to add a player stands in for the chips.
fn chips(page: &DemosTfPage, window: &mut Window, cx: &mut Context<DemosTfPage>) -> Div {
    let muted = cx.theme().muted_foreground;
    let title = tr!("demos_tf.players");
    let label = div()
        .id(ids::DEMOS_TF_PLAYERS_LABEL)
        .aria_label(title.clone())
        .test_support()
        .text_sm()
        .font_weight(FontWeight::MEDIUM)
        .text_color(muted)
        .child(title);
    if page.players.is_empty() {
        // The hint takes the row's remaining width, so a long translation wraps under itself.
        return h_flex()
            .w_full()
            .gap_2()
            .items_start()
            .child(label.flex_none())
            .child(labelled(
                div().flex_1().min_w_0().text_sm().text_color(muted),
                ids::DEMOS_TF_PLAYERS_HINT,
                tr!("demos_tf.players_hint"),
            ));
    }
    let row = h_flex().flex_wrap().gap_2().items_center();
    let label = label.tooltip(tip(ids::DEMOS_TF_TIP, tr!("demos_tf.players_tip")));
    let active = page.player();
    let all = filter_badge(
        ids::DEMOS_TF_ALL,
        active.is_none(),
        tr!("demos_tf.all"),
        window,
        cx,
    )
    .on_click(cx.listener(|page, _, _, cx| page.select_player(None, cx)));
    let mut row = row.child(label).child(all);
    for player in &page.players {
        let id = player.steam_id();
        let chip = filter_badge(
            ids::demos_tf_chip(id),
            active == Some(id),
            player.display_name().to_owned(),
            window,
            cx,
        )
        .on_click(cx.listener(move |page, _, _, cx| page.select_player(Some(id), cx)));
        row = row.child(chip);
    }
    row
}

// The slider over its six stop labels, as logs.tf's; a label click picks its stop like a
// release there, and being buttons the labels give the keyboard a way to pick.
fn range_picker(slider: &Entity<SliderState>, page: WeakEntity<DemosTfPage>) -> impl IntoElement {
    let cells = DemosRange::STOPS.iter().enumerate().map(|(i, &range)| {
        let page = page.clone();
        let label = Button::new(ids::demos_tf_range_stop(range))
            .ghost()
            .xsmall()
            .label(range_label(range))
            .on_click(move |_, window, cx| {
                let _ = page.update(cx, |page, cx| page.set_range(range, window, cx));
            });
        // Stop `i` lies `i` cells in from the first label's centre, under the kit's thumb.
        h_flex()
            .absolute()
            .top_0()
            .left(px(STOP_CELL * i as f32))
            .w(px(STOP_CELL))
            .h_full()
            .justify_center()
            .child(label)
    });
    v_flex()
        .w(px(RANGE_WIDTH))
        .gap_1()
        .child(
            div()
                .id(ids::DEMOS_TF_RANGE)
                .aria_label(tr!("demos_tf.range_name"))
                .test_support()
                .px(px(STOP_CELL / 2.))
                .child(Slider::new(slider)),
        )
        .child(
            div()
                .relative()
                .w_full()
                .h(px(LABEL_HEIGHT))
                .text_xs()
                .children(cells),
        )
}

fn column_header(fit: Fit, cx: &App) -> impl IntoElement {
    let cell = |w: Pixels, text: SharedString| div().w(w).flex_none().child(text);
    h_flex()
        .gap(GAP)
        .px_3()
        .py_2()
        .border_b_1()
        .border_color(cx.theme().border)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(cx.theme().muted_foreground)
        .when(fit.date_column, |el| {
            el.child(cell(DATE, tr!("demos_tf.column.date")))
        })
        .child(
            div()
                .flex_1()
                .min_w(TITLE_MIN)
                .child(tr!("demos_tf.column.title")),
        )
        .when(fit.side_columns, |el| {
            el.child(cell(FORMAT, tr!("demos_tf.column.format")))
                .child(cell(MAP, tr!("demos_tf.column.map")))
        })
        .child(cell(LENGTH, tr!("demos_tf.column.length")).text_right())
        .child(div().w(ACTIONS).flex_none())
}

// One demo: date, title, format, map, length, Download and Show file once `saved`, with
// whatever no longer fits beside the title moved under it as one muted line.
fn demo_row(
    row: &DemoRow,
    saving: Option<Option<u8>>,
    saved: bool,
    fit: Fit,
    this: WeakEntity<DemosTfPage>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let demo = &row.demo;
    let id = row.feed_id();
    let title = demo_title(demo.server(), demo.red(), demo.blue());
    let format = format_label(demo.format());
    let public = !demo.url().is_empty();
    let save_page = this.clone();
    let show_page = this;
    // A demo without a file says so in its disabled button's tooltip and name; a running
    // save shows its percent beside the icon.
    let name = if public {
        demo_button_label(saving)
    } else {
        tr!("demos_tf.private")
    };
    let download = Button::new(ids::demos_tf_download(id))
        .outline()
        .icon(IconName::Download)
        .accessibility_label(name.clone())
        .when_some(download_text(saving), |button, percent| {
            button.label(percent)
        })
        .loading(saving.is_some())
        .disabled(!public || saving.is_some())
        .on_click(move |_, window, cx| {
            let _ = save_page.update(cx, |page, cx| page.save(id, window, cx));
        });
    let show_file = saved.then(|| {
        let button = Button::new(ids::demos_tf_show_file(id))
            .outline()
            .icon(IconName::FolderOpen)
            .accessibility_label(tr!("demos_tf.show_file"))
            .on_click(move |_, window, cx| {
                let _ = show_page.update(cx, |_, cx| show_saved_demo(id, window, cx));
            });
        tipped(
            ids::demos_tf_show_file(id),
            tr!("demos_tf.show_file"),
            button,
        )
    });
    let download = tipped(ids::demos_tf_download(id), name, download);
    let under = (!fit.side_columns).then(|| {
        h_flex()
            .gap_2()
            .min_w_0()
            .text_xs()
            .text_color(theme.muted_foreground)
            .when(!fit.date_column, |el| {
                el.child(date_cell(div(), ids::demos_tf_row_date(id), demo.time()))
            })
            .child(labelled(
                div().flex_none().whitespace_nowrap(),
                ids::demos_tf_row_format(id),
                format.clone(),
            ))
            .child(map_cell(
                div().min_w_0(),
                ids::demos_tf_row_map(id),
                demo.map(),
            ))
    });
    h_flex()
        .w_full()
        .gap(GAP)
        .px_3()
        .py_2()
        .text_sm()
        .border_b_1()
        .border_color(theme.border)
        .when(fit.date_column, |el| {
            el.child(date_cell(
                div().w(DATE).flex_none(),
                ids::demos_tf_row_date(id),
                demo.time(),
            ))
        })
        .child(
            v_flex()
                .flex_1()
                .min_w(TITLE_MIN)
                .child(
                    div()
                        .id(ids::demos_tf_row_title(id))
                        .aria_label(SharedString::from(title.clone()))
                        .test_support()
                        .truncate()
                        .tooltip(tip(ids::DEMOS_TF_TIP, title.clone()))
                        .child(title),
                )
                .children(under),
        )
        .when(fit.side_columns, |el| {
            el.child(labelled(
                div().w(FORMAT).flex_none().truncate(),
                ids::demos_tf_row_format(id),
                format,
            ))
            .child(map_cell(
                div().w(MAP).flex_none(),
                ids::demos_tf_row_map(id),
                demo.map(),
            ))
        })
        .child(labelled(
            div().w(LENGTH).flex_none().text_right(),
            ids::demos_tf_row_duration(id),
            duration_text(demo.duration()),
        ))
        .child(
            div()
                .id(ids::demos_tf_actions(id))
                .test_support()
                .min_w(ACTIONS)
                .flex_none()
                .flex()
                .gap_1()
                .child(download)
                .children(show_file),
        )
        .into_any_element()
}

// `button` in a holder showing `text` in GPUI's own tooltip, which the rows' list keeps
// drawing; the button carries the same words as its accessible name.
fn tipped(button_id: ElementId, text: SharedString, button: Button) -> impl IntoElement {
    div()
        .id(ids::demos_tf_tip_holder(&button_id))
        .tooltip(tip(ids::DEMOS_TF_TIP, text))
        .child(button)
}

// What follows the rows: the failed page's error with Retry, Keep looking past the skip
// limit, a loading line, or the empty range's note with a way to look further back.
fn footer(page: &DemosTfPage, this: WeakEntity<DemosTfPage>, cx: &App) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let line = || div().py_4().px_3().text_sm().text_color(muted);
    if let Some(error) = &page.error {
        let retry = move |_: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |page, cx| page.retry(cx));
        };
        return div()
            .py_4()
            .px_3()
            .child(error_line(
                ids::DEMOS_TF_ERROR,
                ids::DEMOS_TF_RETRY,
                error.text(),
                retry,
                cx,
            ))
            .into_any_element();
    }
    if page.stalled {
        let keep = Button::new(ids::DEMOS_TF_KEEP_LOOKING)
            .outline()
            .small()
            .label(tr!("demos_tf.keep_looking"))
            .on_click(move |_, _, cx| {
                let _ = this.update(cx, |page, cx| page.keep_looking(cx));
            });
        return div().py_4().px_3().child(keep).into_any_element();
    }
    // A footer about to page already says so: a footer drawn empty measures zero height at
    // the list's bottom edge, and the list would not draw it again to show what lands.
    if page.feed.is_loading() || page.wants_page() {
        let text = loading_text(page.loading_waited(cx), page.loading_pages());
        return labelled(line(), ids::DEMOS_TF_LOADING, text).into_any_element();
    }
    if page.feed.is_end() && page.feed.items().is_empty() {
        let range = page.range();
        let wider = DemosRange::STOPS
            .iter()
            .skip_while(|stop| **stop != range)
            .nth(1)
            .copied();
        let widen = wider.map(|wider| {
            Button::new(ids::DEMOS_TF_WIDEN)
                .outline()
                .label(tr!("demos_tf.widen"))
                .on_click(move |_, window, cx| {
                    let _ = this.update(cx, |page, cx| page.set_range(wider, window, cx));
                })
                .into_any_element()
        });
        return div()
            .pt_4()
            .child(empty_state_with_action(
                ids::DEMOS_TF_EMPTY,
                IconName::Clapperboard,
                tr!("demos_tf.empty"),
                None,
                tr!("demos_tf.empty_hint"),
                widen,
                cx,
            ))
            .into_any_element();
    }
    div().into_any_element()
}
