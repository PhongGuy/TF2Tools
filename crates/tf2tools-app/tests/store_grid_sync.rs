use crate::support;

use std::time::Duration;

use gpui_kit::{
    AppContext as _, InputEvent as _, Modifiers, MouseMoveEvent, TestAppContext, point, px,
};
use tf2tools_app::ids;
use tf2tools_app::store_grid::StoreGridConfig;
use tf2tools_app::sync::SyncSummary;
use tf2tools_core::{GbId, StoreItemId, StoreKind, StoreSort};

fn card(id: u64) -> gpui_kit::ElementId {
    ids::store_card(
        StoreKind::Crosshairs,
        &StoreItemId::GameBanana(GbId::new(id)),
    )
}

fn pointer_out(cx: &mut TestAppContext, win: gpui_kit::AnyWindowHandle) {
    let away = MouseMoveEvent {
        position: point(px(-1.), px(-1.)),
        pressed_button: None,
        modifiers: Modifiers::default(),
    };
    cx.update_window(win, |_, w, cx| {
        let _ = w.dispatch_event(away.to_platform_input(), cx);
    })
    .unwrap();
    support::settle(cx, win);
}

#[gpui_kit::test]
fn sync_progress_requeries_once_a_second_and_keeps_the_first_visible_card(cx: &mut TestAppContext) {
    let env = support::env();
    let (hub, runs) = support::fake_hub(cx);
    let config = StoreGridConfig::new(StoreKind::Crosshairs);
    let (win, grid) = support::store_grid_window(cx, &env, config, |env| {
        support::seed_crosshairs(env, 1..=150, 0, false)
    });
    support::wait_real(cx, "the grid", |cx| {
        cx.update(|cx| grid.read(cx).is_loaded())
    });
    // Row 1 at the top, so row 5 (its first card index 20, crosshair 130) is in view and the
    // built rows stay clear of the near-end page as the re-reads push the cards down.
    cx.update(|cx| {
        let cards = grid.read(cx).card_grid();
        cards.set_scrolled_past_top(cards.row_height().expect("a laid-out grid"));
    });
    support::settle(cx, win);
    // The grid now fills the page under the test kit's resting pointer, which would hold the
    // re-queries; take the pointer out of the window.
    pointer_out(cx, win);
    let before = support::bounds_of(cx, win, card(130)).unwrap().origin.y;

    cx.update(|cx| hub.update(cx, |h, cx| h.start(StoreKind::Crosshairs, false, cx)));
    let run = runs.recv_timeout(Duration::from_secs(5)).unwrap();
    support::seed_crosshairs(&env, 1001..=1008, 5_000, false);
    run.report(8, 158);
    support::wait_hub(cx, "the first re-query", |cx| {
        cx.update(|cx| grid.read(cx).requeries() == 1)
    });
    support::settle(cx, win);
    assert_eq!(
        support::bounds_of(cx, win, card(130)).unwrap().origin.y,
        before
    );
    // The reload re-reads the 60 loaded from the top; the new cards lead it.
    assert_eq!(cx.update(|cx| grid.read(cx).cards().len()), 60);
    assert_eq!(
        cx.update(|cx| grid.read(cx).cards()[0].name.clone()),
        "Cross 1008"
    );

    // A report within the second waits for the trailing run.
    support::seed_crosshairs(&env, 1009..=1010, 5_000, false);
    run.report(10, 160);
    support::next_repaint(cx);
    assert_eq!(cx.update(|cx| grid.read(cx).requeries()), 1);
    support::wait_hub(cx, "the trailing re-query", |cx| {
        cx.update(|cx| grid.read(cx).requeries() == 2)
    });
    assert_eq!(
        cx.update(|cx| grid.read(cx).cards()[0].name.clone()),
        "Cross 1010"
    );

    // The closing re-query fails: the cards, their place and the error line stay as they were.
    let db = rusqlite::Connection::open(env.data.db_path()).unwrap();
    db.execute_batch("ALTER TABLE store_crosshairs RENAME TO hidden")
        .unwrap();
    run.finish(Ok(SyncSummary::default()));
    support::wait_hub(cx, "the closing re-query", |cx| {
        cx.update(|cx| grid.read(cx).requeries() == 3)
    });
    support::settle(cx, win);
    assert_eq!(
        support::bounds_of(cx, win, card(130)).unwrap().origin.y,
        before
    );
    assert_eq!(cx.update(|cx| grid.read(cx).cards().len()), 60);
    assert!(!support::present(cx, win, ids::STORE_ERROR));
    db.execute_batch("ALTER TABLE hidden RENAME TO store_crosshairs")
        .unwrap();
}

#[gpui_kit::test]
fn a_new_query_drops_the_trailing_requery_without_stalling_the_next(cx: &mut TestAppContext) {
    let env = support::env();
    let (hub, runs) = support::fake_hub(cx);
    let config = StoreGridConfig::new(StoreKind::Crosshairs);
    let (_win, grid) = support::store_grid_window(cx, &env, config, |env| {
        support::seed_crosshairs(env, 1..=10, 0, false)
    });
    support::wait_real(cx, "the grid", |cx| {
        cx.update(|cx| grid.read(cx).is_loaded())
    });
    cx.update(|cx| hub.update(cx, |h, cx| h.start(StoreKind::Crosshairs, false, cx)));
    let run = runs.recv_timeout(Duration::from_secs(5)).unwrap();
    run.report(1, 10);
    support::wait_hub(cx, "the first re-query", |cx| {
        cx.update(|cx| grid.read(cx).requeries() == 1)
    });

    // A report within the second schedules a trailing re-query; a new sort drops it.
    run.report(2, 10);
    support::next_repaint(cx);
    cx.update(|cx| grid.update(cx, |g, cx| g.set_sort(StoreSort::Newest, cx)));
    for _ in 0..15 {
        support::next_repaint(cx);
    }
    assert_eq!(cx.update(|cx| grid.read(cx).requeries()), 1);

    // The throttle is free again: the next report re-queries at once.
    run.report(3, 10);
    support::wait_hub(cx, "the next re-query", |cx| {
        cx.update(|cx| grid.read(cx).requeries() == 2)
    });
}

// Moves the pointer to `at`, as a player's mouse would.
fn point_at(
    cx: &mut TestAppContext,
    win: gpui_kit::AnyWindowHandle,
    at: gpui_kit::Point<gpui_kit::Pixels>,
) {
    cx.update_window(win, |_, w, cx| {
        let moved = gpui_kit::MouseMoveEvent {
            position: at,
            pressed_button: None,
            modifiers: gpui_kit::Modifiers::default(),
        };
        let _ = w.dispatch_event(gpui_kit::InputEvent::to_platform_input(moved), cx);
    })
    .unwrap();
    support::settle(cx, win);
}

#[gpui_kit::test]
fn a_sync_leaves_the_cards_under_the_pointer_in_place_until_it_leaves(cx: &mut TestAppContext) {
    let env = support::env();
    let (hub, runs) = support::fake_hub(cx);
    let config = StoreGridConfig::new(StoreKind::Crosshairs);
    let (win, grid) = support::store_grid_window(cx, &env, config, |env| {
        support::seed_crosshairs(env, 1..=10, 0, false)
    });
    support::wait_real(cx, "the grid", |cx| {
        cx.update(|cx| grid.read(cx).is_loaded())
    });
    let first = cx.update(|cx| grid.read(cx).cards()[0].name.clone());
    let over = support::bounds_of(cx, win, card(5)).unwrap().center();
    point_at(cx, win, over);

    cx.update(|cx| hub.update(cx, |h, cx| h.start(StoreKind::Crosshairs, false, cx)));
    let run = runs.recv_timeout(Duration::from_secs(5)).unwrap();
    support::seed_crosshairs(&env, 1001..=1002, 5_000, false);
    run.report(2, 12);
    // Well past the throttle's second: nothing re-reads while the player looks at the cards.
    for _ in 0..15 {
        support::next_repaint(cx);
    }
    assert_eq!(cx.update(|cx| grid.read(cx).requeries()), 0);
    assert_eq!(cx.update(|cx| grid.read(cx).cards()[0].name.clone()), first);

    // The pointer leaves the cards: the owed re-read runs and the new cards lead.
    let away = support::bounds_of(cx, win, ids::STORE_COUNT)
        .unwrap()
        .center();
    point_at(cx, win, away);
    support::wait_hub(cx, "the owed re-query", |cx| {
        cx.update(|cx| grid.read(cx).requeries() == 1)
    });
    assert_eq!(
        cx.update(|cx| grid.read(cx).cards()[0].name.clone()),
        "Cross 1002"
    );
    run.finish(Ok(SyncSummary::default()));
}

#[gpui_kit::test]
fn a_search_lands_within_a_repaint_while_a_sync_reports_every_frame(cx: &mut TestAppContext) {
    let env = support::env();
    let (hub, runs) = support::fake_hub(cx);
    let config = StoreGridConfig::new(StoreKind::Crosshairs);
    let (_win, grid) = support::store_grid_window(cx, &env, config, |env| {
        support::seed_crosshairs(env, 1..=150, 0, false)
    });
    support::wait_real(cx, "the grid", |cx| {
        cx.update(|cx| grid.read(cx).is_loaded())
    });
    cx.update(|cx| hub.update(cx, |h, cx| h.start(StoreKind::Crosshairs, false, cx)));
    let run = runs.recv_timeout(Duration::from_secs(5)).unwrap();
    run.report(1, 1000);
    support::next_repaint(cx);
    cx.update(|cx| grid.update(cx, |g, cx| g.search_typed("Cross 7".into(), cx)));
    // The debounce is four repaints; the sync's re-reads must not hold the search back past it.
    let mut frames = 0;
    while cx.update(|cx| grid.read(cx).shown()) != Some(11) {
        assert!(frames < 6, "the search waited on the sync");
        frames += 1;
        run.report(1 + frames, 1000);
        support::next_repaint(cx);
    }
    assert_eq!(cx.update(|cx| grid.read(cx).search().to_owned()), "Cross 7");
    run.finish(Ok(SyncSummary::default()));
}

#[gpui_kit::test]
fn a_sync_requery_leaves_the_search_row_in_view(cx: &mut TestAppContext) {
    let env = support::env();
    let (hub, runs) = support::fake_hub(cx);
    let config = StoreGridConfig::new(StoreKind::Crosshairs);
    let (win, grid) = support::store_grid_window(cx, &env, config, |env| {
        support::seed_crosshairs(env, 1..=150, 0, false)
    });
    support::wait_real(cx, "the grid", |cx| {
        cx.update(|cx| grid.read(cx).is_loaded())
    });
    support::settle(cx, win);
    pointer_out(cx, win);
    let search = support::bounds_of(cx, win, ids::STORE_SEARCH).unwrap();

    // New cards lead the re-read, so the old first card moves down two rows; the page must not
    // follow it while the search row shows.
    cx.update(|cx| hub.update(cx, |h, cx| h.start(StoreKind::Crosshairs, false, cx)));
    let run = runs.recv_timeout(Duration::from_secs(5)).unwrap();
    support::seed_crosshairs(&env, 1001..=1008, 5_000, false);
    run.report(8, 158);
    support::wait_hub(cx, "the re-query", |cx| {
        cx.update(|cx| grid.read(cx).requeries() == 1)
    });
    support::settle(cx, win);
    assert_eq!(
        cx.update(|cx| grid.read(cx).cards()[0].name.clone()),
        "Cross 1008"
    );
    assert_eq!(
        cx.update(|cx| grid.read(cx).card_grid().scroll().offset().y),
        px(0.)
    );
    assert_eq!(
        support::bounds_of(cx, win, ids::STORE_SEARCH).unwrap(),
        search
    );
    run.finish(Ok(SyncSummary::default()));
}
