use gpui_kit::{AnyWindowHandle, AppContext as _, TestAppContext, px};
use tf2tools_app::shell::confirm::{Confirm, confirm};

use crate::support;

fn open(
    cx: &mut TestAppContext,
    spec: Confirm,
) -> (AnyWindowHandle, async_channel::Receiver<bool>) {
    support::init(cx);
    let win = support::blank_window(cx);
    let rx = cx
        .update_window(win, |_, w, cx| confirm(spec, w, cx))
        .unwrap();
    support::settle(cx, win);
    (win, rx)
}

#[gpui_kit::test]
fn delete_hud_reads_like_v5(cx: &mut TestAppContext) {
    let (win, _rx) = open(cx, Confirm::delete_hud("budhud"));
    assert!(support::present(cx, win, "confirm-dialog"));
    assert_eq!(
        support::label_of(cx, win, "confirm-title").as_deref(),
        Some("Delete budhud?")
    );
    assert_eq!(
        support::label_of(cx, win, "confirm-description").as_deref(),
        Some("Are you sure you want to delete budhud from your library? This cannot be undone.")
    );
    assert!(support::present(cx, win, "confirm-ok"));
    assert!(support::present(cx, win, "confirm-cancel"));
}

#[gpui_kit::test]
fn the_title_and_description_sit_together_like_v5s_header(cx: &mut TestAppContext) {
    let (win, _rx) = open(cx, Confirm::delete_hud("budhud"));
    let title = support::bounds_of(cx, win, "confirm-title").unwrap();
    let description = support::bounds_of(cx, win, "confirm-description").unwrap();
    let cancel = support::bounds_of(cx, win, "confirm-cancel").unwrap();
    assert_eq!(
        description.top() - title.bottom(),
        px(8.),
        "v5's gap-2 header"
    );
    assert_eq!(
        cancel.top() - description.bottom(),
        px(16.),
        "v5's gap-4 content"
    );
}

#[test]
fn delete_sound_names_the_sound() {
    let spec = Confirm::delete_sound("Boop");
    assert_eq!(spec.title.as_ref(), "Delete Boop?");
    assert_eq!(
        spec.description.as_ref(),
        "Are you sure you want to delete this sound from your library? This cannot be undone."
    );
    assert_eq!(spec.confirm_label.as_ref(), "Delete");
    assert_eq!(Confirm::delete_hud("x").confirm_label.as_ref(), "Delete");
}

#[gpui_kit::test]
fn ok_answers_true_and_closes(cx: &mut TestAppContext) {
    let (win, rx) = open(cx, Confirm::delete_sound("Boop"));
    support::click_id(cx, win, "confirm-ok");
    assert_eq!(rx.try_recv(), Ok(true));
    assert!(!support::present(cx, win, "confirm-dialog"));
}

#[gpui_kit::test]
fn cancel_answers_false_and_closes(cx: &mut TestAppContext) {
    let (win, rx) = open(cx, Confirm::delete_sound("Boop"));
    support::click_id(cx, win, "confirm-cancel");
    assert_eq!(rx.try_recv(), Ok(false));
    assert!(!support::present(cx, win, "confirm-dialog"));
}

// Every dialog carries the kit's X; on a question it answers no, as Cancel does.
#[gpui_kit::test]
fn the_x_answers_false_and_closes(cx: &mut TestAppContext) {
    let (win, rx) = open(cx, Confirm::delete_sound("Boop"));
    assert!(support::dialog_x_present(cx, win));
    support::click_dialog_x(cx, win);
    assert_eq!(rx.try_recv(), Ok(false));
    assert!(!support::present(cx, win, "confirm-dialog"));
}

#[gpui_kit::test]
fn escape_answers_false(cx: &mut TestAppContext) {
    let (win, rx) = open(cx, Confirm::delete_sound("Boop"));
    support::press(cx, win, "escape");
    assert_eq!(rx.try_recv(), Ok(false));
    assert!(!support::present(cx, win, "confirm-dialog"));
}

#[gpui_kit::test]
fn enter_does_not_confirm(cx: &mut TestAppContext) {
    let (win, rx) = open(cx, Confirm::delete_sound("Boop"));
    support::press(cx, win, "enter");
    assert_eq!(rx.try_recv(), Ok(false));
    assert!(!support::present(cx, win, "confirm-dialog"));
}

#[gpui_kit::test]
fn closing_unanswered_errs(cx: &mut TestAppContext) {
    use gpui_kit::component::WindowExt as _;
    let (win, rx) = open(cx, Confirm::delete_sound("Boop"));
    cx.update_window(win, |_, w, cx| w.close_dialog(cx))
        .unwrap();
    support::settle(cx, win);
    assert_eq!(rx.try_recv(), Err(async_channel::TryRecvError::Closed));
}

#[test]
fn delete_addon_names_the_add_on() {
    let spec = Confirm::delete_addon("Flat Mouse");
    assert_eq!(spec.title.as_ref(), "Delete Flat Mouse?");
    assert_eq!(
        spec.description.as_ref(),
        "Are you sure you want to delete this add-on from your library? If it's installed, it is removed from TF2 too."
    );
    assert_eq!(spec.confirm_label.as_ref(), "Delete");
}

#[test]
fn the_profile_confirms_read_like_v5() {
    let delete = Confirm::delete_profile("Comp", false);
    assert_eq!(delete.title.as_ref(), "Delete Comp?");
    assert_eq!(
        delete.description.as_ref(),
        "Are you sure you want to delete \"Comp\"? This cannot be undone."
    );
    assert_eq!(delete.confirm_label.as_ref(), "Delete");
    let active = Confirm::delete_profile("Comp", true);
    assert!(
        active
            .description
            .ends_with("It's your active profile. Your game stays as it is."),
        "{}",
        active.description
    );
    let running = Confirm::tf2_running();
    assert_eq!(running.title.as_ref(), "TF2 is running");
    assert_eq!(
        running.description.as_ref(),
        "TF2 is running; changes take effect after a restart."
    );
    assert_eq!(running.confirm_label.as_ref(), "Continue");
}

#[gpui_kit::test]
fn the_confirm_is_v5_s_512_px_and_centred(cx: &mut TestAppContext) {
    let (win, _rx) = open(cx, Confirm::delete_addon("Flat Mouse"));
    let b = support::dialog_box(cx, win);
    let view = support::viewport(cx, win);
    assert_eq!(b.size.width, px(512.));
    let off = b.origin.y + b.size.height / 2. - view.height / 2.;
    assert!(off.abs() <= px(1.), "box {b:?} in {view:?}");
}

// v5's AlertDialog content is p-6: 24 px inside the box's 1 px border.
#[gpui_kit::test]
fn the_confirm_is_padded_like_v5(cx: &mut TestAppContext) {
    let (win, _rx) = open(cx, Confirm::delete_addon("Flat Mouse"));
    let b = support::dialog_box(cx, win);
    let title = support::bounds_of(cx, win, "confirm-title").unwrap();
    let ok = support::bounds_of(cx, win, "confirm-ok").unwrap();
    assert_eq!(title.left() - b.left(), px(25.), "{title:?} in {b:?}");
    assert_eq!(title.top() - b.top(), px(25.), "{title:?} in {b:?}");
    assert_eq!(b.right() - ok.right(), px(25.), "{ok:?} in {b:?}");
    assert_eq!(b.bottom() - ok.bottom(), px(25.), "{ok:?} in {b:?}");
}

// p-6 narrows the text by 16 px; the addon delete text keeps the three lines it has at 16 px.
#[gpui_kit::test]
fn the_addon_delete_text_keeps_its_three_lines(cx: &mut TestAppContext) {
    let (win, _rx) = open(cx, Confirm::delete_addon("Flat Mouse"));
    let _ = support::dialog_box(cx, win);
    let d = support::bounds_of(cx, win, "confirm-description").unwrap();
    assert_eq!(d.size.height, px(67.5), "{d:?}");
}

#[gpui_kit::test]
fn discard_changes_offers_discard_and_keep_editing(cx: &mut TestAppContext) {
    let spec = Confirm::discard_changes();
    assert_eq!(
        (
            spec.title.as_ref(),
            spec.description.as_ref(),
            spec.confirm_label.as_ref(),
            spec.cancel_label.as_ref()
        ),
        (
            "Unsaved changes",
            "You have unsaved changes. Discard them?",
            "Discard",
            "Keep editing"
        )
    );
    assert_eq!(
        Confirm::delete_sound("Boop").cancel_label.as_ref(),
        "Cancel"
    );
    let (win, _rx) = open(cx, Confirm::discard_changes());
    assert_eq!(
        support::label_of(cx, win, "confirm-cancel").as_deref(),
        Some("Keep editing")
    );
    assert_eq!(
        support::label_of(cx, win, "confirm-ok").as_deref(),
        Some("Discard")
    );
}

#[test]
fn delete_crosshair_says_what_happens_to_its_weapons() {
    let cases = [
        (
            0,
            false,
            "Are you sure you want to delete Dot from your library? This cannot be undone.",
        ),
        (
            1,
            false,
            "Are you sure you want to delete Dot from your library? It is used by 1 weapon. It goes back to the default crosshair. This cannot be undone.",
        ),
        (
            0,
            true,
            "Are you sure you want to delete Dot from your library? It is also removed from TF2. This cannot be undone.",
        ),
        (
            3,
            true,
            "Are you sure you want to delete Dot from your library? It is used by 3 weapons. They go back to the default crosshair. It is also removed from TF2. This cannot be undone.",
        ),
    ];
    for (weapons, installed, text) in cases {
        let spec = Confirm::delete_crosshair("Dot", weapons, installed);
        assert_eq!(spec.title.as_ref(), "Delete Dot?");
        assert_eq!(spec.description.as_ref(), text);
        assert_eq!(spec.confirm_label.as_ref(), "Delete");
        assert_eq!(spec.cancel_label.as_ref(), "Cancel");
    }
}

#[test]
fn clear_profile_crosshairs_asks_before_removing_them_all() {
    let spec = Confirm::clear_profile_crosshairs();
    assert_eq!(spec.title.as_ref(), "Clear crosshairs?");
    assert_eq!(
        spec.description.as_ref(),
        "Remove all crosshairs from this profile?"
    );
    assert_eq!(spec.confirm_label.as_ref(), "Clear all");
    assert_eq!(spec.cancel_label.as_ref(), "Cancel");
}

// Red reads as "this deletes something", so only confirms that lose the player's work wear it.
#[test]
fn only_confirms_that_lose_something_are_destructive() {
    let destructive = [
        Confirm::discard_changes(),
        Confirm::leave_unsaved(true),
        Confirm::remove_old_v4(),
        Confirm::shrink_canvas(),
        Confirm::delete_hud("budhud"),
        Confirm::delete_sound("boop"),
        Confirm::delete_crosshair("dot", 2, true),
        Confirm::reset_crosshairs(3),
        Confirm::reset_graphics(2, "High"),
        Confirm::delete_snapshot("snap"),
        Confirm::reset_all_options(),
        Confirm::clear_logs(),
        Confirm::delete_addon("addon"),
        Confirm::remove_gb_map("cp_map"),
        Confirm::remove_map("cp_map"),
        Confirm::delete_profile("comp", false),
        Confirm::clear_profile_crosshairs(),
        Confirm::remove_mastercomfig(),
    ];
    for spec in destructive {
        assert!(spec.destructive, "{} should be destructive", spec.title);
    }
    let safe = [
        Confirm::import_modules_cfg(),
        Confirm::take_over_mastercomfig(),
        Confirm::addon_needs_mastercomfig(),
        Confirm::tf2_running(),
    ];
    for spec in safe {
        assert!(
            !spec.destructive,
            "{} should not be destructive",
            spec.title
        );
    }
}
