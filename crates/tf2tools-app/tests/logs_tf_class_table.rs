//! The class averages table: one compact row per class under shared column titles, a played
//! row opening its weapons right under it, scrolling sideways in a narrow window.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, InputEvent as _, ScrollDelta, ScrollEvent, TestAppContext, point, px, size,
};
use tf2tools_app::ids;
use tf2tools_app::pages::logs_tf::text::one_decimal;
use tf2tools_core::TfClass;

use crate::support;
use crate::support::logstf::{ARIE, SIXES, day_ago, list_body, open_page, serve_two_logs, shell};

const COLUMNS: [&str; 7] = [
    "Played",
    "Logs",
    "Kills/min",
    "Assists/min",
    "Deaths/min",
    "Dmg/min",
    "KA/D",
];

fn serve_sixes(server: &support::StoreServer) {
    server.mount_bytes("/api/v1/log", list_body(&[(3, day_ago(1))]));
    server.mount_bytes("/json/3", SIXES.as_bytes().to_vec());
}

#[gpui_kit::test]
fn the_classes_stack_as_compact_rows_in_one_box(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    serve_two_logs(&server);
    let s = shell(cx, &env, &server.uri(), &[(ARIE, "Arie")]);
    let _page = open_page(cx, &s);
    let table = support::bounds_of(cx, s.win, ids::LOGSTF_CLASS_TABLE).expect("the table");
    let rows: Vec<_> = TfClass::ALL
        .into_iter()
        .map(|class| support::bounds_of(cx, s.win, ids::logstf_class(class)).unwrap())
        .collect();
    for pair in rows.windows(2) {
        assert!(pair[0].bottom() <= pair[1].top(), "{pair:?} out of order");
        assert_eq!(pair[0].left(), pair[1].left(), "{pair:?} not one column");
    }
    for row in &rows {
        assert!(row.size.height <= px(40.), "row {row:?} is not compact");
        assert!(
            row.left() >= table.left() && row.right() <= table.right(),
            "{row:?} outside {table:?}"
        );
    }
}

#[gpui_kit::test]
fn each_value_sits_right_aligned_under_its_column_title(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    serve_sixes(&server);
    let s = shell(cx, &env, &server.uri(), &[(ARIE, "Arie")]);
    let page = open_page(cx, &s);
    for label in COLUMNS {
        let head = support::bounds_of(cx, s.win, ids::logstf_class_head(label)).expect(label);
        // The title ends where its numbers do, not centred over them.
        let title = support::bounds_of(cx, s.win, ids::logstf_class_title(label)).expect(label);
        assert!(
            (f32::from(title.right()) - f32::from(head.right())).abs() <= 0.5,
            "{label}: {title:?} not at the end of {head:?}"
        );
        for class in [TfClass::Scout, TfClass::Heavy] {
            let value = support::bounds_of(cx, s.win, ids::logstf_class_value(class, label))
                .unwrap_or_else(|| panic!("{class:?} {label}"));
            assert_eq!(value.right(), head.right(), "{class:?} {label}");
        }
    }
    assert_eq!(
        support::label_of(cx, s.win, ids::logstf_class_value(TfClass::Scout, "Logs")).as_deref(),
        Some("1")
    );
    // Assists read like kills, one decimal, in the column between Kills/min and Deaths/min.
    let scout = cx.update(|cx| page.read(cx).averages().unwrap()[0].clone());
    assert_eq!(
        support::label_of(
            cx,
            s.win,
            ids::logstf_class_value(TfClass::Scout, "Assists/min")
        ),
        Some(one_decimal(scout.assists_per_min()))
    );
    let head = |cx: &mut TestAppContext, label| {
        support::bounds_of(cx, s.win, ids::logstf_class_head(label)).unwrap()
    };
    let (kills, assists, deaths) = (
        head(cx, "Kills/min"),
        head(cx, "Assists/min"),
        head(cx, "Deaths/min"),
    );
    assert!(kills.right() <= assists.left() && assists.right() <= deaths.left());
    // Heals and ubers belong to Medic, so a Scout row leaves them empty.
    for label in ["Heals/min", "Ubers/10 min"] {
        assert!(support::present(cx, s.win, ids::logstf_class_head(label)));
        assert!(!support::present(
            cx,
            s.win,
            ids::logstf_class_value(TfClass::Scout, label)
        ));
    }
}

#[gpui_kit::test]
fn an_unplayed_row_says_so_in_the_played_column_and_takes_no_keyboard(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    serve_sixes(&server);
    let s = shell(cx, &env, &server.uri(), &[(ARIE, "Arie")]);
    let page = open_page(cx, &s);
    let note = support::bounds_of(cx, s.win, ids::logstf_class_unplayed(TfClass::Soldier))
        .expect("the note");
    let played = support::bounds_of(cx, s.win, ids::logstf_class_head("Played")).unwrap();
    assert_eq!(note.right(), played.right(), "{note:?} under {played:?}");
    for label in COLUMNS {
        assert!(!support::present(
            cx,
            s.win,
            ids::logstf_class_value(TfClass::Soldier, label)
        ));
    }
    // A played row is a tab stop; Tab from Scout skips unplayed Soldier for Pyro.
    support::tab_to(cx, s.win, ids::logstf_class(TfClass::Scout), 64);
    cx.update_window(s.win, |_, w, cx| w.focus_next(cx))
        .unwrap();
    assert_eq!(
        support::focused_of(cx, s.win, ids::logstf_class(TfClass::Pyro)),
        Some(true)
    );

    // Enter opens the focused row's weapons.
    support::tab_to(cx, s.win, ids::logstf_class(TfClass::Scout), 64);
    support::press(cx, s.win, "enter");
    assert_eq!(
        cx.update(|cx| page.read(cx).selected_class()),
        Some(TfClass::Scout)
    );
}

#[gpui_kit::test]
fn the_weapons_open_indented_under_their_row_and_move_with_the_pick(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    serve_sixes(&server);
    let s = shell(cx, &env, &server.uri(), &[(ARIE, "Arie")]);
    let page = open_page(cx, &s);
    let under = |cx: &mut TestAppContext, class: TfClass, next: TfClass| {
        support::click_id(cx, s.win, ids::logstf_class(class));
        support::wait_real(cx, "the weapons", |cx| {
            cx.update(|cx| page.read(cx).class_weapons().map(|(c, _)| c)) == Some(class)
        });
        let row = support::bounds_of(cx, s.win, ids::logstf_class(class)).unwrap();
        let block = support::bounds_of(cx, s.win, ids::LOGSTF_CLASS_WEAPONS).expect("the block");
        let after = support::bounds_of(cx, s.win, ids::logstf_class(next)).unwrap();
        assert!(block.top() >= row.bottom(), "{block:?} not under {row:?}");
        assert!(
            block.bottom() <= after.top(),
            "{block:?} not over {after:?}"
        );
        assert!(block.left() > row.left(), "{block:?} not indented");
    };
    under(cx, TfClass::Scout, TfClass::Soldier);
    under(cx, TfClass::Pyro, TfClass::Demoman);
    assert!(!support::present(
        cx,
        s.win,
        ids::logstf_class_weapon(TfClass::Scout, "scattergun")
    ));
}

// While a newly picked class's weapons load, the old class's held weapons never show under it.
#[gpui_kit::test]
fn a_switch_shows_no_old_weapons_under_the_new_row(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    serve_sixes(&server);
    let s = shell(cx, &env, &server.uri(), &[(ARIE, "Arie")]);
    let page = open_page(cx, &s);
    support::click_id(cx, s.win, ids::logstf_class(TfClass::Scout));
    support::wait_real(cx, "scout's weapons", |cx| {
        cx.update(|cx| page.read(cx).class_weapons().map(|(c, _)| c)) == Some(TfClass::Scout)
    });
    // Click Pyro and draw before the executor runs its read, so Scout's weapons are still held.
    support::settle(cx, s.win);
    let (title, scattergun) = cx
        .update_window(s.win, |_, w, cx| {
            w.click(ids::logstf_class(TfClass::Pyro), cx);
            w.render_frame(cx);
            w.simulate_next_frame(cx);
            let title = w
                .try_find(ids::LOGSTF_CLASS_WEAPONS_TITLE)
                .and_then(|e| e.label().map(str::to_owned));
            let row = w.try_find(ids::logstf_class_weapon(TfClass::Scout, "scattergun"));
            (title, row.is_some())
        })
        .unwrap();
    let held = cx.update(|cx| page.read(cx).class_weapons().map(|(c, _)| c));
    assert_eq!(held, Some(TfClass::Scout), "Pyro's read landed too soon");
    assert_eq!(title, None, "{title:?} shows under Pyro");
    assert!(!scattergun, "Scout's rows show under Pyro");
}

#[gpui_kit::test]
fn the_table_scrolls_sideways_in_the_smallest_window(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    serve_sixes(&server);
    let s = shell(cx, &env, &server.uri(), &[(ARIE, "Arie")]);
    cx.simulate_window_resize(s.win, size(px(800.), px(600.)));
    let page = open_page(cx, &s);
    let table = support::bounds_of(cx, s.win, ids::LOGSTF_CLASS_TABLE).unwrap();
    let last = ids::logstf_class_head("Ubers/10 min");
    let ubers = support::bounds_of(cx, s.win, last.clone()).unwrap();
    assert!(
        ubers.right() > table.right(),
        "the table overflows at 800 px"
    );
    // The class names keep their room rather than squashing.
    let name = support::bounds_of(cx, s.win, ids::logstf_class_head("Class")).unwrap();
    assert!(name.size.width >= px(100.), "class column {name:?}");
    let scout = support::bounds_of(cx, s.win, ids::logstf_class_name(TfClass::Scout)).unwrap();
    let played_id = ids::logstf_class_value(TfClass::Scout, "Played");
    let played = support::bounds_of(cx, s.win, played_id.clone()).unwrap();
    let wheel = ScrollEvent {
        position: point(table.center().x, table.top() + px(10.)),
        delta: ScrollDelta::Pixels(point(px(-2000.), px(0.))),
        ..Default::default()
    };
    cx.update_window(s.win, |_, w, cx| {
        let _ = w.dispatch_event(wheel.to_platform_input(), cx);
    })
    .unwrap();
    support::settle(cx, s.win);
    let table = support::bounds_of(cx, s.win, ids::LOGSTF_CLASS_TABLE).unwrap();
    let ubers = support::bounds_of(cx, s.win, last).unwrap();
    assert!(
        ubers.right() <= table.right() + px(1.) && ubers.left() >= table.left(),
        "Ubers {ubers:?} outside {table:?}"
    );
    // Only the numbers moved: the Class title and the class names stay where they were.
    let name_after = support::bounds_of(cx, s.win, ids::logstf_class_head("Class")).unwrap();
    let scout_after = support::bounds_of(cx, s.win, ids::logstf_class_name(TfClass::Scout));
    assert_eq!(name_after.left(), name.left(), "the Class title moved");
    assert_eq!(
        scout_after.unwrap().left(),
        scout.left(),
        "Scout's name moved"
    );
    let played_after = support::bounds_of(cx, s.win, played_id).unwrap();
    assert!(
        played_after.left() < played.left(),
        "{played:?} then {played_after:?}"
    );
    assert!(
        ubers.left() >= name_after.right(),
        "{ubers:?} over the names"
    );

    // A click on a number still opens the row, whose weapons scroll in a box of their own.
    support::click_id(cx, s.win, ids::logstf_class_value(TfClass::Scout, "KA/D"));
    support::wait_real(cx, "the weapons", |cx| {
        cx.update(|cx| page.read(cx).class_weapons().map(|(c, _)| c)) == Some(TfClass::Scout)
    });
    let table = support::bounds_of(cx, s.win, ids::LOGSTF_CLASS_TABLE).unwrap();
    let weapons = support::bounds_of(cx, s.win, ids::LOGSTF_CLASS_WEAPONS_SCROLL).expect("box");
    let head = support::bounds_of(cx, s.win, ids::LOGSTF_CLASS_WEAPONS_HEAD).unwrap();
    assert!(
        weapons.left() >= table.left() && weapons.right() <= table.right(),
        "{weapons:?} outside {table:?}"
    );
    assert!(head.right() > weapons.right(), "the weapons overflow");
    let wheel = ScrollEvent {
        position: point(weapons.center().x, weapons.top() + px(10.)),
        delta: ScrollDelta::Pixels(point(px(-2000.), px(0.))),
        ..Default::default()
    };
    cx.update_window(s.win, |_, w, cx| {
        let _ = w.dispatch_event(wheel.to_platform_input(), cx);
    })
    .unwrap();
    let weapons = support::bounds_of(cx, s.win, ids::LOGSTF_CLASS_WEAPONS_SCROLL).unwrap();
    let head = support::bounds_of(cx, s.win, ids::LOGSTF_CLASS_WEAPONS_HEAD).unwrap();
    assert!(
        head.right() <= weapons.right() + px(1.),
        "the last weapons column {head:?} is past {weapons:?}"
    );
}

#[gpui_kit::test]
fn the_table_fits_a_roomy_window_without_a_bar_strip(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    serve_sixes(&server);
    let s = shell(cx, &env, &server.uri(), &[(ARIE, "Arie")]);
    cx.simulate_window_resize(s.win, size(px(1200.), px(900.)));
    let _page = open_page(cx, &s);
    let table = support::bounds_of(cx, s.win, ids::LOGSTF_CLASS_TABLE).unwrap();
    let ubers = support::bounds_of(cx, s.win, ids::logstf_class_head("Ubers/10 min")).unwrap();
    assert!(ubers.right() <= table.right(), "{ubers:?} past {table:?}");
    let last = TfClass::ALL
        .into_iter()
        .map(|class| {
            let row = support::bounds_of(cx, s.win, ids::logstf_class(class)).unwrap();
            row.bottom()
        })
        .fold(px(0.), gpui_kit::Pixels::max);
    assert_eq!(last, table.bottom(), "a strip under the last row");
}

// The class rows' tops, in TF2 class order.
fn class_tops(cx: &mut TestAppContext, s: &support::ShellWindow) -> Vec<gpui_kit::Pixels> {
    TfClass::ALL
        .into_iter()
        .map(|class| {
            support::bounds_of(cx, s.win, ids::logstf_class(class))
                .unwrap()
                .top()
        })
        .collect()
}

// The classes in the order their rows are drawn.
fn drawn_order(cx: &mut TestAppContext, s: &support::ShellWindow) -> Vec<TfClass> {
    let tops = class_tops(cx, s);
    let mut order: Vec<usize> = (0..9).collect();
    order.sort_by_key(|&i| tops[i]);
    order.into_iter().map(|i| TfClass::ALL[i]).collect()
}

#[gpui_kit::test]
fn a_title_sorts_the_played_classes_by_its_value_and_unplayed_stay_last(cx: &mut TestAppContext) {
    use tf2tools_app::pages::logs_tf::sort::{ClassSort, ClassStat};
    let env = support::env();
    let server = support::StoreServer::start();
    serve_two_logs(&server);
    let s = shell(cx, &env, &server.uri(), &[(ARIE, "Arie")]);
    let page = open_page(cx, &s);
    let averages = cx.update(|cx| page.read(cx).averages().unwrap().clone());
    let played: Vec<_> = averages.iter().filter(|a| a.played()).collect();
    let unplayed: Vec<TfClass> = averages
        .iter()
        .filter(|a| !a.played())
        .map(|a| a.class())
        .collect();
    assert!(played.len() >= 3 && !unplayed.is_empty(), "the fixture");
    let expect = |descending: bool| {
        let mut rows = played.clone();
        rows.sort_by(|a, b| {
            let ord = a.kills_per_min().total_cmp(&b.kills_per_min());
            if descending { ord.reverse() } else { ord }
        });
        let mut classes: Vec<TfClass> = rows.iter().map(|a| a.class()).collect();
        classes.extend(&unplayed);
        classes
    };
    let class_order: Vec<TfClass> = played.iter().map(|a| a.class()).collect();
    assert_ne!(
        expect(false)[..played.len()],
        class_order[..],
        "low to high is not class order"
    );

    support::click_id(cx, s.win, ids::logstf_class_head("Kills/min"));
    assert_eq!(
        cx.update(|cx| page.read(cx).class_sort()),
        Some(ClassSort {
            column: ClassStat::KillsPerMin,
            descending: true
        })
    );
    assert_eq!(drawn_order(cx, &s), expect(true), "high to low");
    assert_eq!(
        support::label_of(cx, s.win, ids::logstf_class_arrow("Kills/min")).as_deref(),
        Some("high to low")
    );
    support::click_id(cx, s.win, ids::logstf_class_head("Kills/min"));
    assert_eq!(
        drawn_order(cx, &s),
        expect(false),
        "flipped, unplayed still last"
    );

    // Played sorts by the seconds behind its text.
    support::click_id(cx, s.win, ids::logstf_class_head("Played"));
    let mut by_time = played.clone();
    by_time.sort_by_key(|a| std::cmp::Reverse(a.seconds()));
    let mut want: Vec<TfClass> = by_time.iter().map(|a| a.class()).collect();
    want.extend(&unplayed);
    assert_eq!(drawn_order(cx, &s), want);

    // Class sorts by class order, played rows first, and its title is a button the keyboard
    // reaches; a second press reverses it.
    support::tab_to(cx, s.win, ids::logstf_class_head("Class"), 64);
    support::press(cx, s.win, "enter");
    assert_eq!(
        cx.update(|cx| page.read(cx).class_sort()),
        Some(ClassSort {
            column: ClassStat::Class,
            descending: false
        })
    );
    let mut want = class_order.clone();
    want.extend(&unplayed);
    assert_eq!(drawn_order(cx, &s), want, "Scout to Spy");
    assert_eq!(
        support::label_of(cx, s.win, ids::logstf_class_arrow("Class")).as_deref(),
        Some("low to high")
    );
    assert!(!support::present(
        cx,
        s.win,
        ids::logstf_class_arrow("Played")
    ));
    support::press(cx, s.win, "enter");
    let mut want: Vec<TfClass> = class_order.iter().rev().copied().collect();
    want.extend(&unplayed);
    assert_eq!(drawn_order(cx, &s), want, "Spy to Scout, unplayed last");
    assert_eq!(
        support::label_of(cx, s.win, ids::logstf_class_arrow("Class")).as_deref(),
        Some("high to low")
    );
}

#[gpui_kit::test]
fn empty_medic_cells_sort_lowest_and_the_sort_survives_a_range_change(cx: &mut TestAppContext) {
    use tf2tools_core::LogsRange;
    let env = support::env();
    let server = support::StoreServer::start();
    serve_two_logs(&server);
    let s = shell(cx, &env, &server.uri(), &[(ARIE, "Arie")]);
    let page = open_page(cx, &s);
    support::click_id(cx, s.win, ids::logstf_class_head("Heals/min"));
    let sort = cx.update(|cx| page.read(cx).class_sort());
    assert!(sort.is_some());
    // Descending, an empty Heals cell is lowest, so every played class keeps class order.
    let averages = cx.update(|cx| page.read(cx).averages().unwrap().clone());
    let mut want: Vec<TfClass> = averages
        .iter()
        .filter(|a| a.played())
        .map(|a| a.class())
        .collect();
    if let Some(i) = want.iter().position(|c| {
        averages
            .iter()
            .any(|a| a.class() == *c && a.heal_per_min().is_some())
    }) {
        let medic = want.remove(i);
        want.insert(0, medic);
    }
    want.extend(averages.iter().filter(|a| !a.played()).map(|a| a.class()));
    assert_eq!(drawn_order(cx, &s), want);

    let other = LogsRange::STOPS
        .into_iter()
        .find(|r| *r != cx.update(|cx| page.read(cx).range()))
        .unwrap();
    support::click_id(cx, s.win, ids::logstf_range_stop(other));
    assert_eq!(cx.update(|cx| page.read(cx).class_sort()), sort, "kept");
}

#[gpui_kit::test]
fn an_open_class_keeps_its_weapons_under_its_row_after_a_sort(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    serve_two_logs(&server);
    let s = shell(cx, &env, &server.uri(), &[(ARIE, "Arie")]);
    let page = open_page(cx, &s);
    support::click_id(cx, s.win, ids::logstf_class(TfClass::Scout));
    support::wait_real(cx, "the weapons", |cx| {
        cx.update(|cx| page.read(cx).class_weapons().map(|(c, _)| c)) == Some(TfClass::Scout)
    });
    let mut moved = false;
    for label in ["Kills/min", "Kills/min", "Played"] {
        support::click_id(cx, s.win, ids::logstf_class_head(label));
        let order = drawn_order(cx, &s);
        let at = order.iter().position(|c| *c == TfClass::Scout).unwrap();
        moved |= at != 0;
        let row = support::bounds_of(cx, s.win, ids::logstf_class(TfClass::Scout)).unwrap();
        let block = support::bounds_of(cx, s.win, ids::LOGSTF_CLASS_WEAPONS).expect("the block");
        assert!(
            block.top() >= row.bottom(),
            "{label}: {block:?} not under {row:?}"
        );
        if let Some(next) = order.get(at + 1) {
            let after = support::bounds_of(cx, s.win, ids::logstf_class(*next)).unwrap();
            assert!(
                block.bottom() <= after.top(),
                "{label}: {block:?} not over {next:?}"
            );
        }
    }
    assert!(moved, "some sort moved Scout off the top");
}

#[gpui_kit::test]
fn low_to_high_puts_empty_medic_cells_first_among_played_rows(cx: &mut TestAppContext) {
    // A 6v6 Medic given short Scout and Soldier stints, so empty Heals cells sit beside his.
    const MEDIC: u64 = 175_790_976;
    let mut sixes: serde_json::Value = serde_json::from_str(SIXES).unwrap();
    let stints = sixes["players"]["[U:1:175790976]"]["class_stats"]
        .as_array_mut()
        .unwrap();
    for class in ["scout", "soldier"] {
        stints.push(serde_json::json!({"type": class, "kills": 1, "assists": 0,
            "deaths": 1, "dmg": 100, "total_time": 120, "weapon": {}}));
    }
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_bytes("/api/v1/log", list_body(&[(3, day_ago(1))]));
    server.mount_bytes("/json/3", serde_json::to_vec(&sixes).unwrap());
    let s = shell(cx, &env, &server.uri(), &[(MEDIC, "Medic")]);
    let page = open_page(cx, &s);
    let averages = cx.update(|cx| page.read(cx).averages().unwrap().clone());
    let played = |c: TfClass| averages.iter().any(|a| a.class() == c && a.played());
    assert!(played(TfClass::Scout) && played(TfClass::Soldier) && played(TfClass::Medic));
    support::click_id(cx, s.win, ids::logstf_class_head("Heals/min"));
    support::click_id(cx, s.win, ids::logstf_class_head("Heals/min"));
    let mut want = vec![TfClass::Scout, TfClass::Soldier, TfClass::Medic];
    want.extend(TfClass::ALL.into_iter().filter(|c| !played(*c)));
    assert_eq!(drawn_order(cx, &s), want);
}

#[gpui_kit::test]
fn each_number_title_ends_its_column_and_class_reads_from_the_left(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    serve_sixes(&server);
    let s = shell(cx, &env, &server.uri(), &[(ARIE, "Arie")]);
    let _page = open_page(cx, &s);
    let bounds = |cx: &mut TestAppContext, id: gpui_kit::ElementId| {
        support::bounds_of(cx, s.win, id).unwrap()
    };
    // The table's top edge is the lowest of its rows' tops, whatever order they sort into.
    let rows_top = |cx: &mut TestAppContext| {
        TfClass::ALL
            .into_iter()
            .map(|class| f32::from(bounds(cx, ids::logstf_class(class)).top()))
            .fold(f32::MAX, f32::min)
    };
    let mut titles = vec!["Class"];
    titles.extend(COLUMNS);
    titles.extend(["Heals/min", "Ubers/10 min"]);
    for label in titles {
        let before = bounds(cx, ids::logstf_class_title(label));
        let (head, top) = (bounds(cx, ids::logstf_class_head(label)), rows_top(cx));
        support::click_id(cx, s.win, ids::logstf_class_head(label));
        let title = bounds(cx, ids::logstf_class_title(label));
        let arrow = bounds(cx, ids::logstf_class_arrow(label));
        let sorted = bounds(cx, ids::logstf_class_head(label));
        // Sorting moves nothing: not the title, the header's height or the rows under it.
        assert_eq!(title, before, "{label} jumped when sorted");
        assert_eq!(sorted, head, "{label}'s button changed when sorted");
        assert_eq!(rows_top(cx), top, "{label}: the header changed height");
        // The arrow sits on the title's inner side, and the two fit inside the button.
        let left = f32::from(title.left().min(arrow.left()));
        let right = f32::from(title.right().max(arrow.right()));
        assert!(
            left >= f32::from(head.left()) - 0.5 && right <= f32::from(head.right()) + 0.5,
            "{label}: {title:?} and {arrow:?} spill out of {head:?}"
        );
        if label == "Class" {
            // The class title starts over the row's icon, past its 8 px padding and border.
            let row = bounds(cx, ids::logstf_class(TfClass::Scout));
            let icon_left = f32::from(row.left()) + 9.;
            assert!(
                (f32::from(title.left()) - icon_left).abs() <= 1.,
                "{title:?} not over the icon at {icon_left}"
            );
            assert!(
                arrow.left() >= title.right(),
                "{arrow:?} not after {title:?}"
            );
        } else {
            // A number title ends where its right-aligned numbers do.
            assert!(
                (f32::from(title.right()) - f32::from(head.right())).abs() <= 0.5,
                "{label}: {title:?} not at the end of {head:?}"
            );
            assert!(
                arrow.right() <= title.left(),
                "{label}: {arrow:?} not before {title:?}"
            );
        }
    }
}

#[gpui_kit::test]
fn the_class_column_holds_the_longest_class_name_in_english_and_russian(cx: &mut TestAppContext) {
    use gpui_kit::component::ActiveTheme as _;
    let env = support::env();
    let server = support::StoreServer::start();
    serve_sixes(&server);
    let s = shell(cx, &env, &server.uri(), &[(ARIE, "Arie")]);
    let _page = open_page(cx, &s);
    let names = [
        "Scout",
        "Soldier",
        "Pyro",
        "Demoman",
        "Heavy",
        "Engineer",
        "Medic",
        "Sniper",
        "Spy",
        "Разведчик",
        "Солдат",
        "Поджигатель",
        "Подрывник",
        "Пулемётчик",
        "Инженер",
        "Медик",
        "Снайпер",
        "Шпион",
    ];
    // Each name is semibold text-sm, after a 20 px icon and an 8 px gap.
    let widest = cx
        .update_window(s.win, |_, w, cx| {
            let mut font = gpui_kit::font(cx.theme().font_family.clone());
            font.weight = gpui_kit::FontWeight::SEMIBOLD;
            let size = gpui_kit::rems(0.875).to_pixels(w.rem_size());
            names
                .iter()
                .map(|name| {
                    let run = gpui_kit::TextRun {
                        len: name.len(),
                        font: font.clone(),
                        ..Default::default()
                    };
                    let line = w
                        .text_system()
                        .shape_line((*name).into(), size, &[run], None);
                    f32::from(line.width)
                })
                .fold(0., f32::max)
        })
        .unwrap();
    let column = support::bounds_of(cx, s.win, ids::logstf_class_head("Class")).unwrap();
    assert!(
        20. + 8. + widest <= f32::from(column.size.width),
        "{widest} px of name does not fit {column:?}"
    );
}
