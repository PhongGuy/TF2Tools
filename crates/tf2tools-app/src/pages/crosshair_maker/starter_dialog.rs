//! The starter shapes dialog: pick a shape, size it with sliders and watch a live preview.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::slider::{Slider, SliderState};
use gpui_kit::component::{
    ActiveTheme as _, Selectable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, WeakEntity, Window, canvas, div, fill, point, px, size,
};
use tf2tools_core::RgbaImage;

use super::CrosshairMakerPage;
use super::model::{CanvasSize, hsla_of_rgba};
use super::starter::{Param, Starter, StarterParams, starter_drawing};
use crate::i18n::tr;
use crate::ids;
use crate::widgets::dialog_frame::{DIALOG_WIDTH, DialogFrame};

/// The room inside the preview's frame; the drawing is scaled to whole pixels per cell in it.
const PREVIEW_SIZE: Pixels = px(128.);
/// The frame's 1 px border, drawn outside `PREVIEW_SIZE` so it never covers the drawing's edge.
const PREVIEW_BORDER: Pixels = px(1.);

/// The dialog's shape, sliders and the canvas size and paint the starter is drawn in.
pub struct StarterDialog {
    /// The page Use hands the drawing to.
    page: WeakEntity<CrosshairMakerPage>,
    size: CanvasSize,
    paint: [u8; 4],
    shape: Starter,
    /// One slider per `Param::ALL`, in that order; a shape shows only the ones it uses.
    sliders: [Entity<SliderState>; 4],
    /// One focus handle per `Starter::ALL` button, so the ring can sit on the chosen shape.
    shape_focus: [FocusHandle; 5],
}

impl StarterDialog {
    /// Builds the dialog for a `size` canvas painted with `paint` and opens it (deferred, as
    /// `confirm` does) on Cross with its defaults.
    pub fn open(
        page: WeakEntity<CrosshairMakerPage>,
        size: CanvasSize,
        paint: [u8; 4],
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let dialog = cx.new(|cx| Self::new(page, size, paint, cx));
        let content = dialog.clone();
        // Deferred so the clicked toolbar button cannot pull focus back out of the dialog.
        window.defer(cx, move |window, cx| {
            let frame = DialogFrame::new(DIALOG_WIDTH);
            let focus = content.clone();
            window.open_dialog(cx, move |dialog, window, cx| {
                // The kit closes on true: Enter does nothing, Escape and the X close.
                frame
                    .apply(dialog, &*window, &*cx)
                    .on_ok(|_, _, _| false)
                    .on_cancel(|_, _, _| true)
                    .child(frame.measure(content.clone()))
            });
            // The kit rings the dialog's first button; the ring belongs on the chosen shape.
            focus.update(cx, |dialog, cx| dialog.focus_shape(window, cx));
        });
        dialog
    }

    fn new(
        page: WeakEntity<CrosshairMakerPage>,
        size: CanvasSize,
        paint: [u8; 4],
        cx: &mut Context<Self>,
    ) -> Self {
        let shape = Starter::Cross;
        let defaults = shape.defaults(size);
        let sliders = Param::ALL.map(|param| {
            let slider =
                cx.new(|_| slider_state(shape.limits(param, defaults, size), defaults.get(param)));
            // The labels and preview are drawn from the slider values, so any change redraws,
            // and a moved Gap can change how long a Length still fits.
            cx.observe(&slider, |this, _, cx| {
                this.fit_limits(cx);
                cx.notify();
            })
            .detach();
            slider
        });
        Self {
            page,
            size,
            paint,
            shape,
            sliders,
            shape_focus: Starter::ALL.map(|_| cx.focus_handle()),
        }
    }

    // Rebuilds any slider whose range no longer matches the shape and the other sliders,
    // keeping its value snapped inside the new range. A slider already in range is left alone,
    // so the observer this triggers settles at once.
    fn fit_limits(&mut self, cx: &mut Context<Self>) {
        let params = self.params(cx);
        for param in Param::ALL {
            let (min, max, step) = self.shape.limits(param, params, self.size);
            let slider = self.slider(param).clone();
            let range = slider.read(cx).min_value()..=slider.read(cx).max_value();
            if range == (min as f32..=max as f32) {
                continue;
            }
            let value = params.get(param).clamp(min, max);
            slider.update(cx, |state, cx| {
                *state = slider_state((min, max, step), value);
                cx.notify();
            });
        }
    }

    // Moves keyboard focus to the chosen shape's button, since a press never focuses a kit button.
    fn focus_shape(&self, window: &mut Window, cx: &mut App) {
        if let Some(ix) = Starter::ALL.iter().position(|s| *s == self.shape) {
            self.shape_focus[ix].focus(window, cx);
        }
    }

    pub fn shape(&self) -> Starter {
        self.shape
    }

    pub fn slider(&self, param: Param) -> &Entity<SliderState> {
        &self.sliders[param.index()]
    }

    /// Every slider snapped (`Param::snap`).
    pub fn params(&self, cx: &App) -> StarterParams {
        let mut params = self.shape.defaults(self.size);
        for param in Param::ALL {
            let value = self.slider(param).read(cx).value().start();
            params.set(param, param.snap(self.size, value));
        }
        // The Gap is snapped first, so the Length can be held to what it leaves.
        params.length = self.shape.snap(Param::Length, params, self.size);
        params
    }

    /// `starter_drawing` of the shape and params in the dialog's size and paint.
    pub fn drawing(&self, cx: &App) -> RgbaImage {
        starter_drawing(self.shape, self.params(cx), self.size, self.paint)
    }

    // A new shape starts from its own defaults, so every slider is reset to them.
    fn choose(&mut self, shape: Starter, window: &mut Window, cx: &mut Context<Self>) {
        self.shape = shape;
        let defaults = shape.defaults(self.size);
        for param in Param::ALL {
            let value = defaults.get(param) as f32;
            self.slider(param)
                .clone()
                .update(cx, |state, cx| state.set_value(value, window, cx));
        }
        self.fit_limits(cx);
        self.focus_shape(window, cx);
        cx.notify();
    }

    // Closes the dialog before handing over: close_dialog pops it at once and the page's
    // discard confirm opens in a deferred step, so the two dialogs never stack.
    fn use_drawing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let drawing = self.drawing(cx);
        window.close_dialog(cx);
        let _ = self
            .page
            .update(cx, |page, cx| page.use_starter(drawing, window, cx));
    }

    // The drawing scaled to whole pixels per cell over a checkerboard, so see-through paint
    // reads as it does on the grid.
    fn preview(&self, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let (light, dark, border) = (theme.muted, theme.background, theme.border);
        let drawing = self.drawing(cx);
        let side = self.size.side();
        let cell = (PREVIEW_SIZE / side as f32).floor();
        let picture = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                window.paint_quad(fill(bounds, dark));
                let at = |x: u32, y: u32| {
                    gpui_kit::Bounds::new(
                        point(
                            bounds.origin.x + cell * x as f32,
                            bounds.origin.y + cell * y as f32,
                        ),
                        size(cell, cell),
                    )
                };
                for (i, &rgba) in drawing.pixels().as_chunks::<4>().0.iter().enumerate() {
                    let (x, y) = (i as u32 % side, i as u32 / side);
                    if (x + y) % 2 == 0 {
                        window.paint_quad(fill(at(x, y), light));
                    }
                    if rgba[3] != 0 {
                        window.paint_quad(fill(at(x, y), hsla_of_rgba(rgba)));
                    }
                }
            },
        )
        .size(cell * side as f32);
        div()
            .id(ids::CROSSHAIR_MAKER_STARTER_PREVIEW)
            .aria_label(tr!(
                "crosshair_maker.starter.preview",
                shape = self.shape.label()
            ))
            .test_support()
            .flex_none()
            .size(PREVIEW_SIZE + PREVIEW_BORDER * 2.)
            .rounded_lg()
            .border_1()
            .border_color(border)
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id(ids::CROSSHAIR_MAKER_STARTER_PICTURE)
                    .test_support()
                    .flex_none()
                    .child(picture),
            )
    }
}

/// A slider over `(min, max, step)` at `value`.
fn slider_state((min, max, step): (u32, u32, u32), value: u32) -> SliderState {
    SliderState::new()
        .min(min as f32)
        .max(max as f32)
        .step(step as f32)
        .default_value(value as f32)
}

impl Render for StarterDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let shapes = h_flex().gap_2().flex_wrap().children(
            Starter::ALL
                .into_iter()
                .zip(&self.shape_focus)
                .map(|(shape, focus)| {
                    Button::new(ids::crosshair_maker_starter(shape.slug()))
                        .track_focus(focus)
                        .outline()
                        .small()
                        .label(shape.label())
                        .accessibility_label(shape.label())
                        .selected(shape == self.shape)
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.choose(shape, window, cx)),
                        )
                }),
        );
        let params = self.params(cx);
        let sliders = v_flex()
            .gap_3()
            .text_sm()
            .children(self.shape.params().iter().map(|&param| {
                let text = tr!(
                    "crosshair_maker.starter.value",
                    param = param.label(),
                    value = params.get(param)
                );
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .id(ids::crosshair_maker_starter_value(param.slug()))
                            .aria_label(text.clone())
                            .test_support()
                            .child(text),
                    )
                    .child(
                        div()
                            .id(ids::crosshair_maker_starter_slider(param.slug()))
                            .test_support()
                            .child(Slider::new(self.slider(param))),
                    )
            }));
        v_flex()
            .id(ids::CROSSHAIR_MAKER_STARTER_DIALOG)
            .test_support()
            .gap_4()
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr!("crosshair_maker.starter.title")),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child(tr!("crosshair_maker.starter.about")),
                    ),
            )
            .child(shapes)
            .child(
                h_flex()
                    .gap_4()
                    .items_start()
                    .child(self.preview(cx))
                    .child(sliders.flex_1()),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new(ids::CROSSHAIR_MAKER_STARTER_CANCEL)
                            .outline()
                            .label(tr!("confirm.cancel"))
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new(ids::CROSSHAIR_MAKER_STARTER_USE)
                            .primary()
                            .label(tr!("crosshair_maker.starter.use"))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.use_drawing(window, cx)),
                            ),
                    ),
            )
    }
}
