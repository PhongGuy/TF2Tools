//! The class weapons block under an open class row: the selected class's weapon sums over the
//! history range, in the open log's class card layout.

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div, px,
};
use tf2tools_core::{ClassWeapons, LogsRange, TfClass, WeaponNames};

use super::tables::{WeaponRow, class_weapon_rows};
use super::text::{counting_text, no_weapons_text, weapons_title};
use crate::i18n::format::grouped;
use crate::i18n::tr;
use crate::ids;
use crate::kill_icons::{ICON_SLOT, KillIconImages, SLOT_GAP, icon_slot, weapon_icon};
use crate::widgets::labelled;
use crate::widgets::scroll::sideways;

// The name column keeps room for long logs.tf names; the rest fit their own title and years
// of logs on one line: "123,456 (100%)" kills and "12,345,678 (100%)" damage.
const NAME: Pixels = px(200.);
const KILLS: Pixels = px(136.);
const DAMAGE: Pixels = px(172.);
const ACCURACY: Pixels = px(80.);
// The block starts under the class name, past the row's padding and icon.
const INDENT: Pixels = px(40.);

/// The block for `weapons`, read for `class` over `range` and named by `names`, showing only the
/// weapons `class` can equip; a second click on its class row closes it.
pub(super) fn class_weapons_block(
    class: TfClass,
    weapons: &ClassWeapons,
    names: &WeaponNames,
    icons: &KillIconImages,
    range: LogsRange,
    cx: &App,
) -> impl IntoElement + use<> {
    let muted = cx.theme().muted_foreground;
    let rows = class_weapon_rows(class, weapons, names);
    let note = if weapons.pending() > 0 {
        Some(counting_text(weapons.pending()))
    } else if rows.is_empty() {
        Some(no_weapons_text().to_string())
    } else {
        None
    };
    let header = labelled(
        div().font_weight(FontWeight::SEMIBOLD),
        ids::LOGSTF_CLASS_WEAPONS_TITLE,
        weapons_title(class, range, weapons.logs()),
    );
    v_flex()
        .id(ids::LOGSTF_CLASS_WEAPONS)
        .test_support()
        .ml(INDENT)
        .mr_3()
        .my_1()
        .gap_2()
        .p_3()
        .rounded(cx.theme().radius)
        .bg(cx.theme().muted.opacity(0.4))
        .child(header)
        .children(note.map(|note| {
            labelled(
                div().text_sm().text_color(muted),
                ids::LOGSTF_CLASS_WEAPONS_NOTE,
                note,
            )
        }))
        .children((!rows.is_empty()).then(|| weapon_table(class, rows, names, icons, cx)))
}

// The column titles, then one line per weapon labelled as the class card's rows are. A block
// too narrow for them scrolls them sideways in a box of its own.
fn weapon_table(
    class: TfClass,
    rows: Vec<WeaponRow>,
    names: &WeaponNames,
    icons: &KillIconImages,
    cx: &App,
) -> impl IntoElement + use<> {
    let border = cx.theme().border;
    let cell = |width: Pixels| div().w(width).flex_none().text_right();
    let rows: Vec<_> = rows
        .into_iter()
        .map(|w| {
            let image = icons.for_weapon(&w.raw, Some(class), names).cloned();
            (w, image)
        })
        .collect();
    // Once any row has an icon, every row keeps a slot for one so the names line up; the name
    // column grows by the slot so long names keep their room.
    let slotted = rows.iter().any(|(_, image)| image.is_some());
    let name_min = if slotted {
        NAME + ICON_SLOT + SLOT_GAP
    } else {
        NAME
    };
    let head = h_flex()
        .id(ids::LOGSTF_CLASS_WEAPONS_HEAD)
        .test_support()
        .gap_2()
        .whitespace_nowrap()
        .text_color(cx.theme().muted_foreground)
        .font_weight(FontWeight::MEDIUM)
        .child(
            div()
                .flex_1()
                .min_w(name_min)
                .child(tr!("logs_tf.weapons.weapon")),
        )
        .child(cell(KILLS).child(tr!("logs_tf.weapons.kills")))
        .child(cell(DAMAGE).child(tr!("logs_tf.weapons.damage")))
        .child(cell(ACCURACY).child(tr!("logs_tf.weapons.accuracy")));
    let rows = rows.into_iter().map(|(w, image)| {
        let kills = format!("{} ({})", grouped(w.kills.into()), w.kill_share);
        let dmg = format!("{} ({})", grouped(w.dmg.into()), w.dmg_share);
        let label: SharedString = format!("{} {kills} {dmg} {}", w.name, w.accuracy).into();
        let icon =
            image.map(|image| weapon_icon(ids::logstf_class_weapon_icon(class, &w.raw), &image));
        let name = h_flex()
            .flex_1()
            .min_w(name_min)
            .gap_1()
            .items_center()
            .children(slotted.then(|| icon_slot(icon)))
            .child(
                div()
                    .id(ids::logstf_class_weapon_name(class, &w.raw))
                    .test_support()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(w.name),
            );
        h_flex()
            .id(ids::logstf_class_weapon(class, &w.raw))
            .aria_label(label)
            .test_support()
            .gap_2()
            .py_0p5()
            .border_t_1()
            .border_color(border)
            .child(name)
            .child(cell(KILLS).child(kills))
            .child(cell(DAMAGE).child(dmg))
            .child(cell(ACCURACY).child(w.accuracy))
    });
    let rows: Vec<_> = rows.collect();
    let table = v_flex().w_full().text_sm().child(head).children(rows);
    sideways(ids::LOGSTF_CLASS_WEAPONS_SCROLL, table)
}
