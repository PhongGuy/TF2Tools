//! The rows of every dropdown menu. The kit draws a long menu's scrollbar over its rows, where it
//! covers the tick on the current choice, so a menu that scrolls draws its rows short of the bar.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::searchable_list::{SearchableListDelegate, SearchableListItem};
use gpui_kit::component::{Icon, IndexPath, Sizable as _, h_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    SharedString, Styled as _, TestSupportExt as _, Window, canvas, div, px,
};

use crate::ids;

/// The kit's padding above and below a menu's rows.
const LIST_PADDING: Pixels = px(8.);

/// A menu's rows, for a `SelectState`. A menu that fits looks as the kit draws it.
pub struct MenuRows<T> {
    rows: Vec<MenuRow<T>>,
    fit: Rc<Fit>,
}

/// One row: the item it shows and its place, which tells `Fit` how tall the rows are.
#[derive(Clone)]
pub struct MenuRow<T> {
    item: T,
    ix: usize,
    fit: Rc<Fit>,
}

/// Whether the menu scrolls. The kit keeps its scroll handle to itself, so this is read off
/// where the rows land as they are drawn.
#[derive(Default)]
struct Fit {
    count: usize,
    scrolls: Cell<bool>,
    /// The height the rows show in, known once the top of the list has been drawn.
    view: Cell<Option<Pixels>>,
    /// The last row drawn and its top.
    last: Cell<Option<(usize, Pixels)>>,
}

impl Fit {
    // Rows are drawn in order, so two in a row give the height of one, and a first row that is
    // not the menu's own first means it has scrolled.
    fn drew(&self, ix: usize, top: Pixels, window: &Window, cx: &mut App) {
        let was = self.scrolls.get();
        match self.last.replace(Some((ix, top))) {
            Some((above, above_top)) if above + 1 == ix => {
                if let Some(view) = self.view.get() {
                    let rows = (top - above_top) * self.count as f32;
                    self.scrolls.set(rows + LIST_PADDING > view + px(1.));
                }
            }
            _ if ix > 0 => {
                self.view.set(None);
                self.scrolls.set(true);
            }
            _ => {}
        }
        if self.scrolls.get() != was {
            window.defer(cx, |window, _| window.refresh());
        }
    }
}

impl<T> From<Vec<T>> for MenuRows<T> {
    fn from(items: Vec<T>) -> Self {
        let fit = Rc::new(Fit {
            count: items.len(),
            ..Fit::default()
        });
        let rows = (items.into_iter().enumerate())
            .map(|(ix, item)| MenuRow {
                item,
                ix,
                fit: Rc::clone(&fit),
            })
            .collect();
        Self { rows, fit }
    }
}

impl<T: SearchableListItem + 'static> SearchableListItem for MenuRow<T> {
    type Value = T::Value;

    fn title(&self) -> SharedString {
        self.item.title()
    }

    fn display_title(&self) -> Option<AnyElement> {
        self.item.display_title()
    }

    fn render(&self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (fit, ix) = (Rc::clone(&self.fit), self.ix);
        let probe = canvas(
            move |bounds, window, cx| fit.drew(ix, bounds.top(), window, cx),
            |_, _, _, _| {},
        );
        div()
            .relative()
            .child(probe.absolute().inset_0())
            .child(self.item.render(window, cx))
    }

    fn value(&self) -> &T::Value {
        self.item.value()
    }

    fn matches(&self, query: &str) -> bool {
        self.item.matches(query)
    }

    fn disabled(&self) -> bool {
        self.item.disabled()
    }
}

impl<T: SearchableListItem + 'static> SearchableListDelegate for MenuRows<T> {
    type Item = MenuRow<T>;

    fn items_count(&self, _: usize) -> usize {
        self.rows.len()
    }

    fn item(&self, ix: IndexPath) -> Option<&MenuRow<T>> {
        self.rows.get(ix.row)
    }

    fn position<V>(&self, value: &V) -> Option<IndexPath>
    where
        MenuRow<T>: SearchableListItem<Value = V>,
        V: PartialEq,
    {
        (self.rows.iter().position(|row| row.value() == value))
            .map(|ix| IndexPath::default().row(ix))
    }

    // An empty heading: it draws straight in the list, so it sees how much of the list shows.
    fn render_section_header(&self, _: usize, _: &mut Window, _: &mut App) -> Option<AnyElement> {
        let fit = Rc::clone(&self.fit);
        let probe = canvas(
            move |_, window, _| {
                fit.view.set(Some(window.content_mask().bounds.size.height));
            },
            |_, _, _, _| {},
        );
        Some(
            div()
                .relative()
                .child(probe.absolute().inset_0())
                .into_any_element(),
        )
    }

    // The kit still leaves room for its own tick after a row drawn here, and that room is what
    // keeps ours clear of the bar.
    fn render_item(
        &self,
        _: IndexPath,
        row: &MenuRow<T>,
        checked: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        if !self.fit.scrolls.get() {
            return None;
        }
        let tick = (div().flex_none()).child(Icon::new(IconName::Check).xsmall());
        let tick = match checked {
            true => (tick.id(ids::MENU_TICK).test_support()).into_any_element(),
            false => tick.invisible().into_any_element(),
        };
        let name = div()
            .flex_1()
            .min_w_0()
            .truncate()
            .child(row.render(window, cx));
        Some(
            h_flex()
                .w_full()
                .min_w_0()
                .gap_1()
                .child(name)
                .child(tick)
                .into_any_element(),
        )
    }
}
