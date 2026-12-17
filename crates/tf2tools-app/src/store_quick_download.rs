//! A store card's shortcut past the detail dialog: an item with exactly one file downloads
//! straight from its card's Download button.

use gpui_kit::{Context, Task, Window};

use crate::gb_card::OpenCard;
use crate::services::Services;
use crate::store_detail::DetailItem;
use crate::store_download::start_whole;
use crate::tokio_bridge;

/// The one file listing a store's cards may have in flight for their Download buttons.
#[derive(Default)]
pub struct QuickDownload {
    listing: Option<Task<()>>,
}

impl QuickDownload {
    /// Whether a card's file listing is in flight.
    pub fn is_listing(&self) -> bool {
        self.listing.is_some()
    }

    /// Lists `item`'s files off the UI thread. Exactly one file starts its download through
    /// `StoreDownloads`, toasting in `window`; none, several, a failed listing or a refused
    /// start call `open`, which shows the detail dialog. False while a listing is in flight.
    pub fn start(
        &mut self,
        item: DetailItem,
        open: OpenCard,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.is_listing() {
            return false;
        }
        if !tokio_bridge::is_running(cx) {
            tokio_bridge::init(cx);
        }
        let store = cx.global::<Services>().store.clone();
        let (kind, id) = (item.kind, item.id.clone());
        let job = tokio_bridge::spawn(cx, async move { store.item_files(kind, &id).await });
        let win = window.window_handle();
        self.listing = Some(cx.spawn(async move |this, cx| {
            let files = job.await;
            // The detail words a failed or empty listing itself, so nothing is said here.
            let started = this.update(cx, |quick, cx| {
                quick.listing = None;
                match files {
                    Ok(Ok(mut files)) if files.len() == 1 => {
                        start_whole(item.target(), files.remove(0), win, cx)
                    }
                    _ => false,
                }
            });
            if matches!(started, Ok(false)) {
                let _ = win.update(cx, |_, window, cx| open(window, cx));
            }
        }));
        true
    }
}
