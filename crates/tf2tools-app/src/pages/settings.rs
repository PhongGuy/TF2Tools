//! v5's Settings page: the app version with update status and actions, the language, the TF2 path
//! with Browse and Auto-detect, the preview volume, a Storage card of what TF2Tools keeps on disk,
//! the logs.tf options, and one Stores card with each store's Resync, the cache duration and the
//! mature switch. Every setting saves as it changes. Below them, a Licences card shows the third-party notices the app carries, and
//! a Help and feedback card links to the help page and the place to report a problem.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use gpui_kit::component::IndexPath;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::chart::PieChart;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::searchable_list::SearchableListItem;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, Font, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled, Subscription, Task, TestSupportExt as _,
    UniformListScrollHandle, Window, canvas, div, px, relative, rems, uniform_list,
};

use tf2tools_core::{
    CatalogueKind, CatalogueSyncStatus, KeepFullLogs, LogLevel, LogsSpace, NewLogEntry, Settings,
    StorageKind, StorageUse, StoreKind, StoreSyncStatus, Tf2Install,
};

use crate::activity;
use crate::addons_sync::{AddonsSyncEvent, addons_sync};
use crate::audio::volume::{bind_slider, shared_volume};
use crate::i18n::{self, format, plural, tr};
use crate::ids;
use crate::library_pack::LibraryPack;
use crate::links;
use crate::local_messages::{
    describe_detect, describe_settings, describe_store_status, describe_tf2_folder,
};
use crate::log_nicknames::LogNicknames;
use crate::logs_trim::{LogsTrim, LogsTrimEvent};
use crate::maps_sync::{MapsSyncEvent, maps_sync};
use crate::mature::MatureAddons;
use crate::notices::{self, Notice};
use crate::pages::logs_tf::list::MAX_WIDTH;
use crate::picker::PickKind;
use crate::services::{OpError, Services, Tf2State, run_blocking, tf2_state};
use crate::shell::CONTENT_PADDING;
use crate::shell::route::Page;
use crate::shell::toast::{ToastKind, error_label, toast, toast_error};
use crate::store_grid::feed::{Gate, REQUERY_INTERVAL, Throttle};
use crate::sync::{SyncEvent, SyncRow, row_progress, sync_hub};
use crate::updater::{self, updater};
use crate::widgets::menu_rows::MenuRows;
use crate::widgets::scroll::{BAR_WIDTH, scroll_area};
use crate::widgets::tip::tip;

/// What the page is waiting on; while set, the form's buttons are disabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Busy {
    Browse,
    Detect,
    Save,
}

/// One install Auto-detect found, as a row of the install select.
#[derive(Debug, Clone)]
struct Tf2Candidate {
    index: usize,
    path: SharedString,
}

impl SearchableListItem for Tf2Candidate {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.path.clone()
    }

    // Kit rows carry no test id, so each row draws its own for headless clicks and the pilot.
    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
            .id(ids::settings_candidate(self.index))
            .test_support()
            .child(self.path.clone())
    }

    fn value(&self) -> &SharedString {
        &self.path
    }
}

type Candidates = Entity<SelectState<MenuRows<Tf2Candidate>>>;

/// One offered language, as a row of the Language select.
#[derive(Debug, Clone)]
struct LanguageRow {
    language: i18n::Language,
    code: SharedString,
}

impl SearchableListItem for LanguageRow {
    type Value = SharedString;

    // Worded on every read, so the preview mark follows a language switch.
    fn title(&self) -> SharedString {
        self.language.label()
    }

    // Like the install rows, each row draws its own test id.
    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
            .id(ids::settings_language(&self.code))
            .test_support()
            .child(self.language.label())
    }

    fn value(&self) -> &SharedString {
        &self.code
    }
}

/// One "Keep full logs for" choice, titled with what it would free now.
#[derive(Debug, Clone)]
struct KeepRow {
    key: SharedString,
    title: SharedString,
}

impl SearchableListItem for KeepRow {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
            .id(ids::settings_log_keep(&self.key))
            .aria_label(self.title.clone())
            .test_support()
            .child(self.title.clone())
    }

    fn value(&self) -> &SharedString {
        &self.key
    }
}

// Every keep choice; before the first figures land no row names what it frees.
fn keep_rows(space: Option<&LogsSpace>) -> Vec<KeepRow> {
    KeepFullLogs::ALL
        .into_iter()
        .map(|keep| KeepRow {
            key: keep.key().into(),
            title: keep_text(keep, space.map_or(0, |s| s.frees(keep))),
        })
        .collect()
}

/// A byte count in the app's one size format, in the current language.
pub fn size_text(bytes: u64) -> SharedString {
    format::bytes(bytes)
}

/// A keep choice's title, naming what it frees when that is more than nothing.
pub fn keep_text(keep: KeepFullLogs, frees: u64) -> SharedString {
    let option = match keep.days() {
        Some(days) => plural("settings.logs_tf.keep.days", days.unsigned_abs()),
        None => tr!("settings.logs_tf.keep.forever"),
    };
    if frees == 0 {
        return option;
    }
    tr!(
        "settings.logs_tf.keep.frees",
        option = option,
        size = size_text(frees)
    )
}

/// The line saying what the whole logs cache takes and what its full logs take. With no full
/// log kept it says so, rather than counting zero logs and sizing their empty table.
pub fn usage_text(cache_bytes: u64, full_logs: u64, full_bytes: u64) -> SharedString {
    if full_logs == 0 {
        return tr!(
            "settings.logs_tf.usage_empty",
            cache = size_text(cache_bytes)
        );
    }
    tr!(
        "settings.logs_tf.usage",
        cache = size_text(cache_bytes),
        logs = plural("settings.logs_tf.full_logs", full_logs),
        full = size_text(full_bytes)
    )
}

/// Each kind of stored data in `StorageKind::ALL` order: its name's catalogue key and its colour.
/// The first five are v5's dark chart colours; sky and lime extend them, and zinc closes
/// the list.
pub const STORAGE_ROWS: [(StorageKind, &str, u32); 8] = [
    (StorageKind::Huds, "settings.storage.huds", 0x1447e6),
    (StorageKind::Sounds, "settings.storage.sounds", 0x00bc7d),
    (
        StorageKind::Crosshairs,
        "settings.storage.crosshairs",
        0xfe9a00,
    ),
    (StorageKind::Addons, "settings.storage.addons", 0xad46ff),
    (StorageKind::LogsTf, "settings.storage.logs_tf", 0xff2056),
    (
        StorageKind::StoreData,
        "settings.storage.store_data",
        0x38bdf8,
    ),
    (
        StorageKind::ImageCache,
        "settings.storage.image_cache",
        0xa3e635,
    ),
    (
        StorageKind::Temporary,
        "settings.storage.temporary",
        0x71717b,
    ),
];

/// A kind's name on the Storage card, in the current language.
pub fn storage_name(kind: StorageKind) -> SharedString {
    STORAGE_ROWS
        .iter()
        .find(|row| row.0 == kind)
        .map_or_else(|| SharedString::from(format!("{kind:?}")), |row| tr!(row.1))
}

// The muted line under a row whose files are packed, or nothing when nothing is packed.
fn unpacked_line(bytes: u64, unpacked: u64) -> Option<SharedString> {
    (unpacked != bytes).then(|| tr!("settings.storage.unpacked", size = size_text(unpacked)))
}

/// A Storage row's label: its name and size, then its unpacked size when that differs.
pub fn storage_row_label(name: &str, bytes: u64, unpacked: u64) -> String {
    let size = size_text(bytes);
    match unpacked_line(bytes, unpacked) {
        Some(line) => format!("{}. {line}", i18n::labelled(name, size)),
        None => i18n::labelled(name, size),
    }
}

/// The Storage card's total, as the donut's centre and the card's label read it.
pub fn storage_total_label(total: u64) -> String {
    i18n::labelled(tr!("settings.storage.total"), size_text(total))
}

/// The donut's slices: each kind that takes any bytes, with its size and colour, in row order.
pub fn storage_slices(space: &StorageUse) -> Vec<(StorageKind, u64, u32)> {
    STORAGE_ROWS
        .iter()
        .map(|(kind, _, colour)| (*kind, space.bytes(*kind), *colour))
        .filter(|slice| slice.1 > 0)
        .collect()
}

/// The Settings form. Every field saves as it changes: the TF2 path once it is picked, found or
/// typed and confirmed with Enter or by leaving the field, since a half-typed path is no install.
/// The shell keeps the page across visits; it loads the saved settings on creation and rereads
/// them each time it shows again.
pub struct SettingsPage {
    window: AnyWindowHandle,
    path: Entity<InputState>,
    volume: Entity<SliderState>,
    cache_hours: Entity<SliderState>,
    /// The path and hours last read or saved; a field still holding them is untouched.
    saved_path: SharedString,
    saved_hours: u32,
    /// The last typed path that failed to save and why, so leaving the field again says nothing
    /// new and the field explains itself while it still holds that path.
    failed_path: Option<(SharedString, SharedString)>,
    /// The install select, present only after Auto-detect found several installs.
    candidates: Option<Candidates>,
    language: Entity<SelectState<MenuRows<LanguageRow>>>,
    trim: Entity<LogsTrim>,
    keep: Entity<SelectState<MenuRows<KeepRow>>>,
    /// The library job, whose figures the Storage card draws.
    pack: Entity<LibraryPack>,
    /// Whether the shell hides the page; a hidden page asks for no measures.
    hidden: bool,
    loaded: bool,
    busy: Option<Busy>,
    /// Each store's cached count and last sync, absent until the first read lands or if it failed.
    sync_status: Option<Vec<StoreSyncStatus>>,
    /// Each GameBanana catalogue's cached count and last sync, read beside the stores'.
    catalogue_status: Option<Vec<CatalogueSyncStatus>>,
    sync_loaded: bool,
    sync_generation: u64,
    /// The last failed status read's toast label, so a repeat stays quiet until a read succeeds.
    last_failure: Option<SharedString>,
    /// What the page last drew of every row's sync, so progress ticks do not redraw it.
    hub_drawn: Vec<HubDrawn>,
    /// Limits status reads under a running sync to one per `REQUERY_INTERVAL`, with one
    /// trailing read.
    status_throttle: Throttle,
    status_trailing: Option<Task<()>>,
    /// Every row's last seen `fetched`, so only a newly stored page asks for a status read.
    sync_fetched: Vec<u32>,
    _hub: Vec<Subscription>,
    _updates: Option<Subscription>,
    _volume: [Subscription; 3],
    /// The embedded licence notices, and whether the Licences card shows them.
    notices: Vec<Notice>,
    show_notices: bool,
    /// Every notice as list rows, shared with the list's row builder, and the text width they
    /// were wrapped to; split once the list's width is known and again when it changes.
    notice_rows: Option<Rc<[NoticeRow]>>,
    notice_width: Pixels,
    /// The notices list's text width and font as its last layout measured them.
    notice_measure: Rc<RefCell<Option<(Pixels, Font)>>>,
    scroll: ScrollHandle,
    notices_scroll: UniformListScrollHandle,
}

/// One row of the notices list: the blank before a title, a notice's title, or one wrapped line.
enum NoticeRow {
    Gap,
    Title(SharedString, SharedString),
    Line(SharedString, usize, SharedString),
}

/// The notices list's height and its fixed row height, since `uniform_list` sizes rows alike.
const NOTICE_LIST_HEIGHT: f32 = 320.;
const NOTICE_ROW_HEIGHT: f32 = 16.;
/// The notices list's left padding; the right holds the scrollbar's width instead.
const NOTICE_PADDING: f32 = 12.;

/// One row's running flag and failure text, the only sync state Settings draws.
type HubDrawn = (SyncRow, bool, Option<SharedString>);

// A row's running flag and failure from the hub or its catalogue's sync; None when that sync
// is not installed.
fn row_state(row: SyncRow, cx: &App) -> Option<(bool, Option<SharedString>)> {
    match row {
        SyncRow::Store(kind) => sync_hub(cx).map(|hub| {
            let hub = hub.read(cx);
            (hub.is_running(kind), hub.failure(kind))
        }),
        SyncRow::Catalogue(CatalogueKind::GameBananaMaps) => maps_sync(cx).map(|maps| {
            let maps = maps.read(cx);
            (maps.is_running(), maps.error())
        }),
        SyncRow::Catalogue(CatalogueKind::GameBananaAddons) => addons_sync(cx).map(|addons| {
            let addons = addons.read(cx);
            (addons.is_running(), addons.error())
        }),
        _ => None,
    }
}

// One entry per Stores card row in its fixed order, an uninstalled sync drawn idle, so the
// comparison never flaps on what is installed.
fn drawn(cx: &App) -> Vec<HubDrawn> {
    SYNC_CARDS
        .iter()
        .map(|&(row, _, _)| {
            let (running, failure) = row_state(row, cx).unwrap_or_default();
            (row, running, failure)
        })
        .collect()
}

// Every row's `fetched` in card order, 0 while its sync is idle or not installed.
fn fetched(cx: &App) -> Vec<u32> {
    SYNC_CARDS
        .iter()
        .map(|&(row, _, _)| row_progress(row, cx).map_or(0, |tick| tick.fetched))
        .collect()
}

// Forces one row's sync, as its Resync button does; an uninstalled sync does nothing.
fn start_row(row: SyncRow, cx: &mut App) {
    match row {
        SyncRow::Store(kind) => {
            if let Some(hub) = sync_hub(cx) {
                hub.update(cx, |hub, cx| hub.start(kind, true, cx));
            }
        }
        SyncRow::Catalogue(CatalogueKind::GameBananaMaps) => {
            if let Some(maps) = maps_sync(cx) {
                maps.update(cx, |maps, cx| maps.start(true, cx));
            }
        }
        SyncRow::Catalogue(CatalogueKind::GameBananaAddons) => {
            if let Some(addons) = addons_sync(cx) {
                addons.update(cx, |addons, cx| addons.start(true, cx));
            }
        }
        _ => {}
    }
}

/// The Stores card's rows in v5's order, then the GameBanana catalogues after the Add-on Store,
/// as the catalogue keys of each row's name and source.
pub const SYNC_CARDS: [(SyncRow, &str, &str); 7] = [
    (
        SyncRow::Store(StoreKind::Sounds),
        "settings.sync.sounds.title",
        "settings.sync.sounds.description",
    ),
    (
        SyncRow::Store(StoreKind::Crosshairs),
        "settings.sync.crosshairs.title",
        "settings.sync.crosshairs.description",
    ),
    (
        SyncRow::Store(StoreKind::GameBananaHuds),
        "settings.sync.gamebanana_huds.title",
        "settings.sync.gamebanana_huds.description",
    ),
    (
        SyncRow::Store(StoreKind::CuratedHuds),
        "settings.sync.curated_huds.title",
        "settings.sync.curated_huds.description",
    ),
    (
        SyncRow::Store(StoreKind::Addons),
        "settings.sync.addons.title",
        "settings.sync.addons.description",
    ),
    (
        SyncRow::Catalogue(CatalogueKind::GameBananaAddons),
        "settings.sync.gamebanana_addons.title",
        "settings.sync.gamebanana_addons.description",
    ),
    (
        SyncRow::Catalogue(CatalogueKind::GameBananaMaps),
        "settings.sync.gamebanana_maps.title",
        "settings.sync.gamebanana_maps.description",
    ),
];

impl SettingsPage {
    // Splits every notice into a title and lines wrapped to the list's measured text width, only
    // while shown and when that width changed, so neither startup nor a frame pays for it. A blank
    // row parts each notice from the one before.
    fn split_notices(&mut self, window: &Window) {
        let measured = self.notice_measure.borrow().clone();
        let Some((width, font)) = measured.filter(|_| self.show_notices) else {
            return;
        };
        if self.notice_rows.is_some() && self.notice_width == width {
            return;
        }
        let text = window.text_system();
        let (font, size) = (
            text.resolve_font(&font),
            rems(0.75).to_pixels(window.rem_size()),
        );
        let mut widths = HashMap::new();
        let mut advance = |c: char| {
            *widths
                .entry(c)
                .or_insert_with(|| (text.advance(font, size, c)).map_or(0., |a| a.width / px(1.)))
        };
        // A pixel of slack keeps shaping from drawing a row wider than its measured characters.
        let room = (width - px(1.)) / px(1.);
        let mut rows = Vec::new();
        for notice in &self.notices {
            if !rows.is_empty() {
                rows.push(NoticeRow::Gap);
            }
            let file = SharedString::from(notice.file().to_owned());
            rows.push(NoticeRow::Title(
                file.clone(),
                notice.title().to_owned().into(),
            ));
            let lines = notice.lines(room, &mut advance).into_iter().enumerate();
            rows.extend(lines.map(|(row, text)| NoticeRow::Line(file.clone(), row, text.into())));
        }
        self.notice_rows = Some(rows.into());
        self.notice_width = width;
    }

    /// Needs the `Services` global. Starts the settings load off the UI thread.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let path =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr!("settings.tf2.placeholder")));
        let percent = f32::from(shared_volume(cx).read(cx).get().get());
        let volume = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(100.)
                .step(1.)
                .default_value(percent)
        });
        let cache_hours = cx.new(|_| SliderState::new().min(1.).max(720.).step(1.));
        // The labels are drawn from the slider values, so any change redraws the page.
        let volume_bound = bind_slider(&volume, window, cx);
        cx.observe(&cache_hours, |_, _, cx| cx.notify()).detach();
        cx.observe(&path, |_, _, cx| cx.notify()).detach();
        // The duration saves when the slider is let go; the path on Enter, or on leaving the
        // field with a new path in it.
        cx.subscribe_in(&cache_hours, window, |page, _, event, _, cx| {
            if let SliderEvent::Release(_) = event {
                page.save_hours(cx);
            }
        })
        .detach();
        cx.subscribe_in(&path, window, |page, input, event, window, cx| {
            let typed = input.read(cx).value();
            let enter = matches!(event, InputEvent::PressEnter { .. });
            let left = matches!(event, InputEvent::Blur)
                && page.failed_path.as_ref().map(|(path, _)| path) != Some(&typed);
            if enter || left {
                page.save_path(window, cx);
            }
        })
        .detach();
        let mature = MatureAddons::global(cx);
        cx.observe(&mature, |_, _, cx| cx.notify()).detach();
        let nicknames = LogNicknames::global(cx);
        cx.observe(&nicknames, |_, _, cx| cx.notify()).detach();
        // The Resync buttons follow each sync's running flag and failure, so only a change
        // there redraws; a sync stores rows page by page, so each new page asks for a throttled
        // status read; every ended run may have written a new stamp, so the statuses are read
        // again, and storage measured again while shown. An uninstalled sync's Resync stays off.
        let hub_drawn_now = drawn(cx);
        let mut hub = Vec::new();
        if let Some(sync) = sync_hub(cx) {
            hub.push(
                cx.observe_in(&sync, window, |page: &mut Self, _, window, cx| {
                    page.sync_changed(window, cx)
                }),
            );
            hub.push(
                cx.subscribe_in(&sync, window, |page, _, _: &SyncEvent, window, cx| {
                    page.sync_ended(window, cx)
                }),
            );
        }
        if let Some(maps) = maps_sync(cx) {
            hub.push(
                cx.observe_in(&maps, window, |page: &mut Self, _, window, cx| {
                    page.sync_changed(window, cx)
                }),
            );
            hub.push(
                cx.subscribe_in(&maps, window, |page, _, _: &MapsSyncEvent, window, cx| {
                    page.sync_ended(window, cx)
                }),
            );
        }
        if let Some(addons) = addons_sync(cx) {
            hub.push(
                cx.observe_in(&addons, window, |page: &mut Self, _, window, cx| {
                    page.sync_changed(window, cx)
                }),
            );
            hub.push(cx.subscribe_in(
                &addons,
                window,
                |page, _, _: &AddonsSyncEvent, window, cx| page.sync_ended(window, cx),
            ));
        }
        let language = Self::language_select(window, cx);
        let (trim, keep) = Self::keep_select(window, cx);
        // A landed trim may have compacted the database, so the figures are taken again.
        cx.subscribe(&trim, |page, _, _: &LogsTrimEvent, cx| page.measure(cx))
            .detach();
        // Every landed pass may bring new storage figures, so it redraws the Storage card.
        let pack = LibraryPack::global(cx);
        cx.observe(&pack, |_, _, cx| cx.notify()).detach();
        // The App Updates card draws the updater's state, so every change redraws the page.
        let updates = updater(cx).map(|u| cx.observe(&u, |_, _, cx| cx.notify()));
        let mut page = Self {
            window: window.window_handle(),
            path,
            volume,
            cache_hours,
            saved_path: SharedString::default(),
            saved_hours: 0,
            failed_path: None,
            candidates: None,
            language,
            trim,
            keep,
            pack,
            hidden: false,
            loaded: false,
            busy: None,
            sync_status: None,
            catalogue_status: None,
            sync_loaded: false,
            sync_generation: 0,
            last_failure: None,
            hub_drawn: hub_drawn_now,
            status_throttle: Throttle::new(REQUERY_INTERVAL),
            status_trailing: None,
            sync_fetched: fetched(cx),
            _hub: hub,
            _updates: updates,
            _volume: volume_bound,
            notices: notices::all(),
            show_notices: false,
            notice_rows: None,
            notice_width: px(0.),
            notice_measure: Rc::default(),
            scroll: ScrollHandle::new(),
            notices_scroll: UniformListScrollHandle::new(),
        };
        page.load(true, cx);
        page.load_sync(window, cx);
        page.pack.update(cx, |pack, cx| pack.measure(cx));
        // Startup measured the logs cache before this page existed; logs opened since then count.
        page.trim.update(cx, |trim, cx| trim.request(cx));
        page
    }

    /// True once the first store status read has landed, whether or not it succeeded.
    pub fn is_sync_loaded(&self) -> bool {
        self.sync_loaded
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// The wrapped notice lines the open notices list holds, as (file, text) in order.
    pub fn notice_lines(&self) -> Vec<(String, String)> {
        let rows = self.notice_rows.as_deref().unwrap_or_default();
        (rows.iter())
            .filter_map(|row| match row {
                NoticeRow::Line(file, _, text) => Some((file.to_string(), text.to_string())),
                NoticeRow::Gap | NoticeRow::Title(..) => None,
            })
            .collect()
    }

    pub fn path_input(&self) -> &Entity<InputState> {
        &self.path
    }

    pub fn volume(&self) -> &Entity<SliderState> {
        &self.volume
    }

    pub fn cache_hours(&self) -> &Entity<SliderState> {
        &self.cache_hours
    }

    /// Rereads the saved settings on return, so a field left untouched shows what changed
    /// while the page was hidden; an edited field keeps its edit. A hidden page measures nothing.
    /// Logs opened on the logs.tf page store full bodies without a sync, so the logs cache is
    /// measured again too.
    pub fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        self.hidden = hidden;
        if !hidden {
            self.load(false, cx);
            self.pack.update(cx, |pack, cx| pack.measure(cx));
            self.trim.update(cx, |trim, cx| trim.request(cx));
        }
    }

    // Any sync changed: the rows redraw if they must, and a newly stored page asks the throttle
    // for a status read, so a row's cached count follows its running sync.
    fn sync_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.redraw_rows(cx);
        let now = fetched(cx);
        let grew = (now.iter().zip(&self.sync_fetched)).any(|(now, was)| now != was && *now > 0);
        self.sync_fetched = now;
        if !grew {
            return;
        }
        match self.status_throttle.request(cx.background_executor().now()) {
            Gate::Now => self.load_sync(window, cx),
            Gate::After(delay) => {
                let timer = cx.background_executor().timer(delay);
                self.status_trailing = Some(cx.spawn_in(window, async move |page, cx| {
                    timer.await;
                    let _ = page.update_in(cx, |page, window, cx| page.load_sync(window, cx));
                }));
            }
            Gate::Pending => {}
        }
    }

    // Redraws only when a row's running flag or failure changed, never for a progress tick.
    fn redraw_rows(&mut self, cx: &mut Context<Self>) {
        let now = drawn(cx);
        if now != self.hub_drawn {
            self.hub_drawn = now;
            cx.notify();
        }
    }

    // An ended run may have written a new stamp and grown the database, so both are read again.
    fn sync_ended(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load_sync(window, cx);
        self.measure(cx);
    }

    // Asks the library job for fresh figures, but only while the page shows them.
    fn measure(&self, cx: &mut Context<Self>) {
        if !self.hidden {
            self.pack.update(cx, |pack, cx| pack.measure(cx));
        }
    }

    // Reads the settings in the background, then fills the form: every field on the first
    // load, afterwards only the untouched ones. A failed read toasts and leaves the form as is.
    fn load(&self, first: bool, cx: &mut Context<Self>) {
        let reading = run_blocking(cx, |s| {
            s.db.settings()
                .map_err(|e| describe_settings(&e).into_op(tr!("messages.action.load_settings")))
        });
        let win = self.window;
        cx.spawn(async move |page, cx| {
            let read = reading.await;
            let _ = cx.update_window(win, |_, window, cx| {
                page.update(cx, |page, cx| {
                    match read {
                        Ok(settings) => page.fill(&settings, first, window, cx),
                        Err(err) => toast_error(window, cx, &err),
                    }
                    page.loaded = true;
                    cx.notify();
                })
            });
        })
        .detach();
    }

    // Puts the saved values in the fields still holding the last ones read, or in all of them.
    fn fill(
        &mut self,
        settings: &Settings,
        all: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path: SharedString = settings
            .tf2_path()
            .map(|p| p.display().to_string())
            .unwrap_or_default()
            .into();
        if all || self.path.read(cx).value() == self.saved_path {
            self.path
                .update(cx, |input, cx| input.set_value(path.clone(), window, cx));
        }
        self.saved_path = path;
        shared_volume(cx).update(cx, |shared, cx| shared.loaded(settings.volume(), cx));
        let hours = settings.sync_cache_hours();
        if all || whole(&self.cache_hours, cx) == self.saved_hours {
            self.cache_hours
                .update(cx, |s, cx| s.set_value(hours as f32, window, cx));
        }
        self.saved_hours = hours;
    }

    // Reads every store's and catalogue's status off the UI thread in one read; only the newest
    // read may land, so a slow read cannot overwrite a later one. A failed read toasts and keeps
    // what was shown. Only the first read and a changed status redraw the page.
    fn load_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.status_throttle.ran(cx.background_executor().now());
        self.sync_generation += 1;
        let generation = self.sync_generation;
        let reading = run_blocking(cx, |s| {
            let describe =
                |e| describe_store_status(&e).into_op(tr!("messages.action.read_store_status"));
            let stores = s.store.sync_status().map_err(describe)?;
            let catalogues = s.store.catalogue_sync_status().map_err(describe)?;
            Ok((stores, catalogues))
        });
        cx.spawn_in(window, async move |page, cx| {
            let read = reading.await;
            let _ = page.update_in(cx, |page, window, cx| {
                if page.sync_generation != generation {
                    return;
                }
                let first = !std::mem::replace(&mut page.sync_loaded, true);
                let changed = match read {
                    Ok((stores, catalogues)) => {
                        let (stores, catalogues) = (Some(stores), Some(catalogues));
                        let changed =
                            page.sync_status != stores || page.catalogue_status != catalogues;
                        page.sync_status = stores;
                        page.catalogue_status = catalogues;
                        page.last_failure = None;
                        changed
                    }
                    Err(err) => {
                        let label = Some(error_label(&err));
                        if page.last_failure != label {
                            toast_error(window, cx, &err);
                            page.last_failure = label;
                        }
                        false
                    }
                };
                if first || changed {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // One row: its name and source over one status line, an outline Resync right. The status
    // block carries the whole status as its label, with the failure while it has one.
    fn sync_row(
        &self,
        (row, title, description): (SyncRow, &'static str, &'static str),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme();
        let (count, last) = match row {
            SyncRow::Store(kind) => {
                let status = self
                    .sync_status
                    .as_ref()
                    .and_then(|all| all.iter().find(|s| s.kind() == kind));
                (
                    status.map_or(0, StoreSyncStatus::item_count),
                    status.and_then(StoreSyncStatus::last_synced),
                )
            }
            SyncRow::Catalogue(kind) => {
                let status = self
                    .catalogue_status
                    .as_ref()
                    .and_then(|all| all.iter().find(|s| s.kind() == kind));
                (
                    status.map_or(0, CatalogueSyncStatus::item_count),
                    status.and_then(CatalogueSyncStatus::last_synced),
                )
            }
        };
        let when = format_synced(last);
        let state = row_state(row, cx);
        let installed = state.is_some();
        let (running, failure) = state.unwrap_or_default();
        let (items, synced) = (
            plural("settings.sync.items", count),
            tr!("settings.sync.last_synced", when = when),
        );
        let failed = failure.map(|error| tr!("settings.sync.failed", error = error));
        let mut label = format!("{items}. {synced}");
        if let Some(failed) = &failed {
            label.push_str(&format!(". {failed}"));
        }
        // Count and last sync share one muted line that wraps at the dot, so a row stays three
        // short lines; a failure adds its own line and never pushes Resync out.
        let lines = v_flex()
            .id(ids::settings_sync(row))
            .aria_label(label)
            .test_support()
            .min_w_0()
            .gap_0p5()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_x_1()
                    .child(items)
                    .child("·")
                    .child(synced),
            )
            .children(failed.map(|failed| div().text_color(theme.danger).child(failed)));
        let resync = Button::new(ids::settings_resync(row))
            .flex_none()
            .outline()
            .label(if running {
                tr!("settings.sync.syncing")
            } else {
                tr!("settings.sync.resync")
            })
            .disabled(running || !installed)
            .on_click(move |_, _, cx| start_row(row, cx));
        let text = v_flex()
            .flex_1()
            .min_w_0()
            .gap_0p5()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr!(title)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(tr!(description)),
            )
            .child(lines);
        h_flex()
            .items_center()
            .justify_between()
            .gap_4()
            .child(text)
            .child(resync)
            .into_any_element()
    }

    // Forces a sync of every installed row that is not already syncing, as its Resync does.
    fn resync_all(cx: &mut App) {
        for (row, _, _) in SYNC_CARDS {
            if row_state(row, cx).is_some_and(|(running, _)| !running) {
                start_row(row, cx);
            }
        }
    }

    // Asks for a folder, puts it in the input and saves it; a cancel leaves the input as it was.
    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picking = cx.global::<Services>().picker.pick(PickKind::Tf2Folder, cx);
        self.busy = Some(Busy::Browse);
        cx.notify();
        cx.spawn_in(window, async move |page, cx| {
            let picked = picking.await;
            let _ = page.update_in(cx, |page, window, cx| {
                page.busy = None;
                cx.notify();
                if let Some(path) = picked {
                    let path = path.display().to_string();
                    page.path
                        .update(cx, |input, cx| input.set_value(path, window, cx));
                    page.save_path(window, cx);
                }
            });
        })
        .detach();
    }

    // Runs the detector off the UI thread and fills the input with the first install and saves
    // it; with several, a select lists them all and saves the one picked.
    fn detect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let detecting = run_blocking(cx, |s| {
            (s.detector)()
                .map_err(|e| describe_detect(&e).into_op(tr!("messages.action.auto_detect")))
        });
        self.busy = Some(Busy::Detect);
        cx.notify();
        cx.spawn_in(window, async move |page, cx| {
            let found = detecting.await;
            let _ = page.update_in(cx, |page, window, cx| {
                page.busy = None;
                page.candidates = None;
                cx.notify();
                let installs = match found {
                    Ok(installs) => installs,
                    Err(err) => return toast_error(window, cx, &err),
                };
                let paths: Vec<SharedString> = installs
                    .iter()
                    .map(|i| i.game_dir().display().to_string().into())
                    .collect();
                let Some(first) = paths.first().cloned() else {
                    let (title, manual) = (
                        tr!("settings.toast.not_found"),
                        tr!("settings.toast.manual"),
                    );
                    return toast(window, cx, ToastKind::Warning, title, manual);
                };
                page.path
                    .update(cx, |input, cx| input.set_value(first.clone(), window, cx));
                page.save_typed(false, window, cx);
                let description = if paths.len() == 1 {
                    first
                } else {
                    let count = paths.len() as u64;
                    page.candidates = Some(page.candidate_select(paths, window, cx));
                    plural("settings.toast.installs", count)
                };
                let found = tr!("settings.toast.found");
                toast(window, cx, ToastKind::Success, found, description);
            });
        })
        .detach();
    }

    // The Language select with the current language chosen; confirming a row switches to it.
    fn language_select(
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SelectState<MenuRows<LanguageRow>>> {
        let rows: Vec<LanguageRow> = i18n::LANGUAGES
            .iter()
            .map(|l| LanguageRow {
                language: *l,
                code: l.code.into(),
            })
            .collect();
        let chosen = rows
            .iter()
            .position(|r| r.code == i18n::current())
            .unwrap_or_default();
        let select = cx.new(|cx| {
            SelectState::new(
                MenuRows::from(rows),
                Some(IndexPath::default().row(chosen)),
                window,
                cx,
            )
        });
        cx.subscribe_in(&select, window, |page, _, event, window, cx| {
            if let SelectEvent::Confirm(Some(code)) = event {
                page.pick_language(code, window, cx);
            }
        })
        .detach();
        select
    }

    // The keep select over the trim job's figures. Every landed pass retitles the rows and
    // shows the saved choice; a confirmed row goes to the job at once.
    fn keep_select(
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<LogsTrim>, Entity<SelectState<MenuRows<KeepRow>>>) {
        let trim = LogsTrim::global(cx);
        let rows = keep_rows(trim.read(cx).space());
        let chosen = trim
            .read(cx)
            .keep()
            .and_then(|keep| KeepFullLogs::ALL.iter().position(|k| *k == keep));
        let select = cx.new(|cx| {
            SelectState::new(
                MenuRows::from(rows),
                chosen.map(|i| IndexPath::default().row(i)),
                window,
                cx,
            )
        });
        cx.subscribe_in(&select, window, |page, _, event, _, cx| {
            if let SelectEvent::Confirm(Some(key)) = event
                && let Some(keep) = KeepFullLogs::from_key(key)
            {
                page.trim.update(cx, |trim, cx| trim.set_keep(keep, cx));
            }
        })
        .detach();
        cx.observe_in(&trim, window, |page, _, window, cx| {
            page.refresh_keep(window, cx)
        })
        .detach();
        (trim, select)
    }

    // Retitles the keep rows in the current language and selects the job's choice.
    fn refresh_keep(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let trim = self.trim.read(cx);
        let rows = keep_rows(trim.space());
        let chosen: Option<SharedString> = trim.keep().map(|keep| keep.key().into());
        self.keep.update(cx, |select, cx| {
            select.set_items(MenuRows::from(rows), window, cx);
            if let Some(key) = chosen
                && select.selected_value() != Some(&key)
            {
                select.set_selected_value(&key, window, cx);
            }
        });
        cx.notify();
    }

    // Switches the whole app at once and saves the choice in the background, as the
    // mature add-ons switch does; a failed save only logs, the switch already happened.
    // The path input keeps its placeholder text, so it takes the new language's by hand.
    fn pick_language(&mut self, code: &str, window: &mut Window, cx: &mut Context<Self>) {
        let applied = i18n::apply(code);
        if let Some(language) = i18n::LANGUAGES.iter().find(|l| l.code == applied) {
            let message = tr!("settings.activity.language", language = language.name);
            activity::record(
                cx,
                NewLogEntry::new(LogLevel::Info, "settings", "language", message.to_string()),
            );
        }
        self.path.update(cx, |input, cx| {
            input.set_placeholder(tr!("settings.tf2.placeholder"), window, cx)
        });
        self.refresh_keep(window, cx);
        let save = run_blocking(cx, move |s| {
            s.db.set_language(applied)
                .map_err(|e| describe_settings(&e).into_op(tr!("messages.action.save_language")))
        });
        cx.spawn(async move |_, _| {
            if let Err(err) = save.await {
                tracing::warn!("the language setting could not be saved: {err}");
            }
        })
        .detach();
        cx.refresh_windows();
    }

    // A select over `paths` with the first chosen; confirming a row puts its path in the input
    // and saves it.
    fn candidate_select(
        &self,
        paths: Vec<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Candidates {
        let rows: Vec<Tf2Candidate> = paths
            .into_iter()
            .enumerate()
            .map(|(index, path)| Tf2Candidate { index, path })
            .collect();
        let select = cx.new(|cx| {
            SelectState::new(MenuRows::from(rows), Some(IndexPath::default()), window, cx)
        });
        cx.subscribe_in(&select, window, |page, _, event, window, cx| {
            if let SelectEvent::Confirm(Some(path)) = event {
                page.path
                    .update(cx, |input, cx| input.set_value(path.clone(), window, cx));
                page.save_typed(false, window, cx);
            }
        })
        .detach();
        select
    }

    /// Saves the typed TF2 path once it differs from the saved one. A non-empty path is
    /// validated before any write, so a bad path leaves the database as it was; an empty one
    /// keeps the saved path, as v5 does. A found install then drives `Tf2State`.
    pub fn save_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_typed(true, window, cx);
    }

    // `save_path`, saying "Settings saved" only when `announce`: Auto-detect has said what it
    // found already, so its save speaks only to fail.
    fn save_typed(&mut self, announce: bool, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.path.read(cx).value();
        let path = typed.trim().to_owned();
        if !self.loaded || path.is_empty() || typed == self.saved_path {
            return;
        }
        let saving = run_blocking(cx, move |s| {
            let saved = Tf2Install::from_path(Path::new(&path))
                .map_err(|e| describe_tf2_folder(&e).into_op(tr!("messages.action.save_failed")))
                .and_then(|install| {
                    s.db.set_tf2_path(Some(install.game_dir())).map_err(|e| {
                        describe_settings(&e).into_op(tr!("messages.action.save_failed"))
                    })?;
                    Ok(install)
                });
            write_path_row(s, &path, saved.as_ref().err());
            saved
        });
        self.busy = Some(Busy::Save);
        cx.notify();
        // The state and the toast go through the app and the window, so they land even if the
        // page is gone; the page only takes its busy flag and its new saved path.
        let win = window.window_handle();
        cx.spawn(async move |page, cx| {
            let saved = saving.await;
            let failure = saved.as_ref().err().map(|err| err.description());
            cx.update(|cx| {
                if let Ok(install) = &saved {
                    tf2_state(cx).update(cx, |tf2, cx| {
                        *tf2 = Tf2State::Found(install.clone());
                        cx.notify();
                    });
                }
                let _ = win.update(cx, |_, window, cx| match &saved {
                    Ok(_) if announce => {
                        let saved = tr!("settings.toast.saved");
                        toast(window, cx, ToastKind::Success, saved, "")
                    }
                    Ok(_) => {}
                    Err(err) => toast_error(window, cx, err),
                });
            });
            let _ = page.update(cx, |page, cx| {
                match failure {
                    None => {
                        page.saved_path = typed;
                        page.failed_path = None;
                    }
                    Some(why) => page.failed_path = Some((typed, why)),
                }
                page.busy = None;
                cx.notify();
            });
        })
        .detach();
    }

    // Saves the cache duration once it differs from the saved one; only a failure is said.
    fn save_hours(&mut self, cx: &mut Context<Self>) {
        let hours = whole(&self.cache_hours, cx).clamp(1, 720);
        if !self.loaded || hours == self.saved_hours {
            return;
        }
        let saving = run_blocking(cx, move |s| {
            s.db.set_sync_cache_hours(hours)
                .map_err(|e| describe_settings(&e).into_op(tr!("messages.action.save_failed")))?;
            write_updated(s);
            Ok(())
        });
        let win = self.window;
        cx.spawn(async move |page, cx| {
            let saved = saving.await;
            let _ = cx.update_window(win, |_, window, cx| match &saved {
                Ok(()) => {
                    let _ = page.update(cx, |page, _| page.saved_hours = hours);
                }
                Err(err) => toast_error(window, cx, err),
            });
        })
        .detach();
    }
}

// Notes a typed TF2 folder in the activity log: the folder when saved, or why it was refused.
fn write_path_row(s: &Services, path: &str, failure: Option<&OpError>) {
    let entry = match failure {
        None => NewLogEntry::new(
            LogLevel::Info,
            "settings",
            "tf2_path",
            tr!("settings.activity.tf2_path", path = path).to_string(),
        ),
        Some(err) => NewLogEntry::new(
            LogLevel::Error,
            "settings",
            "tf2_path",
            tr!("settings.activity.tf2_path_failed", path = path).to_string(),
        )
        .with_details(err.description().to_string()),
    };
    activity::write(s, &entry);
}

// Notes a saved settings change in the activity log.
fn write_updated(s: &Services) {
    let entry = NewLogEntry::new(
        LogLevel::Info,
        "settings",
        "update",
        tr!("settings.activity.updated").to_string(),
    );
    activity::write(s, &entry);
}

/// v5's `formatDate`: "Never" without a sync, "Unknown" for a time that does not parse, else
/// the local time as a numeric date and clock time: "2026-10-17 20:56" in English.
pub fn format_synced(rfc3339: Option<&str>) -> String {
    let Some(text) = rfc3339 else {
        return tr!("settings.sync.never").to_string();
    };
    chrono::DateTime::parse_from_rfc3339(text).map_or_else(
        |_| tr!("settings.sync.unknown").to_string(),
        |t| {
            i18n::format::date_time(t.with_timezone(&chrono::Local).naive_local(), false)
                .to_string()
        },
    )
}

/// v5's `formatHours`: "1 hour", "5 hours", "1 day", "7 days", "1d 1h".
pub fn format_hours(hours: u32) -> String {
    if hours < 24 {
        return plural("settings.cache.hours", hours.into()).to_string();
    }
    let (days, rest) = (hours / 24, hours % 24);
    if rest == 0 {
        plural("settings.cache.days", days.into()).to_string()
    } else {
        tr!("settings.cache.days_hours", days = days, hours = rest).to_string()
    }
}

// Saves the moment it flips, as an open log redraws on it.
fn nicknames_switch(cx: &mut App) -> AnyElement {
    let nicknames = LogNicknames::global(cx);
    Switch::new(ids::SETTINGS_LOG_NICKNAMES)
        .checked(nicknames.read(cx).show())
        .label(tr!("settings.logs_tf.nicknames"))
        .on_click(move |&on, _, cx| nicknames.update(cx, |n, cx| n.set(on, cx)))
        .into_any_element()
}

// Saves the moment it flips, as the add-on tabs relist on it.
fn mature_switch(cx: &mut App) -> AnyElement {
    let mature = MatureAddons::global(cx);
    Switch::new(ids::SETTINGS_MATURE_ADDONS)
        .checked(mature.read(cx).show())
        .label(tr!("settings.addons.mature"))
        .on_click(move |&on, _, cx| mature.update(cx, |m, cx| m.set(on, cx)))
        .into_any_element()
}

// The Licences card's content: a toggle and, while shown, a bordered list of every notice's
// title over its text, laying out only the rows in view. An invisible layer measures the list's
// text width and font, and a change asks the page to rewrap.
fn notices_content(page: &SettingsPage, cx: &mut Context<SettingsPage>) -> AnyElement {
    let theme = cx.theme();
    let shown = page.show_notices;
    let view = shown.then(|| {
        let rows = page.notice_rows.clone().unwrap_or_else(|| Rc::from([]));
        let muted = theme.muted_foreground;
        let list = uniform_list(
            ids::SETTINGS_NOTICES_VIEW,
            rows.len(),
            move |range, _, _| range.map(|row| notice_row(&rows[row], muted)).collect(),
        )
        .track_scroll(&page.notices_scroll)
        .test_support()
        .w_full()
        .h(px(NOTICE_LIST_HEIGHT))
        .py_3()
        .pl(px(NOTICE_PADDING))
        .pr(BAR_WIDTH);
        let (measure, owner) = (Rc::clone(&page.notice_measure), cx.entity().downgrade());
        let watch = canvas(
            move |bounds, window, _| {
                let width = bounds.size.width - px(NOTICE_PADDING) - BAR_WIDTH;
                let font = window.text_style().font();
                let now = Some((width, font));
                if *measure.borrow() != now {
                    *measure.borrow_mut() = now;
                    window.on_next_frame(move |_, cx| {
                        let _ = owner.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();
        let content = div().relative().text_xs().child(list).child(watch);
        div()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .overflow_hidden()
            .child(scroll_area(
                ids::SETTINGS_NOTICES_SCROLLBAR,
                &page.notices_scroll,
                content,
            ))
    });
    v_flex()
        .gap_3()
        .child(
            h_flex().child(
                Button::new(ids::SETTINGS_NOTICES)
                    .outline()
                    .px_3()
                    .label(if shown {
                        tr!("settings.licences.hide")
                    } else {
                        tr!("settings.licences.show")
                    })
                    .on_click(cx.listener(|page, _, _, cx| {
                        page.show_notices = !page.show_notices;
                        cx.notify();
                    })),
            ),
        )
        .children(view)
        .into_any_element()
}

// One notices list row at the list's fixed height: a blank, a semibold title or a muted line.
// A line's text sits in a box as wide as the text itself, so its bounds show what it covers.
fn notice_row(row: &NoticeRow, muted: Hsla) -> AnyElement {
    fn cell<E: Styled>(el: E) -> E {
        (el.h(px(NOTICE_ROW_HEIGHT))
            .line_height(px(NOTICE_ROW_HEIGHT)))
        .whitespace_nowrap()
        .overflow_hidden()
    }
    match row {
        NoticeRow::Gap => cell(div()).into_any_element(),
        NoticeRow::Title(file, title) => cell(
            div()
                .id(ids::settings_notice(file))
                .aria_label(title.clone())
                .test_support(),
        )
        .text_ellipsis()
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .child(title.clone())
        .into_any_element(),
        NoticeRow::Line(file, row, text) => cell(h_flex())
            .text_xs()
            .text_color(muted)
            .child(
                div()
                    .id(ids::settings_notice_line(file, *row))
                    .test_support()
                    .flex_none()
                    .child(text.clone()),
            )
            .into_any_element(),
    }
}

// The Help and feedback card's two links, opened in the player's browser.
fn help_content() -> AnyElement {
    let link = |id: &'static str, text: SharedString, url: &'static str| {
        Button::new(id)
            .outline()
            .px_3()
            .label(text.clone())
            .accessibility_label(text)
            .on_click(move |_, _, cx| cx.open_url(url))
    };
    h_flex()
        .gap_2()
        .flex_wrap()
        .child(link(
            ids::SETTINGS_REPORT_PROBLEM,
            tr!("settings.help.report"),
            links::REPORT_PROBLEM_URL,
        ))
        .child(link(
            ids::SETTINGS_HELP,
            tr!("settings.help.open"),
            links::HELP_URL,
        ))
        .into_any_element()
}

// A slider's single value as the whole number the label and the save use.
fn whole(slider: &Entity<SliderState>, cx: &App) -> u32 {
    slider.read(cx).value().start().round() as u32
}

// v5's shadcn Card: a bordered, rounded panel with a title, a muted description and content.
fn card(
    title: impl IntoElement,
    description: impl IntoElement,
    content: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    card_with_action(title, description, None, content, cx)
}

// A card whose header carries an action at the right of its title block, as Stores' Resync all.
fn card_with_action(
    title: impl IntoElement,
    description: impl IntoElement,
    action: Option<AnyElement>,
    content: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let heading = v_flex()
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(relative(1.))
                .child(title),
        )
        .child(
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(description),
        );
    v_flex()
        .gap_4()
        .p_4()
        .rounded(theme.radius_lg)
        .border_1()
        .border_color(theme.border)
        .bg(theme.group_box)
        .shadow_sm()
        .child(
            h_flex()
                .items_start()
                .justify_between()
                .gap_4()
                .child(heading)
                .children(action),
        )
        .children(content)
        .into_any_element()
}

// A text line the tests and the pilot read back by id.
fn labelled(id: &'static str, text: impl Into<SharedString>) -> impl IntoElement {
    let text = text.into();
    div()
        .id(id)
        .aria_label(text.clone())
        .test_support()
        .child(text)
}

// The Storage card: a donut of the kinds with the total in its middle, beside one row per kind.
// Before the first measure lands, the list is one line saying it is measuring or that it failed.
fn storage_content(pack: &LibraryPack, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let muted = theme.muted_foreground;
    let space = pack.space();
    let label: SharedString = match space {
        Some(s) => storage_total_label(s.total()).into(),
        None if pack.failed() => tr!("settings.storage.unmeasured"),
        None => tr!("settings.logs_tf.measuring"),
    };
    // A zero total still draws a ring, one muted slice, so the card keeps its shape.
    let mut slices: Vec<(f32, Hsla)> = space
        .map(|s| storage_slices(&s))
        .unwrap_or_default()
        .into_iter()
        .map(|(_, bytes, colour)| (bytes as f32, Hsla::from(gpui_kit::rgb(colour))))
        .collect();
    if slices.is_empty() {
        slices.push((1., theme.muted));
    }
    let chart = PieChart::new(slices)
        .value(|d| d.0)
        .color(|d| d.1)
        .outer_radius(56.)
        .inner_radius(40.)
        .interactive(false)
        .appear(false);
    let centre = space.map(|s| {
        v_flex()
            .id(ids::SETTINGS_STORAGE_TOTAL)
            .aria_label(storage_total_label(s.total()))
            .test_support()
            .absolute()
            .inset_0()
            .items_center()
            .justify_center()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(size_text(s.total())),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(tr!("settings.storage.total")),
            )
    });
    let donut = div()
        .flex_none()
        .relative()
        .size(px(112.))
        .child(chart)
        .children(centre);
    let list = v_flex().flex_1().min_w_0().gap_2().text_sm();
    let list = match space {
        Some(s) => list.children(STORAGE_ROWS.iter().map(|(kind, _, colour)| {
            storage_row(*kind, s.bytes(*kind), s.unpacked(*kind), *colour, muted)
        })),
        None => list.child(label.clone()),
    };
    h_flex()
        .id(ids::SETTINGS_STORAGE)
        .aria_label(label)
        .test_support()
        .gap_4()
        .items_center()
        .child(donut)
        .child(list)
        .into_any_element()
}

// One Storage row: a dot in the kind's colour, its name left and size right, then any
// unpacked size on a line of its own.
fn storage_row(
    kind: StorageKind,
    bytes: u64,
    unpacked: u64,
    colour: u32,
    muted: Hsla,
) -> AnyElement {
    let name = storage_name(kind);
    h_flex()
        .id(ids::settings_storage(kind))
        .aria_label(storage_row_label(&name, bytes, unpacked))
        .test_support()
        .gap_2()
        .items_start()
        .child(
            div()
                .flex_none()
                .mt(px(6.))
                .size(px(8.))
                .rounded_full()
                .bg(gpui_kit::rgb(colour)),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    h_flex()
                        .gap_2()
                        .justify_between()
                        .child(div().min_w_0().child(name))
                        .child(div().flex_none().child(size_text(bytes))),
                )
                .children(
                    unpacked_line(bytes, unpacked)
                        .map(|line| div().text_xs().text_color(muted).child(line)),
                ),
        )
        .into_any_element()
}

impl Render for SettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.split_notices(window);
        // Until the load lands the buttons stay off, so a late load cannot overwrite an edit.
        let busy = self.busy.is_some() || !self.loaded;
        let muted = cx.theme().muted_foreground;
        let volume = whole(&self.volume, cx);
        let hours = whole(&self.cache_hours, cx);
        let path_text = self.path.read(cx).value();

        let version = labelled(
            ids::SETTINGS_VERSION,
            tr!(
                "settings.app_updates.version",
                version = env!("CARGO_PKG_VERSION")
            ),
        );
        let language = v_flex()
            .gap_3()
            .child(
                div()
                    .id(ids::SETTINGS_LANGUAGE)
                    .test_support()
                    .child(Select::new(&self.language)),
            )
            .child(div().text_xs().text_color(muted).child(labelled(
                ids::SETTINGS_LANGUAGE_NOTE,
                tr!("settings.language.note"),
            )));
        // A failed pass keeps earlier figures; with none yet, the line says so instead of waiting.
        let trim = self.trim.read(cx);
        let usage = match trim.space() {
            Some(s) => usage_text(s.cache_bytes(), s.full_logs(), s.full_bytes()),
            None if trim.failed() => tr!("settings.logs_tf.unmeasured"),
            None => tr!("settings.logs_tf.measuring"),
        };
        let storage = storage_content(self.pack.read(cx), cx);
        let logs_tf = v_flex()
            .gap_3()
            .child(nicknames_switch(cx))
            .child(div().text_sm().child(tr!("settings.logs_tf.keep.label")))
            .child(
                div()
                    .id(ids::SETTINGS_LOG_KEEP)
                    .test_support()
                    .child(Select::new(&self.keep)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(tr!("settings.logs_tf.cost")),
            )
            .child(
                div()
                    .text_sm()
                    .child(labelled(ids::SETTINGS_LOG_SPACE, usage)),
            );
        let installation = v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        // A path longer than the field shows whole in the tooltip.
                        div()
                            .id(ids::SETTINGS_PATH)
                            .test_support()
                            .flex_1()
                            .when(!path_text.is_empty(), |el| {
                                el.tooltip(tip(ids::SETTINGS_PATH_TIP, path_text.clone()))
                            })
                            .child(Input::new(&self.path)),
                    )
                    .child(
                        Button::new(ids::SETTINGS_BROWSE)
                            .outline()
                            .px_3()
                            .label(tr!("settings.tf2.browse"))
                            .loading(self.busy == Some(Busy::Browse))
                            .disabled(busy)
                            .on_click(cx.listener(|page, _, window, cx| page.browse(window, cx))),
                    ),
            )
            // Why the path in the field was refused, until the player changes it.
            .children(
                self.failed_path
                    .as_ref()
                    .filter(|(path, _)| *path == path_text)
                    .map(|(_, why)| {
                        div()
                            .text_xs()
                            .text_color(cx.theme().danger)
                            .child(labelled(ids::SETTINGS_PATH_ERROR, why.clone()))
                    }),
            )
            // A row, so the button keeps its own width as v5's `w-fit` does.
            .child(
                h_flex().child(
                    Button::new(ids::SETTINGS_DETECT)
                        .secondary()
                        .px_3()
                        .label(tr!("settings.tf2.detect"))
                        .loading(self.busy == Some(Busy::Detect))
                        .disabled(busy)
                        .on_click(cx.listener(|page, _, window, cx| page.detect(window, cx))),
                ),
            )
            .children(self.candidates.as_ref().map(|select| {
                div()
                    .id(ids::SETTINGS_CANDIDATES)
                    .test_support()
                    .child(Select::new(select))
            }));
        let audio = v_flex()
            .gap_2()
            .text_sm()
            .child(labelled(
                ids::SETTINGS_VOLUME_LABEL,
                tr!(
                    "settings.audio.volume",
                    percent = format::percent(u64::from(volume))
                ),
            ))
            .child(
                div()
                    .id(ids::SETTINGS_VOLUME)
                    .test_support()
                    .child(Slider::new(&self.volume)),
            );
        let cache = v_flex()
            .gap_2()
            .text_sm()
            .child(labelled(
                ids::SETTINGS_CACHE_LABEL,
                tr!("settings.cache.duration", duration = format_hours(hours)),
            ))
            .child(
                div()
                    .id(ids::SETTINGS_CACHE)
                    .test_support()
                    .child(Slider::new(&self.cache_hours)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(tr!("settings.cache.hint")),
            );

        // Resync all is off when nothing is installed or every installed sync already runs.
        let idle = SYNC_CARDS
            .iter()
            .filter_map(|&(row, _, _)| row_state(row, cx))
            .any(|(running, _)| !running);
        let resync_all = Button::new(ids::SETTINGS_RESYNC_ALL)
            .flex_none()
            .outline()
            .label(tr!("settings.stores.resync_all"))
            .disabled(!idle)
            .on_click(|_, _, cx| Self::resync_all(cx));
        // The store rows wait for their status, as v5's cards did; the cache control sits
        // below them either way.
        let stores = v_flex()
            .gap_4()
            .children(
                self.sync_status
                    .is_some()
                    .then(|| SYNC_CARDS.map(|c| self.sync_row(c, cx)))
                    .into_iter()
                    .flatten(),
            )
            .child(cache);
        let content = v_flex()
            .id(ids::page(Page::Settings))
            .test_support()
            .size_full()
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .p(CONTENT_PADDING)
            .child(
                v_flex()
                    .w_full()
                    .max_w(MAX_WIDTH)
                    .mx_auto()
                    .gap_4()
                    .child(card(
                        tr!("settings.app_updates.title"),
                        version,
                        updater::view::settings_content(cx),
                        cx,
                    ))
                    .child(card(
                        tr!("settings.language.title"),
                        tr!("settings.language.description"),
                        Some(language.into_any_element()),
                        cx,
                    ))
                    .child(card(
                        tr!("settings.tf2.title"),
                        tr!("settings.tf2.description"),
                        Some(installation.into_any_element()),
                        cx,
                    ))
                    .child(card(
                        tr!("settings.audio.title"),
                        tr!("settings.audio.description"),
                        Some(audio.into_any_element()),
                        cx,
                    ))
                    .child(card(
                        tr!("settings.storage.title"),
                        tr!("settings.storage.description"),
                        Some(storage),
                        cx,
                    ))
                    .child(card(
                        tr!("settings.logs_tf.title"),
                        tr!("settings.logs_tf.description"),
                        Some(logs_tf.into_any_element()),
                        cx,
                    ))
                    .child(card(
                        labelled(ids::SETTINGS_MATURE_TITLE, tr!("settings.mature.title")),
                        tr!("settings.mature.description"),
                        Some(mature_switch(cx)),
                        cx,
                    ))
                    .child(card_with_action(
                        tr!("settings.stores.title"),
                        tr!("settings.stores.description"),
                        Some(resync_all.into_any_element()),
                        Some(stores.into_any_element()),
                        cx,
                    ))
                    .child(card(
                        tr!("settings.licences.title"),
                        tr!("settings.licences.description"),
                        Some(notices_content(self, cx)),
                        cx,
                    ))
                    .child(card(
                        tr!("settings.help.title"),
                        tr!("settings.help.description"),
                        Some(help_content()),
                        cx,
                    )),
            );
        scroll_area(ids::page_scrollbar(Page::Settings), &self.scroll, content).size_full()
    }
}
