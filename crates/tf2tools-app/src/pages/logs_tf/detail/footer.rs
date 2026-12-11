//! The open log's footer buttons, Show Chat, Show Killstreaks, Download log and its demo's
//! own, and the dialogs the first two open.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    WeakEntity, Window, div, px,
};
use tf2tools_core::{LogDetail, SteamId, Team};

use super::{team_cell, team_colour};
use crate::i18n::tr;
use crate::ids;
use crate::pages::logs_tf::LogsTfPage;
use crate::pages::logs_tf::demo::DemoFooter;
use crate::pages::logs_tf::tables::ChatRow;
use crate::pages::logs_tf::text::{DEMOS_TF, demo_button_label, duration_text, streaks_label};
use crate::services::Services;
use crate::widgets::dialog_frame::content_max_height;
use crate::widgets::tip::tip;

// The team badge's column, kept empty for a sender who is not a player so names line up.
const BADGE: Pixels = px(32.);
const TIME: Pixels = px(48.);
const NAME: Pixels = px(200.);
// The room a chat message keeps however long its sender's name.
const MESSAGE_MIN: Pixels = px(160.);

/// One killstreak as the dialog lists it, its time already worded.
#[derive(Clone)]
pub(in crate::pages::logs_tf) struct StreakRow {
    time: String,
    steam_id: SteamId,
    team: Option<Team>,
    name: String,
    streak: u32,
}

/// The log's killstreaks in core's order, each named from its player's line.
pub(in crate::pages::logs_tf) fn streak_rows(log: &LogDetail) -> Vec<StreakRow> {
    log.killstreaks()
        .iter()
        .map(|k| {
            let player = log.players().iter().find(|p| p.steam_id() == k.steam_id());
            StreakRow {
                time: duration_text(k.at()),
                steam_id: k.steam_id(),
                team: player.map(|p| p.team()),
                name: player.map_or_else(|| k.steam_id().id64().to_string(), |p| p.name().into()),
                streak: k.streak(),
            }
        })
        .collect()
}

/// The buttons under the kill matrix: Show Chat and Show Killstreaks ask `page` to open
/// their dialogs (Killstreaks disabled when the log has none); Download log saves log `id`.
/// A found `demo` adds Download demo, disabled while it runs, Show file once this session
/// saved it, and a link to its demos.tf page; otherwise a line says how its lookup stands,
/// with Retry or Check again when asking again may help.
pub(super) fn footer(
    id: u64,
    log: &LogDetail,
    demo: Option<DemoFooter>,
    page: WeakEntity<LogsTfPage>,
    cx: &App,
) -> Div {
    let chat_page = page.clone();
    let download_page = page.clone();
    let demo_page = page.clone();
    let show_page = page.clone();
    let retry_page = page.clone();
    let (found, status) = match demo {
        Some(DemoFooter::Found(button)) => (Some(button), None),
        Some(DemoFooter::Status { says, again }) => (None, Some((says, again))),
        None => (None, None),
    };
    let demo = found;
    let streaks = log.killstreaks().len();
    // Buttons that outgrow the panel move to the next line whole; a label is never cut.
    h_flex()
        .flex_wrap()
        .gap_2()
        .child(
            Button::new(ids::LOGSTF_CHAT_TOGGLE)
                .outline()
                .small()
                .label(tr!("logs_tf.detail.show_chat"))
                .on_click(move |_, window, cx| {
                    let _ = chat_page.update(cx, |page, cx| page.open_chat(window, cx));
                }),
        )
        .child(
            Button::new(ids::LOGSTF_STREAKS_TOGGLE)
                .outline()
                .small()
                .label(streaks_label(streaks))
                .disabled(streaks == 0)
                .on_click(move |_, window, cx| {
                    let _ = page.update(cx, |page, cx| page.open_streaks(window, cx));
                }),
        )
        .child(
            Button::new(ids::logstf_download(id))
                .outline()
                .small()
                .label(tr!("logs_tf.detail.download"))
                .on_click(move |_, window, cx| {
                    let _ = download_page.update(cx, |page, cx| page.download_log(id, window, cx));
                }),
        )
        .children(demo.map(|demo| {
            Button::new(ids::logstf_demo_download(id))
                .outline()
                .small()
                .label(demo_button_label(demo.downloading))
                .disabled(demo.downloading.is_some())
                .on_click(move |_, window, cx| {
                    let _ = demo_page.update(cx, |page, cx| page.download_demo(id, window, cx));
                })
        }))
        .children(demo.filter(|demo| demo.saved).map(|_| {
            Button::new(ids::logstf_demo_show_file(id))
                .outline()
                .small()
                .icon(IconName::FolderOpen)
                .label(tr!("demos_tf.show_file"))
                .on_click(move |_, window, cx| {
                    let _ = show_page.update(cx, |page, cx| page.show_demo_file(id, window, cx));
                })
        }))
        .children(demo.map(|demo| {
            Button::new(ids::logstf_demo_link(id))
                .outline()
                .small()
                .icon(IconName::ExternalLink)
                .label(DEMOS_TF)
                .on_click(move |_, _, cx| {
                    let url = cx
                        .global::<Services>()
                        .demos
                        .endpoints()
                        .demo_page(demo.demo_id);
                    cx.open_url(&url);
                })
        }))
        .children(status.map(|(says, again)| {
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .id(ids::logstf_demo_status(id))
                        .aria_label(says.clone())
                        .test_support()
                        .text_color(cx.theme().muted_foreground)
                        .child(says),
                )
                .children(again.map(|label| {
                    Button::new(ids::logstf_demo_retry(id))
                        .outline()
                        .small()
                        .label(label)
                        .on_click(move |_, _, cx| {
                            let _ = retry_page.update(cx, |page, cx| page.retry_demo(id, cx));
                        })
                }))
        }))
}

/// The chat dialog's content: each line's team badge, the name in its team's colour and the
/// message, scrolling inside the dialog when it outgrows the window.
pub(in crate::pages::logs_tf) fn chat_dialog(
    rows: &[ChatRow],
    tracked: &super::Tracked,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let lines = rows.iter().enumerate().map(|(ix, row)| {
        let nickname = row
            .steam_id
            .and_then(|id| Some((id, tracked.nickname(id)?)));
        let shown = nickname.map_or(row.name.as_str(), |(_, n)| n);
        let label = SharedString::from(format!("{shown}: {}", row.msg));
        h_flex()
            .id(ids::logstf_chat_line(ix))
            .aria_label(label)
            .test_support()
            .items_start()
            .gap_2()
            .child(badge(row.team, cx))
            .child(
                // The name takes the line's spare room and is cut only past it.
                name(shown, row.team, cx)
                    .flex_initial()
                    .min_w_0()
                    .max_w_full()
                    .id(ids::logstf_chat_name(ix))
                    .test_support()
                    .tooltip(tip(ids::LOGSTF_NAME_TIP, shown.to_owned())),
            )
            .children(nickname.map(|(id, _)| {
                super::nick_marker(ids::logstf_nick(&format!("chat:{ix}"), id), &row.name)
            }))
            .child(div().flex_1().min_w(MESSAGE_MIN).child(row.msg.clone()))
    });
    let body = if rows.is_empty() {
        vec![muted(tr!("logs_tf.detail.chat_empty"), cx).into_any_element()]
    } else {
        lines.map(IntoElement::into_any_element).collect()
    };
    dialog_body(
        tr!("logs_tf.detail.chat_title"),
        ids::LOGSTF_CHAT,
        body,
        window,
        cx,
    )
}

/// The killstreaks dialog's content: when, who and how many, earliest first.
pub(in crate::pages::logs_tf) fn streaks_dialog(
    rows: &[StreakRow],
    tracked: &super::Tracked,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let header = h_flex()
        .gap_2()
        .text_color(cx.theme().muted_foreground)
        .child(div().w(TIME).flex_none().child(tr!("logs_tf.detail.time")))
        .child(div().flex_1().child(tr!("logs_tf.detail.player")))
        .child(
            div()
                .w(TIME)
                .flex_none()
                .text_right()
                .child(tr!("logs_tf.detail.streak")),
        );
    let lines = rows.iter().enumerate().map(|(ix, row)| {
        let nickname = tracked.nickname(row.steam_id);
        let shown = nickname.unwrap_or(&row.name);
        let label = SharedString::from(format!("{} {shown} {}", row.time, row.streak));
        h_flex()
            .id(ids::logstf_streak(ix))
            .aria_label(label)
            .test_support()
            .gap_2()
            .child(div().w(TIME).flex_none().child(row.time.clone()))
            .child(
                // The streak's name has the row to itself, so it is cut only at the row's end.
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        name(shown, row.team, cx)
                            .flex_initial()
                            .min_w_0()
                            .id(ids::logstf_streak_name(ix))
                            .aria_label(shown.to_owned())
                            .test_support()
                            .max_w_full(),
                    )
                    .children(nickname.map(|_| {
                        let place = format!("streak:{ix}");
                        super::nick_marker(ids::logstf_nick(&place, row.steam_id), &row.name)
                    })),
            )
            .child(
                div()
                    .w(TIME)
                    .flex_none()
                    .text_right()
                    .child(row.streak.to_string()),
            )
            .into_any_element()
    });
    let body = std::iter::once(header.into_any_element())
        .chain(lines)
        .collect();
    dialog_body(
        tr!("logs_tf.detail.killstreaks"),
        ids::LOGSTF_STREAKS,
        body,
        window,
        cx,
    )
}

// The title over `rows`, which scroll on their own once the dialog reaches the window's cap.
// The kit's close X floats into the top right corner, so the title keeps clear of it.
fn dialog_body(
    title: SharedString,
    id: &'static str,
    rows: Vec<AnyElement>,
    window: &Window,
    cx: &App,
) -> AnyElement {
    v_flex()
        .w_full()
        .max_h(content_max_height(window, cx))
        .gap_4()
        .child(
            div()
                .pr(px(22.))
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(
            v_flex()
                .id(id)
                .test_support()
                .min_h_0()
                .overflow_y_scroll()
                .gap_1()
                .text_sm()
                .children(rows),
        )
        .into_any_element()
}

fn badge(team: Option<Team>, cx: &App) -> Div {
    match team {
        Some(team) => team_cell(team, cx).w(BADGE),
        None => div().w(BADGE).flex_none(),
    }
}

// A sender's name in their team's colour, cut short so a long one leaves room for the text.
fn name(text: &str, team: Option<Team>, cx: &App) -> Div {
    let colour = team.map_or(cx.theme().foreground, |t| team_colour(t, cx));
    div()
        .flex_none()
        .max_w(NAME)
        .truncate()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(colour)
        .child(text.to_owned())
}

fn muted(text: SharedString, cx: &App) -> Div {
    div().text_color(cx.theme().muted_foreground).child(text)
}
