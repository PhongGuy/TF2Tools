//! Download on a Demos.tf row: the save dialog, progress and failures.
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::{TestAppContext, px, size};
use tf2tools_app::ids;
use tf2tools_app::picker::{PickKind, ScriptedPicker};

use crate::support;
use crate::support::demostf::{
    Demo, DemosTf, demo, demos_tf_shell_picking, list_body, mount_before, mount_first, wait_end,
    wait_ids,
};
use crate::support::inside;
use crate::support::logstf::{Gate, mount_held, requests_to};

const FILE: &[u8] = b"a demo file";
const ROUTE: &str = "/files/7.dem";

struct Saving {
    _env: support::Env,
    server: support::StoreServer,
    d: DemosTf,
    picker: Arc<ScriptedPicker>,
}

// demos.tf listing `demos` (ids 7 and up), then nothing older; `picks` queued for save dialogs.
fn served(cx: &mut TestAppContext, demos: &[Demo], picks: Vec<PathBuf>) -> Saving {
    let (env, server) = (support::env(), support::StoreServer::start());
    mount_first(&server, list_body(&server.uri(), demos));
    mount_before(&server, 7, 200, b"[]".to_vec());
    let picker = Arc::new(ScriptedPicker::new(picks));
    let d = demos_tf_shell_picking(cx, &env, &server.uri(), &[], Arc::clone(&picker));
    wait_ids(cx, &d.page, &demos.iter().map(|d| d.id).collect::<Vec<_>>());
    wait_end(cx, &d.page);
    support::settle(cx, d.s.win);
    Saving {
        _env: env,
        server,
        d,
        picker,
    }
}

fn toast(cx: &mut TestAppContext, s: &Saving) -> String {
    support::wait_real(cx, "the toast", |cx| {
        support::present(cx, s.d.s.win, ids::TOAST)
    });
    support::label_of(cx, s.d.s.win, ids::TOAST).unwrap()
}

fn idle(cx: &mut TestAppContext, s: &Saving) {
    support::wait_real(cx, "the save to end", |cx| {
        cx.update(|cx| s.d.page.read(cx).save_progress(7).is_none())
    });
}

#[gpui_kit::test]
fn download_saves_the_demo_where_the_player_chose(cx: &mut TestAppContext) {
    let target = tempfile::tempdir().unwrap();
    let path = target.path().join("my demo.dem");
    let s = served(cx, &[demo(7)], vec![path.clone()]);
    s.server.mount_bytes(ROUTE, FILE.to_vec());
    assert_eq!(
        support::label_of(cx, s.d.s.win, ids::demos_tf_download(7)).as_deref(),
        Some("Download demo")
    );
    support::click_id(cx, s.d.s.win, ids::demos_tf_download(7));
    let said = toast(cx, &s);
    assert!(said.starts_with("Demo downloaded"), "{said}");
    assert!(said.contains("my demo.dem"), "{said}");
    assert_eq!(std::fs::read(&path).unwrap(), FILE);
    assert_eq!(s.picker.suggested(), ["match-7.dem"]);
    assert_eq!(s.picker.asked(), [PickKind::Demo]);
}

#[gpui_kit::test]
fn a_private_demo_cannot_be_downloaded(cx: &mut TestAppContext) {
    let private = Demo {
        public: false,
        ..demo(7)
    };
    let s = served(cx, &[private], Vec::new());
    assert!(support::disabled_of(
        cx,
        s.d.s.win,
        ids::demos_tf_download(7)
    ));
}

// The disabled Download says why: the demo has no file to fetch.
#[gpui_kit::test]
fn a_private_demo_says_it_is_private(cx: &mut TestAppContext) {
    let private = Demo {
        public: false,
        ..demo(7)
    };
    let s = served(cx, &[private], Vec::new());
    assert_eq!(
        support::label_of(cx, s.d.s.win, ids::demos_tf_download(7)).as_deref(),
        Some("Private")
    );
    cx.simulate_window_resize(s.d.s.win, size(px(800.), px(600.)));
    support::settle(cx, s.d.s.win);
    let list = support::bounds_of(cx, s.d.s.win, ids::DEMOS_TF_LIST).unwrap();
    let length = support::bounds_of(cx, s.d.s.win, ids::demos_tf_row_duration(7)).unwrap();
    let download = support::bounds_of(cx, s.d.s.win, ids::demos_tf_download(7)).unwrap();
    assert!(inside(download, list), "{download:?} leaves {list:?}");
    assert!(
        download.left() >= length.right(),
        "{download:?} covers Length"
    );
}

#[gpui_kit::test]
fn a_running_save_says_so_and_is_disabled(cx: &mut TestAppContext) {
    let target = tempfile::tempdir().unwrap();
    let path = target.path().join("m.dem");
    let s = served(cx, &[demo(7)], vec![path.clone()]);
    let gate = Gate::default();
    mount_held(&s.server, &gate, ROUTE, None, FILE.to_vec());
    support::click_id(cx, s.d.s.win, ids::demos_tf_download(7));
    support::wait_real(cx, "the file request", |_| gate.arrived() == 1);
    support::settle(cx, s.d.s.win);
    assert_eq!(
        support::label_of(cx, s.d.s.win, ids::demos_tf_download(7)).as_deref(),
        Some("Downloading demo")
    );
    assert!(support::disabled_of(
        cx,
        s.d.s.win,
        ids::demos_tf_download(7)
    ));
    gate.open();
    let said = toast(cx, &s);
    assert!(said.starts_with("Demo downloaded"), "{said}");
    assert_eq!(std::fs::read(&path).unwrap(), FILE);
    assert_eq!(gate.arrived(), 1);
}

#[gpui_kit::test]
fn a_cancelled_save_requests_nothing(cx: &mut TestAppContext) {
    let s = served(cx, &[demo(7)], Vec::new());
    s.server.mount_bytes(ROUTE, FILE.to_vec());
    support::click_id(cx, s.d.s.win, ids::demos_tf_download(7));
    support::wait_real(cx, "the save picker is asked", |_| {
        !s.picker.suggested().is_empty()
    });
    support::settle(cx, s.d.s.win);
    assert!(!support::present(cx, s.d.s.win, ids::TOAST), "no toast");
    assert_eq!(requests_to(&s.server, ROUTE), 0, "nothing downloaded");
    assert_eq!(cx.update(|cx| s.d.page.read(cx).save_progress(7)), None);
}

#[gpui_kit::test]
fn a_failed_save_says_why_and_writes_nothing(cx: &mut TestAppContext) {
    let target = tempfile::tempdir().unwrap();
    let path = target.path().join("m.dem");
    let s = served(cx, &[demo(7)], vec![path.clone()]);
    s.server.mount_status(ROUTE, 404);
    support::click_id(cx, s.d.s.win, ids::demos_tf_download(7));
    let said = toast(cx, &s);
    assert!(said.starts_with("Couldn't download this demo."), "{said}");
    assert!(said.contains("demos.tf no longer has this demo."), "{said}");
    assert!(!path.exists(), "nothing is written");
    idle(cx, &s);
}

#[gpui_kit::test]
fn download_fits_an_800_px_window(cx: &mut TestAppContext) {
    let s = served(cx, &[demo(7)], Vec::new());
    cx.simulate_window_resize(s.d.s.win, size(px(800.), px(600.)));
    support::settle(cx, s.d.s.win);
    let list = support::bounds_of(cx, s.d.s.win, ids::DEMOS_TF_LIST).unwrap();
    let length = support::bounds_of(cx, s.d.s.win, ids::demos_tf_row_duration(7)).unwrap();
    let download = support::bounds_of(cx, s.d.s.win, ids::demos_tf_download(7)).unwrap();
    assert!(
        inside(download, list),
        "Download at {download:?} leaves {list:?}"
    );
    assert!(
        download.left() >= length.right(),
        "Download {download:?} covers Length {length:?}"
    );
}

// Where demo 7 sits in the frame already drawn: whether Date, then Format and Map, have
// columns of their own beside the title, and whether Download is inside the list. It draws no
// further frame, since a resize gives the app only the one.
fn columns_and_download(cx: &mut TestAppContext, s: &Saving) -> (bool, bool, bool) {
    use gpui_kit::AppContext as _;
    use gpui_kit::test::TestWindowExt as _;
    cx.update_window(s.d.s.win, |_, w, _| {
        let at = |id: gpui_kit::ElementId| w.try_find(id).expect("drawn").bounds();
        let title = at(ids::demos_tf_row_title(7));
        let list = at(ids::DEMOS_TF_LIST.into());
        (
            at(ids::demos_tf_row_date(7)).right() <= title.left(),
            at(ids::demos_tf_row_map(7)).left() >= title.right(),
            inside(at(ids::demos_tf_download(7)), list),
        )
    })
    .unwrap()
}

#[gpui_kit::test]
fn the_rows_refit_in_the_frame_the_window_resizes(cx: &mut TestAppContext) {
    let s = served(cx, &[demo(7)], Vec::new());
    let win = s.d.s.win;
    cx.simulate_window_resize(win, size(px(1280.), px(800.)));
    support::settle(cx, win);
    assert_eq!(columns_and_download(cx, &s), (true, true, true));

    cx.simulate_window_resize(win, size(px(800.), px(600.)));
    cx.run_until_parked();
    let shrunk = columns_and_download(cx, &s);
    cx.simulate_window_resize(win, size(px(1280.), px(800.)));
    cx.run_until_parked();
    let grown = columns_and_download(cx, &s);
    assert_eq!(shrunk, (true, false, true), "the shrunk window");
    assert_eq!(grown, (true, true, true), "the window grown back");
}

#[gpui_kit::test]
fn a_downloaded_demo_offers_show_file(cx: &mut TestAppContext) {
    let target = tempfile::tempdir().unwrap();
    let path = target.path().join("my demo.dem");
    let s = served(cx, &[demo(7)], vec![path.clone()]);
    s.server.mount_bytes(ROUTE, FILE.to_vec());
    assert!(support::present(cx, s.d.s.win, ids::demos_tf_download(7)));
    assert!(!support::present(cx, s.d.s.win, ids::demos_tf_show_file(7)));
    support::click_id(cx, s.d.s.win, ids::demos_tf_download(7));
    toast(cx, &s);
    idle(cx, &s);
    support::settle(cx, s.d.s.win);
    assert_eq!(
        support::label_of(cx, s.d.s.win, ids::demos_tf_download(7)).as_deref(),
        Some("Download demo"),
        "Download stays after a save"
    );
    assert_eq!(
        support::label_of(cx, s.d.s.win, ids::demos_tf_show_file(7)).as_deref(),
        Some("Show file")
    );
    support::click_id(cx, s.d.s.win, ids::demos_tf_show_file(7));
    assert_eq!(s.picker.revealed(), [path]);
}

#[gpui_kit::test]
fn show_file_for_a_deleted_demo_says_so_and_goes_away(cx: &mut TestAppContext) {
    let target = tempfile::tempdir().unwrap();
    let path = target.path().join("my demo.dem");
    let s = served(cx, &[demo(7)], vec![path.clone()]);
    s.server.mount_bytes(ROUTE, FILE.to_vec());
    support::click_id(cx, s.d.s.win, ids::demos_tf_download(7));
    toast(cx, &s);
    idle(cx, &s);
    std::fs::remove_file(&path).unwrap();
    support::click_id(cx, s.d.s.win, ids::demos_tf_show_file(7));
    // The save's own toast may still show, so look through every toast.
    support::wait_real(cx, "the gone toast", |cx| {
        support::toast_labels(cx, s.d.s.win)
            .iter()
            .any(|t| t.starts_with("The downloaded demo"))
    });
    assert!(s.picker.revealed().is_empty());
    support::settle(cx, s.d.s.win);
    assert!(!support::present(cx, s.d.s.win, ids::demos_tf_show_file(7)));
    assert!(support::present(cx, s.d.s.win, ids::demos_tf_download(7)));
}

#[gpui_kit::test]
fn show_file_fits_an_800_px_window(cx: &mut TestAppContext) {
    let target = tempfile::tempdir().unwrap();
    let s = served(cx, &[demo(7)], vec![target.path().join("m.dem")]);
    s.server.mount_bytes(ROUTE, FILE.to_vec());
    support::click_id(cx, s.d.s.win, ids::demos_tf_download(7));
    toast(cx, &s);
    idle(cx, &s);
    cx.simulate_window_resize(s.d.s.win, size(px(800.), px(600.)));
    support::settle(cx, s.d.s.win);
    let list = support::bounds_of(cx, s.d.s.win, ids::DEMOS_TF_LIST).unwrap();
    let length = support::bounds_of(cx, s.d.s.win, ids::demos_tf_row_duration(7)).unwrap();
    let parts = [ids::demos_tf_download(7), ids::demos_tf_show_file(7)];
    let mut left = length.right();
    for id in parts {
        let part = support::bounds_of(cx, s.d.s.win, id.clone()).unwrap();
        assert!(inside(part, list), "{id:?} at {part:?} leaves {list:?}");
        assert!(
            part.left() >= left,
            "{id:?} at {part:?} covers its left neighbour"
        );
        left = part.right();
    }
}

// The row's actions follow Length at the row's own gap, with no empty stretch before them.
#[gpui_kit::test]
fn download_follows_length_closely(cx: &mut TestAppContext) {
    let s = served(cx, &[demo(7)], Vec::new());
    let length = support::bounds_of(cx, s.d.s.win, ids::demos_tf_row_duration(7)).unwrap();
    let download = support::bounds_of(cx, s.d.s.win, ids::demos_tf_download(7)).unwrap();
    let gap = download.left() - length.right();
    assert!(
        gap <= px(16.5),
        "{gap:?} between {length:?} and {download:?}"
    );
}

// A running save shows its percent on the button itself once the size is known.
#[test]
fn a_running_save_shows_its_percent_inline() {
    use tf2tools_app::pages::demos_tf::text::download_text;
    assert_eq!(download_text(None), None);
    assert_eq!(download_text(Some(None)), None);
    assert_eq!(download_text(Some(Some(42))).as_deref(), Some("42%"));
}

// Hovering a row's icon buttons names them in a tooltip.
#[gpui_kit::test]
fn the_row_buttons_name_themselves_on_hover(cx: &mut TestAppContext) {
    use gpui_kit::AppContext as _;
    use gpui_kit::test::TestWindowExt as _;
    let target = tempfile::tempdir().unwrap();
    let path = target.path().join("m.dem");
    let s = served(cx, &[demo(7)], vec![path]);
    s.server.mount_bytes(ROUTE, FILE.to_vec());
    let hover_tip = |cx: &mut TestAppContext, id: gpui_kit::ElementId| {
        cx.update_window(s.d.s.win, |_, w, cx| w.hover(id, cx))
            .unwrap();
        support::settle(cx, s.d.s.win);
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(800));
        support::settle(cx, s.d.s.win);
        support::label_of(cx, s.d.s.win, ids::DEMOS_TF_TIP)
    };
    assert_eq!(
        hover_tip(cx, ids::demos_tf_download(7)).as_deref(),
        Some("Download demo")
    );
    support::click_id(cx, s.d.s.win, ids::demos_tf_download(7));
    toast(cx, &s);
    support::wait_real(cx, "Show file", |cx| {
        support::present(cx, s.d.s.win, ids::demos_tf_show_file(7))
    });
    assert_eq!(
        hover_tip(cx, ids::demos_tf_show_file(7)).as_deref(),
        Some("Show file")
    );
}

// The actions column holds Download and Show file and no more, so the title gets the rest.
#[gpui_kit::test]
fn the_actions_column_leaves_the_title_its_room(cx: &mut TestAppContext) {
    let s = served(cx, &[demo(7)], Vec::new());
    let actions = support::bounds_of(cx, s.d.s.win, ids::demos_tf_actions(7)).unwrap();
    let download = support::bounds_of(cx, s.d.s.win, ids::demos_tf_download(7)).unwrap();
    assert!(actions.size.width <= px(72.), "{actions:?}");
    assert!(inside(download, actions), "{download:?} in {actions:?}");
}

// A private demo's button is an icon like the rest, saying Private on hover.
#[gpui_kit::test]
fn a_private_demo_says_so_on_hover(cx: &mut TestAppContext) {
    use gpui_kit::AppContext as _;
    use gpui_kit::test::TestWindowExt as _;
    let private = Demo {
        public: false,
        ..demo(7)
    };
    let s = served(cx, &[private], Vec::new());
    let actions = support::bounds_of(cx, s.d.s.win, ids::demos_tf_actions(7)).unwrap();
    let download = support::bounds_of(cx, s.d.s.win, ids::demos_tf_download(7)).unwrap();
    assert!(inside(download, actions), "{download:?} in {actions:?}");
    cx.update_window(s.d.s.win, |_, w, cx| w.hover(ids::demos_tf_download(7), cx))
        .unwrap();
    support::settle(cx, s.d.s.win);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(800));
    support::settle(cx, s.d.s.win);
    assert_eq!(
        support::label_of(cx, s.d.s.win, ids::DEMOS_TF_TIP).as_deref(),
        Some("Private")
    );
}
