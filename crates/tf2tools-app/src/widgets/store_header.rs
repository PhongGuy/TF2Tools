//! The one layout every store tab's top uses: intro, sync banner, the search row, the filter
//! row and whatever hangs below it. Layout only; each page builds its own controls.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    Styled as _, TestSupportExt as _, Window, div, px,
};

use crate::ids;

/// A store tab's header. Every slot is optional; a row with nothing in it is left out.
#[derive(IntoElement, Default)]
pub struct StoreHeader {
    intro: Option<AnyElement>,
    banner: Option<AnyElement>,
    search: Option<AnyElement>,
    favorites: Option<AnyElement>,
    chips: Vec<AnyElement>,
    count: Option<AnyElement>,
    filters: Vec<AnyElement>,
    sort: Option<AnyElement>,
    actions: Vec<AnyElement>,
    below: Option<AnyElement>,
}

impl StoreHeader {
    pub fn new() -> Self {
        Self::default()
    }

    /// The first line: a source line or a heading.
    pub fn intro(mut self, el: impl IntoElement) -> Self {
        self.intro = Some(el.into_any_element());
        self
    }

    /// The sync banner, always above the search row; `None` while nothing syncs.
    pub fn banner(mut self, el: Option<AnyElement>) -> Self {
        self.banner = el;
        self
    }

    /// The search box, which fills a slot 160 to 288 px wide.
    pub fn search(mut self, el: impl IntoElement) -> Self {
        self.search = Some(el.into_any_element());
        self
    }

    /// The Favorites toggle, straight after the search box.
    pub fn favorites(mut self, el: impl IntoElement) -> Self {
        self.favorites = Some(el.into_any_element());
        self
    }

    /// One removable chip for an applied filter, after Favorites.
    pub fn chip(mut self, el: impl IntoElement) -> Self {
        self.chips.push(el.into_any_element());
        self
    }

    /// The result count, at the search row's right edge.
    pub fn count(mut self, el: impl IntoElement) -> Self {
        self.count = Some(el.into_any_element());
        self
    }

    /// One filter control, at the filter row's left.
    pub fn filter(mut self, el: impl IntoElement) -> Self {
        self.filters.push(el.into_any_element());
        self
    }

    /// The Sort control, at the filter row's right.
    pub fn sort(mut self, el: impl IntoElement) -> Self {
        self.sort = Some(el.into_any_element());
        self
    }

    /// One action button, after Sort at the filter row's right edge.
    pub fn action(mut self, el: impl IntoElement) -> Self {
        self.actions.push(el.into_any_element());
        self
    }

    /// What unfolds under the filter row, such as the Curated tab's facet rows.
    pub fn below(mut self, el: impl IntoElement) -> Self {
        self.below = Some(el.into_any_element());
        self
    }

    // Search, Favorites and the chips wrap as one group that takes the row's slack, so the
    // count keeps the right edge however many chips there are.
    fn search_row(&mut self) -> Option<AnyElement> {
        let empty = self.search.is_none() && self.favorites.is_none() && self.chips.is_empty();
        if empty && self.count.is_none() {
            return None;
        }
        let search = self
            .search
            .take()
            .map(|el| div().flex_1().min_w(px(160.)).max_w(px(288.)).child(el));
        let left = h_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .items_center()
            .flex_wrap()
            .children(search)
            .children(self.favorites.take())
            .children(self.chips.drain(..));
        let count = self.count.take().map(|el| div().flex_none().child(el));
        let row = h_flex()
            .id(ids::STORE_HEADER_ROW)
            .test_support()
            .w_full()
            .gap_4()
            .items_center()
            .child(left)
            .children(count);
        Some(row.into_any_element())
    }

    // Filters wrap one by one from the left; Sort and the actions stay together at the right.
    fn filter_row(&mut self) -> Option<AnyElement> {
        let right = self.sort.is_some() || !self.actions.is_empty();
        if self.filters.is_empty() && !right {
            return None;
        }
        let actions = (!self.actions.is_empty()).then(|| {
            h_flex()
                .gap_2()
                .items_center()
                .children(self.actions.drain(..))
        });
        let row = h_flex()
            .id(ids::STORE_HEADER_FILTERS)
            .test_support()
            .w_full()
            .gap_4()
            .items_center()
            .flex_wrap()
            .children(self.filters.drain(..))
            .when(right, |row| {
                row.child(
                    h_flex()
                        .ml_auto()
                        .gap_4()
                        .items_center()
                        .children(self.sort.take())
                        .children(actions),
                )
            });
        Some(row.into_any_element())
    }
}

impl RenderOnce for StoreHeader {
    fn render(mut self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let search_row = self.search_row();
        let filter_row = self.filter_row();
        // What unfolds below belongs to the filters, so it sits closer to them than a row does.
        let filters = (filter_row.is_some() || self.below.is_some()).then(|| {
            v_flex()
                .w_full()
                .gap_3()
                .children(filter_row)
                .children(self.below)
        });
        v_flex()
            .id(ids::STORE_HEADER)
            .test_support()
            .w_full()
            .gap_6()
            .children(self.intro)
            .children(self.banner)
            .children(search_row)
            .children(filters)
    }
}
