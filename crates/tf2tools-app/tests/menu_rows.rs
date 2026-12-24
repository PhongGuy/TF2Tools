//! The rows of a dropdown menu beside its scrollbar.

use crate::support;

use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::component::{IndexPath, Sizable as _, Size};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Context, ElementId, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, Styled as _, TestAppContext,
    TestSupportExt as _, Window, WindowOptions, div, px, size,
};
use tf2tools_app::ids;
use tf2tools_app::widgets::label_option::LabelOption;
use tf2tools_app::widgets::menu_rows::MenuRows;
use tf2tools_app::widgets::scroll::BAR_WIDTH;
use tf2tools_core::{DraftItem, ProfileDraft, Provenance, SlotMode};

type Rows = MenuRows<LabelOption>;

const BOX: &str = "menu-box";
// The kit's tick is 12 px wide, 4 px after the row's text.
const TICK_REACH: Pixels = px(16.);
const NAMES: [&str; 14] = [
    "Row 1 with a name far too long to fit the menu",
    "Row 2 with a name far too long to fit the menu",
    "Row 3 with a name far too long to fit the menu",
    "Row 4 with a name far too long to fit the menu",
    "Row 5 with a name far too long to fit the menu",
    "Row 6 with a name far too long to fit the menu",
    "Row 7 with a name far too long to fit the menu",
    "Row 8 with a name far too long to fit the menu",
    "Row 9 with a name far too long to fit the menu",
    "Row 10 with a name far too long to fit the menu",
    "Row 11 with a name far too long to fit the menu",
    "Row 12 with a name far too long to fit the menu",
    "Row 13 with a name far too long to fit the menu",
    "Row 14 with a name far too long to fit the menu",
];

struct Menu {
    state: Entity<SelectState<Rows>>,
    size: Size,
}

impl Render for Menu {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let select = Select::new(&self.state).with_size(self.size);
        // Clear of the window's edges, which would push the menu off its box.
        div()
            .size_full()
            .p(px(20.))
            .child(div().id(BOX).test_support().w(px(260.)).child(select))
    }
}

/// Opens a menu of the first `count` names with row `chosen` picked, in a window `tall` px tall.
fn open(
    cx: &mut TestAppContext,
    count: usize,
    chosen: usize,
    size_: Size,
    tall: f32,
) -> AnyWindowHandle {
    cx.update(tf2tools_app::init);
    let opening = cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
            let rows = LabelOption::all(BOX, NAMES[..count].iter().copied());
            let picked = Some(IndexPath::default().row(chosen));
            let state = cx.new(|cx| SelectState::new(Rows::from(rows), picked, window, cx));
            cx.new(|_| Menu { state, size: size_ })
        })
    });
    let win = cx.foreground_executor().block_test(opening).unwrap().0;
    cx.simulate_window_resize(win, size(px(800.), px(tall)));
    support::settle(cx, win);
    support::click_id(cx, win, BOX);
    support::settle(cx, win);
    win
}

fn row(cx: &mut TestAppContext, win: AnyWindowHandle, ix: usize) -> Bounds<Pixels> {
    let id: ElementId = ids::select_option(BOX, NAMES[ix]);
    support::bounds_of(cx, win, id).unwrap_or_else(|| panic!("row {ix} is not drawn"))
}

/// Where the bar's track starts, at the right edge of the menu under `BOX`.
fn bar_left(cx: &mut TestAppContext, win: AnyWindowHandle) -> Pixels {
    support::bounds_of(cx, win, BOX).unwrap().right() - BAR_WIDTH
}

fn assert_clear(cx: &mut TestAppContext, win: AnyWindowHandle, ix: usize) {
    let (text, bar) = (row(cx, win, ix), bar_left(cx, win));
    assert!(
        text.right() + TICK_REACH <= bar,
        "row {ix}'s text {text:?} and its tick reach under the bar at {bar:?}"
    );
    let tick = support::bounds_of(cx, win, ids::MENU_TICK).expect("the choice's tick");
    assert!(
        text.right() <= tick.left() && tick.right() <= bar,
        "the tick {tick:?} runs into {text:?} or the bar at {bar:?}"
    );
}

#[gpui_kit::test]
fn a_scrolling_menu_keeps_its_rows_clear_of_the_bar(cx: &mut TestAppContext) {
    for size in [Size::Small, Size::Medium] {
        let win = open(cx, NAMES.len(), 1, size, 800.);
        assert_clear(cx, win, 1);
    }
}

#[gpui_kit::test]
fn a_menu_opened_at_its_last_row_keeps_clear_of_the_bar(cx: &mut TestAppContext) {
    let last = NAMES.len() - 1;
    let win = open(cx, NAMES.len(), last, Size::Medium, 800.);
    assert_clear(cx, win, last);
}

#[gpui_kit::test]
fn a_menu_cut_short_by_the_window_keeps_clear_of_the_bar(cx: &mut TestAppContext) {
    let win = open(cx, 6, 0, Size::Medium, 150.);
    assert_clear(cx, win, 0);
}

#[gpui_kit::test]
fn a_short_menu_keeps_the_kits_layout(cx: &mut TestAppContext) {
    // The list's padding 4, the row's 7, then the tick's 16.
    let win = open(cx, 4, 1, Size::Medium, 800.);
    let right = support::bounds_of(cx, win, BOX).unwrap().right();
    for ix in 0..4 {
        assert_eq!(right - row(cx, win, ix).right(), px(27.), "row {ix}");
    }
    // The kit draws the short menu's tick itself.
    assert!(!support::present(cx, win, ids::MENU_TICK));
}

#[gpui_kit::test]
fn a_dozen_killsounds_leave_the_tick_clear_of_the_bar(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, support::graphics::found(&env));
    let seeded = support::profiles::seed(&s, &env);
    for i in 0..12 {
        let name = format!("Chime {i:02}");
        let path = env.tmp.path().join(format!("{name}.wav"));
        std::fs::write(&path, support::wav_bytes()).unwrap();
        (s.services.library)
            .import_sound(&path, &name, Provenance::Local)
            .unwrap();
    }
    let picks = (None, Some(DraftItem::Pick(seeded.bell.id().clone())));
    let draft = ProfileDraft::new("Bells").with_sounds(SlotMode::Set(picks));
    let profile = s.services.library.create_profile(&draft).unwrap();
    let page = support::profiles::page(cx, &s);
    support::profiles::edit(cx, &s, &page, profile.id());
    support::wait_real(cx, "the sound rows", |cx| {
        support::present(cx, s.win, ids::PROFILE_SOUND_KILL)
    });
    support::click_id(cx, s.win, ids::PROFILE_SOUND_KILL);
    support::settle(cx, s.win);
    let tick = support::bounds_of(cx, s.win, ids::MENU_TICK).expect("the choice's tick");
    let menu = support::bounds_of(cx, s.win, ids::PROFILE_SOUND_KILL).unwrap();
    assert!(
        tick.left() > menu.center().x && tick.right() <= menu.right() - BAR_WIDTH,
        "the tick {tick:?} is under the bar at the right of {menu:?}"
    );
}

#[test]
fn every_menu_of_the_app_uses_these_rows() {
    fn check(dir: &std::path::Path) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                check(&path);
            } else {
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                assert!(
                    !text.contains("SelectState<Vec<"),
                    "{path:?} has a menu whose tick the scrollbar can cover"
                );
            }
        }
    }
    check(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"));
}
