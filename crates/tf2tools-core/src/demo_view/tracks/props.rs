//! Dynamic props over a demo, one life per entity and serial.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::movers::{MoverPose, collinear, lerp_pose, wrap};
use crate::demo_view::snapshot::{PropRow, PropState};

/// One dynamic prop drawn at one moment, its parents already composed.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct PropView<'a> {
    model: &'a str,
    model_index: u32,
    origin: [f32; 3],
    angles: [f32; 3],
    skin: u8,
}

impl PropView<'_> {
    /// The cleaned `.mdl` path of the studio model.
    pub fn model(&self) -> &str {
        self.model
    }

    /// The model's place in `DemoTracks::prop_models()`.
    pub fn model_index(&self) -> u32 {
        self.model_index
    }

    /// Where the model's origin sits, in map units.
    pub fn origin(&self) -> [f32; 3] {
        self.origin
    }

    /// Pitch, yaw and roll in degrees.
    pub fn angles(&self) -> [f32; 3] {
        self.angles
    }

    /// The model's skin family.
    pub fn skin(&self) -> u8 {
        self.skin
    }

    /// Model-to-map transform as three rows of rotation then translation.
    pub fn matrix(&self) -> [[f32; 4]; 3] {
        MoverPose::new(0, self.origin, self.angles).matrix()
    }
}

/// One prop life's look at one tick; a hidden sample keeps the last pose and draws nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PropSample {
    pub tick: u32,
    pub origin: [f32; 3],
    pub angles: [f32; 3],
    pub model: u32,
    pub skin: u8,
    pub shown: bool,
}

impl PropSample {
    fn pose(&self) -> MoverPose {
        MoverPose::new(self.model, self.origin, self.angles)
    }

    // Whether a blend or a prune between the two may run: one look, both drawn or both not.
    fn same_look(&self, other: &Self) -> bool {
        (self.model, self.skin, self.shown) == (other.model, other.skin, other.shown)
    }
}

/// Every kept sample of one prop entity between its serial's first row and its deletion.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PropLife {
    pub entity: u32,
    /// The first life the tracks saw on its entity index, so it stands from the start.
    pub holds_back: bool,
    pub gone: Option<u32>,
    pub samples: Vec<PropSample>,
}

/// The view of `life` at `tick`: nothing once gone, its first sample before it starts when it
/// holds back, else the sample at or before `tick` blended to the next when both share a look.
pub(crate) fn view_at<'a>(
    life: &PropLife,
    models: &'a [String],
    tick: f64,
) -> Option<PropView<'a>> {
    if tick.is_nan() || life.gone.is_some_and(|g| tick >= f64::from(g)) {
        return None;
    }
    let s = &life.samples;
    let first = s.first()?;
    let (a, pose) = if tick < f64::from(first.tick) {
        if !life.holds_back {
            return None;
        }
        (first, first.pose())
    } else {
        let i = s.partition_point(|x| f64::from(x.tick) <= tick) - 1;
        let a = &s[i];
        let pose = match s.get(i + 1) {
            Some(b) if a.shown && a.same_look(b) => {
                let t = ((tick - f64::from(a.tick)) / f64::from(b.tick - a.tick)) as f32;
                lerp_pose(&a.pose(), &b.pose(), t)
            }
            _ => a.pose(),
        };
        (a, pose)
    };
    if !a.shown {
        return None;
    }
    Some(PropView {
        model: models.get(a.model as usize)?,
        model_index: a.model,
        origin: pose.origin(),
        angles: pose.angles().map(wrap),
        skin: a.skin,
    })
}

/// Turns change-only prop rows into per-life samples and a shared list of model paths.
#[derive(Debug, Default)]
pub(crate) struct PropBuilder {
    models: Vec<String>,
    model_index: HashMap<String, u32>,
    lives: Vec<PropLife>,
    by_key: HashMap<(u32, u32), usize>,
    entities: HashSet<u32>,
    samples: usize,
    // Rows waiting for the next kept frame, newest per life.
    pending: BTreeMap<(u32, u32), PropRow>,
}

impl PropBuilder {
    /// One kept frame's rows at `tick`, `prev` being the kept frame before it. A life that held
    /// still since before `prev` gets its look again at `prev`, so a change starts there. Lives
    /// first seen in the same frame are ordered by (entity, serial).
    pub fn push(&mut self, tick: u32, prev: Option<u32>, rows: &[PropRow]) {
        for (key, row) in self.merged(rows) {
            self.add(tick, prev, key, &row.state);
        }
        self.pending.clear();
    }

    /// The most samples `push` could add for these rows, waiting rows included.
    pub fn added_by(&self, prev: Option<u32>, rows: &[PropRow]) -> usize {
        let held = |key: &(u32, u32)| {
            let life = self.by_key.get(key).map(|&i| &self.lives[i]);
            let stale = life.and_then(|l| l.samples.last());
            usize::from(stale.zip(prev).is_some_and(|(s, p)| s.tick < p))
        };
        self.merged(rows)
            .iter()
            .filter(|(_, row)| row.state != PropState::Gone)
            .map(|(key, _)| 1 + held(key))
            .sum()
    }

    // One row per life: waiting rows first, then the frame's, the last for a life winning.
    fn merged(&self, rows: &[PropRow]) -> BTreeMap<(u32, u32), PropRow> {
        let mut by_key = self.pending.clone();
        by_key.extend(rows.iter().map(|r| ((r.entity, r.serial), r.clone())));
        by_key
    }

    /// Keeps `rows` for the next kept frame, as rows of a frame that was not kept.
    pub fn defer(&mut self, rows: &[PropRow]) {
        for row in rows {
            self.pending.insert((row.entity, row.serial), row.clone());
        }
    }

    /// The last state of every life not gone, waiting rows winning, to seed a restarted builder.
    pub fn carry(&self) -> Vec<PropRow> {
        let mut last: BTreeMap<(u32, u32), PropRow> = self
            .by_key
            .iter()
            .filter_map(|(&key, &i)| {
                let life = &self.lives[i];
                let s = life.samples.last().filter(|_| life.gone.is_none())?;
                let state = match self.models.get(s.model as usize) {
                    Some(model) if s.shown => PropState::Shown {
                        model: model.clone(),
                        origin: s.origin,
                        angles: s.angles,
                        skin: s.skin,
                    },
                    _ => PropState::Hidden,
                };
                Some((
                    key,
                    PropRow {
                        entity: key.0,
                        serial: key.1,
                        state,
                    },
                ))
            })
            .collect();
        last.extend(self.pending.iter().map(|(k, v)| (*k, v.clone())));
        last.into_values().collect()
    }

    /// How many samples the builder holds.
    pub fn sample_count(&self) -> usize {
        self.samples
    }

    /// The model paths by index and the lives in the order first seen, each shrunk to fit.
    pub fn finish(mut self) -> (Vec<String>, Vec<PropLife>) {
        for life in &mut self.lives {
            life.samples.shrink_to_fit();
        }
        self.models.shrink_to_fit();
        self.lives.shrink_to_fit();
        (self.models, self.lives)
    }

    // A row for a gone life is dropped, and an unseen key starts a life only when it is not
    // `Gone`; a hidden row copies the last look so the life draws nothing until shown again.
    fn add(&mut self, tick: u32, prev: Option<u32>, key: (u32, u32), state: &PropState) {
        let index = match (self.by_key.get(&key), state) {
            (Some(&i), _) if self.lives[i].gone.is_some() => return,
            (Some(&i), PropState::Gone) => {
                self.lives[i].gone = Some(tick);
                return;
            }
            (Some(&i), _) => i,
            (None, PropState::Gone) => return,
            (None, _) => {
                self.lives.push(PropLife {
                    entity: key.0,
                    holds_back: self.entities.insert(key.0),
                    gone: None,
                    samples: Vec::new(),
                });
                self.by_key.insert(key, self.lives.len() - 1);
                self.lives.len() - 1
            }
        };
        let last = self.lives[index].samples.last().copied();
        let next = match state {
            PropState::Shown {
                model,
                origin,
                angles,
                skin,
            } => PropSample {
                tick,
                origin: *origin,
                angles: angles.map(wrap),
                model: self.intern(model),
                skin: *skin,
                shown: true,
            },
            // A hidden life with no look yet gets a placeholder whose model is never read,
            // since only a shown sample is drawn or blended.
            PropState::Hidden | PropState::Gone => PropSample {
                tick,
                shown: false,
                ..last.unwrap_or(PropSample {
                    tick,
                    origin: [0.; 3],
                    angles: [0.; 3],
                    model: 0,
                    skin: 0,
                    shown: false,
                })
            },
        };
        let s = &mut self.lives[index].samples;
        if let Some(last) = last
            && let Some(p) = prev
            && last.tick < p
            && p < tick
        {
            self.samples += push_pruned(s, PropSample { tick: p, ..last });
        }
        self.samples += push_pruned(s, next);
    }

    // The index of `model` in the shared list, added on first sight.
    fn intern(&mut self, model: &str) -> u32 {
        if let Some(&i) = self.model_index.get(model) {
            return i;
        }
        let i = u32::try_from(self.models.len()).unwrap_or(u32::MAX);
        self.models.push(model.to_owned());
        self.model_index.insert(model.to_owned(), i);
        i
    }
}

// Pushes `next`, or puts it in place of the last sample when all three share a look and the
// last lies on the line from the one before; returns how many samples were added.
fn push_pruned(s: &mut Vec<PropSample>, next: PropSample) -> usize {
    if let [.., a, b] = s.as_mut_slice()
        && a.same_look(b)
        && b.same_look(&next)
        && collinear(
            (a.tick, &a.pose()),
            (b.tick, &b.pose()),
            (next.tick, &next.pose()),
        )
    {
        *b = next;
        return 0;
    }
    s.push(next);
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_view::mesh::angle_matrix;
    use crate::demo_view::snapshot::Step;
    use crate::demo_view::snapshot::{PropRow, PropState, TickFrame};
    use crate::demo_view::test_support::{SPT, row};
    use crate::demo_view::tracks::DemoTracks;
    use crate::demo_view::tracks::TrackCut;
    use crate::demo_view::tracks::build::{Caps, TrackBuilder};

    const A: &str = "models/a.mdl";

    fn shown(entity: u32, serial: u32, x: f32, skin: u8) -> PropRow {
        let state = PropState::Shown {
            model: A.into(),
            origin: [x, 0., 0.],
            angles: [0., 90., 0.],
            skin,
        };
        PropRow {
            entity,
            serial,
            state,
        }
    }
    fn hidden(entity: u32, serial: u32) -> PropRow {
        PropRow {
            entity,
            serial,
            state: PropState::Hidden,
        }
    }
    fn gone(entity: u32, serial: u32) -> PropRow {
        PropRow {
            entity,
            serial,
            state: PropState::Gone,
        }
    }
    // One drawable player keeps every frame.
    fn frame(tick: u32, props: Vec<PropRow>) -> TickFrame {
        TickFrame {
            tick,
            round_state: 4,
            rows: vec![row(1, [10., 10., 10.], 0.)],
            props,
            ..Default::default()
        }
    }
    fn run(ticks: std::ops::Range<u32>, props: impl Fn(u32) -> Vec<PropRow>) -> Vec<TickFrame> {
        ticks.map(|t| frame(t, props(t))).collect()
    }
    fn build_with(caps: Caps, frames: &[TickFrame]) -> DemoTracks {
        let mut builder = TrackBuilder::with_caps(caps);
        for f in frames {
            builder.push(f, SPT);
        }
        builder.finish(SPT, 0, false).expect("tracks")
    }
    fn build(frames: &[TickFrame]) -> DemoTracks {
        build_with(Caps::default(), frames)
    }
    fn xs(t: &DemoTracks, tick: f64) -> Vec<f32> {
        t.props_at(tick).map(|p| p.origin()[0]).collect()
    }

    #[test]
    fn a_prop_first_seen_late_stands_there_from_the_start() {
        let tracks = build(&run(0..20, |t| {
            if t == 10 {
                vec![shown(70, 1, 5., 0)]
            } else {
                vec![]
            }
        }));
        assert_eq!(xs(&tracks, 0.), [5.]);
        assert_eq!(xs(&tracks, 15.), [5.]);
        assert_eq!(xs(&tracks, 50.), [5.], "held after the last frame");
        assert!(tracks.props_at(f64::NAN).next().is_none());
        let p = tracks.props_at(3.).next().unwrap();
        assert_eq!(
            (p.model(), p.model_index(), p.skin(), p.angles()),
            (A, 0, 0, [0., 90., 0.])
        );
        assert_eq!(tracks.prop_models(), [A.to_owned()]);
    }

    #[test]
    fn a_moving_prop_blends_holds_its_end_and_prunes_the_ramp() {
        let tracks = build(&run(0..20, |t| match t {
            0 => vec![shown(70, 1, 0., 0)],
            10 => vec![shown(70, 1, 10., 0)],
            11 => vec![shown(70, 1, 20., 0)],
            _ => vec![],
        }));
        assert_eq!(xs(&tracks, 9.), [0.]);
        assert_eq!(xs(&tracks, 9.5), [5.]);
        assert_eq!(xs(&tracks, 10.5), [15.]);
        assert_eq!(xs(&tracks, 50.), [20.]);
        assert_eq!(tracks.prop_sample_count(), 3);
    }

    #[test]
    fn a_deleted_prop_is_gone_from_its_deletion_on() {
        let tracks = build(&run(0..20, |t| match t {
            0 => vec![shown(70, 1, 0., 0)],
            10 => vec![gone(70, 1)],
            _ => vec![],
        }));
        assert_eq!(xs(&tracks, 9.), [0.]);
        assert!(xs(&tracks, 10.).is_empty());
        assert!(xs(&tracks, 50.).is_empty());
    }

    #[test]
    fn a_hidden_prop_is_left_out_and_never_blended_across() {
        let tracks = build(&run(0..20, |t| match t {
            0 => vec![shown(70, 1, 0., 0)],
            5 => vec![hidden(70, 1)],
            10 => vec![shown(70, 1, 30., 0)],
            _ => vec![],
        }));
        assert_eq!(xs(&tracks, 3.), [0.]);
        assert_eq!(xs(&tracks, 4.5), [0.], "no blend into the hidden sample");
        assert!(xs(&tracks, 7.).is_empty());
        assert!(xs(&tracks, 9.5).is_empty(), "no blend out of it either");
        assert_eq!(xs(&tracks, 12.), [30.]);
    }

    #[test]
    fn a_later_life_on_the_same_index_starts_at_its_first_sample() {
        let tracks = build(&run(0..20, |t| match t {
            0 => vec![shown(70, 1, 0., 0)],
            5 => vec![gone(70, 1)],
            10 => vec![shown(70, 2, 99., 0)],
            _ => vec![],
        }));
        assert_eq!(xs(&tracks, 3.), [0.]);
        assert!(xs(&tracks, 7.).is_empty());
        assert_eq!(xs(&tracks, 12.), [99.]);
    }

    #[test]
    fn lives_share_a_model_entry_and_a_skin_change_holds_rather_than_blends() {
        let tracks = build(&run(0..20, |t| match t {
            0 => vec![shown(70, 1, 0., 0), shown(71, 1, 50., 0)],
            10 => vec![shown(70, 1, 10., 2)],
            _ => vec![],
        }));
        assert_eq!(tracks.prop_models().len(), 1);
        assert_eq!(tracks.prop_looks(), [(0, 0), (0, 2)]);
        assert!(tracks.props_at(5.).all(|p| p.model_index() == 0));
        let at = |tick| {
            tracks
                .props_at(tick)
                .map(|p| (p.origin()[0], p.skin()))
                .collect::<Vec<_>>()
        };
        assert_eq!(at(9.5), [(0., 0), (50., 0)]);
        assert_eq!(at(10.), [(10., 2), (50., 0)]);
    }

    #[test]
    fn props_at_one_tick_never_depends_on_what_was_asked_before() {
        let tracks = build(&run(0..20, |t| match t {
            0 => vec![shown(70, 1, 0., 0)],
            6 => vec![shown(70, 1, 60., 1), shown(71, 1, 5., 0)],
            12 => vec![gone(71, 1)],
            _ => vec![],
        }));
        let fresh: Vec<PropView<'_>> = tracks.props_at(7.5).collect();
        assert_eq!(fresh.len(), 2);
        for tick in [50., 0., 13., 6.5] {
            assert!(tracks.props_at(tick).count() <= 2);
        }
        let again: Vec<PropView<'_>> = tracks.props_at(7.5).collect();
        assert_eq!(fresh, again);
        let copy = tracks.clone();
        assert_eq!(copy.props_at(7.5).collect::<Vec<_>>(), fresh);
    }

    #[test]
    fn a_gone_or_hidden_row_for_a_life_never_shown_makes_no_prop() {
        let tracks = build(&run(0..20, |t| match t {
            2 => vec![gone(70, 1)],
            4 => vec![hidden(71, 1)],
            6 => vec![shown(72, 1, 3., 0)],
            _ => vec![],
        }));
        assert_eq!(
            xs(&tracks, 0.),
            [3.],
            "only 72 stands, held back as its entity's first life"
        );
        assert_eq!(xs(&tracks, 10.), [3.]);
    }

    #[test]
    fn a_views_matrix_is_its_rotation_beside_its_origin() {
        let tracks = build(&run(0..2, |t| {
            if t == 0 {
                vec![shown(70, 1, 7., 0)]
            } else {
                vec![]
            }
        }));
        let p = tracks.props_at(1.).next().unwrap();
        let r = angle_matrix(p.angles());
        for (i, rot) in r.iter().enumerate() {
            assert_eq!(p.matrix()[i][..3], *rot);
            assert_eq!(p.matrix()[i][3], p.origin()[i]);
        }
    }

    #[test]
    fn a_turn_across_the_wrap_blends_the_short_way() {
        let turned = |yaw: f32| PropRow {
            entity: 70,
            serial: 1,
            state: PropState::Shown {
                model: A.into(),
                origin: [0.; 3],
                angles: [0., yaw, 0.],
                skin: 0,
            },
        };
        let tracks = build(&run(0..2, |t| {
            vec![turned(if t == 0 { 170. } else { -170. })]
        }));
        let yaw = tracks.props_at(0.5).next().unwrap().angles()[1];
        assert!((yaw.abs() - 180.).abs() < 1e-3, "{yaw}");
    }

    #[test]
    fn the_prop_cap_refuses_the_whole_frame() {
        let caps = Caps {
            prop_samples: 3,
            ..Caps::default()
        };
        let mut builder = TrackBuilder::with_caps(caps);
        let steps: Vec<Step> = (10..13)
            .map(|t| {
                let f = frame(
                    t,
                    vec![
                        shown(70, 1, (t * t) as f32, 0),
                        shown(71, 1, t as f32 * 7., 0),
                    ],
                );
                builder.push(&f, SPT)
            })
            .collect();
        assert_eq!(steps, [Step::Continue, Step::Done, Step::Done]);
        let tracks = builder.finish(SPT, 0, false).expect("tracks");
        assert_eq!(tracks.cut(), Some(TrackCut::SampleCap { at_tick: 10 }));
        assert_eq!(tracks.prop_sample_count(), 2);
    }

    #[test]
    fn a_lone_opening_frame_hands_its_props_to_the_restarted_recording() {
        let mut frames = vec![frame(5000, vec![shown(70, 1, 0., 0)])];
        frames.extend(run(0..10, |t| {
            if t == 6 {
                vec![shown(70, 1, 30., 0)]
            } else {
                vec![]
            }
        }));
        let tracks = build(&frames);
        assert_eq!(xs(&tracks, 0.), [0.]);
        assert_eq!(xs(&tracks, 5.), [0.]);
        assert_eq!(xs(&tracks, 9.), [30.]);
    }

    #[test]
    fn rows_on_a_frame_that_steps_back_land_on_the_next_frame() {
        let mut frames = run(0..3, |t| {
            if t == 0 {
                vec![shown(70, 1, 0., 0)]
            } else {
                vec![]
            }
        });
        frames.push(frame(2, vec![gone(70, 1)]));
        frames.extend(run(3..6, |_| vec![]));
        let tracks = build(&frames);
        assert_eq!(xs(&tracks, 2.), [0.]);
        assert!(xs(&tracks, 3.).is_empty());
    }

    #[test]
    fn heap_bytes_counts_the_prop_samples_and_model_names() {
        let still = build(&run(0..10, |_| vec![]));
        let moving = build(&run(0..10, |t| vec![shown(70, 1, (t * t) as f32, 0)]));
        assert_eq!(moving.prop_sample_count(), 10);
        assert!(moving.heap_bytes() >= still.heap_bytes() + 10 * size_of::<PropSample>() + A.len());
    }
}
