use gpui_base::LayoutDirection;
use gpui_kit::TestAppContext;

// The kit takes the direction from the system language unless one is already set, and the app
// has no right-to-left layout, so its init must always end left to right.
#[gpui_kit::test]
fn the_app_lays_out_left_to_right_whatever_was_set_before(cx: &mut TestAppContext) {
    cx.update(|cx| {
        LayoutDirection::Rtl.set_global(cx);
        tf2tools_app::init(cx);
        assert_eq!(LayoutDirection::global(cx), LayoutDirection::Ltr);
    });
}
