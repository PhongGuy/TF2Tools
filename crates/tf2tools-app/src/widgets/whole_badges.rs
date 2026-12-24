//! Badge rows that show each badge whole or not at all.

use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId,
    InspectorElementId, LayoutId, Pixels, Point, Size, Style, Window, point, px, size,
};

/// `badges` in at most `rows` rows, `gap` apart both ways. A badge wider than the row, or with
/// no room left in the last one, is not drawn, and a later one that fits takes its place.
pub(crate) struct WholeBadges {
    badges: Vec<AnyElement>,
    rows: usize,
    gap: Pixels,
}

impl WholeBadges {
    pub(crate) fn new(badges: Vec<AnyElement>, rows: usize, gap: Pixels) -> Self {
        Self { badges, rows, gap }
    }
}

/// Where each size goes in a row `width` wide (`None` for a badge left out), and the height used.
fn place(
    sizes: &[Size<Pixels>],
    rows: usize,
    gap: Pixels,
    width: Pixels,
) -> (Vec<Option<Point<Pixels>>>, Pixels) {
    let (mut left, mut top, mut bottom, mut row) = (px(0.), px(0.), px(0.), 1);
    let spots = sizes
        .iter()
        .map(|badge| {
            if rows == 0 || badge.width > width {
                return None;
            }
            if left + badge.width > width {
                if row == rows {
                    return None;
                }
                (left, top, row) = (px(0.), bottom + gap, row + 1);
            }
            let spot = point(left, top);
            left += badge.width + gap;
            bottom = bottom.max(top + badge.height);
            Some(spot)
        })
        .collect();
    (spots, bottom)
}

impl Element for WholeBadges {
    type RequestLayoutState = Vec<Size<Pixels>>;
    type PrepaintState = Vec<bool>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    // Each badge is measured at its natural width, then the rows are packed once the width is
    // known.
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let natural = size(AvailableSpace::MaxContent, AvailableSpace::MaxContent);
        let sizes: Vec<_> = self
            .badges
            .iter_mut()
            .map(|badge| badge.layout_as_root(natural, window, cx))
            .collect();
        let (measured, rows, gap) = (sizes.clone(), self.rows, self.gap);
        let layout =
            window.request_measured_layout(Style::default(), move |known, available, _, _| {
                let width = known.width.unwrap_or(match available.width {
                    AvailableSpace::Definite(width) => width,
                    AvailableSpace::MinContent | AvailableSpace::MaxContent => {
                        measured.iter().fold(px(0.), |sum, b| sum + b.width + gap)
                    }
                });
                size(width, place(&measured, rows, gap, width).1)
            });
        (layout, sizes)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        sizes: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let (spots, _) = place(sizes, self.rows, self.gap, bounds.size.width);
        let mut drawn = Vec::with_capacity(spots.len());
        for (badge, spot) in self.badges.iter_mut().zip(spots) {
            if let Some(spot) = spot {
                badge.prepaint_at(bounds.origin + spot, window, cx);
            }
            drawn.push(spot.is_some());
        }
        drawn
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        drawn: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for (badge, drawn) in self.badges.iter_mut().zip(drawn) {
            if *drawn {
                badge.paint(window, cx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::place;
    use gpui_kit::{Pixels, Point, Size, point, px, size};

    fn row(widths: &[f32], rows: usize) -> (Vec<Option<Point<Pixels>>>, Pixels) {
        let sizes: Vec<Size<Pixels>> = widths.iter().map(|w| size(px(*w), px(21.))).collect();
        place(&sizes, rows, px(4.), px(100.))
    }

    #[test]
    fn a_badge_wider_than_the_row_is_left_out() {
        let (spots, height) = row(&[120., 40.], 1);
        assert_eq!(spots, [None, Some(point(px(0.), px(0.)))]);
        assert_eq!(height, px(21.));
    }

    #[test]
    fn badges_wrap_until_the_last_row_is_full() {
        let (spots, height) = row(&[60., 60., 60., 30.], 2);
        assert_eq!(
            spots,
            [
                Some(point(px(0.), px(0.))),
                Some(point(px(0.), px(25.))),
                None,
                Some(point(px(64.), px(25.))),
            ]
        );
        assert_eq!(height, px(46.));
    }

    #[test]
    fn a_badge_as_wide_as_the_row_fits() {
        assert_eq!(row(&[100.], 1).0, [Some(point(px(0.), px(0.)))]);
    }

    #[test]
    fn nothing_that_fits_takes_no_height() {
        assert_eq!(row(&[120.], 2), (vec![None], px(0.)));
    }
}
