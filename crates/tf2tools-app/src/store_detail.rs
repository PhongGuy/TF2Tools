//! A store item's detail dialog: its name and library badge, the downloadable files, a
//! screenshot carousel for kinds that have screenshots, and a per-store body. Every store
//! page opens items through it.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    TestSupportExt as _, Window, div, px, transparent_black,
};
use tf2tools_core::{
    Availability, Favorite, PackShare, StoreFile, StoreItem, StoreItemId, StoreKind,
};

use crate::library_events::{LibraryChanged, LibraryEvents};
use crate::pages::huds::{HudPlace, hud_place, install_hud};

use crate::favorites::{Favorites, favorite_star};
use crate::i18n::{Phrase, tr};
use crate::ids;
use crate::local_messages::describe_store_status;
use crate::pages::common::badge_of;
use crate::services::{OpError, Services, Tf2Global, run_blocking};
use crate::shell::toast::{ToastKind, toast};
use crate::store_download::{
    DownloadEvent, DownloadTarget, StoreDownloads, busy_tip, download_bar, format_bytes,
    library_page, progress_label, show_in_library, start_whole,
};
use crate::store_messages::{
    describe_files, details_failed_title, files_phrase, listing_stopped, listing_stopped_phrase,
    read_failed,
};
use crate::tokio_bridge;
use crate::widgets::carousel::{Carousel, gallery_keys};
use crate::widgets::detail_header::detail_header;
use crate::widgets::dialog_frame::{DETAIL_WIDTH, DIALOG_WIDTH, DialogFrame, content_max_height};
use crate::widgets::labelled;
use crate::widgets::scroll::scroll_beside;

/// What a tag chip does with its tag when clicked.
pub type OnTag = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// `on_tag` for a chip inside the detail dialog: it closes the dialog, then hands the tag on, so
/// the filtered grid is what the player sees.
pub(crate) fn closing_detail(on_tag: OnTag) -> OnTag {
    Rc::new(move |tag, window, cx| {
        window.close_dialog(cx);
        on_tag(tag, window, cx);
    })
}

// A failed listing's height: one 22.5 px line of message, the 8 px gap and the 32 px Retry.
const FILES_STATUS_HEIGHT: Pixels = px(62.5);

/// The item a detail dialog is about, as the card that opened it knows it.
#[derive(Clone, Debug, PartialEq)]
pub struct DetailItem {
    pub kind: StoreKind,
    pub id: StoreItemId,
    pub name: String,
    pub in_library: bool,
}

impl DetailItem {
    /// The item as its download's buttons and toasts name it.
    pub fn target(&self) -> DownloadTarget {
        DownloadTarget {
            kind: self.kind,
            item: self.id.clone(),
            name: self.name.clone(),
        }
    }
}

type BodyFn = Rc<dyn Fn(&StoreItem, &mut Window, &mut App) -> AnyElement>;
type ActionFn = Rc<dyn Fn(&StoreItem, &mut Window, &mut App) -> Option<AnyElement>>;
type BylineFn = Rc<dyn Fn(&StoreItem) -> Option<String>>;
type PickFn = Rc<dyn Fn(&StoreFile, &mut Window, &mut App)>;
type FileActionFn =
    Rc<dyn Fn(&DetailItem, usize, &StoreFile, &mut Window, &mut App) -> Option<AnyElement>>;

/// What a store kind adds to the dialog: the body under the files (and the carousel, if any),
/// an optional action right of the name block, as v5's Repository and GameBanana buttons, and an
/// optional action beside each file's button.
#[derive(Clone)]
pub struct DetailBody {
    body: BodyFn,
    action: Option<ActionFn>,
    /// Drawn right after the name, before the library badge, as v5's verified check.
    mark: Option<ActionFn>,
    /// Who the author line credits, in place of the row's author.
    byline: Option<BylineFn>,
    /// Set in update mode: every file row hands its file here instead of downloading it.
    update: Option<PickFn>,
    /// Drawn left of each file row's button, given the item, the row's index and its file.
    file_action: Option<FileActionFn>,
}

impl DetailBody {
    /// A kind's body with no header action.
    pub fn new(body: impl Fn(&StoreItem, &mut Window, &mut App) -> AnyElement + 'static) -> Self {
        Self {
            body: Rc::new(body),
            action: None,
            mark: None,
            byline: None,
            update: None,
            file_action: None,
        }
    }

    /// Adds the header action; `None` from it draws nothing.
    pub fn with_action(
        self,
        action: impl Fn(&StoreItem, &mut Window, &mut App) -> Option<AnyElement> + 'static,
    ) -> Self {
        Self {
            action: Some(Rc::new(action)),
            ..self
        }
    }

    /// Adds a mark after the name; `None` from it draws nothing.
    pub fn with_mark(
        self,
        mark: impl Fn(&StoreItem, &mut Window, &mut App) -> Option<AnyElement> + 'static,
    ) -> Self {
        Self {
            mark: Some(Rc::new(mark)),
            ..self
        }
    }

    /// Credits the author line to `byline`'s text instead of the row's author; `None` from it
    /// keeps the row's author.
    pub fn with_byline(self, byline: impl Fn(&StoreItem) -> Option<String> + 'static) -> Self {
        Self {
            byline: Some(Rc::new(byline)),
            ..self
        }
    }

    /// Turns the dialog into the picker for updating a library HUD: each file row reads
    /// "Update with this file", and a click calls `pick` with that file and closes the dialog.
    pub fn with_update(self, pick: impl Fn(&StoreFile, &mut Window, &mut App) + 'static) -> Self {
        Self {
            update: Some(Rc::new(pick)),
            ..self
        }
    }

    /// Adds a control left of every file row's button; `None` from it draws nothing on that row.
    pub fn with_file_action(
        self,
        action: impl Fn(&DetailItem, usize, &StoreFile, &mut Window, &mut App) -> Option<AnyElement>
        + 'static,
    ) -> Self {
        Self {
            file_action: Some(Rc::new(action)),
            ..self
        }
    }

    /// Draws the body for the store row `item`.
    pub fn body(&self, item: &StoreItem, window: &mut Window, cx: &mut App) -> AnyElement {
        (self.body)(item, window, cx)
    }

    /// Draws the header action for `item`, if the kind has one for it.
    pub fn action(
        &self,
        item: &StoreItem,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        self.action.as_ref().and_then(|a| a(item, window, cx))
    }
}

/// Where the item's file listing stands.
pub enum FilesState {
    Loading,
    Ready(Vec<StoreFile>),
    /// The failure, worded in the current language each time it is drawn.
    Failed(Phrase),
}

/// Where the availability check of a favorite the store dropped stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VanishedCheck {
    Checking,
    Available,
    Unavailable,
    /// The check could not reach an answer; Retry asks again.
    Failed,
}

/// The dialog's view: it reads the cached store row and lists the files on open.
pub struct StoreDetail {
    item: DetailItem,
    body: DetailBody,
    store_item: Option<StoreItem>,
    files: FilesState,
    carousel: Entity<Carousel>,
    // Held by the content of a kind with screenshots, so the arrow keys step them.
    focus: FocusHandle,
    // The scroll of everything under the header.
    scroll: ScrollHandle,
    win: AnyWindowHandle,
    _item_task: Task<()>,
    files_task: Option<Task<()>>,
    // Set only for a favorite the store dropped; Download waits for an Available answer.
    vanished: Option<VanishedCheck>,
    check_task: Option<Task<()>>,
    /// Set for a sound or crosshair pack the library holds only part of.
    share: Option<PackShare>,
    share_task: Option<Task<()>>,
    /// A HUD item's copy in the library and whether it is the HUD in TF2; `None` when the
    /// library holds no copy, and for every other kind.
    hud: Option<HudPlace>,
    hud_checked: bool,
    hud_task: Option<Task<()>>,
    // Set while this dialog's own install runs, so the button cannot start a second one.
    installing: bool,
    _subscriptions: Vec<Subscription>,
}

/// Whether `kind`'s items have screenshots; the detail shows its carousel only for these.
pub fn has_screenshots(kind: StoreKind) -> bool {
    matches!(
        kind,
        StoreKind::CuratedHuds | StoreKind::GameBananaHuds | StoreKind::Crosshairs
    )
}

// Whether `kind`'s items are HUDs, which the dialog can put into TF2.
fn is_hud(kind: StoreKind) -> bool {
    matches!(kind, StoreKind::CuratedHuds | StoreKind::GameBananaHuds)
}

// Whether `kind`'s files open as packs, so the library may hold only part of an item.
fn has_pack(kind: StoreKind) -> bool {
    matches!(kind, StoreKind::Sounds | StoreKind::Crosshairs)
}

impl StoreDetail {
    /// Starts reading the store row (for the carousel and body) and listing the files; toasts land in `win`.
    pub fn new(
        item: DetailItem,
        body: DetailBody,
        win: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        let carousel = cx.new(|cx| Carousel::new(Vec::new(), 0, cx));
        let mut subscriptions = Vec::new();
        // Redraw on progress, and mark the item owned when its own download finishes.
        if let Some(downloads) = StoreDownloads::global(cx) {
            subscriptions.push(cx.observe(&downloads, |_, _, cx| cx.notify()));
            subscriptions.push(cx.subscribe(&downloads, |this, _, event, cx| {
                if let DownloadEvent::Finished { target } = event
                    && target.kind == this.item.kind
                    && target.item == this.item.id
                {
                    // A pack pick may leave part of the pack out, so the share is read first.
                    if has_pack(this.item.kind) {
                        this.load_share(true, cx);
                    } else {
                        this.item.in_library = true;
                        this.load_hud(cx);
                        cx.notify();
                    }
                }
            }));
        }
        // A HUD's place is read again whenever the library, what is in TF2 or the TF2 folder changes.
        if is_hud(item.kind) {
            let events = LibraryEvents::global(cx);
            subscriptions
                .push(cx.subscribe(&events, |this, _, _: &LibraryChanged, cx| this.load_hud(cx)));
            if let Some(tf2) = cx.try_global::<Tf2Global>().map(|g| g.0.clone()) {
                subscriptions.push(cx.observe(&tf2, |this, _, cx| this.load_hud(cx)));
            }
        }
        if let Some(favorites) = Favorites::global(cx) {
            subscriptions.push(cx.observe(&favorites, |_, _, cx| cx.notify()));
        }
        let (kind, id) = (item.kind, item.id.clone());
        let read = run_blocking(cx, move |s| {
            s.store
                .store_item(kind, &id)
                .map_err(|e| describe_store_status(&e).into_op(tr!("messages.action.read_store")))
        });
        // A missing row silently leaves the carousel and body empty; an unreadable one also toasts.
        let item_task = cx.spawn(async move |this, cx| match read.await {
            Ok(Some(row)) => {
                let _ = this.update(cx, |d, cx| {
                    let urls = row.images().to_vec();
                    d.carousel.update(cx, |c, cx| c.set_urls(urls, cx));
                    d.store_item = Some(row);
                    cx.notify();
                });
            }
            Ok(None) => {}
            Err(err) => {
                let _ = this.update(cx, |d, cx| {
                    let description = read_failed(&err).text();
                    let _ = d.win.update(cx, |_, window, cx| {
                        toast(
                            window,
                            cx,
                            ToastKind::Error,
                            details_failed_title(),
                            description,
                        )
                    });
                });
            }
        });
        let mut detail = Self {
            item,
            body,
            store_item: None,
            files: FilesState::Loading,
            carousel,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            win,
            _item_task: item_task,
            files_task: None,
            vanished: None,
            check_task: None,
            share: None,
            share_task: None,
            hud: None,
            hud_checked: false,
            hud_task: None,
            installing: false,
            _subscriptions: subscriptions,
        };
        detail.load_files(cx);
        detail.load_hud(cx);
        if has_pack(detail.item.kind) {
            detail.load_share(false, cx);
        }
        detail
    }

    pub fn item(&self) -> &DetailItem {
        &self.item
    }

    /// The cached store row, once read.
    pub fn store_item(&self) -> Option<&StoreItem> {
        self.store_item.as_ref()
    }

    pub fn files(&self) -> &FilesState {
        &self.files
    }

    pub fn carousel(&self) -> &Entity<Carousel> {
        &self.carousel
    }

    /// The part of a sound or crosshair pack the library holds, when it holds some but not all.
    pub fn share(&self) -> Option<PackShare> {
        self.share
    }

    /// Whether the library lookup behind "Install to TF2" has landed; true at once for a kind
    /// that has none.
    pub fn hud_checked(&self) -> bool {
        self.hud_checked
    }

    // Reads the HUD's library copy and whether it is in TF2, off the UI thread. A newer read
    // drops the one before it.
    fn load_hud(&mut self, cx: &mut Context<Self>) {
        if !is_hud(self.item.kind) {
            self.hud_checked = true;
            return;
        }
        let read = self.read_hud(cx);
        self.hud_task = Some(cx.spawn(async move |this, cx| {
            let place = read.await;
            let _ = this.update(cx, |d, cx| d.hud_read(place, cx));
        }));
    }

    fn read_hud(&self, cx: &App) -> Task<Result<Option<HudPlace>, OpError>> {
        let id = self.item.id.clone();
        let tf2 = cx.try_global::<Tf2Global>();
        let tf2 = tf2.and_then(|g| g.0.read(cx).install().cloned());
        run_blocking(cx, move |s| hud_place(s, &id, tf2.as_ref()))
    }

    // A failed read keeps the last answer.
    fn hud_read(&mut self, place: Result<Option<HudPlace>, OpError>, cx: &mut Context<Self>) {
        match place {
            Ok(place) => self.hud = place,
            Err(err) => tracing::warn!("could not read a store HUD's library copy: {err}"),
        }
        self.hud_checked = true;
        cx.notify();
    }

    // Installs the library copy as the HUDs page does. The install belongs to no dialog, so
    // closing this one leaves it running. Whatever its end, the place is read again before
    // the button comes back, so a finished install never shows it for a moment.
    fn install(&mut self, cx: &mut Context<Self>) {
        let Some(place) = self.hud.as_ref().filter(|_| !self.installing) else {
            return;
        };
        self.installing = true;
        cx.notify();
        let installing = install_hud(place.id.clone(), place.name.clone(), self.win, cx);
        cx.spawn(async move |this, cx| {
            installing.await;
            let Ok(read) = this.update(cx, |d, cx| d.read_hud(cx)) else {
                return;
            };
            let place = read.await;
            let _ = this.update(cx, |d, cx| {
                d.installing = false;
                d.hud_read(place, cx);
            });
        })
        .detach();
    }

    // "Install to TF2" for a library HUD, or the disabled "In TF2" mark once it is the HUD in
    // TF2. The button waits for its own install and for a download of the item.
    fn tf2_action(&self, downloading: bool, cx: &mut Context<Self>) -> Option<Button> {
        let place = self.hud.as_ref()?;
        if place.active {
            let label = tr!("huds.button.installed");
            return Some(
                Button::new(ids::STORE_DETAIL_IN_TF2)
                    .outline()
                    .small()
                    .icon(IconName::CircleCheck)
                    .label(label.clone())
                    .accessibility_label(label)
                    .disabled(true),
            );
        }
        let label = tr!("store_detail.button.install_to_tf2");
        Some(
            Button::new(ids::STORE_DETAIL_INSTALL)
                .primary()
                .small()
                .label(label.clone())
                .accessibility_label(label)
                .loading(self.installing)
                .disabled(self.installing || downloading)
                .on_click(cx.listener(|this, _, _, cx| this.install(cx))),
        )
    }

    // Reads the item's pack share; `owned` marks the item in the library once it lands, as a
    // finished download does. A failed read keeps the last share.
    fn load_share(&mut self, owned: bool, cx: &mut Context<Self>) {
        let StoreItemId::GameBanana(gb) = self.item.id else {
            return;
        };
        let kind = self.item.kind;
        let read = run_blocking(cx, move |s| {
            s.store
                .pack_share(kind, gb)
                .map_err(|e| describe_store_status(&e).into_op(tr!("messages.action.read_store")))
        });
        self.share_task = Some(cx.spawn(async move |this, cx| {
            let share = read.await;
            let _ = this.update(cx, |d, cx| {
                match share {
                    Ok(share) => d.share = share,
                    Err(err) => tracing::warn!("could not read a pack's share: {err}"),
                }
                d.item.in_library |= owned;
                cx.notify();
            });
        }));
    }

    // Only a whole item is owned; a partly held pack still offers its files.
    fn whole(&self) -> bool {
        self.item.in_library && self.share.is_none()
    }

    /// Lists the files again after a failure.
    pub fn retry_files(&mut self, cx: &mut Context<Self>) {
        self.load_files(cx);
    }

    /// Marks the item as a favorite the store dropped and checks whether it can still be
    /// downloaded: this session's answer if there is one, else a new check. A failed check
    /// is never remembered, so a reopen or Retry asks again.
    pub fn mark_vanished(&mut self, cx: &mut Context<Self>) {
        // A check already running answers this call too.
        if self.vanished == Some(VanishedCheck::Checking) {
            return;
        }
        let (kind, id) = (self.item.kind, self.item.id.clone());
        let cached = Favorites::global(cx).and_then(|f| f.read(cx).checked(kind, &id));
        if let Some(answer) = cached {
            self.vanished = Some(check_of(answer));
            self.check_task = None;
            cx.notify();
            return;
        }
        self.vanished = Some(VanishedCheck::Checking);
        if !tokio_bridge::is_running(cx) {
            tokio_bridge::init(cx);
        }
        let store = cx.global::<Services>().store.clone();
        let asked = id.clone();
        let job = tokio_bridge::spawn(cx, async move { store.check_favorite(kind, &asked).await });
        self.check_task = Some(cx.spawn(async move |this, cx| {
            let answer = match job.await {
                Ok(Ok(answer)) => Some(answer),
                Ok(Err(err)) => {
                    tracing::warn!("could not check a vanished favorite: {err}");
                    None
                }
                Err(_) => None,
            };
            let _ = this.update(cx, |d, cx| {
                d.check_task = None;
                d.vanished = Some(match answer {
                    Some(answer) => {
                        if let Some(favorites) = Favorites::global(cx) {
                            favorites.update(cx, |f, _| f.record_check(kind, id, answer));
                        }
                        check_of(answer)
                    }
                    None => VanishedCheck::Failed,
                });
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Checks the vanished item again after a failure.
    pub fn retry_check(&mut self, cx: &mut Context<Self>) {
        self.mark_vanished(cx);
    }

    /// The vanished item's check, or `None` for an item the store still lists.
    pub fn vanished_check(&self) -> Option<&VanishedCheck> {
        self.vanished.as_ref()
    }

    // The note under the header for a vanished item, with Retry after a failed check.
    fn check_note(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let check = self.vanished?;
        let theme = cx.theme();
        let (text, color) = match check {
            VanishedCheck::Checking => (tr!("store_detail.check.checking"), theme.muted_foreground),
            VanishedCheck::Available => {
                (tr!("store_detail.check.available"), theme.muted_foreground)
            }
            VanishedCheck::Unavailable => (
                tr!("store_detail.check.unavailable"),
                theme.muted_foreground,
            ),
            VanishedCheck::Failed => (tr!("store_detail.check.failed"), theme.danger),
        };
        let retry = (check == VanishedCheck::Failed).then(|| {
            let label = tr!("store_detail.check.retry");
            Button::new(ids::store_detail_retry_check(self.item.kind, &self.item.id))
                .outline()
                .label(label.clone())
                .accessibility_label(label)
                .on_click(cx.listener(|this, _, _, cx| this.retry_check(cx)))
        });
        Some(
            h_flex()
                .gap_3()
                .items_center()
                .child(labelled(
                    div().text_sm().text_color(color),
                    ids::STORE_DETAIL_CHECK,
                    text,
                ))
                .children(retry)
                .into_any_element(),
        )
    }

    /// Starts file `index` through `StoreDownloads`; false when busy, absent, or a vanished
    /// item's check has not found the file still served.
    pub fn download(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        if self.blocked() {
            return false;
        }
        let FilesState::Ready(files) = &self.files else {
            return false;
        };
        let Some(file) = files.get(index) else {
            return false;
        };
        start_whole(self.item.target(), file.clone(), self.win, cx)
    }

    // A vanished item offers its files only once the check says they are still served.
    fn blocked(&self) -> bool {
        self.vanished.is_some_and(|v| v != VanishedCheck::Available)
    }

    // The listing goes over the network, so it runs on the tokio bridge, started on demand.
    fn load_files(&mut self, cx: &mut Context<Self>) {
        self.files = FilesState::Loading;
        if !tokio_bridge::is_running(cx) {
            tokio_bridge::init(cx);
        }
        let store = cx.global::<Services>().store.clone();
        let (kind, id) = (self.item.kind, self.item.id.clone());
        let job = tokio_bridge::spawn(cx, async move { store.item_files(kind, &id).await });
        self.files_task = Some(cx.spawn(async move |this, cx| {
            // The raw error reaches the developer log now; the player's line is worded when drawn.
            let result = match job.await {
                Ok(Ok(files)) => Ok(files),
                Ok(Err(err)) => {
                    describe_files(kind, &err).log("store file listing");
                    Err(files_phrase(kind, &err))
                }
                Err(_) => {
                    listing_stopped("the file listing task stopped unexpectedly".to_owned())
                        .log("store file listing");
                    Err(listing_stopped_phrase())
                }
            };
            let _ = this.update(cx, |d, cx| d.files_loaded(result, cx));
        }));
        cx.notify();
    }

    fn files_loaded(&mut self, result: Result<Vec<StoreFile>, Phrase>, cx: &mut Context<Self>) {
        self.files_task = None;
        // A failure shows only inline with Retry: a toast would repeat it, or speak for a closed dialog.
        self.files = match result {
            Ok(files) => FilesState::Ready(files),
            Err(message) => FilesState::Failed(message),
        };
        cx.notify();
    }

    // One file row: its name and size, and its own Download button. `waiting` is `busy` for a
    // download of another item, which the button then says on hover.
    fn file_row(
        &self,
        index: usize,
        file: &StoreFile,
        busy: bool,
        waiting: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let action = self
            .body
            .file_action
            .as_ref()
            .and_then(|a| a(&self.item, index, file, window, cx));
        let muted = cx.theme().muted_foreground;
        let button = if let Some(pick) = self.body.update.clone() {
            // Update mode picks the file that replaces the library HUD, owned or not.
            let label = tr!("store_detail.button.update_with");
            let file = file.clone();
            let button = Button::new(ids::store_file(index))
                .label(label.clone())
                .accessibility_label(label)
                .primary()
                .disabled(busy)
                .on_click(cx.listener(move |_, _, window, cx| {
                    pick(&file, window, cx);
                    window.close_dialog(cx);
                }));
            busy_tip(button, waiting)
        } else {
            let curated = self.item.kind == StoreKind::CuratedHuds;
            // Curated re-downloads replace the HUD in place; a GameBanana item is owned once.
            let whole = self.whole();
            let (label, owned_gb) = match (whole, curated) {
                (true, true) => (tr!("store_download.button.redownload"), false),
                (true, false) => (tr!("store_download.button.in_library"), true),
                _ => (tr!("store_download.button.download"), false),
            };
            let blocked = self.blocked();
            let button = Button::new(ids::store_file(index))
                .label(label.clone())
                .accessibility_label(label)
                .disabled(busy || owned_gb || blocked)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.download(index, cx);
                }));
            let button = busy_tip(button, waiting && !owned_gb && !blocked);
            if whole {
                button.secondary()
            } else {
                button.primary()
            }
        };
        h_flex()
            .w_full()
            .gap_3()
            .justify_between()
            .child(
                v_flex()
                    .min_w_0()
                    .child(div().text_sm().child(file.file_name().to_owned()))
                    .children(
                        file.size().map(|size| {
                            div().text_xs().text_color(muted).child(format_bytes(size))
                        }),
                    ),
            )
            .child(h_flex().gap_2().children(action).child(button))
            .into_any_element()
    }

    fn files_section(
        &self,
        busy: bool,
        waiting: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        match &self.files {
            // Held at the failure's height, one line and the Retry button, so the dialog keeps still.
            FilesState::Loading => div()
                .min_h(FILES_STATUS_HEIGHT)
                .text_sm()
                .text_color(muted)
                .child(tr!("store_detail.files.loading"))
                .into_any_element(),
            FilesState::Failed(message) => v_flex()
                .gap_2()
                .items_start()
                .child(labelled(
                    div().text_sm().text_color(cx.theme().danger),
                    ids::STORE_FILES_ERROR,
                    message.text(),
                ))
                .child(
                    Button::new(ids::STORE_FILES_RETRY)
                        .outline()
                        .label(tr!("widgets.store_error.retry"))
                        .on_click(cx.listener(|this, _, _, cx| this.retry_files(cx))),
                )
                .into_any_element(),
            FilesState::Ready(files) if files.is_empty() => div()
                .text_sm()
                .text_color(muted)
                .child(tr!("store_detail.files.none"))
                .into_any_element(),
            FilesState::Ready(files) => v_flex()
                .gap_2()
                .children(
                    files
                        .iter()
                        .enumerate()
                        .map(|(i, file)| self.file_row(i, file, busy, waiting, window, cx)),
                )
                .into_any_element(),
        }
    }
}

impl Render for StoreDetail {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (mine, busy, progress) = match StoreDownloads::global(cx) {
            Some(d) => {
                let d = d.read(cx);
                (
                    d.is_downloading(self.item.kind, &self.item.id),
                    d.is_busy(),
                    d.progress(),
                )
            }
            None => (false, false, None),
        };
        let badge_text = match self.share {
            Some(share) => crate::store_pack::text::in_library_part(share.held, share.total),
            // Both HUD stores name an owned HUD alike, so the two tabs' details match.
            None if matches!(
                self.item.kind,
                StoreKind::CuratedHuds | StoreKind::GameBananaHuds
            ) =>
            {
                tr!("store_detail.badge.downloaded")
            }
            None => tr!("store_download.button.in_library"),
        };
        // Update mode is about replacing the library copy, so it shows no ownership badge.
        let owned = (self.item.in_library || self.share.is_some()) && self.body.update.is_none();
        let badge = owned.then(|| {
            badge_of(
                ids::STORE_DETAIL_BADGE,
                Tag::secondary(),
                transparent_black(),
                badge_text,
            )
        });
        let author = self
            .store_item
            .as_ref()
            .map(|row| {
                self.body
                    .byline
                    .as_ref()
                    .and_then(|b| b(row))
                    .unwrap_or_else(|| row.author().to_owned())
            })
            .filter(|a| !a.is_empty())
            .map(|a| {
                labelled(
                    div().text_sm().text_color(cx.theme().muted_foreground),
                    ids::STORE_DETAIL_AUTHOR,
                    tr!(
                        "addon_store.card.by",
                        author = crate::i18n::format::credit(&a)
                    ),
                )
            });
        // The progress covers the file rows in place, so nothing under them moves.
        let cover = cx.theme().popover;
        let progress_el = mine.then(|| {
            let label = SharedString::from(progress_label(progress));
            v_flex()
                .id(ids::STORE_DETAIL_PROGRESS)
                .aria_label(label.clone())
                .test_support()
                .absolute()
                .inset_0()
                .justify_center()
                .bg(cover)
                .gap_1()
                .child(div().text_sm().child(label))
                .child(download_bar(ids::STORE_DETAIL_BAR, progress))
        });
        let mark = self.store_item.as_ref().and_then(|row| {
            let mark = self.body.mark.as_ref()?;
            mark(row, window, cx)
        });
        // An owned item offers the way to its library page; the click leaves the dialog first.
        let show = library_page(self.item.kind).filter(|_| owned).map(|page| {
            let win = self.win;
            let label = tr!("store_download.toast.show_in_library");
            Button::new(ids::STORE_DETAIL_SHOW)
                .outline()
                .small()
                .label(label.clone())
                .accessibility_label(label)
                .on_click(move |_, window, cx| {
                    window.close_dialog(cx);
                    show_in_library(page, win, cx);
                })
        });
        let tf2_action = owned.then(|| self.tf2_action(mine, cx)).flatten();
        // The mark sits right after the name, then the badge and the buttons, 8 px apart as
        // v5's row; the buttons drop to a line of their own where the name block is narrow.
        let badge = match (mark, badge, show) {
            (None, badge, None) => badge.map(IntoElement::into_any_element),
            (mark, badge, show) => Some(
                h_flex()
                    .max_w_full()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .children(mark)
                    .children(badge)
                    .children(show)
                    .children(tf2_action)
                    .into_any_element(),
            ),
        };
        let (action, body) = match self.store_item.as_ref() {
            Some(row) => (
                self.body.action(row, window, cx),
                Some(self.body.body(row, window, cx)),
            ),
            None => (None, None),
        };
        // The star snapshots the store row; with no row yet it can only unstar a cached favorite.
        let (kind, id) = (self.item.kind, &self.item.id);
        let favorite = match self.store_item.as_ref() {
            Some(row) => Some(Favorite::from_item(kind, row)),
            None => Favorites::global(cx).and_then(|f| f.read(cx).get(kind, id).cloned()),
        };
        let star = favorite.map(|f| favorite_star(ids::store_detail_favorite(kind, id), f, cx));
        // The files sit right under the title so they stay on screen above a tall carousel.
        // v5 caps the dialog at 90% of the window (`max-h-[90vh]`) and scrolls its body; here
        // the header stays, so the bar in the box padding starts below the close X.
        let scrolled = v_flex()
            .id(ids::STORE_DETAIL_BODY)
            .test_support()
            .min_h_0()
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .gap_4()
            .child(
                div()
                    .relative()
                    .child(self.files_section(busy, busy && !mine, window, cx))
                    .children(progress_el),
            )
            // A 16:9 box has no content height to defend, so a short window would squash it.
            .children(
                has_screenshots(self.item.kind)
                    .then(|| div().flex_shrink_0().child(self.carousel.clone())),
            )
            .children(body);
        let root = v_flex();
        let root = if has_screenshots(self.item.kind) {
            gallery_keys(root, &self.focus, &self.carousel)
        } else {
            root
        };
        root.id(ids::STORE_DETAIL)
            .test_support()
            .w_full()
            .max_h(content_max_height(window, cx))
            .gap_4()
            // v5's header: the badge rides 8 px after the name, the author on the line below,
            // and the kind's action at the top right beside that block.
            .child(detail_header(
                ids::STORE_DETAIL_NAME,
                self.item.name.clone().into(),
                badge,
                author.map(IntoElement::into_any_element),
                star.into_iter().chain(action),
                window,
                cx,
            ))
            .children(self.check_note(cx))
            .child(scroll_beside(ids::STORE_DETAIL_SCROLLBAR, &self.scroll, scrolled).min_h_0())
    }
}

fn check_of(answer: Availability) -> VanishedCheck {
    match answer {
        Availability::Available => VanishedCheck::Available,
        Availability::Unavailable | _ => VanishedCheck::Unavailable,
    }
}

/// v5's detail width: `max-w-lg` for sounds, `max-w-2xl` for the rest.
pub fn detail_width(kind: StoreKind) -> Pixels {
    match kind {
        StoreKind::Sounds => DIALOG_WIDTH,
        StoreKind::CuratedHuds
        | StoreKind::GameBananaHuds
        | StoreKind::Crosshairs
        | StoreKind::Addons
        | _ => DETAIL_WIDTH,
    }
}

/// Opens the dialog (`ids::STORE_DETAIL`) and returns its view.
pub fn open_detail(
    item: DetailItem,
    body: DetailBody,
    window: &mut Window,
    cx: &mut App,
) -> Entity<StoreDetail> {
    let win = window.window_handle();
    let item_kind = item.kind;
    let detail = cx.new(|cx| StoreDetail::new(item, body, win, cx));
    let view = detail.clone();
    let frame = DialogFrame::new(detail_width(item_kind));
    // Deferred, as confirm does, so the click that opened it cannot pull focus back out. A
    // gallery takes focus from the dialog so the arrow keys reach it with no click first.
    window.defer(cx, move |window, cx| {
        let focus = has_screenshots(item_kind).then(|| view.read(cx).focus.clone());
        window.open_dialog(cx, move |dialog, window, cx| {
            frame
                .apply(dialog, &*window, &*cx)
                .child(frame.measure(view.clone()))
        });
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
    });
    detail
}
