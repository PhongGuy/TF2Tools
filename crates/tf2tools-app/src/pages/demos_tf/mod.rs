//! The Demos.tf page: a filterable list of demos.tf demos, each one downloadable.

mod list;
mod save;
pub mod text;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::select::{SelectEvent, SelectState};
use gpui_kit::component::slider::{SliderEvent, SliderState};
use gpui_kit::component::{IndexPath, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ListAlignment,
    ListState, ParentElement as _, Render, Styled as _, Subscription, Task, TestSupportExt as _,
    Window, div, px,
};
use tf2tools_core::{
    DemoCursor, DemoFormat, DemoListQuery, DemoPage, DemoSummary, DemosError, DemosRange, SteamId,
    TrackedPlayer,
};

use crate::i18n::{self, Phrase, tr};
use crate::ids;
use crate::local_messages::describe_logs_cache;
use crate::services::{Services, run_blocking};
use crate::shell::CONTENT_PADDING;
use crate::shell::route::Page;
use crate::store_grid::SEARCH_DEBOUNCE;
use crate::store_grid::feed::{Feed, FeedItem};
use crate::tokio_bridge;
use crate::widgets::label_option::LabelOption;
use crate::widgets::menu_rows::MenuRows;

use text::{format_label, list_error_phrase};

/// Raw pages one fetch reads past while the format filter keeps none of their demos.
const SKIP_LIMIT: usize = 10;

/// The format Select's values in menu order; "any" sends no format.
const FORMATS: [(&str, Option<DemoFormat>); 11] = [
    ("any", None),
    ("hl", Some(DemoFormat::Highlander)),
    ("prolander", Some(DemoFormat::Prolander)),
    ("6v6", Some(DemoFormat::Sixes)),
    ("4v4", Some(DemoFormat::Fours)),
    ("3v3", Some(DemoFormat::Threes)),
    ("2v2", Some(DemoFormat::Twos)),
    ("1v1", Some(DemoFormat::Ones)),
    ("ultiduo", Some(DemoFormat::Ultiduo)),
    ("bball", Some(DemoFormat::BBall)),
    ("other", Some(DemoFormat::Other)),
];

// The format Select's rows, titled in the current language.
fn format_rows() -> Vec<LabelOption> {
    LabelOption::keyed(
        ids::DEMOS_TF_FORMAT,
        FORMATS.iter().map(|(value, format)| {
            let label = format.map_or_else(|| tr!("demos_tf.format.any"), format_label);
            (*value, label)
        }),
    )
}

// The slider stop of `range`.
fn stop_index(range: DemosRange) -> usize {
    DemosRange::STOPS
        .iter()
        .position(|stop| *stop == range)
        .unwrap_or_default()
}

// The range at a slider value, rounded to the nearest stop; a NaN reads as the first.
fn stop_at(value: f32) -> DemosRange {
    let ix = if value.is_nan() {
        0
    } else {
        value
            .round()
            .clamp(0., (DemosRange::STOPS.len() - 1) as f32) as usize
    };
    DemosRange::STOPS[ix]
}

/// One demo of the list with the cursor of the page it came on, so the feed's next page
/// starts where demos.tf said, not after the last demo the format filter kept.
pub(crate) struct DemoRow {
    pub(crate) demo: DemoSummary,
    pub(crate) next: Option<DemoCursor>,
}

impl FeedItem for DemoRow {
    type Id = u64;
    type Cursor = Option<DemoCursor>;

    fn feed_id(&self) -> u64 {
        self.demo.id()
    }

    fn feed_cursor(&self) -> Option<DemoCursor> {
        self.next
    }
}

/// The Demos.tf page: the demos list, with the toolbar and footer as its first and last items.
pub struct DemosTfPage {
    feed: Feed<DemoRow>,
    // Item 0 is the toolbar, then one item per row, then the footer.
    list: ListState,
    // Which row columns fit, set from the list's width as each frame lays out, just before the
    // list builds its rows.
    fit: Rc<Cell<list::Fit>>,
    query: DemoListQuery,
    // The cursor a failed or skip-limited page stopped at, so the next ask starts there.
    resume: Option<DemoCursor>,
    // True once a fetch hit the skip limit; the footer then waits for Keep looking.
    stalled: bool,
    range_slider: Entity<SliderState>,
    format_select: Entity<SelectState<MenuRows<LabelOption>>>,
    map_input: Entity<InputState>,
    // The map typed last, waiting out the debounce; a newer keystroke replaces it.
    map_debounce: Option<Task<()>>,
    // The players tracked on logs.tf, one chip each.
    players: Vec<TrackedPlayer>,
    // The language the format Select and map placeholder were titled in.
    language: &'static str,
    error: Option<Phrase>,
    // Saves in flight by demo id, with their whole percent once known.
    save_downloads: HashMap<u64, Option<u8>>,
    // When the page in flight was first asked for, on the executor's clock, how many raw
    // pages that ask has read, and the task redrawing the footer each second meanwhile.
    loading_since: Option<std::time::Instant>,
    pages_read: usize,
    loading_ticker: Option<Task<()>>,
    _subscriptions: [Subscription; 3],
}

impl DemosTfPage {
    /// A page on its list.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // The slider commits on release only, so a drag across stops asks once.
        let range_slider = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max((DemosRange::STOPS.len() - 1) as f32)
                .step(1.)
                .default_value(stop_index(DemosRange::default()) as f32)
        });
        let released = cx.subscribe_in(
            &range_slider,
            window,
            |page, _, event: &SliderEvent, window, cx| {
                if let SliderEvent::Release(value) = event {
                    page.set_range(stop_at(value.start()), window, cx);
                }
            },
        );
        let format_select = cx.new(|cx| {
            SelectState::new(
                MenuRows::from(format_rows()),
                Some(IndexPath::default()),
                window,
                cx,
            )
        });
        let picked = cx.subscribe(
            &format_select,
            |page, _, event: &SelectEvent<MenuRows<LabelOption>>, cx| {
                if let SelectEvent::Confirm(Some(value)) = event
                    && let Some((_, format)) = FORMATS.iter().find(|(v, _)| v == value)
                    && *format != page.format()
                {
                    page.query = page.query.clone().with_format(*format);
                    page.restart(cx);
                }
            },
        );
        let map_input = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("demos_tf.map")));
        let typed = cx.subscribe(&map_input, |page, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let text = input.read(cx).value().to_string();
                page.map_typed(text, cx);
            }
        });
        let mut page = Self {
            feed: Feed::new(),
            list: ListState::new(2, ListAlignment::Top, px(200.)),
            fit: Rc::new(Cell::new(list::Fit::ALL)),
            query: DemoListQuery::new(DemosRange::default(), 0),
            resume: None,
            stalled: false,
            range_slider,
            format_select,
            map_input,
            map_debounce: None,
            players: Vec::new(),
            language: i18n::current(),
            error: None,
            save_downloads: HashMap::new(),
            loading_since: None,
            pages_read: 0,
            loading_ticker: None,
            _subscriptions: [released, picked, typed],
        };
        page.restart(cx);
        page.read_players(cx);
        page
    }

    /// The listed demos' ids, in list order.
    pub fn demo_ids(&self) -> Vec<u64> {
        self.feed.items().iter().map(|row| row.demo.id()).collect()
    }

    /// True once demos.tf has no more demos for the query.
    pub fn is_end(&self) -> bool {
        self.feed.is_end()
    }

    /// True while a page of demos is in flight.
    pub fn is_loading(&self) -> bool {
        self.feed.is_loading()
    }

    /// How long the page in flight has been loading; nothing when none is.
    pub fn loading_waited(&self, cx: &App) -> std::time::Duration {
        self.loading_since
            .filter(|_| self.feed.is_loading())
            .map(|since| {
                cx.background_executor()
                    .now()
                    .saturating_duration_since(since)
            })
            .unwrap_or_default()
    }

    /// How many raw pages the page in flight has read, past ones the format filter emptied;
    /// one when none is in flight.
    pub fn loading_pages(&self) -> usize {
        if self.feed.is_loading() {
            self.pages_read
        } else {
            1
        }
    }

    /// The list's scroll state.
    pub fn list_state(&self) -> &ListState {
        &self.list
    }

    /// The range the list reaches back.
    pub fn range(&self) -> DemosRange {
        self.query.range()
    }

    /// The range slider: stops 0 to 5 in `DemosRange::STOPS` order, step 1.
    pub fn range_slider(&self) -> &Entity<SliderState> {
        &self.range_slider
    }

    /// Picks the range: the slider moves to it and the list starts over. The current range
    /// does nothing.
    pub fn set_range(&mut self, range: DemosRange, window: &mut Window, cx: &mut Context<Self>) {
        if range == self.range() {
            return;
        }
        let stop = stop_index(range) as f32;
        self.range_slider
            .update(cx, |slider, cx| slider.set_value(stop, window, cx));
        let q = &self.query;
        self.query = DemoListQuery::new(range, 0)
            .with_format(q.format())
            .with_map(q.map().unwrap_or_default())
            .with_players(q.players());
        self.restart(cx);
    }

    /// The format the list keeps, or None for any.
    pub fn format(&self) -> Option<DemoFormat> {
        self.query.format()
    }

    /// Lists only demos on `text`'s map once typing pauses for `SEARCH_DEBOUNCE`; a newer
    /// keystroke replaces the pending one, and the current map after trimming changes nothing.
    pub fn map_typed(&mut self, text: String, cx: &mut Context<Self>) {
        let timer = cx.background_executor().timer(SEARCH_DEBOUNCE);
        self.map_debounce = Some(cx.spawn(async move |page, cx| {
            timer.await;
            let _ = page.update(cx, |page, cx| {
                let map = text.trim();
                if page.query.map().unwrap_or_default() == map {
                    return;
                }
                page.query = page.query.clone().with_map(map);
                page.restart(cx);
            });
        }));
    }

    /// The tracked player the list keeps to, or None for All.
    pub fn player(&self) -> Option<SteamId> {
        self.query.players().first().copied()
    }

    // Keeps the list to `player`'s demos, or everyone's for None; the current pick does nothing.
    fn select_player(&mut self, player: Option<SteamId>, cx: &mut Context<Self>) {
        if player == self.player() {
            return;
        }
        let players: Vec<SteamId> = player.into_iter().collect();
        self.query = self.query.clone().with_players(&players);
        self.restart(cx);
        cx.notify();
    }

    // Rereads the players tracked on logs.tf off the UI thread; a player no longer tracked
    // drops back to All. A failed read keeps the chips as they were.
    fn read_players(&mut self, cx: &mut Context<Self>) {
        let reading = run_blocking(cx, |s| {
            s.logs.cache().players().map_err(|e| {
                describe_logs_cache(&e).into_op(tr!("messages.action.load_logs_tf_players"))
            })
        });
        cx.spawn(async move |page, cx| {
            let players = match reading.await {
                Ok(players) => players,
                Err(error) => {
                    tracing::warn!(%error, "reading the tracked players for demos.tf failed");
                    return;
                }
            };
            let _ = page.update(cx, |page, cx| {
                page.players = players;
                let tracked = |id: SteamId| page.players.iter().any(|p| p.steam_id() == id);
                if page.player().is_some_and(|id| !tracked(id)) {
                    page.select_player(None, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads on from where the skip limit stopped.
    pub fn keep_looking(&mut self, cx: &mut Context<Self>) {
        self.stalled = false;
        self.next_page(cx);
        cx.notify();
    }

    /// Clears a failed page's error and asks for that page again.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.next_page(cx);
        cx.notify();
    }

    // Starts the list over at the top with the range ending now, so a page still in flight
    // lands under an old generation and is dropped.
    fn restart(&mut self, cx: &mut Context<Self>) {
        let q = &self.query;
        self.query = DemoListQuery::new(q.range(), chrono::Utc::now().timestamp())
            .with_format(q.format())
            .with_map(q.map().unwrap_or_default())
            .with_players(q.players());
        self.feed.reset();
        self.resume = None;
        self.stalled = false;
        self.error = None;
        self.list.reset(2);
        self.next_page(cx);
    }

    // True while the list may page on: nothing waits for Retry or Keep looking, the end is not
    // reached and no page is in flight.
    fn wants_page(&self) -> bool {
        self.error.is_none()
            && !self.stalled
            && self.resume.is_none()
            && !self.feed.is_end()
            && !self.feed.is_loading()
    }

    // Asks demos.tf for the next page on tokio. A failed page's cursor wins over the feed's,
    // and a last page with no next cursor lands empty at once, which ends the list.
    fn next_page(&mut self, cx: &mut Context<Self>) {
        if self.error.is_some() {
            return;
        }
        let Some((after, generation)) = self.feed.next_page() else {
            return;
        };
        let cursor = match (self.resume.take(), after) {
            (Some(cursor), _) => cursor,
            (None, None) => DemoCursor::First,
            (None, Some(Some(cursor))) => cursor,
            (None, Some(None)) => {
                self.land(generation, Vec::new(), cx);
                return;
            }
        };
        self.fetch(generation, cursor, 1, cx);
    }

    // Fetches the raw page at `cursor`, the `read`th of this ask, for `generation`.
    fn fetch(&mut self, generation: u64, cursor: DemoCursor, read: usize, cx: &mut Context<Self>) {
        self.pages_read = read;
        if read == 1 {
            self.start_loading_ticker(cx);
        }
        if !tokio_bridge::is_running(cx) {
            tokio_bridge::init(cx);
        }
        let client = cx.global::<Services>().demos.clone();
        let query = self.query.clone();
        let fetching = tokio_bridge::spawn(cx, async move { client.list(&query, cursor).await });
        cx.spawn(async move |page, cx| {
            let fetched = fetching.await;
            let _ = page.update(cx, |page, cx| match fetched {
                Ok(Ok(fetched)) => page.landed(generation, &fetched, read, cx),
                Ok(Err(error)) => {
                    tracing::debug!(%error, "a page of demos.tf demos failed");
                    page.failed(generation, cursor, Some(&error), cx);
                }
                Err(error) => {
                    tracing::debug!(%error, "the demos.tf list task stopped");
                    page.failed(generation, cursor, None, cx);
                }
            });
        })
        .detach();
    }

    // Counts this ask's wait from now, redrawing the footer each second until no page is in
    // flight, so a slow demos.tf shows it is still working.
    fn start_loading_ticker(&mut self, cx: &mut Context<Self>) {
        let executor = cx.background_executor().clone();
        self.loading_since = Some(executor.now());
        self.loading_ticker = Some(cx.spawn(async move |page, cx| {
            loop {
                executor.timer(std::time::Duration::from_secs(1)).await;
                let ticking = page.update(cx, |page, cx| {
                    cx.notify();
                    page.feed.is_loading()
                });
                if !matches!(ticking, Ok(true)) {
                    break;
                }
            }
        }));
    }

    // Keeps the page's demos the list lacks; a newer demo shifts the pages, so a later page
    // can repeat ones already shown. A page the format filter emptied reads the next one, up
    // to the skip limit, where the list stalls on its cursor until Keep looking.
    fn landed(&mut self, generation: u64, fetched: &DemoPage, read: usize, cx: &mut Context<Self>) {
        if generation != self.feed.generation() {
            return;
        }
        let seen: HashSet<u64> = self.demo_ids().into_iter().collect();
        let rows: Vec<DemoRow> = fetched
            .demos()
            .iter()
            .filter(|demo| !seen.contains(&demo.id()))
            .map(|demo| DemoRow {
                demo: demo.clone(),
                next: fetched.next(),
            })
            .collect();
        match fetched.next() {
            Some(next) if rows.is_empty() && read < SKIP_LIMIT => {
                self.fetch(generation, next, read + 1, cx);
            }
            Some(next) if rows.is_empty() => {
                self.feed.page_failed(generation);
                self.resume = Some(next);
                self.stalled = true;
                cx.notify();
            }
            _ => self.land(generation, rows, cx),
        }
    }

    // Appends rows of this generation before the footer, keeping the scroll where it was.
    fn land(&mut self, generation: u64, rows: Vec<DemoRow>, cx: &mut Context<Self>) {
        let old = self.feed.items().len();
        if self.feed.page_loaded(generation, rows) {
            let added = self.feed.items().len() - old;
            self.list.splice(old + 1..old + 1, added);
            cx.notify();
        }
    }

    // Stops paging on a failure of this generation until Retry asks for the same page.
    fn failed(
        &mut self,
        generation: u64,
        cursor: DemoCursor,
        error: Option<&DemosError>,
        cx: &mut Context<Self>,
    ) {
        if generation != self.feed.generation() {
            return;
        }
        self.feed.page_failed(generation);
        self.resume = Some(cursor);
        self.error = Some(list_error_phrase(error));
        cx.notify();
    }

    /// Showing the page again rereads the tracked players, so a player tracked on logs.tf
    /// meanwhile gets a chip.
    pub fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if !hidden {
            self.read_players(cx);
        }
    }

    // The page is kept while other pages show, so a language switched meanwhile retitles the
    // format Select and map placeholder; the chosen format and typed map stay.
    fn follow_language(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.language == i18n::current() {
            return;
        }
        self.language = i18n::current();
        self.format_select.update(cx, |select, cx| {
            select.set_items(MenuRows::from(format_rows()), window, cx)
        });
        self.map_input.update(cx, |input, cx| {
            input.set_placeholder(tr!("demos_tf.map"), window, cx)
        });
    }

    fn list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id(ids::DEMOS_TF_LIST)
            .test_support()
            .size_full()
            .p(CONTENT_PADDING)
            .child(list::page_list(self, cx).flex_1().min_h_0())
    }
}

impl Render for DemosTfPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_language(window, cx);
        div()
            .id(ids::page(Page::DemosTf))
            .test_support()
            .size_full()
            .child(self.list(cx))
    }
}
