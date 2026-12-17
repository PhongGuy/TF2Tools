//! The local Addons page: the mastercomfig addons in the library, installed or not, then the
//! GameBanana add-ons.

mod gamebanana;
pub mod model;

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AsyncApp, Context, ElementId, Entity, EventEmitter,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement, Pixels, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled, Subscription, TestSupportExt as _,
    WeakEntity, Window, div, px,
};
use tf2tools_core::{
    AddonEntry, AddonName, LogLevel, MoveDirection, MovementKeys, NewLogEntry, StoreItemId,
    StoreKind, Tf2Install,
};

use crate::activity;
use crate::addon_updates::AddonUpdates;
use crate::gb_addon_installs::GbAddonInstalls;
use crate::i18n::tr;
use crate::ids;
use crate::library_events::{LibraryChanged, LibraryEvents};
use crate::local_messages::{describe_library, describe_tf2_install};
use crate::pages::common::{badge_of, card_frame, no_tf2_warning};
use crate::pages::graphics::jobs;
use crate::pages::profiles::probe::Tf2Probe;
use crate::services::{OpError, Services, Tf2State, require_tf2, run_blocking, tf2_state};
use crate::shell::CONTENT_PADDING;
use crate::shell::confirm::{Confirm, confirm};
use crate::shell::route::{NavigateTo, Page};
use crate::shell::toast::{ToastKind, toast, toast_error};
use crate::store_download::StoreDownloads;
use crate::widgets::card_grid::{SHELL_CHROME_WIDTH, cell_width, columns_for, stretch_rows};
use crate::widgets::scroll::scroll_area;
use crate::widgets::{Named as _, label_or_named, labelled};
use model::{AddonAction, actions, count_line, movement_off, movement_on_text, needs_tf2};

/// The Addons page. Built fresh on each visit; it reloads when TF2's state or the library changes.
pub struct AddonsPage {
    win: AnyWindowHandle,
    addons: Rc<[AddonEntry]>,
    loaded: bool,
    /// Whether a load with a TF2 install has adopted the addons found in tf/custom.
    adopted: bool,
    /// Bumped by each reload, so a slower, older load never overwrites a newer one.
    load_generation: u64,
    updates: Entity<AddonUpdates>,
    gb: Entity<GbAddonInstalls>,
    /// The addon this page works on now and what it does to it.
    busy: Option<(AddonName, AddonAction)>,
    scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<NavigateTo> for AddonsPage {}

impl AddonsPage {
    /// Needs the `Services` and `Tf2Global` globals. The first load adopts addons found in
    /// tf/custom (with a TF2 install), then lists the library, off the UI thread.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tf2 = cx.observe(&tf2_state(cx), |page, _, cx| page.reload(cx));
        let events = LibraryEvents::global(cx);
        let library = cx.subscribe(&events, |page, _, _: &LibraryChanged, cx| page.reload(cx));
        // Reinstalls and downloads (progress and their end) redraw the cards they work on.
        let updates = AddonUpdates::global(cx);
        let updating = cx.observe(&updates, |_, _, cx| cx.notify());
        let downloads = StoreDownloads::install(cx);
        let downloading = cx.observe(&downloads, |_, _, cx| cx.notify());
        let gb = GbAddonInstalls::global(cx);
        let gb_changed = cx.observe(&gb, |_, _, cx| cx.notify());
        let mut page = Self {
            win: window.window_handle(),
            addons: Rc::from(Vec::new()),
            loaded: false,
            adopted: false,
            load_generation: 0,
            updates,
            gb,
            busy: None,
            scroll: ScrollHandle::new(),
            _subscriptions: vec![tf2, library, updating, downloading, gb_changed],
        };
        page.reload(cx);
        page.gb.update(cx, |gb, cx| gb.check_updates(cx));
        page
    }

    /// True once a load has ended, failed or not.
    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// The library's addons from the last load, in `list_addons` order.
    pub fn addons(&self) -> &[AddonEntry] {
        &self.addons
    }

    /// v5's `isAnyBusy`: an operation of this page, a pending or running reinstall, any
    /// store download, or a GameBanana add-on operation.
    pub fn is_any_busy(&self, cx: &App) -> bool {
        self.busy.is_some()
            || self.updates.read(cx).is_busy()
            || self.gb.read(cx).is_busy()
            || StoreDownloads::global(cx).is_some_and(|d| d.read(cx).is_busy())
    }

    // Marks `busy`, runs `op` off the UI thread, toasts its (title, description) or the error,
    // then clears `busy`. A success reloads through LibraryChanged, a failure reloads directly.
    fn run(
        &mut self,
        busy: (AddonName, AddonAction),
        op: impl FnOnce(&Services) -> Result<(SharedString, SharedString), OpError> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.busy = Some(busy);
        cx.notify();
        let running = run_blocking(cx, op);
        let win = self.win;
        cx.spawn(async move |page, cx| announce(win, page, running.await, cx))
            .detach();
    }

    fn install(
        &mut self,
        name: AddonName,
        display: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tf2 = match require_tf2(cx) {
            Ok(tf2) => tf2,
            Err(err) => return toast_error(window, cx, &err),
        };
        self.copy(name, display, tf2, cx);
    }

    // Copies the addon into TF2 in one background job, which first checks for mastercomfig's
    // base. A missing base asks "Install both?"; `busy` holds from the click to the answer.
    // After a yes the copy runs without the page, so leaving during the download still lands.
    fn copy(&mut self, name: AddonName, display: String, tf2: Tf2Install, cx: &mut Context<Self>) {
        self.busy = Some((name.clone(), AddonAction::Install));
        cx.notify();
        let job = {
            let copy = copy_job(
                name.clone(),
                display.clone(),
                tf2.clone(),
                Tf2Probe::get(cx),
            );
            let tf2 = tf2.clone();
            run_blocking(cx, move |s| {
                if jobs::needs_base(s, &tf2) {
                    return Ok(Installed::NeedsBase);
                }
                copy(s).map(|(title, text)| Installed::Done(title, text))
            })
        };
        let win = self.win;
        cx.spawn(async move |page, cx| match job.await {
            Ok(Installed::NeedsBase) => {
                // Nothing is copied yet; with the page gone there is no one to ask.
                if page.upgrade().is_none() {
                    return;
                }
                if !jobs::ask_and_install_base(win, tf2.clone(), cx).await {
                    let _ = page.update(cx, |page, cx| {
                        page.busy = None;
                        cx.notify();
                    });
                    return;
                }
                let job = cx.update(|cx| {
                    let copy = copy_job(name, display, tf2, Tf2Probe::get(cx));
                    run_blocking(cx, copy)
                });
                announce(win, page, job.await, cx);
            }
            Ok(Installed::Done(title, text)) => announce(win, page, Ok((title, text)), cx),
            Err(err) => announce(win, page, Err(err), cx),
        })
        .detach();
    }

    fn uninstall(
        &mut self,
        name: AddonName,
        display: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tf2 = match require_tf2(cx) {
            Ok(tf2) => tf2,
            Err(err) => return toast_error(window, cx, &err),
        };
        let probe = Tf2Probe::get(cx);
        self.run(
            (name.clone(), AddonAction::Uninstall),
            move |s| {
                // TF2 saves its binds on exit, so it would undo the restored movement keys.
                if name.is_null_movement() {
                    jobs::refuse_while_running(&*probe)?;
                }
                s.library.uninstall_addon(&name, &tf2).map_err(|e| {
                    describe_tf2_install(&e).into_op(tr!("messages.action.uninstall_addon"))
                })?;
                let message = tr!("addons.activity.uninstalled", name = display).to_string();
                activity::write(
                    s,
                    &NewLogEntry::new(LogLevel::Info, "addon_store", "uninstall", message),
                );
                let title = tr!("addons.toast.uninstalled", name = display);
                Ok((title, movement_note(&name, true).into()))
            },
            cx,
        );
    }

    // Asks first; only a confirmed answer deletes, and an answer that lands after the page was
    // dropped deletes nothing. Core also removes the addon from tf/custom when TF2 is known.
    fn delete(
        &mut self,
        name: AddonName,
        display: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = confirm(Confirm::delete_addon(&display), window, cx);
        cx.spawn(async move |page, cx| {
            if !answer.recv().await.unwrap_or(false) {
                return;
            }
            let _ = page.update(cx, |page, cx| {
                // Read TF2 only once answered, so a path change during the dialog counts.
                let tf2 = tf2_state(cx).read(cx).install().cloned();
                let probe = Tf2Probe::get(cx);
                page.run(
                    (name.clone(), AddonAction::Delete),
                    move |s| {
                        // As with uninstall: a running TF2 would undo the restored keys.
                        let restores = tf2.is_some() && name.is_null_movement();
                        if restores {
                            jobs::refuse_while_running(&*probe)?;
                        }
                        s.library.delete_addon(&name, tf2.as_ref()).map_err(|e| {
                            describe_library(&e).into_op(tr!("messages.action.delete_addon"))
                        })?;
                        let message = tr!("addons.activity.deleted", name = display).to_string();
                        let entry = NewLogEntry::new(LogLevel::Info, "addon", "delete", message);
                        activity::write(s, &entry);
                        let title = tr!("addons.toast.removed", name = display);
                        Ok((title, movement_note(&name, restores).into()))
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    // Downloads the store's newest release into the library through `AddonUpdates`, which
    // reads the release file itself and, for an installed addon, reinstalls it afterwards.
    fn update(
        &mut self,
        name: AddonName,
        display: String,
        installed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let win = window.window_handle();
        self.updates
            .update(cx, |u, cx| u.start(name, display, installed, win, cx));
    }

    // Lists the library in the background, adopting tf/custom's addons first on the first load
    // that knows TF2. A failed adoption only warns; a failed list toasts through the window.
    // The GameBanana add-ons are listed again too, which catches files deleted by hand.
    fn reload(&mut self, cx: &mut Context<Self>) {
        self.gb.update(cx, |gb, cx| gb.reload(cx));
        self.load_generation += 1;
        let generation = self.load_generation;
        let tf2 = tf2_state(cx).read(cx).install().cloned();
        let adopt = !self.adopted && tf2.is_some();
        let loading = run_blocking(cx, move |s| {
            if let (true, Some(tf2)) = (adopt, &tf2)
                && let Err(err) = s.library.adopt_installed_addons(tf2)
            {
                tracing::warn!(error = %err, "adopting installed addons failed");
            }
            s.library
                .list_addons(tf2.as_ref())
                .map_err(|e| describe_library(&e).into_op(tr!("messages.action.load_addons")))
        });
        let win = self.win;
        cx.spawn(async move |page, cx| {
            let loaded = loading.await;
            let current = page
                .update(cx, |page, cx| {
                    if page.load_generation != generation {
                        return false;
                    }
                    if let Ok(addons) = &loaded {
                        page.addons = addons.as_slice().into();
                    }
                    page.adopted |= adopt;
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

    // The count line on the left; v5's outline "Browse Add-on Store" on the right.
    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let gb = self.gb.read(cx).entries();
        let library = self.addons.len() + gamebanana::shown(gb).count();
        let installed = self.addons.iter().filter(|a| a.is_installed()).count()
            + gamebanana::shown(gb).filter(|e| e.is_installed()).count();
        h_flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_4()
            .child(labelled(
                div().text_sm().text_color(cx.theme().muted_foreground),
                ids::ADDONS_COUNT,
                count_line(library, installed),
            ))
            .child(
                Button::new(ids::ADDONS_BROWSE)
                    .outline()
                    .icon(IconName::Store)
                    .label(tr!("addons.button.browse"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(NavigateTo(Page::AddonStore)))),
            )
    }

    // The mastercomfig addons when there are any: "Installed Add-ons" (or its empty card), then
    // "Your Library" when anything is left over. Then the GameBanana add-ons, when any.
    fn sections(&self, columns: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let rest = self.is_any_busy(cx);
        let card = cell_width(window.viewport_size().width - SHELL_CHROME_WIDTH, columns);
        let gb = self.gb.clone();
        let any_gb = gamebanana::shown(gb.read(cx).entries()).next().is_some();
        let gb_section =
            any_gb.then(|| gamebanana::gb_section(&gb, columns, card, rest, window, cx));
        let mastercomfig =
            (!self.addons.is_empty()).then(|| self.mastercomfig(columns, card, window, cx));
        v_flex()
            .gap_6()
            .children(mastercomfig)
            .children(gb_section)
            .into_any_element()
    }

    fn mastercomfig(
        &self,
        columns: usize,
        card: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = CardState {
            card,
            rest: self.is_any_busy(cx),
            has_tf2: tf2_state(cx).read(cx).install().is_some(),
            installing: self
                .busy
                .as_ref()
                .filter(|(_, action)| *action == AddonAction::Install)
                .map(|(name, _)| name.clone()),
            updates: self.updates.clone(),
            downloads: StoreDownloads::global(cx),
        };
        let (installed, library): (Vec<&AddonEntry>, Vec<&AddonEntry>) =
            self.addons.iter().partition(|a| a.is_installed());
        let installed_body = if installed.is_empty() {
            empty_card(
                ids::ADDONS_INSTALLED_EMPTY,
                tr!("addons.empty.installed_title"),
                tr!("addons.empty.installed_body"),
                cx,
            )
            .py_8()
            .into_any_element()
        } else {
            rows(&installed, columns, &state, window, cx)
        };
        v_flex()
            .gap_6()
            .child(section(
                ids::ADDONS_INSTALLED,
                tr!("addons.heading.installed"),
                installed_body,
            ))
            .children((!library.is_empty()).then(|| {
                section(
                    ids::ADDONS_LIBRARY,
                    tr!("addons.heading.library"),
                    rows(&library, columns, &state, window, cx),
                )
            }))
            .into_any_element()
    }

    // v5's empty library: the Puzzle state with a primary "Browse Add-on Store".
    fn empty_library(&self, cx: &mut Context<Self>) -> AnyElement {
        empty_card(
            ids::ADDONS_EMPTY,
            tr!("addons.empty.library_title"),
            tr!("addons.empty.library_body"),
            cx,
        )
        .py_12()
        .child(
            div().flex().justify_center().pb_8().child(
                Button::new(ids::ADDONS_EMPTY_BROWSE)
                    .primary()
                    .icon(IconName::Store)
                    .label(tr!("addons.button.browse"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(NavigateTo(Page::AddonStore)))),
            ),
        )
        .into_any_element()
    }
}

// What an install job did: copied (with its toast pair), or found mastercomfig missing and
// copied nothing.
enum Installed {
    Done(SharedString, SharedString),
    NeedsBase,
}

// Copies the addon into TF2 and logs it; resolves to the success toast's title and text.
// For Null-Canceling Movement the text names the keys it bound, and `probe` says whether
// TF2 must restart before they work.
fn copy_job(
    name: AddonName,
    display: String,
    tf2: Tf2Install,
    probe: Arc<dyn Fn() -> bool + Send + Sync>,
) -> impl FnOnce(&Services) -> Result<(SharedString, SharedString), OpError> + Send + 'static {
    move |s| {
        let movement = s
            .library
            .install_addon(&name, &tf2)
            .map_err(|e| describe_tf2_install(&e).into_op(tr!("messages.action.install_addon")))?;
        let message = tr!("addons.activity.installed", name = display).to_string();
        activity::write(
            s,
            &NewLogEntry::new(LogLevel::Info, "addon_store", "install", message),
        );
        let mut text = tr!("addons.toast.installed", name = display).to_string();
        if let Some(keys) = movement {
            text = format!("{text}. {}", movement_line(&keys, probe()));
        }
        Ok((tr!("addons.toast.installed_title"), text.into()))
    }
}

// The toast line for the keys Null-Canceling Movement now uses, in W, A, S, D order.
pub(crate) fn movement_line(keys: &MovementKeys, running: bool) -> String {
    let order = [
        (MoveDirection::Forward, "forward"),
        (MoveDirection::Left, "left"),
        (MoveDirection::Back, "back"),
        (MoveDirection::Right, "right"),
    ];
    let bound: Vec<String> = order
        .iter()
        .flat_map(|(d, _)| keys.keys(*d).to_vec())
        .collect();
    let missing: Vec<&str> = order
        .iter()
        .filter(|(d, _)| keys.keys(*d).is_empty())
        .map(|(_, word)| *word)
        .collect();
    movement_on_text(&bound, &missing, running)
}

// The movement-keys line a toast body carries when `restored` and `name` is Null-Canceling
// Movement; empty otherwise, so the toast is its title alone.
fn movement_note(name: &AddonName, restored: bool) -> String {
    match restored && name.is_null_movement() {
        true => movement_off().to_string(),
        false => String::new(),
    }
}

// Toasts `done` in `win`, announces LibraryChanged on success outside the page (so it lands
// even when the page is gone), then clears `busy` and, after a failure, reloads a live page.
fn announce(
    win: AnyWindowHandle,
    page: WeakEntity<AddonsPage>,
    done: Result<(SharedString, SharedString), OpError>,
    cx: &mut AsyncApp,
) {
    let ok = done.is_ok();
    cx.update(|cx| {
        let _ = win.update(cx, |_, window, cx| match done {
            Ok((title, description)) => toast(window, cx, ToastKind::Success, title, description),
            Err(err) => toast_error(window, cx, &err),
        });
        if ok {
            LibraryEvents::changed(cx);
        }
    });
    let _ = page.update(cx, |page, cx| {
        page.busy = None;
        cx.notify();
        if !ok {
            page.reload(cx)
        }
    });
}

impl Render for AddonsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let missing = matches!(tf2_state(cx).read(cx), Tf2State::Missing { .. });
        let warning = missing.then(|| no_tf2_warning(ids::ADDONS_NO_TF2, tr!("addons.no_tf2"), cx));
        let body = self.loaded.then(|| {
            if self.addons.is_empty()
                && gamebanana::shown(self.gb.read(cx).entries())
                    .next()
                    .is_none()
            {
                self.empty_library(cx)
            } else {
                let columns = columns_for(window.viewport_size().width - SHELL_CHROME_WIDTH);
                self.sections(columns, window, cx)
            }
        });
        let content = v_flex()
            .id(ids::page(Page::Addons))
            .test_support()
            .size_full()
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .p(CONTENT_PADDING)
            .gap_6()
            .children(warning)
            .child(self.header(cx))
            .children(body);
        scroll_area(ids::page_scrollbar(Page::Addons), &self.scroll, content).size_full()
    }
}

// A titled section, its heading labelled for the tests and the pilot.
fn section(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    body: AnyElement,
) -> impl IntoElement {
    v_flex()
        .gap_3()
        .child(labelled(
            div().text_lg().font_weight(FontWeight::SEMIBOLD),
            id,
            title,
        ))
        .child(body)
}

// v5's EmptyState inside a Card: a Puzzle icon, the title and a muted description.
fn empty_card(
    id: &'static str,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    cx: &App,
) -> impl IntoElement + ParentElement + Styled {
    let muted = cx.theme().muted_foreground;
    card_frame(cx).id(id).test_support().child(
        v_flex()
            .items_center()
            .px_6()
            .py_4()
            .child(
                Icon::new(IconName::Puzzle)
                    .with_size(Size::Size(px(48.)))
                    .text_color(muted)
                    .mb_4(),
            )
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title.into()),
            )
            .child(
                div()
                    .mt_1()
                    .max_w(px(384.))
                    .text_sm()
                    .text_center()
                    .text_color(muted)
                    .child(description.into()),
            ),
    )
}

// The addons as v5's responsive grid of stretch rows.
fn rows(
    addons: &[&AddonEntry],
    columns: usize,
    state: &CardState,
    window: &Window,
    cx: &mut Context<AddonsPage>,
) -> AnyElement {
    let cards = addons
        .iter()
        .map(|addon| addon_card(addon, state, window, cx))
        .collect();
    stretch_rows(cards, columns)
}

/// What every card's buttons depend on beyond the addon itself.
struct CardState {
    /// One card's width in the grid, which decides what its header and footer have room for.
    card: Pixels,
    /// v5's `isAnyBusy`: every addon button rests.
    rest: bool,
    has_tf2: bool,
    /// The addon this page installs now; its footer reads "Installing...".
    installing: Option<AddonName>,
    updates: Entity<AddonUpdates>,
    downloads: Option<Entity<StoreDownloads>>,
}

impl CardState {
    // The busy footer's label for `name`: its reinstall or this page's install reads
    // "Installing...", its download (or a reinstall waiting on one) "Downloading...".
    fn busy_label(&self, name: &AddonName, cx: &App) -> Option<SharedString> {
        let updates = self.updates.read(cx);
        if self.installing.as_ref() == Some(name) || updates.is_installing(name) {
            return Some(tr!("addons.button.installing"));
        }
        let item = StoreItemId::Addon(name.clone());
        let downloading = self
            .downloads
            .as_ref()
            .is_some_and(|d| d.read(cx).is_downloading(StoreKind::Addons, &item));
        (downloading || updates.is_pending(name)).then(|| tr!("common.size.downloading"))
    }
}

/// Below this card width the installed tag goes under the name, so the name keeps the row.
pub(super) const ROOMY_CARD: Pixels = px(280.);

/// The label width each of a footer's `labelled` buttons has on a card `card` wide, beside
/// `icons` icon-only buttons; a label wider than this goes icon-only, so the row stays inside.
pub(super) fn footer_label_budget(card: Pixels, labelled: usize, icons: usize) -> Pixels {
    // The card's side padding, the row's gaps, a 32 px square per icon button, and a labelled
    // button's own icon, gap and padding.
    let (padding, gap, square, chrome) = (px(48.), px(8.), px(32.), px(52.));
    let gaps = gap * (labelled + icons).saturating_sub(1) as f32;
    (card - padding - gaps - square * icons as f32) / labelled.max(1) as f32 - chrome
}

// v5's library AddonCard: name with a check when installed and current, the installed tag,
// the description, then the footer buttons `model::actions` picks for its state.
fn addon_card(
    addon: &AddonEntry,
    state: &CardState,
    window: &Window,
    cx: &mut Context<AddonsPage>,
) -> AnyElement {
    let (danger, primary, muted, theme_fg, border) = {
        let theme = cx.theme();
        (
            theme.danger,
            theme.primary,
            theme.muted_foreground,
            theme.foreground,
            theme.border,
        )
    };
    let name = addon.name();
    let display = addon.display_name().to_owned();
    let (installed, update) = (addon.is_installed(), addon.update_available());
    let footer = actions(installed, update);
    let beside_update = footer.contains(&AddonAction::Update);
    // Delete is always an icon, and so is Uninstall beside Update; the rest carry labels
    // while the card has room for them.
    let icons = footer
        .iter()
        .filter(|&&a| a == AddonAction::Delete || (a == AddonAction::Uninstall && beside_update))
        .count();
    let budget = footer_label_budget(state.card, footer.len() - icons, icons);
    let worded = |button: Button, text: SharedString| {
        label_or_named(button.flex_1(), text, budget, window, cx)
    };
    let disabled =
        |action: AddonAction| state.rest || (needs_tf2(action, installed) && !state.has_tf2);
    // Each handler gets its own copy of the addon's names, as the listener outlives this render.
    let on = |action: AddonAction| {
        let (name, display) = (name.clone(), display.clone());
        cx.listener(move |page: &mut AddonsPage, _, window, cx| {
            let (name, display) = (name.clone(), display.clone());
            match action {
                AddonAction::Install => page.install(name, display, window, cx),
                AddonAction::Uninstall => page.uninstall(name, display, window, cx),
                AddonAction::Delete => page.delete(name, display, window, cx),
                AddonAction::Update => page.update(name, display, installed, window, cx),
            }
        })
    };
    let busy_footer = state.busy_label(name, cx).map(|label| {
        Button::new(ids::addon_busy(name))
            .outline()
            .flex_1()
            .loading(true)
            .disabled(true)
            .label(label)
            .into_any_element()
    });
    let buttons: Vec<AnyElement> = match busy_footer {
        Some(button) => vec![button],
        None => footer
            .iter()
            .map(|&action| match action {
                AddonAction::Update => worded(
                    Button::new(ids::addon_update(name))
                        .primary()
                        .icon(IconName::RefreshCw),
                    tr!("addons.button.update"),
                )
                .disabled(disabled(action))
                .on_click(on(action))
                .into_any_element(),
                AddonAction::Install => {
                    let button = worded(
                        Button::new(ids::addon_install(name)).icon(IconName::Download),
                        tr!("addons.button.install"),
                    )
                    .disabled(disabled(action))
                    .on_click(on(action));
                    // Install is the card's primary action unless Update takes that place.
                    if beside_update {
                        button.outline().into_any_element()
                    } else {
                        button.primary().into_any_element()
                    }
                }
                AddonAction::Uninstall => {
                    let button = Button::new(ids::addon_uninstall(name))
                        .outline()
                        // Unplug, as on the other pages, so it never reads as Delete's trash can.
                        .icon(IconName::Unplug)
                        .disabled(disabled(action))
                        .on_click(on(action));
                    if beside_update {
                        button
                            .named(tr!("addons.button.uninstall"))
                            .into_any_element()
                    } else {
                        worded(button, tr!("addons.button.uninstall")).into_any_element()
                    }
                }
                AddonAction::Delete => Button::new(ids::addon_delete(name))
                    .ghost()
                    .icon(Icon::new(IconName::Trash).text_color(danger))
                    .named(tr!("addons.button.delete"))
                    .disabled(disabled(action))
                    .on_click(on(action))
                    .into_any_element(),
            })
            .collect(),
    };
    let check = (installed && !update).then(|| {
        div()
            .id(ids::addon_check(name))
            .test_support()
            .flex_none()
            .child(
                Icon::new(IconName::CircleCheck)
                    .with_size(Size::Medium)
                    .text_color(primary),
            )
    });
    card_frame(cx)
        .id(ids::addon_card(name))
        .accessibility_id(ids::addon_card(name).to_string())
        .aria_label(addon.display_name().to_owned())
        .test_support()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        // v5's Card: py-6 gap-6, a pb-2 header (title, tag right), a pb-2 growing content.
        .px_6()
        .py_6()
        .gap_6()
        .child({
            let title = h_flex()
                .min_w_0()
                .flex_1()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .truncate()
                        .line_height(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(addon.display_name().to_owned()),
                )
                .children(check);
            let tag = h_flex().flex_none().child(badge_of(
                ids::addon_tag(name),
                Tag::secondary().outline().text_color(theme_fg),
                border,
                addon.installed_tag().to_owned(),
            ));
            if state.card < ROOMY_CARD {
                v_flex()
                    .min_w_0()
                    .gap_1p5()
                    .pb_2()
                    .child(title.flex_none().w_full())
                    .child(tag)
            } else {
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap_2()
                    .pb_2()
                    .child(title)
                    .child(tag)
            }
        })
        .child(
            div().flex_1().pb_2().child(
                div()
                    .id(ids::addon_description(name))
                    .test_support()
                    .text_sm()
                    .text_color(muted)
                    .child(addon.description().to_owned()),
            ),
        )
        .child(h_flex().w_full().gap_2().children(buttons))
        .into_any_element()
}
