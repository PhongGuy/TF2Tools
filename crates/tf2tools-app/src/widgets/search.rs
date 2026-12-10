//! The library and store search box: a magnifier in front and, while it holds text, an x that
//! empties it. Escape empties it too, through `InputState::clean_on_escape` on the state.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{App, ElementId, Entity, Hsla, Styled as _};

use crate::i18n::tr;
use crate::widgets::Named as _;

/// `state`'s box with a search icon in `muted` and, while it holds text, the clear button
/// `clear`; the caller sizes it.
pub fn search_input(
    state: &Entity<InputState>,
    clear: impl Into<ElementId>,
    muted: Hsla,
    cx: &App,
) -> Input {
    let input = Input::new(state).prefix(Icon::new(IconName::Search).text_color(muted));
    if state.read(cx).value().is_empty() {
        return input;
    }
    let state = state.clone();
    input.suffix(
        Button::new(clear)
            .icon(IconName::Close)
            .named(tr!("widgets.search.clear"))
            .text()
            .xsmall()
            .tab_stop(false)
            .on_click(move |_, window, cx| state.update(cx, |s, cx| s.clean(window, cx))),
    )
}
