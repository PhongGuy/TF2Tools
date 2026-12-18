//! The window's root view: v5's loading screen, then the shell or the startup error view.

use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::{
    AnyElement, Context, DispatchPhase, Entity, FontWeight, InteractiveElement as _, IntoElement,
    MouseDownEvent, MouseMoveEvent, ParentElement as _, Render, Styled as _, TestSupportExt as _,
    Window, canvas, div,
};

use super::{Shell, error_view};
use crate::i18n::tr;
use crate::ids;
use crate::services::StartupError;
use crate::theme::sync_ring;

/// What the main window shows while and after the app starts.
pub enum AppRoot {
    /// Element `startup-loading`: "TF2Tools" over "Loading...", as v5's layout shows it.
    Loading,
    Ready(Entity<Shell>),
    /// The startup error view, in player words.
    Failed {
        error: StartupError,
    },
}

impl AppRoot {
    /// The root in its `Loading` state. From here on every keystroke in the app brightens the
    /// focus ring, and `render` dims it again on a pointer event.
    pub fn new(cx: &mut Context<Self>) -> Self {
        // An interceptor, since a key a binding consumes (Tab moving focus) never reaches a
        // key listener.
        cx.intercept_keystrokes(|_, window, cx| sync_ring(window, cx))
            .detach();
        Self::Loading
    }
}

impl Render for AppRoot {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = match self {
            Self::Loading => loading(cx).into_any_element(),
            Self::Ready(shell) => shell.clone().into_any_element(),
            Self::Failed { error } => error_view::render(error, cx).into_any_element(),
        };
        // Painted first, so its capture-phase listeners see every pointer event before any
        // control can stop it, and the ring dims again the moment the mouse takes over.
        let ring_watch = canvas(
            |_, _, _| {},
            |_, _, window, _| {
                window.on_mouse_event(|_: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        sync_ring(window, cx);
                    }
                });
                window.on_mouse_event(|_: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        sync_ring(window, cx);
                    }
                });
            },
        )
        .absolute()
        .size_0();
        // Every text below inherits the UI font with its Chinese fallbacks.
        crate::theme::with_ui_font(div().size_full(), cx)
            .child(ring_watch)
            .child(page)
    }
}

fn loading(cx: &mut Context<AppRoot>) -> AnyElement {
    let theme = cx.theme();
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(theme.background)
        .child(
            v_flex()
                .id(ids::STARTUP_LOADING)
                .test_support()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_2xl()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme.foreground)
                        .child("TF2Tools"),
                )
                .child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child(tr!("store_grid.loading")),
                ),
        )
        .into_any_element()
}
