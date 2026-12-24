//! The open log's players table, sortable by any header as on logs.tf.

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    ScrollHandle, Styled as _, TestSupportExt as _, WeakEntity, div, px,
};
use tf2tools_core::{LogColumns, LogDetail, PlayerLine};

use super::popover::class_hover;
use super::{NUMBER, team_cell};
use crate::i18n::format::grouped;
use crate::ids;
use crate::pages::logs_tf::LogsTfPage;
use crate::pages::logs_tf::head::{Align, sortable};
use crate::pages::logs_tf::sort::{PlayerColumn, PlayerSort, sort_players_shown};
use crate::pages::logs_tf::text::{floored, one_decimal, reads_zero};
use crate::services::Services;
use crate::widgets::class_icon::class_icon;
use crate::widgets::scroll::scrolled_part;

// The table's fixed columns. The name is sized at its minimum so a long one never widens the
// table, and grows into any room the window leaves, truncating what still does not fit.
const TEAM: Pixels = px(44.);
const NAME_MIN: Pixels = px(100.);
// A class icon, a size up from the other tables' because the art leaves empty borders; and
// room for four of them, as many as a player shows before the rest clip: 4 x 24 plus 3 x 2 gaps.
const CLASS_ICON: Pixels = px(24.);
const CLASSES: Pixels = px(102.);

// A number column whose four-letter title needs room beside it for the sort arrow.
const WIDE: Pixels = px(44.);

// One number column: which sort it is and how a player's cell reads.
type Column = (PlayerColumn, fn(&PlayerLine) -> String);

/// The players table in `sort`'s order, with the columns this log recorded. Each header is a
/// button that asks `page` to sort by its column; tracked players stay highlighted. In a narrow
/// window the team and name stay put while the classes and numbers scroll sideways as one
/// under `scroll`, inside a `pinned` sideways box on the same handle.
pub(super) fn players_table(
    log: &LogDetail,
    sort: PlayerSort,
    tracked: &super::Tracked,
    scroll: &ScrollHandle,
    page: WeakEntity<LogsTfPage>,
    cx: &App,
) -> Div {
    let columns = player_columns(log.columns());
    // A kept sort by a column this log hides lists in the default order, but stays saved.
    let shown = sort.shown_in(log.columns());
    let header = |column: PlayerColumn| {
        let page = page.clone();
        let sorted = shown.filter(|s| s.column == column);
        let title = column.title();
        // Text columns start their titles; number columns end theirs over their numbers.
        let text = matches!(
            column,
            PlayerColumn::Team | PlayerColumn::Name | PlayerColumn::Class
        );
        let align = if text { Align::Start } else { Align::End };
        sortable(
            ids::logstf_sort(title),
            ids::logstf_sort_title(title),
            column.label(),
            ids::logstf_sort_arrow(title),
            sorted.map(|s| s.descending),
            align,
        )
        .on_click(move |_, _, cx| {
            let _ = page.update(cx, |page, cx| page.sort_players_by(column, cx));
        })
    };
    let mut table = v_flex().w_full().child(
        h_flex()
            .id(ids::LOGSTF_PLAYERS_HEAD)
            .test_support()
            .items_start()
            .gap_1()
            .px_1()
            .py_1()
            .text_color(cx.theme().muted_foreground)
            .font_weight(FontWeight::MEDIUM)
            .child(header(PlayerColumn::Team).w(TEAM).flex_none())
            .child(
                header(PlayerColumn::Name)
                    .w(NAME_MIN)
                    .flex_grow(1.)
                    .flex_shrink_0(),
            )
            .child(stats(
                scroll,
                h_flex().items_start(),
                header(PlayerColumn::Class).w(CLASSES).ml_2().flex_none(),
                columns
                    .iter()
                    .map(|(c, _)| header(*c).w(width(*c)).flex_none()),
            )),
    );
    let assets = &cx.global::<Services>().assets;
    let players = log.players();
    let shown_name = |p: &PlayerLine| tracked.shown(p.steam_id(), p.name());
    for i in sort_players_shown(players, shown.unwrap_or_default(), &shown_name) {
        let player = &players[i];
        // Classes come longest first; the main one is solid, the rest fade.
        // Hovering one opens its class card.
        let icons = player.classes().iter().enumerate().map(|(n, c)| {
            let class = c.class();
            let icon = class_icon(class, assets.class_icon(class).as_deref(), CLASS_ICON);
            let icon = div()
                .id(ids::logstf_class_card(player.steam_id(), class))
                .test_support()
                .flex_none()
                .when(n > 0, |el| el.opacity(0.5))
                .child(icon);
            class_hover(page.clone(), player.steam_id(), c.class(), icon)
        });
        table = table.child(
            super::player_row(
                h_flex().id(ids::logstf_player_row(player.steam_id())),
                tracked.is(player.steam_id()),
                cx,
            )
            .test_support()
            .gap_1()
            .px_1()
            .py_1()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(team_cell(player.team(), cx).w(TEAM))
            .child(super::name_cell(
                div()
                    .id(ids::logstf_player_name(player.steam_id()))
                    .w(NAME_MIN)
                    .flex_grow(1.)
                    .flex_shrink_0(),
                player.steam_id(),
                player.name(),
                tracked,
                "player",
            ))
            .child(stats(
                scroll,
                h_flex(),
                // Kept clear of a cut-off name before it.
                h_flex()
                    .w(CLASSES)
                    .ml_2()
                    .flex_none()
                    .gap_0p5()
                    .overflow_hidden()
                    .children(icons),
                columns.iter().map(|(column, cell)| {
                    let text = cell(player);
                    let zero = reads_zero(&text);
                    super::number(text)
                        .w(width(*column))
                        .when(zero, |el| el.text_color(cx.theme().muted_foreground))
                }),
            )),
        );
    }
    table
}

// The classes cell and the number cells of the title line or of a player's row: the part of
// the line that scrolls sideways. `line` aligns the cells as its row does; they are spaced as
// the row spaces its own.
fn stats<E: IntoElement>(
    scroll: &ScrollHandle,
    line: Div,
    classes: impl IntoElement,
    numbers: impl IntoIterator<Item = E>,
) -> impl IntoElement {
    let line = line.flex_none().gap_1().child(classes).children(numbers);
    scrolled_part(ids::LOGSTF_PLAYERS_STATS, scroll).child(line)
}

// A number column's width: the common one, or wider for a title that needs it.
fn width(column: PlayerColumn) -> Pixels {
    use PlayerColumn as P;
    let wide = matches!(
        column,
        P::DamagePerMin | P::KaPerD | P::DamageTakenPerMin | P::Caps
    );
    if wide { WIDE } else { NUMBER }
}

// logs.tf's number columns in its order, without the ones the log did not record.
fn player_columns(c: &LogColumns) -> Vec<Column> {
    use PlayerColumn as P;
    let all: [Column; 14] = [
        (P::Kills, |p| p.kills().to_string()),
        (P::Assists, |p| p.assists().to_string()),
        (P::Deaths, |p| p.deaths().to_string()),
        (P::Damage, |p| grouped(p.dmg().into())),
        (P::DamagePerMin, |p| grouped(p.da_per_min().into())),
        (P::KaPerD, |p| one_decimal(p.kapd())),
        (P::KPerD, |p| one_decimal(p.kpd())),
        (P::DamageTaken, |p| grouped(p.dt().into())),
        (P::DamageTakenPerMin, |p| floored(p.dt_per_min())),
        (P::Medkits, |p| p.medkits().to_string()),
        (P::Backstabs, |p| p.backstabs().to_string()),
        (P::Headshots, |p| p.headshots().to_string()),
        (P::Airshots, |p| p.airshots().to_string()),
        (P::Caps, |p| p.caps().to_string()),
    ];
    all.into_iter()
        .filter(|(column, _)| column.recorded(c))
        .collect()
}
