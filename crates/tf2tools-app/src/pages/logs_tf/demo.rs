//! An open log's demo on demos.tf: its lookup by log id, kept while the page lives unless a
//! miss may still change, and the download and Show file its footer buttons start.

use std::time::{Duration, Instant};

use gpui_kit::{App, Context, SharedString, Window};
use tf2tools_core::{DemoQuery, DemoSummary, DemosError};

use super::LogsTfPage;
use crate::i18n::tr;
use crate::pages::demo_save::{save_demo, saved_demo, show_saved_demo};
use crate::services::Services;
use crate::tokio_bridge;

/// How long a young log's miss stands before reopening the log asks demos.tf again.
pub(super) const DEMO_RECHECK: Duration = Duration::from_secs(180);

/// How long after its upload a log's demo may still be on its way to demos.tf, in seconds.
const YOUNG_LOG: i64 = 2 * 60 * 60;

/// How far log `id`'s demo lookup got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DemoLookup {
    Looking,
    Found(DemoSummary),
    /// No demo yet for a log young enough that its demo may still upload, asked at `checked`.
    NotYet {
        checked: Instant,
    },
    /// No demo, for good: the log is old, or lacks what a lookup needs.
    NotFound,
    /// demos.tf could not answer; never final.
    Failed(DemoFailure),
    /// The found demo's download learned demos.tf no longer has it.
    Removed,
}

/// Why demos.tf could not answer a lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoFailure {
    Offline,
    Busy,
    Down,
}

/// What the open log's footer shows of its found demo: which one, `Some` while it downloads,
/// with the whole percent once its size is known, and whether this session saved it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct DemoButton {
    pub(super) demo_id: u64,
    pub(super) downloading: Option<Option<u8>>,
    pub(super) saved: bool,
}

/// What the open log's footer shows of its demo: the buttons of a found one, or a line
/// saying how the lookup stands with a button to ask again where that may help.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DemoFooter {
    Found(DemoButton),
    Status {
        says: SharedString,
        again: Option<SharedString>,
    },
}

impl LogsTfPage {
    /// What log `log_id`'s footer shows of its demo, once a lookup has started.
    pub(super) fn demo_footer(&self, log_id: u64, cx: &App) -> Option<DemoFooter> {
        let status = |says, again| Some(DemoFooter::Status { says, again });
        match self.demos.get(&log_id)? {
            DemoLookup::Found(demo) => Some(DemoFooter::Found(DemoButton {
                demo_id: demo.id(),
                downloading: self.demo_progress(log_id),
                saved: saved_demo(demo.id(), cx).is_some(),
            })),
            DemoLookup::Looking => status(tr!("logs_tf.detail.demo_looking"), None),
            DemoLookup::NotYet { .. } => status(
                tr!("logs_tf.detail.demo_not_yet"),
                Some(tr!("logs_tf.detail.demo_check_again")),
            ),
            DemoLookup::NotFound => status(tr!("logs_tf.detail.demo_none"), None),
            DemoLookup::Failed(_) => status(
                tr!("logs_tf.detail.demo_failed"),
                Some(tr!("logs_tf.detail.demo_retry")),
            ),
            DemoLookup::Removed => status(tr!("logs_tf.detail.demo_removed"), None),
        }
    }

    /// `Some` while log `log_id`'s demo downloads, holding its whole percent once known.
    pub fn demo_progress(&self, log_id: u64) -> Option<Option<u8>> {
        self.demo_downloads.get(&log_id).copied()
    }

    /// Sets how long a young log's miss stands before reopening it asks demos.tf again.
    pub fn set_demo_recheck(&mut self, after: Duration) {
        self.demo_recheck = after;
    }

    /// Log `log_id`'s demo lookup, if one has started.
    pub fn demo_lookup(&self, log_id: u64) -> Option<&DemoLookup> {
        self.demos.get(&log_id)
    }

    // Asks demos.tf when log `log_id` lands open. A settled answer is kept for the page's
    // life; a failure asks again, and a young log's miss asks again once its wait is over.
    pub(super) fn look_up_demo(
        &mut self,
        log_id: u64,
        query: Option<DemoQuery>,
        cx: &mut Context<Self>,
    ) {
        let settled = match self.demos.get(&log_id) {
            None | Some(DemoLookup::Failed(_)) => false,
            Some(DemoLookup::NotYet { checked }) => checked.elapsed() < self.demo_recheck,
            Some(_) => true,
        };
        if !settled {
            self.ask_demos_tf(log_id, query, cx);
        }
    }

    /// Asks demos.tf again for open log `log_id`'s demo, from its Retry or Check again
    /// button; only a failed lookup or a young log's miss asks.
    pub fn retry_demo(&mut self, log_id: u64, cx: &mut Context<Self>) {
        let again = matches!(
            self.demos.get(&log_id),
            Some(DemoLookup::NotYet { .. } | DemoLookup::Failed(_))
        );
        if !again || self.expanded() != Some(log_id) {
            return;
        }
        if let Some(query) = self.detail().map(DemoQuery::from_log) {
            self.ask_demos_tf(log_id, query, cx);
            cx.notify();
        }
    }

    // Starts one paced lookup; the answer lands on its own id whichever log is open by then.
    // Only one runs per log, since neither caller asks while it is Looking.
    fn ask_demos_tf(&mut self, log_id: u64, query: Option<DemoQuery>, cx: &mut Context<Self>) {
        let Some(query) = query else {
            self.demos.insert(log_id, DemoLookup::NotFound);
            return;
        };
        self.demos.insert(log_id, DemoLookup::Looking);
        if !tokio_bridge::is_running(cx) {
            tokio_bridge::init(cx);
        }
        let young = chrono::Utc::now().timestamp().saturating_sub(query.date()) < YOUNG_LOG;
        let client = cx.global::<Services>().demos.clone();
        let finding = tokio_bridge::spawn(cx, async move { client.find_demo(&query).await });
        cx.spawn(async move |page, cx| {
            let lookup = match finding.await {
                Ok(Ok(Some(demo))) => DemoLookup::Found(demo),
                Ok(Ok(None)) if young => DemoLookup::NotYet {
                    checked: Instant::now(),
                },
                Ok(Ok(None)) => DemoLookup::NotFound,
                Ok(Err(error)) => {
                    tracing::debug!(%error, log_id, "looking up a log's demo failed");
                    DemoLookup::Failed(failure_of(&error))
                }
                Err(error) => {
                    tracing::debug!(%error, log_id, "the demo lookup task stopped");
                    DemoLookup::Failed(DemoFailure::Down)
                }
            };
            let _ = page.update(cx, |page, cx| {
                page.demos.insert(log_id, lookup);
                cx.notify();
            });
        })
        .detach();
    }

    // Saves log `log_id`'s found demo through the shared save flow, keyed by the log id so
    // its footer button shows the progress.
    pub(super) fn download_demo(
        &mut self,
        log_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.demo_downloads.contains_key(&log_id) {
            return;
        }
        let Some(DemoLookup::Found(demo)) = self.demos.get(&log_id) else {
            return;
        };
        let demo = demo.clone();
        save_demo(
            demo,
            log_id,
            |p: &mut LogsTfPage| &mut p.demo_downloads,
            |p: &mut LogsTfPage, log_id| {
                p.demos.insert(log_id, DemoLookup::Removed);
            },
            window,
            cx,
        );
    }

    // Shows the file this session saved log `log_id`'s found demo to.
    pub(super) fn show_demo_file(
        &mut self,
        log_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(DemoLookup::Found(demo)) = self.demos.get(&log_id) {
            show_saved_demo(demo.id(), window, cx);
        }
    }
}

// Which failure a lookup's error is; the footer words them alike, the log keeps the kind.
fn failure_of(error: &DemosError) -> DemoFailure {
    match error {
        DemosError::Network { .. } => DemoFailure::Offline,
        DemosError::RateLimited { .. } => DemoFailure::Busy,
        DemosError::Http { .. }
        | DemosError::Gone
        | DemosError::Cursor
        | DemosError::TooLarge { .. }
        | DemosError::Unreadable
        | DemosError::ForeignUrl { .. }
        | DemosError::Write { .. }
        | _ => DemoFailure::Down,
    }
}
