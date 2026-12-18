//! A store card's shortcut past the detail dialog: an item with exactly one file downloads
//! straight from its card's Download button.

use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::{App, Context, Entity, Subscription, Task, Window};
use tf2tools_core::StoreItemId;

use crate::gb_card::OpenCard;
use crate::library_mark::LibraryMark;
use crate::services::Services;
use crate::store_detail::DetailItem;
use crate::store_download::start_whole;
use crate::store_grid::StoreGrid;
use crate::tokio_bridge;

/// The one file listing a store's cards may have in flight for their Download buttons. Its
/// owner redraws the cards when it notifies and cancels it when the cards are hidden.
#[derive(Default)]
pub struct QuickDownload {
    listing: Option<(StoreItemId, Task<()>)>,
}

impl QuickDownload {
    /// The item whose files are being listed, so its card can show it is working.
    pub fn listing(&self) -> Option<&StoreItemId> {
        self.listing.as_ref().map(|(id, _)| id)
    }

    /// Drops the listing in flight, so nothing happens when its answer lands.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.listing.take().is_some() {
            cx.notify();
        }
    }

    // The answer is in: the card stops showing it is working, and this task runs on to act.
    fn landed(&mut self, cx: &mut Context<Self>) {
        if let Some((_, task)) = self.listing.take() {
            task.detach();
        }
        cx.notify();
    }

    /// Lists `item`'s files off the UI thread, replacing any listing in flight. Exactly one
    /// file starts its download through `StoreDownloads`, toasting in `window`; none, several
    /// or a failed listing call `open`, which shows the detail dialog. An answer that lands
    /// under an open dialog does nothing, and a start refused by a running download is dropped.
    pub fn start(
        &mut self,
        item: DetailItem,
        open: OpenCard,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !tokio_bridge::is_running(cx) {
            tokio_bridge::init(cx);
        }
        let store = cx.global::<Services>().store.clone();
        let (kind, id) = (item.kind, item.id.clone());
        let listed = id.clone();
        let job = tokio_bridge::spawn(cx, async move { store.item_files(kind, &id).await });
        let win = window.window_handle();
        let task = cx.spawn(async move |this, cx| {
            let files = job.await;
            if this.update(cx, |quick, cx| quick.landed(cx)).is_err() {
                return;
            }
            let _ = win.update(cx, |_, window, cx| {
                // The player opened a dialog meanwhile, so the choice is theirs to make there.
                if window.has_active_dialog(cx) {
                    return;
                }
                match files {
                    Ok(Ok(mut files)) if files.len() == 1 => {
                        start_whole(item.target(), files.remove(0), win, cx);
                    }
                    // The detail words a failed or empty listing itself.
                    _ => open(window, cx),
                }
            });
        });
        self.listing = Some((listed, task));
        cx.notify();
    }
}

/// What a card's Download button does for `item`: with none of it in the library it lists the
/// files through `quick`, falling back to `open`; an item held whole or in part calls `open`,
/// since what is left of a pack is the player's pick in the dialog.
pub fn card_download(
    quick: &Entity<QuickDownload>,
    item: DetailItem,
    mark: LibraryMark,
    open: OpenCard,
) -> OpenCard {
    match mark {
        LibraryMark::Whole | LibraryMark::Part { .. } => open,
        LibraryMark::Absent => {
            let quick = quick.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                let (item, open) = (item.clone(), Rc::clone(&open));
                quick.update(cx, |quick, cx| quick.start(item, open, window, cx));
            })
        }
    }
}

/// Redraws `grid`'s cards whenever a card's file listing starts or ends, for as long as the
/// returned subscription is kept.
pub fn redraw_on_listing<T: 'static>(
    quick: &Entity<QuickDownload>,
    grid: &Entity<StoreGrid>,
    cx: &mut Context<T>,
) -> Subscription {
    let grid = grid.clone();
    cx.observe(quick, move |_, _, cx| grid.update(cx, |_, cx| cx.notify()))
}
