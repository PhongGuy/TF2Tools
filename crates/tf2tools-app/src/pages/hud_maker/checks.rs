//! The checking tools' cache: each check runs again only when what it reads has changed, so
//! the views repaint every frame without laying the HUD out again.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::SharedString;
use tf2tools_core::{
    Backdrop, Change, GameText, HudModel, Part, PartKey, Rect, Scene, ScreenBaseline, ScreenCheck,
    ScreenProblem, Vision,
};

use super::canvas::{KILLFEED, MODEL_PANEL, RANK_PANEL, SECTIONED_LIST};
use super::editor::HudEditor;
use super::parts::row_label;
use crate::i18n::names::maker_label;
use crate::i18n::tr;

/// The classes whose content the game's code draws whatever their file says.
const GAME_DRAWN: [&str; 3] = [MODEL_PANEL, RANK_PANEL, SECTIONED_LIST];

type ScreensKey = (Scene, Vec<Change>);
// Layout generation, backdrop id and view: every new layout has its own generation.
type HardKey = (u64, u64, Vision);
type ScreensResult = (Arc<[ScreenCheck]>, Arc<[FlagLabels]>, Arc<[Vec<GameBox>]>);

/// One shape's flagged parts, once each in flag order, with the words their flag shows.
pub type FlagLabels = Vec<(PartKey, String)>;

/// One box of a part the game's code draws, which the screen check leaves out.
#[derive(Debug, Clone)]
pub struct GameBox {
    pub key: PartKey,
    /// The box's number within its part, so each has its own id.
    pub index: usize,
    pub label: SharedString,
    /// In the shape's own pixels.
    pub rect: Rect,
}

/// Every screen shape's check and the hard-to-read labels for what an editor shows, each
/// worked out again only when what it reads has changed.
#[derive(Default)]
pub struct Checks {
    // The game's text, which `#token` labels draw; the screen check measures it.
    text: Arc<GameText>,
    // The HUD as opened changes only with the scene, so its baseline is kept per scene.
    baseline: Option<(Scene, ScreenBaseline)>,
    screens: Option<(ScreensKey, ScreensResult)>,
    hard: Option<(HardKey, Arc<HashSet<PartKey>>)>,
    screen_runs: usize,
    hard_runs: usize,
}

impl Checks {
    /// An empty cache for a HUD whose `#token` labels draw `text`.
    pub fn new(text: Arc<GameText>) -> Checks {
        Checks {
            text,
            ..Checks::default()
        }
    }

    /// `HudModel::check_screens` on the shown model against the pristine model's baseline
    /// (built once per scene); re-run only when the scene or the shown changes differ from the
    /// last run.
    pub fn screens(&mut self, editor: &HudEditor) -> Arc<[ScreenCheck]> {
        self.screens_with_labels(editor).0
    }

    /// `screens` with each shape's flag labels and game-drawn boxes, worked out with the check
    /// rather than per frame.
    pub fn screens_with_labels(&mut self, editor: &HudEditor) -> ScreensResult {
        let scene = editor.scene();
        if let Some(((s, changes), result)) = &self.screens
            && *s == scene
            && changes.as_slice() == editor.shown_changes()
        {
            return result.clone();
        }
        let baseline = match &mut self.baseline {
            Some((s, baseline)) if *s == scene => baseline,
            slot => {
                &mut slot
                    .insert((scene, editor.pristine().screen_baseline(&self.text)))
                    .1
            }
        };
        let result: Arc<[ScreenCheck]> = editor.model().check_screens(baseline, &self.text).into();
        let labels: Arc<[FlagLabels]> = (result.iter())
            .map(|check| flag_labels(check, editor.model()))
            .collect();
        let game: Arc<[Vec<GameBox>]> = (result.iter())
            .map(|check| game_boxes(check, editor.model()))
            .collect();
        self.screen_runs += 1;
        let key = (scene, editor.shown_changes().to_vec());
        self.screens = Some((
            key,
            (Arc::clone(&result), Arc::clone(&labels), Arc::clone(&game)),
        ));
        (result, labels, game)
    }

    /// `HudModel::hard_to_read` at the editor's screen; re-run only when the editor has laid out
    /// again or `backdrop_id` or `vision` differ from the last run.
    pub fn hard_to_read(
        &mut self,
        editor: &HudEditor,
        backdrop: &Backdrop,
        backdrop_id: u64,
        vision: Vision,
    ) -> Arc<HashSet<PartKey>> {
        let key = (editor.layout().generation(), backdrop_id, vision);
        if let Some((last, result)) = &self.hard
            && *last == key
        {
            return Arc::clone(result);
        }
        let found = editor
            .model()
            .hard_to_read(editor.layout(), backdrop, vision);
        let result = Arc::new(found.into_iter().collect::<HashSet<_>>());
        self.hard_runs += 1;
        self.hard = Some((key, Arc::clone(&result)));
        result
    }

    /// How many times the screen check has run.
    pub fn screen_runs(&self) -> usize {
        self.screen_runs
    }

    /// How many times the hard-to-read check has run.
    pub fn hard_runs(&self) -> usize {
        self.hard_runs
    }
}

/// The visible parts `check` leaves out because the game's code draws them, not their file: a
/// box per sample killfeed line, and the whole box of each other one.
fn game_boxes(check: &ScreenCheck, model: &HudModel) -> Vec<GameBox> {
    let layout = check.layout();
    let sample = model.scene_rule().sample();
    let chat = model.chat_sample(check.screen());
    let by_code = |part: &Part| {
        let class = part.class().unwrap_or_default();
        GAME_DRAWN.iter().any(|c| c.eq_ignore_ascii_case(class))
            || sample.game_filled(part.name()).is_some()
            || chat.as_ref().is_some_and(|c| c.history() == part.key())
    };
    let drawn: HashSet<&PartKey> = check.drawn().iter().collect();
    let mut boxes = killfeed_boxes(check, model);
    boxes.extend(layout.boxes().iter().filter_map(|b| {
        let part = model.part(b.key())?;
        (b.hidden().is_none() && !drawn.contains(b.key()) && by_code(part)).then(|| GameBox {
            key: b.key().clone(),
            index: 0,
            label: row_label(part).into(),
            rect: Rect::new(b.x(), b.y(), b.wide(), b.tall()),
        })
    }));
    boxes
}

/// The sample killfeed's lines on `check`'s shape. The part's own box spans most of the screen,
/// so each line shows as wide as its names and icon, by a glyph's usual share of its font.
fn killfeed_boxes(check: &ScreenCheck, model: &HudModel) -> Vec<GameBox> {
    let screen = check.screen();
    let key = PartKey::new(KILLFEED);
    let (Some(notices), Some(b), Some(part)) = (
        model.death_notices(screen),
        check.layout().get(&key),
        model.part(&key),
    ) else {
        return Vec::new();
    };
    let label: SharedString = row_label(part).into();
    let font = (model.scheme().font(notices.font(), screen.tall()))
        .map(|f| f.pixel_tall(screen.tall()) as f32);
    (notices.lines().iter().enumerate())
        .map(|(index, line)| {
            let glyph = font.unwrap_or(line.tall() as f32 * 0.6) * 0.55;
            let letters = line.killer().chars().count() + line.victim().chars().count();
            let rest = notices
                .margin()
                .saturating_add(line.icon())
                .saturating_mul(2);
            let wide = ((letters as f32 * glyph) as i32).saturating_add(rest);
            let wide = wide.clamp(0, b.wide().max(0));
            let x = match notices.right_justify() {
                true => b.x().saturating_add(b.wide() - wide),
                false => b.x(),
            };
            GameBox {
                key: key.clone(),
                index,
                label: label.clone(),
                rect: Rect::new(x, b.y().saturating_add(line.y()), wide, line.tall()),
            }
        })
        .collect()
}

/// Each flagged part once, in flag order, with its problems joined in plain words.
fn flag_labels(check: &ScreenCheck, model: &HudModel) -> FlagLabels {
    let name = |key: &PartKey| {
        model
            .part(key)
            .map_or_else(|| key.as_str().into(), |p| maker_label(p.name()))
    };
    let mut labels: FlagLabels = Vec::new();
    let mut at: HashMap<&PartKey, usize> = HashMap::new();
    for flag in check.flags() {
        let part = flag.part();
        let words = match flag.problem() {
            ScreenProblem::Overlaps(other) => {
                tr!(
                    "hud_maker.checks.overlaps",
                    part = name(part),
                    other = name(other)
                )
            }
            ScreenProblem::LeavesScreen | _ => {
                tr!("hud_maker.checks.off_screen", part = name(part))
            }
        }
        .to_string();
        match at.get(part) {
            Some(&i) => {
                labels[i].1.push_str(". ");
                labels[i].1.push_str(&words);
            }
            None => {
                at.insert(part, labels.len());
                labels.push((part.clone(), words));
            }
        }
    }
    labels
}
