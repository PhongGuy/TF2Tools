//! The Crosshair Maker page: paint a 64x64 or 32x32 crosshair, preview it and save it into
//! the library.

pub mod model;
pub mod starter;
pub mod starter_dialog;

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::component::slider::{Slider, SliderState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IndexPath, Selectable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, CursorStyle, DispatchPhase, Div,
    DragMoveEvent, Entity, ExternalPaths, FocusHandle, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent,
    ObjectFit, ParentElement as _, Pixels, Point, Render, ScrollEvent, ScrollHandle, SharedString,
    Size, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Subscription,
    TestSupportExt as _, WeakEntity, Window, canvas, div, fill, img, point, px, size,
};

use tf2tools_core::{
    CrosshairId, CrosshairRef, FitChange, LogLevel, NewLogEntry, PaintError, PaintTarget,
    RgbaImage, fit_to_maker, read_png,
};

use crate::activity;
use crate::assets::BACKGROUNDS;
use crate::crosshair_sync::CrosshairSync;
use crate::i18n::{format, tr};
use crate::ids;
use crate::keymap::{
    FitGrid, MAKER_CONTEXT, RedoDrawing, UndoDrawing, UseCircle, UseEraser, UseFill, UseLine,
    UsePencil, UseRectangle, ZoomInGrid, ZoomOutGrid,
};
use crate::library_events::LibraryEvents;
use crate::local_messages::{
    PaintStep, describe_library, describe_paint, describe_png_read, describe_settings,
};
use crate::picker::PickKind;
use crate::services::{OpError, Services, run_blocking};
use crate::shell::CONTENT_PADDING;
use crate::shell::confirm::{Confirm, confirm};
use crate::shell::route::Page;
use crate::shell::toast::{ToastKind, toast, toast_error};
use crate::widgets::crosshair_picker::IN_GAME_SIZE;
use crate::widgets::file_drop::FileDrop;
use crate::widgets::label_option::LabelOption;
use crate::widgets::menu_rows::MenuRows;
use crate::widgets::scroll::scroll_area;
use crate::widgets::tip::tip_box;
use model::{
    Editor, SWATCHES, Tool, Viewport, alpha_of_percent, colour_hint, fit_note, fit_tip, hsla_of,
    hsla_of_rgba, opacity_tip, percent_of_alpha, position_text, preview_texels, redo_tip, rgb_of,
    swatch_names, swatch_tooltip, undo_tip, wheel_scroll, wheel_zoom_steps, zoom_in_tip,
    zoom_out_tip,
};
use starter_dialog::StarterDialog;

/// The side panel's width; the grid takes the rest.
const PANEL_WIDTH: Pixels = px(280.);
/// The side panel's width in a window narrower than NARROW_WINDOW; its Save row wraps.
const NARROW_PANEL_WIDTH: Pixels = px(200.);
const NARROW_WINDOW: Pixels = px(1024.);
/// The page's padding in a narrow window, as the HUD Maker's, so the grid keeps 6 px cells.
const NARROW_PADDING: Pixels = px(16.);
/// A toolbar group's lead: the divider's width with the space around it, 4 + 1 + 4 + 4.
const DIVIDER_LEAD: Pixels = px(13.);
/// The preview box, as on the Crosshairs page; the texture inside is drawn at its 64 px.
const PREVIEW_SIZE: Pixels = px(128.);
fn save_failed() -> SharedString {
    tr!("messages.action.save_crosshair")
}
fn open_failed() -> SharedString {
    tr!("messages.action.open_crosshair")
}
fn copy_failed() -> SharedString {
    tr!("messages.action.copy_crosshair")
}
fn png_import_failed() -> SharedString {
    tr!("messages.action.import_png")
}
/// The toast for a picture (starter, copy or PNG) that arrives while a save or open runs.
pub fn busy() -> SharedString {
    tr!("crosshair_maker.busy")
}
/// Shown when the files dropped on the maker hold no PNG.
pub fn drop_a_png() -> SharedString {
    tr!("crosshair_maker.drop_a_png")
}
fn drop_hint() -> SharedString {
    tr!("crosshair_maker.drop_hint")
}
fn recovered_note() -> SharedString {
    tr!("crosshair_maker.recovered")
}

/// How a save ended, when it did not fail with a toast.
enum Saved {
    /// Saved as `id` under `name`; `assigned` when a re-saved crosshair is on some weapon.
    Done {
        id: CrosshairId,
        name: String,
        assigned: bool,
    },
    /// Another crosshair has this trimmed name; the field says so.
    NameTaken(String),
    /// The crosshair being re-saved was deleted meanwhile; the next save makes a new one.
    Gone(OpError),
}

/// The Crosshair Maker page over one `Editor`.
pub struct CrosshairMakerPage {
    win: AnyWindowHandle,
    /// Tracked on the page root, so the maker's shortcuts work while the page has focus.
    focus: FocusHandle,
    editor: Editor,
    /// The free space beside the toolbar the grid is fitted into, as last painted.
    free: Rc<Cell<Size<Pixels>>>,
    /// The view's top-left in window coordinates, as last painted.
    view_origin: Rc<Cell<Point<Pixels>>>,
    /// The grid's zoom and scroll inside the view.
    view: Viewport,
    /// Touchpad travel gathered toward the next Ctrl+wheel zoom level.
    zoom_carry: Pixels,
    /// While a right or middle drag holds the grid, the pointer's last window position.
    pan: Option<Point<Pixels>>,
    colour: Entity<ColorPickerState>,
    /// The paint's opacity in whole percents; the editor keeps the exact alpha.
    opacity: Entity<SliderState>,
    preview_colour: Entity<ColorPickerState>,
    /// The tint the preview multiplies the drawing by, as `cl_crosshair_rgb` would.
    preview_rgb: [u8; 3],
    outline_colour: Entity<ColorPickerState>,
    /// The colour "Add outline" paints with.
    outline_rgb: [u8; 3],
    background: Entity<SelectState<MenuRows<LabelOption>>>,
    name: Entity<InputState>,
    /// The trimmed name core last refused as taken, and the line shown under the field.
    name_error: Option<(String, String)>,
    saving: bool,
    // Whether the running save came from Save as new, for that button's label.
    saving_as_new: bool,
    /// True while `open` loads a drawing.
    opening: bool,
    /// True while Import PNG's file dialog is open, so a second click opens no second one.
    picking: bool,
    /// Whether files from the desktop are dragged over the page, to show the drop target.
    file_drop: FileDrop,
    /// Whether the centre guides show over the grid.
    guides: bool,
    /// The cell under the pointer, for the position readout.
    hover: Option<(u32, u32)>,
    /// Whether lines show between the cells; remembered in settings.
    grid_lines: bool,
    /// Set once the player toggles the lines, so the stored choice arriving late never undoes it.
    grid_lines_touched: bool,
    /// The starter shapes dialog; the kit's dialog owns it, so it lapses once closed.
    starter: Option<WeakEntity<StarterDialog>>,
    panel_scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl CrosshairMakerPage {
    /// A page with an empty 64x64 drawing.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = Editor::new();
        let editor_side = editor.size().side();
        let white = hsla_of([255, 255, 255]);
        let colour =
            cx.new(|cx| ColorPickerState::new(window, cx).default_value(hsla_of(editor.colour())));
        let preview_colour = cx.new(|cx| ColorPickerState::new(window, cx).default_value(white));
        let outline_colour =
            cx.new(|cx| ColorPickerState::new(window, cx).default_value(hsla_of([0, 0, 0])));
        let opacity = cx.new(|_| {
            SliderState::new()
                .min(1.)
                .max(100.)
                .step(1.)
                .default_value(100.)
        });
        // A cleared picker (Change(None)) leaves the colour as it was.
        let mut subscriptions = vec![
            cx.subscribe_in(&colour, window, |page, _, ev: &ColorPickerEvent, _, cx| {
                let ColorPickerEvent::Change(Some(c)) = ev else {
                    return;
                };
                page.editor.set_colour(rgb_of(*c));
                cx.notify();
            }),
            cx.subscribe_in(
                &preview_colour,
                window,
                |page, _, ev: &ColorPickerEvent, _, cx| {
                    let ColorPickerEvent::Change(Some(c)) = ev else {
                        return;
                    };
                    page.preview_rgb = rgb_of(*c);
                    cx.notify();
                },
            ),
            cx.subscribe_in(
                &outline_colour,
                window,
                |page, _, ev: &ColorPickerEvent, _, cx| {
                    let ColorPickerEvent::Change(Some(c)) = ev else {
                        return;
                    };
                    page.outline_rgb = rgb_of(*c);
                    cx.notify();
                },
            ),
        ];
        // The slider only notifies, so it is observed. A percent the editor's alpha already
        // shows keeps that alpha, so an exact picked alpha is not rounded away.
        subscriptions.push(cx.observe(&opacity, |page, slider, cx| {
            let percent = slider.read(cx).value().start().round().clamp(1., 100.) as u32;
            if percent != percent_of_alpha(page.editor.alpha()) {
                page.editor.set_alpha(alpha_of_percent(percent));
            }
            cx.notify();
        }));
        let name = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("crosshair_maker.name_placeholder"))
        });
        // Enter in the name presses Save, and like Save waits for a name and any save or open.
        subscriptions.push(cx.subscribe(&name, |page, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) && page.can_save(cx) {
                page.save(false, cx);
            }
        }));
        // Read at render, so a background change needs no subscription.
        let background = cx.new(|cx| {
            let rows = LabelOption::all(ids::CROSSHAIR_MAKER_BACKGROUND, BACKGROUNDS);
            SelectState::new(MenuRows::from(rows), Some(IndexPath::default()), window, cx)
        });
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        // A failed read keeps the lines off; the player can still turn them on.
        let stored = run_blocking(cx, |s| {
            s.db.settings()
                .map(|st| st.maker_grid_lines())
                .map_err(|e| describe_settings(&e).into_op(tr!("messages.action.load_grid_lines")))
        });
        cx.spawn(async move |page, cx| {
            if let Ok(on) = stored.await {
                let _ = page.update(cx, |page, cx| {
                    if !page.grid_lines_touched {
                        page.grid_lines = on;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        Self {
            win: window.window_handle(),
            focus,
            editor,
            free: Rc::new(Cell::new(Size::default())),
            view_origin: Rc::new(Cell::new(Point::default())),
            view: Viewport::new(Size::default(), editor_side),
            zoom_carry: px(0.),
            pan: None,
            colour,
            opacity,
            preview_colour,
            preview_rgb: [255, 255, 255],
            outline_colour,
            outline_rgb: [0, 0, 0],
            background,
            name,
            name_error: None,
            saving: false,
            saving_as_new: false,
            opening: false,
            picking: false,
            file_drop: FileDrop::default(),
            guides: true,
            hover: None,
            grid_lines: false,
            grid_lines_touched: false,
            starter: None,
            panel_scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    /// The drawing and its editing state.
    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    /// True while the centre guides show; on for a new page.
    pub fn guides(&self) -> bool {
        self.guides
    }

    /// True while lines show between the cells.
    pub fn grid_lines(&self) -> bool {
        self.grid_lines
    }

    // Flips the lines at once and remembers the choice off the UI thread, as the sidebar does.
    fn toggle_grid_lines(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.grid_lines = !self.grid_lines;
        self.grid_lines_touched = true;
        cx.notify();
        let on = self.grid_lines;
        let save = run_blocking(cx, move |s| {
            s.db.set_maker_grid_lines(on)
                .map_err(|e| describe_settings(&e).into_op(tr!("messages.action.save_grid_lines")))
        });
        cx.spawn_in(window, async move |_, cx| {
            if let Err(err) = save.await {
                let _ = cx.update(|window, cx| toast_error(window, cx, &err));
            }
        })
        .detach();
    }

    /// The crosshair name field.
    pub fn name_input(&self) -> &Entity<InputState> {
        &self.name
    }

    /// Gives the keys back to the page unless something inside it already holds them.
    pub fn reclaim_focus(&self, window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
        if !self.focus.contains_focused(window, cx) {
            self.focus.focus(window, cx);
        }
    }

    /// True while the drawing holds no unsaved changes.
    pub fn can_leave(&self) -> bool {
        !self.editor.is_dirty()
    }

    /// False only while an open is in flight.
    pub fn is_loaded(&self) -> bool {
        !self.opening
    }

    /// Loads the painted crosshair off the UI thread; the drawing replaces the canvas.
    pub fn open(&mut self, id: CrosshairId, cx: &mut Context<Self>) {
        self.opening = true;
        cx.notify();
        let loading = run_blocking(cx, move |s| open_job(s, id));
        let win = self.win;
        cx.spawn(async move |page, cx| {
            let loaded = loading.await;
            let opened = page
                .update(cx, |page, cx| {
                    page.opening = false;
                    cx.notify();
                    let (mut editor, recovered) = loaded?;
                    let name = editor.name().to_owned();
                    editor.set_alpha(page.editor.alpha());
                    page.editor = editor;
                    page.hover = None;
                    page.name_error = None;
                    Ok((page.name.clone(), name, recovered))
                })
                .ok();
            cx.update(|cx| {
                let _ = win.update(cx, |_, window, cx| match opened {
                    Some(Ok((input, name, recovered))) => {
                        input.update(cx, |st, cx| st.set_value(name, window, cx));
                        if recovered {
                            toast(window, cx, ToastKind::Warning, recovered_note(), "");
                        }
                    }
                    Some(Err(err)) => toast_error(window, cx, &err),
                    None => {}
                });
            });
        })
        .detach();
    }

    /// True while a save runs in the background.
    pub fn is_saving(&self) -> bool {
        self.saving
    }

    // A running save or open locks everything that changes the drawing, so a save cannot
    // claim edits it never wrote and a load cannot silently replace them.
    fn busy(&self) -> bool {
        self.saving || self.opening
    }

    /// True while a right or middle drag holds the grid.
    pub fn is_panning(&self) -> bool {
        self.pan.is_some()
    }

    /// The grid's zoom and scroll.
    pub fn viewport(&self) -> &Viewport {
        &self.view
    }

    /// The cell size the grid last drew.
    pub fn cell_size(&self) -> Pixels {
        self.view.cell()
    }

    /// The paint colour picker.
    pub fn colour_state(&self) -> &Entity<ColorPickerState> {
        &self.colour
    }

    /// The opacity slider, 1 to 100 percent, at 100 for a new page.
    pub fn opacity_state(&self) -> &Entity<SliderState> {
        &self.opacity
    }

    /// The preview tint picker, white until the player picks another.
    pub fn preview_colour_state(&self) -> &Entity<ColorPickerState> {
        &self.preview_colour
    }

    /// The outline colour picker, black until the player picks another.
    pub fn outline_colour_state(&self) -> &Entity<ColorPickerState> {
        &self.outline_colour
    }

    /// The tint the preview shows the drawing under.
    pub fn preview_colour(&self) -> [u8; 3] {
        self.preview_rgb
    }

    // Starts over on a blank 64x64 canvas, asking first when that would drop unsaved changes.
    fn new_drawing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_leave() {
            self.reset(window, cx);
            return;
        }
        // A dialog covers the grid, so the readout clears and waits for it to close.
        self.unhover(cx);
        let answer = confirm(Confirm::discard_changes(), window, cx);
        cx.spawn_in(window, async move |page, cx| {
            if answer.recv().await.unwrap_or(false) {
                let _ = page.update_in(cx, |page, window, cx| page.reset(window, cx));
            }
        })
        .detach();
    }

    // Switches 64x64 and 32x32, asking first when a shrink would cut paint off the edges;
    // either way the switch is one undo step.
    fn switch_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let size = self.editor.size().other();
        // The cell under a still pointer differs at the new size, or under the dialog.
        self.unhover(cx);
        if !self.editor.would_crop(size) {
            self.edit(cx, |e| e.set_size(size));
            return;
        }
        let answer = confirm(Confirm::shrink_canvas(), window, cx);
        cx.spawn_in(window, async move |page, cx| {
            if answer.recv().await.unwrap_or(false) {
                let _ = page.update(cx, |page, cx| page.edit(cx, |e| e.set_size(size)));
            }
        })
        .detach();
    }

    /// Puts `drawing` on the canvas through `Editor::use_starter`, asking first through
    /// `Confirm::discard_changes()` when the drawing has unsaved changes; also clears the name
    /// field, the taken-name line and the hover readout. While `busy()` it only toasts `busy()`.
    pub fn use_starter(&mut self, drawing: RgbaImage, window: &mut Window, cx: &mut Context<Self>) {
        self.take_new(drawing, None, window, cx);
    }

    /// Loads `crosshair`'s pixels off the UI thread (`opening` set meanwhile) and puts them on
    /// the canvas through `take_new`; a failure toasts "Failed to copy crosshair" and changes
    /// nothing.
    pub fn copy_from(&mut self, crosshair: CrosshairRef, cx: &mut Context<Self>) {
        self.opening = true;
        cx.notify();
        let loading = run_blocking(cx, move |s| copy_job(s, crosshair));
        let win = self.win;
        cx.spawn(async move |page, cx| {
            let loaded = loading.await;
            // Like `open`: the page may be gone by now, and then the copy is simply dropped.
            let landed = page
                .update(cx, |page, cx| {
                    page.opening = false;
                    cx.notify();
                })
                .is_ok();
            if !landed {
                return;
            }
            cx.update(|cx| {
                let _ = win.update(cx, |_, window, cx| match loaded {
                    Ok((drawing, change)) => {
                        let _ = page.update(cx, |page, cx| {
                            page.take_new(drawing, fit_note(change), window, cx)
                        });
                    }
                    Err(err) => toast_error(window, cx, &err),
                });
            });
        })
        .detach();
    }

    // Picks a PNG and hands it to `load_png`; a path that arrives while a save or open runs is
    // turned away with a toast.
    fn import_png(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.picking {
            return;
        }
        self.picking = true;
        cx.notify();
        let picking = cx.global::<Services>().picker.pick(PickKind::MakerPng, cx);
        let win = self.win;
        cx.spawn(async move |page, cx| {
            let picked = picking.await;
            let refused = page.update(cx, |page, cx| {
                page.picking = false;
                cx.notify();
                picked.is_some_and(|path| !page.load_png(path, cx))
            });
            if refused.unwrap_or(false) {
                cx.update(|cx| {
                    let _ = win.update(cx, |_, window, cx| {
                        toast(window, cx, ToastKind::Info, busy(), "")
                    });
                });
            }
        })
        .detach();
    }

    // Files dropped from the desktop open the first PNG among them as Import PNG would.
    fn drop_files(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        self.file_drop.clear();
        cx.notify();
        let Some(path) = paths.paths().iter().find(|p| is_png_name(p)) else {
            toast(window, cx, ToastKind::Info, drop_a_png(), "");
            return;
        };
        if self.picking || !self.load_png(path.clone(), cx) {
            toast(window, cx, ToastKind::Info, busy(), "");
        }
    }

    // Reads and fits the PNG off the UI thread before `take_new`, so the confirm for unsaved
    // changes comes after the decode. False, with nothing started, while a save or open runs.
    fn load_png(&mut self, path: PathBuf, cx: &mut Context<Self>) -> bool {
        if self.busy() {
            return false;
        }
        self.opening = true;
        cx.notify();
        let loading = run_blocking(cx, move |_| {
            read_png(&path)
                .map(fit_to_maker)
                .map_err(|e| describe_png_read(&e).into_op(png_import_failed()))
        });
        let win = self.win;
        cx.spawn(async move |page, cx| {
            let loaded = loading.await;
            // Like `copy_from`: a page dropped meanwhile just drops the picture.
            let landed = page
                .update(cx, |page, cx| {
                    page.opening = false;
                    cx.notify();
                })
                .is_ok();
            if !landed {
                return;
            }
            cx.update(|cx| {
                let _ = win.update(cx, |_, window, cx| match loaded {
                    Ok((drawing, change)) => {
                        let _ = page.update(cx, |page, cx| {
                            page.take_new(drawing, fit_note(change), window, cx)
                        });
                    }
                    Err(err) => toast_error(window, cx, &err),
                });
            });
        })
        .detach();
        true
    }

    // Tracks whether a desktop file drag is over the page; it lapses once the drag ends.
    fn file_drag(&mut self, ev: &DragMoveEvent<ExternalPaths>, cx: &mut Context<Self>) {
        if self.file_drop.track(ev) {
            cx.notify();
        }
    }

    // Every new drawing (starter, copy, PNG) lands here: asks before dropping unsaved changes,
    // then lays the pixels on as a new unnamed crosshair and toasts `note` once they are on.
    // One that lands while a save or open runs is turned away with a toast.
    fn take_new(
        &mut self,
        drawing: RgbaImage,
        note: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() {
            toast(window, cx, ToastKind::Info, busy(), "");
            return;
        }
        if self.can_leave() {
            self.apply_new(&drawing, note, window, cx);
            return;
        }
        // A dialog covers the grid, so the readout clears and waits for it to close.
        self.unhover(cx);
        let answer = confirm(Confirm::discard_changes(), window, cx);
        cx.spawn_in(window, async move |page, cx| {
            if answer.recv().await.unwrap_or(false) {
                let _ = page.update_in(cx, |page, window, cx| {
                    page.apply_new(&drawing, note, window, cx)
                });
            }
        })
        .detach();
    }

    // The picture replaces the drawing as a new, unnamed crosshair; tool, paint and mirrors stay.
    fn apply_new(
        &mut self,
        drawing: &RgbaImage,
        note: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A picture the editor refuses (not a 32 or 64 square) leaves the name as it was.
        if self.editor.use_starter(drawing) {
            self.forget_name(window, cx);
            if let Some(note) = note {
                toast(window, cx, ToastKind::Info, note, "");
            }
        }
    }

    /// The starter shapes dialog while it is open.
    pub fn starter_dialog(&self) -> Option<Entity<StarterDialog>> {
        self.starter.as_ref().and_then(WeakEntity::upgrade)
    }

    // The starter is drawn in the paint as it is now and at the canvas's current size.
    fn open_starters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.unhover(cx);
        let dialog = StarterDialog::open(
            cx.entity().downgrade(),
            self.editor.size(),
            self.editor.paint_rgba(),
            window,
            cx,
        );
        self.starter = Some(dialog.downgrade());
    }

    // A blank canvas that keeps the opacity the slider shows.
    fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let alpha = self.editor.alpha();
        self.editor = Editor::new();
        self.editor.set_alpha(alpha);
        self.forget_name(window, cx);
    }

    // A fresh drawing has no name yet, so the field, its taken-name line and the readout clear.
    fn forget_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hover = None;
        self.name_error = None;
        self.name.update(cx, |st, cx| st.set_value("", window, cx));
        cx.notify();
    }

    // The picker shows the swatch too; its set_value emits nothing, so the editor is set here.
    fn pick_swatch(&mut self, rgb: [u8; 3], window: &mut Window, cx: &mut Context<Self>) {
        self.editor.set_colour(rgb);
        self.colour
            .update(cx, |state, cx| state.set_value(hsla_of(rgb), window, cx));
        cx.notify();
    }

    fn trimmed_name(&self, cx: &App) -> String {
        self.name.read(cx).value().trim().to_owned()
    }

    // Save needs a name and no save or open in flight.
    fn can_save(&self, cx: &App) -> bool {
        !self.busy() && !self.trimmed_name(cx).is_empty()
    }

    // Saves the drawing as it is now, over the open crosshair or, with `as_new`, always as a
    // new one, in the background; the result marks the editor saved, names the taken name,
    // or toasts.
    fn save(&mut self, as_new: bool, cx: &mut Context<Self>) {
        let name = self.trimmed_name(cx);
        let drawing = self.editor.drawing();
        let sent = drawing.clone();
        let open = if as_new {
            None
        } else {
            self.editor.open_id().cloned()
        };
        self.saving = true;
        self.saving_as_new = as_new;
        cx.notify();
        let running = run_blocking(cx, move |s| save_job(s, open, &name, &drawing));
        let win = self.win;
        cx.spawn(async move |page, cx| {
            let done = running.await;
            let _ = page.update(cx, |page, cx| {
                page.saving = false;
                cx.notify();
            });
            let toast_of = match done {
                Ok(Saved::Done { id, name, assigned }) => {
                    let _ = page.update(cx, |page, cx| {
                        page.editor.mark_saved(id, name, &sent);
                        page.name_error = None;
                        cx.notify();
                    });
                    // A crosshair already on a weapon goes into TF2 the way a board change
                    // does, through the one apply queue, so no Install step is left to name.
                    cx.update(|cx| {
                        LibraryEvents::changed(cx);
                        if assigned {
                            CrosshairSync::get_or_install(win, cx)
                                .update(cx, |sync, cx| sync.request(cx));
                        }
                    });
                    Ok(SharedString::default())
                }
                Ok(Saved::NameTaken(taken)) => {
                    let _ = page.update(cx, |page, cx| {
                        let line = describe_paint(
                            &PaintError::NameTaken {
                                name: taken.clone(),
                            },
                            PaintStep::SaveNew,
                        );
                        page.name_error = Some((taken, line.message.to_string()));
                        cx.notify();
                    });
                    return;
                }
                Ok(Saved::Gone(err)) => {
                    let _ = page.update(cx, |page, _| page.editor.forget_open());
                    Err(err)
                }
                Err(err) => Err(err),
            };
            cx.update(|cx| {
                let _ = win.update(cx, |_, window, cx| match toast_of {
                    Ok(description) => toast(
                        window,
                        cx,
                        ToastKind::Success,
                        tr!("crosshair_maker.saved"),
                        description,
                    ),
                    Err(err) => toast_error(window, cx, &err),
                });
            });
        })
        .detach();
    }

    // The name field, the taken-name line under it while the field still holds that name,
    // and Save, plus Save as new once the drawing is saved; both wait for a name and any save.
    fn save_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let danger = cx.theme().danger;
        let name = self.trimmed_name(cx);
        let error = self
            .name_error
            .as_ref()
            .filter(|(taken, _)| *taken == name)
            .map(|(_, line)| {
                div()
                    .id(ids::CROSSHAIR_MAKER_NAME_ERROR)
                    .aria_label(line.clone())
                    .test_support()
                    .text_xs()
                    .text_color(danger)
                    .child(line.clone())
            });
        // Only the clicked button spins and is announced as "Saving..."; both wait while either
        // runs. The visible labels stay put, so the row never widens past a narrow panel.
        let can_save = self.can_save(cx);
        let saving_new = self.saving && self.saving_as_new;
        let saving_over = self.saving && !self.saving_as_new;
        v_flex()
            .gap_2()
            .child(heading(tr!("crosshair_maker.name")))
            .child(
                div()
                    .id(ids::CROSSHAIR_MAKER_NAME)
                    .aria_label(tr!("crosshair_maker.name_placeholder"))
                    .test_support()
                    .child(Input::new(&self.name)),
            )
            .children(error)
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new(ids::CROSSHAIR_MAKER_SAVE)
                            .primary()
                            .icon(IconName::Save)
                            .label(tr!("crosshair_maker.save"))
                            .when(saving_over, |b| {
                                b.accessibility_label(tr!("crosshair_maker.saving"))
                            })
                            .loading(saving_over)
                            .disabled(!can_save)
                            .on_click(cx.listener(|page, _, _, cx| page.save(false, cx))),
                    )
                    // A drawing not yet in the library has nothing to copy, so only Save shows.
                    .when(self.editor.open_id().is_some(), |row| {
                        row.child(
                            Button::new(ids::CROSSHAIR_MAKER_SAVE_AS_NEW)
                                .outline()
                                .icon(IconName::Copy)
                                .label(tr!("crosshair_maker.save_as_new"))
                                .when(saving_new, |b| {
                                    b.accessibility_label(tr!("crosshair_maker.saving"))
                                })
                                .loading(saving_new)
                                .disabled(!can_save)
                                .on_click(cx.listener(|page, _, _, cx| page.save(true, cx))),
                        )
                    }),
            )
            .into_any_element()
    }

    fn panel(&self, width: Pixels, cx: &mut Context<Self>) -> impl IntoElement {
        let save = self.save_row(cx);
        let theme = cx.theme();
        let (border, muted_fg) = (swatch_border(cx), theme.muted_foreground);
        let colour = self.editor.colour();
        let hint = colour_hint(colour);
        let opacity = tr!(
            "crosshair_maker.opacity_value",
            percent = format::percent(u64::from(percent_of_alpha(self.editor.alpha())))
        );
        let background = self
            .background
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(BACKGROUNDS[0]);
        let swatches = SWATCHES
            .iter()
            .zip(swatch_names())
            .enumerate()
            .map(|(ix, (&rgb, name))| {
                Button::new(ids::crosshair_maker_swatch(ix))
                    .ghost()
                    .selected(colour == rgb)
                    .tooltip(swatch_tooltip(rgb, name.clone()))
                    .accessibility_label(name)
                    .child(
                        div()
                            .size(px(20.))
                            .rounded_sm()
                            .border_1()
                            .border_color(border)
                            .bg(hsla_of(rgb)),
                    )
                    .on_click(
                        cx.listener(move |page, _, window, cx| page.pick_swatch(rgb, window, cx)),
                    )
            });
        // The panel spans the row and scrolls, so a short window still reaches its last control.
        let content = v_flex()
            .id(ids::CROSSHAIR_MAKER_PANEL)
            .test_support()
            .size_full()
            .min_h_0()
            .track_scroll(&self.panel_scroll)
            .overflow_y_scroll()
            // The panel has no padding of its own, so this keeps its controls clear of the bar.
            .pr_4()
            .gap_4()
            .child(save)
            .child(
                v_flex()
                    .gap_2()
                    .child(heading(tr!("crosshair_maker.colour")))
                    .child(h_flex().gap_1().children(swatches))
                    // One line under the swatches says what the current colour does in game.
                    .child(
                        div()
                            .id(ids::CROSSHAIR_MAKER_COLOR_HINT)
                            .aria_label(hint.clone())
                            .test_support()
                            .text_xs()
                            .text_color(muted_fg)
                            .child(hint),
                    )
                    .child(
                        h_flex()
                            .id(ids::CROSSHAIR_MAKER_COLOR)
                            .aria_label(tr!("crosshair_maker.paint_colour"))
                            .test_support()
                            .gap_2()
                            .child(colour_square(
                                &self.colour,
                                tr!("crosshair_maker.paint_colour"),
                                cx,
                            ))
                            .child(div().text_sm().child(tr!("crosshair_maker.any_colour"))),
                    )
                    .child(
                        div()
                            .id(ids::CROSSHAIR_MAKER_OPACITY_LABEL)
                            .aria_label(opacity.clone())
                            .test_support()
                            .text_sm()
                            .child(opacity),
                    )
                    .child(
                        div()
                            .id(ids::CROSSHAIR_MAKER_OPACITY)
                            .aria_label(tr!("crosshair_maker.opacity"))
                            .test_support()
                            // The handle overhangs the track's ends by 11 px; the margin keeps
                            // it whole at 1% and 100% instead of clipped by the panel.
                            .mx_3()
                            .tooltip(|window, cx| tip_box(opacity_tip()).build(window, cx))
                            .child(Slider::new(&self.opacity)),
                    ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(heading(tr!("crosshair_maker.outline")))
                    .child(
                        h_flex()
                            .id(ids::CROSSHAIR_MAKER_OUTLINE_COLOR)
                            .aria_label(tr!("crosshair_maker.outline_colour"))
                            .test_support()
                            .gap_2()
                            .child(colour_square(
                                &self.outline_colour,
                                tr!("crosshair_maker.outline_colour"),
                                cx,
                            ))
                            .child(div().text_sm().child(tr!("crosshair_maker.outline_colour"))),
                    )
                    .child(
                        Button::new(ids::CROSSHAIR_MAKER_OUTLINE)
                            .outline()
                            .icon(IconName::SquareDashed)
                            .label(tr!("crosshair_maker.add_outline"))
                            .disabled(self.busy())
                            .on_click(cx.listener(|page, _, _, cx| {
                                let rgb = page.outline_rgb;
                                page.edit(cx, |e| e.outline(rgb));
                            })),
                    ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(heading(tr!("crosshair_maker.preview")))
                    .child(self.preview(background, cx))
                    .child(
                        div()
                            .id(ids::CROSSHAIR_MAKER_BACKGROUND)
                            .aria_label(background)
                            .test_support()
                            .w_full()
                            .child(Select::new(&self.background)),
                    )
                    .child(
                        h_flex()
                            .id(ids::CROSSHAIR_MAKER_PREVIEW_COLOR)
                            .aria_label(tr!("crosshair_maker.preview_colour"))
                            .test_support()
                            .gap_2()
                            .child(colour_square(
                                &self.preview_colour,
                                tr!("crosshair_maker.preview_colour"),
                                cx,
                            ))
                            .child(div().text_sm().child(tr!("crosshair_maker.in_game_colour"))),
                    ),
            );
        scroll_area(
            ids::CROSSHAIR_MAKER_PANEL_SCROLLBAR,
            &self.panel_scroll,
            content,
        )
        .flex_none()
        .w(width)
        .h_full()
        .min_h_0()
    }

    // The drawing at in-game size, tinted as the game tints it, centred over the map.
    fn preview(&self, background: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (border, muted) = (theme.border, theme.muted);
        let texels = preview_texels(&self.editor.drawing(), self.preview_rgb);
        let texture = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                for (i, &[r, g, b, a]) in texels.pixels().as_chunks::<4>().0.iter().enumerate() {
                    if a == 0 {
                        continue;
                    }
                    let (x, y) = ((i % 64) as f32, (i / 64) as f32);
                    let at = point(bounds.origin.x + px(x), bounds.origin.y + px(y));
                    window.paint_quad(fill(
                        gpui_kit::Bounds::new(at, size(px(1.), px(1.))),
                        hsla_of_rgba([r, g, b, a]),
                    ));
                }
            },
        )
        .size(IN_GAME_SIZE);
        let path = cx.global::<Services>().assets.background(background);
        div()
            .id(ids::CROSSHAIR_MAKER_PREVIEW)
            .aria_label(tr!("crosshair_maker.preview_on", background = background))
            .test_support()
            .relative()
            .flex_none()
            .size(PREVIEW_SIZE)
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(muted)
            .overflow_hidden()
            .child(
                img(path)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .id(ids::CROSSHAIR_MAKER_PREVIEW_CROSSHAIR)
                            .test_support()
                            .child(texture),
                    ),
            )
    }

    fn cell_under(&self, at: Point<Pixels>) -> Option<(u32, u32)> {
        self.view.cell_at(at - self.view_origin.get())
    }

    /// Changes the zoom or scroll; the cell under a still pointer differs afterwards, so the
    /// readout waits for the next move. A change that moves nothing leaves the readout be.
    fn zoom(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Viewport)) {
        let before = self.view;
        change(&mut self.view);
        if self.view != before {
            self.hover = None;
            cx.notify();
        }
    }

    /// Ctrl+wheel zooms around the pointer; a plain wheel scrolls, sideways with Shift.
    fn wheel(&mut self, ev: &ScrollEvent, window: &Window, cx: &mut Context<Self>) {
        if ev.modifiers.secondary(cx) {
            let steps = wheel_zoom_steps(ev.delta, &mut self.zoom_carry);
            let anchor = ev.position - self.view_origin.get();
            self.zoom(cx, |v| v.zoom_at(steps, anchor));
        } else {
            self.zoom_carry = px(0.);
            let by = wheel_scroll(
                ev.delta.pixel_delta(window.line_height()),
                ev.modifiers.shift,
            );
            self.zoom(cx, |v| v.scroll_by(by));
        }
    }

    /// Starts a pan at window position `at`, unless a stroke is running.
    fn start_pan(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.editor.in_stroke() {
            self.pan = Some(at);
            cx.notify();
        }
    }

    fn end_pan(&mut self, cx: &mut Context<Self>) {
        if self.pan.take().is_some() {
            cx.notify();
        }
    }

    /// Moves a running pan with the pointer, or extends the running stroke to the cell nearest
    /// `at`. A move with the pan's or stroke's button no longer held ends it, in case its
    /// release never reached the window. Also tracks the hovered cell for the position readout,
    /// which stays clear while a dialog covers the grid.
    fn drag(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        // A move ends a drag only with no button held: Wayland reports just the most recently
        // pressed button, so another button pressed mid-drag must not end it.
        if let Some(last) = self.pan {
            if ev.pressed_button.is_some() {
                self.pan = Some(ev.position);
                self.zoom(cx, |v| v.scroll_by(last - ev.position));
            } else {
                self.end_pan(cx);
            }
        }
        let hover = if window.has_active_dialog(cx) {
            None
        } else {
            self.cell_under(ev.position)
        };
        if hover != self.hover {
            self.hover = hover;
            cx.notify();
        }
        if !self.editor.in_stroke() {
            return;
        }
        if ev.pressed_button.is_none() {
            self.edit(cx, Editor::release);
            return;
        }
        let (x, y) = self.view.nearest_cell(ev.position - self.view_origin.get());
        self.edit(cx, |e| e.drag_to(x, y));
    }

    fn unhover(&mut self, cx: &mut Context<Self>) {
        if self.hover.take().is_some() {
            cx.notify();
        }
    }

    fn edit(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Editor)) {
        change(&mut self.editor);
        cx.notify();
    }

    // Undo and Redo, from the buttons or the keys, wait while a save or open runs.
    fn undo(&mut self, cx: &mut Context<Self>) {
        if !self.busy() {
            self.edit(cx, |e| {
                e.undo();
            });
        }
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        if !self.busy() {
            self.edit(cx, |e| {
                e.redo();
            });
        }
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let e = &self.editor;
        let tool = |id: &'static str, icon: IconName, which: Tool| {
            icon_button(id, icon, which.label(), which.tooltip())
                .selected(e.tool() == which)
                .on_click(cx.listener(move |page, _, _, cx| page.edit(cx, |e| e.set_tool(which))))
        };
        let (mirror_x, mirror_y) = (e.mirror_x(), e.mirror_y());
        let (filled, fill_switch) = (e.filled(), e.tool().has_fill_switch());
        let (busy, guides, grid_lines) = (self.busy(), self.guides, self.grid_lines);
        let view = self.view;
        // Each later group leads with its divider in a DIVIDER_LEAD padding. The row starts
        // DIVIDER_LEAD left of a clipping box, so a divider that would open a row is cut away
        // and only dividers between groups on one row show. A group wider than the column
        // shrinks and wraps its own buttons, which all start right of its divider.
        let group = |lead: Option<usize>| {
            h_flex()
                .relative()
                .min_w_0()
                .flex_wrap()
                .gap(px(4.))
                .when_some(lead, |g, ix| g.pl(DIVIDER_LEAD).child(divider(ix, cx)))
        };
        div().flex_none().w_full().overflow_hidden().child(
            h_flex()
                .flex_wrap()
                .gap(px(4.))
                .ml(-DIVIDER_LEAD)
                .child(
                    group(None)
                        .ml(DIVIDER_LEAD)
                        .child(tool(
                            ids::CROSSHAIR_MAKER_PENCIL,
                            IconName::Pencil,
                            Tool::Pencil,
                        ))
                        .child(tool(
                            ids::CROSSHAIR_MAKER_ERASER,
                            IconName::Eraser,
                            Tool::Eraser,
                        ))
                        .child(tool(
                            ids::CROSSHAIR_MAKER_FILL,
                            IconName::PaintBucket,
                            Tool::Fill,
                        ))
                        .child(tool(ids::CROSSHAIR_MAKER_LINE, IconName::Slash, Tool::Line))
                        .child(tool(
                            ids::CROSSHAIR_MAKER_RECTANGLE,
                            IconName::Square,
                            Tool::Rectangle,
                        ))
                        .child(tool(
                            ids::CROSSHAIR_MAKER_CIRCLE,
                            IconName::Circle,
                            Tool::Circle,
                        ))
                        .child(
                            icon_button(
                                ids::CROSSHAIR_MAKER_FILLED,
                                IconName::SquareSquare,
                                tr!("crosshair_maker.filled"),
                                tr!("crosshair_maker.filled"),
                            )
                            .selected(filled)
                            .toggled(filled)
                            .disabled(!fill_switch)
                            .on_click(cx.listener(
                                move |page, _, _, cx| page.edit(cx, |e| e.set_filled(!filled)),
                            )),
                        ),
                )
                .child(
                    group(Some(0))
                        .child(
                            icon_button(
                                ids::CROSSHAIR_MAKER_MIRROR_X,
                                IconName::FlipHorizontal2,
                                tr!("crosshair_maker.mirror_x"),
                                tr!("crosshair_maker.mirror_x"),
                            )
                            .selected(mirror_x)
                            .toggled(mirror_x)
                            .on_click(cx.listener(
                                move |page, _, _, cx| page.edit(cx, |e| e.set_mirror_x(!mirror_x)),
                            )),
                        )
                        .child(
                            icon_button(
                                ids::CROSSHAIR_MAKER_MIRROR_Y,
                                IconName::FlipVertical2,
                                tr!("crosshair_maker.mirror_y"),
                                tr!("crosshair_maker.mirror_y"),
                            )
                            .selected(mirror_y)
                            .toggled(mirror_y)
                            .on_click(cx.listener(
                                move |page, _, _, cx| page.edit(cx, |e| e.set_mirror_y(!mirror_y)),
                            )),
                        ),
                )
                .child(
                    group(Some(1))
                        .child(
                            icon_button(
                                ids::CROSSHAIR_MAKER_GUIDES,
                                IconName::Crosshair,
                                tr!("crosshair_maker.guides"),
                                tr!("crosshair_maker.guides"),
                            )
                            .selected(guides)
                            .toggled(guides)
                            .on_click(cx.listener(
                                move |page, _, _, cx| {
                                    page.guides = !guides;
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            icon_button(
                                ids::CROSSHAIR_MAKER_GRID_LINES,
                                IconName::Grid3x3,
                                tr!("crosshair_maker.grid_lines"),
                                tr!("crosshair_maker.grid_lines"),
                            )
                            .selected(grid_lines)
                            .toggled(grid_lines)
                            .on_click(
                                cx.listener(|page, _, window, cx| {
                                    page.toggle_grid_lines(window, cx)
                                }),
                            ),
                        )
                        .child(
                            icon_button(
                                ids::CROSSHAIR_MAKER_ZOOM_OUT,
                                IconName::ZoomOut,
                                tr!("crosshair_maker.zoom_out"),
                                zoom_out_tip(),
                            )
                            .disabled(!view.can_zoom_out())
                            .on_click(
                                cx.listener(|page, _, _, cx| page.zoom(cx, |v| v.zoom_centre(-1))),
                            ),
                        )
                        .child(
                            Button::new(ids::CROSSHAIR_MAKER_ZOOM)
                                .ghost()
                                .label(view.label())
                                .tooltip(fit_tip())
                                .on_click(
                                    cx.listener(|page, _, _, cx| page.zoom(cx, Viewport::fit)),
                                ),
                        )
                        .child(
                            icon_button(
                                ids::CROSSHAIR_MAKER_ZOOM_IN,
                                IconName::ZoomIn,
                                tr!("crosshair_maker.zoom_in"),
                                zoom_in_tip(),
                            )
                            .disabled(!view.can_zoom_in())
                            .on_click(
                                cx.listener(|page, _, _, cx| page.zoom(cx, |v| v.zoom_centre(1))),
                            ),
                        ),
                )
                .child(
                    group(Some(2))
                        .child(
                            icon_button(
                                ids::CROSSHAIR_MAKER_UNDO,
                                IconName::Undo2,
                                tr!("crosshair_maker.undo"),
                                undo_tip(),
                            )
                            .disabled(!e.can_undo() || busy)
                            .on_click(cx.listener(|page, _, _, cx| page.undo(cx))),
                        )
                        .child(
                            icon_button(
                                ids::CROSSHAIR_MAKER_REDO,
                                IconName::Redo2,
                                tr!("crosshair_maker.redo"),
                                redo_tip(),
                            )
                            .disabled(!e.can_redo() || busy)
                            .on_click(cx.listener(|page, _, _, cx| page.redo(cx))),
                        )
                        .child(
                            icon_button(
                                ids::CROSSHAIR_MAKER_CLEAR,
                                IconName::Trash,
                                tr!("crosshair_maker.clear"),
                                tr!("crosshair_maker.clear"),
                            )
                            .disabled(busy)
                            .on_click(cx.listener(|page, _, _, cx| page.edit(cx, Editor::clear))),
                        ),
                )
                .child(
                    group(Some(3)).child(
                        Button::new(ids::CROSSHAIR_MAKER_SIZE)
                            .outline()
                            .label(size_label(e.size().side()))
                            .tooltip(tr!("crosshair_maker.switch_size"))
                            .disabled(busy)
                            .on_click(
                                cx.listener(|page, _, window, cx| page.switch_size(window, cx)),
                            ),
                    ),
                )
                .child(
                    group(Some(4))
                        .child(
                            Button::new(ids::CROSSHAIR_MAKER_NEW)
                                .outline()
                                .icon(IconName::FilePlus)
                                .label(tr!("crosshair_maker.new"))
                                .disabled(busy)
                                .on_click(
                                    cx.listener(|page, _, window, cx| page.new_drawing(window, cx)),
                                ),
                        )
                        .child(
                            Button::new(ids::CROSSHAIR_MAKER_STARTERS)
                                .outline()
                                .icon(IconName::Shapes)
                                .label(tr!("crosshair_maker.starters"))
                                .tooltip(tr!("crosshair_maker.starter.title"))
                                .disabled(busy)
                                .on_click(cx.listener(|page, _, window, cx| {
                                    page.open_starters(window, cx)
                                })),
                        )
                        .child(
                            Button::new(ids::CROSSHAIR_MAKER_IMPORT_PNG)
                                .outline()
                                .icon(IconName::ImageUp)
                                .label(tr!("crosshair_maker.import_png"))
                                .tooltip(tr!("crosshair_maker.import_png_tip"))
                                .disabled(busy || self.picking)
                                .on_click(cx.listener(|page, _, _, cx| page.import_png(cx))),
                        ),
                ),
        )
    }

    // The grid sits in a clipping view at the viewport's origin, fitted to whole-pixel cells
    // and zoomed by whole multiples. One canvas measures the view and records where it is (a
    // size change asks for another frame, as a refresh during drawing is dropped); one inside
    // the grid paints the cells.
    fn grid(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let side = self.editor.size().side();
        self.view.set_frame(self.free.get(), side);
        let (cell, length, origin) = (self.view.cell(), self.view.length(), self.view.origin());
        let theme = cx.theme();
        let (light, dark, muted_fg) = (theme.muted, theme.background, theme.muted_foreground);

        let (free, view_origin) = (Rc::clone(&self.free), Rc::clone(&self.view_origin));
        let watch = canvas(
            move |bounds, window, _| {
                view_origin.set(bounds.origin);
                if free.get() != bounds.size {
                    free.set(bounds.size);
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

        let drawing = self.editor.drawing();
        let lines = self.grid_lines;
        let panning = self.is_panning();
        let page = cx.entity().downgrade();
        let cells = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                // Moves are watched window-wide, for the hover readout and so a drag that leaves
                // the grid follows its nearest edge instead of jumping straight to the re-entry.
                let moved = page.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let _ = moved.update(cx, |page, cx| page.drag(ev, window, cx));
                });
                // Leaving the window sends no move, so the readout is cleared here.
                window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = page.update(cx, |page, cx| page.unhover(cx));
                    }
                });
                if panning {
                    window.set_window_cursor_style(CursorStyle::ClosedHand);
                }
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
                for y in 0..side {
                    for x in 0..side {
                        let i = ((y * side + x) * 4) as usize;
                        let [r, g, b, a] = drawing.pixels()[i..i + 4] else {
                            continue;
                        };
                        // A see-through cell shows the checkerboard under its colour.
                        if a < 255 && (x + y) % 2 == 0 {
                            window.paint_quad(fill(at(x, y), light));
                        }
                        if a != 0 {
                            window.paint_quad(fill(at(x, y), hsla_of_rgba([r, g, b, a])));
                        }
                    }
                }
                // Below 3 px a cell would be mostly line, so the lines are left out.
                if lines && cell >= px(3.) {
                    let grey = gpui_kit::hsla(0., 0., 0.5, 0.5);
                    for i in 1..side {
                        let offset = cell * i as f32;
                        let column = point(bounds.origin.x + offset, bounds.origin.y);
                        let row = point(bounds.origin.x, bounds.origin.y + offset);
                        let v = gpui_kit::Bounds::new(column, size(px(1.), length));
                        let h = gpui_kit::Bounds::new(row, size(length, px(1.)));
                        window.paint_quad(fill(v, grey));
                        window.paint_quad(fill(h, grey));
                    }
                }
            },
        )
        .absolute()
        .size_full();

        // Each guide is a black and a white strip centred on the middle, so it shows on any
        // drawing; it has no listeners, so presses fall through to the grid.
        let middle = length / 2. - px(1.);
        let strips = |row: bool| {
            let strip = |colour: Hsla| {
                let s = div().flex_none().bg(colour);
                if row {
                    s.w_full().h(px(1.))
                } else {
                    s.h_full().w(px(1.))
                }
            };
            let black = strip(Hsla::black());
            let white = strip(Hsla::white());
            if row {
                v_flex().child(black).child(white)
            } else {
                h_flex().child(black).child(white)
            }
        };
        let guides = self.guides.then(|| {
            [
                div()
                    .id(ids::CROSSHAIR_MAKER_GUIDE_V)
                    .test_support()
                    .absolute()
                    .top_0()
                    .left(middle)
                    .w(px(2.))
                    .h(length)
                    .child(strips(false).size_full()),
                div()
                    .id(ids::CROSSHAIR_MAKER_GUIDE_H)
                    .test_support()
                    .absolute()
                    .left_0()
                    .top(middle)
                    .h(px(2.))
                    .w(length)
                    .child(strips(true).size_full()),
            ]
        });

        let grid = div()
            .id(ids::CROSSHAIR_MAKER_GRID)
            .aria_label(tr!("crosshair_maker.grid"))
            .test_support()
            .absolute()
            .left(origin.x)
            .top(origin.y)
            .size(length)
            .child(cells)
            .children(guides.into_iter().flatten())
            .on_mouse_down(
                MouseButton::Left,
                // Alt takes the colour under the pointer instead of painting; it leaves the
                // drawing alone, so it works even while a save runs.
                cx.listener(|page, ev: &MouseDownEvent, window, cx| {
                    if page.is_panning() {
                        return;
                    }
                    let Some((x, y)) = page.cell_under(ev.position) else {
                        return;
                    };
                    if ev.modifiers.alt {
                        // The slider shows the picked alpha's percent, which the observer
                        // sees as equal, so the editor keeps the exact alpha.
                        if page.editor.pick(x, y) {
                            page.pick_swatch(page.editor.colour(), window, cx);
                            let percent = percent_of_alpha(page.editor.alpha()) as f32;
                            page.opacity
                                .update(cx, |state, cx| state.set_value(percent, window, cx));
                        }
                    } else if !page.busy() {
                        page.edit(cx, |e| e.press(x, y));
                    }
                }),
            )
            // A stroke starts only on a press inside the grid; any release, on the grid or
            // off it, ends it.
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|page, _: &MouseUpEvent, _, cx| page.edit(cx, Editor::release)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|page, _: &MouseUpEvent, _, cx| page.edit(cx, Editor::release)),
            );

        // The readout row has a fixed height, so the readout coming and going never changes
        // the free space the cells are fitted into.
        let size = self.editor.size();
        let readout = self.hover.map(|(x, y)| {
            let text = position_text(size, x, y);
            div()
                .id(ids::CROSSHAIR_MAKER_POSITION)
                .aria_label(text.clone())
                .test_support()
                .text_xs()
                .text_color(muted_fg)
                .child(text)
        });
        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .size_full()
            .child(
                div()
                    .id(ids::CROSSHAIR_MAKER_VIEW)
                    .test_support()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .on_scroll(cx.listener(|page, ev, window, cx| page.wheel(ev, window, cx)))
                    // Right and middle drags pan; the window-wide move listener in `drag` moves
                    // the grid, and a release anywhere ends the pan.
                    .on_mouse_down(MouseButton::Right, cx.listener(pan_down))
                    .on_mouse_down(MouseButton::Middle, cx.listener(pan_down))
                    .on_mouse_up(MouseButton::Right, cx.listener(pan_up))
                    .on_mouse_up(MouseButton::Middle, cx.listener(pan_up))
                    .on_mouse_up_out(MouseButton::Right, cx.listener(pan_up))
                    .on_mouse_up_out(MouseButton::Middle, cx.listener(pan_up))
                    .child(watch)
                    .child(grid),
            )
            .child(
                h_flex()
                    .flex_none()
                    .h(px(20.))
                    .justify_center()
                    .children(readout),
            )
            .into_any_element()
    }
}

/// A colour square's border: light enough that a black square stands out on the dark page.
fn swatch_border(cx: &App) -> Hsla {
    cx.theme().muted_foreground.opacity(0.7)
}

/// A colour picker's square in `swatch_border`; the kit's own border is a darker shade of the
/// colour, which leaves black without one.
fn colour_square(state: &Entity<ColorPickerState>, label: SharedString, cx: &App) -> Div {
    div()
        .flex_none()
        .border_1()
        .border_color(swatch_border(cx))
        .rounded(cx.theme().radius)
        .child(ColorPicker::new(state).accessibility_label(label))
}

// The background half of a save: core's write, the activity row, and for a re-save whether
// any weapon uses the crosshair. A taken name and a deleted crosshair come back as outcomes.
fn save_job(
    s: &Services,
    open: Option<CrosshairId>,
    name: &str,
    drawing: &RgbaImage,
) -> Result<Saved, OpError> {
    let (target, step) = match &open {
        Some(id) => (PaintTarget::Existing(id.clone()), PaintStep::Resave),
        None => (PaintTarget::New, PaintStep::SaveNew),
    };
    let entry = match s.library.save_painted_crosshair(&target, name, drawing) {
        Ok(entry) => entry,
        Err(PaintError::NameTaken { name }) => return Ok(Saved::NameTaken(name)),
        Err(e @ PaintError::NotFound { .. }) if open.is_some() => {
            return Ok(Saved::Gone(describe_paint(&e, step).into_op(save_failed())));
        }
        Err(e) => return Err(describe_paint(&e, step).into_op(save_failed())),
    };
    let row = NewLogEntry::new(
        LogLevel::Info,
        "crosshair",
        "paint",
        tr!("crosshair_maker.activity.saved", name = entry.name()).to_string(),
    );
    activity::write(s, &row);
    // A failed read only skips the apply into TF2; the save itself landed.
    let assigned = open.is_some()
        && s.library.assignments().is_ok_and(|rows| {
            let ours = CrosshairRef::Library(entry.id().clone());
            rows.iter().any(|a| *a.crosshair() == ours)
        });
    Ok(Saved::Done {
        id: entry.id().clone(),
        name: entry.name().to_owned(),
        assigned,
    })
}

// The background half of `open`: the drawing, its library name, and whether the drawing was
// rebuilt from the VTF.
fn open_job(s: &Services, id: CrosshairId) -> Result<(Editor, bool), OpError> {
    let failed = |e: PaintError| describe_paint(&e, PaintStep::Open).into_op(open_failed());
    let source = s.library.painted_source(&id).map_err(failed)?;
    let library = s
        .library
        .list_crosshairs()
        .map_err(|e| describe_library(&e).into_op(open_failed()))?;
    let gone = || PaintError::NotFound { id: id.to_string() };
    let name = library
        .iter()
        .find(|c| *c.id() == id)
        .map(|c| c.name().to_owned())
        .ok_or_else(|| failed(gone()))?;
    let unreadable = || PaintError::Unreadable { id: id.to_string() };
    let editor =
        Editor::open(id.clone(), name, source.drawing()).ok_or_else(|| failed(unreadable()))?;
    Ok((editor, source.recovered()))
}

// The background half of `copy_from`: the crosshair's pixels, fitted to the maker.
fn copy_job(s: &Services, crosshair: CrosshairRef) -> Result<(RgbaImage, FitChange), OpError> {
    let drawing = s
        .library
        .crosshair_drawing(&crosshair, &s.builtins)
        .map_err(|e| describe_library(&e).into_op(copy_failed()))?;
    Ok(fit_to_maker(drawing))
}

/// A ghost icon button with accessible name `label` and tooltip `tip`, which may name a key.
fn icon_button(
    id: &'static str,
    icon: IconName,
    label: SharedString,
    tip: impl Into<SharedString>,
) -> Button {
    Button::new(id)
        .ghost()
        .icon(icon)
        .tooltip(tip)
        .accessibility_label(label)
}

fn pan_down(
    page: &mut CrosshairMakerPage,
    ev: &MouseDownEvent,
    _: &mut Window,
    cx: &mut Context<CrosshairMakerPage>,
) {
    page.start_pan(ev.position, cx);
}

fn pan_up(
    page: &mut CrosshairMakerPage,
    _: &MouseUpEvent,
    _: &mut Window,
    cx: &mut Context<CrosshairMakerPage>,
) {
    page.end_pan(cx);
}

fn heading(text: SharedString) -> impl IntoElement {
    div()
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

fn divider(ix: usize, cx: &Context<CrosshairMakerPage>) -> impl IntoElement {
    div()
        .id(ids::crosshair_maker_divider(ix))
        .test_support()
        // Sits in its group's lead padding, centred on the first row of 32 px buttons.
        .absolute()
        .left(px(4.))
        .top(px(6.))
        .w(px(1.))
        .h(px(20.))
        .bg(cx.theme().border)
}

/// Whether `path` names a PNG by its extension, in any case.
fn is_png_name(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
}

fn size_label(side: u32) -> String {
    format!("{side}x{side}")
}

impl Render for CrosshairMakerPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let narrow = window.viewport_size().width < NARROW_WINDOW;
        let (panel_width, padding) = if narrow {
            (NARROW_PANEL_WIDTH, NARROW_PADDING)
        } else {
            (PANEL_WIDTH, CONTENT_PADDING)
        };
        // A wide window wraps the toolbar inside the canvas column. A narrow one runs it across
        // the grid and the panel both, so it keeps to two rows and the grid keeps its height.
        let toolbar = Some(self.toolbar(cx).into_any_element());
        let (above, inside) = if narrow {
            (toolbar, None)
        } else {
            (None, toolbar)
        };
        let grid = self.grid(cx);
        let column = v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .gap_4()
            .children(inside)
            .child(grid);
        let row = h_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .gap_4()
            .child(column)
            .child(self.panel(panel_width, cx));
        self.file_drop.settle(cx);
        let target = self
            .file_drop
            .over()
            .then(|| FileDrop::overlay(ids::CROSSHAIR_MAKER_DROP_TARGET, drop_hint(), cx));
        v_flex()
            .id(ids::page(Page::CrosshairMaker))
            .test_support()
            .key_context(MAKER_CONTEXT)
            .track_focus(&self.focus)
            // Kit Buttons stop a press from focusing anything, so every press first hands the
            // keys back to the page; a text field or picker under it takes focus right after.
            .capture_any_mouse_down(cx.listener(|page, _, window, cx| {
                page.focus.focus(window, cx);
            }))
            .on_action(
                cx.listener(|page, _: &UsePencil, _, cx| {
                    page.edit(cx, |e| e.set_tool(Tool::Pencil))
                }),
            )
            .on_action(
                cx.listener(|page, _: &UseEraser, _, cx| {
                    page.edit(cx, |e| e.set_tool(Tool::Eraser))
                }),
            )
            .on_action(
                cx.listener(|page, _: &UseFill, _, cx| page.edit(cx, |e| e.set_tool(Tool::Fill))),
            )
            .on_action(
                cx.listener(|page, _: &UseLine, _, cx| page.edit(cx, |e| e.set_tool(Tool::Line))),
            )
            .on_action(cx.listener(|page, _: &UseRectangle, _, cx| {
                page.edit(cx, |e| e.set_tool(Tool::Rectangle))
            }))
            .on_action(
                cx.listener(|page, _: &UseCircle, _, cx| {
                    page.edit(cx, |e| e.set_tool(Tool::Circle))
                }),
            )
            .on_action(cx.listener(|page, _: &UndoDrawing, _, cx| page.undo(cx)))
            .on_action(cx.listener(|page, _: &RedoDrawing, _, cx| page.redo(cx)))
            .on_action(
                cx.listener(|page, _: &ZoomInGrid, _, cx| page.zoom(cx, |v| v.zoom_centre(1))),
            )
            .on_action(
                cx.listener(|page, _: &ZoomOutGrid, _, cx| page.zoom(cx, |v| v.zoom_centre(-1))),
            )
            .on_action(cx.listener(|page, _: &FitGrid, _, cx| page.zoom(cx, Viewport::fit)))
            .on_drag_move(cx.listener(|page, ev, _, cx| page.file_drag(ev, cx)))
            .on_drop(cx.listener(|page, paths, window, cx| page.drop_files(paths, window, cx)))
            .relative()
            .size_full()
            .p(padding)
            .gap_4()
            .children(above)
            .child(row)
            .children(target)
    }
}
