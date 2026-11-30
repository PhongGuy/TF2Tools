//! The Sound Store pack dialog: choose, play and import the sounds inside one store file.
//! The dialog opens the file as core's one open pack and closes that pack when it goes away.

pub mod selection;
pub mod text;

use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Task, TestSupportExt as _, WeakEntity,
    Window, div,
};
use tf2tools_core::{DownloadProgress, GbId, StoreFile, StoreKind};

use self::selection::{PackRow, PackSelection};
use crate::audio::player::Player;
use crate::i18n::tr;
use crate::ids;
use crate::services::{Services, run_blocking};
use crate::store_download::{Progress, progress_label};
use crate::store_messages::{describe_download, download_stopped};
use crate::tokio_bridge;
use crate::widgets::dialog_frame::{DIALOG_WIDTH, DialogFrame};
use crate::widgets::labelled;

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
        let mut dialog = Self {
            target,
            player,
            state: PackState::Opening,
            progress: None,
            selection: None,
            skipped: Vec::new(),
            opening: None,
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
            PackState::Ready => None,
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
