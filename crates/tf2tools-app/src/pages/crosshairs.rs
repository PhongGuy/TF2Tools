//! The Crosshairs page: a gallery of crosshair tiles, a large in-game-size preview, and a
//! loadout board of class columns and slot rows that assigns by click or drag. Every change
//! saves into TF2 on its own through `CrosshairSync`; each cell opens its per-weapon list.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::IndexPath;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::InputState;
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, AsyncApp, Context, DragMoveEvent, Entity,
    EventEmitter, ExternalPaths, FontWeight, Hsla, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, Pixels, Render, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Subscription, Task,
    TestSupportExt as _, Window, canvas, div, img, point, px, rgb,
};

use tf2tools_core::{
    ApplyReport, Assignment, CrosshairEntry, CrosshairFormat, CrosshairId, CrosshairRef,
    InstalledCrosshairs, LibraryError, LogLevel, NewLogEntry, ProfileId, Provenance, SkipReason,
    TfClass, WeaponSlot, write_png,
};

use super::common::{SM_ICON_PX, YELLOW_500, needs_tf2, no_tf2_notice};
use crate::activity;
use crate::assets::BACKGROUNDS;
use crate::audio::player::PLAYER_CLEARANCE;
use crate::crosshair_sync::{CrosshairSync, SyncStatus};
use crate::i18n::names::{class_name, slot_name};
use crate::i18n::{plural, tr};
use crate::ids::{self, IdScope};
use crate::library_events::{LibraryChanged, LibraryEvents};
use crate::loadout::{BoardTarget, CellState, Loadout, SLOTS};
use crate::local_messages::{
    describe_crosshair_import, describe_library, describe_png_write, describe_tf2_install,
};
use crate::pages::profiles::{NewProfileSeed, NewProfileWith};
use crate::picker::{PickKind, file_name_for, with_extension};
use crate::previews::CrosshairPreviews;
use crate::services::{OpError, Services, Tf2State, require_tf2, run_blocking, tf2_state};
use crate::shell::CONTENT_PADDING;
use crate::shell::confirm::{Confirm, confirm};
use crate::shell::route::{NavigateTo, Page};
use crate::shell::toast::{ToastAction, ToastKind, toast, toast_error, toast_with_action};
use crate::widgets::crosshair_picker::{CrosshairPicker, IN_GAME_SIZE, preview_image};
use crate::widgets::file_drop::FileDrop;
use crate::widgets::label_option::LabelOption;
use crate::widgets::labelled;
use crate::widgets::loadout_board::{BOARD_COLUMNS, BoardBusy, BoardEvent, LoadoutBoard, OnBoard};
use crate::widgets::menu_rows::MenuRows;
use crate::widgets::profile_menu::{OnNew, Section, profile_menu};
use crate::widgets::scroll::scroll_area;
use crate::widgets::weapon_assigner::{
    AssignRequested, AssignTarget, AssignedCell, AssignerState, ClassChanged, WeaponAssigner,
};

// The narrowest the status line gets beside its buttons; with less room they wrap under it.
const STATUS_TEXT_MIN: Pixels = px(280.);

const PREVIEW_SIZE: Pixels = px(160.);
/// The preview's plain backdrop, listed first in its background picker.
const PLAIN: &str = "Dark";
/// The plain backdrop's colour, zinc-900, so a crosshair reads as it does on a dark wall.
const PLAIN_COLOUR: u32 = 0x18181b;
/// Below this main width the gallery stacks over the board.
const SIDE_BY_SIDE: Pixels = px(860.);
/// The gallery is three tiles wide, or four once the main area is this wide.
const WIDE_GALLERY: Pixels = px(1200.);
/// Every Export PNG failure toasts under this action.
fn export_failed() -> SharedString {
    tr!("messages.action.export_png")
}

/// The success toast for giving `name` to every weapon `target` covers.
fn assigned_title(target: BoardTarget, name: String) -> SharedString {
    match target {
        BoardTarget::Cell(class, slot) => {
            let class = class_name(class);
            match slot {
                WeaponSlot::Primary => {
                    tr!(
                        "crosshairs_page.toast.cell.primary",
                        name = name,
                        class = class
                    )
                }
                WeaponSlot::Secondary => {
                    tr!(
                        "crosshairs_page.toast.cell.secondary",
                        name = name,
                        class = class
                    )
                }
                WeaponSlot::Melee => {
                    tr!(
                        "crosshairs_page.toast.cell.melee",
                        name = name,
                        class = class
                    )
                }
                // The board has no other slot, so the class alone is close enough.
                _ => tr!("crosshairs_page.toast.class", name = name, class = class),
            }
        }
        BoardTarget::Class(class) => {
            tr!(
                "crosshairs_page.toast.class",
                name = name,
                class = class_name(class)
            )
        }
        BoardTarget::Slot(WeaponSlot::Primary) => {
            tr!("crosshairs_page.toast.slot.primary", name = name)
        }
        BoardTarget::Slot(WeaponSlot::Secondary) => {
            tr!("crosshairs_page.toast.slot.secondary", name = name)
        }
        BoardTarget::Slot(WeaponSlot::Melee) => {
            tr!("crosshairs_page.toast.slot.melee", name = name)
        }
        BoardTarget::Slot(slot) => {
            tr!(
                "crosshairs_page.toast.slot.named",
                name = name,
                slot = slot_name(slot)
            )
        }
        BoardTarget::Everything => tr!("crosshairs_page.toast.everything", name = name),
    }
}

/// What an assign's Undo needs: the target it changed, the board before it and the title of
/// its success toast.
type Undoable = (BoardTarget, Vec<Assignment>, SharedString);

/// The action in flight: its button spins and the other mutating controls disable.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Busy {
    /// The file picker is open; nothing is importing until a file is chosen.
    Pick,
    Import,
    Export,
    Uninstall,
    Delete,
    /// Assigning to the weapon with this script.
    Assign(&'static str),
    /// Assigning to what a board click covers.
    Board(BoardTarget),
    /// Resetting a board cell to the game's crosshair.
    Reset(BoardTarget),
}

/// What a finished action toasts: its kind, title and description.
type Outcome = (ToastKind, SharedString, SharedString);

/// When the page reached each stage, measured from its construction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PageTimings {
    pub first_render: Option<Duration>,
    pub loaded: Option<Duration>,
    /// The first moment after the load when no requested preview is pending.
    pub previews_ready: Option<Duration>,
}

/// Asks the shell to open painted crosshair `0` in the Crosshair Maker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditPainted(pub CrosshairId);

/// Asks the shell to open crosshair `0` in a fresh Crosshair Maker as a new drawing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyToMaker(pub CrosshairRef);

/// Asks the shell to open profile `0` in the Profiles editor with crosshair `1` picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddToProfile(pub ProfileId, pub CrosshairRef);

/// The Crosshairs page. Built fresh on each visit; it reloads whenever the TF2 state changes.
pub struct CrosshairsPage {
    win: AnyWindowHandle,
    assignments: Vec<Assignment>,
    /// The board's view of `assignments` and of what an apply would change.
    loadout: Loadout,
    installed: Option<InstalledCrosshairs>,
    /// The picker's selection, mirrored on each of its notifies so `selected` needs no `cx`.
    selected: Option<CrosshairRef>,
    class: TfClass,
    /// The board cell whose per-weapon list shows below the board.
    focus: Option<(TfClass, WeaponSlot)>,
    /// Set when a cell opens its list, so the next frame scrolls the list into view.
    reveal: bool,
    /// The page's scroll from before the list opened, which closing it goes back to.
    before_reveal: Option<Pixels>,
    /// The main area's painted width, which picks the layout.
    width: Rc<Cell<Pixels>>,
    loaded: bool,
    busy: Option<Busy>,
    /// Bumped by each reload, so a slower, older load never overwrites a newer one.
    load_generation: u64,
    previews: Entity<CrosshairPreviews>,
    created: Instant,
    timings: PageTimings,
    picker: Entity<CrosshairPicker>,
    assigner: Entity<WeaponAssigner>,
    /// The app's apply queue, whose status the page's line shows.
    sync: Entity<CrosshairSync>,
    /// The queue's finished count the page last reloaded for.
    sync_seen: usize,
    _sync: Subscription,
    /// The picker's search box and list scroll, held so their accessors need no `cx`.
    search: Entity<InputState>,
    picker_scroll: ScrollHandle,
    background: Entity<SelectState<MenuRows<LabelOption>>>,
    scroll: ScrollHandle,
    /// Whether files from the desktop are dragged over the page, to show the drop target.
    file_drop: FileDrop,
    /// Set while an assign that replaces more than one choice runs; its success offers Undo.
    undo: Option<Undoable>,
    /// Put back in TF2 asked for the apply in flight, so its end toasts.
    putting_back: bool,
    _tf2: Subscription,
    _library: Subscription,
    _previews: Subscription,
    _picker: Subscription,
    _assigner: Subscription,
    _assigner_class: Subscription,
}

impl EventEmitter<EditPainted> for CrosshairsPage {}
impl EventEmitter<CopyToMaker> for CrosshairsPage {}
impl EventEmitter<AddToProfile> for CrosshairsPage {}
impl EventEmitter<NavigateTo> for CrosshairsPage {}
impl EventEmitter<NewProfileWith> for CrosshairsPage {}

impl CrosshairsPage {
    /// The picker list's scroll handle; its offset is what the list drew.
    pub fn picker_scroll(&self) -> ScrollHandle {
        self.picker_scroll.clone()
    }

    /// The page root's scroll handle.
    pub fn page_scroll(&self) -> ScrollHandle {
        self.scroll.clone()
    }

    /// Needs the `Services` and `Tf2Global` globals; loads off the UI thread, reloads on TF2 state
    /// and library changes.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tf2 = cx.observe(&tf2_state(cx), |page, _, cx| page.reload(cx));
        let events = LibraryEvents::global(cx);
        let library = cx.subscribe(&events, |page, _, _: &LibraryChanged, cx| page.reload(cx));
        let previews = CrosshairPreviews::global(cx);
        // Rows draw whatever the cache holds, so each landed decode batch redraws them; the
        // first time the queue drains after the load marks the previews ready.
        let observe_previews = cx.observe(&previews, |page: &mut Self, previews, cx| {
            if page.timings.loaded.is_some() && previews.read(cx).pending() == 0 {
                page.mark_previews_ready();
            }
            cx.notify();
        });
        let picker = cx.new(|cx| CrosshairPicker::gallery(window, cx));
        // The composite preview and the weapon rows read the selection, so each picker notify
        // refreshes the mirror and redraws the page.
        let observe_picker = cx.observe(&picker, |page: &mut Self, picker, cx| {
            page.selected = picker.read(cx).selected().cloned();
            page.sync_assigner(cx);
            cx.notify();
        });
        // The assigner only asks; the page writes the table, and mirrors the shown class from
        // the assigner's change event so `class` needs no `cx`.
        let assigner = cx.new(|cx| {
            let mut assigner = WeaponAssigner::new(false, cx);
            assigner.set_bar(false, cx);
            assigner
        });
        let assign_requested = cx.subscribe_in(
            &assigner,
            window,
            |page: &mut Self, _, event: &AssignRequested, window, cx| match event.target {
                AssignTarget::Weapon(script) => page.assign(script, cx),
                AssignTarget::Bulk(slot) => {
                    let target = match slot {
                        Some(slot) => BoardTarget::Cell(event.class, slot),
                        None => BoardTarget::Class(event.class),
                    };
                    page.board_assign(target, None, window, cx)
                }
            },
        );
        let class_changed = cx
            .subscribe(&assigner, |page: &mut Self, _, event: &ClassChanged, _| {
                page.class = event.class
            });
        let (search, picker_scroll) = {
            let picker = picker.read(cx);
            (picker.search_input().clone(), picker.scroll())
        };
        // Read at render, so a background change needs no subscription.
        let backgrounds = LabelOption::keyed(
            ids::CROSSHAIRS_BACKGROUND,
            std::iter::once(PLAIN)
                .chain(BACKGROUNDS)
                .map(|value| (value, background_label(value))),
        );
        let background = cx.new(|cx| {
            SelectState::new(
                MenuRows::from(backgrounds),
                Some(IndexPath::default()),
                window,
                cx,
            )
        });
        // Each finished apply changes what is in the game, so the page reloads its scan.
        let sync = CrosshairSync::get_or_install(window.window_handle(), cx);
        let observe_sync = cx.observe(&sync, |page: &mut Self, sync, cx| {
            let finished = sync.read(cx).finished();
            if finished != page.sync_seen {
                page.sync_seen = finished;
                page.reload(cx);
            }
            if page.putting_back && !sync.read(cx).is_saving() {
                page.putting_back = false;
                page.announce_put_back(cx);
            }
            cx.notify();
        });
        let sync_seen = sync.read(cx).finished();
        let mut page = Self {
            win: window.window_handle(),
            assignments: Vec::new(),
            loadout: Loadout::default(),
            installed: None,
            selected: None,
            class: TfClass::Scout,
            focus: None,
            reveal: false,
            before_reveal: None,
            width: Rc::new(Cell::new(px(928.))),
            loaded: false,
            busy: None,
            load_generation: 0,
            previews,
            created: Instant::now(),
            timings: PageTimings::default(),
            picker,
            assigner,
            sync,
            sync_seen,
            _sync: observe_sync,
            search,
            picker_scroll,
            background,
            scroll: ScrollHandle::new(),
            file_drop: FileDrop::default(),
            undo: None,
            putting_back: false,
            _tf2: tf2,
            _library: library,
            _previews: observe_previews,
            _picker: observe_picker,
            _assigner: assign_requested,
            _assigner_class: class_changed,
        };
        page.reload(cx);
        page
    }

    /// True once a load has finished, whether it succeeded or toasted.
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// When the page first rendered, loaded and had every requested preview.
    pub fn timings(&self) -> PageTimings {
        self.timings
    }

    fn mark_previews_ready(&mut self) {
        if self.timings.previews_ready.is_none() {
            self.timings.previews_ready = Some(self.created.elapsed());
        }
    }

    /// The picker's search box.
    pub fn search_input(&self) -> &Entity<InputState> {
        &self.search
    }

    /// The crosshair picked in the list, if any.
    pub fn selected(&self) -> Option<&CrosshairRef> {
        self.selected.as_ref()
    }

    /// The class whose weapons the per-weapon list shows; Scout until a cell opens it.
    pub fn class(&self) -> TfClass {
        self.class
    }

    /// Opens the per-weapon list on `class`, keeping the open slot (Primary at first).
    pub fn set_class(&mut self, class: TfClass, cx: &mut Context<Self>) {
        let slot = self.focus.map_or(WeaponSlot::Primary, |(_, slot)| slot);
        self.open_details(class, slot, cx);
    }

    /// The board cell whose per-weapon list is open, if any.
    pub fn focus(&self) -> Option<(TfClass, WeaponSlot)> {
        self.focus
    }

    // Shows the weapons of one board cell below the board, for per-weapon picks and reset.
    fn open_details(&mut self, class: TfClass, slot: WeaponSlot, cx: &mut Context<Self>) {
        if self.focus.is_none() {
            self.before_reveal = Some(self.scroll.offset().y);
        }
        self.focus = Some((class, slot));
        self.reveal = true;
        self.class = class;
        self.assigner.update(cx, |assigner, cx| {
            assigner.set_class(class, cx);
            assigner.set_slot(Some(slot), cx);
        });
        cx.notify();
    }

    // Tells the assigner whether rows may assign and which button spins; called wherever the
    // selection or `busy` changes, or a missed call leaves the rows inert after a pick.
    fn sync_assigner(&self, cx: &mut Context<Self>) {
        let running = match self.busy {
            Some(Busy::Assign(script)) => Some(AssignTarget::Weapon(script)),
            _ => None,
        };
        let state = AssignerState {
            has_selection: self.selected.is_some(),
            busy: self.busy.is_some(),
            running,
        };
        self.assigner
            .update(cx, |assigner, cx| assigner.set_state(state, cx));
    }

    // Marks the action in flight (or none) and passes it on to the assigner.
    fn set_busy(&mut self, busy: Option<Busy>, cx: &mut Context<Self>) {
        self.busy = busy;
        self.sync_assigner(cx);
        cx.notify();
    }

    // Shows each assignment's name and preview on its weapon row.
    fn push_assigned(&self, cx: &mut Context<Self>) {
        let cells = self
            .assignments
            .iter()
            .map(|a| AssignedCell {
                script: a.weapon_script().to_owned(),
                label: self.assigned_name(a.crosshair(), cx),
                crosshair: Some(a.crosshair().clone()),
            })
            .collect();
        self.assigner
            .update(cx, |assigner, cx| assigner.set_assigned(cells, cx));
    }

    /// The composite preview's background picker, over `BACKGROUNDS`, starting on "2fort".
    pub fn background_select(&self) -> &Entity<SelectState<MenuRows<LabelOption>>> {
        &self.background
    }

    // Reads the library, the assignments and the tf/custom scan in the background, then asks
    // the preview cache for every library crosshair. Errors toast through the window handle.
    fn reload(&mut self, cx: &mut Context<Self>) {
        self.load_generation += 1;
        let generation = self.load_generation;
        let tf2 = tf2_state(cx).read(cx).install().cloned();
        let loading = run_blocking(cx, move |s| {
            let failed = |e: LibraryError| {
                describe_library(&e).into_op(tr!("messages.action.load_crosshairs"))
            };
            let library = s.library.list_crosshairs().map_err(failed)?;
            let assignments = s.library.assignments().map_err(failed)?;
            let installed = tf2
                .as_ref()
                .map(|t| s.library.installed_crosshairs(t))
                .transpose()
                .map_err(failed)?;
            let waiting = match &tf2 {
                Some(t) => s
                    .library
                    .crosshairs_not_in_game(t, &s.builtins)
                    .map_err(failed)?,
                None => Vec::new(),
            };
            Ok((library, assignments, installed, waiting))
        });
        let win = self.win;
        cx.spawn(async move |page, cx| {
            let loaded = loading.await;
            let current = page
                .update(cx, |page, cx| {
                    if page.load_generation != generation {
                        return false;
                    }
                    if let Ok((library, assignments, installed, waiting)) = &loaded {
                        page.assignments = assignments.clone();
                        page.loadout = Loadout::from_assignments(assignments, waiting);
                        page.installed = installed.clone();
                        // A crosshair gone from the library takes the selection with it, or
                        // the actions would keep offering it.
                        let gone = matches!(&page.selected, Some(CrosshairRef::Library(id))
                            if !library.iter().any(|c| c.id() == id));
                        let library: Rc<[CrosshairEntry]> = library.as_slice().into();
                        page.picker.update(cx, |picker, cx| {
                            picker.set_library(library, cx);
                            if gone {
                                picker.select(None, cx);
                            }
                        });
                        page.push_assigned(cx);
                        if page.timings.loaded.is_none() {
                            page.timings.loaded = Some(page.created.elapsed());
                            // Nothing left to decode means ready at the same instant as the load.
                            if page.previews.read(cx).pending() == 0 {
                                page.timings.previews_ready = page.timings.loaded;
                            }
                        }
                    }
                    page.loaded = true;
                    page.sync_assigner(cx);
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if let (true, Err(err)) = (current, loaded) {
                let _ =
                    cx.update(|cx| win.update(cx, |_, window, cx| toast_error(window, cx, &err)));
            }
        })
        .detach();
    }

    // Marks `busy`, runs `op` in `run_blocking`, toasts its outcome (if any) on success or
    // `toast_error` on failure through the window handle, then clears `busy` and reloads. A
    // changed assignment asks the apply queue to bring the game up to date.
    fn run(
        &mut self,
        busy: Busy,
        op: impl FnOnce(&Services) -> Result<Option<Outcome>, OpError> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.set_busy(Some(busy), cx);
        let running = run_blocking(cx, op);
        let win = self.win;
        cx.spawn(async move |page, cx| {
            let ok = announce(running, win, cx).await;
            if ok {
                cx.update(|cx| match busy {
                    Busy::Assign(_) | Busy::Board(_) | Busy::Reset(_) => {
                        CrosshairSync::request_global(cx)
                    }
                    Busy::Uninstall => {
                        if let Some(sync) = CrosshairSync::global(cx) {
                            sync.update(cx, |sync, cx| sync.mark_removed(cx));
                        }
                    }
                    Busy::Pick | Busy::Import | Busy::Export | Busy::Delete => {}
                });
            }
            // A removal changes no assignment, so no library event reloads the scan for it.
            let _ = page.update(cx, |page, cx| {
                page.set_busy(None, cx);
                if let Some(before) = page.undo.take().filter(|_| ok) {
                    page.offer_undo(before, cx);
                }
                if !ok || busy == Busy::Uninstall {
                    page.reload(cx)
                }
            });
        })
        .detach();
    }

    // Picks the image on the UI thread, then imports it in the background under the file's
    // stem as its name; core rejects anything but a PNG or VTF. A cancel clears `busy` silently.
    fn import(&mut self, cx: &mut Context<Self>) {
        let picking = cx
            .global::<Services>()
            .picker
            .pick(PickKind::CrosshairImage, cx);
        self.set_busy(Some(Busy::Pick), cx);
        cx.spawn(async move |page, cx| {
            let picked = picking.await;
            let _ = page.update(cx, |page, cx| match picked {
                Some(path) => page.import_paths(vec![path], cx),
                None => page.set_busy(None, cx),
            });
        })
        .detach();
    }

    // Imports `paths` in order under one `Busy::Import`, each with the toast Import gives, so a
    // bad file among good ones fails alone. Each import runs off the UI thread in turn.
    fn import_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.set_busy(Some(Busy::Import), cx);
        let win = self.win;
        cx.spawn(async move |page, cx| {
            let mut all_ok = true;
            for path in paths {
                let running = cx.update(|cx| run_blocking(cx, move |s| imported(s, &path)));
                all_ok &= announce(running, win, cx).await;
            }
            let _ = page.update(cx, |page, cx| {
                page.set_busy(None, cx);
                if !all_ok {
                    page.reload(cx)
                }
            });
        })
        .detach();
    }

    // Files dropped from the desktop import as Import would; while any action runs they are
    // turned away, as the page's other actions wait then.
    fn drop_files(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        self.file_drop.clear();
        cx.notify();
        if self.busy.is_some() {
            let wait = tr!("messages.local.busy_import");
            return toast(window, cx, ToastKind::Info, wait, "");
        }
        self.import_paths(paths.paths().to_vec(), cx);
    }

    // Tracks whether a desktop file drag is over the page; it lapses once the drag ends.
    fn file_drag(&mut self, ev: &DragMoveEvent<ExternalPaths>, cx: &mut Context<Self>) {
        if self.file_drop.track(ev) {
            cx.notify();
        }
    }

    // Asks where to save, suggesting the crosshair's name, then writes the pixels Copy would
    // read as a PNG in the background. A cancel clears `busy` silently. The dialog only vetted
    // the name it was given, so a ".png" added here never replaces a file already there.
    fn export_png(&mut self, cx: &mut Context<Self>) {
        let Some(crosshair) = self.selected.clone() else {
            return;
        };
        let name = self
            .name_of(&crosshair, cx)
            .unwrap_or_else(|| "crosshair".into());
        let picking = cx.global::<Services>().picker.save_to(
            PickKind::ExportPng,
            &file_name_for(&name, "png"),
            cx,
        );
        self.set_busy(Some(Busy::Export), cx);
        cx.spawn(async move |page, cx| {
            let picked = picking.await;
            let _ = page.update(cx, |page, cx| match picked {
                Some(path) => page.run(
                    Busy::Export,
                    move |s| {
                        let target = with_extension(path.clone(), "png");
                        if target != path && target.exists() {
                            let name = target.file_name().unwrap_or_default().to_string_lossy();
                            return Ok(Some((
                                ToastKind::Warning,
                                tr!("crosshairs_page.toast.file_exists", name = name),
                                SharedString::default(),
                            )));
                        }
                        let drawing = s
                            .library
                            .crosshair_drawing(&crosshair, &s.builtins)
                            .map_err(|e| describe_library(&e).into_op(export_failed()))?;
                        write_png(&target, &drawing)
                            .map_err(|e| describe_png_write(&e).into_op(export_failed()))?;
                        Ok(Some((
                            ToastKind::Success,
                            tr!("crosshairs_page.toast.exported"),
                            SharedString::default(),
                        )))
                    },
                    cx,
                ),
                None => page.set_busy(None, cx),
            });
        })
        .detach();
    }

    // Removes the managed folder; the assignments stay, as v5.
    fn uninstall(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tf2 = match require_tf2(cx) {
            Ok(tf2) => tf2,
            Err(err) => return toast_error(window, cx, &err),
        };
        self.run(
            Busy::Uninstall,
            move |s| {
                s.library.remove_crosshairs(&tf2).map_err(|e| {
                    describe_tf2_install(&e).into_op(tr!("messages.action.uninstall_crosshairs"))
                })?;
                let entry = NewLogEntry::new(
                    LogLevel::Info,
                    "crosshair",
                    "uninstall",
                    tr!("crosshairs_page.activity.uninstalled"),
                );
                activity::write(s, &entry);
                let done = tr!("crosshairs_page.toast.uninstalled");
                Ok(Some((ToastKind::Success, done, SharedString::default())))
            },
            cx,
        );
    }

    // Installs the board as it stands, through the apply queue every change uses.
    fn put_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(err) = require_tf2(cx) {
            return toast_error(window, cx, &err);
        }
        self.putting_back = true;
        self.sync.update(cx, |sync, cx| sync.request(cx));
        cx.notify();
    }

    // Toasts how Put back in TF2 ended; the queue has already toasted a failure.
    fn announce_put_back(&self, cx: &mut Context<Self>) {
        let (kind, detail) = match self.sync.read(cx).status() {
            SyncStatus::InGame => (ToastKind::Success, SharedString::default()),
            SyncStatus::InGameWhileRunning => (
                ToastKind::Success,
                tr!("crosshairs_page.sync.while_running"),
            ),
            SyncStatus::Skipped(skipped) => (ToastKind::Warning, skipped.clone().into()),
            SyncStatus::Idle
            | SyncStatus::Saving
            | SyncStatus::WaitingForTf2
            | SyncStatus::Removed
            | SyncStatus::Failed => return,
        };
        let title = tr!("crosshairs_page.toast.put_back");
        let _ = self
            .win
            .update(cx, |_, window, cx| toast(window, cx, kind, title, detail));
    }

    // Whether Put back in TF2 takes Remove's place: the board has choices, none of them is in
    // the game, and no save is already on its way.
    fn offers_put_back(&self, status: &SyncStatus, in_tf2: bool) -> bool {
        let out = match status {
            SyncStatus::Removed | SyncStatus::Failed => true,
            // A removal from an earlier session reads as choices that wait.
            SyncStatus::Idle => self.loadout.waiting_count() > 0,
            SyncStatus::Saving
            | SyncStatus::InGame
            | SyncStatus::InGameWhileRunning
            | SyncStatus::Skipped(_)
            | SyncStatus::WaitingForTf2 => false,
        };
        self.putting_back || (out && !in_tf2 && !self.assignments.is_empty())
    }

    // Asks first, naming what the crosshair is used by; only a confirmed answer deletes. Game
    // files go before the row, so a failed write keeps the crosshair and the delete can be
    // retried. Without a TF2 install there are no reachable files to change.
    fn delete(&mut self, id: CrosshairId, window: &mut Window, cx: &mut Context<Self>) {
        let crosshair = CrosshairRef::Library(id.clone());
        let name = self.assigned_name(&crosshair, cx);
        let weapons = self
            .assignments
            .iter()
            .filter(|a| *a.crosshair() == crosshair)
            .count();
        let installed = self.installed.as_ref().is_some_and(|i| i.is_in_game(&id));
        let answer = confirm(
            Confirm::delete_crosshair(&name, weapons, installed),
            window,
            cx,
        );
        cx.spawn(async move |page, cx| {
            if !answer.recv().await.unwrap_or(false) {
                return;
            }
            let _ = page.update(cx, |page, cx| {
                let tf2 = tf2_state(cx).read(cx).install().cloned();
                page.run(
                    Busy::Delete,
                    move |s| {
                        fn failed() -> SharedString {
                            tr!("messages.action.delete_crosshair")
                        }
                        if let Some(tf2) = tf2 {
                            s.library
                                .uninstall_crosshair(&id, &tf2)
                                .map_err(|e| describe_tf2_install(&e).into_op(failed()))?;
                        }
                        s.library
                            .delete_crosshair(&id)
                            .map_err(|e| describe_library(&e).into_op(failed()))?;
                        let message = tr!("crosshairs_page.activity.deleted", name = name);
                        let entry =
                            NewLogEntry::new(LogLevel::Info, "crosshair", "delete", message);
                        activity::write(s, &entry);
                        let deleted = tr!("crosshairs_page.toast.deleted", name = name);
                        Ok(Some((ToastKind::Success, deleted, SharedString::default())))
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    // Assigns the selection to one weapon; the row is inert without a selection or while busy.
    fn assign(&mut self, script: &'static str, cx: &mut Context<Self>) {
        let Some(crosshair) = self.selected.clone() else {
            return;
        };
        self.run(
            Busy::Assign(script),
            move |s| {
                s.library.assign(script, &crosshair).map_err(|e| {
                    describe_library(&e).into_op(tr!("messages.action.assign_crosshair"))
                })?;
                Ok(None)
            },
            cx,
        );
    }

    // Assigns `crosshair`, or the selection, to every weapon `target` covers in one job that
    // changes every weapon or none. Without either it asks for a pick; while busy it waits.
    fn board_assign(
        &mut self,
        target: BoardTarget,
        crosshair: Option<CrosshairRef>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        let Some(crosshair) = crosshair.or_else(|| self.selected.clone()) else {
            let none = tr!("crosshairs_page.toast.pick_first");
            return toast(window, cx, ToastKind::Error, none, SharedString::default());
        };
        let scripts = target.scripts();
        // A header or a Mixed cell replaces several choices at once, so it snapshots for an
        // Undo; a cell with one crosshair or none is easy to redo by hand.
        let undoable = match target {
            BoardTarget::Cell(class, slot) => self.loadout.cell(class, slot) == CellState::Mixed,
            BoardTarget::Class(_) | BoardTarget::Slot(_) | BoardTarget::Everything => true,
        };
        self.undo = undoable.then(|| {
            let title = assigned_title(target, self.assigned_name(&crosshair, cx));
            (target, self.assignments.clone(), title)
        });
        self.run(
            Busy::Board(target),
            move |s| {
                s.library.assign_many(&scripts, &crosshair).map_err(|e| {
                    describe_library(&e).into_op(tr!("messages.action.assign_crosshairs"))
                })?;
                Ok(None)
            },
            cx,
        );
    }

    // Takes every weapon `target` covers back to the game's own crosshair.
    fn reset(&mut self, target: BoardTarget, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let scripts = target.scripts();
        self.run(
            Busy::Reset(target),
            move |s| {
                s.library.unassign_many(&scripts).map_err(|e| {
                    describe_library(&e).into_op(tr!("messages.action.reset_crosshairs"))
                })?;
                Ok(None)
            },
            cx,
        );
    }

    // Toasts `title` with an Undo that takes `target` back to how `before` had it.
    fn offer_undo(&self, (target, before, title): Undoable, cx: &mut Context<Self>) {
        let page = cx.entity().downgrade();
        let action = ToastAction {
            id: ids::CROSSHAIRS_UNDO,
            label: tr!("crosshairs_page.button.undo"),
            on_click: Rc::new(move |_, cx| {
                let before = before.clone();
                let _ = page.update(cx, |page, cx| page.restore(target, before, cx));
            }),
        };
        let _ = self.win.update(cx, |_, window, cx| {
            toast_with_action(
                window,
                cx,
                ToastKind::Success,
                title,
                SharedString::default(),
                action,
            )
        });
    }

    // Puts the weapons `target` covers back to `before`: the ones it left empty are cleared and
    // the rest get their old crosshair again, one batch per crosshair. Other weapons keep any
    // later change. While busy it does nothing.
    fn restore(&mut self, target: BoardTarget, before: Vec<Assignment>, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.run(
            Busy::Board(target),
            move |s| {
                let covered = target.scripts();
                let failed =
                    |e| describe_library(&e).into_op(tr!("messages.action.assign_crosshairs"));
                let mut groups: Vec<(&CrosshairRef, Vec<&str>)> = Vec::new();
                for a in before
                    .iter()
                    .filter(|a| covered.contains(&a.weapon_script()))
                {
                    match groups.iter_mut().find(|(c, _)| *c == a.crosshair()) {
                        Some((_, scripts)) => scripts.push(a.weapon_script()),
                        None => groups.push((a.crosshair(), vec![a.weapon_script()])),
                    }
                }
                let empty: Vec<&str> = covered
                    .iter()
                    .copied()
                    .filter(|script| !before.iter().any(|a| a.weapon_script() == *script))
                    .collect();
                s.library.unassign_many(&empty).map_err(failed)?;
                for (crosshair, scripts) in &groups {
                    s.library.assign_many(scripts, crosshair).map_err(failed)?;
                }
                Ok(None)
            },
            cx,
        );
    }

    // Asks first, naming how many weapons change, then takes every weapon back to the
    // game's own crosshair.
    fn reset_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = confirm(
            Confirm::reset_crosshairs(self.assignments.len()),
            window,
            cx,
        );
        cx.spawn(async move |page, cx| {
            if answer.recv().await.unwrap_or(false) {
                let _ = page.update(cx, |page, cx| page.reset(BoardTarget::Everything, cx));
            }
        })
        .detach();
    }

    // An assignment's label: the crosshair's name, or its raw builtin name or library id when
    // it is not in the catalog or the library.
    fn assigned_name(&self, crosshair: &CrosshairRef, cx: &App) -> String {
        self.name_of(crosshair, cx)
            .unwrap_or_else(|| match crosshair {
                CrosshairRef::Builtin(name) => name.clone(),
                CrosshairRef::Library(id) => id.to_string(),
                _ => String::new(),
            })
    }

    // The large preview: the backdrop filling the box (plain dark, or a map), the selected
    // crosshair centred over it at the size the game draws it, or a muted "No crosshair".
    fn preview(&self, background: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (border, muted_fg) = (theme.border, theme.muted_foreground);
        let selection = self
            .selected
            .as_ref()
            .and_then(|selected| Some((selected, self.name_of(selected, cx)?)));
        let (label, centre) = match selection {
            Some((selected, name)) => {
                let preview = self.previews.read(cx).preview(selected, cx);
                let centre = preview_image(preview, IN_GAME_SIZE).map(|image| {
                    div()
                        .id(ids::CROSSHAIRS_PREVIEW_CROSSHAIR)
                        .test_support()
                        .child(image)
                        .into_any_element()
                });
                (
                    tr!(
                        "crosshairs_page.preview.on",
                        name = name,
                        background = background_label(background)
                    ),
                    centre,
                )
            }
            None => {
                let label = tr!("crosshairs_page.preview.none");
                let none = div().text_xs().text_color(muted_fg).child(label.clone());
                (label, Some(none.into_any_element()))
            }
        };
        let backdrop = (background != PLAIN).then(|| {
            let path = cx.global::<Services>().assets.background(background);
            img(path)
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ObjectFit::Cover)
        });
        div()
            .id(ids::CROSSHAIRS_PREVIEW)
            .aria_label(label)
            .test_support()
            .relative()
            .flex_none()
            .size(PREVIEW_SIZE)
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(rgb(PLAIN_COLOUR))
            .overflow_hidden()
            .children(backdrop)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(centre),
            )
    }

    // The display name of `crosshair`, as the picker knows it.
    fn name_of(&self, crosshair: &CrosshairRef, cx: &App) -> Option<String> {
        self.picker.read(cx).name_of(crosshair)
    }

    // The quiet line over the page: where the last change stands in TF2, Reset all for the
    // board, and a ghost button that takes every crosshair out of the game while keeping the
    // board; it rests disabled while the managed folder is already gone.
    fn status_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let has_tf2 = tf2_state(cx).read(cx).install().is_some();
        let in_tf2 = self.installed.as_ref().is_some_and(|i| i.folder_exists());
        let sync = self.sync.read(cx);
        let (status, saving) = (sync.status().clone(), sync.is_saving());
        let line = status.line(
            !self.assignments.is_empty(),
            self.loadout.waiting_count(),
            in_tf2,
        );
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let icon = status.icon(self.loadout.waiting_count());
        let removing = self.busy == Some(Busy::Uninstall);
        let resetting = self.busy == Some(Busy::Reset(BoardTarget::Everything));
        let putting_back = self.putting_back;
        let in_game_button = if self.offers_put_back(&status, in_tf2) {
            Button::new(ids::CROSSHAIRS_PUT_BACK)
                .outline()
                .small()
                .icon(IconName::Plug)
                .label(if putting_back {
                    tr!("crosshairs_page.button.putting_back")
                } else {
                    tr!("crosshairs_page.button.put_back")
                })
                .loading(putting_back)
                .disabled((self.busy.is_some() || saving) && !putting_back)
                .on_click(cx.listener(|page, _, window, cx| page.put_back(window, cx)))
        } else {
            Button::new(ids::CROSSHAIRS_UNINSTALL)
                .ghost()
                .small()
                .icon(IconName::Unplug)
                .label(if removing {
                    tr!("crosshairs_page.button.removing")
                } else {
                    tr!("crosshairs_page.button.remove")
                })
                .loading(removing)
                .disabled((self.busy.is_some() || saving || !in_tf2) && !removing)
                .on_click(cx.listener(|page, _, window, cx| page.uninstall(window, cx)))
        };
        let line = h_flex()
            .flex_1()
            .min_w(STATUS_TEXT_MIN)
            .gap_2()
            .child(
                Icon::new(icon)
                    .flex_none()
                    .with_size(Size::Size(px(14.)))
                    .text_color(muted),
            )
            .child(labelled(
                div().flex_1().min_w_0().text_sm().text_color(muted),
                ids::CROSSHAIRS_WAITING,
                line,
            ));
        let buttons = h_flex()
            .flex_wrap()
            .max_w_full()
            .ml_auto()
            .gap_2()
            .child(
                Button::new(ids::CROSSHAIRS_BOARD_RESET_ALL)
                    .ghost()
                    .small()
                    .icon(IconName::RotateCcw)
                    .label(tr!("crosshairs_page.button.reset_all"))
                    .loading(resetting)
                    .disabled((self.busy.is_some() || self.assignments.is_empty()) && !resetting)
                    .on_click(cx.listener(|page, _, window, cx| page.reset_all(window, cx))),
            )
            .child(needs_tf2(in_game_button, has_tf2));
        // The page is a scrolling column that shrinks its rows, so this one holds its height.
        h_flex()
            .id(ids::CROSSHAIRS_STATUS)
            .test_support()
            .flex_none()
            .flex_wrap()
            .gap_2()
            .min_h(px(32.))
            .child(line)
            .child(buttons)
            .into_any_element()
    }

    // The gallery column: a hint and Import over the picker's tile grid.
    fn gallery(&self, height: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let importing = self.busy == Some(Busy::Import);
        let muted = cx.theme().muted_foreground;
        v_flex()
            .gap_2()
            .h(height)
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(muted)
                            .child(tr!("crosshairs_page.gallery_hint")),
                    )
                    .child(
                        Button::new(ids::CROSSHAIRS_IMPORT)
                            .outline()
                            .small()
                            .icon(IconName::Upload)
                            .label(if importing {
                                tr!("crosshairs_page.button.importing")
                            } else {
                                tr!("crosshairs_page.button.import")
                            })
                            .loading(importing)
                            .disabled(self.busy.is_some() && !importing)
                            .on_click(cx.listener(|page, _, _, cx| page.import(cx))),
                    ),
            )
            .child(div().flex_1().min_h_0().child(self.picker.clone()))
            .into_any_element()
    }

    // The selected crosshair: the large preview, its name and how many weapons use it, the
    // backdrop picker, and what can be done with it. Edit shows only for one drawn in the
    // maker; Delete only for a library one, since the bundled crosshairs ship with the app.
    fn selection_panel(&self, background: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let painted = self.selected.as_ref().and_then(|selected| {
            let CrosshairRef::Library(id) = selected else {
                return None;
            };
            let format = self.picker.read(cx).format_of(selected);
            (format == Some(CrosshairFormat::Painted)).then(|| id.clone())
        });
        let edit = painted.map(|id| {
            Button::new(ids::CROSSHAIRS_EDIT)
                .outline()
                .small()
                .px(SM_ICON_PX)
                .icon(IconName::Pencil)
                .label(tr!("crosshairs_page.button.edit"))
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(EditPainted(id.clone()))))
        });
        let deleting = self.busy == Some(Busy::Delete);
        let delete = self.selected.as_ref().and_then(|selected| {
            let CrosshairRef::Library(id) = selected else {
                return None;
            };
            let id = id.clone();
            Some(
                Button::new(ids::CROSSHAIRS_DELETE)
                    .danger()
                    .outline()
                    .small()
                    .px(SM_ICON_PX)
                    .icon(IconName::Trash)
                    .label(if deleting {
                        tr!("crosshairs_page.button.deleting")
                    } else {
                        tr!("crosshairs_page.button.delete")
                    })
                    .loading(deleting)
                    .disabled(self.busy.is_some() && !deleting)
                    .on_click(
                        cx.listener(move |page, _, window, cx| page.delete(id.clone(), window, cx)),
                    ),
            )
        });
        let copy = self.selected.clone().map(|selected| {
            Button::new(ids::CROSSHAIRS_COPY_TO_MAKER)
                .outline()
                .small()
                .px(SM_ICON_PX)
                .icon(IconName::Copy)
                .label(tr!("crosshairs_page.button.copy_to_maker"))
                .disabled(self.busy.is_some())
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(CopyToMaker(selected.clone()))))
        });
        // A pick saves nothing here: the profile's editor opens with this crosshair picked, so
        // the player chooses its weapons there.
        let add = self.selected.clone().map(|selected| {
            let page = cx.entity().downgrade();
            let on_new: OnNew = {
                let (page, seed) = (page.clone(), NewProfileSeed::Crosshair(selected.clone()));
                Rc::new(move |_: &mut Window, cx: &mut App| {
                    let _ = page.update(cx, |_, cx| cx.emit(NewProfileWith(seed.clone())));
                })
            };
            let on_pick = Rc::new(move |id: ProfileId, _: &mut Window, cx: &mut App| {
                let crosshair = selected.clone();
                let _ = page.update(cx, |_, cx| cx.emit(AddToProfile(id, crosshair)));
            });
            Button::new(ids::CROSSHAIRS_ADD_TO_PROFILE)
                .outline()
                .small()
                .px(SM_ICON_PX)
                .icon(IconName::LayersPlus)
                .label(tr!("crosshairs_page.button.add_to_profile"))
                .disabled(self.busy.is_some())
                .dropdown_menu(profile_menu(vec![Section {
                    heading: None,
                    item_id: ids::crosshair_profile_pick,
                    on_pick,
                    new_profile: Some((ids::profile_menu_new("crosshair"), on_new)),
                }]))
        });
        let exporting = self.busy == Some(Busy::Export);
        let export = self.selected.is_some().then(|| {
            Button::new(ids::CROSSHAIRS_EXPORT_PNG)
                .outline()
                .small()
                .px(SM_ICON_PX)
                .icon(IconName::ImageDown)
                .label(if exporting {
                    tr!("crosshairs_page.button.exporting")
                } else {
                    tr!("crosshairs_page.button.export")
                })
                .loading(exporting)
                .disabled(self.busy.is_some() && !exporting)
                .on_click(cx.listener(|page, _, _, cx| page.export_png(cx)))
        });
        let muted = cx.theme().muted_foreground;
        let (title, detail) = match &self.selected {
            Some(selected) => {
                let used = self
                    .assignments
                    .iter()
                    .filter(|a| a.crosshair() == selected)
                    .count();
                (self.assigned_name(selected, cx), weapons_detail(used))
            }
            None => (
                tr!("crosshairs_page.selection.none").to_string(),
                tr!("crosshairs_page.selection.hint").to_string(),
            ),
        };
        h_flex()
            .items_start()
            .gap_4()
            .child(self.preview(background, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .child(labelled(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate(),
                        ids::CROSSHAIRS_SELECTED_NAME,
                        title,
                    ))
                    .child(div().text_xs().text_color(muted).child(detail))
                    .child(
                        div()
                            .id(ids::CROSSHAIRS_BACKGROUND)
                            .aria_label(background_label(background))
                            .test_support()
                            .w(px(180.))
                            .child(Select::new(&self.background).small()),
                    )
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap_2()
                            .children(copy)
                            .children(add)
                            .children(export)
                            .children(edit)
                            .children(delete),
                    ),
            )
            .into_any_element()
    }

    // The page's busy action as the board sees it: board jobs spin their target, and
    // anything else in flight holds every board control.
    fn board_busy(&self) -> BoardBusy {
        match self.busy {
            None => BoardBusy::Idle,
            Some(Busy::Board(target)) => BoardBusy::Assigning(target),
            Some(Busy::Reset(target)) => BoardBusy::Resetting(target),
            Some(_) => BoardBusy::Other,
        }
    }

    // Acts on the board's clicks: assigns, opens a cell's weapons, resets or closes them.
    fn on_board(&mut self, event: BoardEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            BoardEvent::Assign(target) => self.board_assign(target, None, window, cx),
            BoardEvent::Drop(target, crosshair) => {
                self.board_assign(target, Some(crosshair), window, cx)
            }
            BoardEvent::Open(class, slot) => self.open_details(class, slot, cx),
            BoardEvent::Reset(target) => self.reset(target, cx),
            BoardEvent::Close => {
                self.focus = None;
                // Back up to where the page was before the list scrolled into view, never
                // further down, so the status bar and gallery come back.
                if let Some(y) = self.before_reveal.take()
                    && self.scroll.offset().y < y
                {
                    self.scroll.set_offset(point(self.scroll.offset().x, y));
                }
                cx.notify();
            }
        }
    }
}

/// Imports the PNG or VTF at `path` into the library under the file's stem and logs it, as
/// the Crosshairs page's Import does; core rejects any other file.
pub(crate) fn import_job(s: &Services, path: &Path) -> Result<CrosshairEntry, OpError> {
    let name = path
        .file_stem()
        .map_or_else(|| "crosshair".into(), |stem| stem.to_string_lossy());
    let crosshair = s
        .library
        .import_crosshair(path, &name, Provenance::Local)
        .map_err(|e| {
            describe_crosshair_import(&e).into_op(tr!("messages.action.import_crosshair"))
        })?;
    // The source path is developer detail, so it goes to tracing only.
    tracing::info!(source = %path.display(), "imported a crosshair");
    let entry = NewLogEntry::new(
        LogLevel::Info,
        "crosshair",
        "import",
        tr!("crosshairs_page.activity.imported", name = crosshair.name()),
    );
    activity::write(s, &entry);
    Ok(crosshair)
}

// Imports the image at `path` as Import does and words its success toast.
fn imported(s: &Services, path: &Path) -> Result<Option<Outcome>, OpError> {
    let added = added_message(&import_job(s, path)?);
    let title = tr!("crosshairs_page.toast.imported");
    Ok(Some((ToastKind::Success, title, added.into())))
}

// Toasts a finished job's outcome, if any, or its error through the window handle and, on
// success, announces the library change. True when the job succeeded.
async fn announce(
    running: Task<Result<Option<Outcome>, OpError>>,
    win: AnyWindowHandle,
    cx: &mut AsyncApp,
) -> bool {
    let done = running.await;
    let ok = done.is_ok();
    cx.update(|cx| {
        let _ = win.update(cx, |_, window, cx| match done {
            Ok(Some((kind, title, description))) => toast(window, cx, kind, title, description),
            Ok(None) => {}
            Err(err) => toast_error(window, cx, &err),
        });
        // Outside the page, so a success is announced even when the page is gone; a surviving
        // page reloads through its own LibraryChanged subscription.
        if ok {
            LibraryEvents::changed(cx);
        }
    });
    ok
}

/// The toast line for a crosshair just added to the library, naming the numbered name it
/// took when another library crosshair already had the one it wanted.
pub(crate) fn added_message(crosshair: &CrosshairEntry) -> String {
    match crosshair.wanted_name() {
        Some(_) => tr!("crosshairs_page.toast.added_as", name = crosshair.name()).to_string(),
        None => tr!("crosshairs_page.toast.added", name = crosshair.name()).to_string(),
    }
}

/// The apply toast's line naming each skipped assignment and why, or `None` when none was.
pub(crate) fn skipped_description(report: &ApplyReport) -> Option<String> {
    let skipped = report.skipped();
    if skipped.is_empty() {
        return None;
    }
    let lines: Vec<String> = skipped
        .iter()
        .map(|skip| {
            let name = skip.reference().to_string();
            let reason = match skip.reason() {
                SkipReason::UnknownBuiltin => {
                    tr!("crosshairs_page.skip.unknown_builtin", name = name)
                }
                SkipReason::MissingLibraryCrosshair => {
                    tr!("crosshairs_page.skip.missing", name = name)
                }
                SkipReason::InvalidWeaponScript => {
                    tr!("crosshairs_page.skip.invalid_script", name = name)
                }
                SkipReason::NoStockScript => {
                    tr!("crosshairs_page.skip.no_stock_script", name = name)
                }
                _ => tr!("crosshairs_page.skip.unknown", name = name),
            };
            format!("{} ({reason})", skip.weapon_script())
        })
        .collect();
    Some(
        tr!(
            "crosshairs_page.skip.line",
            count = skipped.len(),
            list = crate::i18n::separated(&lines)
        )
        .to_string(),
    )
}

// v5's compact yellow-500 box: the icon beside a column of the title and one line per
// tf/custom folder whose weapon scripts may override ours.
fn conflict_box(folders: &[String], cx: &App) -> Option<AnyElement> {
    if folders.is_empty() {
        return None;
    }
    let yellow: Hsla = rgb(YELLOW_500).into();
    let muted = cx.theme().muted_foreground;
    let lines = folders.iter().map(|folder| {
        let rest = tr!("crosshairs_page.conflict.line", folder = folder);
        h_flex()
            .id(ids::crosshair_conflict(folder))
            .aria_label(format!("{folder}{rest}"))
            .test_support()
            .text_sm()
            .text_color(muted)
            .child(div().font_weight(FontWeight::MEDIUM).child(folder.clone()))
            .child(rest)
    });
    Some(
        v_flex()
            .id(ids::CROSSHAIRS_CONFLICTS)
            .role(Role::Alert)
            .aria_label(tr!("crosshairs_page.conflict.title"))
            .test_support()
            .flex_row()
            .items_start()
            .gap_2()
            .p_3()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(yellow.opacity(0.5))
            .bg(yellow.opacity(0.05))
            .text_sm()
            .child(
                Icon::new(IconName::TriangleAlert)
                    .with_size(Size::Size(px(16.)))
                    .text_color(yellow)
                    .mt(px(2.)),
            )
            .child(
                v_flex()
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(yellow)
                            .child(tr!("crosshairs_page.conflict.title")),
                    )
                    .child(v_flex().mt_1().gap(px(2.)).children(lines)),
            )
            .into_any_element(),
    )
}

// The backdrop's shown name: the plain one is translated, a map keeps its asset name.
fn background_label(value: &'static str) -> SharedString {
    if value == PLAIN {
        tr!("crosshairs_page.background.dark")
    } else {
        value.into()
    }
}

// The line under the board that says what a cell's dashed mark means.
fn board_legend(cx: &App) -> AnyElement {
    let text = tr!("crosshairs_page.board.legend_not_in_tf2");
    h_flex()
        .id(ids::CROSSHAIRS_BOARD_LEGEND)
        .aria_label(text.clone())
        .test_support()
        .gap_1()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(Icon::new(IconName::CircleDashed).with_size(Size::Size(px(12.))))
        .child(text)
        .into_any_element()
}

impl Render for CrosshairsPage {
    // The bar, then the gallery beside (or over) the preview and the board, then the open
    // cell's weapons; the whole page scrolls when the window is short.
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.timings
            .first_render
            .get_or_insert_with(|| self.created.elapsed());
        let background = self
            .background
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(PLAIN);
        let conflicts = self
            .installed
            .as_ref()
            .and_then(|installed| conflict_box(installed.conflicts(), cx));
        let missing = matches!(tf2_state(cx).read(cx), Tf2State::Missing { .. });
        let warning = missing.then(|| {
            no_tf2_notice(
                ids::CROSSHAIRS_NO_TF2,
                ids::CROSSHAIRS_NO_TF2_SETTINGS,
                tr!("crosshairs_page.no_tf2"),
                cx,
            )
        });

        // The main area's width picks the layout; a change asks for another frame, since a
        // refresh requested while drawing is dropped.
        let measured = Rc::clone(&self.width);
        let watch = canvas(
            move |bounds, window, _| {
                if measured.get() != bounds.size.width {
                    measured.set(bounds.size.width);
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let width = self.width.get();
        let side_by_side = width >= SIDE_BY_SIDE;
        let gallery_width = if width >= WIDE_GALLERY {
            px(408.)
        } else {
            px(312.)
        };
        let board_width = if side_by_side {
            width - gallery_width - px(24.)
        } else {
            width
        };
        let page = cx.entity().downgrade();
        let on: OnBoard = Rc::new(move |event, window, cx| {
            let _ = page.update(cx, |page, cx| page.on_board(event, window, cx));
        });
        let (board, details) = {
            let app: &App = cx;
            let turned = board_width < BOARD_COLUMNS;
            let name_of = |crosshair: &CrosshairRef| self.assigned_name(crosshair, app);
            let board = LoadoutBoard {
                loadout: &self.loadout,
                scope: IdScope::PAGE,
                turned,
                // Players' own short names keep narrow class columns readable; elsewhere the
                // compact names fit the header without changing English.
                short_names: !turned && self.width.get() < px(1100.),
                selected: self.selected.as_ref(),
                focus: self.focus,
                busy: self.board_busy(),
                previews: &self.previews,
                name_of: &name_of,
            };
            let assigner = self.assigner.clone().into_any_element();
            (
                board.board(Rc::clone(&on), app),
                board.details(assigner, on, app),
            )
        };
        // The board's dashed mark is explained once, under the board, while any cell wears it.
        let marked = TfClass::ALL.iter().any(|&class| {
            SLOTS
                .iter()
                .any(|&slot| self.loadout.cell_not_in_game(class, slot))
        });
        let board = v_flex()
            .gap_2()
            .child(board)
            .children(marked.then(|| board_legend(cx)))
            .into_any_element();
        let selection = self.selection_panel(background, cx);
        let main = if side_by_side {
            h_flex()
                .items_start()
                .gap_6()
                .child(
                    div()
                        .flex_none()
                        .w(gallery_width)
                        .child(self.gallery(px(560.), cx)),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_4()
                        .child(selection)
                        .child(board),
                )
                .into_any_element()
        } else {
            v_flex()
                .gap_4()
                .child(self.gallery(px(320.), cx))
                .child(selection)
                .child(board)
                .into_any_element()
        };
        // The list sits last, after the warning, bar, conflicts and main area that are present.
        if details.is_some() && std::mem::take(&mut self.reveal) {
            let ix = usize::from(warning.is_some()) + usize::from(conflicts.is_some()) + 2;
            self.scroll.scroll_to_item(ix);
        }
        let content = v_flex()
            .id(ids::page(Page::Crosshairs))
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p(CONTENT_PADDING)
            // A playing sound floats its player over the bottom right, so the last panel can
            // scroll clear of it, as the card grids do.
            .pb(PLAYER_CLEARANCE)
            .gap_4()
            .children(warning)
            .child(self.status_bar(cx))
            .children(conflicts)
            .child(div().relative().w_full().child(watch).child(main))
            .children(details);
        self.file_drop.settle(cx);
        let target = (self.file_drop.over()).then(|| {
            FileDrop::overlay(
                ids::CROSSHAIRS_DROP_TARGET,
                tr!("crosshairs_page.drop_hint"),
                cx,
            )
        });
        // The overlay sits beside the scroll area, so it covers the viewport however far it scrolled.
        div()
            .relative()
            .size_full()
            .on_drag_move(cx.listener(|page, ev, _, cx| page.file_drag(ev, cx)))
            .on_drop(cx.listener(|page, paths, window, cx| page.drop_files(paths, window, cx)))
            .child(
                scroll_area(ids::page_scrollbar(Page::Crosshairs), &self.scroll, content)
                    .size_full(),
            )
            .children(target)
    }
}

/// The detail line under the picked crosshair: how many weapons it is on.
pub fn weapons_detail(used: usize) -> String {
    match used {
        0 => tr!("crosshairs_page.no_weapon").to_string(),
        n => plural(
            "crosshairs_page.on_weapons",
            u64::try_from(n).unwrap_or(u64::MAX),
        )
        .to_string(),
    }
}
