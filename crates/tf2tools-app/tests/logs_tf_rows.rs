//! A log row's own columns: the start time, the tracked player's eight stats, and how the
//! page sits in wide and narrow windows.

use gpui_kit::{TestAppContext, px, size};
use tf2tools_app::ids;
use tf2tools_app::pages::logs_tf::STAT_COLUMNS;
use tf2tools_core::TfClass;

use crate::support;
use crate::support::logstf::{
    ARIE, HIGHLANDER, SIXES, day_ago, list_body, open_log, open_page, serve_two_logs, shell, to_end,
};

#[gpui_kit::test]
fn a_row_shows_the_players_own_stats_in_logs_tf_order(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    serve_two_logs(&server);
    let s = shell(cx, &env, &server.uri(), &[(ARIE, "Arie")]);
    let page = open_page(cx, &s);
    to_end(cx, &page);

    assert_eq!(
        STAT_COLUMNS,
        ["K", "A", "D", "DA", "DA/M", "KA/D", "DT", "DT/M"]
    );
    // Arie in 4137103: 7/6/21, 3896 damage and 5964 taken over 1714 s.
    let values = ["7", "6", "21", "3,896", "136", "0.6", "5,964", "208"];
    let mut last_right = px(0.);
    for (column, value) in STAT_COLUMNS.iter().zip(values) {
        assert_eq!(
            support::label_of(cx, s.win, ids::logstf_log_stat(3, column)).as_deref(),
            Some(value),
            "{column}"
        );
        let cell = support::bounds_of(cx, s.win, ids::logstf_log_stat(3, column)).unwrap();
        let head = support::bounds_of(cx, s.win, ids::logstf_head(column)).unwrap();
        assert!(cell.left() >= last_right, "{column} {cell:?} in order");
        assert!(
            (cell.right() - head.right()).abs() < px(1.),
            "{column} {cell:?} under its header {head:?}"
        );
        last_right = cell.right();
    }
    let class = support::bounds_of(cx, s.win, ids::logstf_log_class(3, TfClass::Scout)).unwrap();
    let first = support::bounds_of(cx, s.win, ids::logstf_log_stat(3, "K")).unwrap();
    assert!(class.right() <= first.left(), "the class icon comes first");
}

#[gpui_kit::test]
fn a_row_date_carries_its_start_time(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    serve_two_logs(&server);
    let s = shell(cx, &env, &server.uri(), &[(ARIE, "Arie")]);
    let page = open_page(cx, &s);
    to_end(cx, &page);
    let date = support::label_of(cx, s.win, ids::logstf_log_date(3)).expect("the date cell");
    let (day, time) = date.split_once(' ').expect("a date and a time");
    assert_eq!((day.len(), time.len()), (10, 5), "{date:?}");
    assert_eq!(time.as_bytes()[2], b':', "{date:?}");
}

#[gpui_kit::test]
fn a_very_wide_window_keeps_the_page_together_in_the_middle(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    serve_two_logs(&server);
    let s = shell(cx, &env, &server.uri(), &[(ARIE, "Arie")]);
    cx.simulate_window_resize(s.win, size(px(2600.), px(1200.)));
    let page = open_page(cx, &s);
    open_log(cx, &s, &page, 3);
    let list = support::bounds_of(cx, s.win, ids::LOGSTF_LIST).unwrap();
    assert!(
        list.size.width > px(1800.),
        "the list itself spans {list:?}"
    );
    for id in [
        ids::logstf_log(3),
        ids::logstf_log_panel(3),
        ids::logstf_head("DT/M"),
    ] {
        let b = support::bounds_of(cx, s.win, id.clone()).unwrap();
        assert!(b.size.width <= px(1400.), "{id:?} {b:?} capped");
    }
    let row = support::bounds_of(cx, s.win, ids::logstf_log(3)).unwrap();
    assert!(
        (row.center().x - list.center().x).abs() < px(2.),
        "row {row:?} centred in {list:?}"
    );
    let title = support::bounds_of(cx, s.win, ids::logstf_log_title(3)).unwrap();
    let k = support::bounds_of(cx, s.win, ids::logstf_log_stat(3, "K")).unwrap();
    assert!(
        k.left() - title.right() < px(800.),
        "stats sit near the title"
    );
}

#[gpui_kit::test]
fn the_smallest_window_cuts_the_title_and_keeps_every_stat(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    serve_two_logs(&server);
    let s = shell(cx, &env, &server.uri(), &[(ARIE, "Arie")]);
    cx.simulate_window_resize(s.win, size(px(800.), px(600.)));
    let page = open_page(cx, &s);
    to_end(cx, &page);
    let list = support::bounds_of(cx, s.win, ids::LOGSTF_LIST).unwrap();
    let title = support::bounds_of(cx, s.win, ids::logstf_log_title(3)).unwrap();
    let mut last_right = title.right();
    for column in STAT_COLUMNS {
        for id in [ids::logstf_log_stat(3, column), ids::logstf_head(column)] {
            let b = support::bounds_of(cx, s.win, id.clone()).unwrap();
            assert!(b.right() <= list.right(), "{id:?} {b:?} past {list:?}");
        }
        let cell = support::bounds_of(cx, s.win, ids::logstf_log_stat(3, column)).unwrap();
        assert!(
            cell.left() >= last_right,
            "{column} {cell:?} clear of the cells before"
        );
        // DA and DT hold a five-digit number with its separator in the app's font, 40 px.
        let least = if ["DA", "DT"].contains(&column) {
            40.
        } else {
            16.
        };
        assert!(cell.size.width >= px(least), "{column} {cell:?} readable");
        last_right = cell.right();
    }
}

// `text` as a column title draws it: the theme font, extra small and medium weight.
fn title_width(cx: &mut TestAppContext, s: &support::ShellWindow, text: &str) -> gpui_kit::Pixels {
    use gpui_kit::AppContext as _;
    use gpui_kit::component::ActiveTheme as _;
    cx.update_window(s.win, |_, w, cx| {
        let mut font = gpui_kit::font(cx.theme().font_family.clone());
        font.weight = gpui_kit::FontWeight::MEDIUM;
        let run = gpui_kit::TextRun {
            len: text.len(),
            font,
            ..Default::default()
        };
        let size = gpui_kit::rems(0.75).to_pixels(w.rem_size());
        w.text_system()
            .shape_line(text.to_owned().into(), size, &[run], None)
            .width
    })
    .unwrap()
}

// The stat titles are right-aligned in columns about as wide as their text, so each title's
// text has to start clear of the column before it or the titles read as one word. The app's
// font runs about a tenth wider than the test font, so the gap asked for here is wider than
// the one that must show on screen.
#[gpui_kit::test]
fn the_smallest_window_keeps_the_stat_titles_apart(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    serve_two_logs(&server);
    let s = shell(cx, &env, &server.uri(), &[(ARIE, "Arie")]);
    cx.simulate_window_resize(s.win, size(px(800.), px(600.)));
    let page = open_page(cx, &s);
    to_end(cx, &page);
    let list = support::bounds_of(cx, s.win, ids::LOGSTF_LIST).unwrap();
    let mut last_right = None;
    let mut tight = Vec::new();
    for column in STAT_COLUMNS {
        let head = support::bounds_of(cx, s.win, ids::logstf_head(column)).unwrap();
        let cell = support::bounds_of(cx, s.win, ids::logstf_log_stat(3, column)).unwrap();
        assert!(
            (cell.right() - head.right()).abs() < px(1.),
            "{column} {head:?} over its numbers {cell:?}"
        );
        assert!(
            head.right() <= list.right(),
            "{column} {head:?} in {list:?}"
        );
        let text_left = head.right() - title_width(cx, &s, column);
        if let Some(last_right) = last_right
            && text_left - last_right < px(7.)
        {
            tight.push(format!(
                "{column} starts at {text_left:?}, the title before ends at {last_right:?}"
            ));
        }
        last_right = Some(head.right());
    }
    assert!(tight.is_empty(), "{tight:#?}");
    let title = support::bounds_of(cx, s.win, ids::logstf_log_title(3)).unwrap();
    assert!(title.size.width >= px(72.), "{title:?} readable");
}

#[gpui_kit::test]
fn the_range_sits_above_the_class_table(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    serve_two_logs(&server);
    let s = shell(cx, &env, &server.uri(), &[(ARIE, "Arie")]);
    let _page = open_page(cx, &s);
    let table = support::bounds_of(cx, s.win, ids::LOGSTF_CLASS_TABLE).unwrap();
    for id in [ids::LOGSTF_RANGE, ids::LOGSTF_SUMMARY] {
        let b = support::bounds_of(cx, s.win, id).unwrap();
        assert!(
            b.bottom() <= table.top(),
            "{id} {b:?} above the table {table:?}"
        );
    }
}

#[gpui_kit::test]
fn a_log_stored_without_damage_taken_gets_it_from_its_body(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    serve_two_logs(&server);
    let s = shell(cx, &env, &server.uri(), &[(ARIE, "Arie")]);
    let page = open_page(cx, &s);
    // As an earlier build stored them: no damage taken, waiting for the backfill.
    rusqlite::Connection::open(env.data.db_path())
        .unwrap()
        .execute_batch(
            "UPDATE logstf_class_rows SET dt = NULL; UPDATE logstf_logs SET dt_counted = 0;",
        )
        .unwrap();
    cx.update(|cx| page.update(cx, |p, cx| p.refresh(cx)));
    let dt = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            page.read(cx)
                .rows()
                .iter()
                .find(|r| r.id() == 3)
                .map(|r| r.dt())
        })
    };
    support::wait_real(cx, "the reread without DT", |cx| dt(cx) == Some(None));
    to_end(cx, &page);
    assert_eq!(
        support::label_of(cx, s.win, ids::logstf_log_stat(3, "DT")).as_deref(),
        Some("\u{2013}")
    );

    cx.update(|cx| page.update(cx, |p, cx| p.count_older_weapons(cx)));
    while cx.dispatcher.scheduler().tick_background_only() {}
    support::wait_real(cx, "the filled DT", |cx| dt(cx) == Some(Some(5964)));
    to_end(cx, &page);
    assert_eq!(
        support::label_of(cx, s.win, ids::logstf_log_stat(3, "DT")).as_deref(),
        Some("5,964")
    );
}

// A log without a map keeps the map line's height under its title, so its row lines up with
// the rest instead of sitting a line shorter.
#[gpui_kit::test]
fn a_log_without_a_map_keeps_its_rows_height(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let mut list: serde_json::Value =
        serde_json::from_slice(&list_body(&[(3, day_ago(1)), (2, day_ago(2))])).unwrap();
    list["logs"][0]["map"] = serde_json::json!("");
    server.mount_bytes("/api/v1/log", list.to_string().into_bytes());
    server.mount_bytes("/json/3", SIXES.as_bytes().to_vec());
    server.mount_bytes("/json/2", HIGHLANDER.as_bytes().to_vec());
    let s = shell(cx, &env, &server.uri(), &[(ARIE, "Arie")]);
    cx.simulate_window_resize(s.win, size(px(800.), px(600.)));
    let page = open_page(cx, &s);
    to_end(cx, &page);
    let mapless = support::bounds_of(cx, s.win, ids::logstf_log_map(3)).unwrap();
    let mapped = support::bounds_of(cx, s.win, ids::logstf_log_map(2)).unwrap();
    assert!(mapped.size.height > px(0.), "{mapped:?}");
    assert_eq!(
        mapless.size.height, mapped.size.height,
        "{mapless:?} {mapped:?}"
    );
}

// Hovers `id` long enough for its tooltip, then reads the logs.tf page's tooltip.
fn hover_tip(
    cx: &mut TestAppContext,
    s: &support::ShellWindow,
    id: gpui_kit::ElementId,
) -> Option<String> {
    use gpui_kit::AppContext as _;
    use gpui_kit::test::TestWindowExt as _;
    cx.update_window(s.win, |_, w, cx| w.hover(id, cx)).unwrap();
    support::settle(cx, s.win);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(800));
    support::settle(cx, s.win);
    support::label_of(cx, s.win, ids::LOGSTF_TIP)
}

#[test]
fn every_logs_tf_abbreviation_has_its_full_name() {
    use tf2tools_app::pages::logs_tf::sort::{ClassStat, PlayerColumn};
    use tf2tools_app::pages::logs_tf::text::abbreviation_tip;
    assert_eq!(
        abbreviation_tip("KA/D").as_deref(),
        Some("Kills and assists per death")
    );
    assert_eq!(
        abbreviation_tip("DT/M").as_deref(),
        Some("Damage taken per minute")
    );
    assert_eq!(abbreviation_tip("Name"), None, "words need no tip");
    for title in STAT_COLUMNS {
        assert!(abbreviation_tip(title).is_some(), "{title}");
    }
    for column in PlayerColumn::ALL {
        let title = column.title();
        let spelled = matches!(title, "Team" | "Name");
        assert_eq!(abbreviation_tip(title).is_some(), !spelled, "{title}");
    }
    assert!(abbreviation_tip(ClassStat::Kad.title()).is_some());
}

#[gpui_kit::test]
fn abbreviated_titles_and_cut_titles_explain_themselves_on_hover(cx: &mut TestAppContext) {
    use tf2tools_app::pages::logs_tf::sort::ClassStat;
    let env = support::env();
    let server = support::StoreServer::start();
    serve_two_logs(&server);
    let s = shell(cx, &env, &server.uri(), &[(ARIE, "Arie")]);
    let page = open_page(cx, &s);
    assert_eq!(
        hover_tip(cx, &s, ids::logstf_class_title(ClassStat::Kad.title())).as_deref(),
        Some("Kills and assists per death")
    );
    to_end(cx, &page);
    assert_eq!(
        hover_tip(cx, &s, ids::logstf_head("DT/M")).as_deref(),
        Some("Damage taken per minute")
    );
    assert_eq!(
        hover_tip(cx, &s, ids::logstf_log_title(3)).as_deref(),
        Some("Log 3")
    );
}

// Where log 3's date and map sit against its title in the frame already drawn: in their own
// columns either side of it, or as lines under it. It draws no further frame, since a resize
// gives the app only the one.
fn date_and_map_have_columns(cx: &mut TestAppContext, s: &support::ShellWindow) -> (bool, bool) {
    use gpui_kit::AppContext as _;
    use gpui_kit::test::TestWindowExt as _;
    cx.update_window(s.win, |_, w, _| {
        let at = |id: gpui_kit::ElementId| w.try_find(id).expect("drawn").bounds();
        let title = at(ids::logstf_log_title(3));
        let date = at(ids::logstf_log_date(3));
        let map = at(ids::logstf_log_map(3));
        (date.right() <= title.left(), map.left() >= title.right())
    })
    .unwrap()
}

#[gpui_kit::test]
fn the_rows_get_their_columns_back_when_the_window_grows(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    serve_two_logs(&server);
    let s = shell(cx, &env, &server.uri(), &[(ARIE, "Arie")]);
    cx.simulate_window_resize(s.win, size(px(800.), px(600.)));
    let page = open_page(cx, &s);
    to_end(cx, &page);
    support::settle(cx, s.win);
    assert_eq!(date_and_map_have_columns(cx, &s), (false, false));

    // The date gets its column back first; the map needs a wider list still.
    cx.simulate_window_resize(s.win, size(px(1280.), px(800.)));
    cx.run_until_parked();
    assert_eq!(
        date_and_map_have_columns(cx, &s),
        (true, false),
        "the grown window"
    );
    cx.simulate_window_resize(s.win, size(px(1600.), px(900.)));
    cx.run_until_parked();
    assert_eq!(
        date_and_map_have_columns(cx, &s),
        (true, true),
        "the wide window"
    );
}

#[gpui_kit::test]
fn the_rows_fold_their_columns_when_the_window_shrinks(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    serve_two_logs(&server);
    let s = shell(cx, &env, &server.uri(), &[(ARIE, "Arie")]);
    // Tall enough that the rows stay on screen without scrolling, which would draw again.
    cx.simulate_window_resize(s.win, size(px(1600.), px(1400.)));
    let page = open_page(cx, &s);
    to_end(cx, &page);
    support::settle(cx, s.win);
    assert_eq!(date_and_map_have_columns(cx, &s), (true, true));

    cx.simulate_window_resize(s.win, size(px(800.), px(1400.)));
    cx.run_until_parked();
    assert_eq!(
        date_and_map_have_columns(cx, &s),
        (false, false),
        "the shrunk window"
    );
    let list = support::bounds_of(cx, s.win, ids::LOGSTF_LIST).unwrap();
    let last = support::bounds_of(cx, s.win, ids::logstf_log_stat(3, "DT/M")).unwrap();
    assert!(last.right() <= list.right(), "{last:?} inside {list:?}");
}
