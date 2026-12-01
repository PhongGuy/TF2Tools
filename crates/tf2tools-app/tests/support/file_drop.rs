//! Files dragged in from the desktop and dropped, as the platform reports them, over the centre
//! of one element.

use std::path::Path;

use gpui_kit::{
    AppContext as _, ExternalPaths, FileDropEvent, InputEvent as _, Pixels, Point, TestAppContext,
};

use super::ShellWindow;

fn centre_of(cx: &mut TestAppContext, s: &ShellWindow, over_id: &'static str) -> Point<Pixels> {
    super::bounds_of(cx, s.win, over_id)
        .unwrap_or_else(|| panic!("{over_id} to drop over"))
        .center()
}

/// Dispatches one platform file drop event and lets the window settle.
pub fn send(cx: &mut TestAppContext, s: &ShellWindow, event: FileDropEvent) {
    cx.update_window(s.win, |_, w, cx| {
        w.dispatch_event(event.to_platform_input(), cx);
    })
    .unwrap();
    super::settle(cx, s.win);
}

/// Drags `paths` in from the desktop and holds them over `over_id`.
pub fn drag_in(cx: &mut TestAppContext, s: &ShellWindow, over_id: &'static str, paths: &[&Path]) {
    let position = centre_of(cx, s, over_id);
    let paths = ExternalPaths(paths.iter().map(|p| p.to_path_buf()).collect());
    send(cx, s, FileDropEvent::Entered { position, paths });
    send(cx, s, FileDropEvent::Pending { position });
}

/// Lets go of the dragged files over `over_id`.
pub fn release(cx: &mut TestAppContext, s: &ShellWindow, over_id: &'static str) {
    let position = centre_of(cx, s, over_id);
    send(cx, s, FileDropEvent::Submit { position });
    send(cx, s, FileDropEvent::Ended);
}

/// Takes the dragged files back out of the window without dropping them.
pub fn leave(cx: &mut TestAppContext, s: &ShellWindow) {
    send(cx, s, FileDropEvent::Exited);
}
