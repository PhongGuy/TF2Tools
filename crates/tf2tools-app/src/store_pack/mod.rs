//! The store pack dialog: choose and import the sounds or crosshairs inside one store file.
//! Sounds play from the list, crosshairs show thumbnails. The dialog opens the file as core's
//! one open pack and closes that pack when it goes away.

pub mod selection;
pub mod text;

use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ObjectFit, ParentElement as _, Render, RenderImage, SharedString, Styled as _,
    StyledImage as _, Subscription, Task, TestSupportExt as _, UniformListScrollHandle, WeakEntity,
    Window, div, img, px, uniform_list,
};
use tf2tools_core::{
    DownloadProgress, GbId, PackListing, StoreFile, StoreItemId, StoreKind, to_tf2_wav,
};

use self::selection::{PackRow, PackSelection};
use crate::audio::player::{NowPlaying, Player};
use crate::i18n::tr;
use crate::ids;
use crate::previews::to_render_image;
use crate::services::{OpError, Services, run_blocking};
use crate::store_detail::DetailItem;
use crate::store_download::{
    DownloadEvent, DownloadJob, DownloadTarget, Progress, StoreDownloads, busy_tip, format_bytes,
    progress_label,
};
use crate::store_messages::{StoreFailure, describe_download, download_stopped};
use crate::tokio_bridge;
use crate::widgets::dialog_frame::{DIALOG_WIDTH, DialogFrame};
use crate::widgets::scroll::{BAR_WIDTH, scroll_area};
use crate::widgets::{Named as _, labelled};

/// One member row's fixed height, so the virtual list can place rows without measuring them.
const ROW_HEIGHT: f32 = 32.;
/// The member list stops growing here and scrolls, so the dialog fits an 800x600 window.
const ROWS_HEIGHT: f32 = 320.;
/// A crosshair row's thumbnail square, placeholder included.
const THUMB_SIZE: f32 = 28.;

/// What the dialog lists: sounds it plays through the page's player, or crosshairs it shows.
#[derive(Clone)]
pub enum PackFlavour {
    Sounds(WeakEntity<Player>),
    Crosshairs,
}

/// Member thumbnails by row, made ready to draw off the UI thread.
type Thumbs = Vec<Option<Arc<RenderImage>>>;

/// The store file a pack dialog opens, with the item it belongs to.
#[derive(Debug, Clone)]
pub struct PackTarget {
    pub gb: GbId,
    pub name: String,
    pub file_index: usize,
    pub file: StoreFile,
}

/// Where the dialog stands on opening its pack; a failure keeps its worded message.
pub enum PackState {
    Opening,
    Ready,
    Failed(SharedString),
}

/// The pack dialog's state: the target, the open progress, and the listing once open.
pub struct PackDialog {
    target: PackTarget,
    flavour: PackFlavour,
    state: PackState,
    progress: Option<Progress>,
    selection: Option<PackSelection>,
    thumbs: Thumbs,
    skipped: Vec<(String, String)>,
    opening: Option<Task<()>>,
    relisting: Option<Task<()>>,
    rows_scroll: UniformListScrollHandle,
    _downloads: Vec<Subscription>,
}

impl PackDialog {
    fn new(target: PackTarget, flavour: PackFlavour, cx: &mut Context<Self>) -> Self {
        // Closing touches the disk, so it runs off the UI thread; the hook holds no dialog handle.
        // A member still in the player stops with it, since its pack is going away.
        cx.on_release(|dialog: &mut Self, cx| {
            if let Some(player) = dialog.player() {
                let prefix = dialog.key_prefix();
                player.update(cx, |player, cx| {
                    if player
                        .now_playing()
                        .is_some_and(|now| now.key.starts_with(prefix.as_str()))
                    {
                        player.stop(cx);
                    }
                });
            }
            let file = dialog.target.file.clone();
            run_blocking(cx, move |s| {
                s.store.close_pack_of(&file);
                Ok(())
            })
            .detach();
        })
        .detach();
        // Redraw on the player's state and the shared download's busy state, and re-list when
        // this item's import lands.
        let mut downloads = Vec::new();
        let kind = target.file.kind();
        if let PackFlavour::Sounds(player) = &flavour
            && let Some(p) = player.upgrade()
        {
            downloads.push(cx.observe(&p, |_, _, cx| cx.notify()));
        }
        if let Some(d) = StoreDownloads::global(cx) {
            downloads.push(cx.observe(&d, |_, _, cx| cx.notify()));
            downloads.push(cx.subscribe(&d, move |this: &mut Self, _, event, cx| {
                if let DownloadEvent::Finished { target } = event
                    && target.kind == kind
                    && target.item == StoreItemId::GameBanana(this.target.gb)
                {
                    this.relist(cx);
                }
            }));
        }
        let mut dialog = Self {
            target,
            flavour,
            state: PackState::Opening,
            progress: None,
            selection: None,
            thumbs: Vec::new(),
            skipped: Vec::new(),
            opening: None,
            relisting: None,
            rows_scroll: UniformListScrollHandle::new(),
            _downloads: downloads,
        };
        dialog.open(cx);
        dialog
    }

    /// Whether the pack is opening, listed, or failed to open.
    pub fn state(&self) -> &PackState {
        &self.state
    }

    /// The pack's members and ticks, once it has opened.
    pub fn selection(&self) -> Option<&PackSelection> {
        self.selection.as_ref()
    }

    // The page's player, for a sound pack whose page still exists.
    fn player(&self) -> Option<Entity<Player>> {
        match &self.flavour {
            PackFlavour::Sounds(player) => player.upgrade(),
            PackFlavour::Crosshairs => None,
        }
    }

    fn kind(&self) -> StoreKind {
        self.target.file.kind()
    }

    /// Opens the pack again, leaving any failure at once.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        self.open(cx);
    }

    // Downloads and lists the pack; progress arrives over a channel because the callback runs
    // on a tokio worker. Dropping the stored task aborts the open.
    fn open(&mut self, cx: &mut Context<Self>) {
        self.state = PackState::Opening;
        self.progress = None;
        // A re-list still in flight belongs to the old listing; it must not refresh or fail this one.
        self.relisting = None;
        if !tokio_bridge::is_running(cx) {
            tokio_bridge::init(cx);
        }
        let (tx, rx) = async_channel::unbounded::<Progress>();
        let store = cx.global::<Services>().store.clone();
        let file = self.target.file.clone();
        let run = tokio_bridge::spawn(cx, async move {
            let report = move |p: DownloadProgress| {
                let _ = tx.try_send(p.into());
            };
            store.open_pack(&file, &report).await.map(with_thumbs)
        });
        let kind = self.kind();
        self.opening = Some(cx.spawn(async move |this, cx| {
            while let Ok(p) = rx.recv().await {
                let _ = this.update(cx, |d, cx| {
                    d.progress = Some(p);
                    cx.notify();
                });
            }
            let result = run.await;
            let _ = this.update(cx, |d, cx| {
                d.opening = None;
                d.state = match result {
                    Ok(Ok((listing, thumbs))) => {
                        let rows = listing.members().iter().map(PackRow::from).collect();
                        d.selection = Some(PackSelection::new(rows));
                        d.thumbs = thumbs;
                        d.skipped = listing
                            .skipped()
                            .iter()
                            .map(|s| (s.key().to_owned(), s.reason().to_owned()))
                            .collect();
                        PackState::Ready
                    }
                    Ok(Err(err)) => {
                        let failure = describe_download(kind, &err);
                        failure.log("store pack open");
                        PackState::Failed(failure.message.into())
                    }
                    Err(_) => {
                        let failure = download_stopped("the pack open task stopped unexpectedly");
                        failure.log("store pack open");
                        PackState::Failed(failure.message.into())
                    }
                };
                cx.notify();
            });
        }));
        cx.notify();
    }

    // Lists the open pack again for fresh `in_library` marks, staying Ready meanwhile; the same
    // file reuses the open pack, so nothing is fetched. A failed re-listing fails like an open.
    fn relist(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.state, PackState::Ready) {
            return;
        }
        let store = cx.global::<Services>().store.clone();
        let file = self.target.file.clone();
        let run = tokio_bridge::spawn(cx, async move {
            store
                .open_pack(&file, &|_: DownloadProgress| {})
                .await
                .map(with_thumbs)
        });
        let kind = self.kind();
        self.relisting = Some(cx.spawn(async move |this, cx| {
            let result = run.await;
            let _ = this.update(cx, |d, cx| {
                d.relisting = None;
                match result {
                    Ok(Ok((listing, thumbs))) => {
                        let rows = listing.members().iter().map(PackRow::from).collect();
                        if let Some(selection) = &mut d.selection {
                            selection.refresh(rows);
                        }
                        d.thumbs = thumbs;
                    }
                    Ok(Err(err)) => {
                        let failure = describe_download(kind, &err);
                        failure.log("store pack re-listing");
                        d.state = PackState::Failed(failure.message.into());
                    }
                    Err(_) => {
                        let failure =
                            download_stopped("the pack listing task stopped unexpectedly");
                        failure.log("store pack re-listing");
                        d.state = PackState::Failed(failure.message.into());
                    }
                }
                cx.notify();
            });
        }));
    }

    // Imports the ticked members through the app's one store download.
    fn download_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(selection), Some(downloads)) = (&self.selection, StoreDownloads::global(cx))
        else {
            return;
        };
        let chosen = selection.chosen();
        if chosen.is_empty() {
            return;
        }
        let target = DownloadTarget {
            kind: self.kind(),
            item: StoreItemId::GameBanana(self.target.gb),
            name: self.target.name.clone(),
        };
        let file = self.target.file.clone();
        let win = window.window_handle();
        downloads.update(cx, |d, cx| {
            d.start(target, file, DownloadJob::Members(chosen), win, cx)
        });
    }

    // Every member key of this dialog's file starts with this, so the release hook can find them.
    fn key_prefix(&self) -> String {
        format!("store-pack:{}:{}:", self.target.gb, self.target.file_index)
    }

    // Plays member `index` as import would write it: a usable member goes through the same WAV
    // conversion on the tokio worker, a refused one plays raw so the player hears why.
    fn play(&mut self, index: usize, cx: &mut Context<Self>) {
        let (Some(row), Some(player)) = (
            self.selection.as_ref().and_then(|s| s.rows().get(index)),
            self.player(),
        ) else {
            return;
        };
        let now = NowPlaying {
            key: pack_key(self.target.gb, self.target.file_index, index),
            name: row.shown_label().into(),
            subtitle: self.target.name.clone().into(),
        };
        let (key, usable) = (row.key.clone(), row.usable());
        let file = self.target.file.clone();
        let store = cx.global::<Services>().store.clone();
        player.update(cx, |player, cx| {
            player
                .toggle_with(
                    now,
                    move |cx| {
                        let run = tokio_bridge::spawn(cx, async move {
                            let bytes = store.pack_audio(&file, &key).await?;
                            match usable {
                                true => Ok(to_tf2_wav(&bytes).map(Cow::into_owned)),
                                false => Ok(Ok(bytes)),
                            }
                        });
                        cx.spawn(async move |_| match run.await {
                            Ok(Ok(Ok(wav))) => Ok(wav),
                            Ok(Ok(Err(err))) => Err(play_failed(StoreFailure::new(
                                tr!("sound_store.pack.audio.unreadable"),
                                err.to_string(),
                            ))),
                            Ok(Err(err)) => Err(play_failed(text::describe_pack_audio(&err))),
                            Err(join) => Err(play_failed(StoreFailure::new(
                                tr!("sound_store.pack.audio.unreadable"),
                                join.to_string(),
                            ))),
                        })
                    },
                    cx,
                )
                .detach()
        });
    }

    fn toggle(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(selection) = &mut self.selection {
            selection.toggle(index);
            cx.notify();
        }
    }

    // One button flips between ticking every selectable member and clearing them all.
    fn toggle_all(&mut self, cx: &mut Context<Self>) {
        if let Some(selection) = &mut self.selection {
            match selection.all_selected() {
                true => selection.select_none(),
                false => selection.select_all(),
            }
            cx.notify();
        }
    }

    // The member rows in `range`: a play button for a sound that can be previewed or a crosshair's
    // thumbnail, a checkbox with the cut label, any status, and the size.
    fn member_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(selection) = &self.selection else {
            return Vec::new();
        };
        let muted = cx.theme().muted_foreground;
        let player = self.player();
        let crosshairs = matches!(self.flavour, PackFlavour::Crosshairs);
        let kind = self.kind();
        let (gb, file_index) = (self.target.gb, self.target.file_index);
        range
            .filter_map(|i| selection.rows().get(i).map(|row| (i, row)))
            .map(|(i, row)| {
                let check = Checkbox::new(ids::store_pack_check(i))
                    .label(row.shown_label())
                    .checked(selection.is_ticked(i))
                    .disabled(!row.selectable())
                    .on_click(cx.listener(move |d, _: &bool, _, cx| d.toggle(i, cx)));
                let status = text::row_status(kind, row).map(|status| {
                    labelled(
                        div().text_xs().text_color(muted).truncate(),
                        ids::store_pack_status(i),
                        status,
                    )
                });
                let thumb =
                    crosshairs.then(|| thumbnail(i, self.thumbs.get(i).cloned().flatten(), muted));
                let play = (!crosshairs && row.previewable).then(|| {
                    let key = pack_key(gb, file_index, i);
                    let playing = player
                        .as_ref()
                        .and_then(|p| p.read(cx).state_of(&key))
                        .is_some();
                    let button = Button::new(ids::store_pack_play(i)).outline().small();
                    let button = match playing {
                        true => button
                            .icon(IconName::Square)
                            .named(tr!("sounds.button.stop")),
                        false => button.icon(IconName::Play).named(tr!("sounds.button.play")),
                    };
                    button.on_click(cx.listener(move |d, _, _, cx| d.play(i, cx)))
                });
                h_flex()
                    .h(px(ROW_HEIGHT))
                    .gap_3()
                    .min_w_0()
                    .children(play)
                    .children(thumb)
                    .child(div().flex_1().min_w_0().overflow_hidden().child(check))
                    .children(status)
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child(format_bytes(row.size)),
                    )
                    .into_any_element()
            })
            .collect()
    }

    // The listing: the virtual member list, any archives that did not open, and the footer.
    fn ready_body(&self, selection: &PackSelection, cx: &mut Context<Self>) -> AnyElement {
        let n = selection.rows().len();
        let tall = (n as f32 * ROW_HEIGHT).min(ROWS_HEIGHT);
        let list = uniform_list(
            ids::STORE_PACK_ROWS,
            n,
            cx.processor(|d, range, _, cx| d.member_rows(range, cx)),
        )
        .track_scroll(&self.rows_scroll)
        .test_support()
        .w_full()
        .h(px(tall))
        .pr(BAR_WIDTH);
        let list = scroll_area(ids::STORE_PACK_SCROLLBAR, &self.rows_scroll, list);
        let skipped = (!self.skipped.is_empty()).then(|| {
            let warning = cx.theme().warning;
            let lines = self.skipped.iter().enumerate().map(|(i, (key, reason))| {
                labelled(
                    div().text_xs().text_color(warning),
                    ids::store_pack_skip(i),
                    text::skipped_line(key, reason),
                )
            });
            v_flex()
                .gap_1()
                .child(labelled(
                    div().text_sm().text_color(warning),
                    ids::STORE_PACK_SKIPPED,
                    text::skipped_header(self.kind()),
                ))
                .children(lines)
        });
        let count = selection.count();
        // A download of this very pack shows its progress here, so only another item's is named.
        let item = StoreItemId::GameBanana(self.target.gb);
        let (busy, waiting) = StoreDownloads::global(cx).map_or((false, false), |d| {
            let d = d.read(cx);
            (d.is_busy(), d.holds(self.kind(), &item))
        });
        let all = match selection.all_selected() {
            true => text::select_none(),
            false => text::select_all(),
        };
        let footer = h_flex()
            .justify_end()
            .gap_2()
            .child(
                Button::new(ids::STORE_PACK_SELECT_ALL)
                    .outline()
                    .label(all)
                    .disabled(!selection.any_selectable())
                    .on_click(cx.listener(|d, _, _, cx| d.toggle_all(cx))),
            )
            .child(busy_tip(
                Button::new(ids::STORE_PACK_DOWNLOAD)
                    .primary()
                    .label(text::download_selected(count))
                    .disabled(busy || count == 0)
                    .on_click(cx.listener(|d, _, window, cx| d.download_selected(window, cx))),
                waiting && count > 0,
            ));
        v_flex()
            .gap_4()
            .child(list)
            .children(skipped)
            .child(footer)
            .into_any_element()
    }
}

impl Render for PackDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        // Until the pack lists a row with a play button, the line does not offer to play one.
        let playable = self
            .selection
            .as_ref()
            .is_some_and(|s| s.rows().iter().any(|row| row.previewable));
        let header = v_flex()
            .gap_2()
            .child(labelled(
                div().text_lg().font_weight(FontWeight::SEMIBOLD),
                ids::STORE_PACK_TITLE,
                text::choose(self.kind()),
            ))
            .child(labelled(
                div().text_sm().text_color(muted),
                ids::STORE_PACK_DESCRIPTION,
                text::description(self.kind(), self.target.file.file_name(), playable),
            ));
        let body = match &self.state {
            PackState::Opening => Some(
                labelled(
                    div().text_sm().text_color(muted),
                    ids::STORE_PACK_PROGRESS,
                    progress_label(self.progress),
                )
                .into_any_element(),
            ),
            PackState::Failed(message) => Some(
                v_flex()
                    .gap_2()
                    .items_start()
                    .child(labelled(
                        div().text_sm().text_color(cx.theme().danger),
                        ids::STORE_PACK_ERROR,
                        message.clone(),
                    ))
                    .child(
                        Button::new(ids::STORE_PACK_RETRY)
                            .outline()
                            .label(tr!("widgets.store_error.retry"))
                            .on_click(cx.listener(|this, _, _, cx| this.retry(cx))),
                    )
                    .into_any_element(),
            ),
            PackState::Ready => self
                .selection
                .as_ref()
                .map(|selection| self.ready_body(selection, cx)),
        };
        v_flex()
            .id(ids::STORE_PACK)
            .test_support()
            .gap_4()
            .child(header)
            .children(body)
    }
}

/// Opens "Choose sounds" or "Choose crosshairs" as a dialog for `target`, as `flavour` says.
/// The pack starts opening at once and is closed when the dialog entity is released.
pub fn open_pack_dialog(
    target: PackTarget,
    flavour: PackFlavour,
    window: &mut Window,
    cx: &mut App,
) -> Entity<PackDialog> {
    let dialog = cx.new(|cx| PackDialog::new(target, flavour, cx));
    let body = dialog.clone();
    // Deferred so the click that opened it cannot pull focus back out.
    window.defer(cx, move |window, cx| {
        let frame = DialogFrame::new(DIALOG_WIDTH);
        window.open_dialog(cx, move |d, window, cx| {
            frame
                .apply(d, &*window, &*cx)
                .child(frame.measure(body.clone()))
        });
    });
    dialog
}

/// A store detail file row's "Choose sounds" or "Choose crosshairs" (`ids::store_pack_choose`):
/// it opens that file's pack dialog with `flavour`, and waits while any download runs, saying so
/// on hover when it is another item's. A non-GameBanana item gets no button.
pub fn choose_button(
    flavour: &PackFlavour,
    item: &DetailItem,
    index: usize,
    file: &StoreFile,
    cx: &App,
) -> Option<AnyElement> {
    let StoreItemId::GameBanana(gb) = item.id else {
        return None;
    };
    let (busy, waiting) = StoreDownloads::global(cx).map_or((false, false), |d| {
        let d = d.read(cx);
        (d.is_busy(), d.holds(item.kind, &item.id))
    });
    let label = text::choose(file.kind());
    let target = PackTarget {
        gb,
        name: item.name.clone(),
        file_index: index,
        file: file.clone(),
    };
    let flavour = flavour.clone();
    let button = Button::new(ids::store_pack_choose(index))
        .outline()
        .label(label.clone())
        .accessibility_label(label)
        .disabled(busy)
        .on_click(move |_, window, cx| {
            open_pack_dialog(target.clone(), flavour.clone(), window, cx);
        });
    Some(busy_tip(button, waiting).into_any_element())
}

// Runs on the tokio worker beside the open, so no thumbnail is converted during render.
fn with_thumbs(listing: PackListing) -> (PackListing, Thumbs) {
    let thumbs = listing
        .members()
        .iter()
        .map(|m| {
            m.thumbnail()
                .and_then(|t| to_render_image(t.width(), t.height(), t.pixels().to_vec()))
        })
        .collect();
    (listing, thumbs)
}

// A crosshair row's square: its thumbnail, or a crosshair icon so every row keeps its shape.
fn thumbnail(index: usize, image: Option<Arc<RenderImage>>, muted: gpui_kit::Hsla) -> AnyElement {
    let frame = div()
        .id(ids::store_pack_thumb(index))
        .test_support()
        .size(px(THUMB_SIZE))
        .flex_none()
        .flex()
        .items_center()
        .justify_center();
    match image {
        Some(image) => frame
            .child(img(image).size_full().object_fit(ObjectFit::Contain))
            .into_any_element(),
        None => frame
            .child(Icon::new(IconName::Crosshair).text_color(muted))
            .into_any_element(),
    }
}

// The player reads only the plain message; the raw error goes to the developer log.
fn play_failed(failure: StoreFailure) -> OpError {
    failure.log("sound pack play");
    OpError::core(tr!("messages.action.play_sound"), failure.message)
}

/// The player key of member `member` of file `file_index` of item `gb`.
pub fn pack_key(gb: GbId, file_index: usize, member: usize) -> SharedString {
    format!("store-pack:{gb}:{file_index}:{member}").into()
}
