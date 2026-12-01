//! A page's drop target for files dragged in from the desktop: tracks whether such a drag is
//! over the page and draws the dashed overlay that says what to drop.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, DragMoveEvent, ExternalPaths, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, div,
};

/// Whether a desktop file drag is over the page that owns this.
#[derive(Debug, Default)]
pub struct FileDrop {
    over: bool,
}

impl FileDrop {
    /// True while a file drag from the desktop is over the page.
    pub fn over(&self) -> bool {
        self.over
    }

    /// Follows a drag move: over when the pointer is inside the listening element's bounds.
    /// Returns true when that changed, so the page knows to redraw.
    pub fn track(&mut self, ev: &DragMoveEvent<ExternalPaths>) -> bool {
        let over = ev.bounds.contains(&ev.event.position);
        let changed = over != self.over;
        self.over = over;
        changed
    }

    /// Clears once no drag is active; a drag that left the window or was let go elsewhere
    /// sends no move to say so, so pages call this as they render.
    pub fn settle(&mut self, cx: &App) {
        if !cx.has_active_drag() {
            self.over = false;
        }
    }

    /// Clears at once, as a drop lands.
    pub fn clear(&mut self) {
        self.over = false;
    }

    /// A dashed frame over the whole page under `id`, labelled and saying `hint`.
    pub fn overlay(id: &'static str, hint: SharedString, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .id(id)
            .aria_label(hint.clone())
            .test_support()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded_lg()
            .border_2()
            .border_dashed()
            .border_color(theme.ring)
            .bg(theme.background.opacity(0.85))
            .text_lg()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.foreground)
            .child(hint)
    }
}
