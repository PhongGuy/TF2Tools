//! The question before an action removes HUDs the library cannot put back: keep a copy in
//! the library, remove them anyway, or stop. Core refuses until it is told, so this is
//! where every HUD action learns what the player wants.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyWindowHandle, App, AsyncApp, FontWeight, InteractiveElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
};
use tf2tools_core::{ExternalHud, LogLevel, NewLogEntry, Tf2Install};

use crate::activity;
use crate::i18n::{self, counted_plural, tr};
use crate::ids;
use crate::local_messages::{describe_keep_hud, describe_library};
use crate::services::{OpError, Services, run_blocking};
use crate::shell::toast::toast_error;
use crate::widgets::dialog_frame::{DIALOG_WIDTH, DialogFrame};

// More names than this push the dialog's buttons off a small window.
const MOST_NAMES: usize = 10;

/// What is about to remove the HUDs, which words the question uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudAction {
    Install,
    Uninstall,
    ActivateProfile,
}

/// The dialog's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalAnswer {
    Keep,
    Discard,
    Cancel,
}

/// What the player agreed to for the HUDs in the way; the default is that none were.
#[derive(Debug, Clone, Default)]
pub struct ExternalPlan {
    huds: Vec<ExternalHud>,
    keep: bool,
}

impl ExternalPlan {
    /// The plan for `answer` about `huds`; `None` when the player stopped.
    pub fn from_answer(answer: ExternalAnswer, huds: Vec<ExternalHud>) -> Option<Self> {
        match answer {
            ExternalAnswer::Keep => Some(Self { huds, keep: true }),
            ExternalAnswer::Discard => Some(Self { huds, keep: false }),
            ExternalAnswer::Cancel => None,
        }
    }

    /// Blocking. Adds the kept HUDs to the library and returns the HUDs the action may now
    /// remove. A failed copy is an error titled `action`, and the action must not run.
    pub fn prepare(
        &self,
        s: &Services,
        tf2: &Tf2Install,
        action: SharedString,
    ) -> Result<&[ExternalHud], OpError> {
        if self.keep {
            let kept = s
                .library
                .keep_external_huds(&self.huds, tf2)
                .map_err(|e| describe_keep_hud(&e).into_op(action))?;
            for hud in kept {
                let message = tr!("external_huds.activity.kept", name = hud.name()).to_string();
                let entry = NewLogEntry::new(LogLevel::Info, "hud", "import", message);
                activity::write(s, &entry);
            }
        }
        Ok(&self.huds)
    }

    /// Writes the activity row for HUDs the finished action removed without a copy.
    pub fn log_discarded(&self, s: &Services) {
        if !self.keep && !self.huds.is_empty() {
            let names = names_text(&self.huds);
            let message = tr!("external_huds.activity.removed", names = names).to_string();
            let entry = NewLogEntry::new(LogLevel::Warning, "hud", "remove", message);
            activity::write(s, &entry);
        }
    }

    /// The sentence a success toast adds about these HUDs, if any.
    pub fn note(&self) -> Option<String> {
        if self.huds.is_empty() {
            return None;
        }
        let names = names_text(&self.huds);
        let note = if self.keep {
            tr!("external_huds.note.kept", names = names)
        } else {
            tr!("external_huds.note.removed", names = names)
        };
        Some(note.to_string())
    }
}

/// `huds`' names, as the player knows them, listed as a sentence would and cut short after
/// `MOST_NAMES`.
pub fn names_text(huds: &[ExternalHud]) -> String {
    let names: Vec<&str> = huds.iter().map(ExternalHud::name).collect();
    if names.len() <= MOST_NAMES {
        return i18n::list(&names).to_string();
    }
    // Past the cut the shown names share the list separator, and the rest are counted.
    let shown = names[..MOST_NAMES].join(&*tr!("common.list.separator"));
    let more = names.len() - MOST_NAMES;
    let n = u64::try_from(more).unwrap_or(u64::MAX);
    let vars = [("names", shown.as_str())];
    counted_plural("external_huds.names_more", n, &more.to_string(), &vars).to_string()
}

/// The dialog's texts for `action`: title, description and destructive button's label.
pub fn dialog_text(action: HudAction, huds: &[ExternalHud]) -> (String, String, SharedString) {
    let names = names_text(huds);
    let changes = huds.iter().any(ExternalHud::has_changes);
    let title = match huds {
        [one] if changes => {
            tr!("external_huds.dialog.keep_one_changes", name = one.name())
        }
        [one] => tr!("external_huds.dialog.keep_one", name = one.name()),
        _ if changes => tr!("external_huds.dialog.keep_many_changes"),
        _ => tr!("external_huds.dialog.keep_many"),
    };
    let label = match action {
        HudAction::Uninstall => tr!("external_huds.dialog.remove"),
        HudAction::Install | HudAction::ActivateProfile => tr!("external_huds.dialog.replace"),
    };
    // Each action, and whether the HUDs hold changes or are one or several, is its own sentence.
    let description = match (action, huds) {
        (HudAction::Install, _) if changes => {
            tr!("external_huds.dialog.install.changes", names = names)
        }
        (HudAction::Install, [_]) => tr!("external_huds.dialog.install.single", names = names),
        (HudAction::Install, _) => tr!("external_huds.dialog.install.several", names = names),
        (HudAction::Uninstall, _) if changes => {
            tr!("external_huds.dialog.uninstall.changes", names = names)
        }
        (HudAction::Uninstall, [_]) => {
            tr!("external_huds.dialog.uninstall.single", names = names)
        }
        (HudAction::Uninstall, _) => {
            tr!("external_huds.dialog.uninstall.several", names = names)
        }
        (HudAction::ActivateProfile, _) if changes => {
            tr!("external_huds.dialog.activate.changes", names = names)
        }
        (HudAction::ActivateProfile, [_]) => {
            tr!("external_huds.dialog.activate.single", names = names)
        }
        (HudAction::ActivateProfile, _) => {
            tr!("external_huds.dialog.activate.several", names = names)
        }
    };
    (title.to_string(), description.to_string(), label)
}

/// Finds the HUDs `action` would lose and asks about them; with `only`, it touches that one
/// folder and the question is about it alone. `Some` carries on with what the player chose,
/// and with an empty plan when there is nothing to ask; `None` means stop, after a toast
/// when the scan failed.
pub async fn check_external(
    action: HudAction,
    only: Option<String>,
    tf2: Tf2Install,
    win: AnyWindowHandle,
    title: SharedString,
    cx: &AsyncApp,
) -> Option<ExternalPlan> {
    let scanning = cx.update(|cx| {
        run_blocking(cx, move |s| {
            let found = s.library.external_huds(&tf2);
            let mut huds = found.map_err(|e| describe_library(&e).into_op(title))?;
            huds.retain(|hud| only.as_deref().is_none_or(|one| hud.folder_name() == one));
            Ok(huds)
        })
    });
    match scanning.await {
        Ok(huds) if huds.is_empty() => Some(ExternalPlan::default()),
        Ok(huds) => ask_external(action, huds, win, cx).await,
        Err(err) => {
            let _ = cx.update(|cx| win.update(cx, |_, window, cx| toast_error(window, cx, &err)));
            None
        }
    }
}

/// Asks about `huds`; `None` means stop, and a dialog gone unanswered stops too.
pub async fn ask_external(
    action: HudAction,
    huds: Vec<ExternalHud>,
    win: AnyWindowHandle,
    cx: &AsyncApp,
) -> Option<ExternalPlan> {
    let asked = huds.clone();
    let answer = cx
        .update(|cx| {
            win.update(cx, move |_, window, cx| {
                external_huds_dialog(action, &asked, window, cx)
            })
        })
        .ok()?;
    ExternalPlan::from_answer(answer.recv().await.ok()?, huds)
}

fn external_huds_dialog(
    action: HudAction,
    huds: &[ExternalHud],
    window: &mut Window,
    cx: &mut App,
) -> async_channel::Receiver<ExternalAnswer> {
    let (title, description, discard_label) = dialog_text(action, huds);
    keep_dialog(
        HUD_KEEP_IDS,
        (title.into(), description.into(), discard_label),
        window,
        cx,
    )
}

/// The element ids of one keep, replace or cancel question.
#[derive(Debug, Clone, Copy)]
pub struct KeepIds {
    pub dialog: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub keep: &'static str,
    pub discard: &'static str,
    pub cancel: &'static str,
}

/// The ids the question about HUDs uses.
pub const HUD_KEEP_IDS: KeepIds = KeepIds {
    dialog: ids::EXTERNAL_HUDS_DIALOG,
    title: ids::EXTERNAL_HUDS_TITLE,
    description: ids::EXTERNAL_HUDS_DESCRIPTION,
    keep: ids::EXTERNAL_HUDS_KEEP,
    discard: ids::EXTERNAL_HUDS_DISCARD,
    cancel: ids::EXTERNAL_HUDS_CANCEL,
};

/// Opens the keep, replace or cancel question over the window with `text`'s title,
/// description and destructive button's label. Enter takes the default, the choice that
/// loses nothing; Escape cancels. The first answer wins through the one-slot channel.
pub fn keep_dialog(
    ids: KeepIds,
    text: (SharedString, SharedString, SharedString),
    window: &mut Window,
    cx: &mut App,
) -> async_channel::Receiver<ExternalAnswer> {
    let (tx, rx) = async_channel::bounded(1);
    let (title, description, discard_label) = text;
    // Deferred so a menu restoring focus after its click handler cannot pull focus out.
    window.defer(cx, move |window, cx| {
        let frame = DialogFrame::new(DIALOG_WIDTH);
        // Enter presses the focused button, so the dialog opens on Keep, the choice that loses
        // nothing; the kit leaves a focus the app set itself in place.
        let keep_focus = cx.focus_handle();
        let keep_handle = keep_focus.clone();
        window.open_dialog(cx, move |dialog, window, cx| {
            // The builder runs every frame, so each handler clones what it captures.
            let answer = |reply: ExternalAnswer| {
                let tx = tx.clone();
                move |_: &_, _: &mut Window, _: &mut App| {
                    let _ = tx.try_send(reply);
                    true
                }
            };
            let button = |id: &'static str, reply: ExternalAnswer| {
                let tx = tx.clone();
                Button::new(id).on_click(move |_, window, cx| {
                    let _ = tx.try_send(reply);
                    window.close_dialog(cx);
                })
            };
            let muted = cx.theme().muted_foreground;
            frame
                .apply(dialog, &*window, &*cx)
                .on_ok(answer(ExternalAnswer::Keep))
                .on_cancel(answer(ExternalAnswer::Cancel))
                .child(
                    frame.measure(
                        v_flex()
                            .id(ids.dialog)
                            .test_support()
                            .gap_4()
                            .child(
                                v_flex()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id(ids.title)
                                            .aria_label(title.clone())
                                            .test_support()
                                            .text_lg()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(title.clone()),
                                    )
                                    .child(
                                        div()
                                            .id(ids.description)
                                            .aria_label(description.clone())
                                            .test_support()
                                            .text_sm()
                                            .text_color(muted)
                                            .child(description.clone()),
                                    ),
                            )
                            // Three long labels outgrow one row, so the row may wrap; it spans the
                            // dialog so each line of buttons ends at the right, as in every dialog.
                            .child(
                                h_flex()
                                    .w_full()
                                    .flex_wrap()
                                    .justify_end()
                                    .gap_2()
                                    .child(
                                        button(ids.cancel, ExternalAnswer::Cancel)
                                            .outline()
                                            .label(tr!("confirm.cancel")),
                                    )
                                    .child(
                                        button(ids.discard, ExternalAnswer::Discard)
                                            .danger()
                                            .label(discard_label.clone()),
                                    )
                                    .child(
                                        button(ids.keep, ExternalAnswer::Keep)
                                            .track_focus(&keep_handle)
                                            .primary()
                                            .label(tr!("external_huds.dialog.keep")),
                                    ),
                            ),
                    ),
                )
        });
        keep_focus.focus(window, cx);
    });
    rx
}
