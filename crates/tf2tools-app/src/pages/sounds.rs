//! v5's Sounds page: the hitsound and killsound slots, conflicts, the sound library and the
//! floating sound player.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::base::ObservedElement;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, AsyncApp, ClickEvent, Context, Div,
    DragMoveEvent, ElementId, Entity, EventEmitter, ExternalPaths, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, Role, ScrollHandle,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    TestSupportExt as _, WeakEntity, Window, canvas, div, px, rems, rgb, transparent_black,
};

use tf2tools_core::{
    DraftItem, InstalledSounds, LibraryError, LogLevel, NewLogEntry, ProfileDraft, ProfileError,
    ProfileId, Provenance, SoundEntry, SoundFormat, SoundId, SoundKind, Tf2Install,
};

use super::common::{
    SM_ICON_PX, YELLOW_500, badge_of, card_frame, library_empty_state, needs_tf2, no_tf2_notice,
    trash_icon,
};
use crate::activity;
use crate::audio::player::{
    NowPlaying, PLAYER_CLEARANCE, PLAYING_TOP, PlayState, Player, sound_player,
};
use crate::i18n::{names, tr};
use crate::ids;
use crate::library_events::{LibraryChanged, LibraryEvents};
use crate::local_messages::{
    describe_import, describe_library, describe_profile, describe_tf2_install,
};
use crate::pages::profiles::model::{not_applied, sound as profile_sound, sounds_with};
use crate::pages::profiles::{NewProfileSeed, NewProfileWith};
use crate::picker::PickKind;
use crate::services::{OpError, Services, Tf2State, require_tf2, run_blocking, tf2_state};
use crate::shell::CONTENT_PADDING;
use crate::shell::confirm::{Confirm, confirm};
use crate::shell::external_huds::{ExternalAnswer, KeepIds, keep_dialog};
use crate::shell::route::{NavigateTo, Page};
use crate::shell::toast::{ToastKind, toast, toast_error};
use crate::widgets::Named as _;
use crate::widgets::card_grid::{CardGrid, GRID_GAP, fill_unless_grid};
use crate::widgets::file_drop::FileDrop;
use crate::widgets::profile_menu::{OnNew, OnPick, Section, added_title, profile_menu};
use crate::widgets::scroll::scroll_area;
use crate::widgets::search::search_input;
use crate::widgets::tip::{tip, tip_box};
use crate::widgets::{label_width, label_width_at, labelled};

/// A library card's height; a short window scrolls the page rather than cut the grid below a row.
const CARD_HEIGHT: Pixels = px(136.);
/// A card's action row with Hit and Kill labelled, less the two labels: the card's border and
/// padding (50), play and delete (68), an 8 px gap, and two labelled outline buttons (96).
const LABELLED_ROW: Pixels = px(222.);
/// A slot's installed row less the name and Uninstall's label: the card's border and padding
/// (50), play and two 8 px gaps (48), and labelled Uninstall's padding, icon, gap and border (46).
const SLOT_LABELLED_ROW: Pixels = px(144.);
/// The same row with Uninstall an icon: its padding, icon and border (38) in place of 46.
const SLOT_ICON_ROW: Pixels = px(136.);
/// The space between the two slot cards.
const SLOT_GAP: Pixels = px(16.);

/// The action in flight: its button spins and the other mutating buttons disable.
#[derive(Clone, PartialEq, Eq)]
enum Busy {
    /// The file picker is open; nothing is importing until a file is chosen.
    Pick,
    Import,
    /// Installing the sound in this folder as this kind.
    Install(String, SoundKind),
    /// Deleting the sound in this folder.
    Delete(String),
    Uninstall(SoundKind),
    /// Putting the sound in this folder in a profile.
    AddToProfile(String),
}

// Its TF2 notice asks the shell for the Settings page.
impl EventEmitter<NavigateTo> for SoundsPage {}
impl EventEmitter<NewProfileWith> for SoundsPage {}

/// The Sounds page. Built fresh on each visit and plays through the app's one player; it
/// reloads whenever the TF2 state changes.
pub struct SoundsPage {
    win: AnyWindowHandle,
    sounds: Rc<[SoundEntry]>,
    /// Each sound's name lowercased, cached per load so the search filter never re-lowers them.
    lowered: Vec<String>,
    /// The tf/custom scan, absent while no TF2 install is known.
    installed: Option<InstalledSounds>,
    loaded: bool,
    busy: Option<Busy>,
    /// Bumped by each reload, so a slower, older load never overwrites a newer one.
    load_generation: u64,
    player: Entity<Player>,
    search: Entity<InputState>,
    grid: CardGrid,
    /// The slot row's width at the last paint, so each slot can fit its row to its card.
    slots_width: Rc<Cell<Pixels>>,
    scroll: ScrollHandle,
    /// Whether a sound played at the last render, to catch the moment the player appears.
    playing: bool,
    /// Whether files from the desktop are dragged over the page, to show the drop target.
    file_drop: FileDrop,
    _tf2: Subscription,
    _library: Subscription,
    _player: Subscription,
    _search: Subscription,
}

impl SoundsPage {
    /// Needs the `Services` and `Tf2Global` globals. Starts the first load off the UI thread;
    /// reloads whenever the TF2 state or the library changes.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tf2 = cx.observe(&tf2_state(cx), |page, _, cx| page.reload(cx));
        let events = LibraryEvents::global(cx);
        let library = cx.subscribe(&events, |page, _, _: &LibraryChanged, cx| page.reload(cx));
        let player = sound_player(window, cx);
        // The slot play icons read the player's sound, so redraw when it starts or ends.
        let observe_player = cx.observe(&player, |_, _, cx| cx.notify());
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr!("sounds.search"))
                .clean_on_escape()
        });
        // The grid filters from the input's value at render, so each edit just redraws.
        let search_changed = cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        // The grid scrolls with the page, so the slots scroll away above the cards.
        let scroll = ScrollHandle::new();
        let playing = player.read(cx).now_playing().is_some();
        let mut page = Self {
            win: window.window_handle(),
            sounds: Rc::from([]),
            lowered: Vec::new(),
            installed: None,
            loaded: false,
            busy: None,
            load_generation: 0,
            player,
            search,
            grid: CardGrid::new(ids::SOUNDS_GRID).in_page(scroll.clone()),
            slots_width: Rc::new(Cell::new(px(1024.))),
            scroll,
            playing,
            file_drop: FileDrop::default(),
            _tf2: tf2,
            _library: library,
            _player: observe_player,
            _search: search_changed,
        };
        page.reload(cx);
        page
    }

    /// True once a load has finished, whether it succeeded or toasted.
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// The app's floating player; its sound outlives the page.
    pub fn player(&self) -> &Entity<Player> {
        &self.player
    }

    /// The page's own scroll handle, which moves the slots, search and grid together.
    pub fn page_scroll(&self) -> ScrollHandle {
        self.scroll.clone()
    }

    /// The handle that moves the sound cards: the page's own, since the grid scrolls with it.
    pub fn grid_scroll(&self) -> ScrollHandle {
        self.grid.scroll()
    }

    /// The library search box.
    pub fn search_input(&self) -> &Entity<InputState> {
        &self.search
    }

    // Reads the library and the tf/custom scan in the background. Any error toast goes through
    // the stored window handle, so a page dropped mid-load is harmless.
    fn reload(&mut self, cx: &mut Context<Self>) {
        self.load_generation += 1;
        let generation = self.load_generation;
        let tf2 = tf2_state(cx).read(cx).install().cloned();
        let loading = run_blocking(cx, move |s| {
            let failed =
                |e: LibraryError| describe_library(&e).into_op(tr!("messages.action.load_sounds"));
            let sounds = s.library.list_sounds().map_err(failed)?;
            let installed = tf2
                .map(|t| s.library.installed_sounds(&t))
                .transpose()
                .map_err(failed)?;
            Ok((sounds, installed))
        });
        let win = self.win;
        cx.spawn(async move |page, cx| {
            let loaded = loading.await;
            let current = page
                .update(cx, |page, cx| {
                    if page.load_generation != generation {
                        return false;
                    }
                    if let Ok((sounds, installed)) = &loaded {
                        page.lowered = sounds.iter().map(|s| s.name().to_lowercase()).collect();
                        page.sounds = sounds.as_slice().into();
                        page.installed = installed.clone();
                    }
                    page.loaded = true;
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

    // Marks `busy`, runs `op` in `run_blocking`, toasts its (title, description) on success or
    // `toast_error` on failure through the window handle, then clears `busy` and reloads.
    fn run(
        &mut self,
        busy: Busy,
        op: impl FnOnce(&Services) -> Result<(SharedString, SharedString), OpError> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.busy = Some(busy);
        cx.notify();
        let running = run_blocking(cx, op);
        let win = self.win;
        cx.spawn(async move |page, cx| {
            let ok = announce(running, win, cx).await;
            let _ = page.update(cx, |page, cx| {
                page.busy = None;
                cx.notify();
                if !ok {
                    page.reload(cx)
                }
            });
        })
        .detach();
    }

    // Asks first when the slot holds a sound added outside TF2Tools, as install does, then
    // removes it with what the player chose: keep a copy in the library, drop it, or stop.
    fn uninstall(&mut self, kind: SoundKind, window: &mut Window, cx: &mut Context<Self>) {
        let tf2 = match require_tf2(cx) {
            Ok(tf2) => tf2,
            Err(err) => return toast_error(window, cx, &err),
        };
        self.busy = Some(Busy::Uninstall(kind));
        cx.notify();
        let win = self.win;
        cx.spawn(async move |page, cx| {
            let (text, failed) = (remove_outside_text(kind), uninstall_texts(kind).1);
            let asking = check_outside(kind, tf2.clone(), text, failed, win, cx);
            let Some(choice) = asking.await else {
                let _ = page.update(cx, |page, cx| {
                    page.busy = None;
                    cx.notify();
                });
                return;
            };
            let running =
                cx.update(|cx| run_blocking(cx, move |s| uninstall_job(s, kind, &tf2, choice)));
            let ok = announce(running, win, cx).await;
            let _ = page.update(cx, |page, cx| {
                page.busy = None;
                cx.notify();
                if !ok {
                    page.reload(cx)
                }
            });
        })
        .detach();
    }

    // Picks the file on the UI thread, then imports it in the background under the file's
    // stem as its name. A cancelled pick clears the busy state silently.
    fn add(&mut self, cx: &mut Context<Self>) {
        let picking = cx.global::<Services>().picker.pick(PickKind::SoundFile, cx);
        self.busy = Some(Busy::Pick);
        cx.notify();
        cx.spawn(async move |page, cx| {
            let picked = picking.await;
            let _ = page.update(cx, |page, cx| match picked {
                Some(path) => page.import_paths(vec![path], cx),
                None => {
                    page.busy = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // Imports `paths` in order under one `Busy::Import`, each with the toast Add sound gives, so
    // a bad file among good ones fails alone. Each import runs off the UI thread in turn.
    fn import_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.busy = Some(Busy::Import);
        cx.notify();
        let win = self.win;
        cx.spawn(async move |page, cx| {
            let mut all_ok = true;
            for path in paths {
                let running = cx.update(|cx| run_blocking(cx, move |s| sound_import_job(s, &path)));
                all_ok &= announce(running, win, cx).await;
            }
            let _ = page.update(cx, |page, cx| {
                page.busy = None;
                cx.notify();
                if !all_ok {
                    page.reload(cx)
                }
            });
        })
        .detach();
    }

    // Files dropped from the desktop import as Add sound would; while any action runs they are
    // turned away, as Add sound is disabled then.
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

    // Asks first when the slot holds a sound added outside TF2Tools, then installs with
    // what the player chose: keep a copy in the library, replace it, or stop.
    fn install(
        &mut self,
        sound: &SoundEntry,
        kind: SoundKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tf2 = match require_tf2(cx) {
            Ok(tf2) => tf2,
            Err(err) => return toast_error(window, cx, &err),
        };
        let id = sound.id().clone();
        let name = sound.name().to_owned();
        self.busy = Some(Busy::Install(sound.folder_name().to_owned(), kind));
        cx.notify();
        let win = self.win;
        cx.spawn(async move |page, cx| {
            let (text, failed) = (outside_text(kind), install_texts(kind, "").1);
            let asking = check_outside(kind, tf2.clone(), text, failed, win, cx);
            let Some(choice) = asking.await else {
                let _ = page.update(cx, |page, cx| {
                    page.busy = None;
                    cx.notify();
                });
                return;
            };
            let running = cx.update(|cx| {
                run_blocking(cx, move |s| install_job(s, &id, &name, kind, &tf2, choice))
            });
            let ok = announce(running, win, cx).await;
            let _ = page.update(cx, |page, cx| {
                page.busy = None;
                cx.notify();
                if !ok {
                    page.reload(cx)
                }
            });
        })
        .detach();
    }

    // Puts `sound` in profile `id` as its `kind`, keeping the other slots. The profile is read
    // again here, so one deleted while the menu was open fails with an error toast.
    fn add_to_profile(
        &mut self,
        sound: &SoundEntry,
        kind: SoundKind,
        id: ProfileId,
        cx: &mut Context<Self>,
    ) {
        let (sound_id, name) = (sound.id().clone(), sound.name().to_owned());
        let busy = Busy::AddToProfile(sound.folder_name().to_owned());
        self.run(
            busy,
            move |s| {
                let failed = |e: ProfileError| {
                    describe_profile(&e).into_op(tr!("messages.action.add_to_profile"))
                };
                let before = s.library.profile(&id).map_err(failed)?;
                let sounds = sounds_with(&before, kind, Some(DraftItem::Pick(sound_id)));
                let draft = ProfileDraft::from_profile(&before).with_sounds(sounds);
                let old = profile_sound(&before, kind);
                let update = s.library.update_profile(&id, &draft).map_err(failed)?;
                let after = profile_sound(update.profile(), kind);
                let replaced = old
                    .filter(|old| Some(old.folder_name()) != after.map(|a| a.folder_name()))
                    .map(|old| old.name());
                let role = Some(kind);
                let title = added_title(&name, update.profile().name(), role, replaced);
                let note = if update.deactivated() {
                    not_applied()
                } else {
                    SharedString::default()
                };
                Ok((title.into(), note))
            },
            cx,
        );
    }

    // Asks first; only a confirmed answer deletes, and a dialog closed unanswered counts as no.
    // The current TF2 install, if any, lets core remove the sound from tf/custom too.
    fn delete(&mut self, sound: &SoundEntry, window: &mut Window, cx: &mut Context<Self>) {
        let answer = confirm(Confirm::delete_sound(sound.name()), window, cx);
        let id = sound.id().clone();
        let key = sound_key(sound.folder_name());
        let name = sound.name().to_owned();
        let busy = Busy::Delete(sound.folder_name().to_owned());
        cx.spawn(async move |page, cx| {
            if !answer.recv().await.unwrap_or(false) {
                return;
            }
            let _ = page.update(cx, |page, cx| {
                // A deleted sound leaves the player, as it leaves the grid.
                page.player.update(cx, |player, cx| {
                    if player.now_playing().is_some_and(|now| now.key == key) {
                        player.stop(cx);
                    }
                });
                let tf2 = tf2_state(cx).read(cx).install().cloned();
                page.run(
                    busy,
                    move |s| {
                        s.library.delete_sound(&id, tf2.as_ref()).map_err(|e| {
                            describe_library(&e).into_op(tr!("messages.action.delete_sound"))
                        })?;
                        let message = tr!("sounds.activity.deleted", name = name);
                        let entry = NewLogEntry::new(LogLevel::Info, "sound", "delete", message);
                        activity::write(s, &entry);
                        Ok((
                            tr!("sounds.toast.deleted", name = name),
                            SharedString::default(),
                        ))
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    // Plays a library sound, or stops it when it is the one playing.
    fn play_sound(&mut self, sound: &SoundEntry, _: &mut Window, cx: &mut Context<Self>) {
        let now = NowPlaying {
            key: sound_key(sound.folder_name()),
            name: sound.name().to_owned().into(),
            subtitle: sound.original_filename().to_owned().into(),
        };
        let id = sound.id().clone();
        self.player
            .update(cx, |player, cx| {
                player.toggle(
                    now,
                    move |s| {
                        s.library.sound_bytes(&id).map_err(|e| {
                            describe_library(&e).into_op(tr!("messages.action.play_sound"))
                        })
                    },
                    cx,
                )
            })
            .detach();
    }

    // Plays the sound tf/custom holds for `kind`, or stops it when it is the one playing.
    fn play_slot(
        &mut self,
        kind: SoundKind,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tf2 = match require_tf2(cx) {
            Ok(tf2) => tf2,
            Err(err) => return toast_error(window, cx, &err),
        };
        let now = NowPlaying {
            key: slot_key(kind),
            name: name.into(),
            subtitle: match kind {
                SoundKind::Hitsound => tr!("sounds.slot.playing_hitsound"),
                SoundKind::Killsound | _ => tr!("sounds.slot.playing_killsound"),
            },
        };
        self.player
            .update(cx, |player, cx| {
                player.toggle(
                    now,
                    move |s| {
                        s.library.installed_sound_bytes(kind, &tf2).map_err(|e| {
                            describe_library(&e).into_op(tr!("messages.action.play_sound"))
                        })
                    },
                    cx,
                )
            })
            .detach();
    }
}

/// The player key of a slot's installed sound.
fn slot_key(kind: SoundKind) -> SharedString {
    format!("slot:{}", kind.name()).into()
}

/// The player key of a library sound.
pub(crate) fn sound_key(folder: &str) -> SharedString {
    format!("sound:{folder}").into()
}

fn slot_title(kind: SoundKind) -> SharedString {
    names::sound_kind_name(kind)
}

/// What a slot card shows when its kind is installed.
struct Slot {
    /// The whole name, or the words for a sound the library does not have.
    name: String,
    /// The library sound's own name and its pack's; `None` for an outside sound.
    shown: Option<(String, Option<String>)>,
    vpk: bool,
}

impl SoundsPage {
    // A managed install shows its library sound's name; a file no library sound matches
    // says so in the words the HUDs page uses, never its file name.
    fn slot(&self, kind: SoundKind) -> Option<Slot> {
        let slot = self.installed.as_ref()?.slot(kind);
        let vpk = slot.active()? == SoundFormat::Vpk;
        let sound = (slot.managed()).and_then(|id| self.sounds.iter().find(|s| s.id() == id));
        let name = sound.map_or_else(
            || tr!("sounds.slot.outside").to_string(),
            |s| s.name().to_owned(),
        );
        let shown = sound.map(|s| (s.title().to_owned(), s.pack_name().map(str::to_owned)));
        Some(Slot { name, shown, vpk })
    }

    // v5's slot card: icon and title with the badges at the right, then play, name and
    // Uninstall, or the muted empty line.
    fn slot_card(&self, kind: SoundKind, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let icon = match kind {
            SoundKind::Hitsound => IconName::Crosshair,
            SoundKind::Killsound | _ => IconName::Target,
        };
        let title = slot_title(kind);
        let slot = self.slot(kind);
        let badges = match &slot {
            Some(slot) => h_flex()
                .gap_2()
                .child(slot_status(
                    kind,
                    IconName::CircleCheck,
                    theme.primary,
                    tr!("sounds.badge.installed"),
                ))
                .children(slot.vpk.then(|| {
                    badge_of(
                        ids::sound_slot_vpk(kind),
                        Tag::secondary(),
                        transparent_black(),
                        "VPK",
                    )
                })),
            None => h_flex().child(slot_status(
                kind,
                IconName::CircleDashed,
                muted,
                tr!("sounds.badge.none"),
            )),
        };
        let body = match slot {
            Some(slot) => {
                let key = slot_key(kind);
                let state = self.player.read(cx).state_of(&key);
                let uninstalling = self.busy == Some(Busy::Uninstall(kind));
                let name = slot.name.clone();
                // Uninstall keeps its label only while the whole name fits beside it, measured in
                // real pixels; otherwise it is a named icon, and a name still too long truncates
                // with a tooltip.
                let label = if uninstalling {
                    tr!("sounds.button.removing")
                } else {
                    tr!("sounds.button.uninstall")
                };
                let card = (self.slots_width.get() - SLOT_GAP) / 2.;
                let tip: SharedString = slot.name.into();
                // The library's sounds read like their cards; an outside one stays a muted note.
                let (title, pack, color) = match slot.shown {
                    Some((title, pack)) => (SharedString::from(title), pack, theme.foreground),
                    None => (tip.clone(), None, muted),
                };
                let pack_w = (pack.as_ref()).map_or(px(0.), |pack| {
                    label_width_at(&pack.clone().into(), rems(0.75), window, cx)
                });
                let name_w = label_width_at(&title, rems(0.875), window, cx).max(pack_w);
                let labelled_uninstall =
                    name_w + label_width(&label, window, cx) <= card - SLOT_LABELLED_ROW;
                let cut = !labelled_uninstall && name_w > card - SLOT_ICON_ROW;
                let shown = div()
                    .id(ids::sound_slot_name(kind))
                    .aria_label(title.clone())
                    .test_support()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .line_height(px(20.))
                    .text_color(color)
                    .child(title);
                let pack = pack.map(|pack| pack_line(ids::sound_slot_pack(kind), &pack, cx));
                let whole_name = |line: ObservedElement<Stateful<Div>>| {
                    let tip = tip.clone();
                    line.when(cut, |line| {
                        line.tooltip(move |window, cx| tip_box(tip.clone()).build(window, cx))
                    })
                };
                let shown = v_flex()
                    .min_w_0()
                    .child(whole_name(shown))
                    .children(pack.map(whole_name));
                let uninstall = Button::new(ids::sound_slot_uninstall(kind))
                    .flex_none()
                    .outline()
                    .px(SM_ICON_PX)
                    .icon(IconName::Unplug);
                let uninstall = if labelled_uninstall {
                    uninstall.label(label)
                } else {
                    uninstall.named(label)
                };
                h_flex()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .child(
                                with_play_state(
                                    Button::new(ids::sound_slot_play(kind)).ghost(),
                                    ids::sound_slot_play_spinner(kind),
                                    state,
                                )
                                .size(px(32.))
                                .on_click(cx.listener(
                                    move |page, _, window, cx| {
                                        page.play_slot(kind, name.clone(), window, cx)
                                    },
                                )),
                            )
                            .child(shown),
                    )
                    .child(needs_tf2(
                        uninstall
                            .loading(uninstalling)
                            .disabled(self.busy.is_some() && !uninstalling)
                            .on_click(cx.listener(move |page, _, window, cx| {
                                page.uninstall(kind, window, cx)
                            })),
                        tf2_state(cx).read(cx).install().is_some(),
                    ))
                    .into_any_element()
            }
            None => labelled(
                div().text_sm().text_color(muted),
                ids::sound_slot_name(kind),
                match kind {
                    SoundKind::Hitsound => tr!("sounds.slot.none_hitsound"),
                    SoundKind::Killsound | _ => tr!("sounds.slot.none_killsound"),
                },
            )
            .into_any_element(),
        };
        card_frame(cx)
            .id(ids::sound_slot(kind))
            .test_support()
            .flex_1()
            .min_w_0()
            .py_6()
            .child(
                v_flex()
                    .gap_6()
                    .child(
                        h_flex()
                            .px_6()
                            .gap_1()
                            .justify_between()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Icon::new(icon)
                                            .with_size(Size::Size(px(16.)))
                                            .text_color(muted),
                                    )
                                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title)),
                            )
                            .child(badges),
                    )
                    .child(div().px_6().child(body)),
            )
            .into_any_element()
    }
}

// v5's yellow-500 box: one muted line per folder that ships a sound which may override ours.
fn conflict_box(installed: &InstalledSounds, cx: &App) -> Option<AnyElement> {
    let conflicts = installed.conflicts();
    if conflicts.is_empty() {
        return None;
    }
    let yellow: Hsla = rgb(YELLOW_500).into();
    let lines: Vec<(String, String)> = conflicts
        .iter()
        .map(|c| {
            let folder = c.folder_name().to_owned();
            let message = match c.kind() {
                SoundKind::Hitsound => tr!("sounds.conflict.hitsound", folder = folder),
                SoundKind::Killsound | _ => tr!("sounds.conflict.killsound", folder = folder),
            };
            (folder, message.to_string())
        })
        .collect();
    let label = lines
        .iter()
        .map(|(folder, message)| crate::i18n::labelled(folder, message))
        .collect::<Vec<_>>()
        .join(" ");
    let muted = cx.theme().muted_foreground;
    Some(
        v_flex()
            .id(ids::SOUNDS_CONFLICTS)
            .role(Role::Alert)
            .aria_label(tr!("sounds.conflict.aria", lines = label))
            .test_support()
            .gap_3()
            .p_6()
            .rounded(cx.theme().radius_lg)
            .border_1()
            .border_color(yellow.opacity(0.5))
            .bg(yellow.opacity(0.05))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .with_size(Size::Size(px(16.)))
                            .text_color(yellow),
                    )
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(yellow)
                            .child(tr!("sounds.conflict.title")),
                    ),
            )
            .child(
                v_flex()
                    .gap_1()
                    .children(lines.into_iter().map(|(folder, message)| {
                        h_flex()
                            .text_sm()
                            .text_color(muted)
                            .child(div().font_weight(FontWeight::MEDIUM).child(folder))
                            .child(format!(": {message}"))
                    })),
            )
            .into_any_element(),
    )
}

// A card button's click handler: it calls back into the page through a weak handle with a
// clone of the card's entry, so a click after the page is gone does nothing.
fn on_card(
    page: &WeakEntity<SoundsPage>,
    sound: &SoundEntry,
    act: impl Fn(&mut SoundsPage, &SoundEntry, &mut Window, &mut Context<SoundsPage>) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let (page, entry) = (page.clone(), sound.clone());
    move |_, window, cx| {
        let _ = page.update(cx, |page, cx| act(page, &entry, window, cx));
    }
}

/// The slot's status (`ids::sound_slot_status`): an icon named `word` for screen readers and
/// its tooltip, so no translation has to fit beside the slot's title.
fn slot_status(
    kind: SoundKind,
    icon: IconName,
    color: Hsla,
    word: impl Into<SharedString>,
) -> impl IntoElement {
    let tip: SharedString = word.into();
    div()
        .id(ids::sound_slot_status(kind))
        .aria_label(tip.clone())
        .test_support()
        .size(px(20.))
        .flex()
        .items_center()
        .justify_center()
        .text_color(color)
        .child(Icon::new(icon).small())
        .tooltip(move |window, cx| tip_box(tip.clone()).build(window, cx))
}

/// The sound's own name (`ids::sound_name`), semibold, over its pack's (`ids::sound_pack`); a
/// sound with no pack takes both lines for its name. The tooltip has the whole name, and a VPK
/// sound its badge (`ids::sound_vpk`).
pub(crate) fn sound_title(sound: &SoundEntry, cx: &App) -> Div {
    let folder = sound.folder_name();
    let vpk = (sound.format() == SoundFormat::Vpk).then(|| {
        badge_of(
            ids::sound_vpk(folder),
            Tag::secondary(),
            transparent_black(),
            "VPK",
        )
    });
    let whole_name = || tip(ids::SOUND_NAME_TIP, sound.name().to_owned());
    let pack = sound.pack_name();
    let name = div()
        .id(ids::sound_name(folder))
        .aria_label(sound.title().to_owned())
        .test_support()
        .min_w_0()
        .overflow_hidden()
        .line_clamp(if pack.is_some() { 1 } else { 2 })
        .text_ellipsis()
        .line_height(px(20.))
        .font_weight(FontWeight::SEMIBOLD)
        .tooltip(whole_name())
        .child(sound.title().to_owned());
    let pack = pack.map(|pack| pack_line(ids::sound_pack(folder), pack, cx).tooltip(whole_name()));
    h_flex()
        .gap_2()
        .child(v_flex().min_w_0().child(name).children(pack))
        .children(vpk)
}

/// A pack's name for the line under its sound's: small, muted and cut to one line.
pub(crate) fn pack_line(id: ElementId, pack: &str, cx: &App) -> ObservedElement<Stateful<Div>> {
    div()
        .id(id)
        .aria_label(pack.to_owned())
        .test_support()
        .min_w_0()
        .text_xs()
        .line_height(px(16.))
        .text_color(cx.theme().muted_foreground)
        .truncate()
        .child(pack.to_owned())
}

/// Gives `button` its face for the player's `state` of its sound: Play, Stop while playing, and
/// while loading a 16 px spinner (`spinner`) in the icon's place, named "Cancel". The click still
/// toggles in every state, so it cancels a load. The caller sizes the button, since a button with
/// children pads like a labelled one and `p_0` drops that padding.
pub(crate) fn with_play_state(
    button: Button,
    spinner: impl Into<ElementId>,
    state: Option<PlayState>,
) -> Button {
    match state {
        None => button.icon(IconName::Play).named(tr!("sounds.button.play")),
        Some(PlayState::Playing) => button
            .icon(IconName::Square)
            .named(tr!("sounds.button.stop")),
        Some(PlayState::Loading) => button
            .p_0()
            .child(div().id(spinner).test_support().child(Spinner::new()))
            .named(tr!("sounds.button.cancel_preview")),
    }
}

// v5's library sound card: the name with its VPK badge, then play and delete at the bottom
// left and the outline Hit and Kill installs at the right. `in_use` holds the kinds this sound
// is TF2's managed sound for; each such install becomes a disabled checked mark, as the HUDs
// page marks the active HUD, since installing it again would only redo the install.
#[allow(clippy::too_many_arguments)]
fn sound_card(
    sound: &SoundEntry,
    in_use: &[SoundKind],
    playing: Option<PlayState>,
    busy: Option<&Busy>,
    page: &WeakEntity<SoundsPage>,
    width: Pixels,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let folder = sound.folder_name();
    // Hit and Kill keep their labels only when both fit the card's width; otherwise both
    // go icon-only and keep their names, so the row never runs past the card.
    let (hit, kill) = (tr!("sounds.button.hit"), tr!("sounds.button.kill"));
    let labels =
        label_width(&hit, window, cx) + label_width(&kill, window, cx) <= width - LABELLED_ROW;
    let deleting = busy == Some(&Busy::Delete(folder.to_owned()));
    let has_tf2 = tf2_state(cx).read(cx).install().is_some();
    let install = |id: ElementId, kind: SoundKind, icon: IconName, label: SharedString| {
        let installing = busy == Some(&Busy::Install(folder.to_owned(), kind));
        // The label's padding stays off the icon-only square, whose 32 px less the outline
        // border would leave the 16 px icon only 10 px and clip it.
        let face = |button: Button| {
            if labels {
                button.px(SM_ICON_PX).label(label.clone())
            } else {
                button.named(label.clone())
            }
        };
        if in_use.contains(&kind) {
            // The mark keeps the short label so the row's width holds; its name says why.
            let (id, name) = match kind {
                SoundKind::Hitsound => (
                    ids::sound_hit_active(folder),
                    tr!("sounds.button.hit_in_use"),
                ),
                SoundKind::Killsound | _ => (
                    ids::sound_kill_active(folder),
                    tr!("sounds.button.kill_in_use"),
                ),
            };
            return face(Button::new(id).outline().icon(IconName::CircleCheck))
                .named(name)
                .disabled(true);
        }
        let button = face(Button::new(id).outline().icon(icon))
            .loading(installing)
            .disabled(busy.is_some() && !installing)
            .on_click(on_card(page, sound, move |page, entry, window, cx| {
                page.install(entry, kind, window, cx)
            }));
        needs_tf2(button, has_tf2)
    };
    card_frame(cx)
        .id(ids::sound_card(folder))
        .accessibility_id(ids::sound_card(folder).to_string())
        .aria_label(sound.name().to_owned())
        .test_support()
        .size_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        // "Add to profile" sits by the title, since the action row is full on a narrow card.
        .child(
            h_flex()
                .px_6()
                .pt_6()
                .gap_2()
                .justify_between()
                .child(sound_title(sound, cx).min_w_0())
                .child(add_to_profile_button(sound, busy, page)),
        )
        .child(
            h_flex()
                .mt_auto()
                .px_6()
                .pb_6()
                .gap_2()
                .justify_between()
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            with_play_state(
                                Button::new(ids::sound_play(folder)).ghost(),
                                ids::sound_play_spinner(folder),
                                playing,
                            )
                            // An icon-only kit button is already this square; the size holds
                            // the spinner's face to it too.
                            .size(px(32.))
                            .on_click(on_card(
                                page,
                                sound,
                                SoundsPage::play_sound,
                            )),
                        )
                        .child(
                            Button::new(ids::sound_delete(folder))
                                .ghost()
                                .px(SM_ICON_PX)
                                .icon(trash_icon(busy.is_some() && !deleting, cx))
                                .named(tr!("sounds.button.delete"))
                                .loading(deleting)
                                .disabled(busy.is_some() && !deleting)
                                .on_click(on_card(page, sound, SoundsPage::delete)),
                        ),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .child(install(
                            ids::sound_hit(folder),
                            SoundKind::Hitsound,
                            IconName::Crosshair,
                            hit,
                        ))
                        .child(install(
                            ids::sound_kill(folder),
                            SoundKind::Killsound,
                            IconName::Target,
                            kill,
                        )),
                ),
        )
        .into_any_element()
}

// The card's "Add to profile" menu: every profile under "Hitsound in", then again under
// "Killsound in". A pick saves through the page, behind any other sound action.
fn add_to_profile_button(
    sound: &SoundEntry,
    busy: Option<&Busy>,
    page: &WeakEntity<SoundsPage>,
) -> impl IntoElement {
    let pick = |kind: SoundKind| -> OnPick {
        let (page, entry) = (page.clone(), sound.clone());
        Rc::new(move |id: ProfileId, _: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |page, cx| page.add_to_profile(&entry, kind, id, cx));
        })
    };
    let new = |kind: SoundKind, role: &str| -> Option<(ElementId, OnNew)> {
        let (page, seed) = (page.clone(), NewProfileSeed::Sound(kind, sound.clone()));
        let on_new: OnNew = Rc::new(move |_: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |_, cx| cx.emit(NewProfileWith(seed.clone())));
        });
        Some((ids::profile_menu_new(role), on_new))
    };
    let adding = busy == Some(&Busy::AddToProfile(sound.folder_name().to_owned()));
    Button::new(ids::sound_add_to_profile(sound.folder_name()))
        .ghost()
        .px(SM_ICON_PX)
        .icon(IconName::LayersPlus)
        .named(tr!("sounds.button.add_to_profile"))
        .loading(adding)
        .disabled(busy.is_some())
        .dropdown_menu(profile_menu(vec![
            Section {
                heading: Some(tr!("sounds.menu.hitsound_in")),
                item_id: ids::sound_hit_pick,
                on_pick: pick(SoundKind::Hitsound),
                new_profile: new(SoundKind::Hitsound, "hitsound"),
            },
            Section {
                heading: Some(tr!("sounds.menu.killsound_in")),
                item_id: ids::sound_kill_pick,
                on_pick: pick(SoundKind::Killsound),
                new_profile: new(SoundKind::Killsound, "killsound"),
            },
        ]))
}

// The library's empty state, laid out as HUDs' is: an empty library hints at what to add,
// a search that matched nothing says only that.
fn empty_library(searching: bool, actions: Option<AnyElement>, cx: &App) -> AnyElement {
    let (id, title, description) = if searching {
        (ids::SOUNDS_NO_MATCH, tr!("sounds.empty.no_match"), None)
    } else {
        let hint = Some(tr!("sounds.empty.hint"));
        (ids::SOUNDS_EMPTY, tr!("sounds.empty.title"), hint)
    };
    library_empty_state(id, IconName::Volume2, title, description, actions, cx)
}

impl SoundsPage {
    // The way forward from an empty library, as on HUDs: Add Sound runs the header button's
    // import, and Browse Store goes where the sidebar's Sound Store does.
    fn empty_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let importing = self.busy == Some(Busy::Import);
        h_flex()
            .gap_2()
            .child(
                Button::new(ids::SOUNDS_EMPTY_ADD)
                    .primary()
                    .icon(IconName::Plus)
                    .label(tr!("sounds.button.add"))
                    .loading(importing)
                    .disabled(self.busy.is_some())
                    .on_click(cx.listener(|page, _, _, cx| page.add(cx))),
            )
            .child(
                Button::new(ids::SOUNDS_EMPTY_BROWSE)
                    .outline()
                    .icon(IconName::Store)
                    .label(tr!("sounds.button.browse_store"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(NavigateTo(Page::SoundStore)))),
            )
            .into_any_element()
    }
}

impl SoundsPage {
    // Room to keep under the page for the floating player: it shows here only while a sound
    // plays, so an idle page keeps none.
    fn player_clearance(&self, cx: &App) -> Pixels {
        match self.player.read(cx).now_playing() {
            Some(_) => PLAYER_CLEARANCE,
            None => px(0.),
        }
    }

    // As the player appears the page grows by its room but the scroll stays put, so a page at its
    // end could leave its last row under the player. Only then scroll on to the new end; any other
    // scroll would move the cards under the pointer. The page clamps the overshoot at layout.
    fn follow_the_player(&mut self, cx: &App) {
        let playing = self.player.read(cx).now_playing().is_some();
        if playing && !self.playing && self.player_would_hide_the_last_row(cx) {
            let mut offset = self.scroll.offset();
            offset.y -= PLAYER_CLEARANCE;
            self.scroll.set_offset(offset);
        }
        self.playing = playing;
    }

    // Whether the page is at its end with the last row drawn where the player opens, by the last
    // frame's layout. The library is the page's last child and ends a gap below its last row.
    fn player_would_hide_the_last_row(&self, cx: &App) -> bool {
        let query = self.search.read(cx).value().to_lowercase();
        let has_rows = self.loaded && self.lowered.iter().any(|name| name.contains(&query));
        let offset = self.scroll.offset().y;
        let at_end = self.scroll.max_offset().y + offset < px(1.);
        let library = (self.scroll.children_count().checked_sub(1))
            .and_then(|last| self.scroll.bounds_for_item(last));
        has_rows
            && at_end
            && library.is_some_and(|library| {
                let last_row = library.bottom() - GRID_GAP + offset;
                last_row > self.scroll.bounds().bottom() - PLAYING_TOP
            })
    }

    // The "Your Library" row with the search beside Add Sound, then the grid of sounds whose
    // name holds the search text. The filter is read from the input on every render, so a
    // reload keeps it.
    fn library(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.search.read(cx).value().to_lowercase();
        let shown: Vec<usize> = (0..self.sounds.len())
            .filter(|&ix| self.lowered[ix].contains(&query))
            .collect();
        let grid_shown = self.loaded && !shown.is_empty();
        let body = if !self.loaded {
            None
        } else if shown.is_empty() {
            let searching = !query.is_empty();
            let actions = (!searching).then(|| self.empty_actions(cx));
            Some(empty_library(searching, actions, cx))
        } else {
            // The held sound's key and phase; only its card shows Stop or the spinner.
            let player = self.player.read(cx);
            let held = player
                .now_playing()
                .and_then(|now| Some((now.key.clone(), player.state_of(&now.key)?)));
            let page = cx.entity().downgrade();
            let busy = self.busy.clone();
            let sounds = Rc::clone(&self.sounds);
            // The library sound TF2 plays in each slot, so its card can say it is in use.
            let managed = |kind: SoundKind| {
                let slot = self.installed.as_ref()?.slot(kind);
                slot.active()?;
                slot.managed().cloned()
            };
            let managed = [SoundKind::Hitsound, SoundKind::Killsound].map(|k| (k, managed(k)));
            Some(self.grid.render_cells(
                shown.len(),
                |_| CARD_HEIGHT,
                move |ix, width, window, cx| {
                    let sound = &sounds[shown[ix]];
                    let key = sound_key(sound.folder_name());
                    let state = held
                        .as_ref()
                        .filter(|(now, _)| *now == key)
                        .map(|(_, s)| *s);
                    let in_use: Vec<SoundKind> = managed
                        .iter()
                        .filter(|(_, id)| id.as_ref() == Some(sound.id()))
                        .map(|(kind, _)| *kind)
                        .collect();
                    sound_card(
                        sound,
                        &in_use,
                        state,
                        busy.as_ref(),
                        &page,
                        width,
                        window,
                        cx,
                    )
                },
            ))
        };
        let muted = cx.theme().muted_foreground;
        let importing = self.busy == Some(Busy::Import);
        let floor = CARD_HEIGHT + self.player_clearance(cx);
        v_flex()
            .map(|library| fill_unless_grid(library, grid_shown, floor))
            .gap_4()
            .child(
                h_flex()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .flex_none()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr!("sounds.heading.library")),
                    )
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .justify_end()
                            .gap_3()
                            .child(
                                div()
                                    .id(ids::SOUNDS_SEARCH)
                                    .test_support()
                                    .flex_1()
                                    .min_w_0()
                                    .max_w(px(256.))
                                    .child(
                                        search_input(
                                            &self.search,
                                            ids::SOUNDS_SEARCH_CLEAR,
                                            muted,
                                            cx,
                                        )
                                        .h_9(),
                                    ),
                            )
                            .child(
                                Button::new(ids::SOUNDS_ADD)
                                    .flex_none()
                                    .primary()
                                    .h_9()
                                    .px_3()
                                    .icon(IconName::Plus)
                                    .label(if importing {
                                        tr!("sounds.button.importing")
                                    } else {
                                        tr!("sounds.button.add")
                                    })
                                    .loading(importing)
                                    .disabled(self.busy.is_some() && !importing)
                                    .on_click(cx.listener(|page, _, _, cx| page.add(cx))),
                            ),
                    ),
            )
            .child(
                div()
                    .id(ids::SOUNDS_LIBRARY)
                    .test_support()
                    .map(|library| fill_unless_grid(library, grid_shown, floor))
                    .children(body),
            )
    }
}

impl Render for SoundsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_the_player(cx);
        self.grid.set_foot(self.player_clearance(cx));
        // The canvas records the slot row's painted width; a change asks for another frame,
        // since a refresh requested while drawing is dropped.
        let measured = Rc::clone(&self.slots_width);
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
        // Both slots stretch to the taller one, as v5's two-column grid draws them.
        let slots = h_flex()
            .relative()
            .flex_none()
            .gap(SLOT_GAP)
            .items_stretch()
            .child(watch)
            .child(self.slot_card(SoundKind::Hitsound, window, cx))
            .child(self.slot_card(SoundKind::Killsound, window, cx));
        let conflicts = self
            .installed
            .as_ref()
            .and_then(|installed| conflict_box(installed, cx));
        let missing = matches!(tf2_state(cx).read(cx), Tf2State::Missing { .. });
        let warning = missing.then(|| {
            no_tf2_notice(
                ids::SOUNDS_NO_TF2,
                ids::SOUNDS_NO_TF2_SETTINGS,
                tr!("sounds.no_tf2"),
                cx,
            )
        });
        // As on HUDs, the page scrolls as a whole, the grid with it.
        let content = v_flex()
            .id(ids::page(Page::Sounds))
            .test_support()
            .size_full()
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .p(CONTENT_PADDING)
            .gap_6()
            .children(warning)
            .child(slots)
            .children(conflicts)
            .child(self.library(cx));
        self.file_drop.settle(cx);
        let target = (self.file_drop.over())
            .then(|| FileDrop::overlay(ids::SOUNDS_DROP_TARGET, tr!("sounds.drop_hint"), cx));
        // The overlay sits beside the scroll area, so it covers the viewport however far it scrolled.
        div()
            .relative()
            .size_full()
            .on_drag_move(cx.listener(|page, ev, _, cx| page.file_drag(ev, cx)))
            .on_drop(cx.listener(|page, paths, window, cx| page.drop_files(paths, window, cx)))
            .child(
                scroll_area(ids::page_scrollbar(Page::Sounds), &self.scroll, content).size_full(),
            )
            .children(target)
    }
}

/// What the player chose about the sound already in a slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutsideChoice {
    /// The slot is empty or holds a library sound, so nothing was asked.
    NotAsked,
    Keep,
    Replace,
}

// Scans the slot afresh, since tf/custom may have changed since the page drew it, and asks
// about a sound no library sound accounts for with the dialog's `text`. `None` means stop,
// after a toast naming `failed` when the scan failed.
async fn check_outside(
    kind: SoundKind,
    tf2: Tf2Install,
    text: (SharedString, SharedString, SharedString),
    failed: SharedString,
    win: AnyWindowHandle,
    cx: &AsyncApp,
) -> Option<OutsideChoice> {
    let scanning = cx.update(|cx| {
        run_blocking(cx, move |s| {
            let installed = (s.library.installed_sounds(&tf2))
                .map_err(|e| describe_library(&e).into_op(failed))?;
            let slot = installed.slot(kind);
            Ok(slot.active().is_some() && slot.managed().is_none())
        })
    });
    match scanning.await {
        Ok(false) => Some(OutsideChoice::NotAsked),
        Ok(true) => {
            let answer = cx
                .update(|cx| {
                    win.update(cx, |_, window, cx| {
                        keep_dialog(OUTSIDE_IDS, text, window, cx)
                    })
                })
                .ok()?;
            match answer.recv().await.ok()? {
                ExternalAnswer::Keep => Some(OutsideChoice::Keep),
                ExternalAnswer::Discard => Some(OutsideChoice::Replace),
                ExternalAnswer::Cancel => None,
            }
        }
        Err(err) => {
            let _ = cx.update(|cx| win.update(cx, |_, window, cx| toast_error(window, cx, &err)));
            None
        }
    }
}

const OUTSIDE_IDS: KeepIds = KeepIds {
    dialog: ids::SOUNDS_OUTSIDE_DIALOG,
    title: ids::SOUNDS_OUTSIDE_TITLE,
    description: ids::SOUNDS_OUTSIDE_DESCRIPTION,
    keep: ids::SOUNDS_OUTSIDE_KEEP,
    discard: ids::SOUNDS_OUTSIDE_DISCARD,
    cancel: ids::SOUNDS_OUTSIDE_CANCEL,
};

/// The question's title, description and destructive button's label for `kind`.
fn outside_text(kind: SoundKind) -> (SharedString, SharedString, SharedString) {
    let (title, description) = match kind {
        SoundKind::Hitsound => (
            tr!("sounds.outside.title_hitsound"),
            tr!("sounds.outside.description_hitsound"),
        ),
        SoundKind::Killsound | _ => (
            tr!("sounds.outside.title_killsound"),
            tr!("sounds.outside.description_killsound"),
        ),
    };
    (title, description, tr!("external_huds.dialog.replace"))
}

/// The remove question's title, description and destructive button's label for `kind`.
fn remove_outside_text(kind: SoundKind) -> (SharedString, SharedString, SharedString) {
    let (title, description) = match kind {
        SoundKind::Hitsound => (
            tr!("sounds.outside.title_hitsound"),
            tr!("sounds.outside.description_remove_hitsound"),
        ),
        SoundKind::Killsound | _ => (
            tr!("sounds.outside.title_killsound"),
            tr!("sounds.outside.description_remove_killsound"),
        ),
    };
    (title, description, tr!("external_huds.dialog.remove"))
}

/// The success toast's title, the failure's action and the activity row for removing `kind`.
fn uninstall_texts(kind: SoundKind) -> (SharedString, SharedString, SharedString) {
    match kind {
        SoundKind::Hitsound => (
            tr!("sounds.toast.uninstalled_hitsound"),
            tr!("messages.action.uninstall_hitsound"),
            tr!("sounds.activity.uninstalled_hitsound"),
        ),
        SoundKind::Killsound | _ => (
            tr!("sounds.toast.uninstalled_killsound"),
            tr!("messages.action.uninstall_killsound"),
            tr!("sounds.activity.uninstalled_killsound"),
        ),
    }
}

/// The success toast's title, the failure's action and the activity row for installing
/// `name` as `kind`.
fn install_texts(kind: SoundKind, name: &str) -> (SharedString, SharedString, SharedString) {
    match kind {
        SoundKind::Hitsound => (
            tr!("sounds.toast.installed_hitsound"),
            tr!("messages.action.install_hitsound"),
            tr!("sounds.activity.installed_hitsound", name = name),
        ),
        SoundKind::Killsound | _ => (
            tr!("sounds.toast.installed_killsound"),
            tr!("messages.action.install_killsound"),
            tr!("sounds.activity.installed_killsound", name = name),
        ),
    }
}

// Keeps the outside sound first when asked to, so a failed copy installs nothing; then
// installs `id` and logs what became of the old sound. The toast's description says it too.
fn install_job(
    s: &Services,
    id: &SoundId,
    name: &str,
    kind: SoundKind,
    tf2: &Tf2Install,
    choice: OutsideChoice,
) -> Result<(SharedString, SharedString), OpError> {
    let (done, failed, message) = install_texts(kind, name);
    let hit = kind == SoundKind::Hitsound;
    let mut note = SharedString::default();
    if choice == OutsideChoice::Keep {
        note = keep_outside(s, kind, tf2, &failed)?;
    }
    s.library
        .install_sound(id, kind, tf2)
        .map_err(|e| describe_tf2_install(&e).into_op(failed))?;
    if choice == OutsideChoice::Replace {
        let (row, replaced) = if hit {
            (
                tr!("sounds.outside.replaced_hitsound"),
                tr!("sounds.outside.note_replaced_hitsound"),
            )
        } else {
            (
                tr!("sounds.outside.replaced_killsound"),
                tr!("sounds.outside.note_replaced_killsound"),
            )
        };
        activity::write(
            s,
            &NewLogEntry::new(LogLevel::Warning, "sound", "remove", row),
        );
        note = replaced;
    }
    activity::write(
        s,
        &NewLogEntry::new(LogLevel::Info, "sound", "install", message),
    );
    Ok((done, note))
}

// Keeps the outside sound first when asked to, so a failed copy removes nothing; then empties
// the slot and logs what became of the old sound. The toast's description says it too.
fn uninstall_job(
    s: &Services,
    kind: SoundKind,
    tf2: &Tf2Install,
    choice: OutsideChoice,
) -> Result<(SharedString, SharedString), OpError> {
    let (done, failed, message) = uninstall_texts(kind);
    let hit = kind == SoundKind::Hitsound;
    let mut note = SharedString::default();
    if choice == OutsideChoice::Keep {
        note = keep_outside(s, kind, tf2, &failed)?;
    }
    s.library
        .uninstall_sound(kind, tf2)
        .map_err(|e| describe_tf2_install(&e).into_op(failed))?;
    if choice == OutsideChoice::Replace {
        let (row, removed) = if hit {
            (
                tr!("sounds.outside.removed_hitsound"),
                tr!("sounds.outside.note_removed_hitsound"),
            )
        } else {
            (
                tr!("sounds.outside.removed_killsound"),
                tr!("sounds.outside.note_removed_killsound"),
            )
        };
        activity::write(
            s,
            &NewLogEntry::new(LogLevel::Warning, "sound", "remove", row),
        );
        note = removed;
    }
    activity::write(
        s,
        &NewLogEntry::new(LogLevel::Info, "sound", "uninstall", message),
    );
    Ok((done, note))
}

// Copies the sound in `kind`'s slot into the library as "Previous hitsound/killsound" and logs
// the import. Returns the toast note naming the copy, empty when the slot had nothing to keep.
fn keep_outside(
    s: &Services,
    kind: SoundKind,
    tf2: &Tf2Install,
    failed: &SharedString,
) -> Result<SharedString, OpError> {
    let hit = kind == SoundKind::Hitsound;
    let kept_name = if hit {
        tr!("sounds.outside.kept_hitsound")
    } else {
        tr!("sounds.outside.kept_killsound")
    };
    let kept = (s.library.keep_installed_sound(kind, tf2, &kept_name))
        .map_err(|e| describe_import(&e).into_op(failed.clone()))?;
    let Some(kept) = kept else {
        return Ok(SharedString::default());
    };
    let (_, format) = format_texts(kept.format());
    let entry = NewLogEntry::new(
        LogLevel::Info,
        "sound",
        "import",
        tr!("sounds.activity.imported", name = kept.name()),
    )
    .with_details(tr!("sounds.activity.format", format = format));
    activity::write(s, &entry);
    Ok(if hit {
        tr!("sounds.outside.note_kept_hitsound", name = kept.name())
    } else {
        tr!("sounds.outside.note_kept_killsound", name = kept.name())
    })
}

// Imports the sound file at `path` into the library as a local sound named after the file's
// stem, logging it with its format.
fn sound_import_job(s: &Services, path: &Path) -> Result<(SharedString, SharedString), OpError> {
    let name = (path.file_stem()).map_or_else(|| "sound".into(), |stem| stem.to_string_lossy());
    let sound = (s.library.import_sound(path, &name, Provenance::Local))
        .map_err(|e| describe_import(&e).into_op(tr!("messages.action.import_sound")))?;
    // The source file is developer detail; the player's row keeps the format.
    tracing::info!(source = %path.display(), "imported a sound");
    let (_, format) = format_texts(sound.format());
    let message = tr!("sounds.activity.imported", name = sound.name());
    let entry = NewLogEntry::new(LogLevel::Info, "sound", "import", message)
        .with_details(tr!("sounds.activity.format", format = format));
    activity::write(s, &entry);
    let added = tr!("sounds.toast.added", name = sound.name());
    Ok((tr!("sounds.toast.imported"), added))
}

// Toasts a finished job's (title, description) or its error through the window handle and,
// on success, announces the library change. True when the job succeeded.
async fn announce(
    running: Task<Result<(SharedString, SharedString), OpError>>,
    win: AnyWindowHandle,
    cx: &mut AsyncApp,
) -> bool {
    let done = running.await;
    let ok = done.is_ok();
    cx.update(|cx| {
        let _ = win.update(cx, |_, window, cx| match done {
            Ok((title, description)) => toast(window, cx, ToastKind::Success, title, description),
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

/// v5's format texts in the log rows: the install row's lower-case tag, then the import row's
/// description. Core's own `as_str` is private.
fn format_texts(format: SoundFormat) -> (&'static str, SharedString) {
    match format {
        SoundFormat::Vpk => ("vpk", tr!("sounds.format.vpk")),
        SoundFormat::Wav | _ => ("wav", "16-bit PCM, 44100Hz, Stereo".into()),
    }
}
