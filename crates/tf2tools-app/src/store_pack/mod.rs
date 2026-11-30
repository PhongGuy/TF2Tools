//! The Sound Store pack dialog: choose, play and import the sounds inside one store file.
//! The dialog opens the file as core's one open pack and closes that pack when it goes away.

pub mod selection;
pub mod text;

use std::ops::Range;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Task,
    TestSupportExt as _, UniformListScrollHandle, WeakEntity, Window, div, px, uniform_list,
};
use tf2tools_core::{DownloadProgress, GbId, StoreFile, StoreItemId, StoreKind};

use self::selection::{PackRow, PackSelection};
use crate::audio::player::Player;
use crate::i18n::tr;
use crate::ids;
use crate::services::{Services, run_blocking};
use crate::store_download::{
    DownloadEvent, DownloadJob, DownloadTarget, Progress, StoreDownloads, format_bytes,
    progress_label,
};
use crate::store_messages::{describe_download, download_stopped};
use crate::tokio_bridge;
use crate::widgets::dialog_frame::{DIALOG_WIDTH, DialogFrame};
use crate::widgets::labelled;
use crate::widgets::scroll::{BAR_WIDTH, scroll_area};

/// One member row's fixed height, so the virtual list can place rows without measuring them.
const ROW_HEIGHT: f32 = 32.;
/// The member list stops growing here and scrolls, so the dialog fits an 800x600 window.
const ROWS_HEIGHT: f32 = 320.;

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
    #[expect(dead_code, reason = "the play buttons drive the page's player")]
    player: WeakEntity<Player>,
    state: PackState,
    progress: Option<Progress>,
    selection: Option<PackSelection>,
    skipped: Vec<(String, String)>,
    opening: Option<Task<()>>,
    relisting: Option<Task<()>>,
    rows_scroll: UniformListScrollHandle,
    _downloads: Vec<Subscription>,
}

impl PackDialog {
    fn new(target: PackTarget, player: WeakEntity<Player>, cx: &mut Context<Self>) -> Self {
        // Closing touches the disk, so it runs off the UI thread; the hook holds no dialog handle.
        cx.on_release(|dialog: &mut Self, cx| {
            let file = dialog.target.file.clone();
            run_blocking(cx, move |s| {
                s.store.close_pack_of(&file);
                Ok(())
            })
            .detach();
        })
        .detach();
        // Redraw on the shared download's busy state, and re-list when this item's import lands.
        let mut downloads = Vec::new();
        if let Some(d) = StoreDownloads::global(cx) {
            downloads.push(cx.observe(&d, |_, _, cx| cx.notify()));
            downloads.push(cx.subscribe(&d, |this: &mut Self, _, event, cx| {
                if let DownloadEvent::Finished { target } = event
                    && target.kind == StoreKind::Sounds
                    && target.item == StoreItemId::GameBanana(this.target.gb)
                {
                    this.relist(cx);
                }
            }));
        }
        let mut dialog = Self {
            target,
            player,
            state: PackState::Opening,
            progress: None,
            selection: None,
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

    /// Opens the pack again, leaving any failure at once.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        self.open(cx);
    }

    // Downloads and lists the pack; progress arrives over a channel because the callback runs
    // on a tokio worker. Dropping the stored task aborts the open.
    fn open(&mut self, cx: &mut Context<Self>) {
        self.state = PackState::Opening;
        self.progress = None;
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
            store.open_pack(&file, &report).await
        });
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
                    Ok(Ok(listing)) => {
                        let rows = listing.members().iter().map(PackRow::from).collect();
                        d.selection = Some(PackSelection::new(rows));
                        d.skipped = listing
                            .skipped()
                            .iter()
                            .map(|s| (s.key().to_owned(), s.reason().to_owned()))
                            .collect();
                        PackState::Ready
                    }
                    Ok(Err(err)) => {
                        let failure = describe_download(StoreKind::Sounds, &err);
                        failure.log("sound pack open");
                        PackState::Failed(failure.message.into())
                    }
                    Err(_) => {
                        let failure = download_stopped("the pack open task stopped unexpectedly");
                        failure.log("sound pack open");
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
            store.open_pack(&file, &|_: DownloadProgress| {}).await
        });
        self.relisting = Some(cx.spawn(async move |this, cx| {
            let result = run.await;
            let _ = this.update(cx, |d, cx| {
                d.relisting = None;
                match result {
                    Ok(Ok(listing)) => {
                        let rows = listing.members().iter().map(PackRow::from).collect();
                        if let Some(selection) = &mut d.selection {
                            selection.refresh(rows);
                        }
                    }
                    Ok(Err(err)) => {
                        let failure = describe_download(StoreKind::Sounds, &err);
                        failure.log("sound pack re-listing");
                        d.state = PackState::Failed(failure.message.into());
                    }
                    Err(_) => {
                        let failure =
                            download_stopped("the pack listing task stopped unexpectedly");
                        failure.log("sound pack re-listing");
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
            kind: StoreKind::Sounds,
            item: StoreItemId::GameBanana(self.target.gb),
            name: self.target.name.clone(),
        };
        let file = self.target.file.clone();
        let win = window.window_handle();
        downloads.update(cx, |d, cx| {
            d.start(target, file, DownloadJob::Members(chosen), win, cx)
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

    // The member rows in `range`: a checkbox with the cut label, the size, and any status.
    fn member_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(selection) = &self.selection else {
            return Vec::new();
        };
        let muted = cx.theme().muted_foreground;
        range
            .filter_map(|i| selection.rows().get(i).map(|row| (i, row)))
            .map(|(i, row)| {
                let check = Checkbox::new(ids::store_pack_check(i))
                    .label(row.shown_label())
                    .checked(selection.is_ticked(i))
                    .disabled(!row.selectable())
                    .on_click(cx.listener(move |d, _: &bool, _, cx| d.toggle(i, cx)));
                let status = text::row_status(row).map(|status| {
                    labelled(
                        div().text_xs().text_color(muted).truncate(),
                        ids::store_pack_status(i),
                        status,
                    )
                });
                h_flex()
                    .h(px(ROW_HEIGHT))
                    .gap_3()
                    .min_w_0()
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
                    text::skipped_header(),
                ))
                .children(lines)
        });
        let count = selection.count();
        let busy = StoreDownloads::global(cx).is_some_and(|d| d.read(cx).is_busy());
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
                    .on_click(cx.listener(|d, _, _, cx| d.toggle_all(cx))),
            )
            .child(
                Button::new(ids::STORE_PACK_DOWNLOAD)
                    .primary()
                    .label(text::download_selected(count))
                    .disabled(busy || count == 0)
                    .on_click(cx.listener(|d, _, window, cx| d.download_selected(window, cx))),
            );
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
        let header = v_flex()
            .gap_2()
            .child(labelled(
                div().text_lg().font_weight(FontWeight::SEMIBOLD),
                ids::STORE_PACK_TITLE,
                text::choose(),
            ))
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(text::description(self.target.file.file_name())),
            );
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

/// Opens "Choose sounds" as a dialog for `target`, playing through `player`. The pack starts
/// opening at once and is closed when the dialog entity is released.
pub fn open_pack_dialog(
    target: PackTarget,
    player: WeakEntity<Player>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<PackDialog> {
    let dialog = cx.new(|cx| PackDialog::new(target, player, cx));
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

/// The player key of member `member` of file `file_index` of item `gb`.
pub fn pack_key(gb: GbId, file_index: usize, member: usize) -> SharedString {
    format!("store-pack:{gb}:{file_index}:{member}").into()
}
