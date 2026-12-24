//! One block of titled sections, each a grid of cards or a table, for a store's All view. It
//! scrolls with its page, building only the rows the page shows; pages append to the last section.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, FontWeight, Pixels, ScrollHandle, SharedString, TestSupportExt as _, Window,
    canvas, div, point, px,
};

use crate::i18n::format::grouped;
use crate::ids;
use crate::shell::route::Page;
use crate::widgets::card_grid::{GRID_GAP, SHELL_CHROME_WIDTH, cell_width, columns_for_store};
use crate::widgets::labelled;
use crate::widgets::lazy_rows::LazyRows;

/// The most columns a section's cards take, as `CardGrid::store(.., 4)`.
const MAX_COLUMNS: usize = 4;

/// A drawn row this close to the last one counts as near the end.
const NEAR_END_ROWS: usize = 3;

/// How a section lays out its items.
#[derive(Clone)]
pub enum SectionLayout {
    /// Cards in columns; a card's height follows the cell width.
    Cards {
        card_height: Rc<dyn Fn(Pixels) -> Pixels>,
    },
    /// One full-width row per item, exactly `row_height` tall.
    Table { row_height: Pixels },
}

impl SectionLayout {
    pub fn cards(height: impl Fn(Pixels) -> Pixels + 'static) -> Self {
        Self::Cards {
            card_height: Rc::new(height),
        }
    }
}

/// Draws extra content under a section's title, inside its header row.
pub type Caption = Rc<dyn Fn(&App) -> AnyElement>;

/// One titled section: `len` items so far, `total` shown beside the title, and `more` when
/// further pages can follow (only the last section pages).
#[derive(Clone)]
pub struct SectionSpec {
    pub key: SharedString,
    pub title: SharedString,
    pub total: Option<u64>,
    pub layout: SectionLayout,
    pub len: usize,
    pub more: bool,
    pub caption: Option<Caption>,
    /// Shows a spinner in place of `total` while the section's source searches.
    pub busy: bool,
}

impl SectionSpec {
    pub fn new(
        key: impl Into<SharedString>,
        title: impl Into<SharedString>,
        layout: SectionLayout,
        len: usize,
    ) -> Self {
        Self {
            key: key.into(),
            title: title.into(),
            total: None,
            layout,
            len,
            more: false,
            caption: None,
            busy: false,
        }
    }

    pub fn total(self, total: Option<u64>) -> Self {
        Self { total, ..self }
    }

    pub fn more(self, more: bool) -> Self {
        Self { more, ..self }
    }

    pub fn busy(self, busy: bool) -> Self {
        Self { busy, ..self }
    }

    /// Draws `f` under the section's title, inside its header row (a table's column titles).
    pub fn caption(self, f: impl Fn(&App) -> AnyElement + 'static) -> Self {
        Self {
            caption: Some(Rc::new(f)),
            ..self
        }
    }
}

/// One row of a sectioned grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SectionRow {
    Header { section: usize },
    Cards { section: usize, range: Range<usize> },
    Table { section: usize, index: usize },
    Empty { section: usize },
}

/// Each section's header, then its rows: `columns` cards per Cards row, one item per Table row,
/// or one Empty row when `len == 0`.
pub fn section_rows(sections: &[SectionSpec], columns: usize) -> Vec<SectionRow> {
    let mut rows = Vec::new();
    for (section, spec) in sections.iter().enumerate() {
        rows.push(SectionRow::Header { section });
        rows.extend(body_rows(section, spec, columns));
    }
    rows
}

// The rows under one section's header.
fn body_rows(section: usize, spec: &SectionSpec, columns: usize) -> Vec<SectionRow> {
    let columns = columns.max(1);
    match (&spec.layout, spec.len) {
        (_, 0) => vec![SectionRow::Empty { section }],
        (SectionLayout::Cards { .. }, len) => (0..len.div_ceil(columns))
            .map(|row| SectionRow::Cards {
                section,
                range: row * columns..((row + 1) * columns).min(len),
            })
            .collect(),
        (SectionLayout::Table { .. }, len) => (0..len)
            .map(|index| SectionRow::Table { section, index })
            .collect(),
    }
}

/// Where the page rests after `set_sections` rebuilds the grid's rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scroll {
    Top,
    Keep,
}

type NearEndHook = Rc<dyn Fn(&mut App)>;
/// Each drawn section's item range, in section order.
type VisibleRanges = Vec<(usize, Range<usize>)>;
type VisibleHook = Rc<dyn Fn(VisibleRanges, &mut App)>;

/// A block of sections in its page's scroll, owned by a view. Without a page it builds every row.
pub struct SectionedGrid {
    store: Page,
    id: SharedString,
    sections: Rc<RefCell<Vec<SectionSpec>>>,
    rows: Rc<RefCell<Vec<SectionRow>>>,
    /// The column count `rows` was built with.
    built_columns: usize,
    width: Rc<Cell<Pixels>>,
    /// The width the rows on screen were laid out at, which `width` runs ahead of after a resize.
    laid_width: Pixels,
    /// The lowest and highest row index built this frame, overscan included.
    drawn: Rc<Cell<Option<(usize, usize)>>>,
    near_end: Rc<RefCell<Option<NearEndHook>>>,
    /// The row count the near-end hook last fired for.
    fired_near_end: Rc<Cell<Option<usize>>>,
    visible: Rc<RefCell<Option<VisibleHook>>>,
    /// The ranges the visible hook last reported.
    reported_visible: Rc<RefCell<Option<VisibleRanges>>>,
    /// In page mode, the scroll handle of the page div the grid sits in.
    page: Option<ScrollHandle>,
    /// The grid's top in the page's content, as of the last prepaint.
    top: Rc<Cell<Pixels>>,
    /// Header and Empty row heights as last painted, by section key, for the window arithmetic.
    measured: Rc<Measured>,
}

#[derive(Default)]
struct Measured {
    headers: RefCell<HashMap<SharedString, Pixels>>,
    empties: RefCell<HashMap<SharedString, Pixels>>,
    /// The last header height measured, standing in for a section not painted yet.
    last_header: Cell<Pixels>,
}

/// Where one section sits in a page-mode grid, measured from the grid's top.
#[derive(Clone, Copy)]
struct Placed {
    /// The global row index of the section's header.
    header_row: usize,
    header_top: Pixels,
    body_top: Pixels,
    /// `Some((rows, row height))` for a non-empty body; None for an Empty row.
    rows: Option<(usize, Pixels)>,
    /// The body's height: every row, or the Empty row as measured.
    body_height: Pixels,
}

/// Where a rebuild puts the view back: `(section, item, on a header or Empty row, offset into
/// that row)`.
type Kept = (usize, usize, bool, Pixels);

type ItemFn = Rc<dyn Fn(usize, usize, Pixels, &mut Window, &mut App) -> AnyElement>;
type EmptyFn = Rc<dyn Fn(usize, &mut Window, &mut App) -> AnyElement>;

impl SectionedGrid {
    pub fn new(store: Page, id: impl Into<SharedString>, sections: Vec<SectionSpec>) -> Self {
        // Before the first paint, assume the narrowest three-column width, as `CardGrid` does.
        let width = px(1024.) - SHELL_CHROME_WIDTH;
        let columns = columns_for_store(width, MAX_COLUMNS);
        let rows = section_rows(&sections, columns);
        debug_assert_unique_keys(&sections);
        Self {
            store,
            id: id.into(),
            sections: Rc::new(RefCell::new(sections)),
            rows: Rc::new(RefCell::new(rows)),
            built_columns: columns,
            width: Rc::new(Cell::new(width)),
            laid_width: width,
            drawn: Rc::new(Cell::new(None)),
            near_end: Rc::new(RefCell::new(None)),
            fired_near_end: Rc::new(Cell::new(None)),
            visible: Rc::new(RefCell::new(None)),
            reported_visible: Rc::new(RefCell::new(None)),
            page: None,
            top: Rc::new(Cell::new(px(0.))),
            measured: Rc::default(),
        }
    }

    /// This grid as one block in `page`, the scroll handle of the page div it sits in; only the
    /// rows the page shows are built.
    pub fn in_page(mut self, page: ScrollHandle) -> Self {
        self.set_page(page);
        self
    }

    /// Like `in_page`, for a grid already built.
    pub fn set_page(&mut self, page: ScrollHandle) {
        self.page = Some(page);
    }

    /// How far the page has scrolled past the grid's top, never negative (0 without a page).
    pub fn scrolled_past_top(&self) -> Pixels {
        self.page.as_ref().map_or(px(0.), |page| {
            (-page.offset().y - self.top.get()).max(px(0.))
        })
    }

    /// Scrolls the page so the grid's top sits `y` above the viewport top. The page div clamps
    /// its offset at layout, so overshooting the end is safe.
    pub fn set_scrolled_past_top(&self, y: Pixels) {
        if let Some(page) = &self.page {
            page.set_offset(point(page.offset().x, -(self.top.get() + y)));
        }
    }

    /// Row `row`'s top below the grid's top, from body arithmetic and measured header heights.
    pub fn row_top(&self, row: usize) -> Option<Pixels> {
        self.row_span(self.width.get(), row).map(|(top, _)| top)
    }

    // Row `row`'s top and height at `width`.
    fn row_span(&self, width: Pixels, row: usize) -> Option<(Pixels, Pixels)> {
        let placed = self.placed_at(width);
        let section = placed.iter().rposition(|p| p.header_row <= row)?;
        let p = placed[section];
        match (row - p.header_row, p.rows) {
            (0, _) => Some((p.header_top, p.body_top - p.header_top)),
            (1, None) => Some((p.body_top, p.body_height)),
            (j, Some((rows, height))) if j <= rows => {
                Some((p.body_top + height * (j - 1) as f32, height))
            }
            _ => None,
        }
    }

    // The row at the viewport's top as laid out on screen, and how far the page is into it.
    // None without a page or sections.
    fn page_anchor(&self) -> Option<(usize, Pixels)> {
        self.page.as_ref()?;
        let y = self.scrolled_past_top();
        let placed = self.placed_at(self.laid_width);
        let p = placed
            .iter()
            .rev()
            .find(|p| p.header_top <= y)
            .or(placed.first())?;
        if y < p.body_top {
            return Some((p.header_row, y - p.header_top));
        }
        match p.rows {
            None => Some((p.header_row + 1, y - p.body_top)),
            Some((rows, height)) => {
                let j = (((y - p.body_top) / height).floor() as usize).min(rows - 1);
                Some((p.header_row + 1 + j, y - p.body_top - height * j as f32))
            }
        }
    }

    /// The lowest and highest row index built last frame.
    pub fn drawn_rows(&self) -> Option<(usize, usize)> {
        self.drawn.get()
    }

    // Each section's place in the grid at the built columns and the last measured width.
    fn placed(&self) -> Vec<Placed> {
        self.placed_at(self.width.get())
    }

    fn placed_at(&self, width: Pixels) -> Vec<Placed> {
        let sections = self.sections.borrow();
        let columns = self.built_columns.max(1);
        let cell = cell_width(width, columns);
        let headers = self.measured.headers.borrow();
        let empties = self.measured.empties.borrow();
        let mut placed = Vec::with_capacity(sections.len());
        let (mut row, mut y) = (0, px(0.));
        for spec in sections.iter() {
            let header_top = y;
            let header_height = headers
                .get(&spec.key)
                .copied()
                .unwrap_or(self.measured.last_header.get());
            let body_top = header_top + header_height;
            let rows = match (&spec.layout, spec.len) {
                (_, 0) => None,
                (SectionLayout::Cards { card_height }, len) => {
                    Some((len.div_ceil(columns), card_height(cell) + GRID_GAP))
                }
                (SectionLayout::Table { row_height }, len) => Some((len, *row_height)),
            };
            let body_height = match rows {
                Some((count, height)) => height * count as f32,
                None => empties.get(&spec.key).copied().unwrap_or(px(0.)),
            };
            placed.push(Placed {
                header_row: row,
                header_top,
                body_top,
                rows,
                body_height,
            });
            row += 1 + rows.map_or(1, |(count, _)| count);
            y = body_top + body_height;
        }
        placed
    }

    pub fn sections(&self) -> Vec<SectionSpec> {
        self.sections.borrow().clone()
    }

    pub fn rows(&self) -> Vec<SectionRow> {
        self.rows.borrow().clone()
    }

    /// Columns at the last measured width (3 before the first paint).
    pub fn columns(&self) -> usize {
        columns_for_store(self.width.get(), MAX_COLUMNS)
    }

    /// Replaces every section and rebuilds the rows; `Keep` holds the first visible item
    /// (clamped to its section's new length), `Top` lifts the page to the grid's top. A page not
    /// scrolled past the grid's top stays put either way.
    pub fn set_sections(&mut self, sections: Vec<SectionSpec>, scroll: Scroll) {
        debug_assert_unique_keys(&sections);
        let kept = (scroll == Scroll::Keep).then(|| self.kept()).flatten();
        *self.sections.borrow_mut() = sections;
        self.rebuild(scroll, kept);
    }

    /// `(section, item)` of the first row the page shows; a header or empty row gives item 0.
    /// None without a page.
    pub fn first_visible(&self) -> Option<(usize, usize)> {
        let top = self.page_anchor()?.0;
        self.rows.borrow().get(top).map(|row| match row {
            SectionRow::Cards { section, range } => (*section, range.start),
            SectionRow::Table { section, index } => (*section, *index),
            SectionRow::Header { section } | SectionRow::Empty { section } => (*section, 0),
        })
    }

    /// Each drawn section's item range, in section order, when it changes; deferred.
    pub fn on_visible(&mut self, f: impl Fn(Vec<(usize, Range<usize>)>, &mut App) + 'static) {
        *self.visible.borrow_mut() = Some(Rc::new(f));
        *self.reported_visible.borrow_mut() = None;
    }

    // The place a Keep rebuild returns to, read from the rows and layout still on screen. A
    // page not scrolled past the grid's top (or no page) has none, so it stays put.
    fn kept(&self) -> Option<Kept> {
        if self.scrolled_past_top() <= px(0.) {
            return None;
        }
        let (row, into) = self.page_anchor()?;
        let on_header = matches!(
            self.rows.borrow().get(row),
            Some(SectionRow::Header { .. } | SectionRow::Empty { .. })
        );
        let (section, item) = self.first_visible()?;
        Some((section, item, on_header, into))
    }

    // Lays the rows out again from the sections at the built column count, then returns to
    // `kept`: the row now holding that item, clamped into what the sections still have. `Top`
    // only lifts a page scrolled past the grid's top back to it.
    fn rebuild(&mut self, scroll: Scroll, kept: Option<Kept>) {
        let rows = section_rows(&self.sections.borrow(), self.built_columns);
        let target = kept.map(|(section, item, on_header, into)| {
            let row = keep_row(&rows, &self.sections.borrow(), (section, item, on_header));
            (row, into)
        });
        *self.rows.borrow_mut() = rows;
        self.fired_near_end.set(None);
        if self.page.is_some() {
            let span =
                target.and_then(|(row, into)| Some((self.row_span(self.width.get(), row)?, into)));
            if let Some(((top, height), into)) = span {
                self.set_scrolled_past_top(top + into.min(height));
            } else if scroll == Scroll::Top && self.scrolled_past_top() > px(0.) {
                self.set_scrolled_past_top(px(0.));
            }
            // The offset now describes the layout at this width.
            self.laid_width = self.width.get();
        }
    }

    /// Grows the last section to `len` items (never fewer) and appends its new rows. Nothing
    /// above the end moves, so the page offset is left alone.
    pub fn extend_last(&mut self, len: usize, more: bool, total: Option<u64>) {
        let mut sections = self.sections.borrow_mut();
        let section = sections.len().saturating_sub(1);
        let Some(spec) = sections.last_mut() else {
            return;
        };
        spec.more = more;
        spec.total = total;
        if len <= spec.len {
            return;
        }
        let old_body = body_rows(section, spec, self.built_columns).len();
        spec.len = len;
        let new_body = body_rows(section, spec, self.built_columns);
        drop(sections);

        // The last section's rows end the grid, so swap them for the new ones.
        let mut rows = self.rows.borrow_mut();
        let kept = rows.len() - old_body;
        rows.truncate(kept);
        rows.extend(new_body);
    }

    /// Once per row count, deferred, when a drawn row is within 3 rows of the end and the last
    /// section has `more`.
    pub fn on_near_end(&mut self, f: impl Fn(&mut App) + 'static) {
        *self.near_end.borrow_mut() = Some(Rc::new(f));
        self.fired_near_end.set(None);
    }

    /// One block as tall as its rows. `item(section, index, cell_width, window, cx)` draws a
    /// card or table row; `empty(section, window, cx)` draws an Empty row.
    pub fn render(
        &mut self,
        item: impl Fn(usize, usize, Pixels, &mut Window, &mut App) -> AnyElement + 'static,
        empty: impl Fn(usize, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> AnyElement {
        self.rebuild_on_column_change();
        self.laid_width = self.width.get();
        self.render_block(self.page.clone(), Rc::new(item), Rc::new(empty))
    }

    // Every header and Empty row, and each body as tall as its rows with only the rows the page
    // shows built (every row without a page), at layout once the page's leases are back.
    fn render_block(&self, page: Option<ScrollHandle>, item: ItemFn, empty: EmptyFn) -> AnyElement {
        // The canvas records the width and the grid's top in the page's content. The rows were
        // built at layout from the page's offset, viewport height and that top; by prepaint the
        // page has clamped its offset, so any change there needs another frame.
        let measured = Rc::clone(&self.width);
        let top = Rc::clone(&self.top);
        let watched = page.clone();
        let built_from: Rc<Cell<Option<(Pixels, Pixels, Pixels)>>> = Rc::default();
        let seen = Rc::clone(&built_from);
        let watch = canvas(
            move |bounds, window, _| {
                let (grid_top, moved) = watched.as_ref().map_or((px(0.), false), |page| {
                    let grid_top = bounds.top() - page.bounds().top() - page.offset().y;
                    let now = (page.offset().y, page.bounds().size.height, grid_top);
                    (grid_top, seen.get().is_some_and(|built| built != now))
                });
                if measured.get() != bounds.size.width || top.get() != grid_top || moved {
                    measured.set(bounds.size.width);
                    top.set(grid_top);
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

        // The builders below widen `drawn` at layout; the hook canvas reads it at prepaint.
        self.drawn.set(None);
        let columns = self.built_columns.max(1);
        let width = self.width.get();
        let sections: Vec<AnyElement> = self
            .placed()
            .into_iter()
            .enumerate()
            .map(|(section, placed)| {
                let spec = self.sections.borrow()[section].clone();
                let store = self.store;
                let page = page.clone();
                let top = Rc::clone(&self.top);
                let drawn = Rc::clone(&self.drawn);
                let built_from = Rc::clone(&built_from);
                let measured = Rc::clone(&self.measured);
                let (item, empty) = (Rc::clone(&item), Rc::clone(&empty));
                LazyRows::new(move |window, cx| {
                    let (local, view) = match &page {
                        Some(page) => {
                            let offset_y = page.offset().y;
                            let page_height = page.bounds().size.height;
                            built_from.set(Some((offset_y, page_height, top.get())));
                            let view = match page_height {
                                h if h > px(0.) => h,
                                _ => window.viewport_size().height,
                            };
                            (-offset_y - top.get(), view)
                        }
                        // Without a page the whole grid is in view.
                        None => (px(0.), px(f32::INFINITY)),
                    };
                    let in_view = |from: Pixels, to: Pixels| to > local && from < local + view;
                    if in_view(placed.header_top, placed.body_top) {
                        widen(&drawn, placed.header_row);
                    }
                    let head = measure(
                        header(store, &spec, section == 0, cx),
                        &measured,
                        spec.key.clone(),
                        true,
                    );
                    let body = match placed.rows {
                        None => {
                            let end = placed.body_top + placed.body_height;
                            if in_view(placed.body_top, end) {
                                widen(&drawn, placed.header_row + 1);
                            }
                            let row = div()
                                .w_full()
                                .pb(GRID_GAP)
                                .child(empty(section, window, cx));
                            measure(row, &measured, spec.key.clone(), false)
                        }
                        Some((rows, row_height)) => {
                            let rel = local - placed.body_top;
                            let start =
                                ((rel / row_height).floor() as isize - 1).clamp(0, rows as isize);
                            let end = (((rel + view) / row_height).ceil() as isize)
                                .saturating_add(1)
                                .clamp(start, rows as isize);
                            let (start, end) = (start as usize, end as usize);
                            if start < end {
                                widen(&drawn, placed.header_row + 1 + start);
                                widen(&drawn, placed.header_row + end);
                            }
                            let built = v_flex().w_full().pt(row_height * start as f32).children(
                                (start..end).map(|row| {
                                    let id = ("section-row", placed.header_row + 1 + row);
                                    page_row(
                                        &spec,
                                        (section, row),
                                        columns,
                                        width,
                                        &item,
                                        window,
                                        cx,
                                    )
                                    .id(id)
                                }),
                            );
                            div()
                                .w_full()
                                .flex_none()
                                .h(placed.body_height)
                                .child(built)
                                .into_any_element()
                        }
                    };
                    v_flex()
                        .w_full()
                        .flex_none()
                        .child(head)
                        .child(body)
                        .into_any_element()
                })
                .into_any_element()
            })
            .collect();

        v_flex()
            .id(self.id.clone())
            .test_support()
            .relative()
            .w_full()
            .flex_none()
            .child(watch)
            .children(sections)
            .child(self.hook_canvas())
            .into_any_element()
    }

    // Rows hold the column count they were built with, so a breakpoint change lays them out
    // again before any row is drawn, keeping the first visible card in view.
    fn rebuild_on_column_change(&mut self) {
        let columns = self.columns();
        if columns == self.built_columns {
            return;
        }
        let kept = self.kept();
        self.built_columns = columns;
        self.rebuild(Scroll::Keep, kept);
    }

    /// A canvas after the rows: by its prepaint the grid has built this frame's rows. The hook
    /// runs deferred, since a notify raised during prepaint is dropped.
    fn hook_canvas(&self) -> impl IntoElement {
        let drawn = Rc::clone(&self.drawn);
        let rows = Rc::clone(&self.rows);
        let sections = Rc::clone(&self.sections);
        let hook = Rc::clone(&self.near_end);
        let fired = Rc::clone(&self.fired_near_end);
        let visible = Rc::clone(&self.visible);
        let reported = Rc::clone(&self.reported_visible);
        canvas(
            move |_, _, cx| {
                let Some((low, high)) = drawn.get() else {
                    return;
                };
                if let Some(f) = visible.borrow().clone() {
                    let ranges = visible_ranges(rows.borrow().get(low..=high).unwrap_or_default());
                    if reported.borrow().as_ref() != Some(&ranges) {
                        *reported.borrow_mut() = Some(ranges.clone());
                        cx.defer(move |cx| f(ranges, cx));
                    }
                }
                let count = rows.borrow().len();
                let more = sections.borrow().last().is_some_and(|s| s.more);
                if more
                    && high + NEAR_END_ROWS + 1 >= count
                    && fired.get() != Some(count)
                    && let Some(f) = hook.borrow().clone()
                {
                    fired.set(Some(count));
                    cx.defer(move |cx| f(cx));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }
}

// The row that now holds `(section, item)`: the section's header when the page rested on a
// header or the section is empty, else the item clamped to the section's length; the last
// row when the section is gone.
fn keep_row(
    rows: &[SectionRow],
    sections: &[SectionSpec],
    (section, item, on_header): (usize, usize, bool),
) -> usize {
    let Some(spec) = sections.get(section) else {
        return rows.len().saturating_sub(1);
    };
    let on_header = on_header || spec.len == 0;
    let item = item.min(spec.len.saturating_sub(1));
    rows.iter()
        .position(|row| match row {
            SectionRow::Header { section: s } => *s == section && on_header,
            SectionRow::Cards { section: s, range } => {
                *s == section && !on_header && range.contains(&item)
            }
            SectionRow::Table { section: s, index } => {
                *s == section && !on_header && *index == item
            }
            SectionRow::Empty { .. } => false,
        })
        .unwrap_or(0)
}

// Measured header heights are keyed by section key, so two sections must not share one.
fn debug_assert_unique_keys(sections: &[SectionSpec]) {
    debug_assert!(
        sections
            .iter()
            .enumerate()
            .all(|(i, s)| sections[..i].iter().all(|t| t.key != s.key)),
        "section keys must be unique"
    );
}

// Each section's items among the drawn rows, merged into one range per section in order.
fn visible_ranges(rows: &[SectionRow]) -> Vec<(usize, Range<usize>)> {
    let mut ranges: Vec<(usize, Range<usize>)> = Vec::new();
    for row in rows {
        let (section, items) = match row {
            SectionRow::Cards { section, range } => (*section, range.clone()),
            SectionRow::Table { section, index } => (*section, *index..*index + 1),
            SectionRow::Header { .. } | SectionRow::Empty { .. } => continue,
        };
        match ranges.last_mut() {
            Some((last, range)) if *last == section => range.end = items.end,
            _ => ranges.push((section, items)),
        }
    }
    ranges
}

// Adds `ix` to the drawn row span.
fn widen(drawn: &Cell<Option<(usize, usize)>>, ix: usize) {
    drawn.set(Some(
        drawn
            .get()
            .map_or((ix, ix), |(low, high)| (low.min(ix), high.max(ix))),
    ));
}

// Wraps a header or Empty row with a canvas that records its painted height under `key`; a
// change asks for another frame, since the window arithmetic read the old one.
fn measure(
    row: impl IntoElement,
    measured: &Rc<Measured>,
    key: SharedString,
    is_header: bool,
) -> AnyElement {
    let measured = Rc::clone(measured);
    let probe = canvas(
        move |bounds, window, _| {
            let height = bounds.size.height;
            let map = if is_header {
                measured.last_header.set(height);
                &measured.headers
            } else {
                &measured.empties
            };
            if map.borrow_mut().insert(key.clone(), height) != Some(height) {
                window.request_animation_frame();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full();
    div()
        .relative()
        .w_full()
        .flex_none()
        .child(row)
        .child(probe)
        .into_any_element()
}

// Body row `row` of a non-empty section in page mode: a row of cards in whole-pixel cells, as
// `CardGrid` lays them, or one full-width table row.
fn page_row(
    spec: &SectionSpec,
    (section, row): (usize, usize),
    columns: usize,
    width: Pixels,
    item: &ItemFn,
    window: &mut Window,
    cx: &mut App,
) -> gpui_kit::Div {
    match &spec.layout {
        SectionLayout::Cards { card_height } => {
            let cell = cell_width(width, columns);
            let height = card_height(cell);
            h_flex()
                .w_full()
                .flex_none()
                .gap(GRID_GAP)
                .pb(GRID_GAP)
                .children((row * columns..(row + 1) * columns).map(|ix| {
                    let slot = div().flex_none().w(cell).h(height);
                    if ix < spec.len {
                        slot.child(item(section, ix, cell, window, cx))
                    } else {
                        slot
                    }
                }))
        }
        SectionLayout::Table { row_height } => div()
            .w_full()
            .flex_none()
            .h(*row_height)
            .child(item(section, row, width, window, cx)),
    }
}

// A section's title with its count beside it, as v5's store section headers. A section with no
// title draws only its caption, so a lone table shows its column titles and nothing above them.
fn header(store: Page, spec: &SectionSpec, first: bool, cx: &App) -> impl IntoElement {
    let caption = spec.caption.as_ref().map(|caption| caption(cx));
    if spec.title.is_empty() {
        return v_flex().w_full().children(caption);
    }
    let muted = cx.theme().muted_foreground;
    let title = h_flex()
        .w_full()
        .items_baseline()
        .gap_2()
        .child(labelled(
            div().text_lg().font_weight(FontWeight::SEMIBOLD),
            ids::store_section(store, &spec.key),
            spec.title.clone(),
        ))
        // A searching section hides its stale count behind a spinner, even before a first count.
        .map(|row| match (spec.busy, spec.total) {
            (true, _) => row.child(
                div()
                    .id(ids::store_section_busy(store, &spec.key))
                    .test_support()
                    .child(Spinner::new()),
            ),
            (false, Some(total)) => row.child(labelled(
                div().text_sm().text_color(muted),
                ids::store_section_count(store, &spec.key),
                grouped(total),
            )),
            (false, None) => row,
        });
    v_flex()
        .w_full()
        .when(!first, |col| col.pt_6())
        .pb_4()
        .child(title)
        .children(caption)
}
