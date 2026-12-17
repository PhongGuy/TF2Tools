use crate::support;
use crate::support::Opened as _;

use gpui_kit::component::v_flex;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Context, ElementId, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, ScrollHandle, StatefulInteractiveElement as _,
    Styled as _, TestAppContext, TestSupportExt as _, Window, WindowBounds, WindowOptions, div,
    point, px, size,
};
use support::scroll::{
    assert_bar_beside, assert_bar_on_right_edge, assert_clear_of_bar, assert_track_scrolls,
    assert_track_scrolls_virtual, bounds, press_track_foot,
};
use tf2tools_app::ids;
use tf2tools_app::pages::profiles::probe::Tf2Probe;
use tf2tools_app::services::Tf2State;
use tf2tools_app::shell::route::Page;
use tf2tools_app::widgets::card_grid::CardGrid;
use tf2tools_app::widgets::scroll::{BAR_WIDTH, scroll_area, sideways};
use tf2tools_core::{
    GbId, LogLevel, NewLogEntry, ProfileDraft, Provenance, StoreItemId, StoreKind, Tf2Install,
};

const LIST: &str = "probe-list";
const BAR: &str = "probe-bar";

/// A list of `rows` 40 px rows in the shared scroll area.
struct Rows {
    scroll: ScrollHandle,
    rows: usize,
}

impl Render for Rows {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let list = v_flex()
            .id(LIST)
            .test_support()
            .size_full()
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .children((0..self.rows).map(|ix| {
                div()
                    .id(("probe-row", ix))
                    .test_support()
                    .flex_none()
                    .h(px(40.))
                    .child(format!("row {ix}"))
            }));
        scroll_area(BAR, &self.scroll, list).size_full()
    }
}

fn rows_window(cx: &mut TestAppContext, rows: usize) -> AnyWindowHandle {
    support::init(cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: point(px(0.), px(0.)),
            size: size(px(400.), px(300.)),
        })),
        ..WindowOptions::default()
    };
    cx.update(|cx| {
        gpui_kit::open_window(options, cx, move |_, cx| {
            cx.new(|_| Rows {
                scroll: ScrollHandle::new(),
                rows,
            })
        })
    })
    .opened(cx)
    .unwrap()
    .0
}

#[gpui_kit::test]
fn an_overflowing_area_shows_a_bar_on_its_right_edge(cx: &mut TestAppContext) {
    let win = rows_window(cx, 30);
    assert_bar_on_right_edge(cx, win, LIST, BAR);
    let last = ElementId::from(("probe-row", 29usize));
    assert_track_scrolls(cx, win, LIST, last.clone());
    let (list, last) = (bounds(cx, win, LIST), bounds(cx, win, last));
    assert!(
        last.bottom() <= list.bottom() + px(1.),
        "{last:?} not in {list:?}"
    );
}

#[gpui_kit::test]
fn an_area_that_fits_stays_put(cx: &mut TestAppContext) {
    let win = rows_window(cx, 2);
    assert_bar_on_right_edge(cx, win, LIST, BAR);
    let first = ElementId::from(("probe-row", 0usize));
    let before = bounds(cx, win, first.clone());
    press_track_foot(cx, win, LIST);
    assert_eq!(bounds(cx, win, first), before);
}

fn found(env: &support::Env) -> Tf2State {
    Tf2State::Found(Tf2Install::from_path(&env.game).unwrap())
}

fn resize(cx: &mut TestAppContext, s: &support::ShellWindow, w: f32, h: f32) {
    cx.simulate_window_resize(s.win, size(px(w), px(h)));
    support::settle(cx, s.win);
}

fn open(cx: &mut TestAppContext, s: &support::ShellWindow, page: Page) {
    support::click_id(cx, s.win, ids::nav(page));
    support::settle(cx, s.win);
}

#[gpui_kit::test]
fn the_settings_page_shows_a_bar(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    resize(cx, &s, 800., 600.);
    open(cx, &s, Page::Settings);
    let page = cx.update(|cx| s.shell.read(cx).settings_page()).unwrap();
    support::wait_real(cx, "settings to load", |cx| {
        cx.update(|cx| page.read(cx).is_loaded())
    });
    let area = ids::page(Page::Settings);
    assert_bar_on_right_edge(cx, s.win, area.clone(), ids::page_scrollbar(Page::Settings));
    assert_track_scrolls(cx, s.win, area, ids::SETTINGS_NOTICES);
}

#[gpui_kit::test]
fn the_licence_notices_show_a_bar(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    open(cx, &s, Page::Settings);
    let page = cx.update(|cx| s.shell.read(cx).settings_page()).unwrap();
    support::wait_real(cx, "settings to load", |cx| {
        cx.update(|cx| page.read(cx).is_loaded())
    });
    cx.update_window(s.win, |_, w, cx| {
        let down = gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-4000.)));
        w.scroll(ids::page(Page::Settings), down, cx)
    })
    .unwrap();
    support::click_id(cx, s.win, ids::SETTINGS_NOTICES);
    let view = ids::SETTINGS_NOTICES_VIEW;
    assert_bar_on_right_edge(cx, s.win, view, ids::SETTINGS_NOTICES_SCROLLBAR);
    let first = tf2tools_app::notices::all()[0].file().to_owned();
    assert_track_scrolls_virtual(cx, s.win, view, ids::settings_notice(&first));
}

#[gpui_kit::test]
fn the_crosshairs_page_shows_a_bar(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    resize(cx, &s, 800., 600.);
    open(cx, &s, Page::Crosshairs);
    let page = cx.update(|cx| s.shell.read(cx).crosshairs_page()).unwrap();
    support::wait_real(cx, "Crosshairs to load", |cx| {
        cx.update(|cx| page.read(cx).is_loaded())
    });
    let area = ids::page(Page::Crosshairs);
    assert_bar_on_right_edge(
        cx,
        s.win,
        area.clone(),
        ids::page_scrollbar(Page::Crosshairs),
    );
    assert_track_scrolls(cx, s.win, area, ids::CROSSHAIRS_BACKGROUND);
}

#[gpui_kit::test]
fn the_addons_page_shows_a_bar(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    open(cx, &s, Page::Addons);
    let page = cx.update(|cx| s.shell.read(cx).addons_page()).unwrap();
    support::wait_real(cx, "Addons to load", |cx| {
        cx.update(|cx| page.read(cx).is_loaded())
    });
    // Short enough that the empty library's card runs past the page; the sidebar then hides
    // its lower links, so the page opens first.
    resize(cx, &s, 800., 300.);
    let area = ids::page(Page::Addons);
    assert_bar_on_right_edge(cx, s.win, area.clone(), ids::page_scrollbar(Page::Addons));
    assert_track_scrolls(cx, s.win, area, ids::ADDONS_BROWSE);
}

#[gpui_kit::test]
fn the_crosshair_maker_panel_shows_a_bar(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, Tf2State::Missing { saved: None });
    open(cx, &s, Page::CrosshairMaker);
    resize(cx, &s, 800., 400.);
    let panel = ids::CROSSHAIR_MAKER_PANEL;
    assert_bar_on_right_edge(cx, s.win, panel, ids::CROSSHAIR_MAKER_PANEL_SCROLLBAR);
    assert_track_scrolls(cx, s.win, panel, ids::CROSSHAIR_MAKER_COLOR_HINT);
}

#[gpui_kit::test]
fn the_crosshair_maker_panel_keeps_its_controls_clear_of_the_bar(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, Tf2State::Missing { saved: None });
    open(cx, &s, Page::CrosshairMaker);
    resize(cx, &s, 800., 400.);
    let panel = support::bounds_of(cx, s.win, ids::CROSSHAIR_MAKER_PANEL).expect("the panel");
    let name = support::bounds_of(cx, s.win, ids::CROSSHAIR_MAKER_NAME).expect("the name field");
    assert!(
        name.right() <= panel.right() - px(12.),
        "the name field ends at {:?}, under the bar at the panel's edge {:?}",
        name.right(),
        panel.right()
    );
}

// The opacity handle is centred on the track's end, so it spills half its 16 px plus a 3 px
// hover ring past the track; that spill must stay inside the panel and clear of the bar.
#[gpui_kit::test]
fn the_opacity_handle_stays_whole_at_both_ends(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, Tf2State::Missing { saved: None });
    open(cx, &s, Page::CrosshairMaker);
    resize(cx, &s, 1280., 800.);
    let panel = support::bounds_of(cx, s.win, ids::CROSSHAIR_MAKER_PANEL).expect("the panel");
    let track = support::bounds_of(cx, s.win, ids::CROSSHAIR_MAKER_OPACITY).expect("the slider");
    let spill = px(11.);
    assert!(
        track.left() - spill >= panel.left(),
        "at 1% the handle starts at {:?}, left of the panel at {:?}",
        track.left() - spill,
        panel.left()
    );
    assert!(
        track.right() + spill <= panel.right() - px(12.),
        "at 100% the handle ends at {:?}, under the bar at the panel's edge {:?}",
        track.right() + spill,
        panel.right()
    );
}

/// Opens Logs over one entry with `lines` lines of details and expands them.
fn expanded_details(cx: &mut TestAppContext, s: &support::ShellWindow, lines: usize) -> i64 {
    let details: Vec<String> = (0..lines).map(|ix| format!("line {ix}")).collect();
    s.services
        .activity
        .append(
            &NewLogEntry::new(LogLevel::Error, "store", "download", "failed")
                .with_details(details.join("\n")),
        )
        .unwrap();
    let id = support::log_rows(&s.services)[0].id();
    open(cx, s, Page::Logs);
    let page = cx.update(|cx| s.shell.read(cx).logs_page()).unwrap();
    support::wait_real(cx, "logs to load", |cx| {
        cx.update(|cx| page.read(cx).is_loaded())
    });
    support::click_id(cx, s.win, ids::log_details_toggle(id));
    id
}

#[gpui_kit::test]
fn long_log_details_show_a_bar(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, Tf2State::Missing { saved: None });
    let id = expanded_details(cx, &s, 40);
    let details = bounds(cx, s.win, ids::log_details(id));
    assert_eq!(details.size.height, px(192.), "the box keeps its cap");
    assert_bar_on_right_edge(
        cx,
        s.win,
        ids::log_details(id),
        ids::log_details_scrollbar(id),
    );
}

#[gpui_kit::test]
fn short_log_details_keep_their_height(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, Tf2State::Missing { saved: None });
    let id = expanded_details(cx, &s, 2);
    let details = bounds(cx, s.win, ids::log_details(id));
    assert!(details.size.height < px(192.), "{details:?}");
    assert_bar_on_right_edge(
        cx,
        s.win,
        ids::log_details(id),
        ids::log_details_scrollbar(id),
    );
}

const GRID: &str = "probe-grid";

/// A four-column store grid of `cards` 120 px cards in a scrolling page with the shell's padding.
struct Grid {
    grid: CardGrid,
    page: ScrollHandle,
    cards: usize,
}

impl Render for Grid {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("probe-page")
            .test_support()
            .size_full()
            .track_scroll(&self.page)
            .overflow_y_scroll()
            .p(tf2tools_app::shell::CONTENT_PADDING)
            .child(self.grid.render(self.cards, px(120.), |ix, _, _| {
                div()
                    .id(("probe-card", ix))
                    .test_support()
                    .size_full()
                    .into_any_element()
            }))
    }
}

fn grid_window(cx: &mut TestAppContext, cards: usize) -> AnyWindowHandle {
    support::init(cx);
    cx.update(|cx| {
        gpui_kit::open_window(support::window_options(), cx, move |_, cx| {
            let page = ScrollHandle::new();
            cx.new(|_| Grid {
                grid: CardGrid::store(GRID, 4).in_page(page.clone()),
                page,
                cards,
            })
        })
    })
    .opened(cx)
    .unwrap()
    .0
}

#[gpui_kit::test]
fn a_card_grid_draws_no_bar_of_its_own_and_moves_with_its_page(cx: &mut TestAppContext) {
    let win = grid_window(cx, 200);
    assert!(!support::present(cx, win, ids::grid_scrollbar(GRID)));
    let before = bounds(cx, win, ("probe-card", 0usize));
    cx.update_window(win, |_, w, cx| {
        w.scroll(
            "probe-page",
            gpui_kit::ScrollDelta::Lines(point(0., -3.)),
            cx,
        )
    })
    .unwrap();
    support::settle(cx, win);
    let after = bounds(cx, win, ("probe-card", 0usize));
    assert!(
        after.top() < before.top() - px(20.),
        "{before:?} -> {after:?}"
    );
}

#[gpui_kit::test]
fn a_card_grid_that_fits_its_page_stays_put(cx: &mut TestAppContext) {
    let win = grid_window(cx, 2);
    assert!(!support::present(cx, win, ids::grid_scrollbar(GRID)));
    let before = bounds(cx, win, ("probe-card", 0usize));
    cx.update_window(win, |_, w, cx| {
        w.scroll(
            "probe-page",
            gpui_kit::ScrollDelta::Lines(point(0., -3.)),
            cx,
        )
    })
    .unwrap();
    support::settle(cx, win);
    assert_eq!(bounds(cx, win, ("probe-card", 0usize)), before);
}

/// Imports `n` HUDs named hud00, hud01 and so on.
fn seed_huds(s: &support::ShellWindow, env: &support::Env, n: usize) {
    for ix in 0..n {
        let name = format!("hud{ix:02}");
        let path = env.tmp.path().join(format!("{name}.zip"));
        std::fs::write(&path, support::hud_zip_bytes(&name)).unwrap();
        s.services
            .library
            .import_hud(&path, Provenance::Local)
            .unwrap();
    }
}

/// Opens a fresh HUDs page, by way of Settings, so it lists the HUDs seeded since the shell opened.
fn open_huds(cx: &mut TestAppContext, s: &support::ShellWindow) {
    open(cx, s, Page::Settings);
    open(cx, s, Page::Huds);
    let page = cx.update(|cx| s.shell.read(cx).huds_page()).unwrap();
    support::wait_real(cx, "HUDs to load", |cx| {
        cx.update(|cx| page.read(cx).is_loaded())
    });
    support::settle(cx, s.win);
}

fn assert_huds_scroll_as_one_page(cx: &mut TestAppContext, w: f32, h: f32) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    seed_huds(&s, &env, 24);
    resize(cx, &s, w, h);
    open_huds(cx, &s);
    support::scroll::assert_one_bar(
        cx,
        s.win,
        ids::page(Page::Huds),
        ids::page_scrollbar(Page::Huds),
        ids::HUDS_GRID,
        ids::hud_card("hud00"),
    );
    // The page reaches the last card, and the installed card scrolled away above it.
    let page = cx.update(|cx| s.shell.read(cx).huds_page()).unwrap();
    let scroll = cx.update(|cx| page.read(cx).grid_scroll());
    scroll.set_offset(point(px(0.), -scroll.max_offset().y));
    support::settle(cx, s.win);
    let (last, area) = (
        bounds(cx, s.win, ids::hud_card("hud23")),
        bounds(cx, s.win, ids::page(Page::Huds)),
    );
    assert!(
        last.bottom() <= area.bottom() + px(1.),
        "{last:?} below {area:?}"
    );
    let library = bounds(cx, s.win, ids::HUDS_LIBRARY);
    assert!(
        library.top() < area.top(),
        "the library {library:?} never scrolled above {area:?}"
    );
}

#[gpui_kit::test]
fn at_800x600_the_huds_page_scrolls_as_one_with_one_bar(cx: &mut TestAppContext) {
    assert_huds_scroll_as_one_page(cx, 800., 600.);
}

#[gpui_kit::test]
fn at_1280x800_the_huds_page_scrolls_as_one_with_one_bar(cx: &mut TestAppContext) {
    assert_huds_scroll_as_one_page(cx, 1280., 800.);
}

#[gpui_kit::test]
fn at_1280x1024_the_huds_page_scrolls_as_one_with_one_bar(cx: &mut TestAppContext) {
    assert_huds_scroll_as_one_page(cx, 1280., 1024.);
}

/// Creates `n` empty profiles and opens Profiles; returns the first profile's card id.
fn profiles_page(cx: &mut TestAppContext, s: &support::ShellWindow, n: usize) -> ElementId {
    let profiles: Vec<_> = (0..n)
        .map(|ix| {
            s.services
                .library
                .create_profile(&ProfileDraft::new(format!("Profile {ix:02}")))
                .unwrap()
        })
        .collect();
    let first = &profiles[0];
    cx.update(|cx| Tf2Probe::install(cx, || false));
    open(cx, s, Page::Profiles);
    let page = cx.update(|cx| s.shell.read(cx).profiles_page()).unwrap();
    support::wait_real(cx, "Profiles to load", |cx| {
        cx.update(|cx| page.read(cx).is_loaded())
    });
    support::settle(cx, s.win);
    ids::profile_card(first.id())
}

#[gpui_kit::test]
fn at_800x600_the_profiles_page_scrolls_as_one_with_one_bar(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    resize(cx, &s, 800., 600.);
    let first = profiles_page(cx, &s, 24);
    support::scroll::assert_one_bar(
        cx,
        s.win,
        ids::page(Page::Profiles),
        ids::page_scrollbar(Page::Profiles),
        ids::PROFILES_GRID,
        first,
    );
}

#[gpui_kit::test]
fn at_1280x800_the_profiles_page_scrolls_as_one_with_one_bar(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    resize(cx, &s, 1280., 800.);
    let first = profiles_page(cx, &s, 24);
    support::scroll::assert_one_bar(
        cx,
        s.win,
        ids::page(Page::Profiles),
        ids::page_scrollbar(Page::Profiles),
        ids::PROFILES_GRID,
        first,
    );
}

#[gpui_kit::test]
fn the_profile_editor_scrolls_at_800x600(cx: &mut TestAppContext) {
    use support::profiles::{edit, page};
    let env = support::env();
    let s = support::shell_window(cx, &env, support::graphics::found(&env));
    let p = s
        .services
        .library
        .create_profile(&ProfileDraft::new("Tall"))
        .unwrap();
    cx.simulate_window_resize(s.win, size(px(800.), px(600.)));
    let page = page(cx, &s);
    edit(cx, &s, &page, p.id());
    let body = support::bounds_of(cx, s.win, ids::PROFILE_EDITOR_BODY).unwrap();
    let foot = support::bounds_of(cx, s.win, ids::profile_slot("addons"));
    assert!(
        foot.is_none_or(|f| f.top() > body.bottom()),
        "the last card starts below the fold at 800x600"
    );
    assert!(support::present(cx, s.win, ids::PROFILE_EDITOR_SCROLLBAR));
}

#[gpui_kit::test]
fn a_long_log_shows_a_bar_beside_its_rows(cx: &mut TestAppContext) {
    let env = support::env();
    support::seed_log_rows(&env, 60);
    let s = support::shell_window(cx, &env, Tf2State::Missing { saved: None });
    let first = support::log_rows(&s.services)[0].id();
    open(cx, &s, Page::Logs);
    let page = cx.update(|cx| s.shell.read(cx).logs_page()).unwrap();
    support::wait_real(cx, "logs to load", |cx| {
        cx.update(|cx| page.read(cx).is_loaded())
    });
    assert_bar_beside(cx, s.win, ids::LOGS_LIST, ids::LOGS_LIST_SCROLLBAR);
    assert_clear_of_bar(cx, s.win, ids::log_row(first), ids::LOGS_LIST_SCROLLBAR);
    assert_track_scrolls_virtual(cx, s.win, ids::LOGS_LIST_SCROLLBAR, ids::log_row(first));
}

/// Seeds 12 curated HUDs whose facets fill the "More filters" rows as a real hud-db sync does.
fn seed_curated_huds(env: &support::Env) -> Vec<ElementId> {
    let mut chips = Vec::new();
    for ix in 0..12 {
        let (flag, tag, mode, res) = (
            format!("flag{ix}"),
            format!("tag{ix}"),
            format!("mode{}", ix % 5),
            format!("{}x1080", 1440 + ix % 4),
        );
        let data = format!(
            r#"{{"flags":["menus","minmode","crosshairs","{flag}"],"tags":["clean","{tag}"],"traits":{{"gamemode":["{mode}"],"res":["{res}"],"os":["windows","mac","linux"]}}}}"#
        );
        let id = format!("hud{ix:02}");
        support::seed_curated(env, &id, &id, "a", None, &data);
        for (facet, value) in [
            ("flag", flag),
            ("tag", tag),
            ("gamemode", mode),
            ("resolution", res),
        ] {
            chips.push(ids::store_filter(facet, &value));
        }
    }
    chips
}

/// Opens the HUD Store's curated tab and waits for its HUDs.
fn open_curated(cx: &mut TestAppContext, s: &support::ShellWindow) -> ScrollHandle {
    open(cx, s, Page::HudStore);
    support::click_id(cx, s.win, ids::store_source_chip(Page::HudStore, "curated"));
    let page = cx.update(|cx| s.shell.read(cx).hud_store_page()).unwrap();
    let tab = cx.update(|cx| page.read(cx).curated()).unwrap();
    support::wait_real(cx, "the curated HUDs", |cx| {
        cx.update(|cx| tab.read(cx).is_loaded())
    });
    support::settle(cx, s.win);
    cx.update(|cx| page.read(cx).page_scroll())
}

// Every control in `controls` lies across the page's width, and the page scrolls far enough to
// show it; then, scrolled to its end, the page shows the whole grid at least one `card` tall.
fn assert_reachable_with_a_card_row(
    cx: &mut TestAppContext,
    s: &support::ShellWindow,
    page: Page,
    scroll: &ScrollHandle,
    controls: &[ElementId],
    card: ElementId,
) {
    let area = bounds(cx, s.win, ids::page(page));
    let reach = area.bottom() + scroll.max_offset().y;
    for id in controls {
        let b = bounds(cx, s.win, id.clone());
        assert!(
            b.left() >= area.left() && b.right() <= area.right() && b.bottom() <= reach,
            "{id:?} at {b:?} is out of reach of the page {area:?}"
        );
    }
    let card = bounds(cx, s.win, card);
    scroll.set_offset(point(px(0.), -scroll.max_offset().y));
    support::settle(cx, s.win);
    let grid = bounds(cx, s.win, ids::STORE_GRID);
    assert!(
        grid.size.height >= card.size.height && grid.bottom() <= area.bottom() + px(1.),
        "the grid {grid:?} shows no full {card:?} row in the page {area:?}"
    );
}

// At 900x600 with More filters open, the page scrolls so every chip and a full card row show.
#[gpui_kit::test]
fn at_900x600_the_open_curated_filters_leave_a_card_row(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    let mut controls = seed_curated_huds(&env);
    resize(cx, &s, 900., 600.);
    let scroll = open_curated(cx, &s);
    support::click_id(cx, s.win, ids::STORE_FILTER_MORE);
    controls.extend([
        ids::STORE_FILTER_MORE.into(),
        ids::STORE_FILTER_PRERELEASE.into(),
        ids::STORE_FILTER_OS_GROUP.into(),
    ]);
    let page = ids::page(Page::HudStore);
    assert_bar_on_right_edge(cx, s.win, page.clone(), ids::page_scrollbar(Page::HudStore));
    let card = ids::store_card(
        StoreKind::CuratedHuds,
        &StoreItemId::Curated("hud00".into()),
    );
    assert_reachable_with_a_card_row(cx, &s, Page::HudStore, &scroll, &controls, card);
    assert!(!support::present(
        cx,
        s.win,
        ids::grid_scrollbar(ids::STORE_GRID)
    ));
}

// At a common size the curated tab scrolls as one page: its toolbar scrolls away with the cards.
#[gpui_kit::test]
fn at_1280x800_the_curated_tab_scrolls_as_one_with_one_bar(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    seed_curated_huds(&env);
    resize(cx, &s, 1280., 800.);
    open_curated(cx, &s);
    let card = ids::store_card(
        StoreKind::CuratedHuds,
        &StoreItemId::Curated("hud00".into()),
    );
    support::scroll::assert_one_bar(
        cx,
        s.win,
        ids::page(Page::HudStore),
        ids::page_scrollbar(Page::HudStore),
        ids::STORE_GRID,
        card,
    );
}

#[gpui_kit::test]
fn at_1280x800_the_hud_store_all_tab_scrolls_as_one_with_one_bar(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    seed_curated_huds(&env);
    resize(cx, &s, 1280., 800.);
    open_curated(cx, &s);
    support::click_id(cx, s.win, ids::store_source_chip(Page::HudStore, "all"));
    support::settle(cx, s.win);
    let card = ids::store_card(
        StoreKind::CuratedHuds,
        &StoreItemId::Curated("hud00".into()),
    );
    support::wait_real(cx, "the All cards", |cx| {
        support::present(cx, s.win, card.clone())
    });
    support::scroll::assert_one_bar(
        cx,
        s.win,
        ids::page(Page::HudStore),
        ids::page_scrollbar(Page::HudStore),
        ids::STORE_GRID,
        card,
    );
}

/// Seeds 12 hitsounds and opens the Sound Store on them; the most liked, 12, leads.
fn open_sound_store(
    cx: &mut TestAppContext,
    s: &support::ShellWindow,
    env: &support::Env,
) -> ScrollHandle {
    let names: Vec<String> = (1..=12).map(|i| format!("Sound {i}")).collect();
    let rows: Vec<_> = names
        .iter()
        .zip(1..)
        .map(|(name, id)| (id, name.as_str(), "hitsound", None))
        .collect();
    support::seed_sounds(env, &rows);
    open(cx, s, Page::SoundStore);
    let page = cx.update(|cx| s.shell.read(cx).sound_store_page()).unwrap();
    let grid = cx.update(|cx| page.read(cx).grid().clone());
    support::wait_real(cx, "the sounds", |cx| {
        cx.update(|cx| grid.read(cx).is_loaded())
    });
    support::settle(cx, s.win);
    cx.update(|cx| page.read(cx).page_scroll())
}

// At 900x600 the Sound Store's category pills and sort stay in reach over a full card row.
#[gpui_kit::test]
fn at_900x600_the_sound_store_filters_leave_a_card_row(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    resize(cx, &s, 900., 600.);
    let scroll = open_sound_store(cx, &s, &env);
    let mut controls: Vec<ElementId> = ["all", "hitsound", "killsound"]
        .into_iter()
        .map(ids::store_category)
        .collect();
    controls.extend([ids::STORE_SORT.into(), ids::STORE_SEARCH.into()]);
    let page = ids::page(Page::SoundStore);
    assert_bar_on_right_edge(
        cx,
        s.win,
        page.clone(),
        ids::page_scrollbar(Page::SoundStore),
    );
    let card = ids::store_card(StoreKind::Sounds, &StoreItemId::GameBanana(GbId::new(12)));
    assert_reachable_with_a_card_row(cx, &s, Page::SoundStore, &scroll, &controls, card);
    assert!(!support::present(
        cx,
        s.win,
        ids::grid_scrollbar(ids::STORE_GRID)
    ));
}

#[gpui_kit::test]
fn at_1280x800_the_sound_store_scrolls_as_one_with_one_bar(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    resize(cx, &s, 1280., 800.);
    let scroll = open_sound_store(cx, &s, &env);
    let card = ids::store_card(StoreKind::Sounds, &StoreItemId::GameBanana(GbId::new(12)));
    support::scroll::assert_one_bar(
        cx,
        s.win,
        ids::page(Page::SoundStore),
        ids::page_scrollbar(Page::SoundStore),
        ids::STORE_GRID,
        card,
    );
    assert!(scroll.offset().y < px(0.));
}

/// Two sideways parts of one table sharing an offset: one 300 px wide, one 600 px wide.
struct Parts;

impl Render for Parts {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let part = |id: &'static str, width: f32| {
            sideways(id, div().w(px(width)).h(px(20.))).shared("probe-parts")
        };
        v_flex()
            .size_full()
            .child(part("probe-narrow", 300.))
            .child(part("probe-wide", 600.))
    }
}

#[gpui_kit::test]
fn parts_sharing_an_offset_each_keep_their_own_bar_strip(cx: &mut TestAppContext) {
    support::init(cx);
    let win = cx
        .update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: point(px(0.), px(0.)),
                    size: size(px(400.), px(300.)),
                })),
                ..WindowOptions::default()
            };
            gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| Parts))
        })
        .opened(cx)
        .unwrap()
        .0;
    // Only the wider part overflows the 400 px window, so only it opens a strip under its
    // content, and neither flips frame to frame.
    for frame in 0..4 {
        let narrow = bounds(cx, win, "probe-narrow").size.height;
        let wide = bounds(cx, win, "probe-wide").size.height;
        assert_eq!(
            narrow,
            px(20.),
            "frame {frame}: the narrow part has no strip"
        );
        assert_eq!(
            wide,
            px(20.) + BAR_WIDTH,
            "frame {frame}: the wide part has a strip"
        );
    }
}
