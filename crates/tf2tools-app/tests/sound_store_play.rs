use crate::support;

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::AppContext as _;

use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use tf2tools_app::audio::AudioCall;
use tf2tools_app::ids;
use tf2tools_app::shell::route::Page;
use tf2tools_core::{GbId, StoreItemId, StoreKind};

const S: StoreKind = StoreKind::Sounds;

fn gb(id: u64) -> StoreItemId {
    StoreItemId::GameBanana(GbId::new(id))
}

#[gpui_kit::test]
fn the_play_button_plays_the_preview_and_a_second_click_stops_it(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let url = server.mount_preview(1, vec![4, 5, 6]);
    let w = support::sound_store_window(cx, &env, &server, |env| {
        support::seed_sounds(
            env,
            &[
                (1, "Ding", "hitsound", Some(url.as_str())),
                (2, "Boom", "killsound", None),
            ],
        );
    });
    assert!(
        !support::present(cx, w.win, ids::store_play(S, &gb(2))),
        "no preview, no play button"
    );
    support::click_id(cx, w.win, ids::store_play(S, &gb(1)));
    support::wait_real(cx, "the preview", |_| w.audio.plays().len() == 1);
    assert_eq!(w.audio.plays()[0].0, vec![4, 5, 6]);
    assert_eq!(
        cx.update(|cx| w.page.read(cx).playing(cx)),
        Some(GbId::new(1))
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::SOUND_PLAYER_NAME).as_deref(),
        Some("Ding")
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::SOUND_PLAYER_SUBTITLE).as_deref(),
        Some("by vex")
    );
    support::click_id(cx, w.win, ids::store_play(S, &gb(1)));
    assert_eq!(cx.update(|cx| w.page.read(cx).playing(cx)), None);
    assert_eq!(w.audio.calls().last(), Some(&AudioCall::Stop));
    assert_eq!(w.audio.plays().len(), 1, "a stop fetches and plays nothing");
}

#[gpui_kit::test]
fn a_failed_preview_toasts_and_clears_the_player(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let missing = format!("{}/preview/1.mp3", server.uri());
    let w = support::sound_store_window(cx, &env, &server, |env| {
        support::seed_sounds(env, &[(1, "Ding", "hitsound", Some(missing.as_str()))]);
    });
    support::click_id(cx, w.win, ids::store_play(S, &gb(1)));
    support::wait_real(cx, "the error toast", |cx| {
        support::present(cx, w.win, ids::TOAST)
    });
    let toast = support::label_of(cx, w.win, ids::TOAST).unwrap();
    assert!(toast.starts_with("Couldn't play the preview."), "{toast}");
    assert_eq!(cx.update(|cx| w.page.read(cx).playing(cx)), None);
    assert!(w.audio.plays().is_empty());
}

// The card's play button names what a click does: Stop while its preview plays, Play again
// after a stop and after a preview that fails.
#[gpui_kit::test]
fn the_card_play_button_reads_stop_while_playing_and_play_after(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let env = support::env();
    let server = support::StoreServer::start();
    let url = server.mount_preview(1, vec![4, 5, 6]);
    let missing = format!("{}/preview/2.mp3", server.uri());
    let w = support::sound_store_window(cx, &env, &server, |env| {
        support::seed_sounds(
            env,
            &[
                (1, "Ding", "hitsound", Some(url.as_str())),
                (2, "Boom", "killsound", Some(missing.as_str())),
            ],
        );
    });
    let win = w.win;
    let label = move |cx: &mut TestAppContext, id: u64| {
        support::label_of(cx, win, ids::store_play(S, &gb(id)))
    };
    assert_eq!(label(cx, 1).as_deref(), Some("Play"));
    support::click_id(cx, win, ids::store_play(S, &gb(1)));
    support::wait_real(cx, "the preview", |_| w.audio.plays().len() == 1);
    assert_eq!(label(cx, 1).as_deref(), Some("Stop"));
    assert_eq!(
        label(cx, 2).as_deref(),
        Some("Play"),
        "only the playing card flips"
    );
    support::click_id(cx, win, ids::store_play(S, &gb(1)));
    assert_eq!(cx.update(|cx| w.page.read(cx).playing(cx)), None);
    assert_eq!(label(cx, 1).as_deref(), Some("Play"), "after a stop");
    support::click_id(cx, win, ids::store_play(S, &gb(2)));
    support::wait_real(cx, "the error toast", |cx| {
        support::present(cx, win, ids::TOAST)
    });
    assert_eq!(cx.update(|cx| w.page.read(cx).playing(cx)), None);
    assert_eq!(
        label(cx, 2).as_deref(),
        Some("Play"),
        "after a failed preview"
    );
}

#[gpui_kit::test]
fn the_preview_buttons_have_v5_s_sizes(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let url = server.mount_preview(1, vec![4, 5, 6]);
    let w = support::sound_store_window(cx, &env, &server, |env| {
        support::seed_sounds(env, &[(1, "Ding", "hitsound", Some(url.as_str()))]);
    });
    let card = support::bounds_of(cx, w.win, ids::store_card(S, &gb(1))).unwrap();
    let play = support::bounds_of(cx, w.win, ids::store_play(S, &gb(1))).unwrap();
    // v5's size="icon" ghost button (size-9), at the card's right beside name and author.
    assert_eq!(
        (play.size.width, play.size.height),
        (gpui_kit::px(36.), gpui_kit::px(36.))
    );
    assert!(play.origin.x > card.origin.x + card.size.width / 2.);
    support::click_id(cx, w.win, ids::store_card_image(S, &gb(1)));
    support::wait_real(cx, "the detail's preview button", |cx| {
        support::present(cx, w.win, ids::STORE_PREVIEW)
    });
    let preview = support::bounds_of(cx, w.win, ids::STORE_PREVIEW).unwrap();
    assert_eq!(preview.size.height, gpui_kit::px(32.));
    assert!(
        preview.size.width < gpui_kit::px(200.),
        "{:?}",
        preview.size.width
    );
}

#[gpui_kit::test]
fn a_sound_with_an_empty_preview_url_has_no_play_button(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, |env| {
        support::seed_sounds(env, &[(3, "Quiet", "hitsound", Some(""))]);
    });
    assert!(support::present(cx, w.win, ids::store_card(S, &gb(3))));
    assert!(!support::present(cx, w.win, ids::store_play(S, &gb(3))));
}

#[gpui_kit::test]
fn a_volume_change_does_not_redraw_the_cards(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let w = support::sound_store_window(cx, &env, &server, |env| {
        support::seed_sounds(env, &[(1, "Ding", "hitsound", None)]);
    });
    let grid = cx.update(|cx| w.page.read(cx).grid().clone());
    let redraws = Rc::new(Cell::new(0));
    let seen = Rc::clone(&redraws);
    let _sub = cx.update(|cx| cx.observe(&grid, move |_, _| seen.set(seen.get() + 1)));
    let slider = cx.update(|cx| w.page.read(cx).player().read(cx).volume().clone());
    for value in [30., 40., 50.] {
        cx.update_window(w.win, |_, window, cx| {
            slider.update(cx, |state, cx| state.set_value(value, window, cx))
        })
        .unwrap();
        support::settle(cx, w.win);
    }
    assert_eq!(redraws.get(), 0);
}

/// Twenty playable sounds, so the grid's last cards sit under the floating player.
fn seed_many(env: &support::Env, url: &str) {
    let names: Vec<String> = (1..=20).map(|n| format!("Sound {n}")).collect();
    let rows: Vec<(i64, &str, &str, Option<&str>)> = names
        .iter()
        .zip(1..)
        .map(|(name, id)| (id, name.as_str(), "hitsound", Some(url)))
        .collect();
    support::seed_sounds(env, &rows);
}

/// The first of the twenty sounds whose play button is on screen; the grid also builds a row
/// past the window's foot.
fn shown(cx: &mut TestAppContext, w: &support::SoundStoreWindow) -> u64 {
    let foot = support::viewport(cx, w.win).height;
    (1..=20)
        .find(|&n| {
            support::bounds_of(cx, w.win, ids::store_play(S, &gb(n)))
                .is_some_and(|play| play.bottom() <= foot)
        })
        .expect("a drawn card")
}

#[gpui_kit::test]
fn the_player_s_stop_over_a_card_only_stops(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let url = server.mount_preview(1, vec![4, 5, 6]);
    let w = support::sound_store_window(cx, &env, &server, |env| seed_many(env, &url));
    let n = shown(cx, &w);
    support::click_id(cx, w.win, ids::store_play(S, &gb(n)));
    support::wait_real(cx, "the preview", |_| w.audio.plays().len() == 1);
    let stop = support::bounds_of(cx, w.win, ids::SOUND_PLAYER_STOP).expect("the stop button");
    assert!(
        (1..=20).any(
            |n| support::bounds_of(cx, w.win, ids::store_card(S, &gb(n)))
                .is_some_and(|card| card.contains(&stop.center()))
        ),
        "a card must sit under the player for this test to mean anything"
    );
    support::click_id(cx, w.win, ids::SOUND_PLAYER_STOP);
    assert_eq!(cx.update(|cx| w.page.read(cx).playing(cx)), None);
    assert!(
        !support::present(cx, w.win, ids::STORE_DETAIL),
        "the click stops at the player and never opens the card under it"
    );
}

// With a preview playing, the grid's full last row scrolls clear of the player pinned over the
// grid's bottom-right corner, so its Download stays reachable.
#[gpui_kit::test]
fn the_last_row_scrolls_clear_of_the_playing_player(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let url = server.mount_preview(1, vec![4, 5, 6]);
    let w = support::sound_store_window(cx, &env, &server, |env| {
        let names: Vec<String> = (1..=24).map(|n| format!("Sound {n}")).collect();
        let rows: Vec<(i64, &str, &str, Option<&str>)> = names
            .iter()
            .zip(1..)
            .map(|(name, id)| (id, name.as_str(), "hitsound", Some(url.as_str())))
            .collect();
        support::seed_sounds(env, &rows);
    });
    let n = shown(cx, &w);
    support::click_id(cx, w.win, ids::store_play(S, &gb(n)));
    support::wait_real(cx, "the preview", |_| w.audio.plays().len() == 1);
    for _ in 0..80 {
        let notch = gpui_kit::ScrollDelta::Lines(gpui_kit::point(0., -3.));
        cx.update_window(w.win, |_, win, cx| {
            win.scroll(ids::page(Page::SoundStore), notch, cx)
        })
        .unwrap();
        cx.run_until_parked();
    }
    let player = support::bounds_of(cx, w.win, ids::SOUND_PLAYER).expect("the player");
    let drawn: Vec<_> = (1..=24)
        .filter_map(|n| support::bounds_of(cx, w.win, ids::store_card(S, &gb(n))))
        .collect();
    let bottom = drawn
        .iter()
        .map(|b| b.bottom())
        .fold(gpui_kit::px(0.), gpui_kit::Pixels::max);
    let row: Vec<_> = drawn.iter().filter(|b| b.bottom() == bottom).collect();
    assert!(row.len() >= 2, "a full last row is drawn: {row:?}");
    assert!(
        row.iter().all(|b| !b.intersects(&player)),
        "the player {player:?} covers a card of the last row {row:?}"
    );
}

// A modal dims everything behind it, the player included: its backdrop takes the press meant
// for the player's stop, and the detail's own preview button stops the sound instead.
#[gpui_kit::test]
fn an_open_detail_dims_the_player_under_its_backdrop(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let url = server.mount_preview(1, vec![4, 5, 6]);
    let w = support::sound_store_window(cx, &env, &server, |env| seed_many(env, &url));
    let n = shown(cx, &w);
    support::click_id(cx, w.win, ids::store_card_image(S, &gb(n)));
    assert!(support::present(cx, w.win, ids::STORE_DETAIL));
    support::click_id(cx, w.win, ids::STORE_PREVIEW);
    support::wait_real(cx, "the preview", |_| w.audio.plays().len() == 1);
    assert!(support::present(cx, w.win, ids::SOUND_PLAYER));
    support::click_id(cx, w.win, ids::SOUND_PLAYER_STOP);
    assert_eq!(
        cx.update(|cx| w.page.read(cx).playing(cx)),
        Some(GbId::new(n)),
        "the dialog's backdrop sits over the player, so its stop takes no press"
    );
    if support::present(cx, w.win, ids::STORE_DETAIL) {
        support::click_id(cx, w.win, ids::STORE_PREVIEW);
        assert_eq!(cx.update(|cx| w.page.read(cx).playing(cx)), None);
    }
}

// A preview the loopback server answers only after this long, so the loading phase is visible.
const SLOW: std::time::Duration = std::time::Duration::from_millis(1500);

// Pumps the app for `for_how_long` of real time, so a slow response has landed by the end.
fn idle_real(cx: &mut TestAppContext, for_how_long: std::time::Duration) {
    let until = std::time::Instant::now() + for_how_long;
    support::wait_real(cx, "the wait", |_| std::time::Instant::now() >= until);
}

#[gpui_kit::test]
fn the_card_play_button_spins_while_the_preview_loads(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let env = support::env();
    let server = support::StoreServer::start();
    let url = server.mount_preview_after(1, vec![4, 5, 6], SLOW);
    let w = support::sound_store_window(cx, &env, &server, |env| {
        support::seed_sounds(env, &[(1, "Ding", "hitsound", Some(url.as_str()))]);
    });
    let win = w.win;
    support::click_id(cx, win, ids::store_play(S, &gb(1)));
    assert!(support::present(
        cx,
        win,
        ids::store_play_spinner(S, &gb(1))
    ));
    assert_eq!(
        support::label_of(cx, win, ids::store_play(S, &gb(1))).as_deref(),
        Some("Cancel")
    );
    let loading = support::bounds_of(cx, win, ids::store_play(S, &gb(1))).unwrap();
    assert_eq!(
        (loading.size.width, loading.size.height),
        (gpui_kit::px(36.), gpui_kit::px(36.)),
        "the spinner keeps v5's size-9 button"
    );
    support::wait_real(cx, "the preview", |_| w.audio.plays().len() == 1);
    assert_eq!(
        support::label_of(cx, win, ids::store_play(S, &gb(1))).as_deref(),
        Some("Stop")
    );
    assert!(!support::present(
        cx,
        win,
        ids::store_play_spinner(S, &gb(1))
    ));
    w.audio.finish();
    support::wait_real(cx, "the end", |cx| {
        support::label_of(cx, win, ids::store_play(S, &gb(1))).as_deref() == Some("Play")
    });
}

#[gpui_kit::test]
fn a_click_on_a_loading_card_cancels_the_preview(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let env = support::env();
    let server = support::StoreServer::start();
    let url = server.mount_preview_after(1, vec![4, 5, 6], SLOW);
    let w = support::sound_store_window(cx, &env, &server, |env| {
        support::seed_sounds(env, &[(1, "Ding", "hitsound", Some(url.as_str()))]);
    });
    let win = w.win;
    support::click_id(cx, win, ids::store_play(S, &gb(1)));
    assert!(support::present(
        cx,
        win,
        ids::store_play_spinner(S, &gb(1))
    ));
    support::click_id(cx, win, ids::store_play(S, &gb(1)));
    assert_eq!(
        support::label_of(cx, win, ids::store_play(S, &gb(1))).as_deref(),
        Some("Play")
    );
    assert!(!support::present(
        cx,
        win,
        ids::store_play_spinner(S, &gb(1))
    ));
    idle_real(cx, SLOW + std::time::Duration::from_millis(500));
    assert!(
        w.audio.plays().is_empty(),
        "a cancelled preview never plays"
    );
    assert_eq!(cx.update(|cx| w.page.read(cx).playing(cx)), None);
}

#[gpui_kit::test]
fn only_the_newest_loading_card_spins(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let env = support::env();
    let server = support::StoreServer::start();
    let one = server.mount_preview_after(1, vec![1], SLOW);
    let two = server.mount_preview_after(2, vec![2], SLOW);
    let w = support::sound_store_window(cx, &env, &server, |env| {
        support::seed_sounds(
            env,
            &[
                (1, "Ding", "hitsound", Some(one.as_str())),
                (2, "Boom", "killsound", Some(two.as_str())),
            ],
        );
    });
    let win = w.win;
    support::click_id(cx, win, ids::store_play(S, &gb(1)));
    assert!(support::present(
        cx,
        win,
        ids::store_play_spinner(S, &gb(1))
    ));
    support::click_id(cx, win, ids::store_play(S, &gb(2)));
    assert!(support::present(
        cx,
        win,
        ids::store_play_spinner(S, &gb(2))
    ));
    assert!(!support::present(
        cx,
        win,
        ids::store_play_spinner(S, &gb(1))
    ));
    assert_eq!(
        support::label_of(cx, win, ids::store_play(S, &gb(1))).as_deref(),
        Some("Play")
    );
    support::wait_real(cx, "the second preview", |_| w.audio.plays().len() == 1);
    assert_eq!(w.audio.plays()[0].0, vec![2]);
}

#[gpui_kit::test]
fn a_slow_missing_preview_spins_then_toasts(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let env = support::env();
    let server = support::StoreServer::start();
    server.mount_status_after("/preview/1.mp3", 404, SLOW);
    let missing = format!("{}/preview/1.mp3", server.uri());
    let w = support::sound_store_window(cx, &env, &server, |env| {
        support::seed_sounds(env, &[(1, "Ding", "hitsound", Some(missing.as_str()))]);
    });
    let win = w.win;
    support::click_id(cx, win, ids::store_play(S, &gb(1)));
    assert!(support::present(
        cx,
        win,
        ids::store_play_spinner(S, &gb(1))
    ));
    support::wait_real(cx, "the error toast", |cx| {
        support::present(cx, win, ids::TOAST)
    });
    let toast = support::label_of(cx, win, ids::TOAST).unwrap();
    assert!(toast.starts_with("Couldn't play the preview."), "{toast}");
    assert!(!support::present(
        cx,
        win,
        ids::store_play_spinner(S, &gb(1))
    ));
    assert_eq!(
        support::label_of(cx, win, ids::store_play(S, &gb(1))).as_deref(),
        Some("Play")
    );
}

#[gpui_kit::test]
fn the_detail_preview_button_spins_while_the_preview_loads(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let env = support::env();
    let server = support::StoreServer::start();
    let url = server.mount_preview_after(1, vec![4, 5, 6], SLOW);
    let w = support::sound_store_window(cx, &env, &server, |env| {
        support::seed_sounds(env, &[(1, "Ding", "hitsound", Some(url.as_str()))]);
    });
    let win = w.win;
    support::click_id(cx, win, ids::store_card_image(S, &gb(1)));
    support::wait_real(cx, "the detail's preview button", |cx| {
        support::present(cx, win, ids::STORE_PREVIEW)
    });
    // The shown text, read off its own element, follows the state as the accessible name does.
    let shown = move |cx: &mut TestAppContext| support::label_of(cx, win, ids::STORE_PREVIEW_LABEL);
    assert_eq!(shown(cx).as_deref(), Some("Play Preview"));
    support::click_id(cx, win, ids::STORE_PREVIEW);
    assert!(support::present(cx, win, ids::STORE_PREVIEW_SPINNER));
    assert_eq!(
        support::label_of(cx, win, ids::STORE_PREVIEW).as_deref(),
        Some("Cancel")
    );
    assert_eq!(shown(cx).as_deref(), Some("Cancel"));
    support::wait_real(cx, "the preview", |_| w.audio.plays().len() == 1);
    assert!(!support::present(cx, win, ids::STORE_PREVIEW_SPINNER));
    assert_eq!(
        support::label_of(cx, win, ids::STORE_PREVIEW).as_deref(),
        Some("Stop Preview")
    );
    assert_eq!(shown(cx).as_deref(), Some("Stop Preview"));
}

// The spinner stands in for the 16 px icon: drawn inside the button, never larger than the icon.
#[gpui_kit::test]
fn the_card_spinner_fits_inside_its_button(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let env = support::env();
    let server = support::StoreServer::start();
    let url = server.mount_preview_after(1, vec![4, 5, 6], SLOW);
    let w = support::sound_store_window(cx, &env, &server, |env| {
        support::seed_sounds(env, &[(1, "Ding", "hitsound", Some(url.as_str()))]);
    });
    let win = w.win;
    support::click_id(cx, win, ids::store_play(S, &gb(1)));
    let button = support::bounds_of(cx, win, ids::store_play(S, &gb(1))).unwrap();
    let spinner = support::bounds_of(cx, win, ids::store_play_spinner(S, &gb(1))).unwrap();
    assert!(
        button.contains(&spinner.origin) && button.contains(&spinner.bottom_right()),
        "{spinner:?} inside {button:?}"
    );
    assert!(
        spinner.size.width <= gpui_kit::px(16.) && spinner.size.height <= gpui_kit::px(16.),
        "{:?}",
        spinner.size
    );
}

// Loading reads "Stop Preview" beside the spinner, so the button keeps its width when it plays.
#[gpui_kit::test]
fn the_detail_preview_button_keeps_its_width_from_loading_to_playing(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let env = support::env();
    let server = support::StoreServer::start();
    let url = server.mount_preview_after(1, vec![4, 5, 6], SLOW);
    let w = support::sound_store_window(cx, &env, &server, |env| {
        support::seed_sounds(env, &[(1, "Ding", "hitsound", Some(url.as_str()))]);
    });
    let win = w.win;
    support::click_id(cx, win, ids::store_card_image(S, &gb(1)));
    support::wait_real(cx, "the detail's preview button", |cx| {
        support::present(cx, win, ids::STORE_PREVIEW)
    });
    let idle = support::bounds_of(cx, win, ids::STORE_PREVIEW).unwrap();
    support::click_id(cx, win, ids::STORE_PREVIEW);
    assert!(support::present(cx, win, ids::STORE_PREVIEW_SPINNER));
    let loading = support::bounds_of(cx, win, ids::STORE_PREVIEW).unwrap();
    support::wait_real(cx, "the preview", |_| w.audio.plays().len() == 1);
    let playing = support::bounds_of(cx, win, ids::STORE_PREVIEW).unwrap();
    assert_eq!(loading.size.width, playing.size.width);
    assert_eq!(
        idle.size.width, playing.size.width,
        "the idle button is as wide too"
    );
}

#[gpui_kit::test]
fn a_preview_by_nobody_known_has_no_author_line(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let url = server.mount_preview(1, vec![4, 5, 6]);
    let w = support::sound_store_window(cx, &env, &server, |env| {
        support::seed_sounds(env, &[(1, "Ding", "hitsound", Some(url.as_str()))]);
        support::addons::sql(env, "UPDATE store_sounds SET author = 'Unknown'");
    });
    support::click_id(cx, w.win, ids::store_play(S, &gb(1)));
    support::wait_real(cx, "the preview", |_| w.audio.plays().len() == 1);
    support::settle(cx, w.win);
    assert!(support::present(cx, w.win, ids::SOUND_PLAYER_NAME));
    assert!(!support::present(cx, w.win, ids::SOUND_PLAYER_SUBTITLE));
}
